//! Placed pictures reach the pixels: their own where they have come, a
//! grey box of their size until then.

use graphicgene_core::doc::Document;
use graphicgene_core::geom::{Affine, Size};
use graphicgene_core::image::{Bitmap, ImageNode, StoredImage};
use graphicgene_core::node::Node;
use graphicgene_render::export::{Image, image};

/// A 2 × 2 picture, red on the left and blue on the right, stretched over
/// a 20 × 20 box at (10, 10) on a 40 × 40 artboard.
fn document() -> Document {
    let mut doc = Document::with_artboard(Size::new(40.0, 40.0));
    doc.insert_image(
        "pic".into(),
        StoredImage {
            mime: "image/png".into(),
            data: b"\x89PNG\r\n\x1a\n".to_vec(),
            pixels: None,
        },
    );
    let mut node = Node::image(
        "Picture",
        ImageNode {
            image: "pic".into(),
            width: 2.0,
            height: 2.0,
        },
    );
    node.common.transform = Affine::translate((10.0, 10.0)) * Affine::scale(10.0);
    let root = doc.root();
    let id = doc.insert_detached(node);
    doc.attach(id, root, 0).unwrap();
    doc
}

fn rgba(image: &Image, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * image.width + x) * 4) as usize;
    image.pixels[i..i + 4].try_into().unwrap()
}

#[test]
fn a_picture_draws_its_pixels_over_its_box() {
    let mut doc = document();
    let red_blue = [255, 0, 0, 255, 0, 0, 255, 255].repeat(2);
    assert!(doc.supply_pixels("pic", Bitmap::from_straight(2, 2, red_blue).unwrap()));
    let out = image(&doc, 1.0, true).unwrap();
    let left = rgba(&out, 13, 20);
    let right = rgba(&out, 27, 20);
    assert!(left[0] > 200 && left[2] < 50, "red on the left: {left:?}");
    assert!(
        right[2] > 200 && right[0] < 50,
        "blue on the right: {right:?}"
    );
    assert_eq!(rgba(&out, 5, 5)[3], 0, "nothing outside it");
}

#[test]
fn until_its_pixels_come_it_is_a_grey_box() {
    let doc = document();
    let out = image(&doc, 1.0, false).unwrap();
    let [r, g, b, a] = rgba(&out, 20, 20);
    assert!(
        r == g && g == b && a == 255 && r > 150,
        "{:?}",
        [r, g, b, a]
    );
    assert_eq!(doc.missing_pixels(), ["pic"]);
}
