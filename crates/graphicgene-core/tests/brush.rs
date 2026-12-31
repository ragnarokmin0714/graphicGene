//! Strokes drawn with a brush: the shape a nib passes over.

use graphicgene_core::color::LinearRgba;
use graphicgene_core::geom::{BezPath, Circle, Point, Rect, Shape};
use graphicgene_core::gesture::Modifiers;
use graphicgene_core::node::{Brush, Node, NodeKind, Stroke};
use graphicgene_core::properties::{Property, Shared};
use graphicgene_core::session::{Pointer, Session, Tool};
use graphicgene_core::stroke::brushed;

const BLACK: LinearRgba = LinearRgba::BLACK;
const ROUND: Brush = Brush {
    roundness: 1.0,
    angle: 0.0,
    start: 1.0,
    end: 1.0,
};
const FLAT: Brush = Brush {
    roundness: 0.1,
    ..ROUND
};

fn line(points: &[(f64, f64)]) -> BezPath {
    let mut path = BezPath::new();
    path.move_to(points[0]);
    for &p in &points[1..] {
        path.line_to(p);
    }
    path
}

/// How much of the plane a path covers, counted on a fine grid: overlaps
/// once, as a non-zero fill does.
fn covered(path: &BezPath, step: f64) -> f64 {
    let b = path.bounding_box();
    let mut count = 0;
    let mut y = b.y0 + step / 2.0;
    while y < b.y1 {
        let mut x = b.x0 + step / 2.0;
        while x < b.x1 {
            count += i32::from(path.winding(Point::new(x, y)) != 0);
            x += step;
        }
        y += step;
    }
    f64::from(count) * step * step
}

fn near(a: f64, b: f64, slack: f64) -> bool {
    (a - b).abs() <= slack
}

#[test]
fn a_round_nib_covers_what_a_round_stroke_does() {
    let path = line(&[(0.0, 0.0), (60.0, 0.0), (60.0, 40.0)]);
    let ours = brushed(&path, 10.0, &ROUND, 0.01);
    let style = kurbo::Stroke::new(10.0)
        .with_caps(kurbo::Cap::Round)
        .with_join(kurbo::Join::Round);
    let theirs = kurbo::stroke(path, &style, &kurbo::StrokeOpts::default(), 0.01);
    for i in 0..40 {
        for j in 0..30 {
            let p = Point::new(-7.3 + f64::from(i) * 2.0, -7.1 + f64::from(j) * 2.0);
            assert_eq!(ours.winding(p) != 0, theirs.winding(p) != 0, "at {p:?}");
        }
    }
}

#[test]
fn a_flat_nib_is_thin_along_itself_and_broad_across() {
    let across = brushed(&line(&[(0.0, 0.0), (0.0, 100.0)]), 10.0, &FLAT, 0.01).bounding_box();
    let along = brushed(&line(&[(0.0, 0.0), (100.0, 0.0)]), 10.0, &FLAT, 0.01).bounding_box();
    assert!(near(across.width(), 10.0, 0.01), "{across:?}");
    assert!(near(along.height(), 1.0, 0.01), "{along:?}");
    // Turned up to the right, a line that way is thin, the other broad.
    let pen = Brush {
        angle: 45.0,
        ..FLAT
    };
    let rising = brushed(&line(&[(0.0, 100.0), (100.0, 0.0)]), 10.0, &pen, 0.01);
    let falling = brushed(&line(&[(0.0, 0.0), (100.0, 100.0)]), 10.0, &pen, 0.01);
    assert_eq!(rising.winding(Point::new(52.0, 52.0)), 0);
    assert_ne!(falling.winding(Point::new(52.0, 48.0)), 0);
    assert_ne!(rising.winding(Point::new(50.3, 50.3)), 0);
}

#[test]
fn a_taper_comes_to_a_point_and_is_full_in_the_middle() {
    let path = line(&[(0.0, 0.0), (100.0, 0.0)]);
    let shape = brushed(&path, 10.0, &Brush::TAPERED, 0.01);
    let half_at = |x: f64| {
        (0..600)
            .map(|i| f64::from(i) * 0.01)
            .take_while(|&y| shape.winding(Point::new(x, y)) != 0)
            .last()
            .unwrap_or(0.0)
    };
    assert!(near(half_at(50.0), 5.0, 0.03), "{}", half_at(50.0));
    assert!(
        near(half_at(25.0), 5.0 * 0.5f64.sqrt(), 0.05),
        "{}",
        half_at(25.0)
    );
    assert!(half_at(0.5) < 0.2);
    let one_way = Brush {
        start: 1.0,
        ..Brush::TAPERED
    };
    let shape = brushed(&path, 10.0, &one_way, 0.01);
    assert_ne!(shape.winding(Point::new(2.0, 4.5)), 0, "full at the start");
    assert_eq!(shape.winding(Point::new(98.0, 1.0)), 0, "thin at the end");
}

#[test]
fn a_closed_smooth_path_has_no_ends_and_a_hole() {
    let ring = brushed(
        &Circle::new((50.0, 50.0), 40.0).to_path(1e-4),
        10.0,
        &ROUND,
        0.005,
    );
    let area = covered(&ring, 0.25);
    let expected = std::f64::consts::PI * (45.0f64.powi(2) - 35.0f64.powi(2));
    assert!(
        near(area, expected, expected * 0.005),
        "{area} for {expected}"
    );
    assert_eq!(ring.winding(Point::new(50.0, 50.0)), 0);
    assert!(
        ring.elements().len() < 80,
        "few pieces: {}",
        ring.elements().len()
    );
}

