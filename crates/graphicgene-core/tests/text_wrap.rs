//! Text boxes of a fixed width: lines broken to fit — at spaces, between
//! CJK characters, mid-word when a word is wider than the box — drawn with
//! the text tool, set from the panel, saved.

use graphicgene_core::color::LinearRgba;
use graphicgene_core::fonts::Fonts;
use graphicgene_core::geom::Point;
use graphicgene_core::gesture::Modifiers;
use graphicgene_core::node::{NodeId, NodeKind};
use graphicgene_core::properties::{Property, Shared};
use graphicgene_core::session::{Pointer, Session, Tool};
use graphicgene_core::testing::TestFont;
use graphicgene_core::text::{TextAlign, TextNode, TextStyle, layout_text};

/// Every glyph 500 units wide; at size 100, 50 a glyph.
fn fonts() -> Fonts {
    let mut fonts = Fonts::default();
    fonts
        .add(
            TestFont::new("Latin")
                .glyphs("abcdefgh 中文字，", 500)
                .build(),
        )
        .unwrap();
    fonts
}

fn text(content: &str, width: f64, align: TextAlign) -> TextNode {
    let style = TextStyle {
        family: "Latin".into(),
        size: 100.0,
        line_height: 1.0,
        align,
        ..TextStyle::default()
    };
    let mut t = TextNode::new(content, style, Some(LinearRgba::BLACK));
    t.width = Some(width);
    t
}

/// The lines' ink boxes, as (left, right), top to bottom.
fn lines(fonts: &Fonts, t: &TextNode) -> Vec<(f64, f64)> {
    let laid = layout_text(fonts, t);
    let path = &laid.path;
    let mut out: Vec<(f64, f64, f64)> = Vec::new();
    // Group glyph boxes by the line their top lands on (100 units apart).
    let mut current: Vec<Point> = Vec::new();
    for el in path.elements() {
        match el {
            graphicgene_core::geom::PathEl::MoveTo(p) => current = vec![*p],
            graphicgene_core::geom::PathEl::LineTo(p) => current.push(*p),
            graphicgene_core::geom::PathEl::ClosePath => {
                let x0 = current.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
                let x1 = current
                    .iter()
                    .map(|p| p.x)
                    .fold(f64::NEG_INFINITY, f64::max);
                let y = current.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
                let row = (y / 100.0).floor();
                match out.iter_mut().find(|(r, _, _)| *r == row) {
                    Some(line) => {
                        line.1 = line.1.min(x0);
                        line.2 = line.2.max(x1);
                    }
                    None => out.push((row, x0, x1)),
                }
            }
            _ => {}
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.into_iter()
        .map(|(_, a, b)| (a.round(), b.round()))
        .collect()
}

#[test]
fn words_wrap_at_spaces_and_the_box_keeps_its_width() {
    let fonts = fonts();
    // "abc def gh": three words, 150 + 50 + 150 + 50 + 100 wide.
    let t = text("abc def gh", 380.0, TextAlign::Left);
    // The space after "def" hangs past the width. The test font draws it
    // as a box, which shows; a real font's space has no ink.
    assert_eq!(
        lines(&fonts, &t),
        [(5.0, 395.0), (5.0, 95.0)],
        "two words, then one"
    );
    let laid = layout_text(&fonts, &t);
    assert_eq!(laid.bounds.width(), 380.0, "the box, not the longest line");
    assert_eq!(laid.bounds.height(), 200.0);
}

#[test]
fn a_word_wider_than_the_box_breaks_inside_it() {
    let fonts = fonts();
    let t = text("abcdefgh", 200.0, TextAlign::Left);
    assert_eq!(
        lines(&fonts, &t),
        [(5.0, 195.0), (5.0, 195.0)],
        "four letters a line"
    );
}

#[test]
fn chinese_breaks_between_characters_but_not_before_a_comma() {
    let fonts = fonts();
    // Glyphs 50 wide; the box holds three. 中文字 would fill the first
    // line, but the comma may not start the next, so 字 goes down with it.
    let t = text("中文字，中文", 150.0, TextAlign::Left);
    assert_eq!(lines(&fonts, &t), [(5.0, 95.0), (5.0, 145.0), (5.0, 45.0)]);
}

#[test]
fn alignment_works_within_the_box() {
    let fonts = fonts();
    let t = text("ab", 300.0, TextAlign::Right);
    assert_eq!(lines(&fonts, &t), [(205.0, 295.0)]);
    let t = text("ab", 300.0, TextAlign::Center);
    assert_eq!(lines(&fonts, &t), [(105.0, 195.0)]);
}

fn at(x: f64, y: f64) -> Pointer {
    Pointer {
        point: Point::new(x, y),
        modifiers: Modifiers::default(),
        hit_tolerance: 4.0,
        pick_tolerance: 6.0,
    }
}

fn typed(session: &mut Session, from: (f64, f64), to: (f64, f64)) -> NodeId {
    session.set_tool(Tool::Text).unwrap();
    session
        .pointer_down(at(from.0, from.1), None, LinearRgba::BLACK)
        .unwrap();
    session.pointer_move(at(to.0, to.1)).unwrap();
    session.pointer_up().unwrap();
    session.preview_text("abc def").unwrap();
    session.commit_text().unwrap().unwrap()
}

fn width_of(session: &Session, id: NodeId) -> Option<f64> {
    match &session.document().get(id).unwrap().kind {
        NodeKind::Text(t) => t.width,
        _ => panic!(),
    }
}

#[test]
fn the_text_tool_draws_a_box_when_dragged_and_grows_when_clicked() {
    let mut session = Session::new();
    let boxed = typed(&mut session, (300.0, 100.0), (100.0, 160.0));
    assert_eq!(width_of(&session, boxed), Some(200.0), "as wide as dragged");
    let corner = session
        .document()
        .world_transform(boxed)
        .unwrap()
        .translation();
    assert_eq!(
        (corner.x, corner.y),
        (100.0, 100.0),
        "from the corner nearest the origin"
    );

    let grows = typed(&mut session, (100.0, 400.0), (102.0, 401.0));
    assert_eq!(
        width_of(&session, grows),
        None,
        "a click: a text that grows"
    );
}

#[test]
fn the_panel_fixes_and_frees_the_width() {
    let mut session = Session::new();
    session
        .add_font(TestFont::new("Latin").glyphs("abc def", 500).build())
        .unwrap();
    let id = typed(&mut session, (0.0, 0.0), (1.0, 1.0));
    session.layout().unwrap();
    session.select_layer(id, false).unwrap();
    assert!(session.set_property(Property::FixedWidth(true)).unwrap());
    // "abc def" at the text tool's 24 units: 7 glyphs of 12.
    assert_eq!(
        width_of(&session, id),
        Some(84.0),
        "fixed at the width it had"
    );
    session
        .set_property(Property::TextWidth(Some(40.0)))
        .unwrap();
    let p = session.properties().unwrap().unwrap();
    assert_eq!(p.text.unwrap().width, Shared::Same(Some(40.0)));
    let saved = session.save().unwrap();
    assert!(saved.contains(r#""width":40.0"#), "{saved}");
    session.undo().unwrap();
    session.undo().unwrap();
    assert_eq!(width_of(&session, id), None, "each one undo step");
}
