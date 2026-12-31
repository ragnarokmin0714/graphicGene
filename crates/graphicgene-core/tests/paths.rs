//! Paths worked on whole: flipped, cut with the scissors and the knife,
//! joined, strokes made shapes, and paths set off from others.

use graphicgene_core::anchors::AnchorPath;
use graphicgene_core::boolean::{Combine, Operand};
use graphicgene_core::color::LinearRgba;
use graphicgene_core::geom::{Affine, BezPath, Circle, Point, Rect, Shape};
use graphicgene_core::gesture::Modifiers;
use graphicgene_core::node::{Dash, FillRule, LineCap, Node, NodeId, NodeKind, Stroke, VectorNode};
use graphicgene_core::properties::Property;
use graphicgene_core::session::{Flip, Pointer, Session, Tool};
use graphicgene_pathfinder as pathfinder;

const RED: LinearRgba = LinearRgba::new(1.0, 0.0, 0.0, 1.0);
const BLUE: LinearRgba = LinearRgba::new(0.0, 0.0, 1.0, 1.0);

/// A shape in the document, selected as one just drawn is.
fn add(session: &mut Session, path: impl Shape, fill: Option<LinearRgba>) -> NodeId {
    let id = session
        .insert(Node::vector("Shape", path.to_path(0.01), fill))
        .unwrap();
    session.select_layer(id, false).unwrap();
    id
}

fn stroke(session: &mut Session, id: NodeId, stroke: Stroke) {
    session.select_layer(id, false).unwrap();
    session
        .set_property(Property::StrokeColor(stroke.color))
        .unwrap();
    session
        .set_property(Property::StrokeWidth(stroke.width))
        .unwrap();
    session
        .set_property(Property::StrokeCap(stroke.cap))
        .unwrap();
    if let Some(dash) = stroke.dash {
        session
            .set_property(Property::StrokeDash(dash.length))
            .unwrap();
        session.set_property(Property::StrokeGap(dash.gap)).unwrap();
    }
}

fn select(session: &mut Session, ids: &[NodeId]) {
    session.clear_selection().unwrap();
    for &id in ids {
        session.select_layer(id, true).unwrap();
    }
}

fn vector(session: &Session, id: NodeId) -> &VectorNode {
    match &session.document().get(id).unwrap().kind {
        NodeKind::Vector(vector) => vector,
        other => panic!("not a shape: {other:?}"),
    }
}

fn on_page(session: &Session, id: NodeId) -> BezPath {
    session.document().world_transform(id).unwrap() * vector(session, id).path.clone()
}

fn layers(session: &Session) -> Vec<NodeId> {
    let doc = session.document();
    doc.children_of(doc.root()).unwrap().to_vec()
}

fn at(x: f64, y: f64) -> Pointer {
    Pointer {
        point: Point::new(x, y),
        modifiers: Modifiers::default(),
        hit_tolerance: 4.0,
        pick_tolerance: 6.0,
    }
}

fn click(session: &mut Session, x: f64, y: f64) {
    session.pointer_down(at(x, y), None, RED).unwrap();
    session.pointer_up().unwrap();
}

fn near(a: f64, b: f64, slack: f64) -> bool {
    (a - b).abs() <= slack
}

fn shapes(operands: &[Operand]) -> Vec<pathfinder::Shape> {
    operands
        .iter()
        .map(|o| pathfinder::Shape {
            path: o.path.clone(),
            even_odd: o.even_odd,
        })
        .collect()
}

/// Draw the knife through `points` and cut, as the page does.
fn knife(session: &mut Session, points: &[(f64, f64)], modifiers: Modifiers) -> bool {
    session.set_tool(Tool::Knife).unwrap();
    let press = |&(x, y): &(f64, f64)| Pointer {
        modifiers,
        ..at(x, y)
    };
    session.pointer_down(press(&points[0]), None, RED).unwrap();
    for p in &points[1..] {
        session.pointer_move(press(p)).unwrap();
    }
    assert!(
        session.overlay().unwrap().knife.is_some(),
        "drawn as it goes"
    );
    session.pointer_up().unwrap();
    assert!(session.knife_waiting());
    let Some(cut) = session.take_knife_cut().unwrap() else {
        return false;
    };
    let pieces = shapes(&cut.shapes)
        .iter()
        .zip(&cut.shapes)
        .map(|(shape, o)| (o.id, pathfinder::divide(shape, &cut.line)))
        .collect();
    session.place_pieces(pieces).unwrap()
}

