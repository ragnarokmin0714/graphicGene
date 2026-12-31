//! Deflate, for the streams in a PDF: pictures' pixels and pages' drawing.
//!
//! Hand-written, like the PDF around it: compressing is the easy half of
//! the format — any valid stream will do, and no input is hostile — so it
//! costs a file rather than a dependency. Matches from a hash of three
//! bytes, one block's worth of symbols at a time, each block with Huffman
//! codes of its own.

/// How far back a match may reach.
const WINDOW: usize = 32 * 1024;
const MIN_MATCH: usize = 3;
const MAX_MATCH: usize = 258;
/// Earlier places tried for a match. More finds longer ones, slower: 48 made
/// a photo a tenth smaller and took three times as long.
const TRIES: usize = 8;
/// A match this long is taken without looking for a longer one.
const GOOD_MATCH: usize = 8;
/// Symbols a block holds, before the codes are made afresh.
const BLOCK: usize = 32 * 1024;
const END_OF_BLOCK: usize = 256;
const HASH_BITS: u32 = 15;

/// The length codes' base lengths and extra bits, from code 257.
const LENGTHS: [(u16, u8); 29] = [
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 0),
    (7, 0),
    (8, 0),
    (9, 0),
    (10, 0),
    (11, 1),
    (13, 1),
    (15, 1),
    (17, 1),
    (19, 2),
    (23, 2),
    (27, 2),
    (31, 2),
    (35, 3),
    (43, 3),
    (51, 3),
    (59, 3),
    (67, 4),
    (83, 4),
    (99, 4),
    (115, 4),
    (131, 5),
    (163, 5),
    (195, 5),
    (227, 5),
    (258, 0),
];
/// The order the format lists the code-length codes in.
const CODE_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// `data` as a zlib stream, which PDF calls `FlateDecode`.
pub fn zlib(data: &[u8]) -> Vec<u8> {
    let mut out = Bits {
        bytes: vec![0x78, 0x9c],
        held: 0,
        count: 0,
    };
    let mut symbols = Vec::with_capacity(BLOCK.min(data.len()) + 1);
    let mut finder = Finder::new(data);
    let mut at = 0;
    while at < data.len() {
        let mut found = finder.longest(at);
        // One place on may start a longer one: then this byte goes alone.
        if let Some((length, _)) = found
            && length < GOOD_MATCH
            && finder
                .longest(at + 1)
                .is_some_and(|(next, _)| next > length)
        {
            found = None;
        }
        let step = match found {
            Some((length, distance)) => {
                symbols.push(Symbol::Match(length as u16, distance as u16));
                length
            }
            None => {
                symbols.push(Symbol::Byte(data[at]));
                1
            }
        };
        finder.pass(at, step);
        at += step;
        if symbols.len() >= BLOCK && at < data.len() {
            block(&mut out, &symbols, false);
            symbols.clear();
        }
    }
    block(&mut out, &symbols, true);
    let mut bytes = out.finish();
    bytes.extend(adler32(data).to_be_bytes());
    bytes
}

/// `pixels`, rows of `width` pixels of `channels` bytes, each row as the
/// differences PNG's filters make of it, which deflate far better. A reader
/// undoes them with `/Predictor 15`.
pub fn filtered(pixels: &[u8], width: usize, channels: usize) -> Vec<u8> {
    let stride = width * channels;
    if stride == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(pixels.len() + pixels.len() / stride);
    let blank = vec![0; stride];
    let mut above: &[u8] = &blank;
    let mut best = vec![0; stride];
    let mut row = vec![0; stride];
    for line in pixels.chunks_exact(stride) {
        let mut least = u64::MAX;
        let mut kind = 0;
        for filter in 0..5u8 {
            for (i, out) in row.iter_mut().enumerate() {
                let left = if i >= channels { line[i - channels] } else { 0 };
                let up = above[i];
                let corner = if i >= channels {
                    above[i - channels]
                } else {
                    0
                };
                let guess = match filter {
                    0 => 0,
                    1 => left,
                    2 => up,
                    3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
                    _ => paeth(left, up, corner),
                };
                *out = line[i].wrapping_sub(guess);
            }
            // The smallest differences are the likeliest to repeat.
            let sum: u64 = row
                .iter()
                .map(|&b| u64::from((b as i8).unsigned_abs()))
                .sum();
            if sum < least {
                least = sum;
                kind = filter;
                std::mem::swap(&mut best, &mut row);
            }
        }
        out.push(kind);
        out.extend_from_slice(&best);
        above = line;
    }
    out
}

