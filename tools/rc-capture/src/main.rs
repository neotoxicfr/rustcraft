// Direct read allowed (tool outside the game, single read at startup); the game goes through rc_data::env_*!.
#![allow(clippy::disallowed_methods)]
#![allow(clippy::disallowed_types, reason = "tool outside the game: a few small tables built once, SipHash is fine")]
//! Capture proxy: the client connects to `--listen`, the proxy relays byte for byte to
//! `--target` and, on the side, decodes the frames to log and record each packet. Only works
//! in offline mode (no encryption to intercept).
//!
//! Usage: `rc-capture [--listen 127.0.0.1:25566] [--target 127.0.0.1:25565]
//!                     [--packets <packets.json>] [--out <folder>] [--no-save] [-v]`

mod catalog;
mod session;

use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use catalog::{Catalog, Dir};
use rc_net::FrameDecoder;
use session::Session;

struct Args {
    listen: String,
    target: String,
    packets: PathBuf,
    out: Option<PathBuf>,
    verbose: bool,
}

/// Folder of the out-of-repository data; none without `LOCALAPPDATA` (the paths then have to be
/// given: a default relative to the current folder would write into the repository).
fn re_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join("rustcraft-re"))
}

fn parse_args(args: impl IntoIterator<Item = String>, re_dir: Option<PathBuf>) -> Result<Args, String> {
    let mut packets = re_dir.as_ref().map(|d| d.join(rc_data::game::VERSION).join("reports").join("reports").join("packets.json"));
    let mut out = re_dir.map(|d| d.join("captures"));
    let mut save = true;
    let (mut listen, mut target, mut verbose) = ("127.0.0.1:25566".to_owned(), "127.0.0.1:25565".to_owned(), false);
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        let mut value = || it.next().ok_or_else(|| format!("missing value after {arg}"));
        match arg.as_str() {
            "--listen" => listen = value()?,
            "--target" => target = value()?,
            "--packets" => packets = Some(value()?.into()),
            "--out" => (out, save) = (Some(value()?.into()), true),
            "--no-save" => save = false,
            "-v" | "--verbose" => verbose = true,
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    let packets = packets.ok_or("no default report folder (LOCALAPPDATA unset): pass --packets <packets.json>")?;
    let out = match (save, out) {
        (false, _) => None,
        (true, Some(dir)) => Some(dir),
        (true, None) => {
            return Err("no default capture folder (LOCALAPPDATA unset): pass --out <folder> or --no-save".into());
        }
    };
    Ok(Args { listen, target, packets, out, verbose })
}

fn main() {
    let args = match parse_args(std::env::args().skip(1), re_dir()) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let catalog = match Catalog::load(&args.packets) {
        Ok(c) => Arc::new(c),
        Err(e) => {
            eprintln!("packet catalog: {e}");
            std::process::exit(1);
        }
    };
    let listener = TcpListener::bind(&args.listen).unwrap_or_else(|e| {
        eprintln!("cannot listen on {}: {e}", args.listen);
        std::process::exit(1);
    });
    eprintln!("{} known packets; listening {} → {}", catalog.len(), args.listen, args.target);
    let args = Arc::new(args);
    for client in listener.incoming() {
        let Ok(client) = client else { continue };
        let (catalog, args) = (catalog.clone(), args.clone());
        // The system may refuse a thread: only this connection is dropped, the others go on.
        let spawned = thread::Builder::new().spawn(move || {
            if let Err(e) = handle(client, &catalog, &args) {
                eprintln!("connection: {e}");
            }
        });
        if let Err(e) = spawned {
            eprintln!("connection refused: cannot start its thread ({e})");
        }
    }
}

/// Creates a capture file of its own in `dir`: `<stamp>.rccap`, or `<stamp>-<n>.rccap` when another
/// connection already took the name (never truncates a capture being written). Readable by its
/// owner only on Unix: it holds the whole conversation in clear.
fn open_capture(dir: &Path, stamp: u128) -> std::io::Result<(PathBuf, File)> {
    std::fs::create_dir_all(dir)?;
    for n in 0u32.. {
        let path = dir.join(if n == 0 { format!("{stamp}.rccap") } else { format!("{stamp}-{n}.rccap") });
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        match options.open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    unreachable!("a free capture name always exists")
}

fn handle(client: TcpStream, catalog: &Arc<Catalog>, args: &Args) -> std::io::Result<()> {
    let peer = client.peer_addr()?;
    let server = TcpStream::connect(&args.target)?;
    client.set_nodelay(true)?;
    server.set_nodelay(true)?;
    // A capture that cannot start leaves the relay as with --no-save.
    let file = args.out.as_deref().and_then(|dir| {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
        match open_capture(dir, stamp) {
            Ok((path, file)) => {
                eprintln!("{peer}: recording to {}", path.display());
                Some(file)
            }
            Err(e) => {
                eprintln!("{peer}: no recording ({}: {e}), relay kept", dir.display());
                None
            }
        }
    });
    let session = session::new_session(file);

    let (ended, ends) = mpsc::channel();
    let relay = |src: &TcpStream, dst: &TcpStream, dir| {
        let (src, dst) = (src.try_clone()?, dst.try_clone()?);
        let (session, catalog, verbose, ended) = (session.clone(), catalog.clone(), args.verbose, ended.clone());
        thread::Builder::new().spawn(move || {
            let _ = ended.send(pump(src, dst, dir, &session, &catalog, verbose));
        })
    };
    let started = relay(&client, &server, Dir::ToServer).and_then(|_| relay(&server, &client, Dir::ToClient));
    drop(ended);
    if started.is_ok() {
        // Both directions have to end normally, or either one has to break.
        while ends.recv() == Ok(End::Normal) {}
    }
    // After a reset or a dead peer, the other relay could wait forever on a peer that keeps its
    // side open without sending anything: both sockets are closed entirely. Unix wakes the blocked
    // receive, Windows does not, so that relay is not joined: its thread ends when its peer closes,
    // and the recording is finished without it.
    let _ = client.shutdown(Shutdown::Both);
    let _ = server.shutdown(Shutdown::Both);

    let mut s = session.lock().unwrap_or_else(|p| p.into_inner());
    s.finish();
    eprintln!("{peer} finished: {}", s.report(catalog));
    started.map(drop)
}

/// How one direction of the relay ended.
#[derive(Debug, PartialEq, Eq)]
enum End {
    /// The source closed its side; the other direction may still answer.
    Normal,
    /// Read or write error: the connection is over in both directions.
    Broken,
}

/// Relays `src` to `dst`. Each batch read is first decoded (updating the phase and the
/// compression), then forwarded unchanged. A normal end is passed on as a half-close; after an
/// error, closing the sockets is left to the caller.
fn pump(mut src: TcpStream, mut dst: TcpStream, dir: Dir, session: &Session, catalog: &Catalog, verbose: bool) -> End {
    let mut decoder = FrameDecoder::new();
    let mut threshold = None;
    let mut decoding = true;
    let mut buf = vec![0u8; 64 * 1024];
    let mut packet = Vec::new();
    loop {
        let n = match src.read(&mut buf) {
            Ok(0) => {
                let _ = dst.shutdown(Shutdown::Write);
                return End::Normal;
            }
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return End::Broken,
        };
        if decoding {
            decoder.push(&buf[..n]);
            let mut s = session.lock().unwrap_or_else(|p| p.into_inner());
            loop {
                if s.threshold != threshold {
                    threshold = s.threshold;
                    if let Some(t) = threshold {
                        decoder.set_compression(t);
                    }
                }
                match decoder.next_packet(&mut packet) {
                    Ok(true) => {
                        if let Err(e) = s.on_packet(catalog, dir, &packet, verbose) {
                            eprintln!("{}: decoding stopped ({e}), relay kept", dir.arrow());
                            decoding = false;
                            break;
                        }
                    }
                    Ok(false) => break,
                    Err(e) => {
                        eprintln!("{}: unreadable frame ({e}), relay kept", dir.arrow());
                        decoding = false;
                        break;
                    }
                }
            }
        }
        if dst.write_all(&buf[..n]).is_err() {
            return End::Broken;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Anti-hang guard only: every wait below normally ends at once.
    const GUARD: Duration = Duration::from_secs(120);

    fn scratch(name: &str) -> PathBuf {
        let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-capture-{name}-{}", std::process::id())));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn args(list: &[&str], re_dir: Option<&str>) -> Result<Args, String> {
        parse_args(list.iter().map(|s| (*s).to_owned()), re_dir.map(PathBuf::from))
    }

    /// A proxy between a test client and a test server: (client, server side, end of `handle`).
    fn proxy(out: Option<PathBuf>) -> (TcpStream, TcpStream, mpsc::Receiver<std::io::Result<()>>) {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_addr = listener.local_addr().unwrap();
        let args = Args {
            listen: String::new(),
            target: server.local_addr().unwrap().to_string(),
            packets: PathBuf::new(),
            out,
            verbose: false,
        };
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let (client, _) = listener.accept().unwrap();
            let _ = tx.send(handle(client, &Arc::new(Catalog::for_tests()), &args));
        });
        let client = TcpStream::connect(proxy_addr).unwrap();
        let (server_side, _) = server.accept().unwrap();
        for s in [&client, &server_side] {
            s.set_read_timeout(Some(GUARD)).unwrap();
        }
        (client, server_side, rx)
    }

    #[test]
    fn no_default_capture_folder_without_localappdata() {
        let err = args(&[], None).err().expect("a default folder relative to the current one");
        assert!(err.contains("--packets"), "{err}");
        let err = args(&["--packets", "p.json"], None).err().expect("a default capture folder");
        assert!(err.contains("--out"), "{err}");
        assert!(args(&["--packets", "p.json", "--no-save"], None).unwrap().out.is_none());
        let a = args(&["--packets", "p.json", "--out", "caps"], None).unwrap();
        assert_eq!(a.out, Some(PathBuf::from("caps")));
        let a = args(&[], Some("base")).unwrap();
        assert_eq!(a.out, Some(Path::new("base").join("captures")));
        assert!(args(&["--out", "caps", "--no-save"], Some("base")).unwrap().out.is_none());
        assert_eq!(args(&["--no-save", "--out", "caps"], Some("base")).unwrap().out, Some(PathBuf::from("caps")));
    }

    #[test]
    fn each_connection_gets_its_own_capture_file() {
        let dir = scratch("names");
        let (first, mut file) = open_capture(&dir, 42).unwrap();
        file.write_all(b"first connection").unwrap();
        let (second, _) = open_capture(&dir, 42).unwrap();
        assert_ne!(first, second);
        assert_eq!(std::fs::read(&first).unwrap(), b"first connection");
        #[cfg(unix)]
        for path in [&first, &second] {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(path).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn the_relay_goes_on_when_the_capture_cannot_start() {
        let dir = scratch("blocked");
        let blocker = dir.join("a-file");
        std::fs::write(&blocker, b"").unwrap();
        let (mut client, mut server, done) = proxy(Some(blocker.join("captures")));
        client.write_all(b"ping").unwrap();
        let mut got = [0u8; 4];
        server.read_exact(&mut got).expect("bytes relayed to the server");
        assert_eq!(&got, b"ping");
        drop((client, server));
        done.recv_timeout(GUARD).expect("handle ended").unwrap();
    }

    #[test]
    fn a_reset_ends_the_relay_even_when_the_other_peer_stays_silent() {
        let dir = scratch("reset");
        let (mut client, mut server, done) = proxy(Some(dir.clone()));
        // One frame (length 1, id 0), too small to leave the capture buffer before the end.
        client.write_all(&[1, 0]).unwrap();
        server.read_exact(&mut [0u8; 2]).unwrap();
        server.write_all(b"hello").unwrap();
        // Once bytes reach the client, closing it without reading them sends a reset.
        client.peek(&mut [0u8; 1]).unwrap();
        drop(client);
        // The server keeps its socket open and sends nothing: only the proxy can end the relay.
        done.recv_timeout(GUARD).expect("relay still waiting on the silent server").unwrap();
        assert_eq!(server.read(&mut [0u8; 1]).unwrap(), 0, "server side closed by the proxy");
        let capture = std::fs::read_dir(&dir).unwrap().next().expect("a capture file").unwrap().path();
        // Header, then time (8), direction, phase, length and the packet itself.
        assert_eq!(std::fs::read(capture).unwrap().len(), session::MAGIC.len() + 8 + 1 + 1 + 1 + 1);
    }

    #[test]
    fn a_normal_end_of_one_side_lets_the_late_answer_through() {
        let (mut client, mut server, done) = proxy(None);
        client.shutdown(Shutdown::Write).unwrap();
        assert_eq!(server.read(&mut [0u8; 1]).unwrap(), 0, "half-close passed on");
        server.write_all(b"late").unwrap();
        drop(server);
        let mut got = Vec::new();
        client.read_to_end(&mut got).unwrap();
        assert_eq!(got, b"late");
        done.recv_timeout(GUARD).expect("handle ended").unwrap();
    }
}
