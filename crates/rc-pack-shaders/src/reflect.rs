//! What a compiled program declares, read from its SPIR-V: only what the game's link rules look at, sorted and named
//! the way the game's own reader does it.

use hashbrown::{HashMap, HashSet};

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Module {
    pub inputs: Vec<Interface>,
    pub outputs: Vec<Interface>,
    pub resources: Vec<Resource>,
    /// Blocks of pushed constants.
    pub pushed: usize,
}

/// Variable received from the previous stage or handed to the next one, built-in ones left out.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Interface {
    pub name: String,
    pub location: u32,
    pub base: Base,
    /// Of a vector; for a matrix, its rows: the game does not look at the number of columns.
    pub components: u32,
    /// Locations it takes for the game: the elements of an array, 1 for a matrix.
    pub slots: u32,
    pub flat: bool,
    /// First component, when the program chooses it.
    pub component: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Base {
    Bool,
    Int {
        bits: u32,
        signed: bool,
    },
    Float {
        bits: u32,
    },
    Struct,
    /// `sampled`: 1 read through a sampler, 2 read and written directly.
    Image {
        dimension: u32,
        sampled: u32,
    },
    SampledImage {
        dimension: u32,
    },
    Sampler,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Resource {
    pub name: String,
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Block,
    /// Image and sampler together, by dimension.
    Texture(u32),
    /// Image of the running pass, by the index the program gives it.
    Attachment(Option<u32>),
    /// Storage buffer, image alone, sampler alone: no pipeline of the game has any.
    Unsupported,
}

pub(crate) const DIMENSION_1D: u32 = 0;
pub(crate) const DIMENSION_3D: u32 = 2;
pub(crate) const DIMENSION_BUFFER: u32 = 5;
pub(crate) const DIMENSION_SUBPASS: u32 = 6;

const BLOCK: u32 = 2;
const BUFFER_BLOCK: u32 = 3;
const BUILTIN: u32 = 11;
const FLAT: u32 = 14;
const LOCATION: u32 = 30;
const COMPONENT: u32 = 31;
const BINDING: u32 = 33;
const SET: u32 = 34;
const ATTACHMENT: u32 = 43;

/// Above every limit of every card.
const MOST_SLOTS: u32 = 4096;

const CUT: &str = "SPIR-V cut short";

/// The words of a module. `Err`: not one.
pub(crate) fn words(spirv: &[u8]) -> Result<Vec<u32>, String> {
    let (words, rest) = spirv.as_chunks::<4>();
    let words: Vec<u32> = words.iter().map(|w| u32::from_le_bytes(*w)).collect();
    if !matches!(words.as_slice(), [0x0723_0203, _, _, _, _, ..]) {
        return Err("not SPIR-V".into());
    }
    if rest.is_empty() { Ok(words) } else { Err(CUT.into()) }
}

/// Numbers and operands of the instructions of a module.
pub(crate) fn instructions(words: &[u32]) -> Result<Vec<(u32, &[u32])>, String> {
    let (mut body, mut out) = (&words[5..], Vec::new());
    while let [head, ..] = body {
        let len = (head >> 16) as usize;
        let (instruction, after) = body.split_at_checked(len).filter(|_| len > 0).ok_or(CUT)?;
        out.push((head & 0xffff, &instruction[1..]));
        body = after;
    }
    Ok(out)
}

/// Reads a module. `Err`: not a module, or nothing the game could link.
pub(crate) fn read(spirv: &[u8]) -> Result<Module, String> {
    let words = words(spirv)?;
    let mut reader = Reader::default();
    for (op, operands) in instructions(&words)? {
        reader.instruction(op, operands)?;
    }
    if reader.interface.is_none() { Err("SPIR-V without an entry point".into()) } else { Ok(reader.module) }
}

#[derive(Clone, Copy)]
struct Type {
    /// Of the type without its arrays: the names and decorations of a block are there.
    id: u32,
    base: Base,
    components: u32,
    slots: u32,
}

/// Everything a variable refers to comes before it in a module: one pass is enough.
#[derive(Default)]
struct Reader {
    names: HashMap<u32, String>,
    /// (Target, decoration) to its value, 1 for those that have none.
    decorations: HashMap<(u32, u32), u32>,
    /// Structures with a built-in member.
    builtin: HashSet<u32>,
    /// A pointer has the type it points to.
    types: HashMap<u32, Type>,
    constants: HashMap<u32, u32>,
    /// Variables the entry point lists: since SPIR-V 1.4, all those of the module.
    interface: Option<HashSet<u32>>,
    module: Module,
}

impl Reader {
    fn instruction(&mut self, op: u32, w: &[u32]) -> Result<(), String> {
        let at = |i: usize| w.get(i).copied().ok_or(CUT);
        match op {
            5 => _ = self.names.insert(at(0)?, text(&w[1..])),
            15 if self.interface.is_none() => {
                let name = w.iter().skip(2).position(|w| w.to_le_bytes().contains(&0)).ok_or(CUT)?;
                self.interface = Some(w[name + 3..].iter().copied().collect());
            }
            71 => _ = self.decorations.insert((at(0)?, at(1)?), w.get(2).copied().unwrap_or(1)),
            72 if at(2)? == BUILTIN => _ = self.builtin.insert(at(0)?),
            20 => self.define(at(0)?, Base::Bool),
            21 => self.define(at(0)?, Base::Int { bits: at(1)?, signed: at(2)? == 1 }),
            22 => self.define(at(0)?, Base::Float { bits: at(1)? }),
            25 => self.define(at(0)?, Base::Image { dimension: at(2)?, sampled: at(6)? }),
            26 => self.define(at(0)?, Base::Sampler),
            27 => {
                let base = match self.ty(at(1)?).base {
                    Base::Image { dimension, .. } => Base::SampledImage { dimension },
                    _ => Base::Other,
                };
                self.define(at(0)?, base);
            }
            30 => self.define(at(0)?, Base::Struct),
            // Vector, then matrix: a matrix keeps the number of components of its columns.
            23 => _ = self.types.insert(at(0)?, Type { id: at(0)?, components: at(2)?, ..self.ty(at(1)?) }),
            24 => _ = self.types.insert(at(0)?, Type { id: at(0)?, ..self.ty(at(1)?) }),
            28 => {
                let element = self.ty(at(1)?);
                // A length that is not a plain constant: the game takes the number of the constant for the length.
                let len = self.constants.get(&at(2)?).copied().unwrap_or(at(2)?);
                self.types.insert(at(0)?, Type { slots: element.slots.saturating_mul(len), ..element });
            }
            29 => _ = self.types.insert(at(0)?, Type { slots: 0, ..self.ty(at(1)?) }),
            32 => _ = self.types.insert(at(0)?, self.ty(at(2)?)),
            43 => _ = self.constants.insert(at(1)?, at(2)?),
            59 => return self.variable(self.ty(at(0)?), at(1)?, at(2)?),
            _ => {}
        }
        Ok(())
    }

    fn define(&mut self, id: u32, base: Base) {
        self.types.insert(id, Type { id, base, components: 1, slots: 1 });
    }

    /// A type the rules never look at (void, function…) counts as unknown.
    fn ty(&self, id: u32) -> Type {
        self.types.get(&id).copied().unwrap_or(Type { id, base: Base::Other, components: 1, slots: 1 })
    }

    fn decoration(&self, id: u32, decoration: u32) -> Option<u32> {
        self.decorations.get(&(id, decoration)).copied()
    }

    fn variable(&mut self, ty: Type, id: u32, storage: u32) -> Result<(), String> {
        let listed = self.interface.as_ref().is_some_and(|ids| ids.contains(&id));
        if !listed || self.builtin.contains(&ty.id) || self.decoration(id, BUILTIN).is_some() {
            return Ok(());
        }
        // A block goes by its own name, whatever its instance is called.
        let block = self.decoration(ty.id, BLOCK).is_some();
        let named = |id| self.names.get(&id).filter(|name| !name.is_empty()).cloned();
        let own = if block { named(ty.id) } else { None };
        let name = own.or_else(|| named(id)).unwrap_or_default();
        let kind = match (storage, ty.base) {
            (1 | 3, base) => {
                let location = self.decoration(id, LOCATION).ok_or_else(|| format!("{name}: no location"))?;
                if ty.slots > MOST_SLOTS {
                    return Err(format!("{name}: array of {} elements", ty.slots));
                }
                let variable = Interface {
                    location,
                    base,
                    components: ty.components,
                    slots: ty.slots,
                    flat: self.decoration(id, FLAT).is_some(),
                    component: self.decoration(id, COMPONENT).unwrap_or(0),
                    name,
                };
                let list = if storage == 1 { &mut self.module.inputs } else { &mut self.module.outputs };
                list.push(variable);
                return Ok(());
            }
            (9, _) => {
                self.module.pushed += 1;
                return Ok(());
            }
            (2, _) if block => Kind::Block,
            (2, _) if self.decoration(ty.id, BUFFER_BLOCK).is_some() => Kind::Unsupported,
            (12, _) => Kind::Unsupported,
            (0, Base::SampledImage { dimension }) => Kind::Texture(dimension),
            (0, Base::Image { dimension: DIMENSION_SUBPASS, .. }) => Kind::Attachment(self.decoration(id, ATTACHMENT)),
            (0, Base::Image { sampled: 1 | 2, .. } | Base::Sampler) => Kind::Unsupported,
            _ => return Ok(()),
        };
        if self.decoration(id, SET).is_none() || self.decoration(id, BINDING).is_none() {
            return Err(format!("{name}: no binding"));
        }
        self.module.resources.push(Resource { name, kind });
        Ok(())
    }
}

pub(crate) fn text(words: &[u32]) -> String {
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).take_while(|b| *b != 0).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}
