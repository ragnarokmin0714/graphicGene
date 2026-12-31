//! Symbols: copies whose insides follow each other.

use graphicgene_core::color::LinearRgba;
use graphicgene_core::geom::{Point, Rect, Shape, Vec2};
use graphicgene_core::gesture::Modifiers;
use graphicgene_core::node::{Node, NodeId, NodeKind};
use graphicgene_core::paint::Paint;
use graphicgene_core::properties::{Property, Shared};
use graphicgene_core::session::{Pointer, Session, Tool};
use graphicgene_core::text::{TextNode, TextStyle};

const RED: LinearRgba = LinearRgba::new(1.0, 0.0, 0.0, 1.0);
const BLUE: LinearRgba = LinearRgba::new(0.0, 0.0, 1.0, 1.0);

fn add(session: &mut Session, rect: Rect, fill: LinearRgba) -> NodeId {
    session
        .insert(Node::vector("Shape", rect.to_path(0.1), Some(fill)))
        .unwrap()
}

fn select(session: &mut Session, ids: &[NodeId]) {
    session.clear_selection().unwrap();
    for &id in ids {
        session.select_layer(id, true).unwrap();
    }
}

fn children(session: &Session, id: NodeId) -> Vec<NodeId> {
    session.document().children_of(id).unwrap().to_vec()
}

fn layers(session: &Session) -> Vec<NodeId> {
    children(session, session.document().root())
}

fn fills(session: &Session, group: NodeId) -> Vec<Option<Paint>> {
    children(session, group)
        .into_iter()
        .map(|id| match &session.document().get(id).unwrap().kind {
            NodeKind::Vector(v) => v.fill.clone(),
            other => panic!("not a shape: {other:?}"),
        })
        .collect()
}

fn bounds(session: &Session, id: NodeId) -> Rect {
    session.document().world_bounds(id).unwrap()
}

/// Two shapes made a symbol, and a copy of it 200 to the right.
fn pair() -> (Session, NodeId, NodeId) {
    let mut session = Session::new();
    let a = add(&mut session, Rect::new(0.0, 0.0, 20.0, 20.0), RED);
    let b = add(&mut session, Rect::new(30.0, 0.0, 50.0, 20.0), BLUE);
    select(&mut session, &[a, b]);
    assert!(session.create_symbol().unwrap());
    let [first] = layers(&session)[..] else {
        panic!("one group")
    };
    session.duplicate_selection().unwrap();
    session.nudge(Vec2::new(200.0, 0.0)).unwrap();
    let second = session.selection().ids()[0];
    (session, first, second)
}

#[test]
fn a_change_inside_one_shows_in_the_others_as_one_step() {
    let (mut session, first, second) = pair();
    let inside = children(&session, second)[0];
    select(&mut session, &[inside]);
    session.set_property(Property::Fill(Some(BLUE))).unwrap();
    assert_eq!(fills(&session, first), fills(&session, second));
    assert_eq!(fills(&session, first)[0], Some(BLUE.into()));
    assert_eq!(
        session.selection().ids(),
        [inside],
        "where the change was made"
    );
    assert!(session.undo().unwrap());
    assert_eq!(fills(&session, first)[0], Some(RED.into()));
    assert_eq!(fills(&session, second)[0], Some(RED.into()));
    session.redo().unwrap();
    assert_eq!(fills(&session, first)[0], Some(BLUE.into()));
}

#[test]
fn an_instance_keeps_its_own_place_opacity_and_name() {
    let (mut session, first, second) = pair();
    select(&mut session, &[second]);
    session.set_property(Property::Opacity(0.5)).unwrap();
    session.set_property(Property::Width(100.0)).unwrap();
    session.rename(second, "Big").unwrap();
    assert_eq!(session.document().get(first).unwrap().common.opacity, 1.0);
    assert_eq!(bounds(&session, first).width(), 50.0);
    assert_eq!(session.document().get(first).unwrap().common.name, "Symbol");

    // A drag inside the scaled one moves its own shape as dragged, and the
    // other's by as much in the symbol's own size.
    let inside = children(&session, second)[1];
    select(&mut session, &[inside]);
    session.set_tool(Tool::Direct).unwrap();
    let at = |x: f64, y: f64| Pointer {
        point: Point::new(x, y),
        modifiers: Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
        hit_tolerance: 1.0,
        pick_tolerance: 1.0,
    };
    let from = bounds(&session, inside).center();
    session.pointer_down(at(from.x, from.y), None, RED).unwrap();
    session
        .pointer_move(at(from.x + 10.0, from.y + 8.0))
        .unwrap();
    let still = bounds(&session, children(&session, first)[1]);
    assert_eq!(
        still.x0, 30.0,
        "until the release only the one dragged moves"
    );
    session.pointer_up().unwrap();
    let moved = bounds(&session, children(&session, first)[1]);
    assert!((moved.x0 - 35.0).abs() < 1e-6, "{moved:?}");
}