#[test]
fn every_piece_winds_the_same_way_whichever_way_the_path_runs() {
    let mut curl = BezPath::new();
    curl.move_to((0.0, 0.0));
    curl.curve_to((120.0, 0.0), (-40.0, 80.0), (60.0, 80.0));
    curl.line_to((60.0, 10.0));
    for path in [curl.clone(), curl.reverse_subpaths()] {
        for brush in [ROUND, FLAT, Brush::CALLIGRAPHIC, Brush::TAPERED] {
            let shape = brushed(&path, 12.0, &brush, 0.01);
            // Anywhere on the path is under the nib.
            for segment in path.segments() {
                for i in 1..20 {
                    let p = kurbo::ParamCurve::eval(&segment, f64::from(i) / 20.0);
                    assert_ne!(shape.winding(p), 0, "{brush:?} at {p:?}");
                }
            }
            assert!(
                shape
                    .elements()
                    .iter()
                    .all(|el| el.end_point().is_none_or(|p| p.is_finite()))
            );
        }
    }
}

#[test]
fn paths_with_nothing_to_draw_make_nothing() {
    let dot = line(&[(5.0, 5.0), (5.0, 5.0)]);
    for (path, width) in [
        (BezPath::new(), 10.0),
        (dot, 10.0),
        (line(&[(0.0, 0.0), (9.0, 0.0)]), 0.0),
        (line(&[(0.0, 0.0), (9.0, 0.0)]), f64::NAN),
    ] {
        assert!(brushed(&path, width, &ROUND, 0.01).elements().is_empty());
    }
    // Handles that sit on their anchors leave no slope there.
    let mut path = BezPath::new();
    path.move_to((0.0, 0.0));
    path.curve_to((0.0, 0.0), (50.0, 0.0), (50.0, 0.0));
    let area = covered(&brushed(&path, 4.0, &FLAT, 0.01), 0.05);
    assert!(
        near(area, 50.0 * 0.4 + std::f64::consts::PI * 2.0 * 0.2, 0.4),
        "{area}"
    );
}

#[test]
fn the_brush_tool_draws_with_the_last_brush_and_stays_in_hand() {
    let at = |x: f64, y: f64| Pointer {
        point: Point::new(x, y),
        modifiers: Modifiers::default(),
        hit_tolerance: 4.0,
        pick_tolerance: 4.0,
    };
    let mut session = Session::new();
    session.set_tool(Tool::Brush).unwrap();
    let draw = |session: &mut Session, y: f64| {
        session.pointer_down(at(10.0, y), None, BLACK).unwrap();
        for i in 1..=10 {
            session
                .pointer_move(at(10.0 + f64::from(i) * 10.0, y + f64::from(i % 3) * 6.0))
                .unwrap();
        }
        session.pointer_up().unwrap();
        session.selection().ids()[0]
    };
    let first = draw(&mut session, 20.0);
    let brush = |session: &Session, id| match &session.document().get(id).unwrap().kind {
        NodeKind::Vector(v) => v.stroke.unwrap().brush,
        _ => None,
    };
    assert_eq!(brush(&session, first), Some(Brush::CALLIGRAPHIC));
    assert_eq!(session.tool(), Tool::Brush);
    session
        .set_property(Property::StrokeBrush(Some(Brush::TAPERED)))
        .unwrap();
    assert_eq!(
        session.properties().unwrap().unwrap().stroke_brush,
        Some(Shared::Same(Some(Brush::TAPERED)))
    );
    let second = draw(&mut session, 80.0);
    assert_eq!(brush(&session, second), Some(Brush::TAPERED));
    session.set_property(Property::StrokeBrush(None)).unwrap();
    assert_eq!(brush(&session, second), None);
    assert!(session.undo().unwrap());
    assert_eq!(brush(&session, second), Some(Brush::TAPERED));
}

#[test]
fn a_brushed_stroke_is_saved_exported_and_outlined() {
    let mut session = Session::new();
    let mut node = Node::vector(
        "Box",
        Rect::new(20.0, 20.0, 80.0, 60.0).to_path(0.1),
        Some(BLACK),
    );
    if let NodeKind::Vector(v) = &mut node.kind {
        v.stroke = Some(Stroke {
            brush: Some(Brush::CALLIGRAPHIC),
            ..Stroke::solid(LinearRgba::new(1.0, 0.0, 0.0, 1.0), 8.0)
        });
    }
    let id = session.insert(node).unwrap();
    let svg = session.export_svg().unwrap();
    assert!(!svg.contains("stroke="), "drawn as a shape: {svg}");
    assert!(svg.contains(r##"fill="#ff0000""##), "{svg}");
    assert!(session.export_pdf().is_ok());

    let json = session.save().unwrap();
    assert!(json.contains("\"brush\""));
    let mut again = Session::new();
    again.load(&json).unwrap();
    assert_eq!(again.save().unwrap(), json);

    session.select_layer(id, false).unwrap();
    assert!(session.outline_strokes().unwrap());
    let group = session.selection().ids()[0];
    let doc = session.document();
    let line = doc.children_of(group).unwrap()[1];
    let NodeKind::Vector(v) = &doc.get(line).unwrap().kind else {
        panic!("a shape")
    };
    assert!(v.stroke.is_none());
    assert_ne!(v.path.winding(Point::new(50.0, 20.0)), 0);
}
