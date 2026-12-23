//! Voice of the narrator (`docs/specs/narrator.md` § 1): the speech synthesis of the system, the
//! same one as the game's. Windows: its classic synthesis with the user's default voice. Linux: the
//! `flite` library and its `kal16` voice, looked up when the voice starts. Elsewhere, and when the
//! system has none: no voice.
//!
//! The voice lives on its own thread and takes its orders from a channel: nothing here makes the
//! caller wait, except [`Speech::wait_available`].

// The voices of the system are reached through COM and through C functions: FFI only.
#![allow(unsafe_code)]

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use crossbeam_channel::{Receiver, Sender, unbounded};

enum Order {
    /// Text, whether it cuts what is being said, volume in [0, 1], batch it belongs to.
    Say(String, bool, f32, u64),
    Clear,
}

/// A voice. Dropped, it stops talking and is given back to the system.
pub struct Speech {
    orders: Sender<Order>,
    /// Whether the system gave a voice, once known.
    found: Arc<OnceLock<bool>>,
    /// Rank of the last silence asked for: the pieces of an older batch are not begun.
    batch: Arc<AtomicU64>,
}

impl Speech {
    /// Starts looking for the voice of the system, on a thread of its own.
    pub fn start() -> Speech {
        Self::start_with(system::Voice::new)
    }

    fn start_with<V: Voice>(open: impl FnOnce() -> Option<V> + Send + 'static) -> Speech {
        let (orders, rx) = unbounded();
        let (found, batch) = (Arc::new(OnceLock::new()), Arc::new(AtomicU64::new(0)));
        let (ready, last) = (found.clone(), batch.clone());
        let thread = std::thread::Builder::new().name("narrator".into()).spawn(move || {
            let voice = open();
            let _ = ready.set(voice.is_some());
            if let Some(mut voice) = voice {
                serve(&mut voice, &rx, &last);
            }
        });
        if thread.is_err() {
            let _ = found.set(false);
        }
        Speech { orders, found, batch }
    }

    /// The system has a voice; false as long as the answer is not known.
    pub fn available(&self) -> bool {
        self.found.get() == Some(&true)
    }

    /// [`Self::available`], waiting for the answer.
    pub fn wait_available(&self) -> bool {
        *self.found.wait()
    }

    /// Says a text after what is already waiting, or at once in its place (`interrupt`). `volume`
    /// in [0, 1], for this text on.
    pub fn say(&self, text: String, interrupt: bool, volume: f32) {
        if interrupt {
            self.batch.fetch_add(1, Ordering::AcqRel);
        }
        let _ = self.orders.send(Order::Say(text, interrupt, volume, self.batch.load(Ordering::Acquire)));
    }

    /// Silence: what is being said and what is waiting are given up.
    pub fn clear(&self) {
        self.batch.fetch_add(1, Ordering::AcqRel);
        let _ = self.orders.send(Order::Clear);
    }
}

/// What a voice of the system does with an order, on the thread of the voice.
trait Voice {
    /// `current`: whether the text still has to be said (no silence was asked since).
    fn say(&mut self, text: &str, interrupt: bool, volume: f32, current: &dyn Fn() -> bool);
    fn clear(&mut self);
}

fn serve(voice: &mut dyn Voice, orders: &Receiver<Order>, last: &AtomicU64) {
    for order in orders {
        match order {
            Order::Say(text, interrupt, volume, batch) => {
                voice.say(&text, interrupt, volume, &|| last.load(Ordering::Acquire) == batch);
            }
            Order::Clear => voice.clear(),
        }
    }
}

/// Pieces of a text said one by one by the voice of Linux: cut at the punctuation, blank ones left
/// out.
#[cfg(any(target_os = "linux", test))]
fn pieces(text: &str) -> impl Iterator<Item = &str> {
    text.split([',', '.', ':', ';', '/', '"', '(', ')', '[', ']', '{', '}', '!', '?', '\\'])
        .filter(|p| !p.trim().is_empty())
}

#[cfg(windows)]
mod system {
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::Media::Speech::{ISpVoice, SPF_ASYNC, SPF_IS_NOT_XML, SPF_PURGEBEFORESPEAK, SpVoice};
    use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
    use windows_core::{HSTRING, w};

    pub(super) struct Voice(ISpVoice);

