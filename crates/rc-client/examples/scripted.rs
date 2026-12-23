//! The player of `rc_client::scripted` for a server which is not a Rust program
//! (`tools/compare/README.md`):
//!
//! ```text
//! scripted play NAME       a session, over the standard input and output
//! scripted fields RECORD   fields of the packets of a record whose lines are listed on the input
//! scripted types           every type of packet of the game: phase, way and name
//! ```
//!
//! `play` answers each request of the server before it reads the next one. A request: a letter, a
//! length on four bytes, that many bytes. `b`: bytes the server sends; `t`: one tick of the client;
//! `l`: what the player does from now on. An answer: `k` or `e` (then the lines are the error), the
//! lines for the record (length and text), the bytes for the server (length and bytes).

use std::io::{BufRead, BufWriter, Read, Write};
use std::sync::Arc;

use rc_client::scripted::{Player, write_fields};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let data = Arc::new(rc_testdata::version_data().expect("version data: see docs/development.md"));
    let done = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["play", name] => play(name, &data),
        ["fields", record] => fields(record, &data),
        ["types"] => types(&data),
        _ => Err("scripted play NAME | scripted fields RECORD | scripted types".into()),
    };
    if let Err(e) = done {
        eprintln!("scripted: {e}");
        std::process::exit(1);
    }
}

fn play(name: &str, data: &Arc<rc_data::VersionData>) -> Result<(), String> {
    let mut player = Player::new(name, data)?;
    let (mut input, mut out) = (std::io::stdin().lock(), std::io::stdout().lock());
    loop {
        let mut head = [0; 5];
        // The end of the input is the end of the session.
        if input.read_exact(&mut head).is_err() {
            return Ok(());
        }
        let mut payload = vec![0; u32::from_be_bytes([head[1], head[2], head[3], head[4]]) as usize];
        input.read_exact(&mut payload).map_err(|e| e.to_string())?;
        let done = match head[0] {
            b'b' => player.receive(&payload).map(|lines| (lines, Vec::new())),
            b't' => player.tick(),
            b'l' => player.act(&String::from_utf8_lossy(&payload)).map(|()| Default::default()),
            _ => Err("unknown request".into()),
        };
        let (kind, lines, bytes) = match done {
            Ok((lines, bytes)) => (b'k', lines, bytes),
            Err(e) => (b'e', e, Vec::new()),
        };
        let mut answer = vec![kind];
        for part in [lines.as_bytes(), &bytes] {
            answer.extend_from_slice(&(part.len() as u32).to_be_bytes());
            answer.extend_from_slice(part);
        }
        out.write_all(&answer).and_then(|()| out.flush()).map_err(|e| e.to_string())?;
    }
}

fn fields(record: &str, data: &Arc<rc_data::VersionData>) -> Result<(), String> {
    let text = std::fs::read_to_string(record).map_err(|e| format!("{record}: {e}"))?;
    let wanted: Result<Vec<usize>, String> = std::io::stdin()
        .lock()
        .lines()
        .map(|l| l.map_err(|e| e.to_string())?.trim().parse().map_err(|_| "a number of line a line expected".into()))
        .collect();
    let mut wanted = wanted?;
    wanted.sort_unstable();
    write_fields(&text, |line| wanted.binary_search(&line).is_ok(), data, &mut BufWriter::new(std::io::stdout().lock()))
}

fn types(data: &rc_data::VersionData) -> Result<(), String> {
    for p in &data.packets {
        let way = if p.bound == rc_data::Bound::ToClient { '<' } else { '>' };
        println!("{} {way} {}", p.phase.report_key(), p.name.strip_prefix("minecraft:").unwrap_or(&p.name));
    }
    Ok(())
}
