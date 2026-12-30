//! Vorbis decoder of symphonia compared with lewton (the engine's) on the game sounds:
//! time per sample and difference of the 16-bit PCM (the engine requires the same PCM bit for bit).
//! `cargo run --release -p rc-audio --example vorbis_compare [number of sounds]`

use std::time::Instant;

use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

/// Whole PCM of the file; an error met on the way is returned, never the samples decoded before it.
fn symphonia_pcm(bytes: Vec<u8>) -> Result<Vec<i16>, Box<dyn std::error::Error>> {
    let mss = MediaSourceStream::new(Box::new(std::io::Cursor::new(bytes)), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("ogg");
    let mut format =
        symphonia::default::get_probe().probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())?;
    let track = format.default_track(TrackType::Audio).ok_or("no audio track")?;
    let id = track.id;
    let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or("no audio parameters")?;
    let mut dec = symphonia::default::get_codecs().make_audio_decoder(params, &AudioDecoderOptions::default())?;
    let mut out = Vec::new();
    let mut buf = Vec::new();
    while let Some(pkt) = format.next_packet()? {
        if pkt.track_id != id {
            continue;
        }
        let d = dec.decode(&pkt)?;
        buf.resize(d.samples_interleaved(), 0i16);
        d.copy_to_slice_interleaved(&mut buf);
        out.extend_from_slice(&buf);
    }
    Ok(out)
}

fn main() {
    let install = rc_data::locate(rc_data::game::VERSION).expect("game installation");
    let index = install.asset_index();
    let assets = rc_assets::Assets::for_install(
        &install.client_jar,
        &[],
        index.as_ref().map(|(i, o)| (i.as_path(), o.as_path())),
    )
    .expect("resources");
    let limit: usize = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(500);
    let mut all = assets.list("assets/minecraft/sounds/", ".ogg");
    all.sort();
    let step = (all.len() / limit).max(1);
    let files: Vec<(&String, Vec<u8>)> = all.iter().step_by(step).filter_map(|p| Some((p, assets.read(p)?))).collect();
    let (mut tl, mut ts, mut n, mut failed) = (0u128, 0u128, 0usize, 0usize);
    let (mut same, mut len_diff, mut differing, mut worst) = (0usize, 0usize, 0usize, 0i32);
    for (path, f) in &files {
        let t = Instant::now();
        let a = rc_audio::decode::decode_all(f.clone()).expect("lewton").data;
        let lewton = t.elapsed();
        let t = Instant::now();
        let b = match symphonia_pcm(f.clone()) {
            Ok(b) => b,
            Err(e) => {
                // Counted apart: neither its times nor its samples enter the comparison.
                println!("{path}: symphonia: {e}");
                failed += 1;
                continue;
            }
        };
        ts += t.elapsed().as_nanos();
        tl += lewton.as_nanos();
        n += a.len();
        if a == b {
            same += 1;
            continue;
        }
        if a.len() != b.len() {
            len_diff += 1;
        }
        for (x, y) in a.iter().zip(&b) {
            let d = (i32::from(*x) - i32::from(*y)).abs();
            if d != 0 {
                differing += 1;
                worst = worst.max(d);
            }
        }
    }
    println!(
        "{} sounds ({failed} not decoded by symphonia), {n} samples: lewton {:.2} ns / sample, \
         symphonia {:.2} ns / sample; PCM identical for {same} sounds, different length for {len_diff}, {differing} different samples (max difference {worst})",
        files.len(),
        tl as f64 / n.max(1) as f64,
        ts as f64 / n.max(1) as f64,
    );
}
