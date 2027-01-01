//! Crash reports in the game's format, written to `crash-reports/crash-<date>-client.txt` in the
//! game folder (`-server.txt` for the integrated server): header and randomly drawn remark, time,
//! description, error, then the faulty thread's section and the system details. A single formatter
//! for the panic (any thread, integrated server included), the deliberate F3+C crash and the
//! profiling `system.txt`.

use std::path::PathBuf;
use std::sync::Mutex;

/// Header remarks, chosen by the clock in nanoseconds. Our own wording: the game draws one from
/// a list of its own, which stays out of the repository (clean room).
const COMMENTS: [&str; 20] = [
    "Somebody unwrapped a None.",
    "The borrow checker saw this coming.",
    "That was not in the plan.",
    "A panic, but a polite one.",
    "The blocks are fine. The code, less so.",
    "Not my finest tick.",
    "It compiled, and still.",
    "Well, that went sideways.",
    "Back to the crafting table.",
    "Let us pretend this never happened.",
    "This is why we write tests.",
    "The redstone was innocent.",
    "One more thing for the list.",
    "Stack trace attached, dignity not included.",
    "Nobody expected that, least of all me.",
    "Maybe turn the world off and on again.",
    "The chunk was loaded. The logic was not.",
    "A creeper would have made less mess.",
    "The code does not sleep, but it does stop.",
    "Something, somewhere, returned an Err.",
];

/// Header remarks of the profiler results (our own wording, like `COMMENTS`).
const PROFILE_COMMENTS: [&str; 10] = [
    "Counting every tick so you do not have to.",
    "Fresh numbers, still warm.",
    "Where did all the milliseconds go?",
    "Measured twice, optimised once.",
    "Every frame has a story.",
    "Hot paths ahead.",
    "Benchmarks never lie. Mostly.",
    "Faster than yesterday, hopefully.",
    "The flame graph says hello.",
    "Numbers first, opinions later.",
];

/// Header remarks of the reports on a chunk not read or not written (our own wording too).
const CHUNK_COMMENTS: [&str; 8] = [
    "This chunk went for a walk.",
    "Sixteen by sixteen blocks of regret.",
    "A copy of your world is never a bad idea.",
    "The disk said no.",
    "Some sectors have a mind of their own.",
    "There used to be a hill here.",
    "Handle your region files with care.",
    "Bedrock is hard, storage is harder.",
];

/// Kind of report: header title and remarks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Crash,
    Profile,
    ChunkIo,
}

/// Common header (`---- <title> ----`, remark, empty line); `nanos` draws the remark.
pub fn header(kind: Kind, nanos: u128) -> String {
    let (title, list): (&str, &[&str]) = match kind {
        Kind::Crash => ("Minecraft Crash Report", &COMMENTS),
        Kind::Profile => ("Minecraft Profiler Results", &PROFILE_COMMENTS),
        Kind::ChunkIo => ("Minecraft Chunk IO Error Report", &CHUNK_COMMENTS),
    };
    format!("---- {title} ----\n// {}\n\n", list[(nanos % list.len() as u128) as usize])
}

/// Clock in nanoseconds (draw of the remarks).
pub fn nanos() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())
}

/// Known system details (updated by the application, read by the panic hook).
static SYSTEM: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// System details to attach to the reports (key, value), in display order.
pub fn set_system(lines: Vec<(String, String)>) {
    *SYSTEM.lock().unwrap_or_else(|p| p.into_inner()) = lines;
}

/// Recorded system details.
pub fn system() -> Vec<(String, String)> {
    SYSTEM.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

/// Reported error: description, error text (message then locations), faulty thread.
pub struct Crash<'a> {
    pub title: &'a str,
    pub error: &'a str,
    pub thread: &'a str,
    /// Locations of the thread section (`file:line:column`), from deepest to highest.
    pub at: &'a [String],
}

/// Full text of the report; `time` in the format `yyyy-MM-dd HH:mm:ss`, `nanos` draws the remark.
pub fn format(c: &Crash<'_>, system: &[(String, String)], time: &str, nanos: u128) -> String {
    let mut s = header(Kind::Crash, nanos);
    // The error is a printed trace: it ends with a line break, followed by two others.
    let end = if c.error.ends_with('\n') { "" } else { "\n" };
    s += &format!(
        "Time: {time}\nDescription: {}\n\n{}{end}\n\n\
         A detailed walkthrough of the error, its code path and all known details is as follows:\n{}\n\n",
        c.title,
        c.error,
        "-".repeat(87)
    );
    if !c.at.is_empty() {
        s.push_str(&format!("-- Head --\nThread: {}\nStacktrace:\n", c.thread));
        for a in c.at {
            s.push_str(&format!("\tat {a}\n"));
        }
        s.push('\n');
    }
    s.push_str("-- System Details --\nDetails:");
    for (k, v) in system {
        s.push_str(&format!("\n\t{k}: {v}"));
    }
    s
}