/// PNG's guess at a byte from its three neighbours: the nearest to where
/// they run.
fn paeth(left: u8, up: u8, corner: u8) -> u8 {
    let run = i16::from(left) + i16::from(up) - i16::from(corner);
    let off = |v: u8| (run - i16::from(v)).abs();
    if off(left) <= off(up) && off(left) <= off(corner) {
        left
    } else if off(up) <= off(corner) {
        up
    } else {
        corner
    }
}

enum Symbol {
    Byte(u8),
    /// A length and how far back it copies from.
    Match(u16, u16),
}

/// Where the same three bytes came before.
struct Finder<'a> {
    data: &'a [u8],
    /// The last place each hash was at, one up; 0 for none.
    heads: Vec<u32>,
    /// The place before that, for each place in the window.
    before: Vec<u32>,
}

impl<'a> Finder<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            heads: vec![0; 1 << HASH_BITS],
            before: vec![0; WINDOW],
        }
    }

    fn hash(&self, at: usize) -> Option<usize> {
        let b = self.data.get(at..at + MIN_MATCH)?;
        let n = u32::from(b[0]) | u32::from(b[1]) << 8 | u32::from(b[2]) << 16;
        Some((n.wrapping_mul(0x9e37_79b1) >> (32 - HASH_BITS)) as usize)
    }

    /// The longest match for what is at `at`: its length and distance.
    fn longest(&self, at: usize) -> Option<(usize, usize)> {
        let mut place = self.heads[self.hash(at)?] as usize;
        let ahead = &self.data[at..self.data.len().min(at + MAX_MATCH)];
        let mut best = (MIN_MATCH - 1, 0);
        for _ in 0..TRIES {
            if place == 0 || at + 1 - place > WINDOW {
                break;
            }
            let from = place - 1;
            let length = ahead
                .iter()
                .zip(&self.data[from..])
                .take_while(|(a, b)| a == b)
                .count();
            if length > best.0 {
                best = (length, at - from);
                if length == ahead.len() {
                    break;
                }
            }
            let next = self.before[from % WINDOW] as usize;
            // Overwritten by a later place: the chain has left the window.
            if next >= place {
                break;
            }
            place = next;
        }
        (best.1 > 0).then_some(best)
    }

    /// Remember the `count` places from `at`.
    fn pass(&mut self, at: usize, count: usize) {
        for place in at..at + count {
            if let Some(hash) = self.hash(place) {
                self.before[place % WINDOW] = self.heads[hash];
                self.heads[hash] = place as u32 + 1;
            }
        }
    }
}

/// Bits, the first in the lowest place of each byte.
struct Bits {
    bytes: Vec<u8>,
    held: u64,
    count: u32,
}

