//! Clipping masks, blend modes and effects in the core: making and
//! releasing a mask, what is hit and how big it is, the panel's controls,
//! and what goes into a file.

use graphicgene_core::color::LinearRgba;
use graphicgene_core::geom::{Circle, Point, Rect, Shape};
use graphicgene_core::hit::hit_test;
use graphicgene_core::node::{BlendMode, Node, NodeId, Shadow};
use graphicgene_core::properties::{Property, Shared};
use graphicgene_core::session::Session;
use graphicgene_core::testing::unpacked;

fn add(session: &mut Session, node: Node) -> NodeId {
    session.insert(node).unwrap()
}

fn square(r: Rect) -> Node {
    Node::vector("Square", r.to_path(0.1), Some(LinearRgba::BLACK))
}

fn select(session: &mut Session, ids: &[NodeId]) {
    session.clear_selection().unwrap();
    for &id in ids {
        session.select_layer(id, true).unwrap();
    }
}

/// A big square under a circle, masked by it.
fn masked() -> (Session, NodeId) {
    let mut session = Session::new();
    let square = add(&mut session, square(Rect::new(0.0, 0.0, 200.0, 200.0)));
    let circle = add(
        &mut session,
        Node::vector(
            "Circle",
            Circle::new((100.0, 100.0), 30.0).to_path(0.1),
            None,
        ),
    );
    select(&mut session, &[square, circle]);
    assert!(session.make_clipping_mask().unwrap());
    let group = session.selection().ids()[0];
    (session, group)
}

#[test]
fn the_topmost_shape_clips_the_rest_in_one_undo_step() {
    let (mut session, group) = masked();
    let doc = session.document();
    assert!(doc.get(group).unwrap().common.clip);
    assert_eq!(doc.children_of(doc.root()).unwrap(), [group]);
    let b = doc.world_bounds(group).unwrap();
    assert!(
        (b.x0 - 70.0).abs() < 0.1 && (b.x1 - 130.0).abs() < 0.1,
        "the circle's box: {b:?}"
    );
    session.undo().unwrap();
    let doc = session.document();
    assert_eq!(
        doc.children_of(doc.root()).unwrap().len(),
        2,
        "one step undoes it"
    );
}

#[test]
fn only_what_shows_is_hit() {
    let (session, group) = masked();
    let doc = session.document();
    assert_eq!(
        hit_test(doc, Point::new(100.0, 100.0), 0.0).unwrap(),
        Some(group)
    );
    assert_eq!(
        hit_test(doc, Point::new(10.0, 10.0), 0.0).unwrap(),
        None,
        "outside the mask"
    );
}

#[test]
fn releasing_draws_the_shape_again_and_keeps_the_group() {
    let (mut session, group) = masked();
    assert!(session.release_clipping_mask().unwrap());
    let doc = session.document();
    assert!(!doc.get(group).unwrap().common.clip);
    assert_eq!(
        hit_test(doc, Point::new(10.0, 10.0), 0.0).unwrap(),
        Some(group)
    );
    assert!(
        !session.release_clipping_mask().unwrap(),
        "nothing left to release"
    );
}

#[test]
fn a_mask_needs_a_shape_on_top() {
    let mut session = Session::new();
    let a = add(&mut session, square(Rect::new(0.0, 0.0, 10.0, 10.0)));
    assert!(!session.make_clipping_mask().unwrap(), "one shape alone");
    let b = add(&mut session, square(Rect::new(5.0, 5.0, 20.0, 20.0)));
    select(&mut session, &[a, b]);
    session.group_selection().unwrap();
    // A group whose topmost child is a shape becomes a mask itself.
    assert!(session.make_clipping_mask().unwrap());
    let group = session.selection().ids()[0];
    assert!(session.document().get(group).unwrap().common.clip);
}

#[test]
fn blend_shadow_and_blur_are_set_in_the_panel_as_one_step_each() {
    let mut session = Session::new();
    let a = add(&mut session, square(Rect::new(0.0, 0.0, 10.0, 10.0)));
    select(&mut session, &[a]);
    session
        .set_property(Property::BlendMode(BlendMode::Multiply))
        .unwrap();
    let shadow = Shadow {
        x: 2.0,
        y: 3.0,
        blur: 4.0,
        color: LinearRgba::BLACK,
    };
    session
        .set_property(Property::Shadow(Some(shadow)))
        .unwrap();
    session.set_property(Property::Blur(5.0)).unwrap();
    let p = session.properties().unwrap().unwrap();
    assert_eq!(p.blend_mode, Shared::Same(BlendMode::Multiply));
    assert_eq!(p.shadow, Shared::Same(Some(shadow)));
    assert_eq!(p.blur, Shared::Same(5.0));
    session.undo().unwrap();
    let p = session.properties().unwrap().unwrap();
    assert_eq!(p.blur, Shared::Same(0.0), "the blur, alone, undone");
    assert_eq!(p.shadow, Shared::Same(Some(shadow)));
}

#[test]
fn files_keep_them_and_exports_write_them() {
    let (mut session, group) = masked();
    select(&mut session, &[group]);
    session
        .set_property(Property::BlendMode(BlendMode::ColorBurn))
        .unwrap();
    session
        .set_property(Property::Shadow(Some(Shadow::DEFAULT)))
        .unwrap();
    let text = session.save().unwrap();
    let mut back = Session::new();
    back.load(&text).unwrap();
    let node = back.document().get(group).unwrap();
    assert!(node.common.clip);
    assert_eq!(node.common.blend_mode, BlendMode::ColorBurn);
    assert_eq!(node.common.effects.shadow, Some(Shadow::DEFAULT));

    let svg = session.export_svg().unwrap();
    assert!(svg.contains("<clipPath id="), "{svg}");
    assert!(svg.contains(r#"clip-path="url(#clip-"#));
    assert!(svg.contains("<feDropShadow"));
    assert!(svg.contains("mix-blend-mode:color-burn"));
    assert_eq!(
        svg.matches("<path").count(),
        2,
        "the circle only as the clip"
    );
    let pdf = String::from_utf8_lossy(&unpacked(&session.export_pdf().unwrap())).into_owned();
    assert!(pdf.contains("W n"), "the PDF clips too");
    assert!(pdf.contains("/BM /ColorBurn"));
}
