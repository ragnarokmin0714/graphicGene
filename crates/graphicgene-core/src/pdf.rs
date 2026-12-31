//! PDF export: a page of vector artwork per artboard, for print.
//!
//! Core does no IO: this returns the file's bytes, and the app layer decides
//! where they go, as for SVG. The page is the artboard's size with one
//! document unit to one point — 72 to the inch, as Illustrator places a
//! pixel — and its white is the paper's: nothing is drawn under the artwork.
//!
//! What is drawn follows the tree only so far: each shape's opacity is its
//! own times its groups', and a group's blend mode is its shapes', rather
//! than the group fading and blending as one picture as the renderer does.
//! Text goes out as its outlines, as in SVG, so the file prints the same
//! where the font is not installed. Gradients interpolate in sRGB, as the
//! renderer does; a shading has no transparency, so stops that have some
//! put a second one, of their alphas, in a soft mask over the first. JPEG
//! pictures go in as the files they are; PNG pictures as their decoded
//! pixels, compressed as PNG does (`flate.rs`), with their transparency as a
//! soft mask. Clipping masks clip; shadows and blur, which are pixels, not
//! vectors, are left out.
//!
//! Hand-written rather than through a PDF crate: one page of paths, colours,
//! shadings and images is a small part of the format, and like `svg.rs` it
//! keeps the core's dependencies to what it already has.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::color::LinearRgba;
use crate::doc::Document;
use crate::error::Result;
use crate::flate;
use crate::geom::{Affine, BezPath, PathEl, Point, Rect, Shape};
use crate::image::ImageNode;
use crate::node::{BlendMode, FillRule, LineCap, LineJoin, NodeId, NodeKind, Stroke};
use crate::paint::{ColorStop, Gradient, GradientKind, Paint};

/// The document as a PDF of a page per artboard, each its artboard's size.
pub fn to_pdf(doc: &Document) -> Result<Vec<u8>> {
    let areas: Vec<Rect> = doc.artboards().into_iter().map(|b| b.rect).collect();
    to_pdf_of(doc, &areas)
}

/// The document as a PDF of a page for each of `areas`, on the page: the
/// artboards, or one area cut to a selection. Pictures, shadings and
/// graphics states are written once, shared by every page.
pub fn to_pdf_of(doc: &Document, areas: &[Rect]) -> Result<Vec<u8>> {
    let mut pdf = Pdf::default();
    // Objects 1 and 2 are the catalog and the page tree; then each page
    // and its content, written once the resources they use are known.
    for _ in 0..2 {
        pdf.reserve();
    }
    let slots: Vec<(usize, usize)> = areas
        .iter()
        .map(|_| (pdf.reserve(), pdf.reserve()))
        .collect();
    let mut page = Page::default();
    let mut contents = Vec::with_capacity(areas.len());
    for area in areas {
        page.content.clear();
        // PDF's y runs up from the page's bottom; the document's runs down
        // from wherever the artboard is.
        let _ = writeln!(
            page.content,
            "1 0 0 -1 {} {} cm",
            number(-area.x0),
            number(area.y0 + area.height())
        );
        for &child in doc.children_of(doc.root())? {
            page.node(
                doc,
                &mut pdf,
                child,
                Affine::IDENTITY,
                1.0,
                BlendMode::Normal,
            )?;
        }
        contents.push(std::mem::take(&mut page.content));
    }

    pdf.set(1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    let kids: Vec<String> = slots.iter().map(|(p, _)| format!("{p} 0 R")).collect();
    pdf.set(
        2,
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            slots.len()
        )
        .into_bytes(),
    );
    let mut resources = String::from("<<");
    for (kind, entries) in [
        ("ExtGState", &page.states),
        ("Shading", &page.shadings),
        ("XObject", &page.images),
    ] {
        if entries.is_empty() {
            continue;
        }
        let _ = write!(resources, " /{kind} <<");
        for (name, id) in entries {
            let _ = write!(resources, " /{name} {id} 0 R");
        }
        resources.push_str(" >>");
    }
    resources.push_str(" >>");
    for ((area, (page_id, content_id)), content) in areas.iter().zip(&slots).zip(contents) {
        pdf.set(
            *page_id,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Resources {resources} /Contents {content_id} 0 R >>",
                number(area.width()),
                number(area.height())
            )
            .into_bytes(),
        );
        pdf.set(*content_id, packed("", content.as_bytes()));
    }
    Ok(pdf.finish())
}

