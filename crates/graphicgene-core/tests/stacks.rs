//! Auto layout: groups that keep their layers in a row or a column.

use graphicgene_core::align::Distribute::{self, Horizontal, Vertical};
use graphicgene_core::color::LinearRgba;
use graphicgene_core::geom::{Point, Rect, Shape, Vec2};
use graphicgene_core::gesture::Modifiers;
use graphicgene_core::node::{Node, NodeId, StackAlign};
use graphicgene_core::properties::{Property, Shared};
use graphicgene_core::session::{Pointer, Session};

fn add(session: &mut Session, name: &str, rect: Rect) -> NodeId {
    session
        .insert(Node::vector(
            name,
            rect.to_path(0.1),
            Some(LinearRgba::BLACK),
        ))
        .unwrap()
}

fn select(session: &mut Session, ids: &[NodeId]) {
    session.clear_selection().unwrap();
    for &id in ids {
        session.select_layer(id, true).unwrap();
    }
}

fn bounds(session: &mut Session, id: NodeId) -> [f64; 4] {
    session.layout().unwrap();
    let b = session.document().world_bounds(id).unwrap();
    [b.x0, b.y0, b.x1, b.y1].map(|v| (v * 1e6).round() / 1e6)
}

fn lefts(session: &mut Session, ids: &[NodeId]) -> Vec<f64> {
    ids.iter().map(|&id| bounds(session, id)[0]).collect()
}

/// Three boxes 20, 30 and 40 wide, in no order, some way apart.
fn three() -> (Session, [NodeId; 3]) {
    let mut session = Session::new();
    let b = add(&mut session, "b", Rect::new(130.0, 104.0, 160.0, 114.0));
    let a = add(&mut session, "a", Rect::new(100.0, 100.0, 120.0, 120.0));
    let c = add(&mut session, "c", Rect::new(180.0, 90.0, 220.0, 130.0));
    select(&mut session, &[a, b, c]);
    (session, [a, b, c])
}

fn stack(axis: Option<Distribute>) -> (Session, NodeId, [NodeId; 3]) {
    let (mut session, ids) = three();
    assert!(session.stack_selection(axis).unwrap());
    let group = session.selection().ids()[0];
    (session, group, ids)
}

fn at(x: f64, y: f64) -> Pointer {
    Pointer {
        point: Point::new(x, y),
        modifiers: Modifiers::default(),
        hit_tolerance: 1.0,
        pick_tolerance: 0.0,
    }
}

#[test]
fn layers_become_a_row_in_the_order_they_lie_and_undo_is_one_step() {
    let (mut session, group, ids) = stack(None);
    // Gaps of 10 and 20: 15 on average, from the first one's left; tops on
    // the highest top.
    assert_eq!(lefts(&mut session, &ids), [100.0, 135.0, 180.0]);
    assert!(ids.iter().all(|&id| bounds(&mut session, id)[1] == 90.0));
    // The layer panel lists them from the top: a, b, c.
    let mut order = session.document().children_of(group).unwrap().to_vec();
    order.reverse();
    assert_eq!(order, ids);
    session.undo().unwrap();
    assert_eq!(lefts(&mut session, &ids), [100.0, 130.0, 180.0]);
    assert_eq!(bounds(&mut session, ids[1])[1], 104.0);
    assert!(!session.document().is_attached(group), "no group either");
    session.redo().unwrap();
    assert_eq!(lefts(&mut session, &ids), [100.0, 135.0, 180.0]);
}

#[test]
fn gap_direction_and_alignment_are_properties() {
    let (mut session, group, ids) = stack(Some(Horizontal));
    session.set_property(Property::StackGap(5.0)).unwrap();
    assert_eq!(lefts(&mut session, &ids), [100.0, 125.0, 160.0]);
    session
        .set_property(Property::StackAlign(StackAlign::Center))
        .unwrap();
    // Heights 20, 10 and 40 about one line.
    assert_eq!(
        ids.map(|id| bounds(&mut session, id)[1]),
        [100.0, 105.0, 90.0]
    );
    // A scrub shows as it goes, and leaves nothing when dropped.
    session.preview_property(Property::StackGap(50.0)).unwrap();
    assert_eq!(lefts(&mut session, &ids), [100.0, 170.0, 250.0]);
    session.cancel_property().unwrap();
    assert_eq!(lefts(&mut session, &ids), [100.0, 125.0, 160.0]);

    assert!(session.stack_selection(Some(Vertical)).unwrap());
    let tops = ids.map(|id| bounds(&mut session, id)[1]);
    assert_eq!(tops, [90.0, 115.0, 130.0]);
    let Some(Shared::Same(Some(now))) = session.properties().unwrap().unwrap().stack else {
        panic!("a stack")
    };
    assert_eq!(
        (now.axis, now.gap, now.align),
        (Vertical, 5.0, StackAlign::Center)
    );

    // Let go, they lie where they are.
    assert!(session.unstack_selection().unwrap());
    let before = ids.map(|id| bounds(&mut session, id));
    select(&mut session, &[ids[1]]);
    assert!(session.nudge(Vec2::new(3.0, 0.0)).unwrap());
    assert_eq!(bounds(&mut session, ids[1])[0], before[1][0] + 3.0);
    assert_eq!(bounds(&mut session, ids[2]), before[2]);
    select(&mut session, &[group]);
    assert_eq!(
        session.properties().unwrap().unwrap().stack,
        Some(Shared::Same(None))
    );
}

