//! Pathfinder: shapes united, cut, intersected and excluded — one undo
//! step, the result where the topmost was, curves kept.

use graphicgene_core::boolean::Combine;
use graphicgene_core::color::LinearRgba;
use graphicgene_core::geom::{Affine, BezPath, Circle, PathEl, Rect, Shape};
use graphicgene_core::node::{FillRule, Node, NodeId, NodeKind, VectorNode};
use graphicgene_core::session::Session;
use graphicgene_core::text::{TextNode, TextStyle};

/// Pathfinder's geometry, as the page runs it from its own module.
trait Combining {
    fn combine(&mut self, how: Combine) -> graphicgene_core::error::Result<bool>;
}

impl Combining for Session {
    fn combine(&mut self, how: Combine) -> graphicgene_core::error::Result<bool> {
        let name = match how {
            Combine::Unite => "unite",
            Combine::MinusFront => "minusFront",
            Combine::Intersect => "intersect",
            Combine::Exclude => "exclude",
        };
        self.combine_with(how, |shapes| {
            let shapes: Vec<graphicgene_pathfinder::Shape> = shapes
                .iter()
                .map(|s| graphicgene_pathfinder::Shape {
                    path: s.path.clone(),
                    even_odd: s.even_odd,
                })
                .collect();
            graphicgene_pathfinder::combine(
                &shapes,
                graphicgene_pathfinder::Combine::from_name(name)?,
            )
        })
    }
}

const RED: LinearRgba = LinearRgba::new(1.0, 0.0, 0.0, 1.0);
const BLUE: LinearRgba = LinearRgba::new(0.0, 0.0, 1.0, 1.0);

fn add(session: &mut Session, path: BezPath, fill: LinearRgba) -> NodeId {
    session
        .insert(Node::vector("Shape", path, Some(fill)))
        .unwrap()
}

fn select(session: &mut Session, ids: &[NodeId]) {
    session.clear_selection().unwrap();
    for &id in ids {
        session.select_layer(id, true).unwrap();
    }
}

fn vector(session: &Session, id: NodeId) -> VectorNode {
    match &session.document().get(id).unwrap().kind {
        NodeKind::Vector(v) => v.clone(),
        _ => panic!("not a shape"),
    }
}

fn layers(session: &Session) -> Vec<NodeId> {
    let doc = session.document();
    doc.children_of(doc.root()).unwrap().to_vec()
}

/// Two circles of radius 50, their centres 50 apart, and the area they
/// overlap in.
fn circles(session: &mut Session) -> (NodeId, NodeId, f64, f64) {
    let a = add(
        session,
        Circle::new((100.0, 100.0), 50.0).to_path(0.01),
        RED,
    );
    let b = add(
        session,
        Circle::new((150.0, 100.0), 50.0).to_path(0.01),
        BLUE,
    );
    let (r, d) = (50.0f64, 50.0f64);
    let lens = 2.0 * r * r * (d / (2.0 * r)).acos() - d / 2.0 * (4.0 * r * r - d * d).sqrt();
    (a, b, std::f64::consts::PI * r * r, lens)
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() / b < 1e-3
}

#[test]
fn each_way_of_combining_covers_what_it_should() {
    for (how, colour) in [
        (Combine::Unite, BLUE),
        (Combine::Intersect, BLUE),
        (Combine::MinusFront, RED),
        (Combine::Exclude, BLUE),
    ] {
        let mut session = Session::new();
        let (a, b, circle, lens) = circles(&mut session);
        let want = match how {
            Combine::Unite => 2.0 * circle - lens,
            Combine::Intersect => lens,
            Combine::MinusFront => circle - lens,
            Combine::Exclude => 2.0 * (circle - lens),
        };
        select(&mut session, &[a, b]);
        assert!(session.combine(how).unwrap(), "{how:?}");
        let ids = layers(&session);
        assert_eq!(ids.len(), 1, "{how:?}: one shape in place of two");
        assert_eq!(session.selection().ids(), ids, "and it is selected");
        let v = vector(&session, ids[0]);
        // Each contour's area, holes negative: Exclude has two lunes.
        let area: f64 = v.path.area().abs();
        assert!(close(area, want), "{how:?}: {area} against {want}");
        assert_eq!(
            v.fill,
            Some(graphicgene_core::paint::Paint::Solid(colour)),
            "{how:?}: whose look"
        );
        let curves = v
            .path
            .elements()
            .iter()
            .filter(|e| matches!(e, PathEl::CurveTo(..)))
            .count();
        assert!(
            curves > 0 && v.path.elements().len() < 40,
            "{how:?}: curves kept, few of them"
        );
        session.undo().unwrap();
        assert_eq!(layers(&session), [a, b], "{how:?}: one undo step");
    }
}