/// The file's numbered objects, each written whole before the file is put
/// together with its cross-reference table.
#[derive(Default)]
struct Pdf {
    objects: Vec<Vec<u8>>,
}

impl Pdf {
    /// A number for an object written later.
    fn reserve(&mut self) -> usize {
        self.objects.push(Vec::new());
        self.objects.len()
    }

    fn set(&mut self, id: usize, body: Vec<u8>) {
        self.objects[id - 1] = body;
    }

    fn add(&mut self, body: Vec<u8>) -> usize {
        self.objects.push(body);
        self.objects.len()
    }

    fn finish(self) -> Vec<u8> {
        // The comment's bytes above 127 mark the file as binary, as the
        // format asks of files with binary streams.
        let mut out = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
        let mut offsets = Vec::with_capacity(self.objects.len());
        for (i, body) in self.objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n", i + 1).bytes());
            out.extend(body);
            out.extend(b"\nendobj\n");
        }
        let xref = out.len();
        let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1);
        for offset in offsets {
            let _ = writeln!(table, "{offset:010} 00000 n ");
        }
        let _ = write!(
            table,
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            self.objects.len() + 1
        );
        out.extend(table.bytes());
        out
    }
}

/// A stream object: `dictionary` (without its brackets) and the bytes.
fn stream(dictionary: &str, data: &[u8]) -> Vec<u8> {
    let mut out = format!("<< {dictionary} /Length {} >>\nstream\n", data.len()).into_bytes();
    out.extend(data);
    out.extend(b"\nendstream");
    out
}

/// A stream object, compressed.
fn packed(dictionary: &str, data: &[u8]) -> Vec<u8> {
    let filter = format!("{dictionary} /Filter /FlateDecode");
    stream(filter.trim_start(), &flate::zlib(data))
}

/// Rows of pixels as a compressed stream object, `channels` bytes each.
fn packed_pixels(dictionary: &str, pixels: &[u8], width: u32, channels: usize) -> Vec<u8> {
    let rows = flate::filtered(pixels, width as usize, channels);
    let dictionary = format!(
        "{dictionary} /DecodeParms << /Predictor 15 /Colors {channels} /Columns {width} >>"
    );
    packed(&dictionary, &rows)
}

/// The page's content stream and the resources it names.
#[derive(Default)]
struct Page {
    content: String,
    /// Graphics states for opacity and blend modes, by name: one per
    /// combination used.
    states: BTreeMap<String, usize>,
    shadings: BTreeMap<String, usize>,
    /// Pictures by name, each written once however often it is drawn.
    images: BTreeMap<String, usize>,
    /// Picture keys to the names they were written under.
    image_names: BTreeMap<String, String>,
}