#[test]
fn layers_put_in_and_taken_out_follow() {
    let (mut session, first, second) = pair();
    let extra = add(&mut session, Rect::new(200.0, 40.0, 220.0, 60.0), RED);
    select(&mut session, &[extra]);
    session
        .move_selection(graphicgene_core::layers::Drop::Inside(second))
        .unwrap();
    assert_eq!(children(&session, first).len(), 3);
    assert_eq!(bounds(&session, first), Rect::new(0.0, 0.0, 50.0, 60.0));
    let gone = children(&session, first)[0];
    select(&mut session, &[gone]);
    session.delete_selection().unwrap();
    assert_eq!(children(&session, second).len(), 2);
    session.undo().unwrap();
    session.undo().unwrap();
    assert_eq!(children(&session, first).len(), 2);
    assert_eq!(children(&session, second).len(), 2);
    assert_eq!(layers(&session), [first, second, extra]);
}

#[test]
fn a_link_broken_stays_as_it_was() {
    let (mut session, first, second) = pair();
    select(&mut session, &[second]);
    assert_eq!(session.properties().unwrap().unwrap().instances, Some(2));
    assert!(session.break_symbol_link().unwrap());
    assert_eq!(session.properties().unwrap().unwrap().instances, None);
    let inside = children(&session, first)[0];
    select(&mut session, &[inside]);
    session.set_property(Property::Fill(Some(BLUE))).unwrap();
    assert_eq!(fills(&session, second)[0], Some(RED.into()));
    assert!(
        !session.break_symbol_link().unwrap(),
        "no instance selected"
    );
    session.undo().unwrap();
    session.undo().unwrap();
    select(&mut session, &[first]);
    assert!(session.select_instances().unwrap());
    assert_eq!(session.selection().len(), 2, "linked again");
}

#[test]
fn changing_both_at_once_leaves_a_selection_that_exists() {
    let (mut session, first, second) = pair();
    let picked = [children(&session, first)[0], children(&session, second)[0]];
    select(&mut session, &picked);
    session.set_property(Property::Fill(Some(BLUE))).unwrap();
    assert_eq!(fills(&session, first), fills(&session, second));
    let doc = session.document();
    assert!(
        session
            .selection()
            .ids()
            .iter()
            .all(|&id| doc.is_attached(id))
    );
    assert!(session.overlay().is_ok() && session.properties().is_ok());
}

#[test]
fn a_symbol_inside_another_follows_everywhere() {
    let (mut session, first, second) = pair();
    // A second symbol holding the first one's instance and a frame.
    let frame = add(&mut session, Rect::new(-10.0, -10.0, 60.0, 30.0), BLUE);
    select(&mut session, &[first, frame]);
    assert!(session.create_symbol().unwrap());
    let outer = session.selection().ids()[0];
    session.duplicate_selection().unwrap();
    let copy = session.selection().ids()[0];
    let inner = |session: &Session, outer: NodeId| children(session, outer)[0];
    assert_ne!(inner(&session, outer), inner(&session, copy));

    // Change the inner one where it stands alone.
    let inside = children(&session, second)[1];
    select(&mut session, &[inside]);
    session.set_property(Property::Fill(Some(RED))).unwrap();
    for at in [inner(&session, outer), inner(&session, copy), second] {
        assert_eq!(fills(&session, at)[1], Some(RED.into()));
    }
    // And move it within the outer one.
    let id = inner(&session, copy);
    select(&mut session, &[id]);
    session.nudge(Vec2::new(5.0, 0.0)).unwrap();
    let other = inner(&session, outer);
    assert_eq!(bounds(&session, other).x0, 5.0);
    assert_eq!(
        bounds(&session, second).x0,
        200.0,
        "its own place is not the symbol's"
    );
}

