//! PDF export: a well-formed file, the paints the document uses, its
//! pictures — and, where poppler is installed, the colours it prints.

use graphicgene_core::color::LinearRgba;
use graphicgene_core::geom::{Affine, BezPath, Point, Rect, Shape, Size};
use graphicgene_core::node::{FillRule, LineCap, Node, NodeKind, Stroke};
use graphicgene_core::paint::{ColorStop, Gradient, GradientKind, Paint};
use graphicgene_core::session::{Picture, Session};
use graphicgene_core::testing::{TestFont, unpacked};
use graphicgene_core::text::{TextNode, TextStyle};

const RED: LinearRgba = LinearRgba::new(1.0, 0.0, 0.0, 1.0);
const BLUE: LinearRgba = LinearRgba::new(0.0, 0.0, 1.0, 1.0);

fn rect(session: &mut Session, r: Rect, fill: Option<Paint>) -> Node {
    let mut node = Node::vector("Shape", r.to_path(0.1), None);
    if let NodeKind::Vector(v) = &mut node.kind {
        v.fill = fill;
    }
    session.insert(node.clone()).unwrap();
    node
}

fn text(pdf: &[u8]) -> String {
    String::from_utf8_lossy(&unpacked(pdf)).into_owned()
}

/// Every cross-reference entry points at its object, and the trailer at
/// the table: what a reader checks first. On bytes: the file is binary.
fn assert_well_formed(pdf: &[u8]) {
    assert!(pdf.starts_with(b"%PDF-1.4\n"));
    let find = |needle: &[u8]| pdf.windows(needle.len()).rposition(|w| w == needle);
    let after = find(b"startxref\n").unwrap() + "startxref\n".len();
    let start: usize = std::str::from_utf8(&pdf[after..])
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let table = std::str::from_utf8(&pdf[start..]).unwrap();
    assert!(
        table.starts_with("xref\n0 "),
        "startxref points at the table"
    );
    let count: usize = table.lines().nth(1).unwrap()[2..].parse().unwrap();
    for (n, line) in table.lines().skip(3).take(count - 1).enumerate() {
        assert_eq!(
            line.len(),
            19,
            "a 20-byte entry, newline included: {line:?}"
        );
        let offset: usize = line[..10].parse().unwrap();
        let header = format!("{} 0 obj\n", n + 1);
        assert!(
            pdf[offset..].starts_with(header.as_bytes()),
            "object {}",
            n + 1
        );
    }
    assert!(pdf.ends_with(b"%%EOF\n"));
}

#[test]
fn the_page_is_the_artboard_and_the_file_is_well_formed() {
    let mut session = Session::with_artboard(Size::new(300.0, 200.0));
    rect(
        &mut session,
        Rect::new(10.0, 10.0, 50.0, 50.0),
        Some(Paint::Solid(RED)),
    );
    let pdf = session.export_pdf().unwrap();
    assert_well_formed(&pdf);
    let s = text(&pdf);
    assert!(s.contains("/MediaBox [0 0 300 200]"), "{s}");
    assert!(
        s.contains("1 0 0 -1 0 200 cm"),
        "the document's y runs down"
    );
    assert!(s.contains("1 0 0 rg"), "red, in sRGB");
    assert!(s.contains("10 10 m\n50 10 l"), "{s}");
}

#[test]
fn strokes_holes_opacity_and_gradients_reach_the_page() {
    let mut session = Session::new();
    let mut ring = BezPath::new();
    ring.extend(Rect::new(0.0, 0.0, 100.0, 100.0).to_path(0.1));
    ring.extend(Rect::new(25.0, 25.0, 75.0, 75.0).to_path(0.1));
    let mut node = Node::vector("Ring", ring, Some(BLUE));
    node.common.opacity = 0.5;
    if let NodeKind::Vector(v) = &mut node.kind {
        v.fill_rule = FillRule::EvenOdd;
        v.stroke = Some(Stroke {
            cap: LineCap::Round,
            ..Stroke::solid(LinearRgba::BLACK, 3.0)
        });
    }
    session.insert(node).unwrap();
    let gradient = |kind| {
        Paint::Gradient(Gradient {
            kind,
            start: Point::new(0.0, 0.5),
            end: Point::new(1.0, 0.5),
            stops: vec![
                ColorStop {
                    offset: 0.0,
                    color: RED,
                },
                ColorStop {
                    offset: 0.5,
                    color: LinearRgba::WHITE,
                },
                ColorStop {
                    offset: 1.0,
                    color: BLUE,
                },
            ],
        })
    };
    rect(
        &mut session,
        Rect::new(200.0, 0.0, 300.0, 50.0),
        Some(gradient(GradientKind::Linear)),
    );
    rect(
        &mut session,
        Rect::new(200.0, 100.0, 300.0, 200.0),
        Some(gradient(GradientKind::Radial)),
    );
    let pdf = session.export_pdf().unwrap();
    assert_well_formed(&pdf);
    let s = text(&pdf);
    assert!(s.contains("f*\n"), "even-odd keeps its hole");
    assert!(s.contains("/ca 0.5"), "half opacity in a graphics state");
    assert!(s.contains(" 3 w 1 J "), "the stroke's width and round caps");
    assert!(s.contains("/ShadingType 2 /Coords [0 0.5 1 0.5]"), "{s}");
    assert!(s.contains("/ShadingType 3"), "radial");
    assert!(
        s.contains("/FunctionType 3") && s.contains("/Bounds [0.5]"),
        "three stops stitched"
    );
    assert!(
        s.contains("100 0 0 50 200 0 cm"),
        "the unit square over the box"
    );
}

