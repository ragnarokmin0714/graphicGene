//! Mixed styles in one text: spans of another size, weight or colour —
//! kept as the text is typed, set from the panel on what is selected, laid
//! out, saved and exported.

use graphicgene_core::color::LinearRgba;
use graphicgene_core::geom::{Point, Shape};
use graphicgene_core::node::{Node, NodeId, NodeKind};
use graphicgene_core::paint::Paint;
use graphicgene_core::properties::{Property, Shared};
use graphicgene_core::session::Session;
use graphicgene_core::testing::TestFont;
use graphicgene_core::text::{BOLD, SpanChange, TextNode, TextStyle};

const RED: LinearRgba = LinearRgba::new(1.0, 0.0, 0.0, 1.0);

fn text(content: &str) -> TextNode {
    let style = TextStyle {
        family: "Latin".into(),
        size: 100.0,
        ..TextStyle::default()
    };
    TextNode::new(content, style, Some(LinearRgba::BLACK))
}

fn spans(t: &TextNode) -> Vec<(usize, usize)> {
    t.spans.iter().map(|s| (s.start, s.end)).collect()
}

#[test]
fn typing_carries_the_spans_along() {
    let mut t = text("Hello world");
    t.restyle(6, 11, &SpanChange::Weight(BOLD));
    assert_eq!(spans(&t), [(6, 11)]);
    t.retext("Hello brave world");
    assert_eq!(spans(&t), [(12, 17)], "typed before it: moved along");
    t.retext("Hello brave worlds");
    assert_eq!(spans(&t), [(12, 18)], "typed at its end: takes its style");
    t.retext("Hello brave ds");
    assert_eq!(spans(&t), [(12, 14)], "deleted inside it: shrinks");
    t.retext("Hello");
    assert!(t.spans.is_empty(), "deleted whole: gone");
}

#[test]
fn typing_over_characters_takes_the_first_ones_style() {
    let mut t = text("big small");
    t.restyle(0, 3, &SpanChange::Size(200.0));
    t.retext("huge small");
    assert_eq!(spans(&t), [(0, 4)], "at the start, before other text");
    t.retext("huge tiny");
    assert_eq!(spans(&t), [(0, 4)], "and beside it");
}

#[test]
fn neighbouring_spans_that_agree_are_one() {
    let mut t = text("abcdef");
    t.restyle(0, 2, &SpanChange::Size(50.0));
    t.restyle(2, 4, &SpanChange::Size(50.0));
    assert_eq!(spans(&t), [(0, 4)]);
    t.restyle(1, 3, &SpanChange::Weight(BOLD));
    assert_eq!(spans(&t), [(0, 1), (1, 3), (3, 4)]);
    t.clear_overrides(&SpanChange::Weight(0));
    assert_eq!(
        spans(&t),
        [(0, 4)],
        "and merge again when the difference goes"
    );
}

fn session() -> Session {
    let mut session = Session::new();
    session
        .add_font(TestFont::new("Latin").glyphs("Hiabc ", 600).build())
        .unwrap();
    session
}

fn editing(session: &mut Session, content: &str) -> NodeId {
    let id = session.begin_text(Point::ZERO, LinearRgba::BLACK).unwrap();
    session.preview_text(content).unwrap();
    session.commit_text().unwrap();
    assert!(session.edit_text(id).unwrap());
    id
}

fn node_text(session: &Session, id: NodeId) -> TextNode {
    match &session.document().get(id).unwrap().kind {
        NodeKind::Text(t) => t.clone(),
        _ => panic!(),
    }
}

