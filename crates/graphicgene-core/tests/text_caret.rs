//! Tracking, where carets stand, and text turned into shapes.

use graphicgene_core::color::LinearRgba;
use graphicgene_core::geom::{BezPath, Point, Shape};
use graphicgene_core::node::{Node, NodeId, NodeKind};
use graphicgene_core::paint::{Gradient, GradientKind, Paint};
use graphicgene_core::properties::{Property, Shared};
use graphicgene_core::session::{CaretStep, Session};
use graphicgene_core::testing::TestFont;
use graphicgene_core::text::{Cell, TextNode, TextStyle};

fn session() -> Session {
    let mut session = Session::new();
    session
        .add_font(TestFont::new("Latin").glyphs("Hi ", 500).build())
        .unwrap();
    session
}

/// Text at 100 units: every glyph 50 wide.
fn add(session: &mut Session, content: &str) -> NodeId {
    let style = TextStyle {
        family: "Latin".into(),
        size: 100.0,
        ..TextStyle::default()
    };
    let node = TextNode::new(content, style, Some(LinearRgba::BLACK));
    let id = session.insert(Node::text("T", node)).unwrap();
    session.select_layer(id, false).unwrap();
    session.layout().unwrap();
    id
}

fn text(session: &Session, id: NodeId) -> &TextNode {
    match &session.document().get(id).unwrap().kind {
        NodeKind::Text(text) => text,
        _ => panic!("not text"),
    }
}

fn cells(session: &mut Session, id: NodeId) -> Vec<Cell> {
    session.layout().unwrap();
    text(session, id).layout.as_ref().unwrap().cells.clone()
}

fn xs(cells: &[Cell]) -> Vec<f64> {
    cells
        .iter()
        .map(|c| (c.top.x * 1000.0).round() / 1000.0)
        .collect()
}

#[test]
fn tracking_adds_room_after_every_character() {
    let mut session = session();
    let id = add(&mut session, "Hi");
    assert_eq!(text(&session, id).bounds().width(), 100.0);

    assert!(session.set_property(Property::Tracking(100.0)).unwrap());
    let set = cells(&mut session, id);
    assert_eq!(xs(&set), [0.0, 60.0, 120.0]);
    assert_eq!(text(&session, id).bounds().width(), 120.0);
    let shown = session.properties().unwrap().unwrap().text.unwrap();
    assert_eq!(shown.tracking, Shared::Same(100.0));

    let saved = session.save().unwrap();
    assert!(saved.contains("\"tracking\""));
    session.undo().unwrap();
    assert_eq!(xs(&cells(&mut session, id)), [0.0, 50.0, 100.0]);
    // Written only when there is some, so other files read as they did.
    assert!(!session.save().unwrap().contains("tracking"));

    session.load(&saved).unwrap();
    session.layout().unwrap();
    let again = session.layer_rows().unwrap()[0].id;
    assert_eq!(text(&session, again).style.tracking, 100.0);
}

#[test]
fn every_character_has_a_cell_and_the_end_one_more() {
    let mut session = session();
    let id = add(&mut session, "Hi\nH");
    let set = cells(&mut session, id);
    assert_eq!(xs(&set), [0.0, 50.0, 100.0, 0.0, 50.0]);
    let lines: Vec<usize> = set.iter().map(|c| c.line).collect();
    assert_eq!(lines, [0, 0, 0, 1, 1]);

    // A character no font has takes no room, and still has a place.
    let odd = add(&mut session, "H語i");
    assert_eq!(xs(&cells(&mut session, odd)), [0.0, 50.0, 50.0, 100.0]);
    let empty = add(&mut session, "");
    assert_eq!(xs(&cells(&mut session, empty)), [0.0]);
}

#[test]
fn a_press_finds_the_nearest_place_on_its_line() {
    let mut session = session();
    let id = add(&mut session, "Hi\nHiHi");
    session.edit_text(id).unwrap();
    let mut at = |x: f64, y: f64| session.text_index_at(Point::new(x, y)).unwrap().unwrap();
    assert_eq!(at(20.0, 60.0), 0);
    assert_eq!(at(30.0, 60.0), 1);
    assert_eq!(at(900.0, 60.0), 2);
    assert_eq!(at(-50.0, 180.0), 3);
    assert_eq!(at(110.0, 180.0), 5);
    // Below everything: the last line.
    assert_eq!(at(900.0, 900.0), 7);
}

#[test]
fn up_down_home_and_end_move_by_lines() {
    let mut session = session();
    let id = add(&mut session, "Hi\nHiHi");
    session.edit_text(id).unwrap();
    let mut step = |from, step| session.text_index_from(from, step).unwrap().unwrap();
    assert_eq!(step(1, CaretStep::Down), 4);
    assert_eq!(step(4, CaretStep::Up), 1);
    assert_eq!(step(7, CaretStep::Up), 2);
    assert_eq!(step(1, CaretStep::Up), 0);
    assert_eq!(step(4, CaretStep::Down), 7);
    assert_eq!(step(5, CaretStep::LineStart), 3);
    assert_eq!(step(5, CaretStep::LineEnd), 7);
    assert_eq!(step(0, CaretStep::LineEnd), 2);
}

