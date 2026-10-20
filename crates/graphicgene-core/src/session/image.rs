//! Placed pictures: the page decodes a file and hands over its bytes and
//! pixels; the core keeps the bytes in the document and draws the pixels.
//! See `image.rs` for why decoding is the platform's.

use crate::error::{CoreError, Result};
use crate::geom::{Affine, Point, Size, Vec2};
use crate::image::{self, Bitmap, ImageNode, StoredImage};
use crate::node::{Node, NodeId};

use super::Session;
use super::tools::Tool;

/// A picture in a file and decoded, ready to place.
pub struct Picture {
    /// The file: PNG or JPEG.
    pub data: Vec<u8>,
    /// Its size in pixels, as the file says: the layer's size at 100%.
    pub width: u32,
    pub height: u32,
    /// Its pixels, straight alpha, as the platform decoded them — perhaps
    /// fewer than the file's, to spare memory on a large photo.
    pub pixels: (u32, u32, Vec<u8>),
    /// The layer's name: the file's, when it had one.
    pub name: String,
}

impl Session {
    /// Place a picture centred on `centre`, at one unit per pixel unless
    /// that would not fit in `room` — the part of the page in view — when
    /// it is scaled down to. One undo step; it becomes the selection, and
    /// the select tool is picked to move it.
    pub fn place_image(&mut self, picture: Picture, centre: Point, room: Size) -> Result<NodeId> {
        let Picture {
            data,
            width,
            height,
            pixels: (pixel_width, pixel_height, rgba),
            name,
        } = picture;
        let mime = image::sniff(&data).ok_or(CoreError::BadPicture)?;
        if width == 0 || height == 0 {
            return Err(CoreError::BadPicture);
        }
        let pixels =
            Bitmap::from_straight(pixel_width, pixel_height, rgba).ok_or(CoreError::BadPicture)?;
        self.end_interaction()?;
        let key = image::key(&data);
        self.document.insert_image(
            key.clone(),
            StoredImage {
                mime: mime.to_owned(),
                data,
                pixels: None,
            },
        );
        self.document.supply_pixels(&key, pixels);

        let size = Vec2::new(width as f64, height as f64);
        let scale = (room.width / size.x).min(room.height / size.y).min(1.0);
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let corner = centre - size * scale / 2.0;
        let mut node = Node::image(
            if name.is_empty() { "Image" } else { &name },
            ImageNode {
                image: key,
                width: size.x,
                height: size.y,
            },
        );
        node.common.transform = Affine::translate(corner.to_vec2()) * Affine::scale(scale);
        let id = self.insert(node)?;
        self.selection.set(vec![id]);
        self.set_tool(Tool::Select)?;
        Ok(id)
    }

    /// Pictures the document has no pixels for: after a load, or a paste
    /// from another document. The page decodes each and calls
    /// `supply_pixels`. Ask when `images_version` moves.
    pub fn missing_pixels(&self) -> Vec<String> {
        self.document.missing_pixels()
    }

    /// Picture `key`'s file and what it is, for decoding it.
    pub fn image_file(&self, key: &str) -> Option<(&str, &[u8])> {
        self.document
            .image(key)
            .map(|image| (image.mime.as_str(), image.data.as_slice()))
    }

    /// Picture `key`'s pixels, straight alpha, as the platform decoded the
    /// file. False for a key not in the document or pixels of the wrong size.
    pub fn supply_pixels(&mut self, key: &str, width: u32, height: u32, rgba: Vec<u8>) -> bool {
        match Bitmap::from_straight(width, height, rgba) {
            Some(pixels) => self.document.supply_pixels(key, pixels),
            None => false,
        }
    }

    /// Moves when pictures may have come in without pixels.
    pub fn images_version(&self) -> u64 {
        self.images_version
    }
}
