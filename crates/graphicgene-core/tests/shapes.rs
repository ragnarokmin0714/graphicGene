//! Shapes that stay what they are — rectangles with corner radii, polygons,
//! stars — the line tool, and the pencil.

use graphicgene_core::color::LinearRgba;
use graphicgene_core::geom::{PathEl, Point, Rect, Shape};
use graphicgene_core::gesture::Modifiers;
use graphicgene_core::node::{Node, NodeId, NodeKind, VectorNode};
use graphicgene_core::properties::{Property, Shared};
use graphicgene_core::session::{Pointer, Session, Tool};
use graphicgene_core::shape::Primitive;

fn at(x: f64, y: f64) -> Pointer {
    with(x, y, Modifiers::default())
}

fn with(x: f64, y: f64, modifiers: Modifiers) -> Pointer {
    Pointer {
        point: Point::new(x, y),
        modifiers,
        hit_tolerance: 4.0,
        pick_tolerance: 6.0,
    }
}

fn session() -> Session {
    let mut session = Session::new();
    session.set_snapping(false);
    session
}

fn draw(session: &mut Session, tool: Tool, from: (f64, f64), to: Pointer) -> NodeId {
    session.set_tool(tool).unwrap();
    session
        .pointer_down(at(from.0, from.1), None, LinearRgba::BLACK)
        .unwrap();
    session.pointer_move(to).unwrap();
    session.pointer_up().unwrap();
    session.selection().ids()[0]
}

fn vector(session: &Session, id: NodeId) -> VectorNode {
    match &session.document().get(id).unwrap().kind {
        NodeKind::Vector(v) => v.clone(),
        _ => panic!("not a shape"),
    }
}

fn corners(session: &Session) -> Option<[Shared<f64>; 4]> {
    session.properties().unwrap().and_then(|p| p.corners)
}

#[test]
fn polygons_and_stars_are_drawn_and_keep_their_recipe() {
    let mut session = session();
    let polygon = draw(&mut session, Tool::Polygon, (0.0, 0.0), at(100.0, 100.0));
    assert_eq!(session.tool(), Tool::Select, "handed back, as shapes are");
    let v = vector(&session, polygon);
    assert!(matches!(
        v.primitive.as_deref(),
        Some(Primitive::Polygon { sides: 6, .. })
    ));
    assert_eq!(v.path.elements().len(), 7);

    assert!(session.set_property(Property::Sides(3)).unwrap());
    assert_eq!(
        vector(&session, polygon).path.elements().len(),
        4,
        "a triangle"
    );
    session.undo().unwrap();
    assert_eq!(
        vector(&session, polygon).path.elements().len(),
        7,
        "one undo step"
    );

    let star = draw(&mut session, Tool::Star, (200.0, 0.0), at(300.0, 100.0));
    assert!(session.set_property(Property::StarPoints(8)).unwrap());
    assert!(session.set_property(Property::StarInner(0.3)).unwrap());
    assert!(matches!(
        vector(&session, star).primitive.as_deref().cloned(),
        Some(Primitive::Star { points: 8, inner, .. }) if (inner - 0.3).abs() < 1e-12
    ));
    let p = session.properties().unwrap().unwrap();
    assert_eq!(p.star_points, Some(Shared::Same(8)));
    assert_eq!(p.sides, None, "no polygon selected");
}

#[test]
fn a_line_is_stroked_and_shift_keeps_it_to_45_degrees() {
    let mut session = session();
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    let line = draw(
        &mut session,
        Tool::Line,
        (0.0, 0.0),
        with(100.0, 90.0, shift),
    );
    let v = vector(&session, line);
    assert!(
        v.fill.is_none() && v.stroke.is_some(),
        "a line has no inside"
    );
    let PathEl::LineTo(end) = v.path.elements()[1] else {
        panic!()
    };
    assert!((end.x - end.y).abs() < 1e-9, "on the diagonal: {end:?}");
}

#[test]
fn rectangles_round_their_corners_together_or_one_by_one() {
    let mut session = session();
    let rect = draw(&mut session, Tool::Rect, (0.0, 0.0), at(100.0, 60.0));
    assert_eq!(corners(&session), Some([Shared::Same(0.0); 4]));
    let square = vector(&session, rect).path;

    session
        .set_property(Property::CornerRadius {
            corner: None,
            radius: 10.0,
        })
        .unwrap();
    assert_eq!(corners(&session), Some([Shared::Same(10.0); 4]));
    assert_ne!(vector(&session, rect).path, square, "the path follows");
    let b = vector(&session, rect).path.bounding_box();
    assert!(
        b.x0.abs() < 1e-9 && b.y0.abs() < 1e-9 && b.x1 == 100.0 && b.y1 == 60.0,
        "the same box: {b:?}"
    );

    session
        .set_property(Property::CornerRadius {
            corner: Some(2),
            radius: 0.0,
        })
        .unwrap();
    let Some(Primitive::Rect { radii, .. }) = vector(&session, rect).primitive.as_deref().cloned()
    else {
        panic!()
    };
    assert_eq!(radii, [10.0, 10.0, 0.0, 10.0], "only the bottom-right");

    session.undo().unwrap();
    session.undo().unwrap();
    assert_eq!(vector(&session, rect).path, square, "each one undo step");
}

