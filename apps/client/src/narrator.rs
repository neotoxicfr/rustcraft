//! Narrator (`docs/specs/narrator.md`): what is said, when and how. The option and the voice
//! ([`Narrator`]), the sentence made of a screen ([`Reader`], [`Part`]) and the moments a screen is
//! read ([`Narrator::due`]). Which screen is on top is in `narrator_app.rs`, what each one gives to
//! read in its own module, the rule of each component in `widgets/narration.rs`.
//!
//! `RUSTCRAFT_NARRATORLOG=1` writes every text said to the error output (chat included: off unless
//! asked for).

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use hashbrown::HashMap;
use rc_audio::speech::Speech;

use crate::options::{Options, Val};
use crate::widgets::tr;

/// Question asked at startup.
pub(crate) const NO_VOICE: &str = "The narrator is turned on, but this computer has no voice it can use.\n\n\
    On Windows, check the voices installed in the settings. On Linux, install the flite library.\n\n\
    Continue without the narrator?";

/// Option `narrator`: what is allowed to talk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    Off,
    All,
    Chat,
    System,
}

impl Status {
    const ALL: [Status; 4] = [Status::Off, Status::All, Status::Chat, Status::System];

    /// Value of the option, which wraps around at both ends.
    fn from_number(n: i32) -> Status {
        Self::ALL[n.rem_euclid(4) as usize]
    }

    pub(crate) fn of(o: &Options) -> Status {
        Self::from_number(o.i("narrator"))
    }

    pub(crate) fn key(self) -> &'static str {
        ["options.narrator.off", "options.narrator.all", "options.narrator.chat", "options.narrator.system"]
            [self as usize]
    }

    /// Name of the value.
    pub(crate) fn name(self, lang: &rc_text::Lang) -> String {
        tr(lang, self.key(), &[])
    }

    /// The value `dir` steps further, as the button and the shortcut go through them.
    pub(crate) fn step(o: &mut Options, dir: i32) {
        let n = Self::of(o) as i32 + dir;
        o.set("narrator", Val::I(Self::from_number(n) as i32));
    }
}

/// Who asks for a text to be said after those already waiting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    /// Message of a player.
    Chat,
    /// Message of the game written in the chat.
    SystemChat,
    /// Any other message of the game, even one shown in the chat.
    System,
}

impl Source {
    fn allowed(self, status: Status) -> bool {
        match self {
            Source::Chat => matches!(status, Status::All | Status::Chat),
            Source::SystemChat => status != Status::Off,
            Source::System => matches!(status, Status::All | Status::System),
        }
    }
}

/// Where the texts go.
enum Voice {
    System(Speech),
    /// Client launched in the background: it does as if it had a voice, without a sound.
    Mute,
    /// Tests: the texts, each with whether it cut the previous ones, `None` for a silence.
    #[cfg(test)]
    Notes(std::cell::RefCell<Vec<Option<(bool, String)>>>, bool),
}

impl Voice {
    fn available(&self) -> bool {
        match self {
            Voice::System(s) => s.available(),
            Voice::Mute => true,
            #[cfg(test)]
            Voice::Notes(_, available) => *available,
        }
    }

    fn say(&self, text: &str, interrupt: bool, volume: f32) {
        if rc_data::env_flag!("RUSTCRAFT_NARRATORLOG") {
            eprintln!("narrator{}: {}", if interrupt { " (now)" } else { "" }, text.replace('\n', "\\n"));
        }
        match self {
            Voice::System(s) => s.say(text.to_owned(), interrupt, volume),
            Voice::Mute => {}
            #[cfg(test)]
            Voice::Notes(n, _) => n.borrow_mut().push(Some((interrupt, text.to_owned()))),
        }
    }

    fn clear(&self) {
        match self {
            Voice::System(s) => s.clear(),
            Voice::Mute => {}
            #[cfg(test)]
            Voice::Notes(n, _) => n.borrow_mut().push(None),
        }
    }
}

/// Parts of a sentence, in the order they are said.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Part {
    Title,
    Position,
    Hint,
    Usage,
}

#[derive(Debug, Clone, PartialEq)]
enum Content {
    Text(String),
    /// Several pieces given at once: never recognised as already said, like in the game.
    Pieces(Vec<String>),
}

struct Slot {
    content: Content,
    /// Rank of the last reading that filled it.
    reading: u64,
    said: bool,
}

/// What a screen said, by part and depth: only what changed is said again.
#[derive(Default)]
struct Said {
    reading: u64,
    slots: BTreeMap<(Part, u8), Slot>,
}

