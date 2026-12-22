//! JSON held in saved texts, which worlds from before 1.21.5 use for text components: a reader as
//! tolerant as the game's, and a writer that gives the same text as the game's, since other rules
//! compare or store it.

/// A JSON value. A number keeps the text it is written with, an object the order of its members.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Json {
    Null,
    Bool(bool),
    Number(String),
    Text(String),
    List(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    /// Reads `text` with the tolerances of the game's lenient reader (names and texts without
    /// quotes or between single ones, comments, `;` for `,`, `=` for `:`, missing list elements as
    /// `null`...). A member given twice keeps its last value. `None` when it is malformed, holds no
    /// value at all, or when something follows the value.
    ///
    /// Not written yet: reads nothing.
    pub(crate) fn parse(_text: &str) -> Option<Json> {
        None
    }

    /// `text` is one complete document of strict JSON, as the game's strict reader sees it (an
    /// empty text is one).
    ///
    /// Not written yet: refuses everything.
    pub(crate) fn is_strict(_text: &str) -> bool {
        false
    }

    /// The value as the game writes it: no space, its escapes; `sorted`: the members of every
    /// object in the order of their names (by UTF-16 code units), as they come otherwise.
    ///
    /// Not written yet: writes nothing.
    pub(crate) fn write(&self, _sorted: bool) -> String {
        String::new()
    }

    /// The member `name` of an object.
    pub(crate) fn get(&self, name: &str) -> Option<&Json> {
        match self {
            Json::Object(members) => members.iter().find(|(key, _)| key == name).map(|(_, value)| value),
            _ => None,
        }
    }

    /// A text, a number or a flag, as a text.
    pub(crate) fn as_text(&self) -> Option<&str> {
        match self {
            Json::Text(text) | Json::Number(text) => Some(text),
            Json::Bool(true) => Some("true"),
            Json::Bool(false) => Some("false"),
            Json::Null | Json::List(_) | Json::Object(_) => None,
        }
    }
}