#[test]
fn an_instance_put_inside_its_own_symbol_becomes_a_plain_group() {
    let (mut session, first, second) = pair();
    select(&mut session, &[second]);
    session
        .move_selection(graphicgene_core::layers::Drop::Inside(first))
        .unwrap();
    assert_eq!(children(&session, first).len(), 3);
    let symbol = |id| session.document().get(id).unwrap().common.symbol;
    assert!(symbol(first).is_some());
    assert_eq!(symbol(second), None);
    session.undo().unwrap();
    assert_eq!(layers(&session), [first, second]);
    assert!(
        session
            .document()
            .get(second)
            .unwrap()
            .common
            .symbol
            .is_some()
    );
}

#[test]
fn pasting_keeps_the_link_here_and_makes_a_new_symbol_elsewhere() {
    let (mut session, first, second) = pair();
    select(&mut session, &[second]);
    let clip = session.copy_selection().unwrap().unwrap();
    session.paste(&clip).unwrap();
    let pasted = session.selection().ids()[0];
    let symbol = |session: &Session, id: NodeId| session.document().get(id).unwrap().common.symbol;
    assert_eq!(symbol(&session, pasted), symbol(&session, first));

    // Another document has a symbol of the same number, but another one.
    let mut other = Session::new();
    let shape = add(&mut other, Rect::new(0.0, 0.0, 5.0, 5.0), BLUE);
    select(&mut other, &[shape]);
    other.create_symbol().unwrap();
    let theirs = other.selection().ids()[0];
    assert_eq!(symbol(&other, theirs), symbol(&session, first));
    other.paste(&clip).unwrap();
    other.paste(&clip).unwrap();
    let ours = other.selection().ids()[0];
    assert_ne!(symbol(&other, ours), symbol(&other, theirs));
    let inside = children(&other, ours)[0];
    select(&mut other, &[inside]);
    other.set_property(Property::Fill(Some(BLUE))).unwrap();
    assert_eq!(
        children(&other, theirs).len(),
        1,
        "the other symbol is untouched"
    );
}

#[test]
fn symbols_are_saved_and_still_follow_after_a_load() {
    let (session, ..) = pair();
    let json = session.save().unwrap();
    let mut session = Session::new();
    session.load(&json).unwrap();
    let [first, second] = layers(&session)[..] else {
        panic!("two instances")
    };
    let inside = children(&session, first)[0];
    select(&mut session, &[inside]);
    session.set_property(Property::Fill(Some(BLUE))).unwrap();
    assert_eq!(fills(&session, second)[0], Some(BLUE.into()));
    // A document without any says nothing of them.
    assert!(!Session::new().save().unwrap().contains("symbol"));
}

#[test]
fn one_group_becomes_a_symbol_as_it_is() {
    let mut session = Session::new();
    assert!(!session.create_symbol().unwrap(), "nothing selected");
    let a = add(&mut session, Rect::new(0.0, 0.0, 20.0, 20.0), RED);
    let b = add(&mut session, Rect::new(30.0, 0.0, 50.0, 20.0), BLUE);
    select(&mut session, &[a, b]);
    session.group_selection().unwrap();
    let group = session.selection().ids()[0];
    assert!(session.create_symbol().unwrap());
    assert_eq!(layers(&session), [group]);
    assert!(!session.create_symbol().unwrap(), "it is one already");
    session.undo().unwrap();
    assert_eq!(session.document().get(group).unwrap().common.symbol, None);
}

fn set_text(session: &mut Session, id: NodeId, words: &str) {
    assert!(session.edit_text(id).unwrap());
    session.preview_text(words).unwrap();
    session.commit_text().unwrap();
}

fn text(session: &Session, id: NodeId) -> String {
    match &session.document().get(id).unwrap().kind {
        NodeKind::Text(text) => text.content.clone(),
        other => panic!("not a text: {other:?}"),
    }
}

/// A button — a box and its label — made a symbol, with two copies.
fn buttons() -> (Session, [NodeId; 3]) {
    let mut session = Session::new();
    let base = add(&mut session, Rect::new(0.0, 0.0, 80.0, 24.0), RED);
    let label = Node::text(
        "Label",
        TextNode::new("OK", TextStyle::default(), Some(LinearRgba::BLACK)),
    );
    let label = session.insert(label).unwrap();
    select(&mut session, &[base, label]);
    assert!(session.create_symbol().unwrap());
    for _ in 0..2 {
        session.duplicate_selection().unwrap();
        session.nudge(Vec2::new(0.0, 40.0)).unwrap();
    }
    let ids = layers(&session).try_into().expect("three");
    (session, ids)
}