fn offset(session: &mut Session, distance: f64) -> bool {
    let made = session
        .offset_operands(distance)
        .unwrap()
        .into_iter()
        .filter_map(|part| {
            let how = match part.how {
                Combine::MinusFront => pathfinder::Combine::MinusFront,
                _ => pathfinder::Combine::Unite,
            };
            Some((part.id, pathfinder::combine(&shapes(&part.shapes), how)?))
        })
        .collect();
    session.place_offsets(distance, made).unwrap()
}

/// A triangle leaning left, so that a flip shows.
fn wedge() -> BezPath {
    let mut path = BezPath::new();
    path.move_to((10.0, 20.0));
    path.line_to((110.0, 80.0));
    path.line_to((10.0, 80.0));
    path.close_path();
    path
}

// ---- Flip --------------------------------------------------------------------

#[test]
fn a_flip_mirrors_about_the_middle_and_keeps_the_box() {
    for (flip, now_in) in [
        (Flip::Horizontal, Point::new(100.0, 40.0)),
        (Flip::Vertical, Point::new(20.0, 70.0)),
    ] {
        let mut session = Session::new();
        let id = add(&mut session, wedge(), Some(RED));
        session.set_property(Property::Rotation(0.0)).unwrap();
        let before = session.properties().unwrap().unwrap();
        assert!(session.flip_selection(flip).unwrap());
        assert_ne!(on_page(&session, id).winding(now_in), 0);
        let gone = match flip {
            Flip::Horizontal => Point::new(20.0, 30.0),
            Flip::Vertical => Point::new(100.0, 78.0),
        };
        assert_eq!(on_page(&session, id).winding(gone), 0, "{flip:?}");
        let after = session.properties().unwrap().unwrap();
        for (a, b) in [
            (before.x, after.x),
            (before.y, after.y),
            (before.width, after.width),
            (before.height, after.height),
            (0.0, after.rotation),
        ] {
            assert!(near(a, b, 1e-9), "{before:?} became {after:?}");
        }
        assert!(session.undo().unwrap());
        assert_ne!(on_page(&session, id).winding(gone), 0);
    }
}

#[test]
fn a_flipped_shape_still_takes_its_position_size_and_turn() {
    for flip in [Flip::Horizontal, Flip::Vertical] {
        let mut session = Session::new();
        let id = add(&mut session, wedge(), Some(RED));
        session.flip_selection(flip).unwrap();
        session.set_property(Property::X(50.0)).unwrap();
        session.set_property(Property::Y(70.0)).unwrap();
        session.set_property(Property::Width(200.0)).unwrap();
        session.set_property(Property::Height(30.0)).unwrap();
        let bounds = on_page(&session, id).bounding_box();
        for (a, b) in [
            (bounds.x0, 50.0),
            (bounds.x1, 250.0),
            (bounds.y0, 70.0),
            (bounds.y1, 100.0),
        ] {
            assert!(near(a, b, 1e-9), "{flip:?}: {bounds:?}");
        }
        for degrees in [30.0, -60.0, 90.0, 45.0] {
            session.set_property(Property::Rotation(degrees)).unwrap();
            let p = session.properties().unwrap().unwrap();
            assert!(
                near(
                    p.rotation.rem_euclid(180.0),
                    degrees.rem_euclid(180.0),
                    1e-6
                ),
                "{} for {degrees}",
                p.rotation
            );
        }
    }
}

#[test]
fn several_flip_about_their_shared_middle_as_one_step() {
    let mut session = Session::new();
    let a = add(&mut session, Rect::new(0.0, 0.0, 10.0, 10.0), Some(RED));
    let b = add(&mut session, Rect::new(80.0, 40.0, 100.0, 50.0), Some(BLUE));
    select(&mut session, &[a, b]);
    session.flip_selection(Flip::Vertical).unwrap();
    assert_eq!(
        on_page(&session, a).bounding_box(),
        Rect::new(0.0, 40.0, 10.0, 50.0)
    );
    assert_eq!(
        on_page(&session, b).bounding_box(),
        Rect::new(80.0, 0.0, 100.0, 10.0)
    );
    session.undo().unwrap();
    assert_eq!(
        on_page(&session, b).bounding_box(),
        Rect::new(80.0, 40.0, 100.0, 50.0)
    );
    session.clear_selection().unwrap();
    assert!(!session.flip_selection(Flip::Vertical).unwrap());
}

