//! The version of the game Rustcraft reproduces: the only place that names it. Everything else reads
//! it from here, the Python tools and the CI too (`tools/game_version.py` reads this very file: one
//! constant per line, literal values). The README files and the installation notes name it as well.
//!
//! A mention of an older version elsewhere is history: the version a rule was checked on, a measure,
//! or a world to convert.

use crate::pack_format::Format;

pub const VERSION: &str = "26.4.1";
/// Protocol number of the network.
pub const PROTOCOL: i32 = 779;
/// Data version written in the files of a world.
pub const DATA_VERSION: i32 = 5141;
pub const RESOURCE_PACK: Format = (104, 0);
pub const DATA_PACK: Format = (129, 0);