#[test]
fn a_copy_keeps_its_own_text_while_the_rest_follows() {
    let (mut session, [a, b, c]) = buttons();
    let label = |session: &Session, id| text(session, children(session, id)[1]);
    let mine = children(&session, b)[1];
    select(&mut session, &[mine]);
    assert!(session.set_own(true, true).unwrap());
    assert!(!session.set_own(true, true).unwrap(), "already");
    set_text(&mut session, mine, "Cancel");
    assert_eq!(
        [a, b, c].map(|id| label(&session, id)),
        ["OK", "Cancel", "OK"]
    );

    // The others' text goes round it; everything else reaches it.
    let theirs = children(&session, a)[1];
    set_text(&mut session, theirs, "Yes");
    assert_eq!(
        [a, b, c].map(|id| label(&session, id)),
        ["Yes", "Cancel", "Yes"]
    );
    let base = children(&session, a)[0];
    select(&mut session, &[base]);
    session.set_property(Property::Fill(Some(BLUE))).unwrap();
    for id in [b, c] {
        let base = children(&session, id)[0];
        let NodeKind::Vector(v) = &session.document().get(base).unwrap().kind else {
            panic!("a box")
        };
        assert_eq!(v.fill, Some(BLUE.into()));
    }
    assert_eq!(label(&session, b), "Cancel");

    // A layer put under the label moves its place, not whose text it is.
    session.duplicate_selection().unwrap();
    assert_eq!(children(&session, b).len(), 3);
    let words = |session: &Session, id| {
        let ids = children(session, id);
        text(session, *ids.last().unwrap())
    };
    assert_eq!(
        [a, b, c].map(|id| words(&session, id)),
        ["Yes", "Cancel", "Yes"]
    );

    // Saved and loaded, and followed again: back to what the others say.
    let json = session.save().unwrap();
    let mut session = Session::new();
    session.load(&json).unwrap();
    let ids = layers(&session);
    let mine = *children(&session, ids[1]).last().unwrap();
    select(&mut session, &[mine]);
    assert_eq!(
        session.properties().unwrap().unwrap().own_text,
        Some(Shared::Same(true))
    );
    assert!(session.set_own(true, false).unwrap());
    assert_eq!(text(&session, mine), "Yes");
    assert_eq!(session.selection().ids(), [mine], "still selected");
    session.undo().unwrap();
    assert_eq!(text(&session, mine), "Cancel", "one step");
}

#[test]
fn a_copy_keeps_its_own_colours() {
    let (mut session, first, second) = pair();
    let mine = children(&session, second)[0];
    select(&mut session, &[mine]);
    let own = |session: &mut Session| session.properties().unwrap().unwrap().own_paint;
    assert_eq!(own(&mut session), Some(Shared::Same(false)));
    session.set_own(false, true).unwrap();
    session.set_property(Property::Fill(Some(BLUE))).unwrap();
    session.set_property(Property::StrokeColor(RED)).unwrap();
    assert_eq!(
        fills(&session, first),
        [Some(RED.into()), Some(BLUE.into())]
    );
    assert_eq!(
        fills(&session, second),
        [Some(BLUE.into()), Some(BLUE.into())]
    );
    // Its shape and place still follow, both ways.
    session.nudge(Vec2::new(0.0, 7.0)).unwrap();
    let moved = bounds(&session, children(&session, first)[0]);
    assert_eq!(moved.y0, 7.0);

    // A copy of the copy keeps it too; a broken link forgets it.
    select(&mut session, &[second]);
    assert_eq!(own(&mut session), None, "not asked of an instance itself");
    session.duplicate_selection().unwrap();
    let third = session.selection().ids()[0];
    assert_eq!(fills(&session, third), fills(&session, second));
    session.break_symbol_link().unwrap();
    let inside = children(&session, third)[0];
    assert!(session.document().get(inside).unwrap().common.own.is_none());
    select(&mut session, &[inside]);
    assert_eq!(own(&mut session), None);
    assert!(!session.set_own(false, true).unwrap());
}