/// File of the report of a crash of `thread`: the integrated server's thread has its own name, like
/// the game's.
fn file_name(stamp: &str, thread: &str) -> String {
    let side = if thread == "singleplayer" { "server" } else { "client" };
    format!("crash-{stamp}-{side}.txt")
}

/// Writes the report of a crash of `thread` into `crash-reports` in the game folder; returns its
/// path.
fn save(text: &str, thread: &str) -> Option<PathBuf> {
    let dir = crate::servers::game_dir().join("crash-reports");
    let path = dir.join(file_name(&crate::debug_keys::file_stamp(), thread));
    std::fs::create_dir_all(&dir).ok()?;
    std::fs::write(&path, text).ok()?;
    Some(path)
}

/// Local time of the report (`yyyy-MM-dd HH:mm:ss`).
pub fn now_text() -> String {
    let (y, m, d, h, mi, s) = crate::screenshot::local_now();
    format!("{y:04}-{m:02}-{d:02} {h:02}:{mi:02}:{s:02}")
}

/// Report written now (current time and remark); returns its path.
pub fn write(c: &Crash<'_>) -> Option<PathBuf> {
    save(&format(c, &system(), &now_text(), nanos()), c.thread)
}

/// Process panic hook (main thread, integrated server, background threads): the
/// "Unexpected error" report is written before the usual message and the stop.
pub fn install_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "Box<dyn Any>".to_owned());
        let at: Vec<String> =
            info.location().map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())).into_iter().collect();
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("unnamed");
        let error = match at.first() {
            Some(a) => format!("panic: {msg}\n\tat {a}"),
            None => format!("panic: {msg}"),
        };
        let crash = Crash { title: "Unexpected error", error: &error, thread: name, at: &at };
        if let Some(p) = write(&crash) {
            eprintln!("crash report: {}", p.display());
        }
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The crash of the integrated server is not filed as the client's.
    #[test]
    fn a_server_crash_has_its_own_file_name() {
        assert_eq!(file_name("2026-12-23_10.00.00", "singleplayer"), "crash-2026-12-23_10.00.00-server.txt");
        assert_eq!(file_name("2026-12-23_10.00.00", "main"), "crash-2026-12-23_10.00.00-client.txt");
    }

    /// Game layout: header, remark, time, description, error, 87-dash line,
    /// thread section then system details with tabs.
    #[test]
    fn report_follows_the_game_layout() {
        let at = ["src/main.rs:10:5".to_owned()];
        let c = Crash { title: "Unexpected error", error: "panic: boom\n\tat src/main.rs:10:5", thread: "main", at: &at };
        let sys = [("Minecraft Version".to_owned(), rc_data::game::VERSION.to_owned()), ("CPUs".to_owned(), "8".to_owned())];
        let text = format(&c, &sys, "2026-10-24 12:00:00", 3);
        let want = format!(
            "---- Minecraft Crash Report ----\n// A panic, but a polite one.\n\n\
             Time: 2026-10-24 12:00:00\nDescription: Unexpected error\n\n\
             panic: boom\n\tat src/main.rs:10:5\n\n\n\
             A detailed walkthrough of the error, its code path and all known details is as follows:\n{}\n\n\
             -- Head --\nThread: main\nStacktrace:\n\tat src/main.rs:10:5\n\n\
             -- System Details --\nDetails:\n\tMinecraft Version: {}\n\tCPUs: 8",
            "-".repeat(87),
            rc_data::game::VERSION
        );
        assert_eq!(text, want);
        assert_eq!(format(&c, &sys, "t", COMMENTS.len() as u128 + 3), text.replace("2026-10-24 12:00:00", "t"));
        let ended = Crash { error: "panic: boom\n\tat src/main.rs:10:5\n", ..c };
        assert_eq!(format(&ended, &sys, "2026-10-24 12:00:00", 3), text, "final line break already present");
        assert_eq!(
            header(Kind::Profile, PROFILE_COMMENTS.len() as u128 + 1),
            "---- Minecraft Profiler Results ----\n// Fresh numbers, still warm.\n\n"
        );
    }
}
