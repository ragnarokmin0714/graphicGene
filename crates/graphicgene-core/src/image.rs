//! Placed pictures: PNG or JPEG files as layers, moved, scaled and turned
//! like any other — a picture on the page, not pixels to paint on.
//!
//! The document keeps each file's bytes as they came, once however many
//! layers show it, under a key made from the bytes; that is what is saved,
//! copied and exported. Decoding is the platform's job — the browser has a
//! decoder for every format it shows, and one in the wasm would cost what a
//! PNG encoder did (see `graphicgene_render::export`) — so the page decodes
//! a picture and hands the pixels back (`Document::supply_pixels`). They are
//! not saved: after a load or a paste from elsewhere the document says which
//! pictures it has no pixels for (`Document::missing_pixels`), and until
//! they come a picture draws as a grey box of its size.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::geom::Rect;

/// A picture layer. Its own space is the picture at one unit per pixel:
/// (0, 0) to (`width`, `height`); its transform places and sizes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageNode {
    /// Which picture, by its key in the document's store.
    pub image: String,
    pub width: f64,
    pub height: f64,
}

impl ImageNode {
    pub fn bounds(&self) -> Rect {
        Rect::new(0.0, 0.0, self.width, self.height)
    }
}

/// A picture file in the document's store.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredImage {
    /// `image/png` or `image/jpeg`: what the bytes are, for decoding them
    /// again and for writing them into an SVG.
    pub mime: String,
    #[serde(with = "base64")]
    pub data: Vec<u8>,
    /// Decoded, from the page. Not saved.
    #[serde(skip)]
    pub pixels: Option<Arc<Bitmap>>,
}

/// Decoded pixels: 8-bit sRGB, premultiplied, row by row — what tiny-skia
/// draws from directly, without a copy.
#[derive(Debug, PartialEq)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Bitmap {
    /// From straight-alpha RGBA, as a browser's `ImageData` holds it.
    /// `None` when the bytes do not fill `width` × `height`.
    pub fn from_straight(width: u32, height: u32, mut rgba: Vec<u8>) -> Option<Self> {
        if width == 0 || height == 0 || rgba.len() != width as usize * height as usize * 4 {
            return None;
        }
        for pixel in rgba.as_chunks_mut::<4>().0 {
            let a = pixel[3] as u32;
            if a < 255 {
                for c in &mut pixel[..3] {
                    *c = ((*c as u32 * a + 127) / 255) as u8;
                }
            }
        }
        Some(Self {
            width,
            height,
            rgba,
        })
    }
}

/// The store's key for a file: a 64-bit FNV-1a hash of its bytes, in hex.
/// The same picture placed twice is stored once.
pub fn key(data: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in data {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// What a file is, from its first bytes; `None` for anything but PNG and
/// JPEG, the two formats placed pictures may be.
pub fn sniff(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if data.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else {
        None
    }
}

/// Bytes as base64 text in the file: JSON has no bytes of its own, and an
/// array of numbers would be four times the size. Small enough to write
/// here rather than take a crate for.
pub mod base64 {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    pub fn encode(data: &[u8]) -> String {
        let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
        for chunk in data.chunks(3) {
            let b = [
                chunk[0],
                *chunk.get(1).unwrap_or(&0),
                *chunk.get(2).unwrap_or(&0),
            ];
            let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
            for i in 0..4 {
                if i <= chunk.len() {
                    out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
                } else {
                    out.push('=');
                }
            }
        }
        out
    }

    pub fn decode(text: &str) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(text.len() / 4 * 3);
        let mut n: u32 = 0;
        let mut bits = 0;
        for &c in text.as_bytes() {
            let v = match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' => break,
                b' ' | b'\n' | b'\r' | b'\t' => continue,
                _ => return None,
            };
            n = n << 6 | v as u32;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((n >> bits) as u8);
            }
        }
        Some(out)
    }

    pub fn serialize<S: Serializer>(data: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&encode(data))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(deserializer)?;
        decode(&text).ok_or_else(|| D::Error::custom("not base64"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trips_every_length() {
        for len in 0..10 {
            let data: Vec<u8> = (0..len).map(|i| (i * 37 + 200) as u8).collect();
            let text = base64::encode(&data);
            assert_eq!(text.len() % 4, 0);
            assert_eq!(base64::decode(&text).unwrap(), data, "{text}");
        }
        assert_eq!(base64::encode(b"Man"), "TWFu");
        assert_eq!(base64::encode(b"Ma"), "TWE=");
        assert_eq!(base64::decode("not base64!"), None);
    }

    #[test]
    fn pixels_are_premultiplied_on_the_way_in() {
        let bitmap =
            Bitmap::from_straight(2, 1, vec![255, 128, 0, 255, 200, 100, 50, 128]).unwrap();
        assert_eq!(bitmap.rgba, [255, 128, 0, 255, 100, 50, 25, 128]);
        assert!(
            Bitmap::from_straight(2, 2, vec![0; 4]).is_none(),
            "too few bytes"
        );
    }

    #[test]
    fn files_are_told_apart_by_their_first_bytes() {
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\nrest"), Some("image/png"));
        assert_eq!(sniff(&[0xff, 0xd8, 0xff, 0xe0]), Some("image/jpeg"));
        assert_eq!(sniff(b"GIF89a"), None);
        assert_ne!(key(b"a"), key(b"b"));
        assert_eq!(key(b"a").len(), 16);
    }
}