#[test]
fn the_field_draws_the_caret_until_it_cannot() {
    let mut session = session();
    let id = add(&mut session, "HiHi");
    session.edit_text(id).unwrap();
    let marks = |s: &mut Session| {
        s.layout().unwrap();
        s.overlay().unwrap().text.unwrap().marks
    };
    // One size, one weight, straight: the field's own caret is right.
    assert!(marks(&mut session).is_none());

    session.set_text_selection(2, 4);
    session.set_property(Property::FontSize(200.0)).unwrap();
    let shown = marks(&mut session).unwrap();
    assert_eq!(shown.caret.0.x, 300.0);
    let b = shown.selection.bounding_box();
    assert_eq!((b.x0, b.x1), (100.0, 300.0));

    session.set_text_selection(3, 3);
    let (top, foot) = marks(&mut session).unwrap().caret;
    assert_eq!((top.x, foot.x), (200.0, 200.0));
    assert!(foot.y > top.y);
}

#[test]
fn on_a_curve_the_caret_turns_with_the_glyphs() {
    let mut session = session();
    let id = add(&mut session, "Hi");
    let mut down = BezPath::new();
    down.move_to((300.0, 0.0));
    down.line_to((300.0, 500.0));
    let line = session.insert(Node::vector("Line", down, None)).unwrap();
    session.select_layer(id, false).unwrap();
    session.select_layer(line, true).unwrap();
    assert!(session.put_text_on_path().unwrap());
    session.edit_text(id).unwrap();
    session.layout().unwrap();
    session.set_text_selection(1, 1);
    let marks = session.overlay().unwrap().text.unwrap().marks.unwrap();
    let (top, foot) = marks.caret;
    // The line runs down, so letters stand to its right: the caret is level.
    assert!((top.y - 50.0).abs() < 1e-6 && (foot.y - 50.0).abs() < 1e-6);
    assert!(top.x > 300.0);
    let near = |s: &mut Session, y: f64| s.text_index_at(Point::new(305.0, y)).unwrap().unwrap();
    assert_eq!(near(&mut session, 5.0), 0);
    assert_eq!(near(&mut session, 45.0), 1);
    assert_eq!(near(&mut session, 95.0), 2);
}

#[test]
fn outlines_are_a_group_of_paths_where_the_text_was() {
    let mut session = session();
    let id = add(&mut session, "Hi\nH");
    session.set_property(Property::X(70.0)).unwrap();
    session.set_property(Property::Opacity(0.5)).unwrap();
    session.edit_text(id).unwrap();
    session.set_text_selection(1, 2);
    let red = LinearRgba::new(1.0, 0.0, 0.0, 1.0);
    session.set_property(Property::Fill(Some(red))).unwrap();
    session.finish_mode().unwrap();
    session.layout().unwrap();
    let ink = session.document().world_transform(id).unwrap()
        * Point::new(
            text(&session, id).layout.as_ref().unwrap().ink_bounds().x0,
            0.0,
        );

    assert!(session.create_outlines().unwrap());
    let [group] = *session.selection().ids() else {
        panic!("the group is selected")
    };
    let doc = session.document();
    let node = doc.get(group).unwrap();
    assert_eq!(node.common.name, "T");
    assert_eq!(node.common.opacity, 0.5);
    let children = doc.children_of(group).unwrap();
    // The line break draws nothing, so it has no path.
    let names: Vec<_> = children
        .iter()
        .map(|&c| doc.get(c).unwrap().common.name.clone())
        .collect();
    assert_eq!(names, ["H", "i", "H"]);
    let NodeKind::Vector(second) = &doc.get(children[1]).unwrap().kind else {
        panic!()
    };
    assert_eq!(second.fill, Some(Paint::Solid(red)));
    assert!((doc.world_bounds(group).unwrap().x0 - ink.x).abs() < 1e-9);

    session.undo().unwrap();
    assert!(session.document().is_attached(id));
    assert!(!session.document().is_attached(group));
    session.redo().unwrap();
    assert!(session.document().is_attached(group));
}

#[test]
fn a_gradient_keeps_running_across_the_outlines() {
    let mut session = session();
    let id = add(&mut session, "HiHi");
    let gradient = Gradient::fading(GradientKind::Linear, LinearRgba::BLACK);
    session
        .execute(graphicgene_core::command::Command::SetFill {
            id,
            fill: Some(Paint::Gradient(gradient.clone())),
        })
        .unwrap();
    assert!(session.create_outlines().unwrap());
    let doc = session.document();
    let children = doc.children_of(session.selection().ids()[0]).unwrap();
    assert_eq!(children.len(), 1);
    let NodeKind::Vector(all) = &doc.get(children[0]).unwrap().kind else {
        panic!()
    };
    assert_eq!(all.fill, Some(Paint::Gradient(gradient)));
    // Nothing to outline in a shape.
    assert!(!session.create_outlines().unwrap());
}