// ---- Scissors ----------------------------------------------------------------

#[test]
fn scissors_open_a_closed_path_where_it_is_clicked() {
    let mut session = Session::new();
    let id = add(&mut session, Rect::new(0.0, 0.0, 100.0, 60.0), None);
    session.clear_selection().unwrap();
    session.set_tool(Tool::Scissors).unwrap();
    click(&mut session, 50.0, 1.0);
    assert_eq!(layers(&session), [id], "still one path");
    assert_eq!(session.selection().ids(), [id]);
    assert_eq!(session.tool(), Tool::Scissors, "stays in hand");
    let anchors = AnchorPath::from_bez(&vector(&session, id).path);
    let [line] = &anchors.subpaths[..] else {
        panic!("one line")
    };
    assert!(!line.closed && line.anchors.len() == 6, "{line:?}");
    assert!(near(line.anchors[0].point.x, 50.0, 1e-6));
    assert!((line.anchors[5].point - line.anchors[0].point).hypot() < 1e-3);
    assert!(vector(&session, id).primitive.is_none());

    // A second cut parts it.
    click(&mut session, 50.0, 60.0);
    assert_eq!(layers(&session).len(), 2);
    assert_eq!(session.selection().len(), 2);
    let halves: Vec<Rect> = layers(&session)
        .iter()
        .map(|&id| on_page(&session, id).bounding_box())
        .collect();
    assert!(near(halves[0].x0, 50.0, 1e-3) && near(halves[0].x1, 100.0, 1e-3));
    assert!(near(halves[1].x0, 0.0, 1e-3) && near(halves[1].x1, 50.0, 1e-3));
    session.undo().unwrap();
    session.undo().unwrap();
    assert_eq!(layers(&session), [id]);
    assert!(AnchorPath::from_bez(&vector(&session, id).path).subpaths[0].closed);
}

#[test]
fn scissors_keep_a_curve_and_cut_at_its_points_too() {
    let mut session = Session::new();
    let circle = Circle::new((100.0, 100.0), 50.0);
    let id = add(&mut session, circle, None);
    session.set_tool(Tool::Scissors).unwrap();
    click(&mut session, 150.0, 100.0);
    click(&mut session, 100.0 - 35.4, 100.0 - 35.4);
    let pieces = layers(&session);
    assert_eq!(pieces.len(), 2);
    let length: f64 = pieces
        .iter()
        .map(|&id| on_page(&session, id).perimeter(1e-6))
        .sum();
    assert!(near(length, circle.perimeter(1e-6), 0.1), "{length}");
    // An end of an open path has nothing to cut.
    select(&mut session, &[id]);
    let end = AnchorPath::from_bez(&on_page(&session, id)).subpaths[0].anchors[0].point;
    assert!(!session.cut_at(end, 1.0).unwrap());
    assert!(!session.cut_at(Point::new(500.0, 500.0), 5.0).unwrap());
}

#[test]
fn scissors_take_the_selected_outline_before_the_one_on_top() {
    let mut session = Session::new();
    let under = add(&mut session, Rect::new(0.0, 0.0, 50.0, 50.0), Some(RED));
    let over = add(&mut session, Rect::new(0.0, 0.0, 50.0, 50.0), Some(BLUE));
    select(&mut session, &[under]);
    assert!(session.cut_at(Point::new(25.0, 0.0), 3.0).unwrap());
    assert_eq!(
        vector(&session, over).path.elements().len(),
        5,
        "left alone"
    );
    assert_ne!(vector(&session, under).path.elements().len(), 5);
    // Inside a fill is not on an outline.
    assert!(!session.cut_at(Point::new(25.0, 25.0), 3.0).unwrap());
    // Locked, or a clipping mask's shape: out of reach.
    session.set_locked(&[over, under], true).unwrap();
    assert!(!session.cut_at(Point::new(0.0, 25.0), 3.0).unwrap());
}

