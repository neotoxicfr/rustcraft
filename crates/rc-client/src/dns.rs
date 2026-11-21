//! Minimal DNS SRV query (UDP, recursion desired) to the system's DNS servers.
//! Only used for the `_minecraft._tcp.<host>` redirect (`docs/specs/title-screen-servers.md`
//! § 3.1): the first record returned is taken as is, with no priority/weight sorting.
//! A truncated UDP reply is asked again over TCP, like the game's resolver.

use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, UdpSocket};
use std::time::Duration;

/// Wait time for a reply, per attempt.
const TIMEOUT: Duration = Duration::from_millis(1000);
/// Attempts per DNS server (one retry).
const ATTEMPTS: usize = 2;
const TYPE_SRV: u16 = 33;

/// SRV record: target (with its possible trailing dot, as returned) and port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Srv {
    pub target: String,
    pub port: u16,
}

/// First SRV record of `name`; `None` if none, on error or on timeout.
pub fn lookup_srv(name: &str) -> Option<Srv> {
    let nanos = std::time::SystemTime::UNIX_EPOCH.elapsed().map_or(0, |d| d.subsec_nanos());
    let query_id = (std::process::id() as u16) ^ (nanos >> 7) as u16;
    let query = build_query(query_id, name)?;
    let servers: Vec<SocketAddr> = nameservers().into_iter().map(|ip| SocketAddr::new(ip, 53)).collect();
    lookup_with(&servers, query_id, |s| ask(s, &query), |s| ask_tcp(s, &query, TIMEOUT))
}

