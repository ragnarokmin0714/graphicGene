//! SVG read into layers: shapes, transforms, paints, what is left out, and
//! the two ways in — opened as a document, pasted into one.

use graphicgene_core::geom::{Point, Shape};
use graphicgene_core::hit::hit_test;
use graphicgene_core::node::{FillRule, LineCap, NodeKind, VectorNode};
use graphicgene_core::paint::{GradientKind, Paint};
use graphicgene_core::session::Session;
use graphicgene_import::{Imported, read};

fn vectors(imported: &Imported) -> Vec<(String, VectorNode)> {
    let doc = &imported.document;
    let mut out = Vec::new();
    let mut stack = doc.children_of(doc.root()).unwrap().to_vec();
    stack.reverse();
    while let Some(id) = stack.pop() {
        let node = doc.get(id).unwrap();
        match &node.kind {
            NodeKind::Vector(v) => out.push((node.common.name.clone(), v.clone())),
            NodeKind::Group(g) => stack.extend(g.children.iter().rev()),
            NodeKind::Text(_) | NodeKind::Image(_) | NodeKind::Artboard(_) => {}
        }
    }
    out
}

/// A layer's box on the page.
fn page_box(imported: &Imported, name: &str) -> [f64; 4] {
    let doc = &imported.document;
    let id = doc
        .walk()
        .into_iter()
        .find(|&id| doc.get(id).unwrap().common.name == name)
        .unwrap();
    let NodeKind::Vector(v) = &doc.get(id).unwrap().kind else {
        panic!()
    };
    let b = doc
        .world_transform(id)
        .unwrap()
        .transform_rect_bbox(v.path.bounding_box());
    [b.x0, b.y0, b.x1, b.y1].map(|v| (v * 1000.0).round() / 1000.0)
}

#[test]
fn shapes_land_where_the_svg_puts_them() {
    let imported = read(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100" viewBox="0 0 100 50">
            <rect id="box" x="10" y="10" width="20" height="10" fill="#ff0000"/>
            <g transform="translate(50 0)"><circle id="dot" cx="10" cy="10" r="5" fill="blue"/></g>
        </svg>"##,
    )
    .unwrap();
    assert_eq!(imported.document.artboard().width, 200.0);
    assert_eq!(imported.document.artboard().height, 100.0);
    assert_eq!(
        imported.layers.len(),
        2,
        "the plain group is only a transform"
    );
    // The viewBox doubles everything.
    assert_eq!(page_box(&imported, "box"), [20.0, 20.0, 60.0, 40.0]);
    assert_eq!(page_box(&imported, "dot"), [110.0, 10.0, 130.0, 30.0]);
    let (_, rect) = &vectors(&imported)[0];
    let Some(Paint::Solid(red)) = rect.fill else {
        panic!()
    };
    assert!(red.r > 0.99 && red.g < 0.01 && red.a == 1.0);
}

#[test]
fn named_and_translucent_groups_stay_groups() {
    let imported = read(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
            <g id="Layer 1"><rect width="10" height="10"/><rect x="20" width="10" height="10"/></g>
            <g opacity="0.5"><rect y="50" width="10" height="10"/><rect x="20" y="50" width="10" height="10"/></g>
            <g opacity="0.5"><rect y="80" width="10" height="10"/></g>
        </svg>"#,
    )
    .unwrap();
    let doc = &imported.document;
    let names: Vec<_> = imported
        .layers
        .iter()
        .map(|&id| {
            let n = doc.get(id).unwrap();
            (n.common.name.clone(), n.common.opacity)
        })
        .collect();
    assert_eq!(
        names,
        [
            ("Layer 1".to_owned(), 1.0),
            ("Group".to_owned(), 0.5),
            // A group of one shape is the shape, faded.
            ("Path".to_owned(), 0.5),
        ]
    );
    assert_eq!(doc.children_of(imported.layers[0]).unwrap().len(), 2);
}