impl Bits {
    fn push(&mut self, value: u32, bits: u32) {
        self.held |= u64::from(value) << self.count;
        self.count += bits;
        while self.count >= 8 {
            self.bytes.push(self.held as u8);
            self.held >>= 8;
            self.count -= 8;
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.count > 0 {
            self.bytes.push(self.held as u8);
        }
        self.bytes
    }
}

/// The length code for a match, its extra bits and how many.
fn length_code(length: u16) -> (usize, u32, u32) {
    let i = LENGTHS.partition_point(|&(base, _)| base <= length) - 1;
    let (base, bits) = LENGTHS[i];
    (257 + i, u32::from(length - base), u32::from(bits))
}

/// The distance code, its extra bits and how many: two codes to each power
/// of two.
fn distance_code(distance: u16) -> (usize, u32, u32) {
    let d = u32::from(distance) - 1;
    if d < 4 {
        return (d as usize, 0, 0);
    }
    let bits = 30 - d.leading_zeros();
    let half = (d >> bits) & 1;
    ((2 * bits + 2 + half) as usize, d & ((1 << bits) - 1), bits)
}

/// Write one block, with codes made for it.
fn block(out: &mut Bits, symbols: &[Symbol], last: bool) {
    let mut counts = [0u32; 286];
    let mut far = [0u32; 30];
    counts[END_OF_BLOCK] = 1;
    for symbol in symbols {
        match *symbol {
            Symbol::Byte(b) => counts[usize::from(b)] += 1,
            Symbol::Match(length, distance) => {
                counts[length_code(length).0] += 1;
                far[distance_code(distance).0] += 1;
            }
        }
    }
    // The format wants a distance code even when there is nothing to use it.
    if far.iter().all(|&n| n == 0) {
        far[0] = 1;
    }
    let near_lengths = code_lengths(&counts, 15);
    let far_lengths = code_lengths(&far, 15);
    let used = |lengths: &[u8], least: usize| {
        lengths
            .iter()
            .rposition(|&l| l > 0)
            .map_or(least, |i| (i + 1).max(least))
    };
    let (near_used, far_used) = (used(&near_lengths, 257), used(&far_lengths, 1));
    let mut listed = near_lengths[..near_used].to_vec();
    listed.extend_from_slice(&far_lengths[..far_used]);
    let runs = run_lengths(&listed);
    let mut run_counts = [0u32; 19];
    for &(code, ..) in &runs {
        run_counts[code] += 1;
    }
    let run_code_lengths = code_lengths(&run_counts, 7);
    let run_codes = codes(&run_code_lengths);
    let listed_codes = CODE_ORDER
        .iter()
        .rposition(|&c| run_code_lengths[c] > 0)
        .map_or(4, |i| (i + 1).max(4));

    out.push(u32::from(last), 1);
    out.push(2, 2);
    out.push(near_used as u32 - 257, 5);
    out.push(far_used as u32 - 1, 5);
    out.push(listed_codes as u32 - 4, 4);
    for &c in &CODE_ORDER[..listed_codes] {
        out.push(u32::from(run_code_lengths[c]), 3);
    }
    for (code, extra, bits) in runs {
        out.push(run_codes[code], u32::from(run_code_lengths[code]));
        out.push(extra, bits);
    }

    let (near, away) = (codes(&near_lengths), codes(&far_lengths));
    for symbol in symbols {
        match *symbol {
            Symbol::Byte(b) => {
                let b = usize::from(b);
                out.push(near[b], u32::from(near_lengths[b]));
            }
            Symbol::Match(length, distance) => {
                let (code, extra, bits) = length_code(length);
                out.push(near[code], u32::from(near_lengths[code]));
                out.push(extra, bits);
                let (code, extra, bits) = distance_code(distance);
                out.push(away[code], u32::from(far_lengths[code]));
                out.push(extra, bits);
            }
        }
    }
    out.push(near[END_OF_BLOCK], u32::from(near_lengths[END_OF_BLOCK]));
}

/// Code lengths as the format lists them: runs of the same one, and of
/// zeros, short. Each is a code, its extra bits and how many.
fn run_lengths(lengths: &[u8]) -> Vec<(usize, u32, u32)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lengths.len() {
        let length = lengths[i];
        let mut run = lengths[i..].iter().take_while(|&&l| l == length).count();
        i += run;
        if length == 0 {
            while run >= 11 {
                let n = run.min(138);
                out.push((18, n as u32 - 11, 7));
                run -= n;
            }
            if run >= 3 {
                out.push((17, run as u32 - 3, 3));
                run = 0;
            }
        } else {
            out.push((usize::from(length), 0, 0));
            run -= 1;
            while run >= 3 {
                let n = run.min(6);
                out.push((16, n as u32 - 3, 2));
                run -= n;
            }
        }
        out.extend(std::iter::repeat_n((usize::from(length), 0, 0), run));
    }
    out
}