/// The query loop, the transports given: UDP attempts per server, in order. A truncated reply
/// (TC bit) is asked again over TCP, from the server that sent it then the following ones; when
/// TCP gives nothing usable, the truncated reply is read as it is (like the game's resolver).
fn lookup_with(
    servers: &[SocketAddr],
    id: u16,
    udp: impl Fn(SocketAddr) -> std::io::Result<Vec<u8>>,
    tcp: impl Fn(SocketAddr) -> std::io::Result<Vec<u8>>,
) -> Option<Srv> {
    for (i, &server) in servers.iter().enumerate() {
        for _ in 0..ATTEMPTS {
            match udp(server) {
                Ok(resp) => {
                    if is_truncated(id, &resp) {
                        let full = (0..servers.len())
                            .map(|j| servers[(i + j) % servers.len()])
                            .find_map(|s| tcp(s).ok().filter(|b| answered(id, b)).and_then(|b| parse_response(id, &b)));
                        if let Some(r) = full {
                            return r;
                        }
                    }
                    if let Some(r) = parse_response(id, &resp) {
                        return r;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut => {}
                Err(_) => break,
            }
        }
    }
    None
}

fn ask(server: SocketAddr, query: &[u8]) -> std::io::Result<Vec<u8>> {
    let bind: SocketAddr = if server.is_ipv4() { ([0, 0, 0, 0], 0).into() } else { ([0u16; 8], 0).into() };
    let sock = UdpSocket::bind(bind)?;
    sock.set_read_timeout(Some(TIMEOUT))?;
    sock.connect(server)?;
    sock.send(query)?;
    let mut buf = vec![0u8; 4096];
    let n = sock.recv(&mut buf)?;
    buf.truncate(n);
    Ok(buf)
}

/// The same query over TCP (message preceded by its 16-bit length), every step bounded by `timeout`.
fn ask_tcp(server: SocketAddr, query: &[u8], timeout: Duration) -> std::io::Result<Vec<u8>> {
    let len = u16::try_from(query.len()).map_err(|_| std::io::ErrorKind::InvalidInput)?;
    let mut sock = TcpStream::connect_timeout(&server, timeout)?;
    sock.set_read_timeout(Some(timeout))?;
    sock.set_write_timeout(Some(timeout))?;
    let mut framed = Vec::with_capacity(query.len() + 2);
    framed.extend_from_slice(&len.to_be_bytes());
    framed.extend_from_slice(query);
    sock.write_all(&framed)?;
    let mut len = [0u8; 2];
    sock.read_exact(&mut len)?;
    let mut buf = vec![0u8; usize::from(u16::from_be_bytes(len))];
    sock.read_exact(&mut buf)?;
    Ok(buf)
}

/// Reply to our query (identifier, response bit) without error, but cut short (TC bit).
fn is_truncated(id: u16, b: &[u8]) -> bool {
    answered(id, b) && b[2] & 0x02 != 0
}

/// Reply to our query (identifier, response bit) with no error code.
fn answered(id: u16, b: &[u8]) -> bool {
    b.len() >= 12 && u16::from_be_bytes([b[0], b[1]]) == id && b[2] & 0x80 != 0 && b[3] & 0x0f == 0
}

/// System DNS servers, without duplicates, in the order of the active interfaces.
fn nameservers() -> Vec<IpAddr> {
    let mut out: Vec<IpAddr> = Vec::new();
    #[cfg(windows)]
    if let Ok(adapters) = ipconfig::get_adapters() {
        for a in adapters.iter().filter(|a| a.oper_status() == ipconfig::OperStatus::IfOperStatusUp) {
            for &ip in a.dns_servers() {
                // IPv6 site-local addresses "fec0:0:0:ffff::n": default values with no server.
                let placeholder = matches!(ip, IpAddr::V6(v6) if v6.segments()[0] == 0xfec0);
                if !placeholder && !out.contains(&ip) {
                    out.push(ip);
                }
            }
        }
    }
    #[cfg(not(windows))]
    if let Ok(conf) = std::fs::read_to_string("/etc/resolv.conf") {
        for line in conf.lines() {
            let mut it = line.split_whitespace();
            if it.next() == Some("nameserver")
                && let Some(ip) = it.next().and_then(|s| s.parse::<IpAddr>().ok())
                && !out.contains(&ip)
            {
                out.push(ip);
            }
        }
    }
    out
}

/// SRV query (class IN); `None` if the name is not encodable (empty label or > 63).
pub(crate) fn build_query(id: u16, name: &str) -> Option<Vec<u8>> {
    let mut q = Vec::with_capacity(name.len() + 18);
    q.extend_from_slice(&id.to_be_bytes());
    q.extend_from_slice(&[0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in name.trim_end_matches('.').split('.') {
        if label.is_empty() || label.len() > 63 {
            return None;
        }
        q.push(label.len() as u8);
        q.extend_from_slice(label.as_bytes());
    }
    q.push(0);
    q.extend_from_slice(&TYPE_SRV.to_be_bytes());
    q.extend_from_slice(&1u16.to_be_bytes());
    Some(q)
}

/// `None`: unusable reply (other identifier, error code, malformed) ⇒ we retry.
/// `Some(None)`: valid reply without SRV (or nonexistent name). `Some(Some(srv))`: first SRV.
/// A truncated reply is read as far as it goes (`lookup_with` first asks it again over TCP).
pub(crate) fn parse_response(id: u16, b: &[u8]) -> Option<Option<Srv>> {
    if b.len() < 12 || u16::from_be_bytes([b[0], b[1]]) != id || b[2] & 0x80 == 0 {
        return None;
    }
    let rcode = b[3] & 0x0f;
    if rcode == 3 {
        return Some(None);
    }
    if rcode != 0 {
        return None;
    }
    let qd = u16::from_be_bytes([b[4], b[5]]);
    let an = u16::from_be_bytes([b[6], b[7]]);
    let mut pos = 12;
    for _ in 0..qd {
        pos = skip_name(b, pos)? + 4;
    }
    for _ in 0..an {
        pos = skip_name(b, pos)?;
        let h = b.get(pos..pos + 10)?;
        let ty = u16::from_be_bytes([h[0], h[1]]);
        let len = u16::from_be_bytes([h[8], h[9]]) as usize;
        let rdata = pos + 10;
        b.get(rdata..rdata + len)?;
        if ty == TYPE_SRV && len >= 7 {
            let port = u16::from_be_bytes([b[rdata + 4], b[rdata + 5]]);
            let target = read_name(b, rdata + 6)?;
            return Some(Some(Srv { target, port }));
        }
        pos = rdata + len;
    }
    Some(None)
}

/// Position after a name (labels, possibly ending with a compression pointer).
fn skip_name(b: &[u8], mut pos: usize) -> Option<usize> {
    loop {
        let len = *b.get(pos)?;
        match len {
            0 => return Some(pos + 1),
            l if l & 0xc0 == 0xc0 => return Some(pos + 2),
            l => pos += 1 + l as usize,
        }
    }
}

/// Decompressed name, with trailing dot (form returned by resolvers: `mc.example.com.`).
fn read_name(b: &[u8], mut pos: usize) -> Option<String> {
    let mut out = String::new();
    let mut jumps = 0;
    loop {
        let len = *b.get(pos)?;
        match len {
            0 => break,
            l if l & 0xc0 == 0xc0 => {
                jumps += 1;
                if jumps > 32 {
                    return None;
                }
                pos = (((l & 0x3f) as usize) << 8) | *b.get(pos + 1)? as usize;
            }
            l => {
                let label = b.get(pos + 1..pos + 1 + l as usize)?;
                out.push_str(std::str::from_utf8(label).ok()?);
                out.push('.');
                pos += 1 + l as usize;
            }
        }
    }
    if out.is_empty() {
        out.push('.');
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reply to the query `q` for `_minecraft._tcp.example.com`: question copied, then an SRV
    /// whose name points to the question (0xc00c) and whose target is "mc" + pointer to
    /// "example.com" (offset 12 + 11 + 5).
    fn srv_reply(q: &[u8]) -> Vec<u8> {
        let mut r = q.to_vec();
        r[2] = 0x81;
        r[3] = 0x80;
        r[7] = 1;
        r.extend_from_slice(&[0xc0, 12, 0, 33, 0, 1, 0, 0, 0, 60]);
        let target = [2, b'm', b'c', 0xc0, 12 + 11 + 5];
        r.extend_from_slice(&((6 + target.len()) as u16).to_be_bytes());
        r.extend_from_slice(&[0, 5, 0, 10, 0x63, 0xdd]);
        r.extend_from_slice(&target);
        r
    }

    fn example_srv() -> Srv {
        Srv { target: "mc.example.com.".into(), port: 25565 }
    }

    #[test]
    fn query_and_compressed_answer() {
        let q = build_query(0x1234, "_minecraft._tcp.example.com").unwrap();
        assert_eq!(&q[12..13], &[10]);
        assert_eq!(&q[q.len() - 4..], &[0, 33, 0, 1]);
        let mut r = srv_reply(&q);
        let srv = parse_response(0x1234, &r).unwrap().unwrap();
        assert_eq!(srv, example_srv());
        assert_eq!(parse_response(0x9999, &r), None);
        r[3] = 0x83;
        assert_eq!(parse_response(0x1234, &r), Some(None));
    }

    /// A truncated UDP reply (more SRV records than 512 bytes hold) is asked again over TCP, from
    /// the server that sent it then the next one; with no TCP answer, the truncated reply is read
    /// as far as it goes.
    #[test]
    fn truncated_reply_is_asked_again_over_tcp() {
        let q = build_query(0x1234, "_minecraft._tcp.example.com").unwrap();
        let servers: [SocketAddr; 2] = [([192, 0, 2, 1], 53).into(), ([192, 0, 2, 2], 53).into()];
        let mut cut = q.clone();
        cut[2] = 0x83;
        cut[3] = 0x80;
        let asked = std::cell::RefCell::new(Vec::new());
        let srv = lookup_with(
            &servers,
            0x1234,
            |_| Ok(cut.clone()),
            |s| {
                asked.borrow_mut().push(s);
                if s == servers[0] { Err(std::io::ErrorKind::ConnectionRefused.into()) } else { Ok(srv_reply(&q)) }
            },
        );
        assert_eq!(srv, Some(example_srv()));
        assert_eq!(*asked.borrow(), servers, "TCP from the server that answered, then the next one");
        let mut cut_with_answer = srv_reply(&q);
        cut_with_answer[2] |= 0x02;
        let srv = lookup_with(
            &servers,
            0x1234,
            |_| Ok(cut_with_answer.clone()),
            |_| Err(std::io::ErrorKind::ConnectionRefused.into()),
        );
        assert_eq!(srv, Some(example_srv()));
    }

    #[test]
    fn tcp_query_is_framed_by_its_length() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let q = build_query(0x4321, "_minecraft._tcp.example.com").unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut len = [0u8; 2];
            s.read_exact(&mut len).unwrap();
            let mut got = vec![0u8; usize::from(u16::from_be_bytes(len))];
            s.read_exact(&mut got).unwrap();
            let reply = srv_reply(&got);
            s.write_all(&(reply.len() as u16).to_be_bytes()).unwrap();
            s.write_all(&reply).unwrap();
            got
        });
        // Anti-hang guard only: the local server answers at once.
        let reply = ask_tcp(addr, &q, Duration::from_secs(120)).unwrap();
        assert_eq!(server.join().unwrap(), q);
        assert_eq!(parse_response(0x4321, &reply), Some(Some(example_srv())));
    }

    #[test]
    fn bad_names() {
        assert!(build_query(1, "a..b").is_none());
        assert!(build_query(1, &"x".repeat(64)).is_none());
    }
}