impl Said {
    /// Fills a slot: to be said again if its content changed, if the previous reading left it empty,
    /// or if this reading already filled it.
    fn put(&mut self, part: Part, depth: u8, content: Content) {
        let reading = self.reading;
        match self.slots.get_mut(&(part, depth)) {
            None => {
                self.slots.insert((part, depth), Slot { content, reading, said: false });
            }
            Some(slot) => {
                let same = matches!(content, Content::Text(_)) && slot.content == content;
                if !same || slot.reading + 1 != reading {
                    slot.said = false;
                }
                (slot.content, slot.reading) = (content, reading);
            }
        }
    }

    /// The sentence: every slot this reading filled, or only those not said yet.
    fn sentence(&mut self, all: bool) -> String {
        let mut pieces: Vec<&str> = Vec::new();
        for slot in self.slots.values_mut().filter(|s| s.reading == self.reading && (all || !s.said)) {
            slot.said = true;
            match &slot.content {
                Content::Text(t) => pieces.push(t),
                Content::Pieces(p) => pieces.extend(p.iter().map(String::as_str)),
            }
        }
        pieces.join(". ")
    }
}

/// What asked for a reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trigger {
    Mouse,
    Keyboard,
    System,
}

/// How much an element wants to be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Priority {
    None,
    Hovered,
    Focused,
}

/// What a screen remembers from one reading to the next.
#[derive(Default)]
struct Memory {
    said: Said,
    /// Element with the focus read last, on the screen and in each row of its list.
    last: HashMap<Option<usize>, u64>,
}

/// Screen on top: where it is (layer, then rank in the stack of its layer) and what it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Key {
    pub layer: u8,
    pub depth: u8,
    pub kind: u32,
}

enum Quiet {
    No,
    Until(Instant),
    /// Until the next key, click or notch of the wheel.
    Kept,
}

struct Screen {
    key: Key,
    memory: Memory,
    due: Option<(Instant, Trigger)>,
    quiet: Quiet,
    /// Last time of what this screen repeats ([`Narrator::again`]).
    repeated: Option<Instant>,
}

/// Reading to make now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Due {
    /// The screen opened, or came back: everything is said.
    Whole { back: bool },
    /// Only what changed.
    Changed(Trigger),
}

const AFTER_INPUT: Duration = Duration::from_millis(200);
const AFTER_MOTION: Duration = Duration::from_millis(750);
const AFTER_OPENING: Duration = Duration::from_secs(2);
/// Between two texts repeated by the connection and loading screens.
const REPEAT: Duration = Duration::from_secs(2);

pub(crate) struct Narrator {
    voice: Voice,
    /// Screens open, the current one last: those below keep their memory and what was planned.
    screens: Vec<Screen>,
    /// The last input of a screen was Tab or an arrow.
    keyboard: bool,
    /// The current screen asked to be read at the next frame.
    asked: bool,
}

impl Narrator {
    /// Looks for the voice of the system; a client launched in the background, or without sound,
    /// stays silent.
    pub(crate) fn start() -> Narrator {
        let mute = crate::launch::background() || rc_data::env_flag!("RUSTCRAFT_NOAUDIO");
        Self::with(if mute { Voice::Mute } else { Voice::System(Speech::start()) })
    }

    fn with(voice: Voice) -> Narrator {
        Narrator { voice, screens: Vec::new(), keyboard: false, asked: false }
    }

    /// The machine has a voice.
    pub(crate) fn available(&self) -> bool {
        self.voice.available()
    }

    /// [`Self::available`], once the voice has answered (startup only).
    pub(crate) fn wait_available(&self) -> bool {
        match &self.voice {
            Voice::System(s) => s.wait_available(),
            _ => self.available(),
        }
    }

    /// Volume of the voice: that of its category times the main one.
    fn volume(o: &Options) -> f32 {
        o.f("soundCategory_master") as f32 * o.f("soundCategory_voice") as f32
    }

    /// Says a text after those already waiting, if the option lets its source talk.
    pub(crate) fn queue(&self, o: &Options, source: Source, text: &str) {
        if source.allowed(Status::of(o)) && !text.is_empty() {
            self.voice.say(text, false, Self::volume(o));
        }
    }

    /// Says a text at once: everything being said or waiting is dropped, chat included.
    pub(crate) fn say_now(&self, o: &Options, text: &str) {
        if Source::System.allowed(Status::of(o)) && !text.is_empty() && self.available() {
            self.voice.clear();
            self.voice.say(text, true, Self::volume(o));
        }
    }

