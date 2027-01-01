//! Data specific to a game version, prepared automatically from the player's installation and
//! cached outside the repository. Nothing loaded here is in the repository.

mod bin;
mod block_sounds;
mod compile;
pub mod cpu;
pub mod env_flags;
pub mod game;
pub mod ids;
pub mod jar;
pub mod java_math;
pub mod model;
mod on_demand;
pub mod ordered_json;
pub mod pack_filter;
pub mod pack_format;
pub mod pack_zip;
mod prepare;
pub mod prop_index;
pub mod rules;
pub mod seats;
pub mod shader_table;
pub mod symlinks;
pub mod tls;
mod world_types;
#[cfg(test)]
mod world_types_tests;

pub use bin::{FORMAT, decode, decode_with, encode};
pub use block_sounds::{check_block_sounds, replaced_block_sounds};
pub use prop_index::{PropIndex, PropKey};
pub use compile::compile;
pub use model::*;
#[doc(hidden)]
pub use prepare::data_jsons_with;
pub use prepare::{BuildInfo, build_info};
pub use prepare::{biome_from_json, dimension_type_from_json, env_arg, read_ease, timeline_from_json};
pub use world_types::{Entries, WorldEntries, WorldTypes, check_world_timelines, resolve_timelines};
pub use prepare::{Install, cache_root, commands_path, load_cached, load_or_prepare, locate, prepare};
pub use on_demand::datafix_tables;
pub use shader_table::{ShaderTable, shader_table};

use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{path} : {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("invalid format: {0}")]
    Format(String),
    #[error("stale cache: {0}")]
    Stale(String),
    #[error("not found: {0}")]
    Missing(String),
    #[error("download: {0}")]
    Download(String),
    #[error("Java : {0}")]
    Java(String),
}

impl Error {
    pub(crate) fn io(path: &Path, source: std::io::Error) -> Self {
        Self::Io { path: path.to_owned(), source }
    }
}

pub type Result<T> = std::result::Result<T, Error>;
