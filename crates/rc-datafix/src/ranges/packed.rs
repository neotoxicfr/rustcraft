//! Values of a fixed number of bits packed into 64-bit words, the way chunks hold block states,
//! biomes and height maps. Before 2527 a value may straddle two words; from 2527 on it never does,
//! and the bits left at the end of each word are unused.

/// The bits an index into a palette of `len` entries needs, `at_least` some number of them.
pub(crate) fn bits_for(len: usize, at_least: u32) -> u32 {
    (usize::BITS - len.saturating_sub(1).leading_zeros()).max(at_least)
}

/// The first `count` values, `bits` each (32 at most), packed across words. Words that are not
/// there count as zeros.
pub(crate) fn unpack_straddling(words: &[i64], bits: u32, count: usize) -> Vec<u32> {
    let word = |at: usize| words.get(at).map_or(0, |&word| u128::from(word as u64));
    let value = |i: usize| {
        let bit = i * bits as usize;
        let two_words = word(bit / 64) | (word(bit / 64 + 1) << 64);
        (two_words >> (bit % 64)) as u32 & mask(bits)
    };
    (0..count).map(value).collect()
}

/// Packs values across words, `bits` each (32 at most); higher bits are dropped.
pub(crate) fn pack_straddling(values: &[u32], bits: u32) -> Vec<i64> {
    let mut words = vec![0u64; (values.len() * bits as usize).div_ceil(64)];
    for (i, &value) in values.iter().enumerate() {
        let bit = i * bits as usize;
        let two_words = u128::from(value & mask(bits)) << (bit % 64);
        for (word, part) in words.iter_mut().skip(bit / 64).zip([two_words as u64, (two_words >> 64) as u64]) {
            *word |= part;
        }
    }
    words.into_iter().map(|word| word as i64).collect()
}

/// The first `count` values, `bits` each (32 at most), none across two words. Words that are not
/// there count as zeros.
pub(crate) fn unpack_aligned(words: &[i64], bits: u32, count: usize) -> Vec<u32> {
    let per_word = values_per_word(bits);
    let value = |i: usize| {
        let word = words.get(i / per_word).map_or(0, |&word| word as u64);
        (word >> (i % per_word * bits as usize)) as u32 & mask(bits)
    };
    (0..count).map(value).collect()
}

/// Packs values, `bits` each (32 at most), none across two words; higher bits are dropped.
pub(crate) fn pack_aligned(values: &[u32], bits: u32) -> Vec<i64> {
    let word = |values: &[u32]| {
        values.iter().rev().fold(0u64, |word, &value| (word << bits) | u64::from(value & mask(bits))) as i64
    };
    values.chunks(values_per_word(bits)).map(word).collect()
}

fn values_per_word(bits: u32) -> usize {
    64 / bits.clamp(1, 64) as usize
}

fn mask(bits: u32) -> u32 {
    u32::MAX.checked_shr(32u32.saturating_sub(bits)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_straddle_words_or_not() {
        // Thirteen values of 5 bits: the last one starts at bit 60.
        let values: Vec<u32> = (0..13).map(|i| 31 - i).collect();
        let straddling = pack_straddling(&values, 5);
        assert_eq!(straddling.len(), 2);
        assert_eq!(straddling[0] as u64 >> 60, 0b0011, "the low bits of the last value, 19");
        assert_eq!(straddling[1], 1, "its high bit");
        assert_eq!(unpack_straddling(&straddling, 5, 13), values);

        let aligned = pack_aligned(&values, 5);
        assert_eq!((aligned.len(), aligned[1]), (2, 19));
        assert_eq!(aligned[0] as u64 >> 60, 0, "unused bits");
        assert_eq!(unpack_aligned(&aligned, 5, 13), values);
    }

    #[test]
    fn any_width_comes_back() {
        for bits in 1..=32 {
            let values: Vec<u32> = (0..100u32).map(|i| i.wrapping_mul(0x9E37_79B9) & mask(bits)).collect();
            assert_eq!(unpack_straddling(&pack_straddling(&values, bits), bits, 100), values, "{bits} bits");
            assert_eq!(unpack_aligned(&pack_aligned(&values, bits), bits, 100), values, "{bits} bits");
        }
        assert_eq!(unpack_straddling(&[-1], 4, 17)[15..], [15, 0], "a missing word counts as zeros");
        assert_eq!(unpack_aligned(&[], 4, 2), [0, 0]);
    }

    #[test]
    fn palette_indices_take_the_bits_they_need() {
        let bits: Vec<u32> = [0, 1, 2, 16, 17, 256, 257].map(|len| bits_for(len, 0)).into();
        assert_eq!(bits, [0, 0, 1, 4, 5, 8, 9]);
        assert_eq!((bits_for(3, 4), bits_for(17, 4)), (4, 5));
    }
}