#[test]
fn the_panel_styles_the_selected_characters_while_typing() {
    let mut session = session();
    let id = editing(&mut session, "abc abc");
    session.set_text_selection(4, 7);
    session.set_property(Property::FontSize(48.0)).unwrap();
    session.set_property(Property::Fill(Some(RED))).unwrap();
    let p = session.properties().unwrap().unwrap();
    assert_eq!(
        p.text.unwrap().size,
        Shared::Same(48.0),
        "the selection's size"
    );
    assert_eq!(p.fill, Some(Shared::Same(Some(Paint::Solid(RED)))));
    session.commit_text().unwrap();

    let t = node_text(&session, id);
    assert_eq!(spans(&t), [(4, 7)]);
    let p = session.properties().unwrap().unwrap();
    assert_eq!(
        p.text.unwrap().size,
        Shared::Mixed,
        "the whole text: two sizes"
    );
    session.undo().unwrap();
    assert!(
        node_text(&session, id).spans.is_empty(),
        "one undo step with the typing"
    );
}

#[test]
fn a_size_for_the_whole_text_overrides_its_spans() {
    let mut session = session();
    let id = editing(&mut session, "abc");
    session.set_text_selection(0, 1);
    session.set_property(Property::FontSize(10.0)).unwrap();
    session.commit_text().unwrap();
    session.set_property(Property::FontSize(30.0)).unwrap();
    let t = node_text(&session, id);
    assert_eq!(t.style.size, 30.0);
    assert!(t.spans.is_empty());
    session.undo().unwrap();
    assert_eq!(
        spans(&node_text(&session, id)),
        [(0, 1)],
        "and undo brings them back"
    );
}

#[test]
fn a_bigger_span_makes_its_line_taller_and_coloured_glyphs_draw_apart() {
    let mut session = session();
    let mut t = text("ab\nab");
    t.restyle(0, 1, &SpanChange::Size(200.0));
    t.restyle(4, 5, &SpanChange::Fill(Paint::Solid(RED)));
    session.insert(Node::text("T", t)).unwrap();
    session.layout().unwrap();
    let id = session
        .document()
        .children_of(session.document().root())
        .unwrap()[0];
    let laid = node_text(&session, id).layout.unwrap();
    // Line one: 200 × 1.2; line two: 100 × 1.2.
    assert!(
        (laid.bounds.height() - 360.0).abs() < 1e-9,
        "{:?}",
        laid.bounds
    );
    assert_eq!(laid.coloured.len(), 1);
    let red = laid.coloured[0].1.bounding_box();
    assert!(red.y0 > 240.0, "the red glyph is on line two: {red:?}");
}

#[test]
fn bold_wants_a_bold_face_and_uses_one_when_it_comes() {
    let mut session = session();
    let id = editing(&mut session, "ab");
    session.set_text_selection(0, 1);
    session.set_property(Property::FontWeight(BOLD)).unwrap();
    session.commit_text().unwrap();
    session.layout().unwrap();
    let missing = session.missing_glyphs().unwrap();
    assert_eq!(
        missing[&("Latin".to_owned(), BOLD)]
            .iter()
            .collect::<String>(),
        "a",
        "drawn in regular meanwhile, and asked for"
    );
    session
        .add_font(
            TestFont::new("Latin")
                .glyphs("ab", 900)
                .weight(BOLD)
                .build(),
        )
        .unwrap();
    session.layout().unwrap();
    assert!(session.missing_glyphs().unwrap().is_empty());
    let laid = node_text(&session, id).layout.unwrap();
    // At the text tool's 24 units: the bold face's a 900 wide, the regular
    // b 600, a thousand to the em.
    assert!(
        (laid.bounds.width() - 36.0).abs() < 1e-9,
        "{:?}",
        laid.bounds
    );
}

#[test]
fn spans_are_saved_and_exported() {
    let mut session = session();
    let mut t = text("abc");
    t.restyle(1, 2, &SpanChange::Fill(Paint::Solid(RED)));
    session.insert(Node::text("T", t)).unwrap();
    session.layout().unwrap();
    let saved = session.save().unwrap();
    assert!(saved.contains(r#""spans":[{"start":1,"end":2"#), "{saved}");
    let mut back = Session::new();
    back.load(&saved).unwrap();
    let id = back.document().children_of(back.document().root()).unwrap()[0];
    assert_eq!(spans(&node_text(&back, id)), [(1, 2)]);
    let svg = session.export_svg().unwrap();
    assert!(svg.contains(r##"fill="#ff0000""##), "{svg}");
}
