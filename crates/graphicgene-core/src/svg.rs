//! SVG export.
//!
//! Core does no IO: this turns the document into SVG text, and the app layer
//! decides where it goes (a download on the web, a file on the desktop).
//!
//! The tree maps one to one — groups become `<g>`, vector nodes `<path>` —
//! and each node's transform, opacity and blend mode are written as its own
//! attributes rather than baked into coordinates, so the file stays editable
//! in other tools. Hidden nodes are left out. The file is the size of the
//! document's artboard. There is no background: the artboard's white is the
//! editor's backdrop, not part of the artwork.

use std::fmt::Write;

use crate::color::LinearRgba;
use crate::doc::Document;
use crate::error::Result;
use crate::geom::Affine;
use crate::node::{BlendMode, Effects, FillRule, LineCap, LineJoin, NodeId, NodeKind};
use crate::paint::{GradientKind, Paint};
use crate::shape::Primitive;

/// The document as an SVG file of its first artboard.
pub fn to_svg(doc: &Document) -> Result<String> {
    to_svg_of(doc, doc.primary_artboard().rect)
}

/// The document as an SVG file of `area` — an artboard, on the page: its
/// size, and a viewBox onto it, so the artwork keeps its coordinates.
/// Whatever lies outside it is still written, and simply not in view.
pub fn to_svg_of(doc: &Document, area: crate::geom::Rect) -> Result<String> {
    let (w, h) = (number(area.width()), number(area.height()));
    let (x, y) = (number(area.x0), number(area.y0));
    let mut out = String::new();
    // Writing to a String cannot fail; the results below are ignored for that reason.
    let _ = writeln!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="{x} {y} {w} {h}">"#
    );
    let mut gradients = 0;
    for &child in doc.children_of(doc.root())? {
        write_node(doc, child, 1, &mut out, &mut gradients)?;
    }
    out.push_str("</svg>\n");
    Ok(out)
}