#[test]
fn a_ring_cut_stays_one_layer() {
    let mut session = Session::new();
    let mut ring = Rect::new(0.0, 0.0, 100.0, 100.0).to_path(0.1);
    ring.extend(Rect::new(30.0, 30.0, 70.0, 70.0).to_path(0.1));
    let id = add(&mut session, ring, None);
    assert!(session.cut_at(Point::new(50.0, 0.0), 3.0).unwrap());
    assert_eq!(layers(&session), [id]);
    let anchors = AnchorPath::from_bez(&vector(&session, id).path);
    assert_eq!(
        anchors
            .subpaths
            .iter()
            .map(|s| s.closed)
            .collect::<Vec<_>>(),
        [false, true]
    );
}

#[test]
fn hovering_with_the_scissors_shows_what_a_click_cuts() {
    let mut session = Session::new();
    add(&mut session, Rect::new(0.0, 0.0, 100.0, 100.0), Some(RED));
    session.clear_selection().unwrap();
    session.set_tool(Tool::Scissors).unwrap();
    session.pointer_move(at(50.0, 50.0)).unwrap();
    assert!(
        session.overlay().unwrap().hover.is_none(),
        "inside the fill"
    );
    assert!(session.pointer_move(at(50.0, 2.0)).unwrap());
    assert!(session.overlay().unwrap().hover.is_some());
}

// ---- Join --------------------------------------------------------------------

#[test]
fn join_undoes_what_the_scissors_did() {
    let mut session = Session::new();
    let circle = Circle::new((100.0, 100.0), 50.0);
    let id = add(&mut session, circle, None);
    let whole = on_page(&session, id);
    session.cut_at(Point::new(150.0, 100.0), 3.0).unwrap();
    session.cut_at(Point::new(50.0, 100.0), 3.0).unwrap();
    assert_eq!(layers(&session).len(), 2);
    assert!(session.join_paths().unwrap(), "two into one");
    assert_eq!(layers(&session).len(), 1);
    assert!(session.join_paths().unwrap(), "and closed");
    let joined = layers(&session)[0];
    let path = on_page(&session, joined);
    let anchors = AnchorPath::from_bez(&path);
    assert!(anchors.subpaths.len() == 1 && anchors.subpaths[0].closed);
    assert_eq!(anchors.len(), 4, "no points left over");
    assert!(near(path.area().abs(), whole.area().abs(), 1e-3));
    assert!(!session.join_paths().unwrap(), "nothing open now");
    for _ in 0..4 {
        session.undo().unwrap();
    }
    assert_eq!(layers(&session), [id]);
}

#[test]
fn join_connects_the_nearest_ends_whichever_way_they_run() {
    let mut session = Session::new();
    let line = |a: (f64, f64), b: (f64, f64)| {
        let mut path = BezPath::new();
        path.move_to(a);
        path.line_to(b);
        path
    };
    let a = add(&mut session, line((0.0, 0.0), (10.0, 0.0)), None);
    let b = add(&mut session, line((50.0, 0.0), (20.0, 0.0)), None);
    let c = add(&mut session, line((60.0, 0.0), (90.0, 0.0)), None);
    select(&mut session, &[a, b, c]);
    assert!(session.join_paths().unwrap());
    assert_eq!(layers(&session), [c]);
    let anchors = AnchorPath::from_bez(&on_page(&session, c));
    let mut xs: Vec<f64> = anchors.subpaths[0]
        .anchors
        .iter()
        .map(|a| a.point.x)
        .collect();
    if xs[0] > 0.0 {
        xs.reverse();
    }
    assert_eq!(xs, [0.0, 10.0, 20.0, 50.0, 60.0, 90.0]);
    // Two points on a straight line enclose nothing.
    let lone = add(&mut session, line((0.0, 50.0), (10.0, 50.0)), None);
    select(&mut session, &[lone]);
    assert!(!session.join_paths().unwrap());
    let closed = add(&mut session, Rect::new(0.0, 0.0, 5.0, 5.0), Some(RED));
    select(&mut session, &[lone, closed]);
    assert!(!session.join_paths().unwrap(), "a closed path has no ends");
}

// ---- Outline stroke ------------------------------------------------------------