#[test]
fn a_rectangle_drawn_before_recipes_takes_a_radius_too() {
    let mut session = session();
    let old = session
        .insert(Node::vector(
            "old",
            Rect::new(0.0, 0.0, 50.0, 50.0).to_path(0.1),
            Some(LinearRgba::BLACK),
        ))
        .unwrap();
    session.select_layer(old, false).unwrap();
    assert_eq!(corners(&session), Some([Shared::Same(0.0); 4]));
    assert!(
        !session
            .set_property(Property::CornerRadius {
                corner: None,
                radius: 0.0
            })
            .unwrap(),
        "nothing to change"
    );
    session
        .set_property(Property::CornerRadius {
            corner: None,
            radius: 5.0,
        })
        .unwrap();
    assert!(matches!(
        vector(&session, old).primitive.as_deref().cloned(),
        Some(Primitive::Rect { .. })
    ));
}

#[test]
fn editing_the_points_makes_a_plain_path_and_undo_brings_the_recipe_back() {
    let mut session = session();
    let rect = draw(&mut session, Tool::Rect, (0.0, 0.0), at(100.0, 100.0));
    assert!(session.begin_path_edit().unwrap());
    session
        .path_press(Point::new(100.0, 100.0), 6.0, false)
        .unwrap();
    session
        .path_drag(Point::new(120.0, 130.0), Modifiers::default())
        .unwrap();
    session.path_release().unwrap();
    assert!(
        vector(&session, rect)
            .primitive
            .as_deref()
            .cloned()
            .is_none(),
        "no longer a rectangle"
    );
    session.finish_mode().unwrap();
    assert_eq!(corners(&session), None, "and no corner radius to offer");

    session.undo().unwrap();
    assert!(matches!(
        vector(&session, rect).primitive.as_deref().cloned(),
        Some(Primitive::Rect { .. })
    ));
}

#[test]
fn recipes_survive_saving_and_loading() {
    let mut session = session();
    let star = draw(&mut session, Tool::Star, (0.0, 0.0), at(100.0, 100.0));
    let text = session.save().unwrap();
    assert!(text.contains(r#""kind":"star""#), "{text}");
    let mut back = Session::new();
    back.load(&text).unwrap();
    assert_eq!(
        vector(&back, star).primitive.as_deref().cloned(),
        vector(&session, star).primitive.as_deref().cloned()
    );
}

#[test]
fn a_rounded_rectangle_exports_as_one() {
    let mut session = session();
    draw(&mut session, Tool::Rect, (0.0, 0.0), at(100.0, 60.0));
    session
        .set_property(Property::CornerRadius {
            corner: None,
            radius: 8.0,
        })
        .unwrap();
    let svg = session.export_svg().unwrap();
    assert!(
        svg.contains(r#"x="0" y="0" width="100" height="60" rx="8""#),
        "{svg}"
    );
}

#[test]
fn the_pencil_smooths_a_stroke_and_stays_in_hand() {
    let mut session = session();
    session.set_tool(Tool::Pencil).unwrap();
    session
        .pointer_down(at(0.0, 0.0), None, LinearRgba::BLACK)
        .unwrap();
    for i in 1..=90 {
        let a = (i as f64).to_radians() * 2.0;
        session
            .pointer_move(at(i as f64 * 2.0, 40.0 * a.sin()))
            .unwrap();
    }
    session.pointer_up().unwrap();
    assert_eq!(session.tool(), Tool::Pencil, "ready for the next stroke");
    let id = session.selection().ids()[0];
    let v = vector(&session, id);
    assert!(v.stroke.is_some() && v.fill.is_none());
    let curves = v
        .path
        .elements()
        .iter()
        .filter(|e| matches!(e, PathEl::CurveTo(..)))
        .count();
    assert!(
        (2..30).contains(&curves),
        "a few curves for 90 points: {curves}"
    );
    session.undo().unwrap();
    assert!(
        session
            .document()
            .children_of(session.document().root())
            .unwrap()
            .is_empty()
    );

    // A click draws nothing.
    session
        .pointer_down(at(10.0, 10.0), None, LinearRgba::BLACK)
        .unwrap();
    session.pointer_up().unwrap();
    assert!(
        session
            .document()
            .children_of(session.document().root())
            .unwrap()
            .is_empty()
    );
}