    impl Voice {
        /// The user's default voice, from the thread that will use it.
        pub(super) fn new() -> Option<Voice> {
            // SAFETY: plain COM calls on this thread; the interface is kept in the returned value.
            unsafe {
                let init = CoInitializeEx(None, COINIT_MULTITHREADED);
                if init.is_err() && init != RPC_E_CHANGED_MODE {
                    return None;
                }
                CoCreateInstance(&SpVoice, None, CLSCTX_ALL).ok().map(Voice)
            }
        }
    }

    impl super::Voice for Voice {
        /// Spoken in the background; the text is never read as markup (a chat message may hold
        /// angle brackets).
        fn say(&mut self, text: &str, interrupt: bool, volume: f32, _: &dyn Fn() -> bool) {
            let purge = if interrupt { SPF_PURGEBEFORESPEAK.0 } else { 0 };
            let flags = (SPF_ASYNC.0 | SPF_IS_NOT_XML.0 | purge) as u32;
            // SAFETY: the interface is alive and the voice copies the text before returning.
            unsafe {
                let _ = self.0.SetVolume((volume * 100.0) as u16);
                let _ = self.0.Speak(&HSTRING::from(text), flags, None);
            }
        }

        fn clear(&mut self) {
            let mut skipped = 0;
            // SAFETY: the interface is alive, `skipped` outlives the call.
            unsafe {
                let _ = self.0.Skip(w!("Sentence"), i32::MAX, &mut skipped);
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod system {
    use std::ffi::{CStr, CString, c_char, c_int, c_void};

    type Ptr = *mut c_void;

    unsafe extern "C" {
        fn dlopen(name: *const c_char, flags: c_int) -> Ptr;
        fn dlsym(library: Ptr, name: *const c_char) -> Ptr;
    }

    const RTLD_LAZY: c_int = 1;
    const RTLD_GLOBAL: c_int = 0x100;

    /// The system's library of one of these names, the first found; never closed.
    fn open(names: [&CStr; 2]) -> Option<Ptr> {
        // SAFETY: valid names; the initialisers of the library are those of an installed package.
        names.into_iter().map(|n| unsafe { dlopen(n.as_ptr(), RTLD_LAZY | RTLD_GLOBAL) }).find(|l| !l.is_null())
    }

    /// Functions of `flite` used here.
    pub(super) struct Voice {
        voice: Ptr,
        synth_text: unsafe extern "C" fn(*const c_char, Ptr) -> Ptr,
        utt_wave: unsafe extern "C" fn(Ptr) -> Ptr,
        wave_rescale: unsafe extern "C" fn(Ptr, c_int),
        play_wave: unsafe extern "C" fn(Ptr) -> c_int,
        delete_utterance: unsafe extern "C" fn(Ptr),
    }

    impl Voice {
        /// The `kal16` voice, or `None` without the packages of the system.
        pub(super) fn new() -> Option<Voice> {
            let flite = open([c"libflite.so", c"libflite.so.1"])?;
            let kal16 = open([c"libflite_cmu_us_kal16.so", c"libflite_cmu_us_kal16.so.1"])?;
            // SAFETY: the functions have these types in the library's own header, and the libraries
            // stay loaded; the voice is used from this thread only.
            unsafe {
                let find = |library: Ptr, name: &CStr| Some(dlsym(library, name.as_ptr())).filter(|f| !f.is_null());
                let init: unsafe extern "C" fn() -> c_int = std::mem::transmute(find(flite, c"flite_init")?);
                let register: unsafe extern "C" fn(*const c_char) -> Ptr =
                    std::mem::transmute(find(kal16, c"register_cmu_us_kal16")?);
                let found = Voice {
                    voice: std::ptr::null_mut(),
                    synth_text: std::mem::transmute::<Ptr, unsafe extern "C" fn(*const c_char, Ptr) -> Ptr>(find(
                        flite,
                        c"flite_synth_text",
                    )?),
                    utt_wave: std::mem::transmute::<Ptr, unsafe extern "C" fn(Ptr) -> Ptr>(find(flite, c"utt_wave")?),
                    wave_rescale: std::mem::transmute::<Ptr, unsafe extern "C" fn(Ptr, c_int)>(find(
                        flite,
                        c"cst_wave_rescale",
                    )?),
                    play_wave: std::mem::transmute::<Ptr, unsafe extern "C" fn(Ptr) -> c_int>(find(
                        flite,
                        c"play_wave",
                    )?),
                    delete_utterance: std::mem::transmute::<Ptr, unsafe extern "C" fn(Ptr)>(find(
                        flite,
                        c"delete_utterance",
                    )?),
                };
                if init() != 0 {
                    return None;
                }
                let voice = register(std::ptr::null());
                (!voice.is_null()).then_some(Voice { voice, ..found })
            }
        }
    }

    impl super::Voice for Voice {
        /// Piece after piece: a silence lets the piece being said end and drops the others.
        fn say(&mut self, text: &str, _: bool, volume: f32, current: &dyn Fn() -> bool) {
            for piece in super::pieces(text) {
                if !current() {
                    return;
                }
                let Ok(piece) = CString::new(piece) else { continue };
                // SAFETY: functions and voice of the loaded library; the wave belongs to the
                // utterance, freed last.
                unsafe {
                    let utterance = (self.synth_text)(piece.as_ptr(), self.voice);
                    if utterance.is_null() {
                        continue;
                    }
                    let wave = (self.utt_wave)(utterance);
                    if !wave.is_null() {
                        (self.wave_rescale)(wave, (volume * 65536.0) as c_int);
                        (self.play_wave)(wave);
                    }
                    (self.delete_utterance)(utterance);
                }
            }
        }

        /// Nothing waits inside the library: the pieces left are dropped in `say`.
        fn clear(&mut self) {}
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod system {
    pub(super) enum Voice {}

    impl Voice {
        pub(super) fn new() -> Option<Voice> {
            None
        }
    }

    impl super::Voice for Voice {
        fn say(&mut self, _: &str, _: bool, _: f32, _: &dyn Fn() -> bool) {}

        fn clear(&mut self) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A voice that writes down what it is asked, piece by piece, after waiting for its turn.
    struct Notes {
        said: Sender<String>,
        turn: Receiver<()>,
    }

    impl Voice for Notes {
        fn say(&mut self, text: &str, interrupt: bool, volume: f32, current: &dyn Fn() -> bool) {
            let _ = self.turn.recv();
            for p in pieces(text) {
                if !current() {
                    let _ = self.said.send(format!("dropped {p}"));
                    return;
                }
                let _ = self.said.send(format!("{p}|{interrupt}|{volume}"));
            }
        }

        fn clear(&mut self) {
            let _ = self.said.send("clear".into());
        }
    }

    fn notes() -> (Speech, Sender<()>, Receiver<String>) {
        let ((said, heard), (go, turn)) = (unbounded(), unbounded());
        (Speech::start_with(move || Some(Notes { said, turn })), go, heard)
    }

    #[test]
    fn a_text_is_cut_at_the_punctuation() {
        let cut = |s| pieces(s).collect::<Vec<_>>();
        assert_eq!(cut("<Zoé> hi, there... (all) \"of\\you\""), ["<Zoé> hi", " there", "all", "of", "you"]);
        assert_eq!(cut(" . ;! "), Vec::<&str>::new());
        assert_eq!(cut("a/b[c]{d}e:f?g;h"), ["a", "b", "c", "d", "e", "f", "g", "h"]);
        assert_eq!(cut("Options-menu, 'quoted'"), ["Options-menu", " 'quoted'"]);
    }

    /// Texts are said in order; one that interrupts, or a silence, drops those still waiting.
    #[test]
    fn an_interruption_drops_what_was_waiting() {
        let (speech, go, heard) = notes();
        assert!(speech.wait_available() && speech.available());
        speech.say("one".into(), false, 1.0);
        speech.say("two".into(), false, 0.5);
        speech.say("now".into(), true, 0.25);
        for _ in 0..3 {
            let _ = go.send(());
        }
        let next = || heard.recv().expect("voice alive");
        assert_eq!([next(), next(), next()], ["dropped one", "dropped two", "now|true|0.25"]);
        speech.say("three".into(), false, 1.0);
        speech.clear();
        speech.say("four".into(), false, 1.0);
        let _ = (go.send(()), go.send(()));
        assert_eq!([next(), next(), next()], ["dropped three", "clear", "four|false|1"]);
    }

    /// Without a voice, nothing is available and the orders are lost without a failure.
    #[test]
    fn no_voice() {
        let speech = Speech::start_with(|| None::<Notes>);
        assert!(!speech.wait_available() && !speech.available());
        speech.say("lost".into(), true, 1.0);
        speech.clear();
    }

    /// The voice of this machine takes orders (volume 0: nothing is heard).
    #[test]
    #[ignore = "needs a voice on the machine"]
    fn the_voice_of_the_system_answers() {
        let speech = Speech::start();
        assert!(speech.wait_available(), "no voice on this machine");
        speech.say("Narrator: <b>all</b>".into(), false, 0.0);
        speech.say("again".into(), true, 0.0);
        speech.clear();
    }
}
