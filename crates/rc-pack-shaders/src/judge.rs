//! Verdict of the game on the pipelines a pack changes, from its own compiler and its own link rules.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use rayon::prelude::*;
use rc_data::shader_table::Pipeline;
use rc_data::{Install, ShaderTable};

use crate::compiler::{Compiler, Library};
use crate::reflect::Module;
use crate::{Program, Replaced, Sources, Stage, library, link, reflect};

pub struct Judge {
    library: Library,
    /// Folder for the output of the second compilation.
    pub(crate) cache: PathBuf,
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
pub(crate) type Job<'a> = (Program, &'a [(String, Option<String>)]);

impl Judge {
    /// `None`, with a line in the log: the compiler of the installed game is missing or damaged, nothing can be judged.
    pub fn open(install: &Install) -> Option<Judge> {
        let dir = rc_data::cache_root().join(&install.version);
        let library = library::extract(install, &dir).and_then(|path| Library::load(&path));
        library
            .map(|library| Judge { library, cache: dir.join("pack_shaders") })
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
        let wanted = pipelines.iter().flat_map(|p| jobs(p)).collect();
        let modules: BTreeMap<Job<'a>, Result<Module, String>> =
            self.each(wanted, |c, (program, defines)| reflect::read(&c.compile(program, defines, sources)?));
        let result = |p: &'a Pipeline| {
            let [vertex, fragment] = jobs(p).map(|job| modules[&job].as_ref().map_err(String::clone));
            link::link(p, vertex?, fragment?)
        };
        pipelines.iter().map(|p| (*p, result(p))).collect()
    }

    /// The result of `one` for each program, or its error with the name of the program.
    pub(crate) fn each<'a, T: Send>(
        &self,
        jobs: BTreeSet<Job<'a>>,
        one: impl Fn(&Compiler<'_>, &Job<'a>) -> Result<T, String> + Sync,
    ) -> BTreeMap<Job<'a>, Result<T, String>> {
        // One compiler per thread; the first one keeps the tables they share from being made again in between.
        let _tables = self.library.compiler();
        jobs.into_par_iter()
            .map_init(
                || self.library.compiler(),
                |compiler, job| {
                    let compiler = compiler.as_ref().ok_or_else(|| "no memory left".to_owned());
                    let result = compiler.and_then(|compiler| one(compiler, &job));
                    let result = result.map_err(|why| format!("{} ({:?}): {why}", job.0.id, job.0.stage));
                    (job, result)
                },
            )
            .collect()
    }
}

pub(crate) fn jobs(pipeline: &Pipeline) -> [Job<'_>; 2] {
    programs(pipeline).map(|program| (program, pipeline.defines.as_slice()))
}

fn programs(pipeline: &Pipeline) -> [Program; 2] {
    [
        Program { id: pipeline.vertex.clone(), stage: Stage::Vertex },
        Program { id: pipeline.fragment.clone(), stage: Stage::Fragment },
    ]
}
