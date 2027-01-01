//! Tracking of a connection: current phase, compression threshold, recording and statistics.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use rc_proto::varint::write_varint;
use rc_proto::{Decode, Reader, VarInt};

use crate::catalog::{Catalog, Dir, Phase, Transition};

/// Header of the capture files.
pub const MAGIC: &[u8; 8] = b"RCCAP\x00\x00\x01";

pub struct Shared {
    pub phase: Phase,
    /// Compression threshold in force; `None` while compression is not enabled.
    pub threshold: Option<i32>,
    /// Threshold announced by the server, in force from the end of the login if it says so there.
    announced: i32,
    compressed: bool,
    /// Count and decompressed bytes per packet; the ids missing from the catalog share one
    /// entry per phase and direction (`UNKNOWN_ID`), so a peer cannot grow it id after id.
    stats: HashMap<(Phase, Dir, i32), (u64, u64)>,
    out: Option<BufWriter<File>>,
    /// First write error of the recording: the file stops there, the counters do not.
    capture_error: Option<String>,
    start: Instant,
    pub protocol: Option<i32>,
}

/// Statistics key of the ids the catalog does not know (the capture keeps their real ids).
const UNKNOWN_ID: i32 = -1;

pub type Session = Arc<Mutex<Shared>>;

pub fn new_session(out: Option<File>) -> Session {
    let mut s = Shared {
        phase: Phase::Handshake,
        threshold: None,
        announced: 0,
        compressed: false,
        stats: HashMap::new(),
        out: out.map(BufWriter::new),
        capture_error: None,
        start: Instant::now(),
        protocol: None,
    };
    if let Some(Err(e)) = s.out.as_mut().map(|w| w.write_all(MAGIC)) {
        s.stop_recording(&e);
    }
    Arc::new(Mutex::new(s))
}

fn phase_code(p: Phase) -> u8 {
    match p {
        Phase::Handshake => 0,
        Phase::Status => 1,
        Phase::Login => 2,
        Phase::Configuration => 3,
        Phase::Play => 4,
    }
}

impl Shared {
    /// Handles a complete packet (id + body) received in direction `dir`.
    /// Updates the state BEFORE the bytes are forwarded: the other end therefore cannot
    /// react before the proxy has changed phase.
    pub fn on_packet(&mut self, catalog: &Catalog, dir: Dir, packet: &[u8], verbose: bool) -> Result<(), String> {
        let mut r = Reader::new(packet);
        let id = VarInt::decode(&mut r).map_err(|e| e.to_string())?.0;
        let phase = self.phase;
        let name = catalog.name(phase, dir, id);
        let entry = self.stats.entry((phase, dir, if name.is_some() { id } else { UNKNOWN_ID })).or_default();
        entry.0 += 1;
        entry.1 += packet.len() as u64;

        if let Some(w) = &mut self.out {
            let mut rec = Vec::with_capacity(packet.len() + 16);
            rec.extend_from_slice(&(self.start.elapsed().as_nanos() as u64).to_le_bytes());
            rec.push(u8::from(dir == Dir::ToServer));
            rec.push(phase_code(phase));
            write_varint(&mut rec, packet.len() as i32);
            rec.extend_from_slice(packet);
            if let Err(e) = w.write_all(&rec) {
                self.stop_recording(&e);
            }
        }

        if verbose {
            let name = name.unwrap_or("?");
            eprintln!(
                "{:>10.3} ms {} {:<13} 0x{id:02x} {name} ({} B)",
                self.start.elapsed().as_secs_f64() * 1e3,
                dir.arrow(),
                phase.report_key(),
                packet.len()
            );
        }

        match catalog.transition(phase, dir, id) {
            Some(Transition::Intention) => {
                let protocol = VarInt::decode(&mut r).map_err(|e| e.to_string())?.0;
                let _address: &str = rc_proto::read_str(&mut r, 1024).map_err(|e| e.to_string())?;
                let _port = u16::decode(&mut r).map_err(|e| e.to_string())?;
                let intent = VarInt::decode(&mut r).map_err(|e| e.to_string())?.0;
                self.protocol = Some(protocol);
                // 1 = status, 2 = login, 3 = transfer (connection coming from another server).
                self.phase = match intent {
                    1 => Phase::Status,
                    2 | 3 => Phase::Login,
                    other => return Err(format!("unknown intent: {other}")),
                };
            }
            Some(Transition::SetupCompression) => {
                self.announced = VarInt::decode(&mut r).map_err(|e| e.to_string())?.0;
            }
            // The options put in force end the packet; compression is bit 1.
            Some(Transition::LoginFinished) => self.compressed = packet.last().is_some_and(|o| o & 2 != 0),
            Some(t @ (Transition::LoginAcknowledged | Transition::ConfigurationAcknowledged)) => {
                self.phase = Phase::Configuration;
                if t == Transition::LoginAcknowledged && self.compressed {
                    self.threshold = Some(self.announced);
                }
            }
            Some(Transition::FinishConfigurationToServer) => self.phase = Phase::Play,
            // The change only happens at the client's acknowledgement.
            Some(Transition::FinishConfigurationToClient | Transition::StartConfiguration) | None => {}
        }
        Ok(())
    }

