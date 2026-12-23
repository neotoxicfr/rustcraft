//! LZ4 block streams (`anvil-world.md` § 3.2, compression type 4): what a server set to
//! `region-file-compression=lz4` writes in its region files. Read only: singleplayer writes zlib.

/// Mark at the start of every block.
const MAGIC: &[u8; 8] = b"LZ4Block";
/// Mark, method and size class, three little-endian integers (stored length, original length, sum).
const HEADER: usize = MAGIC.len() + 1 + 3 * 4;
/// Methods, in the high four bits of the byte after the mark.
const RAW: u8 = 0x10;
const COMPRESSED: u8 = 0x20;
/// Seed of the blocks' sums, whose top four bits are dropped.
const SUM_SEED: u32 = 0x9747_b28c;
const SUM_MASK: u32 = 0x0fff_ffff;

const CORRUPTED: &str = "corrupted LZ4 stream";
const ENDED: &str = "LZ4 stream ended prematurely";

/// The original bytes of a stream: its blocks up to the empty one, what follows it ignored. A
/// stream cut right after a block gives the blocks it has: the game only looks for the next block
/// when the chunk's data goes on.
pub(crate) fn decompress(stream: &[u8]) -> Result<Vec<u8>, &'static str> {
    let mut out = Vec::new();
    decompress_into(stream, &mut out).map(|()| out)
}

/// The same into `out`, empty: an error leaves there the blocks before the damaged one.
pub(crate) fn decompress_into(mut stream: &[u8], out: &mut Vec<u8>) -> Result<(), &'static str> {
    loop {
        if stream.is_empty() && !out.is_empty() {
            return Ok(());
        }
        let (head, rest) = stream.split_first_chunk::<HEADER>().ok_or(ENDED)?;
        let int = |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
        let (method, largest) = (head[8] & 0xf0, 1u32 << (10 + (head[8] & 0x0f)));
        let (stored, original, sum) = (int(9), int(13), int(17));
        if !head.starts_with(MAGIC)
            || !matches!(method, RAW | COMPRESSED)
            || original > largest
            || (original == 0) != (stored == 0)
            || (method == RAW && original != stored)
        {
            return Err(CORRUPTED);
        }
        if original == 0 {
            return if sum == 0 { Ok(()) } else { Err(CORRUPTED) };
        }
        let (block, rest) = rest.split_at_checked(stored as usize).ok_or(ENDED)?;
        let start = out.len();
        let decoded = if method == RAW {
            out.extend_from_slice(block);
            Some(())
        } else {
            decode_block(block, out, original as usize)
        };
        if decoded.is_none() || xxh32(&out[start..], SUM_SEED) & SUM_MASK != sum {
            out.truncate(start);
            return Err(CORRUPTED);
        }
        stream = rest;
    }
}

/// Appends the `original` bytes of one LZ4 block to `out`: runs of plain bytes, each but the last
/// followed by a copy of bytes already written. `None`: anything out of bounds or left over.
fn decode_block(mut block: &[u8], out: &mut Vec<u8>, original: usize) -> Option<()> {
    let start = out.len();
    let end = start + original;
    loop {
        let (&token, rest) = block.split_first()?;
        block = rest;
        let plain = run_length(token >> 4, &mut block)?;
        let (bytes, rest) = block.split_at_checked(plain)?;
        if out.len() + plain > end {
            return None;
        }
        out.extend_from_slice(bytes);
        if rest.is_empty() {
            return (out.len() == end).then_some(());
        }
        let (offset, rest) = rest.split_first_chunk::<2>()?;
        block = rest;
        let offset = usize::from(u16::from_le_bytes(*offset));
        let mut left = run_length(token & 0x0f, &mut block)? + 4;
        if offset == 0 || offset > out.len() - start || out.len() + left > end {
            return None;
        }
        // The copy may run into its own output: what is there repeats with that offset.
        let from = out.len() - offset;
        while left > 0 {
            let step = left.min(out.len() - from);
            out.extend_from_within(from..from + step);
            left -= step;
        }
    }
}

/// Length of a run: four bits, then further bytes added while they are 255.
fn run_length(bits: u8, block: &mut &[u8]) -> Option<usize> {
    let mut length = usize::from(bits);
    if bits == 15 {
        loop {
            let (&more, rest) = block.split_first()?;
            *block = rest;
            length += usize::from(more);
            if more != 255 {
                break;
            }
        }
    }
    Some(length)
}

/// xxHash32 of `data`.
fn xxh32(data: &[u8], seed: u32) -> u32 {
    const P1: u32 = 0x9e37_79b1;
    const P2: u32 = 0x85eb_ca77;
    const P3: u32 = 0xc2b2_ae3d;
    const P4: u32 = 0x27d4_eb2f;
    const P5: u32 = 0x1656_67b1;
    let mut lanes = [seed.wrapping_add(P1).wrapping_add(P2), seed.wrapping_add(P2), seed, seed.wrapping_sub(P1)];
    let (stripes, tail) = data.as_chunks::<16>();
    for stripe in stripes {
        for (lane, word) in lanes.iter_mut().zip(stripe.as_chunks::<4>().0) {
            *lane = lane.wrapping_add(u32::from_le_bytes(*word).wrapping_mul(P2)).rotate_left(13).wrapping_mul(P1);
        }
    }
    let mut h = if stripes.is_empty() {
        seed.wrapping_add(P5)
    } else {
        lanes.iter().zip([1, 7, 12, 18]).fold(0u32, |h, (lane, turn)| h.wrapping_add(lane.rotate_left(turn)))
    };
    h = h.wrapping_add(data.len() as u32);
    let (words, bytes) = tail.as_chunks::<4>();
    for word in words {
        h = h.wrapping_add(u32::from_le_bytes(*word).wrapping_mul(P3)).rotate_left(17).wrapping_mul(P4);
    }
    for &b in bytes {
        h = h.wrapping_add(u32::from(b).wrapping_mul(P5)).rotate_left(11).wrapping_mul(P1);
    }
    h = (h ^ (h >> 15)).wrapping_mul(P2);
    h = (h ^ (h >> 13)).wrapping_mul(P3);
    h ^ (h >> 16)
}
