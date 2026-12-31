//! Several artboards: drawn, picked and moved with the artboard tool, with
//! the artwork on them; sized from the panel; kept at one at least; and
//! what exports, align and snapping make of them.

use graphicgene_core::align::Align;
use graphicgene_core::color::LinearRgba;
use graphicgene_core::geom::{Point, Rect, Shape, Size};
use graphicgene_core::gesture::Modifiers;
use graphicgene_core::node::{Node, NodeId};
use graphicgene_core::session::{Grab, Pointer, Session, Tool};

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

fn grab(session: &mut Session, u: f64, v: f64, from: (f64, f64), to: (f64, f64), keys: Modifiers) {
    session
        .pointer_down(
            at(from.0, from.1),
            Some(Grab::Scale { u, v }),
            LinearRgba::BLACK,
        )
        .unwrap();
    session
        .pointer_move(Pointer {
            modifiers: keys,
            ..at(to.0, to.1)
        })
        .unwrap();
}

#[test]
fn a_handle_resizes_the_artboard_and_leaves_the_artwork() {
    let mut session = Session::new();
    let layer = square(&mut session, Rect::new(10.0, 10.0, 60.0, 60.0));
    let board = session.document().artboards()[0].id;
    assert!(session.select_artboard(board).unwrap());
    assert_eq!(session.tool(), Tool::Artboard);

    // Pressed two units off the handle: the corner does not jump there.
    let none = Modifiers::default();
    grab(&mut session, 1.0, 1.0, (802.0, 601.0), (502.4, 401.0), none);
    assert_eq!(rects(&session), [[0.0, 0.0, 500.0, 400.0]]);
    session.pointer_up().unwrap();
    assert_eq!(rects(&session), [[0.0, 0.0, 500.0, 400.0]]);
    let b = session.document().world_bounds(layer).unwrap();
    assert_eq!((b.x0, b.y0), (10.0, 10.0));
    session.undo().unwrap();
    assert_eq!(rects(&session), [[0.0, 0.0, 800.0, 600.0]]);

    // The left edge moves its place as well as its width.
    grab(&mut session, 0.0, 0.5, (0.0, 300.0), (100.0, 0.0), none);
    session.pointer_up().unwrap();
    assert_eq!(rects(&session), [[100.0, 0.0, 800.0, 600.0]]);
    session.undo().unwrap();

    let shift = Modifiers {
        shift: true,
        ..none
    };
    grab(
        &mut session,
        1.0,
        1.0,
        (800.0, 600.0),
        (1600.0, 700.0),
        shift,
    );
    assert_eq!(rects(&session), [[0.0, 0.0, 1600.0, 1200.0]]);
    session.pointer_cancel().unwrap();
    assert_eq!(rects(&session), [[0.0, 0.0, 800.0, 600.0]], "put back");

    let alt = Modifiers { alt: true, ..none };
    grab(&mut session, 1.0, 0.5, (800.0, 300.0), (900.0, 300.0), alt);
    session.pointer_up().unwrap();
    assert_eq!(rects(&session), [[-100.0, 0.0, 900.0, 600.0]]);

    // Dragged past the far side, it stays an artboard.
    grab(
        &mut session,
        1.0,
        1.0,
        (900.0, 600.0),
        (-900.0, -900.0),
        none,
    );
    session.pointer_up().unwrap();
    assert_eq!(rects(&session), [[-100.0, 0.0, -99.0, 1.0]]);
}

#[test]
fn artboards_are_added_beside_the_rest_and_put_in_order() {
    let mut session = Session::new();
    let first = session.document().artboards()[0].id;
    let second = session.add_artboard().unwrap();
    let third = session.add_artboard().unwrap();
    assert_eq!(
        rects(&session)[1..],
        [[840.0, 0.0, 1640.0, 600.0], [1680.0, 0.0, 2480.0, 600.0]]
    );
    assert_eq!(session.current_artboard().unwrap().id, third);
    let names = |s: &Session| -> Vec<String> {
        s.document()
            .artboards()
            .into_iter()
            .map(|b| b.name)
            .collect()
    };
    assert_eq!(names(&session), ["Artboard 1", "Artboard 2", "Artboard 3"]);

    assert!(session.move_artboard(third, 0).unwrap());
    assert!(!session.move_artboard(third, 0).unwrap());
    let order: Vec<NodeId> = session
        .document()
        .artboards()
        .iter()
        .map(|b| b.id)
        .collect();
    assert_eq!(order, [third, first, second]);
    session.undo().unwrap();

    // A name in use is not given twice.
    session.select_artboard(second).unwrap();
    session.delete_selection().unwrap();
    session.add_artboard().unwrap();
    assert_eq!(names(&session), ["Artboard 1", "Artboard 3", "Artboard 4"]);
    // Only artboards are picked as such.
    let layer = square(&mut session, Rect::new(0.0, 0.0, 5.0, 5.0));
    assert!(!session.select_artboard(layer).unwrap());
}

/// Drawing, moving and resizing an artboard catch on layers and on other
/// artboards, and show the line they caught on.
#[test]
fn artboard_drags_snap() {
    let mut session = Session::new();
    square(&mut session, Rect::new(900.0, 100.0, 1000.0, 250.0));
    let board = session.document().artboards()[0].id;
    session.select_artboard(board).unwrap();
    let none = Modifiers::default();
    // The right edge, three short of the layer's left one.
    grab(&mut session, 1.0, 0.5, (800.0, 300.0), (897.0, 300.0), none);
    assert_eq!(rects(&session), [[0.0, 0.0, 900.0, 600.0]]);
    let [x, y] = session.overlay().unwrap().guides;
    assert!(x.is_some() && y.is_none(), "one axis: {x:?} {y:?}");
    session.pointer_up().unwrap();
    assert_eq!(session.overlay().unwrap().guides, [None; 2]);
    // Ctrl holds it off; Shift on a corner keeps the proportions instead.
    let ctrl = Modifiers { ctrl: true, ..none };
    grab(&mut session, 1.0, 0.5, (900.0, 300.0), (997.0, 300.0), ctrl);
    session.pointer_up().unwrap();
    assert_eq!(rects(&session)[0][2], 997.0);
    session.undo().unwrap();
    session.undo().unwrap();
    let shift = Modifiers {
        shift: true,
        ..none
    };
    grab(
        &mut session,
        1.0,
        1.0,
        (800.0, 600.0),
        (897.0, 600.0),
        shift,
    );
    session.pointer_up().unwrap();
    assert_eq!(rects(&session)[0][2], 897.0);
}
