//! Layers: a translucent group drawn as one picture, blend modes, clipping
//! masks, shadows and blur — what each looks like.

use graphicgene_core::color::LinearRgba;
use graphicgene_core::doc::Document;
use graphicgene_core::geom::{Circle, Rect, Shape, Size};
use graphicgene_core::node::{BlendMode, Effects, Node, NodeId, Shadow};
use graphicgene_render::export::{Image, image};

const RED: LinearRgba = LinearRgba::new(1.0, 0.0, 0.0, 1.0);
const BLUE: LinearRgba = LinearRgba::new(0.0, 0.0, 1.0, 1.0);

fn add(doc: &mut Document, parent: NodeId, node: Node) -> NodeId {
    let id = doc.insert_detached(node);
    let index = doc.children_of(parent).unwrap().len();
    doc.attach(id, parent, index).unwrap();
    id
}

fn rect(r: Rect, color: LinearRgba) -> Node {
    Node::vector("Rect", r.to_path(0.1), Some(color))
}

fn at(image: &Image, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * image.width + x) * 4) as usize;
    image.pixels[i..i + 4].try_into().unwrap()
}

fn doc() -> Document {
    Document::with_artboard(Size::new(100.0, 100.0))
}

#[test]
fn a_translucent_group_fades_as_one_picture() {
    let mut doc = doc();
    let root = doc.root();
    let group = add(&mut doc, root, Node::group("G"));
    doc.get_mut(group).unwrap().common.opacity = 0.5;
    add(&mut doc, group, rect(Rect::new(0.0, 0.0, 60.0, 60.0), RED));
    add(
        &mut doc,
        group,
        rect(Rect::new(40.0, 40.0, 100.0, 100.0), RED),
    );
    let out = image(&doc, 1.0, true).unwrap();
    assert_eq!(
        at(&out, 10, 10),
        at(&out, 50, 50),
        "the overlap is no darker"
    );
    assert_eq!(at(&out, 10, 10)[3], 128);
}

#[test]
fn multiply_darkens_what_is_under_it() {
    let mut doc = doc();
    let root = doc.root();
    add(&mut doc, root, rect(Rect::new(0.0, 0.0, 100.0, 50.0), BLUE));
    let top = add(&mut doc, root, rect(Rect::new(0.0, 0.0, 100.0, 100.0), RED));
    doc.get_mut(top).unwrap().common.blend_mode = BlendMode::Multiply;
    let out = image(&doc, 1.0, false).unwrap();
    assert_eq!(at(&out, 50, 25), [0, 0, 0, 255], "red times blue is black");
    assert_eq!(
        at(&out, 50, 75),
        [255, 0, 0, 255],
        "red times the white page is red"
    );
}

#[test]
fn a_clipping_mask_shows_the_rest_only_inside_its_shape() {
    let mut doc = doc();
    let root = doc.root();
    let group = add(&mut doc, root, Node::group("Clip"));
    add(
        &mut doc,
        group,
        rect(Rect::new(0.0, 0.0, 100.0, 100.0), RED),
    );
    // The topmost child is the clip: its own blue is never drawn.
    let circle = Circle::new((50.0, 50.0), 20.0).to_path(0.1);
    add(&mut doc, group, Node::vector("Mask", circle, Some(BLUE)));
    doc.get_mut(group).unwrap().common.clip = true;
    let out = image(&doc, 1.0, true).unwrap();
    assert_eq!(at(&out, 50, 50), [255, 0, 0, 255], "red inside the circle");
    assert_eq!(at(&out, 10, 10)[3], 0, "nothing outside it");
}

#[test]
fn a_shadow_falls_under_the_shape_offset_and_soft() {
    let mut doc = doc();
    let root = doc.root();
    let id = add(&mut doc, root, rect(Rect::new(20.0, 20.0, 50.0, 50.0), RED));
    let shadow = |blur| Effects {
        shadow: Some(Shadow {
            x: 20.0,
            y: 20.0,
            blur,
            color: LinearRgba::new(0.0, 0.0, 0.0, 1.0),
        }),
        blur: 0.0,
    };
    doc.get_mut(id).unwrap().common.effects = shadow(0.0);
    let sharp = image(&doc, 1.0, true).unwrap();
    assert_eq!(
        at(&sharp, 30, 30),
        [255, 0, 0, 255],
        "the shape over its shadow"
    );
    assert_eq!(
        at(&sharp, 60, 60),
        [0, 0, 0, 255],
        "the shadow where the shape is not"
    );
    assert_eq!(at(&sharp, 80, 80)[3], 0, "and nothing past it");

    doc.get_mut(id).unwrap().common.effects = shadow(12.0);
    let soft = image(&doc, 1.0, true).unwrap();
    let edge = at(&soft, 70, 60)[3];
    assert!(
        edge > 40 && edge < 220,
        "a soft edge where the sharp one was: {edge}"
    );
    assert!(at(&soft, 76, 60)[3] > 0, "spreading past it");
}

#[test]
fn a_layer_blur_softens_the_edge() {
    let mut doc = doc();
    let root = doc.root();
    let id = add(&mut doc, root, rect(Rect::new(30.0, 30.0, 70.0, 70.0), RED));
    doc.get_mut(id).unwrap().common.effects = Effects {
        shadow: None,
        blur: 10.0,
    };
    let out = image(&doc, 1.0, true).unwrap();
    assert_eq!(at(&out, 50, 50), [255, 0, 0, 255], "solid in the middle");
    let edge = at(&out, 30, 50)[3];
    assert!(edge > 60 && edge < 200, "about half at the edge: {edge}");
    assert!(at(&out, 25, 50)[3] > 0, "and spread out past it");
}
