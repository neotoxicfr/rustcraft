//! What the packs of a stack change in the game's shaders and screen effects.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use hashbrown::HashMap;
use rc_assets::source::{Assets, Source, parse_id};
use sha1::{Digest, Sha1};

use crate::{Chain, Program, Sources, Stage, include};

/// Folders of a namespace the game reads its shaders and its effects from.
const FOLDERS: [&str; 2] = ["shaders", "post_effect"];

#[derive(Clone, Debug, PartialEq)]
pub struct Replaced {
    /// The whole stack: the game's files and those of the packs.
    pub sources: Sources,
    /// Programs whose text, or a text they include, is not the game's. One missing from `sources` has no file
    /// any more (hidden by a pack).
    pub programs: BTreeSet<Program>,
    /// Effects whose file, or a program they use, is not the game's. One missing from `sources` does not exist
    /// any more (file hidden, or unreadable: the game's own does not come back).
    pub chains: BTreeSet<String>,
    /// File the game fails to sort: its whole reload fails, whatever the content.
    pub refused: Option<String>,
    /// Same for the same changes to the same version of the game.
    pub digest: [u8; 20],
    /// The packs that change something, top first.
    pub by_pack: Vec<PackShaders>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PackShaders {
    /// Folder or archive.
    pub path: PathBuf,
    /// Of its shaders and effects only: neither the name nor the other files of the pack count.
    pub digest: [u8; 20],
    pub programs: BTreeSet<Program>,
    pub chains: BTreeSet<String>,
}

/// A file as the game sorts it, by its path alone.
#[derive(Clone)]
enum File {
    Program(Program),
    /// `None`: path the game cannot make a name of.
    Include(Option<String>),
    Chain(String),
}

impl File {
    fn of(path: &str) -> Option<File> {
        let (ns, path) = path.strip_prefix("assets/")?.split_once('/')?;
        if ns.is_empty() {
            return None;
        }
        // A character forbidden in identifiers: file ignored.
        let id = |name: &str| parse_id(&format!("{ns}:{name}"));
        id(path)?;
        if let Some(name) = path.strip_prefix("post_effect/") {
            return Some(File::Chain(id(name.strip_suffix(".json")?)?));
        }
        let name = path.strip_prefix("shaders/")?;
        for (extension, stage) in [(".vsh", Stage::Vertex), (".fsh", Stage::Fragment)] {
            if let Some(name) = name.strip_suffix(extension) {
                return Some(File::Program(Program { id: id(name)?, stage }));
            }
        }
        // The game removes `shaders/include` and one more character, whichever it is: `shaders/include-a.glsl`
        // has the name of `shaders/include/a.glsl`, and `shaders/include.glsl` is too short.
        let name = path.strip_prefix("shaders/include")?.strip_suffix(".glsl")?;
        Some(File::Include(name.get(1..).and_then(|name| id(&format!("{name}.glsl")))))
    }
}

/// Files of `source` the game reads as shaders or effects, by path. The list decides, not the disk: on Windows a file
/// `A.vsh` answers to the path `a.vsh`, while the game ignores it for its name.
fn files(source: &Source) -> Vec<(String, File)> {
    source
        .list("assets/", "")
        .into_iter()
        .filter_map(|path| Some((File::of(&path)?, path)))
        .map(|(f, p)| (p, f))
        .collect()
}

fn read(source: &Source, path: &str) -> Option<String> {
    Some(String::from_utf8_lossy(&source.read(path)?).into_owned())
}

/// A path the packs decide, where the game's own content no longer stands.
struct Change {
    file: File,
    /// Rank in the stack of the pack that has the file, or hides it.
    pack: usize,
    /// `None`: hidden or unreadable.
    text: Option<String>,
}

/// A pack of the stack has shaders, effects or a filter: only then does [`scan`] have something to compare. Only the
/// packs' file lists are read, the game's archive stays closed.
pub fn may_replace(assets: &Assets) -> bool {
    assets.sources().iter().any(|s| s.is_pack() && (s.has_folder(&FOLDERS) || s.has_filter()))
}

/// What the packs of the stack replace; `None` if every shader and effect is the game's.
pub fn scan(assets: &Assets) -> Option<Replaced> {
    if !may_replace(assets) {
        return None;
    }
    let layers = assets.sources();
    let listed: Vec<Vec<(String, File)>> = layers.iter().map(files).collect();
    // From bottom to top: the rank of the layer each file comes from, the filter of a pack before its own files.
    let mut stack: BTreeMap<String, (File, usize)> = BTreeMap::new();
    let mut hidden: BTreeMap<String, (File, usize)> = BTreeMap::new();
    for (rank, layer) in layers.iter().enumerate().rev() {
        if layer.has_filter() {
            let gone = stack.extract_if(.., |path, _| layer.hides(path));
            hidden.extend(gone.map(|(path, (file, _))| (path, (file, rank))));
        }
        for (path, file) in &listed[rank] {
            hidden.remove(path);
            stack.insert(path.clone(), (file.clone(), rank));
        }
    }
    let game = |path: &str| layers.iter().filter(|s| !s.is_pack()).find_map(|s| read(s, path));

    let (mut sources, mut refused) = (Sources::default(), None);
    let mut changes: BTreeMap<String, Change> = BTreeMap::new();
    for (path, (file, rank)) in stack {
        let Some(text) = read(&layers[rank], &path) else {
            // Missing, like in the game: the file of a lower layer does not come back.
            eprintln!("shaders: unreadable file {path}");
            hidden.insert(path, (file, rank));
            continue;
        };
        if layers[rank].is_pack() && game(&path).as_deref() != Some(&text) {
            changes.insert(path.clone(), Change { file: file.clone(), pack: rank, text: Some(text.clone()) });
        }
        if let Err(why) = add(&mut sources, &path, file, text) {
            refused = Some(why);
        }
    }
    for (path, (file, pack)) in hidden {
        if game(&path).is_some() {
            changes.insert(path, Change { file, pack, text: None });
        }
    }

    let users = Users::of(&sources);
    let mut by_pack = Vec::new();
    for (rank, pack) in layers.iter().enumerate() {
        let mine: Vec<_> = changes.iter().filter(|(_, change)| change.pack == rank).collect();
        let (programs, chains) = users.reached(&sources, mine.iter().map(|(_, change)| &change.file));
        if programs.is_empty() && chains.is_empty() {
            continue;
        }
        let hides = mine.iter().filter(|(_, change)| change.text.is_none()).map(|(path, _)| ((*path).clone(), None));
        let own = listed[rank].iter().map(|(path, _)| (path.clone(), read(pack, path)));
        let content: BTreeMap<String, Option<String>> = hides.chain(own).collect();
        let digest = digest(content.iter());
        by_pack.push(PackShaders { path: pack.path().to_owned(), digest, programs, chains });
    }
    drop(users);
    if by_pack.is_empty() && refused.is_none() {
        return None; // Nothing changed, or only files nothing uses.
    }
    Some(Replaced {
        programs: by_pack.iter().flat_map(|p| &p.programs).cloned().collect(),
        chains: by_pack.iter().flat_map(|p| &p.chains).cloned().collect(),
        digest: digest(changes.iter().map(|(path, change)| (path, &change.text))),
        sources,
        refused,
        by_pack,
    })
}

/// Shaders of the game alone, whatever the packs of the stack: the game goes back to them for the pass of an effect that
/// does not compile with theirs.
pub fn game_sources(assets: &Assets) -> Sources {
    let mut sources = Sources::default();
    for layer in assets.sources().iter().filter(|s| !s.is_pack()).rev() {
        for (path, file) in files(layer) {
            let added = read(layer, &path).map_or(Ok(()), |text| add(&mut sources, &path, file, text));
            if let Err(why) = added {
                eprintln!("shaders of the game: {why}");
            }
        }
    }
    sources
}

/// Adds a file under its identifier; `Err`: the reason why the game refuses the whole stack.
fn add(sources: &mut Sources, path: &str, file: File, text: String) -> Result<(), String> {
    match file {
        File::Program(program) => _ = sources.programs.insert(program, text),
        File::Include(None) => return Err(format!("{path}: no name for this include")),
        File::Include(Some(id)) if sources.includes.contains_key(&id) => {
            return Err(format!("{path}: second file named {id}"));
        }
        File::Include(Some(id)) => _ = sources.includes.insert(id, text),
        File::Chain(id) => match Chain::parse(&text) {
            Some(chain) => _ = sources.chains.insert(id, chain),
            None => eprintln!("screen effect ignored, unreadable: {path}"),
        },
    }
    Ok(())
}

enum User<'a> {
    Include(&'a str),
    Program(&'a Program),
}

/// Who includes each file directly, by the name asked, whether the file exists or not.
struct Users<'a>(HashMap<String, Vec<User<'a>>>);

impl<'a> Users<'a> {
    fn of(sources: &'a Sources) -> Self {
        let mut users: HashMap<String, Vec<User<'a>>> = HashMap::new();
        for (id, text) in &sources.includes {
            for name in include::includes(text) {
                users.entry(name).or_default().push(User::Include(id));
            }
        }
        for (program, text) in &sources.programs {
            for name in include::includes(text) {
                users.entry(name).or_default().push(User::Program(program));
            }
        }
        Users(users)
    }

