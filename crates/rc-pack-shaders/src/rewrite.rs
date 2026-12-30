//! SPIR-V of the second compilation, changed into what naga reads and what our images expect. The module comes from
//! the compiler of the game: it is well formed, only what a program may choose is checked.

use hashbrown::{HashMap, HashSet};

use crate::reflect::{self, DIMENSION_BUFFER, DIMENSION_SUBPASS};

/// A buffer of texels becomes an image with rows of this many texels.
pub const TEXELS_PER_ROW: u32 = 1 << ROW_SHIFT;
const ROW_SHIFT: u32 = 12;

/// Above every limit of every card.
const MOST_LOCATIONS: usize = 256;

mod op {
    pub const NAME: u32 = 5;
    pub const LINE: u32 = 8;
    pub const ENTRY_POINT: u32 = 15;
    pub const CAPABILITY: u32 = 17;
    pub const INT: u32 = 21;
    pub const FLOAT: u32 = 22;
    pub const VECTOR: u32 = 23;
    pub const MATRIX: u32 = 24;
    pub const IMAGE_TYPE: u32 = 25;
    pub const SAMPLER: u32 = 26;
    pub const SAMPLED_IMAGE_TYPE: u32 = 27;
    pub const ARRAY: u32 = 28;
    pub const RUNTIME_ARRAY: u32 = 29;
    pub const STRUCT: u32 = 30;
    pub const POINTER: u32 = 32;
    pub const CONSTANT: u32 = 43;
    /// `true`, `false`, number; then the composite one. Each is 7 after the constant it stands for.
    pub const SPEC_CONSTANTS: [u32; 4] = [48, 49, 50, 51];
    pub const FUNCTION: u32 = 54;
    pub const CALL: u32 = 57;
    pub const VARIABLE: u32 = 59;
    pub const LOAD: u32 = 61;
    pub const STORE: u32 = 62;
    pub const ACCESS_CHAIN: u32 = 65;
    pub const IN_BOUNDS_ACCESS_CHAIN: u32 = 66;
    pub const DECORATE: u32 = 71;
    pub const MEMBER_DECORATE: u32 = 72;
    pub const CONSTRUCT: u32 = 80;
    pub const EXTRACT: u32 = 81;
    pub const INSERT: u32 = 82;
    pub const SAMPLED_IMAGE: u32 = 86;
    pub const SAMPLE: u32 = 87;
    pub const SAMPLE_LOD: u32 = 88;
    pub const SAMPLE_COMPARE: u32 = 89;
    pub const SAMPLE_COMPARE_LOD: u32 = 90;
    pub const LAST_SAMPLE: u32 = 97;
    pub const FETCH: u32 = 95;
    pub const READ: u32 = 98;
    pub const IMAGE: u32 = 100;
    pub const SIZE_LOD: u32 = 103;
    pub const SIZE: u32 = 104;
    pub const TO_INT: u32 = 110;
    pub const NEGATE: u32 = 127;
    pub const INT_SUBTRACT: u32 = 130;
    pub const SUBTRACT: u32 = 131;
    pub const SHIFT_RIGHT: u32 = 195;
    pub const AND: u32 = 199;
    /// Vertical derivatives: plain, fine, coarse.
    pub const DERIVATIVES_Y: [u32; 3] = [208, 211, 214];
    pub const RETURN: u32 = 253;
    pub const NO_LINE: u32 = 317;
}

const CAPABILITY_ATTACHMENT: u32 = 40;
const CAPABILITY_BUFFER: u32 = 46;

const STORAGE_CONSTANT: u32 = 0;
const STORAGE_INPUT: u32 = 1;
const STORAGE_UNIFORM: u32 = 2;
const STORAGE_OUTPUT: u32 = 3;
const STORAGE_PRIVATE: u32 = 6;
const STORAGE_BUFFER: u32 = 12;

const SPEC_ID: u32 = 1;
const BLOCK: u32 = 2;
const ARRAY_STRIDE: u32 = 6;
const BUILTIN: u32 = 11;
const INVARIANT: u32 = 18;
const NON_WRITABLE: u32 = 24;
const LOCATION: u32 = 30;
const BINDING: u32 = 33;
const SET: u32 = 34;
const OFFSET: u32 = 35;
const ATTACHMENT: u32 = 43;
const FLAT: u32 = 14;
/// `noperspective`, `flat`, `centroid`, `sample`.
const INTERPOLATION: [u32; 4] = [13, FLAT, 16, 17];