#[test]
fn a_hole_cut_out_stays_a_hole() {
    let mut session = Session::new();
    let square = add(
        &mut session,
        Rect::new(0.0, 0.0, 200.0, 200.0).to_path(0.1),
        RED,
    );
    let dot = add(
        &mut session,
        Circle::new((100.0, 100.0), 30.0).to_path(0.01),
        BLUE,
    );
    select(&mut session, &[square, dot]);
    assert!(session.combine(Combine::MinusFront).unwrap());
    let id = layers(&session)[0];
    let doc = session.document();
    let hit = |x, y| graphicgene_core::hit::hit_test(doc, (x, y).into(), 0.0).unwrap();
    assert_eq!(hit(10.0, 10.0), Some(id));
    assert_eq!(hit(100.0, 100.0), None, "the middle is gone");
    assert!(close(
        vector(&session, id).path.area().abs(),
        40000.0 - std::f64::consts::PI * 900.0
    ));
}

#[test]
fn shapes_combine_on_the_page_whatever_their_transforms() {
    let mut session = Session::new();
    let a = add(
        &mut session,
        Rect::new(0.0, 0.0, 10.0, 10.0).to_path(0.1),
        RED,
    );
    let mut moved = Node::vector(
        "B",
        Rect::new(0.0, 0.0, 10.0, 10.0).to_path(0.1),
        Some(BLUE),
    );
    moved.common.transform = Affine::translate((5.0, 0.0));
    let b = session.insert(moved).unwrap();
    select(&mut session, &[a, b]);
    session.combine(Combine::Unite).unwrap();
    let id = layers(&session)[0];
    let bounds = session.document().world_bounds(id).unwrap();
    assert_eq!([bounds.x0, bounds.x1], [0.0, 15.0]);
    assert!(close(vector(&session, id).path.area().abs(), 150.0));
}

#[test]
fn an_even_odd_ring_keeps_its_hole_when_united() {
    let mut session = Session::new();
    let mut ring = BezPath::new();
    ring.extend(Rect::new(0.0, 0.0, 100.0, 100.0).to_path(0.1));
    ring.extend(Rect::new(25.0, 25.0, 75.0, 75.0).to_path(0.1));
    let mut node = Node::vector("Ring", ring, Some(RED));
    if let NodeKind::Vector(v) = &mut node.kind {
        v.fill_rule = FillRule::EvenOdd;
    }
    let ring = session.insert(node).unwrap();
    let side = add(
        &mut session,
        Rect::new(90.0, 0.0, 150.0, 100.0).to_path(0.1),
        BLUE,
    );
    select(&mut session, &[ring, side]);
    session.combine(Combine::Unite).unwrap();
    let id = layers(&session)[0];
    let doc = session.document();
    assert_eq!(
        graphicgene_core::hit::hit_test(doc, (50.0, 50.0).into(), 0.0).unwrap(),
        None
    );
    assert_eq!(
        graphicgene_core::hit::hit_test(doc, (120.0, 50.0).into(), 0.0).unwrap(),
        Some(id)
    );
}

#[test]
fn nothing_to_combine_changes_nothing() {
    let mut session = Session::new();
    let a = add(
        &mut session,
        Rect::new(0.0, 0.0, 10.0, 10.0).to_path(0.1),
        RED,
    );
    select(&mut session, &[a]);
    assert!(!session.combine(Combine::Unite).unwrap(), "one shape alone");
    let b = add(
        &mut session,
        Rect::new(50.0, 50.0, 60.0, 60.0).to_path(0.1),
        BLUE,
    );
    select(&mut session, &[a, b]);
    assert!(
        !session.combine(Combine::Intersect).unwrap(),
        "apart: nothing left"
    );
    assert_eq!(layers(&session), [a, b]);
    let text = session
        .insert(Node::text(
            "T",
            TextNode::new("Hi", TextStyle::default(), Some(RED)),
        ))
        .unwrap();
    select(&mut session, &[a, text]);
    assert!(
        !session.combine(Combine::Unite).unwrap(),
        "text does not take part"
    );
}