#[test]
fn a_line_becomes_the_shape_its_stroke_drew() {
    let mut session = Session::new();
    let mut path = BezPath::new();
    path.move_to((10.0, 50.0));
    path.line_to((110.0, 50.0));
    let id = add(&mut session, path, None);
    stroke(
        &mut session,
        id,
        Stroke {
            cap: LineCap::Square,
            ..Stroke::solid(BLUE, 10.0)
        },
    );
    assert!(session.outline_strokes().unwrap());
    let [made] = layers(&session)[..] else {
        panic!("one layer")
    };
    let shape = vector(&session, made);
    assert_eq!(shape.fill, Some(BLUE.into()));
    assert!(shape.stroke.is_none());
    let bounds = shape.path.bounding_box();
    assert!(
        near(bounds.x0, 5.0, 1e-6) && near(bounds.y1, 55.0, 1e-6),
        "{bounds:?}"
    );
    assert_eq!(session.selection().ids(), [made]);
    assert!(!session.outline_strokes().unwrap(), "no stroke left");
    session.undo().unwrap();
    assert_eq!(layers(&session), [id]);
}

#[test]
fn a_filled_shape_becomes_a_group_and_keeps_its_opacity_apart() {
    let mut session = Session::new();
    let id = add(&mut session, Rect::new(0.0, 0.0, 100.0, 100.0), Some(RED));
    stroke(&mut session, id, Stroke::solid(BLUE, 8.0));
    session.set_property(Property::Opacity(0.5)).unwrap();
    session.rename(id, "Box").unwrap();
    assert!(session.outline_strokes().unwrap());
    let [group] = layers(&session)[..] else {
        panic!("one layer")
    };
    let doc = session.document();
    let common = &doc.get(group).unwrap().common;
    assert_eq!((common.name.as_str(), common.opacity), ("Box", 1.0));
    let [fill, line] = doc.children_of(group).unwrap()[..] else {
        panic!("a fill and a stroke")
    };
    assert_eq!(doc.get(fill).unwrap().common.opacity, 0.5);
    assert_eq!(doc.get(line).unwrap().common.opacity, 0.5);
    let ring = &vector(&session, line).path;
    assert_eq!(ring.winding(Point::new(50.0, 50.0)), 0, "hollow");
    assert_ne!(ring.winding(Point::new(2.0, 50.0)), 0);
    assert_ne!(ring.winding(Point::new(-2.0, 50.0)), 0);
}

#[test]
fn dashes_become_separate_pieces() {
    let mut session = Session::new();
    let mut path = BezPath::new();
    path.move_to((0.0, 0.0));
    path.line_to((100.0, 0.0));
    let id = add(&mut session, path, None);
    stroke(
        &mut session,
        id,
        Stroke {
            dash: Some(Dash {
                length: 10.0,
                gap: 10.0,
            }),
            ..Stroke::solid(BLUE, 4.0)
        },
    );
    session.outline_strokes().unwrap();
    let made = vector(&session, layers(&session)[0]);
    assert_eq!(AnchorPath::from_bez(&made.path).subpaths.len(), 5);
    assert_eq!(made.path.winding(Point::new(15.0, 0.0)), 0, "a gap");
}

// ---- Offset Path -----------------------------------------------------------------

#[test]
fn offset_sets_a_path_outside_behind_and_inside_in_front() {
    let mut session = Session::new();
    let id = add(&mut session, Rect::new(20.0, 20.0, 80.0, 60.0), Some(RED));
    assert!(offset(&mut session, 10.0));
    let all = layers(&session);
    assert_eq!((all.len(), all[1]), (2, id), "behind the original");
    let bounds = on_page(&session, all[0]).bounding_box();
    assert!(
        near(bounds.x0, 10.0, 1e-3) && near(bounds.y1, 70.0, 1e-3),
        "{bounds:?}"
    );
    let area = on_page(&session, all[0]).area().abs();
    assert!(near(area, 80.0 * 60.0, 1.0), "sharp corners: {area}");
    assert_eq!(vector(&session, all[0]).fill, Some(RED.into()));
    assert_eq!(session.selection().ids(), [all[0]]);

    select(&mut session, &[id]);
    assert!(offset(&mut session, -10.0));
    let all = layers(&session);
    assert_eq!((all.len(), all[1]), (3, id), "in front of the original");
    let bounds = on_page(&session, all[2]).bounding_box();
    assert!(
        near(bounds.x0, 30.0, 1e-3) && near(bounds.y1, 50.0, 1e-3),
        "{bounds:?}"
    );

    select(&mut session, &[id]);
    assert!(!offset(&mut session, -25.0), "nothing that far in");
    session.undo().unwrap();
    session.undo().unwrap();
    assert_eq!(layers(&session), [id]);
}