const POSITION: u32 = 0;
const POINT_SIZE: u32 = 1;
const FRAG_COORD: u32 = 15;

const LOD: u32 = 2;
/// Bias, lod, gradients: the image operands that do not depend on the order of the rows.
const ANY_ROWS: u32 = 1 | 2 | 4;

/// A module and what its instructions refer to.
pub(crate) struct Program<'a> {
    header: &'a [u32],
    code: Vec<(u32, &'a [u32])>,
    names: HashMap<u32, String>,
    /// (Target, decoration) to its value.
    decorations: HashMap<(u32, u32), u32>,
    /// Number of the instruction, operands after the identifier.
    types: HashMap<u32, (u32, &'a [u32])>,
    constants: HashMap<u32, u32>,
    /// Identifier, type, storage.
    variables: Vec<(u32, u32, u32)>,
    /// `main`.
    entry: u32,
    fragment: bool,
}

/// What the two programs of a pipeline agree on.
pub(crate) struct Links<'a> {
    /// Binding of each resource of the pipeline, by name; the sampler of an image has the one after it.
    pub bindings: HashMap<&'a str, u32>,
    /// Binding of the height of the target.
    pub height: u32,
    /// The target starts from its top row, and so do these resources; `None`: every image starts from the bottom one.
    pub screen: Option<&'a [&'a str]>,
    /// DX12 has no size of points.
    pub dx12: bool,
    /// How the fragment program reads each location.
    pub interpolation: HashMap<u32, Vec<u32>>,
}

impl<'a> Program<'a> {
    pub(crate) fn read(words: &'a [u32]) -> Result<Self, String> {
        let mut program = Program {
            header: &words[..5],
            code: reflect::instructions(words)?,
            names: HashMap::new(),
            decorations: HashMap::new(),
            types: HashMap::new(),
            constants: HashMap::new(),
            variables: Vec::new(),
            entry: 0,
            fragment: false,
        };
        for &(op, w) in &program.code {
            match op {
                op::NAME => _ = program.names.insert(w[0], reflect::text(&w[1..])),
                op::ENTRY_POINT => (program.fragment, program.entry) = (w[0] == 4, w[1]),
                op::DECORATE => _ = program.decorations.insert((w[0], w[1]), w.get(2).copied().unwrap_or(1)),
                op::INT..=op::POINTER => _ = program.types.insert(w[0], (op, &w[1..])),
                op::CONSTANT | 50 => _ = program.constants.insert(w[1], w[2]),
                op::VARIABLE => program.variables.push((w[1], program.types[&w[0]].1[1], w[2])),
                _ => {}
            }
        }
        Ok(program)
    }

    /// Whether the compiled program needs one of these instructions (of the set `GLSL.std.450`), or plain ones.
    pub(crate) fn uses(&self, extended: &[u32], plain: &[u32]) -> bool {
        self.code.iter().any(|(op, w)| plain.contains(op) || *op == 12 && extended.contains(&w[3]))
    }

    fn decoration(&self, id: u32, decoration: u32) -> Option<u32> {
        self.decorations.get(&(id, decoration)).copied()
    }

    /// Image that is a buffer of texels of whole 32-bit numbers without a sign.
    fn is_wide(&self, image: u32) -> bool {
        let (_, w) = self.types[&image];
        w[1] == DIMENSION_BUFFER && matches!(self.types.get(&w[0]), Some((op::INT, [32, 0])))
    }

    /// Element and length of an array, column and number of columns of a matrix.
    fn elements(&self, ty: u32) -> Option<(u32, u32)> {
        match self.types[&ty] {
            (op::ARRAY, w) => Some((w[0], self.constants.get(&w[1]).copied().unwrap_or(u32::MAX))),
            (op::MATRIX, w) => Some((w[0], w[1])),
            _ => None,
        }
    }

    /// Types of a variable, one per location it takes.
    fn pieces(&self, ty: u32, out: &mut Vec<u32>) -> Result<(), String> {
        if out.len() > MOST_LOCATIONS {
            return Err("too many locations".into());
        }
        let Some((element, count)) = self.elements(ty) else {
            out.push(ty);
            return Ok(());
        };
        (0..count).try_for_each(|_| self.pieces(element, out))
    }

