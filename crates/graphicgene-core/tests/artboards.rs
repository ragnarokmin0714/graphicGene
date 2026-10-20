//! Several artboards: drawn, picked and moved with the artboard tool, with
//! the artwork on them; sized from the panel; kept at one at least; and
//! what exports, align and snapping make of them.

use graphicgene_core::align::Align;
use graphicgene_core::color::LinearRgba;
use graphicgene_core::geom::{Point, Rect, Shape, Size};
use graphicgene_core::gesture::Modifiers;
use graphicgene_core::node::{Node, NodeId};
use graphicgene_core::session::{Pointer, Session, Tool};

fn at(x: f64, y: f64) -> Pointer {
    Pointer {
        point: Point::new(x, y),
        modifiers: Modifiers::default(),
        hit_tolerance: 4.0,
        pick_tolerance: 6.0,
    }
}

fn drag(session: &mut Session, from: (f64, f64), to: (f64, f64)) {
    session
        .pointer_down(at(from.0, from.1), None, LinearRgba::BLACK)
        .unwrap();
    session.pointer_move(at(to.0, to.1)).unwrap();
    session.pointer_up().unwrap();
}

fn square(session: &mut Session, r: Rect) -> NodeId {
    session
        .insert(Node::vector(
            "Square",
            r.to_path(0.1),
            Some(LinearRgba::BLACK),
        ))
        .unwrap()
}

fn rects(session: &Session) -> Vec<[f64; 4]> {
    session
        .document()
        .artboards()
        .iter()
        .map(|b| [b.rect.x0, b.rect.y0, b.rect.x1, b.rect.y1])
        .collect()
}

#[test]
fn a_new_document_has_one_artboard() {
    let session = Session::new();
    let boards = session.document().artboards();
    assert_eq!(boards.len(), 1);
    assert_eq!(boards[0].name, "Artboard 1");
    assert_eq!(rects(&session), [[0.0, 0.0, 800.0, 600.0]]);
    let doc = session.document();
    assert!(
        doc.children_of(doc.root()).unwrap().is_empty(),
        "not a layer"
    );
}

#[test]
fn the_artboard_tool_draws_a_new_artboard_in_one_undo_step() {
    let mut session = Session::new();
    session.set_tool(Tool::Artboard).unwrap();
    drag(&mut session, (1400.0, 300.0), (1000.0, 0.0));
    assert_eq!(rects(&session)[1], [1000.0, 0.0, 1400.0, 300.0]);
    let current = session.current_artboard().unwrap();
    assert_eq!(current.name, "Artboard 2", "picked: the current one");
    assert_eq!(session.tool(), Tool::Artboard, "the tool stays in hand");
    session.undo().unwrap();
    assert_eq!(session.document().artboards().len(), 1);
    // A click on empty canvas draws nothing.
    drag(&mut session, (2000.0, 0.0), (2001.0, 1.0));
    assert_eq!(session.document().artboards().len(), 1);
}

#[test]
fn moving_an_artboard_carries_the_artwork_on_it() {
    let mut session = Session::new();
    let on = square(&mut session, Rect::new(100.0, 100.0, 200.0, 200.0));
    let across = square(&mut session, Rect::new(700.0, 100.0, 900.0, 200.0));
    session.set_tool(Tool::Artboard).unwrap();
    drag(&mut session, (400.0, 400.0), (400.0, 1400.0));
    assert_eq!(rects(&session), [[0.0, 1000.0, 800.0, 1600.0]]);
    let doc = session.document();
    assert_eq!(
        doc.world_bounds(on).unwrap().y0,
        1100.0,
        "wholly on it: moved"
    );
    assert_eq!(
        doc.world_bounds(across).unwrap().y0,
        100.0,
        "half off: stayed"
    );
    session.undo().unwrap();
    assert_eq!(
        session.document().world_bounds(on).unwrap().y0,
        100.0,
        "one step"
    );
}

#[test]
fn the_last_artboard_is_never_deleted() {
    let mut session = Session::new();
    session.set_tool(Tool::Artboard).unwrap();
    drag(&mut session, (100.0, 100.0), (100.0, 100.0));
    assert!(!session.delete_selection().unwrap(), "the only one stays");
    drag(&mut session, (1000.0, 0.0), (1200.0, 200.0));
    assert!(session.delete_selection().unwrap());
    assert_eq!(session.document().artboards().len(), 1);
}

#[test]
fn the_panel_sizes_the_current_artboard() {
    let mut session = Session::new();
    session.set_tool(Tool::Artboard).unwrap();
    drag(&mut session, (1000.0, 0.0), (1200.0, 200.0));
    assert!(session.set_artboard(500.0, 300.0).unwrap());
    assert_eq!(rects(&session)[1], [1000.0, 0.0, 1500.0, 300.0]);
    assert_eq!(
        rects(&session)[0],
        [0.0, 0.0, 800.0, 600.0],
        "the other untouched"
    );
}

#[test]
fn the_current_artboard_follows_the_selection() {
    let mut session = Session::new();
    session.set_tool(Tool::Artboard).unwrap();
    drag(&mut session, (1000.0, 0.0), (1400.0, 300.0));
    session.set_tool(Tool::Select).unwrap();
    let there = square(&mut session, Rect::new(1100.0, 50.0, 1200.0, 150.0));
    session.select_layer(there, false).unwrap();
    assert_eq!(session.current_artboard().unwrap().name, "Artboard 2");
    // One layer aligns to its own artboard.
    session.align_selection(Align::Right).unwrap();
    assert_eq!(session.document().world_bounds(there).unwrap().x1, 1400.0);
}

#[test]
fn exports_cut_to_an_artboard_and_pdf_has_a_page_each() {
    let mut session = Session::new();
    session.set_tool(Tool::Artboard).unwrap();
    drag(&mut session, (1000.0, 0.0), (1400.0, 300.0));
    let second = session.document().artboards()[1].rect;
    let svg = graphicgene_core::svg::to_svg_of(session.document(), second).unwrap();
    assert!(
        svg.contains(r#"width="400" height="300" viewBox="1000 0 400 300""#),
        "{svg}"
    );
    let pdf = String::from_utf8_lossy(&session.export_pdf().unwrap()).into_owned();
    assert!(pdf.contains("/Count 2"), "two pages");
    assert!(pdf.contains("/MediaBox [0 0 400 300]") && pdf.contains("/MediaBox [0 0 800 600]"));
}

#[test]
fn artboards_are_saved() {
    let mut session = Session::new();
    session.set_tool(Tool::Artboard).unwrap();
    drag(&mut session, (1000.0, 0.0), (1400.0, 300.0));
    let text = session.save().unwrap();
    let mut back = Session::new();
    back.load(&text).unwrap();
    assert_eq!(rects(&back), rects(&session));
    assert_eq!(
        back.document().artboard(),
        Size::new(800.0, 600.0),
        "the first's size"
    );
}