#[test]
fn offset_is_measured_on_the_page_and_goes_round_open_lines() {
    let mut session = Session::new();
    let id = add(&mut session, Rect::new(0.0, 0.0, 10.0, 10.0), Some(RED));
    session.set_property(Property::Width(100.0)).unwrap();
    assert!(offset(&mut session, 5.0));
    let made = session.selection().ids()[0];
    let bounds = on_page(&session, made).bounding_box();
    assert!(
        near(bounds.width(), 110.0, 1e-3) && near(bounds.height(), 20.0, 1e-3),
        "{bounds:?}"
    );
    session.undo().unwrap();

    let mut line = BezPath::new();
    line.move_to((200.0, 100.0));
    line.line_to((300.0, 100.0));
    let line = add(&mut session, line, None);
    select(&mut session, &[line]);
    assert!(offset(&mut session, 5.0));
    let made = session.selection().ids()[0];
    assert!(near(on_page(&session, made).area().abs(), 1000.0, 0.1));
    assert!(layers(&session).contains(&id));
}

// ---- Knife -------------------------------------------------------------------------

#[test]
fn the_knife_parts_every_shape_it_crosses_when_none_is_selected() {
    let mut session = Session::new();
    let a = add(&mut session, Rect::new(0.0, 0.0, 100.0, 40.0), Some(RED));
    let b = add(&mut session, Rect::new(0.0, 60.0, 100.0, 100.0), Some(BLUE));
    let missed = add(&mut session, Rect::new(200.0, 0.0, 240.0, 40.0), Some(BLUE));
    session.clear_selection().unwrap();
    assert!(knife(
        &mut session,
        &[(30.0, -10.0), (31.0, 50.0), (30.0, 110.0)],
        Modifiers::default()
    ));
    let all = layers(&session);
    assert_eq!(all.len(), 5);
    assert_eq!(
        (all[0], all[2], all[4]),
        (a, b, missed),
        "pieces where they were"
    );
    assert_eq!(session.selection().len(), 4);
    let areas: f64 = all[..2]
        .iter()
        .map(|&id| on_page(&session, id).area().abs())
        .sum();
    assert!(near(areas, 4000.0, 0.5), "nothing lost: {areas}");
    assert_eq!(vector(&session, all[1]).fill, Some(RED.into()));
    session.undo().unwrap();
    assert_eq!(layers(&session), [a, b, missed], "one step");
}

#[test]
fn the_knife_cuts_only_the_selection_and_keeps_holes() {
    let mut session = Session::new();
    let mut ring = Rect::new(0.0, 0.0, 100.0, 100.0).to_path(0.1);
    ring.extend(Rect::new(10.0, 40.0, 30.0, 60.0).to_path(0.1));
    let mut node = Node::vector("Ring", ring, Some(RED));
    if let NodeKind::Vector(v) = &mut node.kind {
        v.fill_rule = FillRule::EvenOdd;
    }
    let ring = session.insert(node).unwrap();
    let other = add(&mut session, Rect::new(0.0, 0.0, 100.0, 100.0), Some(BLUE));
    select(&mut session, &[ring]);
    let straight = Modifiers {
        alt: true,
        ..Modifiers::default()
    };
    // Held straight, the wandering in between does not count.
    assert!(knife(
        &mut session,
        &[(50.0, -20.0), (90.0, 50.0), (50.0, 120.0)],
        straight
    ));
    let all = layers(&session);
    assert_eq!((all.len(), all[2]), (3, other), "the other is whole");
    let mut areas: Vec<f64> = all[..2]
        .iter()
        .map(|&id| on_page(&session, id).area().abs())
        .collect();
    areas.sort_by(f64::total_cmp);
    assert!(
        near(areas[0], 4600.0, 0.5) && near(areas[1], 5000.0, 0.5),
        "{areas:?}"
    );
    for &id in &all[..2] {
        let v = vector(&session, id);
        assert!(
            !v.fill_rule
                .fills(on_page(&session, id).winding(Point::new(20.0, 50.0))),
            "the hole"
        );
    }
}