    /// Programs and effects that these files change, through as many includes as needed.
    fn reached<'f>(
        &'f self,
        sources: &Sources,
        files: impl Iterator<Item = &'f File>,
    ) -> (BTreeSet<Program>, BTreeSet<String>) {
        let (mut programs, mut chains) = (BTreeSet::new(), BTreeSet::new());
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for file in files {
            match file {
                File::Program(program) => _ = programs.insert(program.clone()),
                File::Chain(id) => _ = chains.insert(id.clone()),
                File::Include(id) => seen.extend(id.as_deref()),
            }
        }
        let mut todo: Vec<&str> = seen.iter().copied().collect();
        while let Some(id) = todo.pop() {
            for user in self.0.get(id).into_iter().flatten() {
                match user {
                    User::Program(program) => _ = programs.insert((*program).clone()),
                    // Once each: two files that include each other end here.
                    User::Include(id) => todo.extend(seen.insert(id).then_some(*id)),
                }
            }
        }
        for (id, chain) in &sources.chains {
            if chain.passes.iter().any(|pass| pass.programs().iter().any(|p| programs.contains(p))) {
                chains.insert(id.clone());
            }
        }
        (programs, chains)
    }
}

fn digest<'a>(files: impl Iterator<Item = (&'a String, &'a Option<String>)>) -> [u8; 20] {
    let mut hash = Sha1::new();
    for (path, text) in files {
        hash.update(format!("{path}\n{:?}\n", text.as_ref().map(String::len)));
        hash.update(text.as_deref().unwrap_or_default());
    }
    hash.finalize().into()
}