/// Write a node and what is inside it. `gradients` counts the gradients
/// written so far, to name the next one.
fn write_node(
    doc: &Document,
    id: NodeId,
    depth: usize,
    out: &mut String,
    gradients: &mut usize,
) -> Result<()> {
    let node = doc.get(id)?;
    if !node.common.visible {
        return Ok(());
    }
    let indent = "  ".repeat(depth);

    let mut attrs = String::new();
    if !node.common.name.is_empty() {
        let _ = write!(attrs, r#" data-name="{}""#, escape(&node.common.name));
    }
    if node.common.transform != Affine::IDENTITY {
        let [a, b, c, d, e, f] = node.common.transform.as_coeffs().map(number);
        let _ = write!(attrs, r#" transform="matrix({a} {b} {c} {d} {e} {f})""#);
    }
    if node.common.opacity < 1.0 {
        let _ = write!(
            attrs,
            r#" opacity="{}""#,
            number(node.common.opacity.into())
        );
    }
    if let Some(blend) = blend_css(node.common.blend_mode) {
        let _ = write!(attrs, r#" style="mix-blend-mode:{blend}""#);
    }
    if !node.common.effects.is_none() {
        *gradients += 1;
        let filter = format!("effects-{gradients}");
        let world = doc.world_transform(id)?;
        write_filter(&node.common.effects, world, &filter, &indent, out);
        let _ = write!(attrs, r#" filter="url(#{filter})""#);
    }

    match &node.kind {
        NodeKind::Artboard(_) => {}
        NodeKind::Group(group) => {
            let mut children = &group.children[..];
            if let Some(clip) = doc.clip_child(id) {
                // A clipping mask: its topmost shape becomes a clipPath, in
                // the group's own space, as the group holds it.
                let shape = doc.get(clip)?;
                if let NodeKind::Vector(vector) = &shape.kind {
                    *gradients += 1;
                    let clip_id = format!("clip-{gradients}");
                    let mut path_attrs = String::new();
                    if shape.common.transform != Affine::IDENTITY {
                        let [a, b, c, d, e, f] = shape.common.transform.as_coeffs().map(number);
                        let _ = write!(
                            path_attrs,
                            r#" transform="matrix({a} {b} {c} {d} {e} {f})""#
                        );
                    }
                    if vector.fill_rule == FillRule::EvenOdd {
                        path_attrs.push_str(r#" clip-rule="evenodd""#);
                    }
                    let _ = writeln!(
                        out,
                        r#"{indent}<clipPath id="{clip_id}"><path d="{}"{path_attrs}/></clipPath>"#,
                        vector.path.to_svg()
                    );
                    let _ = write!(attrs, r#" clip-path="url(#{clip_id})""#);
                }
                children = &children[..children.len() - 1];
            }
            let _ = writeln!(out, "{indent}<g{attrs}>");
            for &child in children {
                write_node(doc, child, depth + 1, out, gradients)?;
            }
            let _ = writeln!(out, "{indent}</g>");
        }
        // Text goes out as its outlines: the SVG then looks the same on a
        // machine without the font.
        NodeKind::Text(text) => {
            let Some(layout) = &text.layout else {
                return Ok(());
            };
            let d = layout.path.to_svg();
            let label = escape(&text.content);
            if layout.coloured.is_empty() {
                if d.is_empty() {
                    return Ok(());
                }
                let fill = fill_attrs(text.fill.as_ref(), &indent, out, gradients);
                let _ = writeln!(
                    out,
                    r#"{indent}<path{attrs} aria-label="{label}" d="{d}"{fill}/>"#
                );
                return Ok(());
            }
            // Spans in their own colours: a path per colour, in one group
            // that carries the text's place and name.
            let _ = writeln!(out, r#"{indent}<g{attrs} aria-label="{label}">"#);
            let inner = format!("{indent}  ");
            if !d.is_empty() {
                let fill = fill_attrs(text.fill.as_ref(), &inner, out, gradients);
                let _ = writeln!(out, r#"{inner}<path d="{d}"{fill}/>"#);
            }
            for (paint, glyphs) in &layout.coloured {
                let fill = fill_attrs(Some(paint), &inner, out, gradients);
                let _ = writeln!(out, r#"{inner}<path d="{}"{fill}/>"#, glyphs.to_svg());
            }
            let _ = writeln!(out, "{indent}</g>");
        }
        // The file itself goes in, as a data URL: an SVG that names a file
        // next to it breaks when it is sent on alone.
        NodeKind::Image(image) => {
            let Some(stored) = doc.image(&image.image) else {
                return Ok(());
            };
            let _ = writeln!(
                out,
                r#"{indent}<image{attrs} width="{}" height="{}" preserveAspectRatio="none" href="data:{};base64,{}"/>"#,
                number(image.width),
                number(image.height),
                stored.mime,
                crate::image::base64::encode(&stored.data)
            );
        }
        NodeKind::Vector(vector) => {
            let d = vector.path.to_svg();
            if d.is_empty() {
                return Ok(());
            }
            // SVG has no brushes: such a stroke goes out as the shape it is.
            if let Some(stroke) = vector.stroke.filter(|s| s.brush.is_some()) {
                let accuracy = crate::stroke::drawing_accuracy(stroke.width);
                let drawn = crate::stroke::outline(&vector.path, &stroke, accuracy).to_svg();
                let inner = format!("{indent}  ");
                let _ = writeln!(out, "{indent}<g{attrs}>");
                if vector.fill.is_some() {
                    let mut fill = fill_attrs(vector.fill.as_ref(), &inner, out, gradients);
                    if vector.fill_rule == FillRule::EvenOdd {
                        fill.push_str(r#" fill-rule="evenodd""#);
                    }
                    let _ = writeln!(out, r#"{inner}<path d="{d}"{fill}/>"#);
                }
                let color = Paint::Solid(stroke.color);
                let fill = fill_attrs(Some(&color), &inner, out, gradients);
                let _ = writeln!(out, r#"{inner}<path d="{drawn}"{fill}/>"#);
                let _ = writeln!(out, "{indent}</g>");
                return Ok(());
            }
            let mut paint = fill_attrs(vector.fill.as_ref(), &indent, out, gradients);
            if vector.fill.is_some() && vector.fill_rule == FillRule::EvenOdd {
                paint.push_str(r#" fill-rule="evenodd""#);
            }
            if let Some(stroke) = vector.stroke {
                let (hex, alpha) = srgb(stroke.color);
                let _ = write!(
                    paint,
                    r#" stroke="{hex}" stroke-width="{}""#,
                    number(stroke.width)
                );
                if let Some(alpha) = alpha {
                    let _ = write!(paint, r#" stroke-opacity="{alpha}""#);
                }
                // SVG's defaults are butt caps, miter joins and a miter
                // limit of 4 — the renderer's too — so only differences go out.
                match stroke.cap {
                    LineCap::Butt => {}
                    LineCap::Round => paint.push_str(r#" stroke-linecap="round""#),
                    LineCap::Square => paint.push_str(r#" stroke-linecap="square""#),
                }
                match stroke.join {
                    LineJoin::Miter => {}
                    LineJoin::Round => paint.push_str(r#" stroke-linejoin="round""#),
                    LineJoin::Bevel => paint.push_str(r#" stroke-linejoin="bevel""#),
                }
                if let Some(dash) = stroke.dash {
                    let _ = write!(
                        paint,
                        r#" stroke-dasharray="{} {}""#,
                        number(dash.length),
                        number(dash.gap)
                    );
                }
            }
            // A rectangle whose corners agree is written as one, so other
            // programs can still change its radius.
            if let Some(Primitive::Rect { rect, radii }) = vector.primitive.as_deref()
                && radii.iter().all(|r| *r == radii[0])
            {
                let most = rect.width().min(rect.height()) / 2.0;
                let r = radii[0].clamp(0.0, most);
                let corner = if r > 0.0 {
                    format!(r#" rx="{}""#, number(r))
                } else {
                    String::new()
                };
                let _ = writeln!(
                    out,
                    r#"{indent}<rect{attrs} x="{}" y="{}" width="{}" height="{}"{corner}{paint}/>"#,
                    number(rect.x0),
                    number(rect.y0),
                    number(rect.width()),
                    number(rect.height()),
                );
                return Ok(());
            }
            let _ = writeln!(out, r#"{indent}<path{attrs} d="{d}"{paint}/>"#);
        }
    }
    Ok(())
}

/// A filter drawing `effects`. A shadow's offset and blurs are kept on the
/// page, as the renderer draws them: SVG measures a filter in the
/// element's own space, so they are taken back through its transform.
fn write_filter(effects: &Effects, world: Affine, id: &str, indent: &str, out: &mut String) {
    let [a, b, c, d, _, _] = world.as_coeffs();
    let det = a * d - b * c;
    let scale = det.abs().sqrt().max(1e-9);
    // The page's offset in the element's own space.
    let local = |x: f64, y: f64| {
        if det.abs() < 1e-12 {
            return (x, y);
        }
        ((d * x - c * y) / det, (a * y - b * x) / det)
    };
    let deviation = |blur: f64| number(blur / 2.0 / scale);
    let _ = writeln!(
        out,
        r#"{indent}<filter id="{id}" x="-100%" y="-100%" width="300%" height="300%" color-interpolation-filters="sRGB">"#
    );
    match (effects.shadow, effects.blur > 0.0) {
        (Some(shadow), false) => {
            let (hex, alpha) = srgb(shadow.color);
            let _ = writeln!(
                out,
                r#"{indent}  <feDropShadow dx="{}" dy="{}" stdDeviation="{}" flood-color="{hex}" flood-opacity="{}"/>"#,
                number(local(shadow.x, shadow.y).0),
                number(local(shadow.x, shadow.y).1),
                deviation(shadow.blur),
                alpha.unwrap_or_else(|| "1".into())
            );
        }
        (None, true) => {
            let _ = writeln!(
                out,
                r#"{indent}  <feGaussianBlur stdDeviation="{}"/>"#,
                deviation(effects.blur)
            );
        }
        (Some(shadow), true) => {
            // The shadow from the sharp shape, the shape itself blurred.
            let (hex, alpha) = srgb(shadow.color);
            let _ = writeln!(
                out,
                r#"{indent}  <feGaussianBlur in="SourceAlpha" stdDeviation="{}"/>
{indent}  <feOffset dx="{}" dy="{}" result="moved"/>
{indent}  <feFlood flood-color="{hex}" flood-opacity="{}"/>
{indent}  <feComposite in2="moved" operator="in" result="shadow"/>
{indent}  <feGaussianBlur in="SourceGraphic" stdDeviation="{}" result="blurred"/>
{indent}  <feMerge><feMergeNode in="shadow"/><feMergeNode in="blurred"/></feMerge>"#,
                deviation(shadow.blur),
                number(local(shadow.x, shadow.y).0),
                number(local(shadow.x, shadow.y).1),
                alpha.unwrap_or_else(|| "1".into()),
                deviation(effects.blur)
            );
        }
        (None, false) => {}
    }
    let _ = writeln!(out, "{indent}</filter>");
}

/// The fill attributes for a path. A gradient is written first, as a
/// definition of its own just before the path, in the shape's box
/// (`objectBoundingBox`, SVG's default), which is where the document keeps it.
fn fill_attrs(
    fill: Option<&Paint>,
    indent: &str,
    out: &mut String,
    gradients: &mut usize,
) -> String {
    match fill {
        None => r#" fill="none""#.to_owned(),
        Some(Paint::Solid(color)) => {
            let (hex, alpha) = srgb(*color);
            let opacity = alpha.map_or(String::new(), |a| format!(r#" fill-opacity="{a}""#));
            format!(r#" fill="{hex}"{opacity}"#)
        }
        Some(Paint::Gradient(gradient)) => {
            *gradients += 1;
            let id = format!("gradient-{gradients}");
            let (start, end) = (gradient.start, gradient.end);
            let (tag, geometry) = match gradient.kind {
                GradientKind::Linear => (
                    "linearGradient",
                    format!(
                        r#"x1="{}" y1="{}" x2="{}" y2="{}""#,
                        number(start.x),
                        number(start.y),
                        number(end.x),
                        number(end.y)
                    ),
                ),
                GradientKind::Radial => (
                    "radialGradient",
                    format!(
                        r#"cx="{}" cy="{}" r="{}""#,
                        number(start.x),
                        number(start.y),
                        number((end - start).hypot())
                    ),
                ),
            };
            let _ = writeln!(out, "{indent}<defs>");
            let _ = writeln!(out, r#"{indent}  <{tag} id="{id}" {geometry}>"#);
            for stop in &gradient.stops {
                let (hex, alpha) = srgb(stop.color);
                let opacity = alpha.map_or(String::new(), |a| format!(r#" stop-opacity="{a}""#));
                let _ = writeln!(
                    out,
                    r#"{indent}    <stop offset="{}" stop-color="{hex}"{opacity}/>"#,
                    number(stop.offset)
                );
            }
            let _ = writeln!(out, "{indent}  </{tag}>");
            let _ = writeln!(out, "{indent}</defs>");
            format!(r#" fill="url(#{id})""#)
        }
    }
}

/// A colour as SVG wants it: 8-bit sRGB hex, plus alpha when not opaque.
/// Lossy, as every export to 8-bit is; the document keeps linear f32.
fn srgb(color: LinearRgba) -> (String, Option<String>) {
    let [r, g, b, a] = color.to_srgb8();
    let alpha = (a < 255).then(|| number(f64::from(a) / 255.0));
    (format!("#{r:02x}{g:02x}{b:02x}"), alpha)
}

fn blend_css(mode: BlendMode) -> Option<&'static str> {
    (mode != BlendMode::Normal).then(|| mode.css())
}

/// A number with at most four decimals and no trailing zeros, and never "-0".
fn number(v: f64) -> String {
    let rounded = (v * 1e4).round() / 1e4;
    let rounded = if rounded == 0.0 { 0.0 } else { rounded };
    format!("{rounded}")
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}
