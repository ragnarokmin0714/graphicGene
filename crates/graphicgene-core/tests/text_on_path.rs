//! Text on a path: put on one, laid out along it, released, undone, saved.

use graphicgene_core::color::LinearRgba;
use graphicgene_core::geom::BezPath;
use graphicgene_core::node::{Node, NodeId, NodeKind};
use graphicgene_core::session::Session;
use graphicgene_core::testing::TestFont;
use graphicgene_core::text::{TextAlign, TextNode, TextStyle};

fn session() -> Session {
    let mut session = Session::new();
    session
        .add_font(TestFont::new("Latin").glyphs("Hi ", 500).build())
        .unwrap();
    session
}

/// "HiHi" at 100 units: four glyphs, 50 apart.
fn add_text(session: &mut Session, align: TextAlign) -> NodeId {
    let style = TextStyle {
        family: "Latin".into(),
        size: 100.0,
        align,
        ..TextStyle::default()
    };
    session
        .insert(Node::text(
            "T",
            TextNode::new("HiHi", style, Some(LinearRgba::BLACK)),
        ))
        .unwrap()
}

fn add_line(session: &mut Session, from: (f64, f64), to: (f64, f64)) -> NodeId {
    let mut path = BezPath::new();
    path.move_to(from);
    path.line_to(to);
    session.insert(Node::vector("Line", path, None)).unwrap()
}

fn select(session: &mut Session, ids: &[NodeId]) {
    session.clear_selection().unwrap();
    for &id in ids {
        session.select_layer(id, true).unwrap();
    }
}

fn ink(session: &mut Session, id: NodeId) -> [f64; 4] {
    session.layout().unwrap();
    let NodeKind::Text(text) = &session.document().get(id).unwrap().kind else {
        panic!()
    };
    let b = text.layout.as_ref().unwrap().ink_bounds();
    [b.x0, b.y0, b.x1, b.y1].map(|v| (v * 1000.0).round() / 1000.0)
}

#[test]
fn text_runs_along_the_path_on_its_baseline_and_the_path_goes() {
    let mut session = session();
    let text = add_text(&mut session, TextAlign::Left);
    let line = add_line(&mut session, (100.0, 300.0), (600.0, 300.0));
    select(&mut session, &[text, line]);
    assert!(session.put_text_on_path().unwrap());
    assert!(
        !session.document().is_attached(line),
        "the path becomes the text's"
    );
    // Glyph boxes run from 5 to 45 units into each 50, 70 tall, standing
    // on the line from where it starts.
    assert_eq!(ink(&mut session, text), [105.0, 230.0, 295.0, 300.0]);
    session.undo().unwrap();
    assert!(
        session.document().is_attached(line),
        "one undo step brings it back"
    );
}

#[test]
fn down_a_vertical_path_the_glyphs_turn_with_it() {
    let mut session = session();
    let text = add_text(&mut session, TextAlign::Left);
    let line = add_line(&mut session, (300.0, 0.0), (300.0, 500.0));
    select(&mut session, &[line, text]);
    assert!(session.put_text_on_path().unwrap());
    let [x0, y0, x1, y1] = ink(&mut session, text);
    assert!(
        y1 - y0 > x1 - x0,
        "taller than wide: {:?}",
        [x0, y0, x1, y1]
    );
    // Turned a quarter clockwise, the glyphs stand to the right of the line.
    assert!(x0 >= 299.999 && x1 <= 370.001, "{:?}", [x0, y0, x1, y1]);
}

#[test]
fn alignment_slides_the_text_along_and_overflow_is_not_drawn() {
    let mut session = session();
    let text = add_text(&mut session, TextAlign::Right);
    let line = add_line(&mut session, (0.0, 100.0), (300.0, 100.0));
    select(&mut session, &[text, line]);
    session.put_text_on_path().unwrap();
    assert_eq!(
        ink(&mut session, text),
        [105.0, 30.0, 295.0, 100.0],
        "flush with its end"
    );

    let short = add_text(&mut session, TextAlign::Left);
    let stub = add_line(&mut session, (0.0, 400.0), (120.0, 400.0));
    select(&mut session, &[short, stub]);
    session.put_text_on_path().unwrap();
    let [x0, _, x1, _] = ink(&mut session, short);
    assert_eq!((x0, x1), (5.0, 95.0), "two of four fit");
}

#[test]
fn released_it_sets_straight_and_the_curve_is_saved() {
    let mut session = session();
    let text = add_text(&mut session, TextAlign::Left);
    let line = add_line(&mut session, (0.0, 0.0), (500.0, 500.0));
    select(&mut session, &[text, line]);
    session.put_text_on_path().unwrap();
    let saved = session.save().unwrap();
    assert!(saved.contains(r#""curve":"#), "{saved}");
    let mut back = Session::new();
    back.load(&saved).unwrap();
    let NodeKind::Text(t) = &back.document().get(text).unwrap().kind else {
        panic!()
    };
    assert!(t.curve.is_some());

    assert!(session.release_text_from_path().unwrap());
    let NodeKind::Text(t) = &session.document().get(text).unwrap().kind else {
        panic!()
    };
    assert!(t.curve.is_none());
}

#[test]
fn only_a_text_and_a_path() {
    let mut session = session();
    let a = add_line(&mut session, (0.0, 0.0), (1.0, 1.0));
    let b = add_line(&mut session, (0.0, 0.0), (2.0, 2.0));
    select(&mut session, &[a, b]);
    assert!(!session.put_text_on_path().unwrap());
}