#[test]
fn a_knife_stroke_that_stops_short_still_parts_the_shape() {
    let mut session = Session::new();
    let turned = add(&mut session, Circle::new((100.0, 100.0), 50.0), Some(RED));
    session.set_property(Property::Rotation(30.0)).unwrap();
    assert!(knife(
        &mut session,
        &[(70.0, 100.0), (130.0, 100.0)],
        Modifiers::default()
    ));
    let all = layers(&session);
    assert_eq!(all.len(), 2);
    for &id in &all {
        let area = on_page(&session, id).area().abs();
        assert!(
            near(area, 2500.0 * std::f64::consts::FRAC_PI_2, 1.0),
            "{area}"
        );
    }
    assert!(all.contains(&turned));
}

#[test]
fn a_looping_knife_cuts_out_what_it_circles() {
    let mut session = Session::new();
    add(&mut session, Rect::new(0.0, 0.0, 200.0, 200.0), Some(RED));
    let points: Vec<(f64, f64)> = std::iter::once((-20.0, 100.0))
        .chain((0..=36).map(|i| {
            let turn = std::f64::consts::PI + f64::from(i) * 10f64.to_radians();
            (100.0 + 40.0 * turn.cos(), 100.0 + 40.0 * turn.sin())
        }))
        .chain([(58.0, 80.0), (50.0, -20.0)])
        .collect();
    assert!(knife(&mut session, &points, Modifiers::default()));
    let mut areas: Vec<f64> = layers(&session)
        .iter()
        .map(|&id| on_page(&session, id).area().abs())
        .collect();
    let total: f64 = areas.iter().sum();
    assert!(
        near(total, 40_000.0, 5.0),
        "nothing lost or doubled: {areas:?}"
    );
    areas.sort_by(f64::total_cmp);
    assert!(areas.len() >= 3, "{areas:?}");
    assert!(
        areas
            .iter()
            .any(|&a| near(a, 1600.0 * std::f64::consts::PI, 250.0)),
        "{areas:?}"
    );
}

#[test]
fn the_knife_leaves_lines_locked_shapes_and_misses_alone() {
    let mut session = Session::new();
    let mut open = BezPath::new();
    open.move_to((0.0, 50.0));
    open.line_to((100.0, 50.0));
    add(&mut session, open, None);
    let locked = add(&mut session, Rect::new(0.0, 0.0, 100.0, 100.0), Some(RED));
    session.set_locked(&[locked], true).unwrap();
    session.clear_selection().unwrap();
    assert!(!knife(
        &mut session,
        &[(50.0, -10.0), (50.0, 110.0)],
        Modifiers::default()
    ));
    assert_eq!(layers(&session).len(), 2);
    // A click is not a cut, and Escape drops a stroke half drawn.
    click(&mut session, 20.0, 20.0);
    assert!(!session.knife_waiting());
    session.pointer_down(at(0.0, 0.0), None, RED).unwrap();
    session.pointer_move(at(90.0, 90.0)).unwrap();
    session.escape().unwrap();
    session.pointer_up().unwrap();
    assert!(!session.knife_waiting());
    assert_eq!(session.tool(), Tool::Knife, "still in hand");
}

#[test]
fn a_shape_cut_inside_a_turned_group_stays_in_place() {
    let mut session = Session::new();
    let a = add(&mut session, Rect::new(0.0, 0.0, 100.0, 100.0), Some(RED));
    let b = add(&mut session, Rect::new(200.0, 0.0, 220.0, 20.0), Some(BLUE));
    select(&mut session, &[a, b]);
    session.group_selection().unwrap();
    session.set_property(Property::Rotation(45.0)).unwrap();
    let whole = on_page(&session, a);
    let bounds = whole.bounding_box();
    let y = bounds.center().y;
    session.clear_selection().unwrap();
    assert!(knife(
        &mut session,
        &[(bounds.x0 - 5.0, y), (bounds.x1 + 1.0, y)],
        Modifiers::default()
    ));
    let group = layers(&session)[0];
    let inside = session.document().children_of(group).unwrap().to_vec();
    assert_eq!((inside.len(), inside[0], inside[2]), (3, a, b));
    let union = on_page(&session, inside[0])
        .bounding_box()
        .union(on_page(&session, inside[1]).bounding_box());
    assert!(near(union.y0, bounds.y0, 1e-3) && near(union.y1, bounds.y1, 1e-3));
    assert_ne!(
        Affine::IDENTITY,
        session.document().world_transform(a).unwrap()
    );
}
