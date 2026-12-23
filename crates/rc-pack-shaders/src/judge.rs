//! Verdict of the game on the pipelines a pack changes, from its own compiler and its own link rules.

use std::collections::{BTreeMap, BTreeSet};

use rayon::prelude::*;
use rc_data::shader_table::Pipeline;
use rc_data::{Install, ShaderTable};

use crate::compiler::Library;
use crate::reflect::Module;
use crate::{Program, Replaced, Sources, Stage, library, link, reflect};

pub struct Judge {
    library: Library,
}

/// Pipelines that do not build, by name, with the reason (for the log).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Verdict {
    /// One is enough for the whole resource reload of the game to fail.
    pub refused: Vec<(String, String)>,
    /// The game does without these.
    pub optional_refused: Vec<(String, String)>,
}

/// A program and the constants it is compiled with: several pipelines share them.
type Job<'a> = (Program, &'a [(String, Option<String>)]);

impl Judge {
    /// `None`, with a line in the log: the compiler of the installed game is missing or damaged, nothing can be judged.
    pub fn open(install: &Install) -> Option<Judge> {
        let dir = rc_data::cache_root().join(&install.version);
        let library = library::extract(install, &dir).and_then(|path| Library::load(&path));
        library
            .map(|library| Judge { library })
            .inspect_err(|why| eprintln!("shaders of packs: no compiler of the game: {why}"))
            .ok()
    }

    /// Judges the pipelines that use a program of `replaced`; the others are the game's own. Shared between the
    /// threads of the common pool.
    pub fn check(&self, table: &ShaderTable, replaced: &Replaced) -> Verdict {
        let touched = |p: &&Pipeline| programs(p).iter().any(|program| replaced.programs.contains(program));
        let pipelines: Vec<&Pipeline> = table.pipelines.iter().filter(touched).collect();
        let mut verdict = Verdict::default();
        for (pipeline, result) in self.results(&pipelines, &replaced.sources) {
            if let Err(why) = result {
                let list = if pipeline.required { &mut verdict.refused } else { &mut verdict.optional_refused };
                list.push((pipeline.name.clone(), why));
            }
        }
        verdict
    }

    /// Verdict on one pipeline (pass of a screen effect, which the game compiles on its first use).
    pub fn pipeline(&self, pipeline: &Pipeline, sources: &Sources) -> Result<(), String> {
        self.results(&[pipeline], sources).pop().map_or(Ok(()), |(_, result)| result)
    }

    fn results<'a>(&self, pipelines: &[&'a Pipeline], sources: &Sources) -> Vec<(&'a Pipeline, Result<(), String>)> {
        let jobs = |p: &'a Pipeline| programs(p).map(|program| -> Job<'a> { (program, &p.defines) });
        let wanted: BTreeSet<Job<'a>> = pipelines.iter().flat_map(|p| jobs(p)).collect();
        // One compiler per thread; the first one keeps the tables they share from being made again in between.
        let _tables = self.library.compiler();
        let modules: BTreeMap<Job<'a>, Result<Module, String>> = wanted
            .into_par_iter()
            .map_init(
                || self.library.compiler(),
                |compiler, job| {
                    let compiler = compiler.as_ref().ok_or_else(|| "no memory left".to_owned());
                    let spirv = compiler.and_then(|c| c.compile(&job.0, job.1, sources));
                    let module = spirv.and_then(|spirv| reflect::read(&spirv));
                    let module = module.map_err(|why| format!("{} ({:?}): {why}", job.0.id, job.0.stage));
                    (job, module)
                },
            )
            .collect();
        let result = |p: &'a Pipeline| {
            let [vertex, fragment] = jobs(p).map(|job| modules[&job].as_ref().map_err(String::clone));
            link::link(p, vertex?, fragment?)
        };
        pipelines.iter().map(|p| (*p, result(p))).collect()
    }
}

fn programs(pipeline: &Pipeline) -> [Program; 2] {
    [
        Program { id: pipeline.vertex.clone(), stage: Stage::Vertex },
        Program { id: pipeline.fragment.clone(), stage: Stage::Fragment },
    ]
}