#[test]
fn what_changes_size_hides_or_leaves_moves_the_rest_along() {
    let (mut session, _, ids) = stack(Some(Horizontal));
    select(&mut session, &[ids[0]]);
    session.set_property(Property::Width(50.0)).unwrap();
    assert_eq!(lefts(&mut session, &ids), [100.0, 165.0, 210.0]);
    session.undo().unwrap();
    assert_eq!(lefts(&mut session, &ids), [100.0, 135.0, 180.0]);

    session.set_visible(&ids[..1], false).unwrap();
    assert_eq!(lefts(&mut session, &ids[1..]), [100.0, 145.0]);
    session.undo().unwrap();
    select(&mut session, &[ids[1]]);
    session.delete_selection().unwrap();
    assert_eq!(lefts(&mut session, &[ids[0], ids[2]]), [100.0, 135.0]);
    session.undo().unwrap();
    assert_eq!(lefts(&mut session, &ids), [100.0, 135.0, 180.0]);

    // The arrow keys have nothing to say in a stack.
    select(&mut session, &[ids[1]]);
    assert!(!session.nudge(Vec2::new(1.0, 0.0)).unwrap());

    // Saved, loaded, and still a stack.
    let json = session.save().unwrap();
    let mut again = Session::new();
    again.load(&json).unwrap();
    let group = again
        .document()
        .children_of(again.document().root())
        .unwrap()[0];
    select(&mut again, &[group]);
    again.set_property(Property::StackGap(0.0)).unwrap();
    let mut inside = again.document().children_of(group).unwrap().to_vec();
    inside.reverse();
    assert_eq!(lefts(&mut again, &inside), [100.0, 120.0, 150.0]);
}

#[test]
fn a_drag_puts_a_layer_elsewhere_in_the_order() {
    let (mut session, group, [a, b, c]) = stack(Some(Horizontal));
    session.layout().unwrap();
    session.set_snapping(false);
    select(&mut session, &[a]);
    session
        .pointer_down(at(110.0, 100.0), None, LinearRgba::BLACK)
        .unwrap();
    // To between b (135–165) and c (180–220).
    session.pointer_move(at(182.0, 140.0)).unwrap();
    assert_eq!(bounds(&mut session, a)[0], 172.0, "under the pointer");
    session.pointer_up().unwrap();
    assert_eq!(lefts(&mut session, &[b, a, c]), [100.0, 145.0, 180.0]);
    assert_eq!(bounds(&mut session, a)[1], 90.0);
    assert_eq!(session.selection().ids(), [a]);
    session.undo().unwrap();
    assert_eq!(lefts(&mut session, &[a, b, c]), [100.0, 135.0, 180.0]);
    // Not far enough: it goes back.
    session
        .pointer_down(at(110.0, 100.0), None, LinearRgba::BLACK)
        .unwrap();
    session.pointer_move(at(118.0, 160.0)).unwrap();
    session.pointer_up().unwrap();
    assert_eq!(lefts(&mut session, &[a, b, c]), [100.0, 135.0, 180.0]);
    // The whole stack moves as any group.
    select(&mut session, &[group]);
    session.nudge(Vec2::new(10.0, 1.0)).unwrap();
    assert_eq!(lefts(&mut session, &[a, b, c]), [110.0, 145.0, 190.0]);
}

#[test]
fn stacks_in_stacks_and_turned_ones_work_in_their_own_space() {
    let (mut session, row, [a, b, c]) = stack(Some(Horizontal));
    let foot = add(&mut session, "foot", Rect::new(100.0, 300.0, 150.0, 310.0));
    select(&mut session, &[row, foot]);
    assert!(session.group_selection().unwrap());
    let column = session.selection().ids()[0];
    session.stack_selection(Some(Vertical)).unwrap();
    session.set_property(Property::StackGap(10.0)).unwrap();
    assert_eq!(bounds(&mut session, foot)[1], 140.0);
    // The row grows, and what is under it moves down.
    select(&mut session, &[b]);
    session.set_property(Property::Height(80.0)).unwrap();
    assert_eq!(bounds(&mut session, foot)[1], 180.0);

    select(&mut session, &[column]);
    session.set_property(Property::Rotation(90.0)).unwrap();
    let [first, second, third] = [a, b, c].map(|id| bounds(&mut session, id));
    // A quarter turn counter-clockwise: the row runs up the page.
    assert!(
        (first[1] - second[3] - 15.0).abs() < 1e-6,
        "{first:?} {second:?}"
    );
    assert!((second[1] - third[3] - 15.0).abs() < 1e-6);
}

#[test]
fn a_symbols_copies_each_fit_their_own_sizes() {
    let (mut session, row, _) = stack(Some(Horizontal));
    session.create_symbol().unwrap();
    session.duplicate_selection().unwrap();
    session.nudge(Vec2::new(0.0, 100.0)).unwrap();
    let copy = session.selection().ids()[0];
    session.set_property(Property::StackGap(1.0)).unwrap();
    let inside = |session: &Session, id| {
        let mut ids = session.document().children_of(id).unwrap().to_vec();
        ids.reverse();
        ids
    };
    let ids = inside(&session, row);
    assert_eq!(
        lefts(&mut session, &ids),
        [100.0, 121.0, 152.0],
        "the gap follows"
    );
    // The first instance was brought in line, with layers of its own.
    let first = inside(&session, row)[0];
    select(&mut session, &[first]);
    session.set_property(Property::Width(40.0)).unwrap();
    let ids = inside(&session, copy);
    assert_eq!(lefts(&mut session, &ids), [100.0, 141.0, 172.0]);
}