    /// Variables the program chose a location for.
    fn located(&self, storage: u32) -> impl Iterator<Item = (u32, u32, u32)> {
        let of =
            move |&(id, ty, s): &(u32, u32, u32)| (s == storage).then_some((id, ty, self.decoration(id, LOCATION)?));
        self.variables.iter().filter_map(of)
    }

    /// For [`Links::interpolation`].
    pub(crate) fn interpolation(&self) -> Result<HashMap<u32, Vec<u32>>, String> {
        let mut out = HashMap::new();
        for (id, ty, location) in self.located(STORAGE_INPUT) {
            let mut pieces = Vec::new();
            self.pieces(ty, &mut pieces)?;
            let own: Vec<u32> = INTERPOLATION.into_iter().filter(|d| self.decoration(id, *d).is_some()).collect();
            out.extend((location..).zip(&pieces).map(|(location, _)| (location, own.clone())));
        }
        Ok(out)
    }

    /// The module, changed:
    /// - each image and its sampler are two resources, joined again just before they are read;
    /// - a buffer of texels is an image of two dimensions, [`TEXELS_PER_ROW`] wide, or a storage buffer if it holds
    ///   whole 32-bit numbers without a sign;
    /// - an attachment of the running pass is an image, read at the pixel of the fragment;
    /// - resources have the bindings of `links`, in group 0;
    /// - arrays and matrices between the programs are split, one variable per location (naga has no other), and an
    ///   output of the fragment program always has four components (wgpu asks for those of the target);
    /// - on a target that starts from the top, `gl_FragCoord`, vertical derivatives and the images that start from the
    ///   top too are turned over: the program still sees those of the game, which start from the bottom;
    /// - what DX12 does its own way is put right ([`Links::dx12`]); the interpolation is that of the fragment program,
    ///   the only one Vulkan looks at; the position is `invariant`, for the pipelines that draw the same faces again
    ///   where the depth is equal;
    /// - constants a pipeline could change have their own value, and there are no line numbers.
    pub(crate) fn rewrite(&self, links: &Links<'_>) -> Result<Vec<u32>, String> {
        let mut r = Rewriter::new(self, links);
        r.resources()?;
        r.interface()?;
        for &(op, w) in &self.code {
            r.instruction(op, w)?;
        }
        let mut out = self.header.to_vec();
        out[3] = r.next;
        for part in [&r.head, &r.annotations, &r.globals, &r.added, &r.body] {
            out.extend(part);
        }
        Ok(out)
    }
}

/// Variable of the interface that became private: copied from (inputs) or to (outputs) one variable per location.
struct Moved {
    variable: u32,
    ty: u32,
    pieces: Vec<u32>,
}

struct Rewriter<'a> {
    program: &'a Program<'a>,
    links: &'a Links<'a>,
    next: u32,
    /// Types and numbers by content: naga takes two equal ones for different types here and there.
    known: HashMap<(u32, Vec<u32>), u32>,
    /// Parts of the module, in their order.
    head: Vec<u32>,
    annotations: Vec<u32>,
    globals: Vec<u32>,
    added: Vec<u32>,
    body: Vec<u32>,
    /// Variables declared again in `added`.
    again: HashSet<u32>,
    /// Image variable to its type and the variable of its sampler.
    images: HashMap<u32, (u32, u32)>,
    /// Variables of buffers of texels that are storage buffers.
    buffers: HashSet<u32>,
    /// The program reads attachments of the running pass, at the pixel this variable gives.
    attachments: bool,
    pixel: Option<u32>,
    /// That variable, if the program does not have it.
    added_input: Option<u32>,
    /// Value loaded from an image variable, to this variable.
    loaded: HashMap<u32, u32>,
    inputs: Vec<Moved>,
    outputs: Vec<Moved>,
    /// `gl_FragCoord`, the variable that replaces it as an input, the variable of the height of the target.
    frag_coord: Option<(u32, u32, Option<u32>)>,
    /// Pointers that are private now.
    private: HashSet<u32>,
    /// Pointers to the size of the point.
    point_size: HashSet<u32>,
    function: u32,
    /// The inputs are still to be copied: the variables of a function come first.
    starting: bool,
}

fn put(out: &mut Vec<u32>, op: u32, operands: &[u32]) {
    out.push((operands.len() as u32 + 1) << 16 | op);
    out.extend(operands);
}