#[test]
fn text_goes_out_as_its_outlines() {
    let mut session = Session::new();
    session
        .add_font(TestFont::new("Latin").glyphs("Hi", 600).build())
        .unwrap();
    let style = TextStyle {
        family: "Latin".into(),
        size: 40.0,
        ..TextStyle::default()
    };
    session
        .insert(Node::text("Text", TextNode::new("Hi", style, Some(RED))))
        .unwrap();
    session.layout().unwrap();
    let s = text(&session.export_pdf().unwrap());
    assert!(!s.contains("/Font"), "no font needed to print it");
    assert!(s.matches(" m\n").count() >= 2, "a contour per glyph: {s}");
}

fn place(session: &mut Session, data: Vec<u8>, rgba: Vec<u8>) {
    session
        .place_image(
            Picture {
                data,
                width: 2,
                height: 1,
                pixels: (2, 1, rgba),
                name: "pic".into(),
            },
            Point::new(50.0, 50.0),
            Size::new(1000.0, 1000.0),
        )
        .unwrap();
}

#[test]
fn a_jpeg_goes_in_as_it_is_and_a_png_as_its_pixels() {
    let mut session = Session::new();
    // A JPEG's start, and a baseline frame header: 2 × 1, three components.
    let jpeg = vec![
        0xff, 0xd8, 0xff, 0xc0, 0x00, 0x11, 0x08, 0x00, 0x01, 0x00, 0x02, 0x03, 0, 0, 0, 0, 0, 0,
        0, 0, 0,
    ];
    place(&mut session, jpeg.clone(), vec![255; 8]);
    place(
        &mut session,
        b"\x89PNG\r\n\x1a\n-png-".to_vec(),
        vec![255, 0, 0, 255, 0, 0, 255, 128],
    );
    let pdf = session.export_pdf().unwrap();
    assert_well_formed(&pdf);
    let s = text(&pdf);
    assert!(
        s.contains(
            "/Width 2 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode"
        ),
        "{s}"
    );
    assert!(
        pdf.windows(jpeg.len()).any(|w| w == jpeg),
        "the file itself"
    );
    assert!(
        s.contains("/ColorSpace /DeviceGray"),
        "the PNG's transparency as a soft mask"
    );
    assert!(s.contains("/SMask"));
    // Unpremultiplied again: the half-transparent blue is full blue. One
    // row, as PNG's "left" filter has it: the second pixel less the first.
    assert!(
        unpacked(&pdf)
            .windows(7)
            .any(|w| w == [1, 255, 0, 0, 1, 0, 255] || w == [0, 255, 0, 0, 0, 0, 255]),
        "the PNG's colours"
    );
    assert!(s.contains("2 0 0 -1 0 1 cm"), "rows run down the page");
}

