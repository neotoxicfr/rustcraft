//! Screenshot (key `key.screenshot`, F2): window image as PNG in
//! `<game folder>/screenshots/<date>_<time>.png` (local time, `_2`, `_3`… if the name is
//! taken), written off the render thread, then message "screenshot.success" with the underlined name
//! that opens the file on click (or "screenshot.failure").
#![allow(unsafe_code)]

use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use rc_text::{Arg, ClickEvent, Component};

use crate::App;

/// Write results waiting to be announced (write thread → tick).
static DONE: Mutex<Vec<Result<PathBuf, String>>> = Mutex::new(Vec::new());

/// Captures being written, and the signal of each end.
static WRITING: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

/// Longest wait for the captures being written when the game closes (the game's own limit).
const CLOSING_WAIT: Duration = Duration::from_secs(3);

/// One capture being written, until dropped (a writer that panics counts as done too).
pub(crate) struct Writing;

impl Writing {
    pub(crate) fn start() -> Writing {
        *WRITING.0.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        Writing
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        *WRITING.0.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
        WRITING.1.notify_all();
    }
}

/// Waits until every capture handed to [`save`] is written, `limit` at most; true if all are.
pub(crate) fn wait_for_writers(limit: Duration) -> bool {
    let writing = WRITING.0.lock().unwrap_or_else(|e| e.into_inner());
    let (left, _) = WRITING.1.wait_timeout_while(writing, limit, |n| *n > 0).unwrap_or_else(|e| e.into_inner());
    *left == 0
}

/// Local time (year, month, day, hour, minute, second).
pub(crate) fn local_now() -> (u16, u16, u16, u16, u16, u16) {
    #[cfg(windows)]
    {
        #[repr(C)]
        #[derive(Default)]
        struct SystemTime {
            year: u16,
            month: u16,
            day_of_week: u16,
            day: u16,
            hour: u16,
            minute: u16,
            second: u16,
            millis: u16,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetLocalTime(t: *mut SystemTime);
        }
        let mut t = SystemTime::default();
        // SAFETY: the structure has the expected layout and lives during the call.
        unsafe { GetLocalTime(&mut t) };
        (t.year, t.month, t.day, t.hour, t.minute, t.second)
    }
    #[cfg(not(windows))]
    {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let secs = now + rc_sim::storage::local_offset_secs();
        let (y, m, d) = crate::stack::civil(secs.div_euclid(86_400));
        let r = secs.rem_euclid(86_400);
        (y as u16, m as u16, d as u16, (r / 3600) as u16, (r / 60 % 60) as u16, (r % 60) as u16)
    }
}

/// First free name `yyyy-MM-dd_HH.mm.ss[_n].png` in the folder.
pub fn free_name(dir: &Path, stamp: (u16, u16, u16, u16, u16, u16)) -> PathBuf {
    let (y, mo, d, h, mi, s) = stamp;
    let base = format!("{y:04}-{mo:02}-{d:02}_{h:02}.{mi:02}.{s:02}");
    (1..)
        .map(|n| dir.join(if n == 1 { format!("{base}.png") } else { format!("{base}_{n}.png") }))
        .find(|p| !p.exists())
        .unwrap_or_else(|| dir.join(format!("{base}.png")))
}

/// [`save`] under the first free name of the folder at this instant: like the game, a screenshot is
/// named once its pixels are there, not when the key is pressed.
pub fn save_in(
    folder: &Path,
    pixels: impl FnOnce() -> Result<Vec<u8>, String> + Send + 'static,
    row: usize,
    w: u32,
    h: u32,
    bgra: bool,
) {
    save(free_name(folder, local_now()), pixels, row, w, h, bgra);
}

/// Pixels read from the surface (rows of `row` bytes, BGRA or RGBA) → opaque PNG, read and encoded
/// on another thread. The file is created before returning, which takes its name: a second capture
/// of the same second gets the next one even while the first is still being encoded.
pub fn save(
    path: PathBuf,
    pixels: impl FnOnce() -> Result<Vec<u8>, String> + Send + 'static,
    row: usize,
    w: u32,
    h: u32,
    bgra: bool,
) -> std::thread::JoinHandle<()> {
    let file = std::fs::File::create(&path);
    let writing = Writing::start();
    std::thread::spawn(move || {
        let encoded = |f| pixels().and_then(|data| encode(f, &data, row, w, h, bgra).map_err(|e| e.to_string()));
        let res = file.map_err(|e| e.to_string()).and_then(encoded).map(|()| path);
        if let Ok(mut d) = DONE.lock() {
            d.push(res);
        }
        drop(writing);
    })
}

fn encode(file: std::fs::File, data: &[u8], row: usize, w: u32, h: u32, bgra: bool) -> std::io::Result<()> {
    let mut px = Vec::with_capacity(w as usize * h as usize * 4);
    for y in 0..h as usize {
        for p in data[y * row..y * row + w as usize * 4].as_chunks::<4>().0 {
            let (r, b) = if bgra { (p[2], p[0]) } else { (p[0], p[2]) };
            px.extend_from_slice(&[r, p[1], b, 0xFF]);
        }
    }
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut wr = enc.write_header().map_err(std::io::Error::other)?;
    wr.write_image_data(&px).map_err(std::io::Error::other)?;
    wr.finish().map_err(std::io::Error::other)
}