impl<'a> Rewriter<'a> {
    fn new(program: &'a Program<'a>, links: &'a Links<'a>) -> Self {
        let types = program.types.iter().map(|(id, (op, w))| ((*op, w.to_vec()), *id));
        let constants = program.code.iter().filter(|(op, _)| *op == op::CONSTANT);
        let constants = constants.map(|(op, w)| ((*op, [&w[..1], &w[2..]].concat()), w[1]));
        Rewriter {
            program,
            links,
            next: program.header[3],
            known: types.chain(constants).collect(),
            head: Vec::new(),
            annotations: Vec::new(),
            globals: Vec::new(),
            added: Vec::new(),
            body: Vec::new(),
            again: HashSet::new(),
            images: HashMap::new(),
            buffers: HashSet::new(),
            attachments: false,
            pixel: None,
            added_input: None,
            loaded: HashMap::new(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            frag_coord: None,
            private: HashSet::new(),
            point_size: HashSet::new(),
            function: 0,
            starting: false,
        }
    }

    fn id(&mut self) -> u32 {
        self.next += 1;
        self.next - 1
    }

    /// A type, or a number (operands: type, value).
    fn global(&mut self, op: u32, operands: &[u32]) -> u32 {
        if let Some(id) = self.known.get(&(op, operands.to_vec())) {
            return *id;
        }
        let id = self.id();
        let first = if op == op::CONSTANT { 1 } else { 0 };
        put(&mut self.added, op, &[&operands[..first], &[id], &operands[first..]].concat());
        self.known.insert((op, operands.to_vec()), id);
        id
    }

    fn float(&mut self) -> u32 {
        self.global(op::FLOAT, &[32])
    }

    /// Type of a whole number, that of two, and `value`.
    fn int(&mut self, value: u32) -> (u32, u32, u32) {
        let int = self.global(op::INT, &[32, 1]);
        (int, self.global(op::VECTOR, &[int, 2]), self.global(op::CONSTANT, &[int, value]))
    }

    fn declare(&mut self, id: u32, ty: u32, storage: u32) {
        let pointer = self.global(op::POINTER, &[storage, ty]);
        put(&mut self.added, op::VARIABLE, &[pointer, id, storage]);
    }

    fn decorate(&mut self, id: u32, decoration: u32, value: &[u32]) {
        put(&mut self.annotations, op::DECORATE, &[&[id, decoration], value].concat());
    }

    fn bind(&mut self, id: u32, binding: u32) {
        self.decorate(id, SET, &[0]);
        self.decorate(id, BINDING, &[binding]);
    }

    /// Instruction of a function that gives a value.
    fn value(&mut self, op: u32, ty: u32, operands: &[u32]) -> u32 {
        let id = self.id();
        put(&mut self.body, op, &[&[ty, id], operands].concat());
        id
    }

    fn resources(&mut self) -> Result<(), String> {
        let program = self.program;
        for &(id, ty, storage) in &program.variables {
            if !matches!(storage, STORAGE_CONSTANT | STORAGE_UNIFORM) {
                continue;
            }
            let (kind, w) = program.types[&ty];
            let named = |id| program.names.get(&id).filter(|name| !name.is_empty());
            let own = if kind == op::STRUCT { named(ty) } else { None };
            let name = own.or_else(|| named(id)).map(String::as_str).unwrap_or_default();
            let attachment = kind == op::IMAGE_TYPE && w[1] == DIMENSION_SUBPASS;
            if !attachment && !matches!(kind, op::STRUCT | op::SAMPLED_IMAGE_TYPE) {
                return Err(format!("{name}: array, or resource of another kind"));
            }
            let binding = *self.links.bindings.get(name).ok_or_else(|| format!("{name}: unknown resource"))?;
            self.bind(id, binding);
            self.attachments |= attachment;
            if kind == op::SAMPLED_IMAGE_TYPE && self.program.is_wide(w[0]) {
                self.again.insert(id);
                self.buffers.insert(id);
                self.declare_buffer(id);
            } else if kind == op::SAMPLED_IMAGE_TYPE {
                self.again.insert(id);
                self.declare(id, w[0], STORAGE_CONSTANT);
                let (sampler, ty) = (self.id(), self.global(op::SAMPLER, &[]));
                self.declare(sampler, ty, STORAGE_CONSTANT);
                self.bind(sampler, binding + 1);
                self.images.insert(id, (w[0], sampler));
            }
        }
        Ok(())
    }

    fn declare_buffer(&mut self, id: u32) {
        let uint = self.global(op::INT, &[32, 0]);
        let texel = self.global(op::VECTOR, &[uint, 4]);
        let (texels, block) = (self.id(), self.id());
        put(&mut self.added, op::RUNTIME_ARRAY, &[texels, texel]);
        self.decorate(texels, ARRAY_STRIDE, &[16]);
        put(&mut self.added, op::STRUCT, &[block, texels]);
        self.decorate(block, BLOCK, &[]);
        put(&mut self.annotations, op::MEMBER_DECORATE, &[block, 0, OFFSET, 0]);
        self.declare(id, block, STORAGE_BUFFER);
        // On the variable: naga does not take it from the member.
        self.decorate(id, NON_WRITABLE, &[]);
    }

    fn interface(&mut self) -> Result<(), String> {
        let (program, links) = (self.program, self.links);
        for storage in [STORAGE_INPUT, STORAGE_OUTPUT] {
            let output = storage == STORAGE_OUTPUT;
            for (id, ty, location) in program.located(storage) {
                let mut types = Vec::new();
                program.pieces(ty, &mut types)?;
                if output && program.fragment {
                    types = types.into_iter().map(|ty| self.four(ty)).collect();
                }
                let between = output != program.fragment;
                // Whole numbers must be `flat`, even those that the fragment program does not read.
                let interpolation = |location| links.interpolation.get(&location).map_or(&[FLAT][..], |own| own);
                if types == [ty] {
                    if output && between {
                        interpolation(location).iter().for_each(|d| self.decorate(id, *d, &[]));
                    }
                    continue;
                }
                let mut pieces = Vec::new();
                for (location, ty) in (location..).zip(types) {
                    let piece = self.id();
                    self.declare(piece, ty, storage);
                    self.decorate(piece, LOCATION, &[location]);
                    if between {
                        interpolation(location).iter().for_each(|d| self.decorate(piece, *d, &[]));
                    }
                    pieces.push(piece);
                }
                self.make_private(id, ty);
                let list = if output { &mut self.outputs } else { &mut self.inputs };
                list.push(Moved { variable: id, ty, pieces });
            }
        }
        let is_coord = |&&(id, _, storage): &&(u32, u32, u32)| {
            storage == STORAGE_INPUT && program.decoration(id, BUILTIN) == Some(FRAG_COORD)
        };
        let coord = program.variables.iter().find(is_coord);
        self.pixel = coord.map(|(id, ..)| *id);
        if links.screen.is_some()
            && let Some(&(id, ty, _)) = coord
        {
            let input = self.id();
            self.make_private(id, ty);
            self.declare(input, ty, STORAGE_INPUT);
            self.decorate(input, BUILTIN, &[FRAG_COORD]);
            let height = links.screen.is_some().then(|| {
                let (block, height, float) = (self.id(), self.id(), self.float());
                put(&mut self.added, op::STRUCT, &[block, float]);
                self.decorate(block, BLOCK, &[]);
                put(&mut self.annotations, op::MEMBER_DECORATE, &[block, 0, OFFSET, 0]);
                self.declare(height, block, STORAGE_UNIFORM);
                self.bind(height, links.height);
                height
            });
            self.frag_coord = Some((id, input, height));
            self.pixel = Some(input);
        }
        if self.attachments && self.pixel.is_none() {
            let (input, float) = (self.id(), self.float());
            let four = self.four(float);
            self.declare(input, four, STORAGE_INPUT);
            self.decorate(input, BUILTIN, &[FRAG_COORD]);
            self.pixel = Some(input);
            self.added_input = Some(input);
        }
        Ok(())
    }

    fn make_private(&mut self, id: u32, ty: u32) {
        self.again.insert(id);
        self.private.insert(id);
        self.declare(id, ty, STORAGE_PRIVATE);
    }

    /// Scalar of a scalar or of a vector.
    fn scalar(&self, ty: u32) -> u32 {
        match self.program.types.get(&ty) {
            Some((op::VECTOR, w)) => w[0],
            _ => ty,
        }
    }

    /// Vector of four components of the same kind.
    fn four(&mut self, ty: u32) -> u32 {
        self.global(op::VECTOR, &[self.scalar(ty), 4])
    }

    /// Start of `main`.
    fn copy_inputs(&mut self) {
        for moved in std::mem::take(&mut self.inputs) {
            let whole = self.gather(moved.ty, &mut moved.pieces.iter());
            put(&mut self.body, op::STORE, &[moved.variable, whole]);
        }
        if let Some((private, input, height)) = self.frag_coord {
            let float = self.float();
            let four = self.four(float);
            let mut coord = self.value(op::LOAD, four, &[input]);
            if let Some(height) = height {
                let (_, _, zero) = self.int(0);
                let pointer = self.global(op::POINTER, &[STORAGE_UNIFORM, float]);
                let height = self.value(op::ACCESS_CHAIN, pointer, &[height, zero]);
                let height = self.value(op::LOAD, float, &[height]);
                let y = self.value(op::EXTRACT, float, &[coord, 1]);
                let y = self.value(op::SUBTRACT, float, &[height, y]);
                coord = self.value(op::INSERT, four, &[y, coord, 1]);
            }
            put(&mut self.body, op::STORE, &[private, coord]);
        }
    }

    /// A value made of what the next variables hold.
    fn gather(&mut self, ty: u32, pieces: &mut std::slice::Iter<'_, u32>) -> u32 {
        let Some((element, count)) = self.program.elements(ty) else {
            let piece = pieces.next().copied().unwrap_or_default();
            return self.value(op::LOAD, ty, &[piece]);
        };
        let parts: Vec<u32> = (0..count).map(|_| self.gather(element, pieces)).collect();
        self.value(op::CONSTRUCT, ty, &parts)
    }

    /// The other way, at each end of `main`.
    fn copy_outputs(&mut self) {
        let outputs = std::mem::take(&mut self.outputs);
        for moved in &outputs {
            let whole = self.value(op::LOAD, moved.ty, &[moved.variable]);
            self.scatter(whole, moved.ty, &mut moved.pieces.iter());
        }
        self.outputs = outputs;
    }

    fn scatter(&mut self, value: u32, ty: u32, pieces: &mut std::slice::Iter<'_, u32>) {
        if let Some((element, count)) = self.program.elements(ty) {
            for i in 0..count {
                let part = self.value(op::EXTRACT, element, &[value, i]);
                self.scatter(part, element, pieces);
            }
            return;
        }
        let mut value = value;
        let components = if let (op::VECTOR, w) = self.program.types[&ty] { w[1] } else { 1 };
        if self.program.fragment && components < 4 {
            // What Vulkan leaves undefined: black, opaque.
            let scalar = self.scalar(ty);
            let one = if self.program.types[&scalar].0 == op::FLOAT { 1.0f32.to_bits() } else { 1 };
            let (zero, one) = (self.global(op::CONSTANT, &[scalar, 0]), self.global(op::CONSTANT, &[scalar, one]));
            let rest = [zero, zero, one];
            let four = self.four(ty);
            value = self.value(op::CONSTRUCT, four, &[&[value], &rest[components as usize - 1..]].concat());
        }
        let piece = pieces.next().copied().unwrap_or_default();
        put(&mut self.body, op::STORE, &[piece, value]);
    }

    fn instruction(&mut self, op: u32, w: &[u32]) -> Result<(), String> {
        if self.starting && !matches!(op, op::VARIABLE | op::LINE | op::NO_LINE) && op != 248 {
            self.starting = false;
            self.copy_inputs();
        }
        match op {
            op::LINE | op::NO_LINE => {}
            op::CAPABILITY if matches!(w[0], CAPABILITY_BUFFER | CAPABILITY_ATTACHMENT) => {}
            op::ENTRY_POINT => self.entry_point(w),
            op::DECORATE if self.again.contains(&w[0]) || matches!(w[1], BINDING | SET | SPEC_ID | ATTACHMENT) => {}
            op::DECORATE if !self.program.fragment && INTERPOLATION.contains(&w[1]) => {}
            op::MEMBER_DECORATE if w[2..] == [BUILTIN, POSITION] => {
                put(&mut self.head, op, w);
                put(&mut self.annotations, op, &[w[0], w[1], INVARIANT]);
            }
            op::IMAGE_TYPE if w[2] == DIMENSION_BUFFER => {
                put(&mut self.globals, op, &[&w[..2], &[1], &w[3..]].concat());
            }
            // Its texels are then fetched like those of any image.
            op::IMAGE_TYPE if w[2] == DIMENSION_SUBPASS => {
                put(&mut self.globals, op, &[&w[..2], &[1], &w[3..6], &[1], &w[7..]].concat());
            }
            op::VARIABLE if self.again.contains(&w[1]) => {}
            _ if op::SPEC_CONSTANTS.contains(&op) => put(&mut self.globals, op - 7, w),
            // Undefined value, types, constants, variables.
            1 | 19..=52 | op::VARIABLE if self.function == 0 => put(&mut self.globals, op, w),
            op::FUNCTION => {
                self.function = w[1];
                self.starting = w[1] == self.program.entry;
                put(&mut self.body, op, w);
            }
            _ if self.function == 0 => put(&mut self.head, op, w),
            op::LOAD if self.buffers.contains(&w[2]) => _ = self.loaded.insert(w[1], w[2]),
            op::LOAD if self.images.contains_key(&w[2]) => {
                let (image, sampler) = self.images[&w[2]];
                let sampler_type = self.global(op::SAMPLER, &[]);
                let image = self.value(op::LOAD, image, &[w[2]]);
                let sampler = self.value(op::LOAD, sampler_type, &[sampler]);
                put(&mut self.body, op::SAMPLED_IMAGE, &[w[0], w[1], image, sampler]);
                self.loaded.insert(w[1], w[2]);
            }
            op::ACCESS_CHAIN | op::IN_BOUNDS_ACCESS_CHAIN if self.private.contains(&w[2]) => {
                let pointer = self.global(op::POINTER, &[STORAGE_PRIVATE, self.program.types[&w[0]].1[1]]);
                self.private.insert(w[1]);
                put(&mut self.body, op, &[&[pointer], &w[1..]].concat());
            }
            op::ACCESS_CHAIN | op::IN_BOUNDS_ACCESS_CHAIN if self.links.dx12 && self.is_point_size(w) => {
                self.point_size.insert(w[1]);
            }
            op::STORE if self.point_size.contains(&w[0]) => {}
            _ if op::DERIVATIVES_Y.contains(&op) && self.links.screen.is_some() => {
                let down = self.value(op, w[0], &w[2..]);
                put(&mut self.body, op::NEGATE, &[w[0], w[1], down]);
            }
            op::READ => self.read_attachment(w)?,
            op::SAMPLE..=op::SIZE if self.loaded.contains_key(&w[2]) => self.image(op, w)?,
            op::CALL if w[3..].iter().any(|a| self.images.contains_key(a) || self.loaded.contains_key(a)) => {
                return Err("image given to a function the compiler keeps".into());
            }
            op::RETURN if self.function == self.program.entry => {
                self.copy_outputs();
                put(&mut self.body, op, w);
            }
            _ => put(&mut self.body, op, w),
        }
        Ok(())
    }

    fn entry_point(&mut self, w: &[u32]) {
        let name = w[2..].iter().position(|w| w.to_le_bytes().contains(&0)).unwrap_or_default();
        let (start, interface) = w.split_at(name + 3);
        let mut out = start.to_vec();
        for id in interface {
            match self.inputs.iter().chain(&self.outputs).find(|moved| moved.variable == *id) {
                Some(moved) => out.extend(&moved.pieces),
                None => out.push(self.frag_coord.filter(|(old, ..)| old == id).map_or(*id, |(_, input, _)| input)),
            }
        }
        out.extend(self.added_input);
        put(&mut self.head, op::ENTRY_POINT, &out);
    }

    /// Whether this chain leads to `gl_PointSize`.
    fn is_point_size(&self, w: &[u32]) -> bool {
        let Some((_, ty, _)) = self.program.variables.iter().find(|(id, ..)| *id == w[2]) else { return false };
        let member = w.get(3).and_then(|index| self.program.constants.get(index));
        self.program.code.iter().any(|(op, d)| {
            *op == op::MEMBER_DECORATE && d[0] == *ty && Some(&d[1]) == member && d[2..] == [BUILTIN, POINT_SIZE]
        })
    }

    /// Read of an attachment: result type, result, image, then the distance to the pixel, always zero. The images of a
    /// pass all start from the same row: nothing is turned over.
    fn read_attachment(&mut self, w: &[u32]) -> Result<(), String> {
        let pixel = self.pixel.filter(|_| self.attachments).ok_or("image read without a sampler")?;
        let float = self.float();
        let (four, (int, two, zero)) = (self.four(float), self.int(0));
        let pixel = self.value(op::LOAD, four, &[pixel]);
        let [x, y] = [0, 1].map(|i| {
            let at = self.value(op::EXTRACT, float, &[pixel, i]);
            self.value(op::TO_INT, int, &[at])
        });
        let at = self.value(op::CONSTRUCT, two, &[x, y]);
        put(&mut self.body, op::FETCH, &[w[0], w[1], w[2], at, LOD, zero]);
        Ok(())
    }

    /// Read of an image: result type, result, image, then the coordinates and the rest.
    fn image(&mut self, op: u32, w: &[u32]) -> Result<(), String> {
        let (program, variable) = (self.program, self.loaded[&w[2]]);
        let name = program.names.get(&variable).map(String::as_str).unwrap_or_default();
        if self.buffers.contains(&variable) {
            match op {
                op::IMAGE => _ = self.loaded.insert(w[1], variable),
                op::FETCH => {
                    let (_, _, zero) = self.int(0);
                    let pointer = self.global(op::POINTER, &[STORAGE_BUFFER, w[0]]);
                    let texel = self.value(op::ACCESS_CHAIN, pointer, &[variable, zero, w[3]]);
                    put(&mut self.body, op::LOAD, &[w[0], w[1], texel]);
                }
                _ => return Err(format!("{name}: size of a buffer of texels")),
            }
            return Ok(());
        }
        if op == op::IMAGE {
            self.loaded.insert(w[1], variable);
            put(&mut self.body, op, w);
            return Ok(());
        }
        let (image, _) = self.images[&variable];
        if program.types[&image].1[1] == DIMENSION_BUFFER {
            if op != op::FETCH {
                return Err(format!("{name}: size of a buffer of texels"));
            }
            let (int, two, mask) = self.int(TEXELS_PER_ROW - 1);
            let ((_, _, shift), (_, _, zero)) = (self.int(ROW_SHIFT), self.int(0));
            let x = self.value(op::AND, int, &[w[3], mask]);
            let y = self.value(op::SHIFT_RIGHT, int, &[w[3], shift]);
            let at = self.value(op::CONSTRUCT, two, &[x, y]);
            put(&mut self.body, op, &[w[0], w[1], w[2], at, LOD, zero]);
            return Ok(());
        }
        let turned = self.links.screen.is_some_and(|images| images.contains(&name));
        if !turned || op > op::LAST_SAMPLE {
            put(&mut self.body, op, w);
            return Ok(());
        }
        let operands = match op {
            op::SAMPLE_COMPARE | op::SAMPLE_COMPARE_LOD => w.get(5),
            _ => w.get(4),
        };
        let at = match op {
            _ if operands.is_some_and(|operands| operands & !ANY_ROWS != 0) => None,
            op::FETCH => {
                let ((int, two, one), (_, _, zero)) = (self.int(1), self.int(0));
                let lod = if operands == Some(&LOD) { w[5] } else { zero };
                let size = self.value(op::SIZE_LOD, two, &[w[2], lod]);
                let height = self.value(op::EXTRACT, int, &[size, 1]);
                let last = self.value(op::INT_SUBTRACT, int, &[height, one]);
                let (x, y) = (self.value(op::EXTRACT, int, &[w[3], 0]), self.value(op::EXTRACT, int, &[w[3], 1]));
                let y = self.value(op::INT_SUBTRACT, int, &[last, y]);
                Some(self.value(op::CONSTRUCT, two, &[x, y]))
            }
            op::SAMPLE | op::SAMPLE_LOD | op::SAMPLE_COMPARE | op::SAMPLE_COMPARE_LOD => {
                let float = self.float();
                let two = self.global(op::VECTOR, &[float, 2]);
                let one = self.global(op::CONSTANT, &[float, 1.0f32.to_bits()]);
                // With a depth to compare to, the coordinates have a third component.
                let (x, y) = (self.value(op::EXTRACT, float, &[w[3], 0]), self.value(op::EXTRACT, float, &[w[3], 1]));
                let y = self.value(op::SUBTRACT, float, &[one, y]);
                Some(self.value(op::CONSTRUCT, two, &[x, y]))
            }
            _ => None,
        };
        let at = at.ok_or_else(|| format!("{name}: read of a screen image that cannot be turned over"))?;
        put(&mut self.body, op, &[&w[..3], &[at], &w[4..]].concat());
        Ok(())
    }
}