    /// Welcome of the first launch: said whatever the option.
    pub(crate) fn say_always(&self, o: &Options, text: &str) {
        self.voice.say(text, false, Self::volume(o));
    }

    /// Silence, unless the narrator is off.
    pub(crate) fn clear(&self, o: &Options) {
        if Status::of(o) != Status::Off && self.available() {
            self.voice.clear();
        }
    }

    /// The option changed: the new value is said whatever it is.
    pub(crate) fn status_changed(&self, o: &Options, lang: &rc_text::Lang) {
        self.clear(o);
        let text = format!("{} : {}", tr(lang, "options.narrator", &[]), Status::of(o).name(lang));
        self.voice.say(&text, true, Self::volume(o));
    }

    // ---------- Moments of the readings ----------

    /// Tab or an arrow was used on a screen (`true`), or a mouse button.
    pub(crate) fn note_input(&mut self, keyboard: bool) {
        if !self.screens.is_empty() {
            self.keyboard = keyboard;
        }
    }

    fn plan(&mut self, now: Instant, delay: Duration, trigger: Trigger, lift: bool) {
        if let Some(s) = self.screens.last_mut() {
            s.due = Some((now + delay, trigger));
            if lift {
                s.quiet = Quiet::No;
            }
        }
    }

    /// Key pressed or repeated on the current screen, before the screen gets it.
    pub(crate) fn key_used(&mut self, now: Instant) {
        self.plan(now, AFTER_INPUT, Trigger::Keyboard, true);
    }

    /// Mouse button on the current screen: both its press and its release end the keyboard.
    pub(crate) fn mouse_button(&mut self, pressed: bool, now: Instant) {
        self.note_input(false);
        if pressed {
            self.mouse_used(now);
        }
    }

    /// Mouse button pressed or wheel turned on the current screen.
    pub(crate) fn mouse_used(&mut self, now: Instant) {
        self.plan(now, AFTER_INPUT, Trigger::Mouse, true);
    }

    pub(crate) fn mouse_moved(&mut self, now: Instant) {
        self.plan(now, AFTER_MOTION, Trigger::Mouse, false);
    }

    /// The screen itself has something new to say: read at the next frame, whatever was planned.
    pub(crate) fn ask(&mut self) {
        self.asked = true;
    }

    /// Whether what the current screen repeats every two seconds is to be said now (at once the first
    /// time).
    pub(crate) fn again(&mut self, now: Instant) -> bool {
        let Some(s) = self.screens.last_mut() else { return false };
        let due = s.repeated.is_none_or(|t| now.saturating_duration_since(t) > REPEAT);
        if due {
            s.repeated = Some(now);
        }
        due
    }

    /// Once per frame, `key` being the screen on top: the reading to make now. A screen that opens or
    /// comes back is read at once, then stays quiet: two seconds, or until the next input after the
    /// keyboard. A screen that comes back keeps the reading it had planned when it was left.
    pub(crate) fn due(&mut self, key: Option<Key>, now: Instant) -> Option<Due> {
        let asked = std::mem::take(&mut self.asked);
        let Some(key) = key else {
            self.screens.clear();
            self.keyboard = false;
            return None;
        };
        if self.screens.is_empty() {
            self.keyboard = false;
        }
        if self.screens.last().is_none_or(|s| s.key != key) {
            let back = self.screens.iter().position(|s| s.key == key);
            match back {
                Some(i) => self.screens.truncate(i + 1),
                None => {
                    self.screens.retain(|s| (s.key.layer, s.key.depth) < (key.layer, key.depth));
                    let memory = Memory::default();
                    self.screens.push(Screen { key, memory, due: None, quiet: Quiet::No, repeated: None });
                }
            }
            if let Some(s) = self.screens.last_mut() {
                s.quiet = if self.keyboard { Quiet::Kept } else { Quiet::Until(now + AFTER_OPENING) };
            }
            return Some(Due::Whole { back: back.is_some() });
        }
        if asked {
            return Some(Due::Changed(Trigger::System));
        }
        let s = self.screens.last_mut()?;
        let (at, trigger) = s.due?;
        let quiet = match s.quiet {
            Quiet::No => false,
            Quiet::Until(t) => now <= t,
            Quiet::Kept => true,
        };
        if now <= at || quiet {
            return None;
        }
        s.due = None;
        Some(Due::Changed(trigger))
    }