/// Where poppler is installed, print the file to pixels and look.
#[test]
fn poppler_prints_what_the_document_shows() {
    let dir = std::env::temp_dir().join(format!("graphicgene-pdf-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut session = Session::with_artboard(Size::new(100.0, 100.0));
    rect(
        &mut session,
        Rect::new(0.0, 0.0, 50.0, 100.0),
        Some(Paint::Solid(RED)),
    );
    let mut ring = BezPath::new();
    ring.extend(Rect::new(50.0, 0.0, 100.0, 100.0).to_path(0.1));
    ring.extend(Rect::new(65.0, 35.0, 85.0, 65.0).to_path(0.1));
    let mut node = Node::vector("Ring", ring, Some(BLUE));
    if let NodeKind::Vector(v) = &mut node.kind {
        v.fill_rule = FillRule::EvenOdd;
    }
    node.common.transform = Affine::IDENTITY;
    session.insert(node).unwrap();
    // A red-to-blue band across the bottom, and a 2 × 1 picture — green,
    // then half-transparent black — over the top right.
    let band = Paint::Gradient(Gradient {
        kind: GradientKind::Linear,
        start: Point::new(0.0, 0.5),
        end: Point::new(1.0, 0.5),
        stops: vec![
            ColorStop {
                offset: 0.0,
                color: RED,
            },
            ColorStop {
                offset: 1.0,
                color: BLUE,
            },
        ],
    });
    rect(&mut session, Rect::new(0.0, 80.0, 100.0, 100.0), Some(band));
    // Black fading out to the right over the red, turned a quarter: down.
    let fading = Gradient::fading(GradientKind::Linear, LinearRgba::BLACK);
    let mut fade = Node::vector("Fade", Rect::new(0.0, 0.0, 40.0, 20.0).to_path(0.1), None);
    if let NodeKind::Vector(v) = &mut fade.kind {
        v.fill = Some(Paint::Gradient(fading));
    }
    fade.common.transform =
        Affine::translate((40.0, 30.0)) * Affine::rotate(std::f64::consts::FRAC_PI_2);
    session.insert(fade).unwrap();
    session
        .place_image(
            Picture {
                data: b"\x89PNG\r\n\x1a\n-png-".to_vec(),
                width: 2,
                height: 1,
                pixels: (2, 1, vec![0, 255, 0, 255, 0, 0, 0, 128]),
                name: "pic".into(),
            },
            Point::new(80.0, 10.0),
            Size::new(1000.0, 1000.0),
        )
        .unwrap();
    // Two units a pixel: the picture 4 × 2 at (78, 9).
    let picture = session.selection().ids()[0];
    session
        .execute(graphicgene_core::command::Command::SetTransform {
            id: picture,
            transform: Affine::translate((60.0, 2.0)) * Affine::scale(10.0),
        })
        .unwrap();
    let file = dir.join("page.pdf");
    std::fs::write(&file, session.export_pdf().unwrap()).unwrap();
    let out = dir.join("page");
    let printed = std::process::Command::new("pdftoppm")
        .args(["-r", "72", "-singlefile"])
        .arg(&file)
        .arg(&out)
        .output();
    let Ok(printed) = printed else {
        eprintln!("pdftoppm is not installed: skipped");
        return;
    };
    assert!(printed.status.success());
    let complaints = String::from_utf8_lossy(&printed.stderr);
    assert!(complaints.is_empty(), "poppler complained: {complaints}");
    // A binary PPM: "P6\n100 100\n255\n", then RGB rows.
    let ppm = std::fs::read(dir.join("page.ppm")).unwrap();
    let body = &ppm[ppm.len() - 100 * 100 * 3..];
    let at = |x: usize, y: usize| {
        let i = (y * 100 + x) * 3;
        [body[i], body[i + 1], body[i + 2]]
    };
    assert_eq!(at(20, 10), [255, 0, 0], "red at the top left: y runs down");
    assert_eq!(at(55, 20), [0, 0, 255], "blue on the right");
    assert_eq!(at(75, 50), [255, 255, 255], "the hole shows the paper");
    let [r, _, b] = at(2, 90);
    assert!(r > 200 && b < 60, "the band starts red: {:?}", at(2, 90));
    let [r, _, b] = at(97, 90);
    assert!(r < 60 && b > 200, "and ends blue: {:?}", at(97, 90));
    let [r, g, b] = at(30, 31);
    assert!(
        r < 20 && g == 0 && b == 0,
        "the fade starts black: {:?}",
        at(30, 31)
    );
    let [r, g, b] = at(30, 50);
    assert!(
        (110..145).contains(&r) && g == 0 && b == 0,
        "half-way, half the red: {:?}",
        at(30, 50)
    );
    let [r, ..] = at(30, 68);
    assert!(r > 235, "and ends clear: {:?}", at(30, 68));
    assert_eq!(at(10, 50), [255, 0, 0], "beside it, nothing changed");
    assert_eq!(at(65, 7), [0, 255, 0], "the picture's green pixel");
    let [r, g, b] = at(75, 7);
    assert!(
        r < 20 && g < 20 && b > 100 && b < 160,
        "half-black over blue: {:?}",
        at(75, 7)
    );
    let _ = std::fs::remove_dir_all(&dir);
}
