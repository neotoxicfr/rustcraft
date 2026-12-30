//! Table of the render pipelines: format, cache, and the real extraction when the game is installed.

use std::cell::Cell;

use super::*;
use crate::game::VERSION;
use crate::symlinks::tests::Gone;

/// The extractor's side of the format (`PipelineExtractor.java`), for tables made here.
struct Writer(Vec<u8>);

impl Writer {
    fn u32(&mut self, v: u32) {
        self.0.extend(v.to_le_bytes());
    }
    fn flag(&mut self, v: bool) {
        self.0.push(u8::from(v));
    }
    fn text(&mut self, s: &str) {
        self.u32(s.len() as u32);
        self.0.extend(s.as_bytes());
    }
    fn format(&mut self, f: Format) {
        self.text(name(Component::ALL, f.component));
        self.0.push(f.count);
    }
    fn equation(&mut self, e: BlendEquation) {
        self.text(name(BlendFactor::ALL, e.source));
        self.text(name(BlendFactor::ALL, e.destination));
        self.text(name(BlendOp::ALL, e.op));
    }
}

fn name<T: PartialEq>(all: &[(T, &'static str)], value: T) -> &'static str {
    all.iter().find(|(v, _)| *v == value).expect("named constant").1
}

fn encode(table: &ShaderTable, version: &str) -> Vec<u8> {
    let mut w = Writer(Vec::new());
    w.text(version);
    w.u32(table.pipelines.len() as u32);
    for p in &table.pipelines {
        w.text(&p.name);
        w.u32(p.required);
        w.text(&p.vertex);
        w.text(&p.fragment);
        w.u32(p.defines.len() as u32);
        for (define, value) in &p.defines {
            w.text(define);
            w.flag(value.is_some());
            if let Some(v) = value {
                w.text(v);
            }
        }
        w.u32(p.resources.len() as u32);
        for r in &p.resources {
            w.text(&r.name);
            match r.kind {
                ResourceKind::Texture => w.text("COMBINED_IMAGE_SAMPLER"),
                ResourceKind::UniformBlock => w.text("UNIFORM_BUFFER"),
                ResourceKind::TexelBuffer(f) => {
                    w.text("TEXEL_BUFFER");
                    w.format(f);
                }
                ResourceKind::InputAttachment => w.text("INPUT_ATTACHMENT"),
            }
        }
        w.u32(p.inputs.len() as u32);
        p.inputs.iter().for_each(|used| w.flag(*used));
        w.u32(p.vertex_buffers.len() as u32);
        for b in &p.vertex_buffers {
            for v in [b.slot, b.stride, b.step_rate, b.attributes.len() as u32] {
                w.u32(v);
            }
            for a in &b.attributes {
                w.text(&a.name);
                w.u32(a.offset);
                w.format(a.format);
            }
        }
        w.u32(p.targets.len() as u32);
        for t in &p.targets {
            w.flag(t.is_some());
            let Some(t) = t else { continue };
            w.format(t.format);
            w.flag(t.blend.is_some());
            if let Some(b) = t.blend {
                w.equation(b.color);
                w.equation(b.alpha);
            }
            w.0.push(t.write_mask);
        }
        w.flag(p.depth.is_some());
        if let Some(d) = p.depth {
            w.text(name(Compare::ALL, d.compare));
            w.flag(d.write);
            w.u32(d.bias_slope.to_bits());
            w.u32(d.bias_constant.to_bits());
        }
        w.flag(p.cull);
        w.flag(p.wireframe);
        w.text(name(Topology::ALL, p.topology));
        w.u32(p.push_constants);
    }
    w.0
}

/// Every field away from its zero value, then every field empty.
fn sample() -> ShaderTable {
    let format = |component, count| Format { component, count };
    let equation = |source, destination, op| BlendEquation { source, destination, op };
    let full = Pipeline {
        name: "test:pipeline/full".into(),
        required: 0x00a0_0f01,
        vertex: "test:core/a".into(),
        fragment: "test:core/b".into(),
        defines: vec![("CUTOUT".into(), Some("0.5".into())), ("EMISSIVE".into(), None)],
        resources: vec![
            Resource { name: "Bounds".into(), kind: ResourceKind::InputAttachment },
            Resource { name: "Faces".into(), kind: ResourceKind::TexelBuffer(format(Component::Sint8, 1)) },
            Resource { name: "Fog".into(), kind: ResourceKind::UniformBlock },
            Resource { name: "Sampler0".into(), kind: ResourceKind::Texture },
        ],
        inputs: vec![true, false, true],
        vertex_buffers: vec![VertexBuffer {
            slot: 1,
            stride: 20,
            step_rate: 1,
            attributes: vec![
                Attribute { name: "Position".into(), offset: 0, format: format(Component::Float32, 3) },
                Attribute { name: "Light".into(), offset: 12, format: format(Component::Sint16, 2) },
                Attribute { name: "Color".into(), offset: 16, format: format(Component::Unorm8, 4) },
            ],
        }],
        targets: vec![
            None,
            Some(ColorTarget {
                format: format(Component::Float16, 4),
                blend: Some(Blend {
                    color: equation(BlendFactor::SrcAlpha, BlendFactor::OneMinusSrcAlpha, BlendOp::Add),
                    alpha: equation(BlendFactor::One, BlendFactor::Zero, BlendOp::Max),
                }),
                write_mask: 7,
            }),
            Some(ColorTarget { format: format(Component::Unorm8, 4), blend: None, write_mask: 15 }),
        ],
        depth: Some(Depth { compare: Compare::GreaterEqual, write: true, bias_slope: 1.0, bias_constant: 10.0 }),
        cull: true,
        wireframe: true,
        topology: Topology::Quads,
        push_constants: 64,
    };
    let empty = Pipeline {
        name: "test:pipeline/empty".into(),
        required: 0,
        inputs: Vec::new(),
        defines: Vec::new(),
        resources: Vec::new(),
        vertex_buffers: Vec::new(),
        targets: Vec::new(),
        depth: None,
        cull: false,
        wireframe: false,
        topology: Topology::Triangles,
        push_constants: 0,
        ..full.clone()
    };
    ShaderTable { pipelines: vec![empty, full] }
}

fn folder(name: &str) -> (std::path::PathBuf, Gone) {
    let dir = Path::new("../../target").join(format!("rc-data-shaders-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    (dir.clone(), Gone(dir))
}

#[test]
fn reads_back_what_is_written() {
    let bytes = encode(&sample(), VERSION);
    assert_eq!(decode(&bytes, VERSION).unwrap(), sample());
    // Damaged file: an error at whatever byte it stops, never a panic nor a shorter table.
    for end in 0..bytes.len() {
        assert!(decode(&bytes[..end], VERSION).is_err(), "cut at byte {end}");
    }
    assert!(decode(&[&bytes[..], &[0]].concat(), VERSION).is_err(), "data left over");
    let other = decode(&bytes, "another").unwrap_err().to_string();
    assert!(other.contains(VERSION) && other.contains("another"), "{other}");
}

/// A constant this version of the reader does not know (packed format, new blend…) is named in the
/// error, never replaced by another one.
#[test]
fn unknown_constants_are_refused_by_name() {
    let bytes = encode(&sample(), VERSION);
    for known in ["SINT_8", "UNIFORM_BUFFER", "INPUT_ATTACHMENT", "ONE_MINUS_SRC_ALPHA", "MAX", "GREATER_THAN_OR_EQUAL", "QUADS"] {
        let at = bytes.windows(known.len()).position(|w| w == known.as_bytes()).expect(known);
        let mut changed = bytes.clone();
        changed[at] = b'?';
        let message = decode(&changed, VERSION).unwrap_err().to_string();
        assert!(message.contains(&format!("?{}", &known[1..])), "{known}: {message}");
    }
}

/// The game is asked once per version and extractor source; a damaged file is asked for again.
#[test]
fn asks_the_game_only_when_the_cache_does_not_answer() {
    let (dir, _gone) = folder("cache");
    let asked = Cell::new(0);
    let load = |version: &str, source: &str| {
        let answer = || {
            asked.set(asked.get() + 1);
            Ok(encode(&sample(), version))
        };
        assert_eq!(load_or_extract(&dir, version, source, answer).unwrap(), sample());
        asked.get()
    };
    assert_eq!(load(VERSION, "source"), 1, "no cache");
    assert_eq!(load(VERSION, "source"), 1, "cache");
    assert_eq!(load(VERSION, "source changed"), 2, "extractor changed");
    assert_eq!(load("26.4", "source changed"), 3, "game version changed");
    assert_eq!(load("26.4", "source changed"), 3, "cache");

    let path = dir.join("shader_pipelines.bin");
    let whole = std::fs::read(&path).unwrap();
    std::fs::write(&path, &whole[..whole.len() - 1]).unwrap();
    assert_eq!(load("26.4", "source changed"), 4, "file cut short");
    assert_eq!(std::fs::read(&path).unwrap(), whole, "file repaired");

    // An extraction that fails, or answers nonsense, is an error and leaves the file alone.
    let failed = load_or_extract(&dir, VERSION, "s", || Err(Error::Java("stopped".into())));
    assert!(failed.is_err_and(|e| e.to_string().contains("stopped")));
    assert!(load_or_extract(&dir, VERSION, "s", || Ok(vec![1, 2, 3])).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), whole);
    let files: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|f| f.unwrap().file_name()).collect();
    assert_eq!(files, ["shader_pipelines.bin"], "nothing left behind");
}

/// The real extraction. Skipped without the whole installation of the game and its Java.
#[test]
fn table_of_the_installed_game() {
    let Some(install) = locate(VERSION).ok().filter(|i| i.java.is_some() && client_classpath(i).is_some()) else {
        eprintln!("game installation or its Java not found: test skipped");
        return;
    };
    let (dir, _gone) = folder("game");
    let body = extract(&install, &dir).expect("extraction");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "working folder left behind");
    let table = decode(&body, VERSION).expect("table");
    // The reader took every byte where the extractor meant it.
    assert_eq!(encode(&table, VERSION), body);

    assert_eq!(table.pipelines.len(), 286);
    assert!(table.pipelines.is_sorted_by(|a, b| a.name < b.name), "sorted by name, without duplicates");
    for p in &table.pipelines {
        assert!(p.resources.is_sorted_by(|a, b| a.name < b.name), "{}: resources", p.name);
        for b in &p.vertex_buffers {
            let mut end = 0;
            for a in &b.attributes {
                assert_eq!(a.offset, end, "{}: offset of {}", p.name, a.name);
                end += a.format.size();
            }
            assert_eq!(b.stride, end, "{}: size of buffer {}", p.name, b.slot);
        }
    }
    // What a reload builds depends on the options of the player.
    let required = |reload| table.pipelines.iter().filter(|p| p.required_by(reload)).count();
    let plain = Reload { improved_transparency: false, improved_fog: false, multidraw: false, clouds: Clouds::Off };
    assert_eq!(required(plain), 88);
    assert_eq!(required(Reload { improved_fog: true, clouds: Clouds::Fancy, ..plain }), 89);
    assert_eq!(required(Reload { improved_transparency: true, multidraw: true, clouds: Clouds::Fast, ..plain }), 171);
    let one = |name: &str| table.pipelines.iter().find(|p| p.name == format!("minecraft:pipeline/{name}")).expect("named");
    let gathered = Reload { improved_transparency: true, improved_fog: true, multidraw: true, clouds: Clouds::Off };
    for (name, by_plain, by_gathered) in [
        ("terrain_solid", true, false),
        ("terrain_solid_wireframe", false, false),
        ("terrain_solid_improved_fog_with_clouds_multi_draw", false, true),
        ("oit_accumulate_terrain_translucent_improved_fog_with_clouds_multi_draw", false, true),
        ("oit_accumulate_blit_clouds", false, true),
        ("clouds", false, false),
        ("stars", true, true),
    ] {
        assert_eq!((one(name).required_by(plain), one(name).required_by(gathered)), (by_plain, by_gathered), "{name}");
    }
    // The terrain fetches its faces itself, 4 numbers at a time: only the draws gathered in one command have a
    // buffer, one element per section.
    let faces = ResourceKind::TexelBuffer(Format { component: Component::Uint32, count: 4 });
    for p in table.pipelines.iter().filter(|p| p.vertex == "minecraft:core/terrain") {
        assert!(p.resources.contains(&Resource { name: "TerrainVertexBuffer".into(), kind: faces }), "{}", p.name);
        let buffers: Vec<_> = p.vertex_buffers.iter().map(|b| (b.slot, b.stride, b.step_rate)).collect();
        let gathered = p.defines.iter().any(|(name, _)| name == "MULTIDRAW_TERRAIN");
        assert_eq!(buffers, if gathered { vec![(0, 24, 1)] } else { vec![] }, "{}", p.name);
    }
    // The outputs take the formats of the pass, and so do the images read at the place of the fragment.
    let outputs = |name| one(name).targets.iter().map(|t| t.map(|t| (t.format.component, t.format.count))).collect::<Vec<_>>();
    assert_eq!(outputs("oit_depth_bounds_entity_eyes"), [Some((Component::Float32, 4))]);
    assert_eq!(outputs("oit_transmittance_entity_eyes"), [Some((Component::Float16, 4)); 2]);
    assert_eq!(outputs("oit_accumulate_entity_eyes"), [Some((Component::Float16, 4))]);
    assert_eq!(outputs("water_mask"), [Some((Component::Float32, 1))]);
    assert_eq!(one("oit_depth_bounds_entity_eyes").inputs, [false; 0]);
    assert_eq!(one("oit_accumulate_entity_eyes").inputs, [true, false, true, true]);
    assert_eq!(one("oit_composite").inputs, [true; 4]);
    let boats = one("terrain_translucent_check_water_mask");
    assert_eq!(boats.game_name(), "minecraft:pipeline/terrain_translucent");
    assert!(boats.resources.iter().any(|r| r.name == "WaterMaskSampler"));
}
