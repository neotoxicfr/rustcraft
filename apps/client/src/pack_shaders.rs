//! Shaders and screen effects of the packs (`docs/specs/resource-packs.md` § 6.1), judged while the resources load:
//! like in the game, one refused shader fails the whole load. Nothing runs for packs without any. The screen effects
//! are drawn by `post_chain.rs`.

pub(crate) mod post_chain;
pub(crate) mod uniforms;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Instant;

use rc_assets::Assets;
use rc_pack_shaders::{Judge, Replaced, Verdict};

/// Shaders and effects that the packs of the loaded stack replace, none of them refused.
pub(crate) struct PackShaderSources {
    pub replaced: Replaced,
    /// False: the compiler of the game is missing. The packs are kept, but these shaders cannot be used.
    pub judged: bool,
}

impl std::fmt::Display for PackShaderSources {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Replaced { programs, chains, by_pack, .. } = &self.replaced;
        let packs: Vec<_> = by_pack.iter().map(|p| p.path.file_name().unwrap_or_default().to_string_lossy()).collect();
        write!(f, "shaders of packs: {} programs and {} screen effects", programs.len(), chains.len())?;
        write!(f, " replaced by {}, only the effects are drawn yet", packs.join(", "))?;
        f.write_str(if self.judged { "" } else { " (not judged)" })
    }
}

/// `RUSTCRAFT_PACK_SHADERS=0`: the shaders and effects of the packs are ignored, to tell a fault of theirs apart.
fn enabled() -> bool {
    rc_data::opt_switch!("RUSTCRAFT_PACK_SHADERS")
}

/// Runs `bake` while another thread compares the shaders of the packs with the game's, then has `judge` compile what
/// changes (`None`: it cannot). `None` if either fails; without shaders in the packs, `bake` alone.
pub(crate) fn judged_beside<T>(
    assets: &Assets,
    judge: impl FnOnce(&Replaced) -> Option<Verdict> + Send,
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
    judge: impl FnOnce(&Replaced) -> Option<Verdict>,
) -> Result<Option<Arc<PackShaderSources>>, String> {
    let t = Instant::now();
    let Some(replaced) = rc_pack_shaders::scan(assets) else { return Ok(None) };
    // Two files of the same name: the game fails before it compiles anything.
    if let Some(why) = &replaced.refused {
        return Err(why.clone());
    }
    let verdict = judge(&replaced);
    eprintln!("shaders of packs: compared and judged in {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    if let Some(Verdict { refused, optional_refused }) = &verdict {
        if !refused.is_empty() {
            return Err(listed(refused));
        }
        if !optional_refused.is_empty() {
            eprintln!("shaders of packs: the game does without {}", listed(optional_refused));
        }
    }
    Ok(Some(Arc::new(PackShaderSources { replaced, judged: verdict.is_some() })))
}

/// Names of the pipelines, then each reason once: those that use the same program mostly share it.
fn listed(refused: &[(String, String)]) -> String {
    let names: Vec<&str> = refused.iter().map(|(name, _)| name.as_str()).collect();
    let reasons: BTreeSet<&str> = refused.iter().map(|(_, why)| why.as_str()).collect();
    format!("{}\n{}", names.join(", "), reasons.into_iter().collect::<Vec<_>>().join("\n"))
}

/// Verdict of the installed game; `None`, with a line in the log: its compiler or its pipelines cannot be read. The
/// packs are kept then: refusing would have a server that requires its pack turn the player away.
pub(crate) fn verdict_of_the_game(install: &rc_data::Install, replaced: &Replaced) -> Option<Verdict> {
    let judge = Judge::open(install)?;
    let table = rc_data::shader_table(&install.version).map_err(|e| eprintln!("shaders of packs: {e}")).ok()?;
    Some(judge.check(&table, replaced))
}

#[cfg(test)]
pub(crate) mod tests;
#[cfg(test)]
mod tests_ecarts_sh07;
