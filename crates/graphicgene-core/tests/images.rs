//! Placed pictures: placed, saved with their files, pasted into another
//! document, exported — and decoded by whoever shows them, never saved.

use graphicgene_core::geom::{Point, Size};
use graphicgene_core::hit::hit_test;
use graphicgene_core::node::NodeKind;
use graphicgene_core::session::{Picture, Session};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n-a-tiny-picture-";

fn picture(width: u32, height: u32) -> Picture {
    Picture {
        data: PNG.to_vec(),
        width,
        height,
        pixels: (width, height, vec![200; (width * height * 4) as usize]),
        name: "photo".into(),
    }
}

fn top_layers(session: &Session) -> usize {
    let doc = session.document();
    doc.children_of(doc.root()).unwrap().len()
}

#[test]
fn a_picture_is_placed_in_the_middle_and_scaled_to_fit() {
    let mut session = Session::new();
    let id = session
        .place_image(
            picture(400, 200),
            Point::new(100.0, 100.0),
            Size::new(100.0, 100.0),
        )
        .unwrap();
    assert_eq!(session.selection().ids(), [id]);
    let doc = session.document();
    let node = doc.get(id).unwrap();
    assert_eq!(node.common.name, "photo");
    let NodeKind::Image(image) = &node.kind else {
        panic!()
    };
    assert_eq!(
        (image.width, image.height),
        (400.0, 200.0),
        "one unit per pixel"
    );
    let b = doc.world_bounds(id).unwrap();
    assert_eq!(
        [b.x0, b.y0, b.x1, b.y1],
        [50.0, 75.0, 150.0, 125.0],
        "a quarter size"
    );
    assert!(hit_test(doc, Point::new(60.0, 80.0), 0.0).unwrap() == Some(id));
    assert!(doc.missing_pixels().is_empty(), "the pixels came with it");
    session.undo().unwrap();
    assert_eq!(top_layers(&session), 0, "one undo step");

    let small = session
        .place_image(
            picture(10, 10),
            Point::new(100.0, 100.0),
            Size::new(100.0, 100.0),
        )
        .unwrap();
    let b = session.document().world_bounds(small).unwrap();
    assert_eq!(b.width(), 10.0, "never scaled up");
}

#[test]
fn only_png_and_jpeg_with_pixels_of_their_size() {
    let mut session = Session::new();
    let gif = Picture {
        data: b"GIF89a....".to_vec(),
        ..picture(2, 2)
    };
    let centre = Point::new(0.0, 0.0);
    let room = Size::new(10.0, 10.0);
    assert!(session.place_image(gif, centre, room).is_err());
    let short = Picture {
        pixels: (2, 2, vec![0; 3]),
        ..picture(2, 2)
    };
    assert!(session.place_image(short, centre, room).is_err());
    assert_eq!(top_layers(&session), 0);
}

#[test]
fn the_file_is_saved_and_the_pixels_are_asked_for_again() {
    let mut session = Session::new();
    let centre = Point::new(50.0, 50.0);
    let room = Size::new(500.0, 500.0);
    session.place_image(picture(4, 4), centre, room).unwrap();
    session.place_image(picture(4, 4), centre, room).unwrap();
    let text = session.save().unwrap();
    assert_eq!(
        text.matches(r#""mime":"image/png""#).count(),
        1,
        "stored once"
    );

    let mut opened = Session::new();
    let seen = opened.images_version();
    opened.load(&text).unwrap();
    assert!(opened.images_version() > seen, "the page is told to look");
    let missing = opened.missing_pixels();
    assert_eq!(missing.len(), 1);
    let (mime, data) = opened.image_file(&missing[0]).unwrap();
    assert_eq!((mime, data), ("image/png", PNG));
    assert!(
        !opened.supply_pixels(&missing[0], 4, 4, vec![0; 5]),
        "wrong size"
    );
    assert!(opened.supply_pixels(&missing[0], 4, 4, vec![0; 64]));
    assert!(opened.missing_pixels().is_empty());
}

#[test]
fn a_file_nothing_shows_any_more_is_not_saved() {
    let mut session = Session::new();
    session
        .place_image(picture(4, 4), Point::new(0.0, 0.0), Size::new(9.0, 9.0))
        .unwrap();
    session.delete_selection().unwrap();
    assert!(!session.save().unwrap().contains("image/png"));
    session.undo().unwrap();
    assert!(
        session.save().unwrap().contains("image/png"),
        "undo brings it back"
    );
}

#[test]
fn pasted_into_another_document_it_brings_its_file() {
    let mut source = Session::new();
    source
        .place_image(picture(4, 4), Point::new(0.0, 0.0), Size::new(9.0, 9.0))
        .unwrap();
    let clip = source.copy_selection().unwrap().unwrap();
    let mut target = Session::new();
    let seen = target.images_version();
    assert!(target.paste(&clip).unwrap());
    assert_eq!(top_layers(&target), 1);
    assert_eq!(target.missing_pixels().len(), 1, "the file, not the pixels");
    assert!(target.images_version() > seen);
}

#[test]
fn svg_export_carries_the_file_inside() {
    let mut session = Session::new();
    session
        .place_image(picture(4, 2), Point::new(10.0, 10.0), Size::new(99.0, 99.0))
        .unwrap();
    let svg = session.export_svg().unwrap();
    assert!(
        svg.contains(r#"width="4" height="2" preserveAspectRatio="none" href="data:image/png;base64,iVBORw0KGgo"#),
        "{svg}"
    );
}