    /// Writes out and closes the capture file; nothing is recorded afterwards.
    pub fn finish(&mut self) {
        if let Some(Err(e)) = self.out.take().map(|mut w| w.flush()) {
            self.stop_recording(&e);
        }
    }

    /// A write error stops the recording, not the connection; it is told once, then in the report.
    fn stop_recording(&mut self, e: &std::io::Error) {
        self.out = None;
        if self.capture_error.is_none() {
            eprintln!("capture: write failed ({e}), recording stopped, relay kept");
            self.capture_error = Some(e.to_string());
        }
    }

    pub fn report(&self, catalog: &Catalog) -> String {
        let mut rows: Vec<_> = self.stats.iter().collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.1.1));
        let total_bytes: u64 = rows.iter().map(|r| r.1.1).sum();
        let total_count: u64 = rows.iter().map(|r| r.1.0).sum();
        let mut s = format!(
            "{total_count} packets, {:.2} MiB decompressed in {:.1} s (protocol {})\n",
            total_bytes as f64 / 1_048_576.0,
            self.start.elapsed().as_secs_f64(),
            self.protocol.map_or_else(|| "?".into(), |p| p.to_string()),
        );
        if let Some(e) = &self.capture_error {
            s += &format!("  capture INCOMPLETE: the file stops at a write error ({e}), these counts go further\n");
        }
        for ((phase, dir, id), (count, bytes)) in rows.iter().take(25) {
            let name = catalog.name(*phase, *dir, *id).unwrap_or("?");
            s += &format!(
                "  {} {:<13} {:<40} {count:>7} × {:>10.1} KiB\n",
                dir.arrow(),
                phase.report_key(),
                name,
                *bytes as f64 / 1024.0
            );
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(id: i32, body_len: usize) -> Vec<u8> {
        let mut p = Vec::new();
        write_varint(&mut p, id);
        p.resize(p.len() + body_len, 0);
        p
    }

    #[test]
    fn unknown_ids_share_one_counter_per_phase_and_direction() {
        let catalog = Catalog::for_tests();
        let session = new_session(None);
        let mut s = session.lock().unwrap();
        s.phase = Phase::Play;
        for id in 100..300 {
            s.on_packet(&catalog, Dir::ToClient, &packet(id, 1), false).unwrap();
        }
        // A known id (no transition effect in this direction) keeps its own counter.
        s.on_packet(&catalog, Dir::ToClient, &packet(3, 0), false).unwrap();
        assert_eq!(s.stats.len(), 2);
        assert_eq!(s.stats[&(Phase::Play, Dir::ToClient, UNKNOWN_ID)].0, 200);
        assert_eq!(s.stats[&(Phase::Play, Dir::ToClient, 3)], (1, 1));
    }

    #[test]
    fn a_failed_write_marks_the_capture_incomplete() {
        let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-capture-write-{}", std::process::id())));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("read-only.rccap");
        std::fs::write(&path, b"").unwrap();
        let catalog = Catalog::for_tests();
        // A handle opened for reading only: every write reaching the file fails.
        for body in [10, 100_000] {
            let session = new_session(Some(File::open(&path).unwrap()));
            let mut s = session.lock().unwrap();
            s.phase = Phase::Play;
            // The big packet does not fit the buffer and fails here; the small one at the end.
            s.on_packet(&catalog, Dir::ToClient, &packet(3, body), false).unwrap();
            s.finish();
            let report = s.report(&catalog);
            assert!(report.contains("capture INCOMPLETE"), "body {body}: {report}");
            assert!(report.starts_with("1 packets"), "the relay counts every packet: {report}");
        }
    }
}