impl Page {
    fn node(
        &mut self,
        doc: &Document,
        pdf: &mut Pdf,
        id: NodeId,
        parent: Affine,
        parent_opacity: f32,
        parent_blend: BlendMode,
    ) -> Result<()> {
        let node = doc.get(id)?;
        if !node.common.visible || node.common.opacity <= 0.0 {
            return Ok(());
        }
        let world = parent * node.common.transform;
        let opacity = parent_opacity * node.common.opacity;
        // A group's blend mode goes to each shape in it without one of its
        // own: PDF has groups that blend as one, but not cheaply.
        let blend = match node.common.blend_mode {
            BlendMode::Normal => parent_blend,
            own => own,
        };
        match &node.kind {
            NodeKind::Artboard(_) => {}
            NodeKind::Group(group) => {
                let mut children = &group.children[..];
                let clip = doc.clip_child(id);
                if let Some(clip) = clip {
                    // A clipping mask: its shape, on the page, as the clip
                    // for the rest, which keep their own transforms.
                    let shape = doc.get(clip)?;
                    if let NodeKind::Vector(vector) = &shape.kind {
                        let mut path = vector.path.clone();
                        path.apply_affine(world * shape.common.transform);
                        self.content.push_str("q\n");
                        self.content.push_str(&path_ops(&path));
                        self.content
                            .push_str(if vector.fill_rule == FillRule::EvenOdd {
                                "W* n\n"
                            } else {
                                "W n\n"
                            });
                    }
                    children = &children[..children.len() - 1];
                }
                for &child in children {
                    self.node(doc, pdf, child, world, opacity, blend)?;
                }
                if clip.is_some() {
                    self.content.push_str("Q\n");
                }
            }
            NodeKind::Vector(vector) => {
                self.shape(
                    pdf,
                    &vector.path,
                    world,
                    opacity,
                    blend,
                    vector.fill.as_ref(),
                    vector.fill_rule,
                    vector.stroke.filter(|s| s.brush.is_none()),
                );
                // PDF has no brushes: such a stroke is drawn as its shape.
                if let Some(stroke) = vector.stroke.filter(|s| s.brush.is_some()) {
                    let accuracy = crate::stroke::drawing_accuracy(stroke.width);
                    let drawn = crate::stroke::outline(&vector.path, &stroke, accuracy);
                    let color = Paint::Solid(stroke.color);
                    let rule = FillRule::NonZero;
                    self.shape(pdf, &drawn, world, opacity, blend, Some(&color), rule, None);
                }
            }
            NodeKind::Text(text) => {
                if let Some(layout) = &text.layout {
                    self.shape(
                        pdf,
                        &layout.path,
                        world,
                        opacity,
                        blend,
                        text.fill.as_ref(),
                        FillRule::NonZero,
                        None,
                    );
                    for (fill, glyphs) in &layout.coloured {
                        let rule = FillRule::NonZero;
                        self.shape(pdf, glyphs, world, opacity, blend, Some(fill), rule, None);
                    }
                }
            }
            NodeKind::Image(image) => self.image(doc, pdf, image, world, opacity, blend),
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn shape(
        &mut self,
        pdf: &mut Pdf,
        path: &BezPath,
        world: Affine,
        opacity: f32,
        blend: BlendMode,
        fill: Option<&Paint>,
        rule: FillRule,
        stroke: Option<Stroke>,
    ) {
        let ops = path_ops(path);
        if ops.is_empty() {
            return;
        }
        let even_odd = rule == FillRule::EvenOdd;
        self.content.push_str("q\n");
        transform(&mut self.content, world);
        match fill {
            Some(Paint::Solid(color)) => {
                let state = self.state(pdf, opacity * color.a, 1.0, blend);
                let _ = writeln!(self.content, "/{state} gs {} rg", rgb(*color));
                self.content.push_str(&ops);
                self.content.push_str(if even_odd { "f*\n" } else { "f\n" });
            }
            Some(Paint::Gradient(gradient)) => {
                let bounds = path.bounding_box();
                let state = self.state(pdf, opacity, 1.0, blend);
                if bounds.width() <= 0.0 || bounds.height() <= 0.0 {
                    // No box to spread over: the last colour, as drawn.
                    let last = gradient.stops[gradient.stops.len() - 1].color;
                    let _ = writeln!(self.content, "/{state} gs {} rg", rgb(last));
                    self.content.push_str(&ops);
                    self.content.push_str(if even_odd { "f*\n" } else { "f\n" });
                } else {
                    let shading = self.shading(pdf, gradient);
                    // The gradient's unit square over the path's box.
                    let over_box = Affine::new([
                        bounds.width(),
                        0.0,
                        0.0,
                        bounds.height(),
                        bounds.x0,
                        bounds.y0,
                    ]);
                    let _ = writeln!(self.content, "q /{state} gs");
                    if gradient.stops.iter().any(|s| s.color.a < 1.0) {
                        let mask = self.fade(pdf, gradient, bounds, over_box);
                        let _ = writeln!(self.content, "/{mask} gs");
                    }
                    self.content.push_str(&ops);
                    self.content
                        .push_str(if even_odd { "W* n\n" } else { "W n\n" });
                    transform(&mut self.content, over_box);
                    let _ = writeln!(self.content, "/{shading} sh Q");
                }
            }
            None => {}
        }
        if let Some(stroke) = stroke {
            let state = self.state(pdf, 1.0, opacity * stroke.color.a, blend);
            let cap = match stroke.cap {
                LineCap::Butt => 0,
                LineCap::Round => 1,
                LineCap::Square => 2,
            };
            let join = match stroke.join {
                LineJoin::Miter => 0,
                LineJoin::Round => 1,
                LineJoin::Bevel => 2,
            };
            let dash = match stroke.dash {
                Some(d) if d.length + d.gap > 0.0 => {
                    format!("[{} {}] 0 d", number(d.length), number(d.gap))
                }
                _ => "[] 0 d".to_owned(),
            };
            let _ = writeln!(
                self.content,
                "/{state} gs {} RG {} w {cap} J {join} j 4 M {dash}",
                rgb(stroke.color),
                number(stroke.width)
            );
            self.content.push_str(&ops);
            self.content.push_str("S\n");
        }
        self.content.push_str("Q\n");
    }

    fn image(
        &mut self,
        doc: &Document,
        pdf: &mut Pdf,
        image: &ImageNode,
        world: Affine,
        opacity: f32,
        blend: BlendMode,
    ) {
        let Some(name) = self.picture(doc, pdf, &image.image) else {
            // Not decoded, and not a JPEG to pass on: the grey box the
            // canvas shows until the pixels come.
            let grey = LinearRgba::new(0.6, 0.6, 0.6, 1.0);
            let path = image.bounds().to_path(0.1);
            self.shape(
                pdf,
                &path,
                world,
                opacity,
                blend,
                Some(&Paint::Solid(grey)),
                FillRule::NonZero,
                None,
            );
            return;
        };
        let state = self.state(pdf, opacity, 1.0, blend);
        let _ = writeln!(self.content, "q /{state} gs");
        transform(&mut self.content, world);
        // An image fills the unit square, its first row at the top: up, in
        // PDF's own space, which the page's flip has turned down.
        transform(
            &mut self.content,
            Affine::new([image.width, 0.0, 0.0, -image.height, 0.0, image.height]),
        );
        let _ = writeln!(self.content, "/{name} Do Q");
    }

    /// The name picture `key` is written under, writing it the first time.
    fn picture(&mut self, doc: &Document, pdf: &mut Pdf, key: &str) -> Option<String> {
        if let Some(name) = self.image_names.get(key) {
            return Some(name.clone());
        }
        let stored = doc.image(key)?;
        let id = if stored.mime == "image/jpeg"
            && let Some((width, height, components)) = jpeg_size(&stored.data)
        {
            let (space, decode) = match components {
                1 => ("/DeviceGray", ""),
                // Adobe's CMYK JPEGs store their inks inverted.
                4 => ("/DeviceCMYK", " /Decode [1 0 1 0 1 0 1 0]"),
                _ => ("/DeviceRGB", ""),
            };
            pdf.add(stream(
                &format!(
                    "/Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace {space} /BitsPerComponent 8 /Filter /DCTDecode{decode}"
                ),
                &stored.data,
            ))
        } else {
            let pixels = stored.pixels.as_ref()?;
            let count = pixels.width as usize * pixels.height as usize;
            let mut rgb = Vec::with_capacity(count * 3);
            let mut alpha = Vec::with_capacity(count);
            for px in pixels.rgba.as_chunks::<4>().0 {
                let a = px[3];
                // Stored premultiplied, for the renderer; a PDF image is not.
                let unmultiply = |c: u8| {
                    if a == 0 {
                        0
                    } else {
                        ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8
                    }
                };
                rgb.extend([unmultiply(px[0]), unmultiply(px[1]), unmultiply(px[2])]);
                alpha.push(a);
            }
            let size = format!(
                "/Type /XObject /Subtype /Image /Width {} /Height {} /BitsPerComponent 8",
                pixels.width, pixels.height
            );
            let mask = if alpha.iter().any(|&a| a < 255) {
                let mask = pdf.add(packed_pixels(
                    &format!("{size} /ColorSpace /DeviceGray"),
                    &alpha,
                    pixels.width,
                    1,
                ));
                format!(" /SMask {mask} 0 R")
            } else {
                String::new()
            };
            pdf.add(packed_pixels(
                &format!("{size} /ColorSpace /DeviceRGB{mask}"),
                &rgb,
                pixels.width,
                3,
            ))
        };
        let name = format!("Im{}", self.images.len());
        self.images.insert(name.clone(), id);
        self.image_names.insert(key.to_owned(), name.clone());
        Some(name)
    }

    /// A graphics state for these alphas and blend mode, by name.
    fn state(&mut self, pdf: &mut Pdf, fill: f32, stroke: f32, blend: BlendMode) -> String {
        // PDF's names for the blend modes are the document's.
        let blend = format!("{blend:?}");
        let (fill, stroke) = (number(fill.into()), number(stroke.into()));
        let name = format!(
            "GS{}x{}{blend}",
            fill.replace('.', "_"),
            stroke.replace('.', "_")
        );
        if !self.states.contains_key(&name) {
            let id = pdf.add(
                format!("<< /Type /ExtGState /ca {fill} /CA {stroke} /BM /{blend} >>").into_bytes(),
            );
            self.states.insert(name.clone(), id);
        }
        name
    }

    /// A shading for `gradient` in its unit square, by name.
    fn shading(&mut self, pdf: &mut Pdf, gradient: &Gradient) -> String {
        let id = shading_object(pdf, gradient, "/DeviceRGB", |s| rgb(s.color));
        let name = format!("Sh{}", self.shadings.len());
        self.shadings.insert(name.clone(), id);
        name
    }

    /// A graphics state that lets through as much as `gradient`'s stops are
    /// opaque, by name: their alphas as a grey shading, `over_box`, whose
    /// brightness is the mask. Set where the shape is drawn, so it is
    /// measured in the shape's own space.
    fn fade(&mut self, pdf: &mut Pdf, gradient: &Gradient, area: Rect, over_box: Affine) -> String {
        let greys = shading_object(pdf, gradient, "/DeviceGray", |s| {
            number(s.color.a.clamp(0.0, 1.0).into())
        });
        let mut drawing = String::new();
        transform(&mut drawing, over_box);
        drawing.push_str("/Fade sh\n");
        let form = pdf.add(packed(
            &format!(
                "/Type /XObject /Subtype /Form /BBox [{} {} {} {}] /Group << /S /Transparency /CS /DeviceGray >> /Resources << /Shading << /Fade {greys} 0 R >> >>",
                number(area.x0),
                number(area.y0),
                number(area.x1),
                number(area.y1)
            ),
            drawing.as_bytes(),
        ));
        let id = pdf.add(
            format!("<< /Type /ExtGState /SMask << /Type /Mask /S /Luminosity /G {form} 0 R >> >>")
                .into_bytes(),
        );
        let name = format!("Fade{id}");
        self.states.insert(name.clone(), id);
        name
    }
}

/// `gradient` in its unit square, each stop's colour in `space` as `value`
/// writes it.
fn shading_object(
    pdf: &mut Pdf,
    gradient: &Gradient,
    space: &str,
    value: impl Fn(&ColorStop) -> String,
) -> usize {
    let function = colour_function(&gradient.stops, value);
    let (start, end) = (gradient.start, gradient.end);
    let geometry = match gradient.kind {
        GradientKind::Linear => format!(
            "/ShadingType 2 /Coords [{} {} {} {}]",
            number(start.x),
            number(start.y),
            number(end.x),
            number(end.y)
        ),
        GradientKind::Radial => format!(
            "/ShadingType 3 /Coords [{x} {y} 0 {x} {y} {}]",
            number((end - start).hypot()),
            x = number(start.x),
            y = number(start.y)
        ),
    };
    pdf.add(
        format!("<< {geometry} /ColorSpace {space} /Function {function} /Extend [true true] >>")
            .into_bytes(),
    )
}

/// The colours from 0 to 1 along a gradient: one interpolation between
/// each pair of stops, stitched together, the ends held past the first and
/// last stops.
fn colour_function(stops: &[ColorStop], value: impl Fn(&ColorStop) -> String) -> String {
    let mut stops: Vec<ColorStop> = stops.to_vec();
    if let Some(first) = stops.first().copied()
        && first.offset > 0.0
    {
        stops.insert(
            0,
            ColorStop {
                offset: 0.0,
                ..first
            },
        );
    }
    if let Some(last) = stops.last().copied()
        && last.offset < 1.0
    {
        stops.push(ColorStop {
            offset: 1.0,
            ..last
        });
    }
    let pair = |a: &ColorStop, b: &ColorStop| {
        format!(
            "<< /FunctionType 2 /Domain [0 1] /C0 [{}] /C1 [{}] /N 1 >>",
            value(a),
            value(b)
        )
    };
    if stops.len() <= 2 {
        return pair(&stops[0], &stops[stops.len() - 1]);
    }
    let pieces: Vec<String> = stops.windows(2).map(|w| pair(&w[0], &w[1])).collect();
    // Bounds rise strictly: two stops at one offset are a hard edge, kept
    // as a step too small to see.
    let mut bounds = Vec::new();
    let mut last = 0.0f64;
    for stop in &stops[1..stops.len() - 1] {
        let at = stop.offset.clamp(0.0, 1.0).max(last + 1e-5).min(1.0);
        bounds.push(number(at));
        last = at;
    }
    let encode = vec!["0 1"; pieces.len()].join(" ");
    format!(
        "<< /FunctionType 3 /Domain [0 1] /Functions [{}] /Bounds [{}] /Encode [{encode}] >>",
        pieces.join(" "),
        bounds.join(" ")
    )
}

/// A path as PDF's path operators, curves of every kind as cubics.
fn path_ops(path: &BezPath) -> String {
    let mut out = String::new();
    let mut at = Point::ZERO;
    let mut start = Point::ZERO;
    let p = |p: Point| format!("{} {}", number(p.x), number(p.y));
    for el in path.elements() {
        let _ = match *el {
            PathEl::MoveTo(a) => {
                at = a;
                start = a;
                writeln!(out, "{} m", p(a))
            }
            PathEl::LineTo(a) => {
                at = a;
                writeln!(out, "{} l", p(a))
            }
            PathEl::QuadTo(c, a) => {
                let c1 = at + (c - at) * (2.0 / 3.0);
                let c2 = a + (c - a) * (2.0 / 3.0);
                at = a;
                writeln!(out, "{} {} {} c", p(c1), p(c2), p(a))
            }
            PathEl::CurveTo(c1, c2, a) => {
                at = a;
                writeln!(out, "{} {} {} c", p(c1), p(c2), p(a))
            }
            PathEl::ClosePath => {
                at = start;
                writeln!(out, "h")
            }
        };
    }
    out
}

fn transform(out: &mut String, affine: Affine) {
    if affine == Affine::IDENTITY {
        return;
    }
    let [a, b, c, d, e, f] = affine.as_coeffs().map(number);
    let _ = writeln!(out, "{a} {b} {c} {d} {e} {f} cm");
}

/// sRGB, 0 to 1 for each, as PDF's DeviceRGB takes it.
fn rgb(color: LinearRgba) -> String {
    let [r, g, b, _] = color.to_srgb8();
    [r, g, b].map(|c| number(f64::from(c) / 255.0)).join(" ")
}

/// A JPEG's width, height and number of colour components, from its frame
/// header; `None` if it has none.
fn jpeg_size(data: &[u8]) -> Option<(u16, u16, u8)> {
    let mut i = 2;
    while i + 9 < data.len() {
        if data[i] != 0xff {
            return None;
        }
        let marker = data[i + 1];
        let length = u16::from_be_bytes([data[i + 2], data[i + 3]]) as usize;
        // Start-of-frame markers, apart from the three that are not.
        if (0xc0..=0xcf).contains(&marker) && ![0xc4, 0xc8, 0xcc].contains(&marker) {
            let height = u16::from_be_bytes([data[i + 5], data[i + 6]]);
            let width = u16::from_be_bytes([data[i + 7], data[i + 8]]);
            return Some((width, height, data[i + 9]));
        }
        i += 2 + length;
    }
    None
}

/// A number with at most four decimals and no trailing zeros, and never "-0".
fn number(v: f64) -> String {
    let rounded = (v * 1e4).round() / 1e4;
    let rounded = if rounded == 0.0 { 0.0 } else { rounded };
    format!("{rounded}")
}
