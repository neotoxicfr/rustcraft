//! Files of an archived pack, common to resource packs (`rc-assets`) and to data packs (`rc-sim`).

use std::io::{Read, Seek};

use zip::CompressionMethod;

/// Content of entry `index`, whatever checksum and size the archive declares for it: the game looks at neither, and
/// some servers falsify those of their pack so that other programs refuse it. `None`: encrypted, unknown compression,
/// or damaged data.
pub fn read_entry<R: Read + Seek>(zip: &mut zip::ZipArchive<R>, index: usize) -> Option<Vec<u8>> {
    // The library stops at the declared size, the raw entry is the only way around it.
    let mut entry = zip.by_index_raw(index).ok()?;
    let (method, stored, declared) = (entry.compression(), entry.compressed_size(), entry.size());
    if entry.encrypted() || !matches!(method, CompressionMethod::Stored | CompressionMethod::Deflated) {
        return None;
    }
    let mut raw = Vec::with_capacity(stored.min(1 << 24) as usize + 1);
    entry.read_to_end(&mut raw).ok()?;
    if raw.len() as u64 != stored {
        return None;
    }
    if method == CompressionMethod::Stored { Some(raw) } else { inflate(raw, declared) }
}

/// Decompresses up to the end mark of the data; what follows it is ignored. `declared` only sizes the first
/// reservation, within what is likely for that much data.
fn inflate(mut raw: Vec<u8>, declared: u64) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(declared.min(4 * raw.len() as u64) as usize);
    // The game's reader supplies one zero byte past the end: data that lacks only its last bits is still read.
    raw.push(0);
    let mut state = flate2::Decompress::new(false);
    loop {
        if out.len() == out.capacity() {
            out.reserve(out.len().max(4096));
        }
        let before = (state.total_in(), state.total_out());
        let rest = &raw[before.0 as usize..];
        match state.decompress_vec(rest, &mut out, flate2::FlushDecompress::None).ok()? {
            flate2::Status::StreamEnd => return Some(out),
            _ if before == (state.total_in(), state.total_out()) => return None,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::inflate;

    /// Data cut after each of its bytes: same lengths read as the game's Java (tried on an archive per cut).
    #[test]
    fn cut_data_is_read_like_the_game() {
        let whole = b"\x4b\x54\x28\x49\xad\x28\x29\x2d\x4a\x55\x48\x1c\x65\x8d\xb2\x46\x59\xc3\x94\x05\x00";
        let text = "a texture ".repeat(100).into_bytes();
        for cut in 0..=whole.len() {
            let want = match cut {
                15 => Some(527),
                17 => Some(785),
                20 | 21 => Some(1000),
                _ => None,
            };
            for declared in [0, 1000, u64::MAX] {
                let got = inflate(whole[..cut].to_vec(), declared);
                assert_eq!(got.as_deref(), want.map(|n| &text[..n]), "{cut} bytes, declared {declared}");
            }
        }
        assert_eq!(inflate([&whole[..], b"after"].concat(), 1000), Some(text));
        assert_eq!(inflate(vec![0xff; 20], 1000), None);
    }
}