#[test]
fn even_odd_cuts_holes_and_is_written_back() {
    let imported = read(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
            <path id="ring" fill-rule="evenodd" d="M0 0H100V100H0Z M25 25H75V75H25Z"/>
        </svg>"#,
    )
    .unwrap();
    let (_, ring) = &vectors(&imported)[0];
    assert_eq!(ring.fill_rule, FillRule::EvenOdd);
    let mut session = Session::new();
    session.load(&imported.project().unwrap()).unwrap();
    assert!(
        hit_test(session.document(), Point::new(50.0, 50.0), 0.0)
            .unwrap()
            .is_none(),
        "the hole is not the shape"
    );
    assert!(
        hit_test(session.document(), Point::new(10.0, 10.0), 0.0)
            .unwrap()
            .is_some()
    );
    let svg = session.export_svg().unwrap();
    assert!(svg.contains(r#"fill-rule="evenodd""#), "{svg}");
}

#[test]
fn gradients_move_into_the_shapes_box() {
    let imported = read(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
            <defs>
              <linearGradient id="a"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue" stop-opacity="0.5"/></linearGradient>
              <radialGradient id="b" gradientUnits="userSpaceOnUse" cx="50" cy="50" r="25">
                <stop offset="0" stop-color="white"/><stop offset="1" stop-color="black"/>
              </radialGradient>
            </defs>
            <rect id="lin" x="10" y="10" width="40" height="20" fill="url(#a)"/>
            <rect id="rad" x="25" y="25" width="50" height="50" fill="url(#b)"/>
        </svg>"#,
    )
    .unwrap();
    let all = vectors(&imported);
    let Some(Paint::Gradient(lin)) = &all[0].1.fill else {
        panic!("{:?}", all[0].1.fill)
    };
    assert_eq!(lin.kind, GradientKind::Linear);
    let round = |p: Point| [p.x, p.y].map(|v| (v * 1000.0).round() / 1000.0);
    assert_eq!(round(lin.start), [0.0, 0.0]);
    assert_eq!(round(lin.end), [1.0, 0.0]);
    assert!((lin.stops[1].color.a - 0.5).abs() < 1e-6);
    let Some(Paint::Gradient(rad)) = &all[1].1.fill else {
        panic!()
    };
    assert_eq!(rad.kind, GradientKind::Radial);
    assert_eq!(round(rad.start), [0.5, 0.5]);
    assert_eq!(round(rad.end), [1.0, 0.5]);
}

#[test]
fn strokes_keep_their_width_caps_and_dashes() {
    let imported = read(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
            <line x1="0" y1="50" x2="100" y2="50" stroke="#000" stroke-width="4"
                  stroke-linecap="round" stroke-dasharray="6 3"/>
        </svg>"##,
    )
    .unwrap();
    let (_, line) = &vectors(&imported)[0];
    assert!(line.fill.is_none(), "{:?} {:?}", line.fill, line.path);
    let stroke = line.stroke.unwrap();
    assert_eq!(stroke.width, 4.0);
    assert_eq!(stroke.cap, LineCap::Round);
    let dash = stroke.dash.unwrap();
    assert_eq!((dash.length, dash.gap), (6.0, 3.0));
}

#[test]
fn what_cannot_be_held_is_counted_not_hidden() {
    let imported = read(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="100" height="100">
            <defs>
              <clipPath id="c"><rect width="50" height="50"/></clipPath>
              <filter id="f"><feGaussianBlur stdDeviation="2"/></filter>
              <pattern id="p" width="4" height="4" patternUnits="userSpaceOnUse"><rect width="2" height="2"/></pattern>
            </defs>
            <text x="10" y="20">Hello</text>
            <g clip-path="url(#c)"><rect width="100" height="100"/></g>
            <rect width="10" height="10" filter="url(#f)"/>
            <rect y="60" width="10" height="10" fill="url(#p)"/>
            <image href="/etc/hostname" width="10" height="10"/>
        </svg>"#,
    )
    .unwrap();
    let s = &imported.skipped;
    assert_eq!(
        (s.text, s.clip_paths, s.filters, s.patterns),
        (1, 0, 0, 1),
        "the clip path and the blur come in: {s:?}"
    );
    assert_eq!(
        s.images, 0,
        "a file path is never read, so there is no image"
    );
}

#[test]
fn pasted_it_is_one_undo_step_and_the_selection() {
    let imported = read(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
            <rect width="10" height="10"/><rect x="20" width="10" height="10"/>
        </svg>"#,
    )
    .unwrap();
    let clip = imported.clipboard().unwrap().unwrap();
    let mut session = Session::new();
    assert!(session.paste(&clip).unwrap());
    let doc = session.document();
    assert_eq!(doc.children_of(doc.root()).unwrap().len(), 2);
    assert_eq!(session.selection().ids().len(), 2);
    session.undo().unwrap();
    let doc = session.document();
    assert!(doc.children_of(doc.root()).unwrap().is_empty());
}

#[test]
fn text_that_is_not_svg_is_an_error() {
    assert!(read("not svg at all").is_err());
    assert!(read(r#"{"version": 4}"#).is_err());
}

#[test]
fn an_embedded_png_becomes_a_picture_stretched_over_its_box() {
    // A PNG's signature and header: all the importer reads of it.
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    png.extend(8u32.to_be_bytes());
    png.extend(4u32.to_be_bytes());
    png.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
    let href = graphicgene_core::image::base64::encode(&png);
    let imported = read(&format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
            <image id="photo" x="10" y="20" width="40" height="20" href="data:image/png;base64,{href}"/>
        </svg>"#
    ))
    .unwrap();
    let doc = &imported.document;
    let id = imported.layers[0];
    let NodeKind::Image(image) = &doc.get(id).unwrap().kind else {
        panic!("{:?}", doc.get(id).unwrap().kind)
    };
    assert_eq!(
        (image.width, image.height),
        (8.0, 4.0),
        "its pixels, from the header"
    );
    let b = doc.world_bounds(id).unwrap();
    assert_eq!([b.x0, b.y0, b.x1, b.y1], [10.0, 20.0, 50.0, 40.0]);
    assert_eq!(doc.missing_pixels().len(), 1, "for the page to decode");
    assert_eq!(imported.skipped.images, 0);
}

#[test]
fn clip_paths_become_clipping_masks_and_simple_filters_effects() {
    let imported = read(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
            <defs>
              <clipPath id="c"><circle cx="50" cy="50" r="20"/></clipPath>
              <filter id="s"><feDropShadow dx="2" dy="3" stdDeviation="4" flood-color="#000" flood-opacity="0.5"/></filter>
              <filter id="m"><feGaussianBlur stdDeviation="2"/><feOffset dx="1"/></filter>
            </defs>
            <g id="masked" clip-path="url(#c)"><rect width="100" height="100" fill="red"/></g>
            <rect id="raised" x="10" y="10" width="20" height="20" filter="url(#s)" style="mix-blend-mode:color-dodge"/>
            <rect id="busy" x="60" y="60" width="20" height="20" filter="url(#m)"/>
        </svg>"##,
    )
    .unwrap();
    let doc = &imported.document;
    let named = |name: &str| {
        doc.walk()
            .into_iter()
            .find(|&id| doc.get(id).unwrap().common.name == name)
            .unwrap()
    };
    let masked = named("masked");
    assert!(doc.clip_child(masked).is_some(), "a clipping mask");
    let b = doc.world_bounds(masked).unwrap();
    assert!(
        (b.x0 - 30.0).abs() < 0.1 && (b.x1 - 70.0).abs() < 0.1,
        "the circle's box: {b:?}"
    );
    let raised = doc.get(named("raised")).unwrap();
    let shadow = raised.common.effects.shadow.unwrap();
    assert_eq!((shadow.x, shadow.y, shadow.blur), (2.0, 3.0, 8.0));
    assert!((shadow.color.a - 0.5).abs() < 1e-6);
    assert_eq!(
        raised.common.blend_mode,
        graphicgene_core::node::BlendMode::ColorDodge
    );
    assert!(doc.get(named("busy")).unwrap().common.effects.is_none());
    assert_eq!(
        imported.skipped.filters, 1,
        "two primitives: left out, and said"
    );
}
