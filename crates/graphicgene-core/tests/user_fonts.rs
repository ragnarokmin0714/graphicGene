//! Fonts the user brings: kept in the document, set up again wherever it
//! is opened, carried by copy and paste, dropped when nothing uses them.

use graphicgene_core::color::LinearRgba;
use graphicgene_core::error::CoreError;
use graphicgene_core::node::{Node, NodeKind};
use graphicgene_core::session::Session;
use graphicgene_core::testing::TestFont;
use graphicgene_core::text::{TextNode, TextStyle};

fn script() -> Vec<u8> {
    TestFont::new("Hand").glyphs("Hi", 500).build()
}

fn text_in(session: &mut Session, family: &str) {
    let style = TextStyle {
        family: family.into(),
        ..TextStyle::default()
    };
    session
        .insert(Node::text(
            "T",
            TextNode::new("Hi", style, Some(LinearRgba::BLACK)),
        ))
        .unwrap();
}

#[test]
fn a_font_brought_in_travels_with_the_document() {
    let mut session = Session::new();
    assert_eq!(session.add_document_font(script()).unwrap(), "Hand");
    assert_eq!(session.document_families(), ["Hand"]);
    text_in(&mut session, "Hand");
    let saved = session.save().unwrap();
    assert!(saved.contains(r#""family":"Hand""#), "{saved}");

    // Somewhere else, with none of the fonts: the document brings its own.
    let mut elsewhere = Session::new();
    elsewhere.load(&saved).unwrap();
    elsewhere.layout().unwrap();
    assert!(elsewhere.missing_glyphs().unwrap().is_empty());
    let id = elsewhere
        .document()
        .children_of(elsewhere.document().root())
        .unwrap()[0];
    let NodeKind::Text(text) = &elsewhere.document().get(id).unwrap().kind else {
        panic!()
    };
    assert!(text.layout.as_ref().unwrap().bounds.width() > 0.0);
}

#[test]
fn a_font_nothing_uses_is_not_saved() {
    let mut session = Session::new();
    session.add_document_font(script()).unwrap();
    text_in(&mut session, "Other");
    assert!(!session.save().unwrap().contains(r#""fonts""#));
}

#[test]
fn copied_text_brings_its_font_along() {
    let mut source = Session::new();
    source.add_document_font(script()).unwrap();
    text_in(&mut source, "Hand");
    source.select_all().unwrap();
    let clip = source.copy_selection().unwrap().unwrap();
    let mut target = Session::new();
    target.paste(&clip).unwrap();
    assert_eq!(target.document_families(), ["Hand"]);
    target.layout().unwrap();
    assert!(
        target.missing_glyphs().unwrap().is_empty(),
        "and can set it"
    );
}

#[test]
fn only_a_font_file_is_a_font() {
    let mut session = Session::new();
    assert!(matches!(
        session.add_document_font(b"not a font".to_vec()),
        Err(CoreError::BadFont)
    ));
    assert!(session.document_families().is_empty());
}