    /// Reads the current screen, described by `describe`: what it says is kept in mind even when the
    /// option keeps it from being said.
    pub(crate) fn read(&mut self, o: &Options, lang: &rc_text::Lang, due: Due, describe: impl FnOnce(&mut Reader<'_>)) {
        let Some(s) = self.screens.last_mut() else { return };
        s.memory.said.reading += 1;
        let (all, trigger) = match due {
            Due::Whole { .. } => (true, Trigger::System),
            Due::Changed(t) => (false, t),
        };
        let usage = "narration.component_list.usage";
        describe(&mut Reader { lang, trigger, usage, memory: &mut s.memory, depth: 0 });
        let text = s.memory.said.sentence(all);
        self.say_now(o, &text);
    }
}

/// Number of a screen among those of its layer.
pub(crate) fn kind_of(id: &impl std::hash::Hash) -> u32 {
    crate::cache_key::cache_key(id) as u32
}

/// What a screen, then the element read in it, gives to say. Each depth has its own four parts; at
/// equal parts, the screen is said before its element.
pub(crate) struct Reader<'a> {
    pub lang: &'a rc_text::Lang,
    pub trigger: Trigger,
    /// How to go through the components of the screen.
    pub usage: &'static str,
    memory: &'a mut Memory,
    depth: u8,
}

impl Reader<'_> {
    pub(crate) fn add(&mut self, part: Part, text: impl Into<String>) {
        self.memory.said.put(part, self.depth, Content::Text(text.into()));
    }

    /// The screen made its elements again: none of them is the one read last.
    pub(crate) fn forget_last(&mut self) {
        self.memory.last.clear();
    }

    /// Several pieces, said again at every reading.
    pub(crate) fn add_pieces(&mut self, part: Part, pieces: Vec<String>) {
        self.memory.said.put(part, self.depth, Content::Pieces(pieces));
    }

    /// Translated text.
    pub(crate) fn tr(&mut self, part: Part, key: &str, args: &[String]) {
        let text = tr(self.lang, key, args);
        self.add(part, text);
    }

    /// Title of a screen, and the texts it adds to it.
    pub(crate) fn title(&mut self, texts: &[&str]) {
        self.add(Part::Title, texts.join(". "));
    }

    /// One level further in: the element of what is being described.
    pub(crate) fn nest(&mut self) -> Reader<'_> {
        Reader { memory: self.memory, depth: self.depth + 1, ..*self }
    }

    /// Rank among `items` (identifier, priority) of the one to read: the one with the focus unless it
    /// was already the last read, else the hovered one, else the one with the focus. `row`: row of the
    /// list these items are in, which has a memory of its own.
    pub(crate) fn choose(&mut self, items: &[(u64, Priority)], row: Option<usize>) -> Option<usize> {
        let last = self.memory.last.get(&row).copied();
        let focused = |&(id, p): &(u64, Priority)| p == Priority::Focused && Some(id) != last;
        let found = items
            .iter()
            .position(focused)
            .or_else(|| items.iter().position(|i| i.1 == Priority::Hovered))
            .or_else(|| items.iter().rposition(|i| i.1 == Priority::Focused))?;
        if items[found].1 == Priority::Focused {
            self.memory.last.insert(row, items[found].0);
        }
        Some(found)
    }

    /// Rank of the element read among the others of the screen, and how to go through them.
    pub(crate) fn screen_position(&mut self, rank: usize, total: usize, focused: bool) {
        if total > 1 {
            self.tr(Part::Position, "narrator.position.screen", &[(rank + 1).to_string(), total.to_string()]);
            if focused {
                self.tr(Part::Usage, self.usage, &[]);
            }
        }
    }

    /// Nothing to read on the screen: how to go through its components.
    pub(crate) fn screen_usage(&mut self) {
        self.tr(Part::Usage, "narrator.screen.usage", &[]);
    }
}

#[cfg(test)]
pub(crate) mod tests_support {
    use super::*;

    impl Narrator {
        /// A narrator that writes down what it is asked to say.
        pub(crate) fn noted(available: bool) -> Narrator {
            Narrator::with(Voice::Notes(Default::default(), available))
        }

        /// What was asked since the last call: `!text` for one that cut the others, `--` for a silence.
        pub(crate) fn heard(&self) -> Vec<String> {
            let Voice::Notes(notes, _) = &self.voice else { unreachable!("test voice") };
            let line = |n: Option<(bool, String)>| match n {
                Some((true, t)) => format!("!{t}"),
                Some((false, t)) => t,
                None => "--".to_owned(),
            };
            notes.take().into_iter().map(line).collect()
        }
    }
}