/// Huffman code lengths for symbols this common, none over `most`; 0 for
/// one that is not used.
fn code_lengths(counts: &[u32], most: u8) -> Vec<u8> {
    let mut lengths = vec![0u8; counts.len()];
    let mut leaves: Vec<(u32, usize)> = counts
        .iter()
        .enumerate()
        .filter(|&(_, &n)| n > 0)
        .map(|(i, &n)| (n, i))
        .collect();
    if let [(_, only)] = leaves[..] {
        lengths[only] = 1;
        return lengths;
    }
    loop {
        leaves.sort_unstable();
        // Join the two least common, again and again. The joined come out in
        // rising order, so the least is at the front of one queue or the
        // other.
        let count = leaves.len();
        let mut weights: Vec<u32> = leaves.iter().map(|&(n, _)| n).collect();
        let mut parents = vec![0; 2 * count - 1];
        let (mut leaf, mut joined) = (0, count);
        for node in count..2 * count - 1 {
            let mut weight = 0;
            for _ in 0..2 {
                let least = if leaf < count && (joined >= node || weights[leaf] <= weights[joined])
                {
                    &mut leaf
                } else {
                    &mut joined
                };
                weight += weights[*least];
                parents[*least] = node;
                *least += 1;
            }
            weights.push(weight);
        }
        let mut depths = vec![0u8; 2 * count - 1];
        for node in (0..2 * count - 2).rev() {
            depths[node] = depths[parents[node]].saturating_add(1);
        }
        if depths[..count].iter().all(|&d| d <= most) {
            for (&(_, symbol), &depth) in leaves.iter().zip(&depths) {
                lengths[symbol] = depth;
            }
            return lengths;
        }
        // Too deep: even the counts out, and the tree is shallower.
        for (n, _) in &mut leaves {
            *n = *n / 2 + 1;
        }
    }
}

/// The codes those lengths stand for, turned round to be written from
/// their first bit.
fn codes(lengths: &[u8]) -> Vec<u32> {
    let mut counts = [0u32; 16];
    for &length in lengths.iter().filter(|&&l| l > 0) {
        counts[usize::from(length)] += 1;
    }
    // The first code of each length follows the last of the one before.
    let mut next = [0u32; 16];
    for i in 1..next.len() {
        next[i] = (next[i - 1] + counts[i - 1]) << 1;
    }
    let mut out = vec![0; lengths.len()];
    for (code, &length) in out.iter_mut().zip(lengths) {
        if length > 0 {
            let l = usize::from(length);
            *code = next[l].reverse_bits() >> (32 - u32::from(length));
            next[l] += 1;
        }
    }
    out
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    // As many as cannot overflow before the remainder is taken.
    for chunk in data.chunks(5552) {
        for &byte in chunk {
            a += u32::from(byte);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    b << 16 | a
}

#[cfg(all(test, feature = "testing"))]
mod tests {
    use super::*;
    use crate::testing::inflate;

    /// A run of numbers that looks random and is the same every time.
    fn noise(count: usize, below: u32) -> Vec<u8> {
        let mut state = 0x2545_f491u32;
        (0..count)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                (state % below) as u8
            })
            .collect()
    }

    #[test]
    fn everything_comes_back() {
        let mut far = noise(1000, 256);
        far.extend(std::iter::repeat_n(7, 40_000));
        far.extend(noise(1000, 256));
        // Counts that rise like Fibonacci's make the deepest tree there is.
        let mut steep = Vec::new();
        let (mut a, mut b) = (1usize, 1usize);
        for symbol in 0..22u8 {
            steep.extend(std::iter::repeat_n(symbol, a));
            (a, b) = (b, a + b);
        }
        let shuffled: Vec<u8> = (0..steep.len())
            .map(|i| steep[i * 7919 % steep.len()])
            .collect();
        for data in [
            Vec::new(),
            vec![42],
            b"abcabcabcabcabcabcabcabcabc".to_vec(),
            vec![0; 100_000],
            noise(70_000, 256),
            noise(120_000, 4),
            far,
            shuffled,
        ] {
            assert!(inflate(&zlib(&data)) == data, "{} bytes", data.len());
        }
    }

    #[test]
    fn what_repeats_shrinks() {
        let line = b"100.25 200.5 m 300.75 400 l h f\n".repeat(500);
        assert!(zlib(&line).len() < line.len() / 50);
        // A smooth picture, whose bytes never repeat but whose steps do.
        let ramp: Vec<u8> = (0..256 * 256 * 3)
            .map(|i| ((i / 3 % 256 + i / 768) / 2 + i % 3 * 40) as u8)
            .collect();
        let rows = filtered(&ramp, 256, 3);
        assert_eq!(rows.len(), ramp.len() + 256);
        assert!(zlib(&rows).len() < ramp.len() / 40);
    }
}