/// Game message for a successful capture: underlined name, click = open the file.
fn success(path: &Path) -> Component {
    let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    Component::translate("screenshot.success", vec![Arg::Component(open_file_link(name, path))])
}

/// Underlined `shown`, whose click opens the file or the folder `path`.
pub(crate) fn open_file_link(shown: String, path: &Path) -> Component {
    let mut link = Component::text(shown);
    link.style.underlined = Some(true);
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    link.style.click = Some(std::sync::Arc::new(ClickEvent {
        action: "open_file".into(),
        value: abs.to_string_lossy().into_owned(),
        nbt: None,
    }));
    link
}

impl App {
    /// Capture key: the current frame is copied at the end of its render and read by a later one
    /// (`render/capture.rs`).
    pub(crate) fn take_screenshot(&mut self) {
        let dir = crate::servers::game_dir().join("screenshots");
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.screenshot_message(Err(e.to_string()));
            return;
        }
        if let Some(r) = &mut self.renderer {
            r.request_screenshot(dir);
        }
    }

    /// The game closes: the last screenshots are written first, as the game does.
    pub(crate) fn finish_screenshots(&mut self) {
        if let Some(r) = &mut self.renderer {
            r.finish_screenshots();
        }
        if !wait_for_writers(CLOSING_WAIT) {
            eprintln!("screenshot: still being written, given up");
        }
    }

    /// Captures written since the last tick: message in the chat.
    pub(crate) fn screenshot_poll(&mut self) {
        let done = match DONE.lock() {
            Ok(mut d) if !d.is_empty() => std::mem::take(&mut *d),
            _ => return,
        };
        for r in done {
            self.screenshot_message(r);
        }
    }

    fn screenshot_message(&mut self, r: Result<PathBuf, String>) {
        let c = match &r {
            Ok(p) => success(p),
            Err(e) => Component::translate("screenshot.failure", vec![Arg::Text(e.clone())]),
        };
        match &r {
            Ok(p) => eprintln!("screenshot: {}", p.display()),
            Err(e) => eprintln!("screenshot failed: {e}"),
        }
        self.chat.add_client(c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_game_and_skip_taken_ones() {
        let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-shot-{}", std::process::id())));
        std::fs::create_dir_all(&dir).unwrap();
        let t = (2026, 10, 12, 9, 5, 3);
        let a = free_name(&dir, t);
        assert_eq!(a.file_name().unwrap(), "2026-10-12_09.05.03.png");
        std::fs::write(&a, b"x").unwrap();
        assert_eq!(free_name(&dir, t).file_name().unwrap(), "2026-10-12_09.05.03_2.png");
        // Readable PNG, channels put back in order.
        let p = dir.join("t.png");
        let row = 256;
        let mut data = vec![0u8; row * 2];
        data[..4].copy_from_slice(&[10, 20, 30, 0]);
        encode(std::fs::File::create(&p).unwrap(), &data, row, 1, 2, true).unwrap();
        let dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&p).unwrap()));
        let mut r = dec.read_info().unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        r.next_frame(&mut buf).unwrap();
        assert_eq!(&buf[..4], &[30, 20, 10, 255]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two captures in the same second, the second asked for while the first is being encoded: two
    /// files. The old code created the file on the encoding thread, so both took the same name and
    /// the second image erased the first.
    #[test]
    fn a_name_is_taken_as_soon_as_its_capture_is_saved() {
        let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-shot-names-{}", std::process::id())));
        std::fs::create_dir_all(&dir).unwrap();
        let t = (2026, 10, 12, 9, 5, 3);
        let (w, h) = (1024u32, 1024u32);
        let row = w as usize * 4;
        let mut encoders = Vec::new();
        for n in 1..=3 {
            let name = free_name(&dir, t);
            let expected =
                if n == 1 { "2026-10-12_09.05.03.png".into() } else { format!("2026-10-12_09.05.03_{n}.png") };
            assert_eq!(name.file_name().unwrap().to_str(), Some(expected.as_str()));
            encoders.push(save(name, move || Ok(vec![n; row * h as usize]), row, w, h, false));
        }
        for e in encoders {
            e.join().unwrap();
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3);
    }

    /// Closing right after F2: the file being written is waited for (it used to be cut short). The
    /// writer is held back by a channel, so the first answer does not depend on its speed.
    #[test]
    fn closing_waits_for_the_file_being_written() {
        let dir = rc_testdata::scratch(std::env::temp_dir().join(format!("rc-shot-close-{}", std::process::id())));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("last.png");
        let (go, held) = std::sync::mpsc::channel::<()>();
        let pixels = move || {
            held.recv().map_err(|e| e.to_string())?;
            Ok(vec![7; 256 * 2])
        };
        save(path.clone(), pixels, 256, 64, 2, false);
        assert!(!wait_for_writers(Duration::ZERO), "a file still being written is not waited for");
        go.send(()).unwrap();
        // The limit only matters if the writer never ends.
        assert!(wait_for_writers(Duration::from_secs(600)));
        let dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&path).unwrap()));
        assert_eq!(dec.read_info().unwrap().info().size(), (64, 2));
    }
}
