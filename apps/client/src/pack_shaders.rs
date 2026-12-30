//! Shaders and screen effects of the packs (`docs/specs/resource-packs.md` § 6.1), judged while the resources load:
//! like in the game, one refused shader fails the whole load. Nothing runs for packs without any. The screen effects
//! are drawn by `post_chain.rs`, the full-screen copies by `copies.rs`, the rest of the frame by families of drawings
//! (`pipelines.rs`).

pub(crate) mod atlas;
pub(crate) mod copies;
pub(crate) mod draws;
pub(crate) mod entities;
pub(crate) mod fx;
pub(crate) mod gui;
pub(crate) mod images;
pub(crate) mod oit;
pub(crate) mod pipelines;
pub(crate) mod post_chain;
pub(crate) mod sky;
pub(crate) mod targets;
pub(crate) mod terrain;
pub(crate) mod text;
pub(crate) mod uniforms;
pub(crate) mod vertices;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Instant;

use rc_assets::Assets;
use rc_data::shader_table::{Clouds, Reload};
use rc_pack_shaders::{Judge, Replaced, Verdict};

pub(crate) mod warning;

/// Shaders and effects that the packs of the loaded stack replace, none of them refused.
#[derive(Clone)]
pub(crate) struct PackShaderSources {
    pub replaced: Replaced,
    /// Why the game's verdict is not known: the packs are kept, but these shaders cannot be used.
    pub unjudged: Option<Unjudged>,
    /// Effects and programs, those of full-screen copies included, that the game draws from these files and we do not
    /// ([`post_chain::left_out`], [`pipelines::left_out`]), then those the card refuses
    /// ([`crate::reload::Packs::leave_out`]).
    pub left_out: BTreeSet<String>,
}

/// Why nothing says whether the game accepts the shaders of the packs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unjudged {
    /// The compiler of the installed game is missing or damaged.
    NoCompiler,
    /// The list of its pipelines cannot be read.
    NoPipelines,
}

impl std::fmt::Display for PackShaderSources {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Replaced { programs, chains, by_pack, .. } = &self.replaced;
        let packs: Vec<_> = by_pack.iter().map(|p| p.path.file_name().unwrap_or_default().to_string_lossy()).collect();
        write!(f, "shaders of packs: {} programs and {} screen effects", programs.len(), chains.len())?;
        write!(f, " replaced by {}", packs.join(", "))?;
        f.write_str(if self.unjudged.is_none() { "" } else { " (not judged)" })
    }
}

/// `RUSTCRAFT_PACK_SHADERS=0`: the shaders and effects of the packs are ignored, to tell a fault of theirs apart.
fn enabled() -> bool {
    rc_data::opt_switch!("RUSTCRAFT_PACK_SHADERS")
}

/// Runs `bake` while another thread compares the shaders of the packs with the game's, then has `judge` compile what
/// changes. `None` if either fails; without shaders in the packs, `bake` alone.
pub(crate) fn judged_beside<T>(
    assets: &Assets,
    judge: impl FnOnce(&Replaced) -> Result<Verdict, Unjudged> + Send,
    bake: impl FnOnce() -> Option<T>,
) -> Option<(Option<Arc<PackShaderSources>>, T)> {
    if !enabled() || !rc_pack_shaders::may_replace(assets) {
        return Some((None, bake()?));
    }
    std::thread::scope(|s| {
        let judging = std::thread::Builder::new()
            .name("pack-shaders".into())
            .spawn_scoped(s, || accepted(assets, judge))
            .unwrap_or_else(|e| panic!("pack shaders thread: {e}"));
        let baked = bake();
        let shaders = judging.join().unwrap_or_else(|p| std::panic::resume_unwind(p));
        let shaders = shaders.map_err(|why| eprintln!("resources: the game refuses the shaders of the packs: {why}"));
        Some((shaders.ok()?, baked?))
    })
}

/// `Err`: why the load fails.
fn accepted(
    assets: &Assets,
    judge: impl FnOnce(&Replaced) -> Result<Verdict, Unjudged>,
) -> Result<Option<Arc<PackShaderSources>>, String> {
    let t = Instant::now();
    let Some(replaced) = rc_pack_shaders::scan(assets) else { return Ok(None) };
    // Two files of the same name: the game fails before it compiles anything.
    if let Some(why) = &replaced.refused {
        return Err(why.clone());
    }
    let verdict = judge(&replaced);
    eprintln!("shaders of packs: compared and judged in {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    if let Ok(Verdict { refused }) = &verdict
        && !refused.is_empty()
    {
        return Err(listed(refused));
    }
    let mut left_out = BTreeSet::new();
    if verdict.is_ok() {
        left_out = post_chain::left_out(&replaced);
        left_out.extend(pipelines::left_out(&replaced, pipelines::DRAWN));
    }
    Ok(Some(Arc::new(PackShaderSources { replaced, unjudged: verdict.err(), left_out })))
}

/// Names of the pipelines, then each reason once: those that use the same program mostly share it.
fn listed(refused: &[(String, String)]) -> String {
    let names: Vec<&str> = refused.iter().map(|(name, _)| name.as_str()).collect();
    let reasons: BTreeSet<&str> = refused.iter().map(|(_, why)| why.as_str()).collect();
    format!("{}\n{}", names.join(", "), reasons.into_iter().collect::<Vec<_>>().join("\n"))
}

/// What the game compiles at once with these options. Its improved fog is not ours: judged without.
pub(crate) fn reload(options: &crate::options::Options) -> Reload {
    let clouds = match options.s("renderClouds") {
        "false" => Clouds::Off,
        "fast" => Clouds::Fast,
        _ => Clouds::Fancy,
    };
    Reload { improved_transparency: options.b("improvedTransparency"), clouds, ..USUAL }
}

/// The same with the options of a new game.
pub(crate) const USUAL: Reload =
    Reload { improved_transparency: false, improved_fog: false, multidraw: true, clouds: Clouds::Fancy };

/// Verdict of the installed game; `Err`, with a line in the log: its compiler or its pipelines cannot be read. The
/// packs are kept then: refusing would have a server that requires its pack turn the player away.
pub(crate) fn verdict_of_the_game(
    install: &rc_data::Install,
    replaced: &Replaced,
    reload: Reload,
) -> Result<Verdict, Unjudged> {
    let judge = Judge::open(install).ok_or(Unjudged::NoCompiler)?;
    let table = rc_data::shader_table(&install.version).map_err(|e| {
        eprintln!("shaders of packs: {e}");
        Unjudged::NoPipelines
    })?;
    Ok(judge.check(&table, replaced, reload))
}

#[cfg(test)]
pub(crate) mod tests;
#[cfg(test)]
mod tests_ecarts_sh07;
#[cfg(test)]
mod tests_ecarts_sh08;
#[cfg(test)]
pub(crate) mod tests_ecarts_sh09;
#[cfg(test)]
mod tests_ecarts_sh10;
#[cfg(test)]
mod tests_ecarts_sh11;
#[cfg(test)]
pub(crate) mod tests_ecarts_sh12;
#[cfg(test)]
mod tests_ecarts_sh12_fx;
#[cfg(test)]
pub(crate) mod tests_ecarts_sh13;
#[cfg(test)]
mod tests_ecarts_sh14;
#[cfg(test)]
mod tests_ecarts_sh16;
