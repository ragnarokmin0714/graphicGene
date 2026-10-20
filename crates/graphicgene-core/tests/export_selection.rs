//! Exporting the selection alone: a document of its own, cropped to what
//! the selected layers paint.

use graphicgene_core::color::LinearRgba;
use graphicgene_core::geom::{Rect, Shape};
use graphicgene_core::node::{Node, NodeKind, Stroke};
use graphicgene_core::session::Session;

fn rect(session: &mut Session, r: Rect) -> graphicgene_core::node::NodeId {
    session
        .insert(Node::vector("Box", r.to_path(0.1), Some(LinearRgba::BLACK)))
        .unwrap()
}

fn select(session: &mut Session, ids: &[graphicgene_core::node::NodeId]) {
    session.clear_selection().unwrap();
    for &id in ids {
        session.select_layer(id, true).unwrap();
    }
}

#[test]
fn the_selection_alone_on_an_artboard_cropped_to_it() {
    let mut session = Session::new();
    let a = rect(&mut session, Rect::new(100.0, 100.0, 150.0, 120.0));
    let b = rect(&mut session, Rect::new(200.0, 140.0, 220.0, 180.0));
    rect(&mut session, Rect::new(0.0, 0.0, 10.0, 10.0));
    select(&mut session, &[a, b]);
    let doc = session.selection_document().unwrap().unwrap();
    assert_eq!((doc.artboard().width, doc.artboard().height), (120.0, 80.0));
    let layers = doc.children_of(doc.root()).unwrap();
    assert_eq!(layers.len(), 2, "the third is left out");
    let first = doc.world_bounds(layers[0]).unwrap();
    assert_eq!(
        [first.x0, first.y0, first.x1, first.y1],
        [0.0, 0.0, 50.0, 20.0],
        "moved to the corner"
    );
    let svg = graphicgene_core::svg::to_svg(&doc).unwrap();
    assert!(svg.contains(r#"width="120" height="80""#), "{svg}");
}

#[test]
fn a_mitred_stroke_is_not_cut_off() {
    let mut session = Session::new();
    let id = rect(&mut session, Rect::new(10.0, 10.0, 50.0, 50.0));
    let mut node = session.document().get(id).unwrap().clone();
    if let NodeKind::Vector(v) = &mut node.kind {
        v.stroke = Some(Stroke::solid(LinearRgba::BLACK, 10.0));
    }
    session.delete_selection().unwrap();
    let id = session.insert(node).unwrap();
    select(&mut session, &[id]);
    let doc = session.selection_document().unwrap().unwrap();
    let size = doc.artboard();
    assert!(
        (size.width - 50.0).abs() < 0.2 && (size.height - 50.0).abs() < 0.2,
        "{size:?}"
    );
}

#[test]
fn a_layer_inside_a_group_keeps_the_groups_opacity_and_place() {
    let mut session = Session::new();
    let a = rect(&mut session, Rect::new(0.0, 0.0, 10.0, 10.0));
    let b = rect(&mut session, Rect::new(20.0, 0.0, 30.0, 10.0));
    select(&mut session, &[a, b]);
    session.group_selection().unwrap();
    let group = session.selection().ids()[0];
    session
        .execute(graphicgene_core::command::Command::SetOpacity {
            id: group,
            opacity: 0.5,
        })
        .unwrap();
    select(&mut session, &[b]);
    let doc = session.selection_document().unwrap().unwrap();
    let only = doc.children_of(doc.root()).unwrap()[0];
    assert_eq!(doc.get(only).unwrap().common.opacity, 0.5);
    assert_eq!(doc.artboard().width, 10.0);
}

#[test]
fn nothing_selected_is_nothing_to_export() {
    let mut session = Session::new();
    rect(&mut session, Rect::new(0.0, 0.0, 10.0, 10.0));
    session.clear_selection().unwrap();
    assert!(session.selection_document().unwrap().is_none());
}
