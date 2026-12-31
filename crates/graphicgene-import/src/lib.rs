//! SVG from other programs, read into graphicgene layers.
//!
//! `usvg` does the reading: it resolves CSS, `use`, units, nested `svg`
//! elements and inherited attributes into a tree of groups and paths, with
//! every shape already a path and every gradient in user space. What is left
//! here is mapping that tree onto the document model — and saying what did
//! not survive, so the page can tell the user rather than drop it silently.
//!
//! The result is in formats the core already reads: a project file, to open
//! the SVG as a document, and clipboard text, to paste it into one. So the
//! core takes no new dependency and has no new entry point; this crate is
//! built into a wasm module of its own that the page fetches only when an
//! SVG is opened or pasted (`usvg` would grow the main module by a third).

use std::sync::Arc;

use graphicgene_core::clipboard;
use graphicgene_core::color::LinearRgba;
use graphicgene_core::doc::Document;
use graphicgene_core::geom::{Affine, BezPath, Point, Rect, Shape, Size};
use graphicgene_core::image::{self, ImageNode, StoredImage};
use graphicgene_core::node::{
    BlendMode, Dash, Effects, FillRule, LineCap, LineJoin, Node, NodeId, NodeKind, Shadow, Stroke,
    VectorNode,
};
use graphicgene_core::paint::{ColorStop, Gradient, GradientKind, Paint};
use graphicgene_core::project::Project;
use serde::Serialize;

#[cfg(target_arch = "wasm32")]
mod wasm;

/// What an SVG had that the document cannot hold yet, by kind; each is left
/// out, and the page says so.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct Skipped {
    /// `<text>`: reading it needs `usvg`'s text feature, a font database
    /// and a shaper — larger than the rest of this module together.
    pub text: usize,
    /// Pictures other than PNG and JPEG (and embedded SVG, which comes in
    /// as layers).
    pub images: usize,
    #[serde(rename = "clipPaths")]
    pub clip_paths: usize,
    pub masks: usize,
    pub filters: usize,
    /// Pattern fills and strokes.
    pub patterns: usize,
}

/// An SVG read into a document of its own, on an artboard of its size.
pub struct Imported {
    pub document: Document,
    /// Its top-level layers, bottom first.
    pub layers: Vec<NodeId>,
    pub skipped: Skipped,
}

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("not an SVG this can read: {0}")]
    Svg(#[from] usvg::Error),
    #[error(transparent)]
    Core(#[from] graphicgene_core::error::CoreError),
}

/// Read `text` as SVG.
pub fn read(text: &str) -> Result<Imported, ImportError> {
    let options = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
            // An `href` naming a file is never followed: a pasted SVG must
            // not make the desktop app read whatever path it names.
            resolve_string: Box::new(|_, _| None),
        },
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_str(text, &options)?;
    let size = tree.size();
    let mut document =
        Document::with_artboard(Size::new(size.width() as f64, size.height() as f64));
    let mut skipped = Skipped {
        text: count_text(text),
        ..Skipped::default()
    };
    let root = document.root();
    let mut reader = Reader {
        document: &mut document,
        skipped: &mut skipped,
    };
    let layers = reader.children(tree.root(), Affine::IDENTITY, root)?;
    Ok(Imported {
        document,
        layers,
        skipped,
    })
}

impl Imported {
    /// The document as a project file, for `Session::load`.
    pub fn project(&self) -> Result<String, ImportError> {
        Ok(Project::new(self.document.clone()).to_json()?)
    }

    /// The layers as clipboard text, for `Session::paste`: they land where
    /// they were in the SVG, its top-left corner on the artboard's.
    pub fn clipboard(&self) -> Result<Option<String>, ImportError> {
        Ok(clipboard::copy(&self.document, &self.layers)?)
    }
}

/// What a layer is called when the SVG gave it no id.
const UNNAMED: [&str; 3] = ["Path", "Image", "Group"];

struct Reader<'a> {
    document: &'a mut Document,
    skipped: &'a mut Skipped,
}

impl Reader<'_> {
    /// `group`'s children as nodes under `parent`, each placed by `outer`
    /// and its own transform. Returns them, bottom first.
    fn children(
        &mut self,
        group: &usvg::Group,
        outer: Affine,
        parent: NodeId,
    ) -> Result<Vec<NodeId>, ImportError> {
        let mut ids = Vec::new();
        for child in group.children() {
            match child {
                usvg::Node::Group(inner) => ids.extend(self.group(inner, outer, parent)?),
                usvg::Node::Path(path) => ids.extend(self.path(path, outer, parent)?),
                usvg::Node::Image(picture) => ids.extend(self.image(picture, outer, parent)?),
                // Never made: the text feature is off (see `Skipped::text`).
                usvg::Node::Text(_) => {}
            }
        }
        Ok(ids)
    }

    /// A group with a name or an opacity of its own becomes a group layer;
    /// any other is only a transform, and its children take its place, so a
    /// file does not open as groups nested five deep. So does a named group
    /// of one: `usvg` wraps a positioned element in one and moves the
    /// element's id onto it, and the name goes back down to the element.
    fn group(
        &mut self,
        group: &usvg::Group,
        outer: Affine,
        parent: NodeId,
    ) -> Result<Vec<NodeId>, ImportError> {
        if group.mask().is_some() {
            self.skipped.masks += 1;
        }
        let transform = outer * affine(group.transform());
        let opacity = group.opacity().get();
        let blend_mode = blend_mode(group.blend_mode());
        let effects = self.effects(group.filters(), transform);
        let clip = group.clip_path();
        let plain = opacity >= 1.0
            && blend_mode == BlendMode::Normal
            && effects.is_none()
            && clip.is_none();
        // A group of one shape: what it does, the shape can do itself.
        let lone_shape = clip.is_none()
            && matches!(
                group.children(),
                [usvg::Node::Path(_) | usvg::Node::Image(_)]
            );
        if (plain && (group.id().is_empty() || group.children().len() == 1)) || lone_shape {
            let ids = self.children(group, transform, parent)?;
            if let [only] = ids.as_slice() {
                let node = self.document.get_mut(*only)?;
                if !group.id().is_empty() && UNNAMED.contains(&node.common.name.as_str()) {
                    node.common.name = group.id().to_owned();
                }
                if lone_shape && !plain {
                    node.common.opacity *= opacity;
                    node.common.blend_mode = blend_mode;
                    node.common.effects = effects;
                }
            }
            return Ok(ids);
        }
        let mut node = Node::group(if group.id().is_empty() {
            "Group"
        } else {
            group.id()
        });
        node.common.transform = transform;
        node.common.opacity = opacity;
        node.common.blend_mode = blend_mode;
        node.common.effects = effects;
        let id = self.attach(node, parent)?;
        let children = self.children(group, Affine::IDENTITY, id)?;
        if children.is_empty() {
            // Everything in it was left out: an empty group is noise.
            self.document.detach(id)?;
            return Ok(Vec::new());
        }
        if let Some(clip) = clip {
            // A clip path: its shapes, as one, on top of the group, which
            // becomes a clipping mask. A clip path clipped in turn keeps
            // only its own shape.
            if clip.clip_path().is_some() {
                self.skipped.clip_paths += 1;
            }
            let mut shape = BezPath::new();
            flatten(clip.root(), affine(clip.transform()), &mut shape);
            if shape.elements().is_empty() {
                self.skipped.clip_paths += 1;
            } else {
                self.attach(Node::vector("Clip", shape, None), id)?;
                self.document.get_mut(id)?.common.clip = true;
            }
        }
        Ok(vec![id])
    }

    fn path(
        &mut self,
        path: &usvg::Path,
        outer: Affine,
        parent: NodeId,
    ) -> Result<Option<NodeId>, ImportError> {
        if !path.is_visible() {
            return Ok(None);
        }
        let shape = bez_path(path.data());
        let bounds = shape.bounding_box();
        // SVG fills everything black unless told otherwise, lines included;
        // on a path with no area that draws nothing, and is left off rather
        // than shown in the panel as a fill.
        let fill = path
            .fill()
            .filter(|_| filled_area(&shape) > 1e-9)
            .and_then(|fill| {
                let paint = self.paint(fill.paint(), fill.opacity().get(), bounds)?;
                Some((paint, fill.rule()))
            });
        let stroke = path.stroke().and_then(|stroke| self.stroke(stroke, bounds));
        if fill.is_none() && stroke.is_none() {
            return Ok(None);
        }
        let name = if path.id().is_empty() {
            "Path"
        } else {
            path.id()
        };
        let mut node = Node::vector(name, shape, None);
        node.common.transform = outer;
        if let NodeKind::Vector(vector) = &mut node.kind {
            *vector = VectorNode {
                fill_rule: match fill.as_ref().map(|(_, rule)| *rule) {
                    Some(usvg::FillRule::EvenOdd) => FillRule::EvenOdd,
                    _ => FillRule::NonZero,
                },
                fill: fill.map(|(paint, _)| paint),
                stroke,
                ..vector.clone()
            };
        }
        Ok(Some(self.attach(node, parent)?))
    }

    /// An embedded PNG or JPEG becomes a picture layer — its pixels are
    /// the page's to decode, as for any picture loaded from a file — and an
    /// embedded SVG becomes the layers it holds. GIF and WebP are left out:
    /// a placed picture is one of the two formats every SVG reader takes.
    fn image(
        &mut self,
        picture: &usvg::Image,
        outer: Affine,
        parent: NodeId,
    ) -> Result<Option<NodeId>, ImportError> {
        if !picture.is_visible() {
            return Ok(None);
        }
        let size = picture.size();
        let (mime, data) = match picture.kind() {
            usvg::ImageKind::PNG(data) => ("image/png", data),
            usvg::ImageKind::JPEG(data) => ("image/jpeg", data),
            usvg::ImageKind::SVG(tree) => {
                let inner = tree.size();
                let fit = Affine::scale_non_uniform(
                    (size.width() / inner.width()) as f64,
                    (size.height() / inner.height()) as f64,
                );
                let ids = self.children(tree.root(), outer * fit, parent)?;
                return Ok(match ids.as_slice() {
                    [] => None,
                    [only] => Some(*only),
                    // Several: in a group, as the one picture it was.
                    _ => {
                        let group = self.attach(Node::group("Image"), parent)?;
                        for (index, id) in ids.into_iter().enumerate() {
                            self.document.detach(id)?;
                            self.document.attach(id, group, index)?;
                        }
                        Some(group)
                    }
                });
            }
            usvg::ImageKind::GIF(_) | usvg::ImageKind::WEBP(_) => {
                self.skipped.images += 1;
                return Ok(None);
            }
        };
        let Ok(pixels) = imagesize::blob_size(data) else {
            self.skipped.images += 1;
            return Ok(None);
        };
        let (width, height) = (pixels.width as f64, pixels.height as f64);
        if width <= 0.0 || height <= 0.0 {
            return Ok(None);
        }
        let key = image::key(data);
        self.document.insert_image(
            key.clone(),
            StoredImage {
                mime: mime.to_owned(),
                data: data.to_vec(),
                pixels: None,
            },
        );
        let name = if picture.id().is_empty() {
            "Image"
        } else {
            picture.id()
        };
        let mut node = Node::image(
            name,
            ImageNode {
                image: key,
                width,
                height,
            },
        );
        // The picture's pixels stretched over the box the SVG gave it.
        node.common.transform = outer
            * Affine::scale_non_uniform(size.width() as f64 / width, size.height() as f64 / height);
        Ok(Some(self.attach(node, parent)?))
    }

    /// What the document can hold of a group's filters: one drop shadow or
    /// one Gaussian blur, alone, as an effect. Anything more is left out,
    /// and counted. Filters measure in the group's space; effects on the
    /// page, so `world` takes them there.
    fn effects(&mut self, filters: &[Arc<usvg::filter::Filter>], world: Affine) -> Effects {
        use usvg::filter::Kind;
        let [a, b, c, d, _, _] = world.as_coeffs();
        let scale = (a * d - b * c).abs().sqrt();
        let mut effects = Effects::default();
        let [filter] = filters else {
            if !filters.is_empty() {
                self.skipped.filters += 1;
            }
            return effects;
        };
        match filter.primitives() {
            [only] => match only.kind() {
                Kind::GaussianBlur(blur) => {
                    let deviation = blur.std_dev_x().get().max(blur.std_dev_y().get()) as f64;
                    effects.blur = deviation * 2.0 * scale;
                }
                Kind::DropShadow(shadow) => {
                    let deviation = shadow.std_dev_x().get().max(shadow.std_dev_y().get()) as f64;
                    let (dx, dy) = (shadow.dx() as f64, shadow.dy() as f64);
                    effects.shadow = Some(Shadow {
                        x: a * dx + c * dy,
                        y: b * dx + d * dy,
                        blur: deviation * 2.0 * scale,
                        color: rgba(shadow.color(), shadow.opacity().get()),
                    });
                }
                _ => self.skipped.filters += 1,
            },
            _ => self.skipped.filters += 1,
        }
        effects
    }

    /// A fill's paint, at `opacity`. `bounds` is the path's own box, the
    /// unit square the document keeps gradients in.
    fn paint(&mut self, paint: &usvg::Paint, opacity: f32, bounds: Rect) -> Option<Paint> {
        match paint {
            usvg::Paint::Color(color) => Some(Paint::Solid(rgba(*color, opacity))),
            usvg::Paint::LinearGradient(gradient) => {
                let t = affine(gradient.transform());
                let start = t * point(gradient.x1(), gradient.y1());
                let end = t * point(gradient.x2(), gradient.y2());
                Some(self.gradient(GradientKind::Linear, start, end, gradient, opacity, bounds))
            }
            usvg::Paint::RadialGradient(gradient) => {
                // The focal point, where it differs from the centre, has no
                // counterpart: the gradient keeps its centre.
                let t = affine(gradient.transform());
                let (cx, cy) = (gradient.cx(), gradient.cy());
                let start = t * point(cx, cy);
                let end = t * point(cx + gradient.r().get(), cy);
                Some(self.gradient(GradientKind::Radial, start, end, gradient, opacity, bounds))
            }
            usvg::Paint::Pattern(_) => {
                self.skipped.patterns += 1;
                None
            }
        }
    }

    fn gradient(
        &mut self,
        kind: GradientKind,
        start: Point,
        end: Point,
        base: &usvg::BaseGradient,
        opacity: f32,
        bounds: Rect,
    ) -> Paint {
        let stops: Vec<ColorStop> = base
            .stops()
            .iter()
            .map(|stop| ColorStop {
                offset: stop.offset().get() as f64,
                color: rgba(stop.color(), stop.opacity().get() * opacity),
            })
            .collect();
        match stops.as_slice() {
            [] => Paint::Solid(LinearRgba::TRANSPARENT),
            [only] => Paint::Solid(only.color),
            _ if bounds.width() <= 0.0 || bounds.height() <= 0.0 => Paint::Solid(stops[0].color),
            _ => {
                let unit = |p: Point| {
                    Point::new(
                        (p.x - bounds.x0) / bounds.width(),
                        (p.y - bounds.y0) / bounds.height(),
                    )
                };
                Paint::Gradient(Gradient {
                    kind,
                    start: unit(start),
                    end: unit(end),
                    stops,
                })
            }
        }
    }

    /// A stroke has one colour here: a gradient's first stands in for it.
    fn stroke(&mut self, stroke: &usvg::Stroke, bounds: Rect) -> Option<Stroke> {
        let color = self
            .paint(stroke.paint(), stroke.opacity().get(), bounds)?
            .first_color();
        let dash = stroke.dasharray().and_then(|dashes| match dashes {
            [length, gap, ..] => Some(Dash {
                length: *length as f64,
                gap: *gap as f64,
            }),
            // A lone value is a dash and a gap of that length.
            [both] => Some(Dash {
                length: *both as f64,
                gap: *both as f64,
            }),
            [] => None,
        });
        Some(Stroke {
            color,
            width: stroke.width().get() as f64,
            cap: match stroke.linecap() {
                usvg::LineCap::Butt => LineCap::Butt,
                usvg::LineCap::Round => LineCap::Round,
                usvg::LineCap::Square => LineCap::Square,
            },
            join: match stroke.linejoin() {
                usvg::LineJoin::Miter | usvg::LineJoin::MiterClip => LineJoin::Miter,
                usvg::LineJoin::Round => LineJoin::Round,
                usvg::LineJoin::Bevel => LineJoin::Bevel,
            },
            dash,
            brush: None,
        })
    }

    fn attach(&mut self, node: Node, parent: NodeId) -> Result<NodeId, ImportError> {
        let id = self.document.insert_detached(node);
        let index = self.document.children_of(parent)?.len();
        self.document.attach(id, parent, index)?;
        Ok(id)
    }
}

fn affine(t: usvg::Transform) -> Affine {
    Affine::new([t.sx, t.ky, t.kx, t.sy, t.tx, t.ty].map(f64::from))
}

fn point(x: f32, y: f32) -> Point {
    Point::new(x as f64, y as f64)
}

fn rgba(color: usvg::Color, opacity: f32) -> LinearRgba {
    let mut c = LinearRgba::from_srgb8(color.red, color.green, color.blue, 255);
    c.a = opacity.clamp(0.0, 1.0);
    c
}

fn blend_mode(mode: usvg::BlendMode) -> BlendMode {
    use usvg::BlendMode as M;
    match mode {
        M::Normal => BlendMode::Normal,
        M::Multiply => BlendMode::Multiply,
        M::Screen => BlendMode::Screen,
        M::Overlay => BlendMode::Overlay,
        M::Darken => BlendMode::Darken,
        M::Lighten => BlendMode::Lighten,
        M::ColorDodge => BlendMode::ColorDodge,
        M::ColorBurn => BlendMode::ColorBurn,
        M::HardLight => BlendMode::HardLight,
        M::SoftLight => BlendMode::SoftLight,
        M::Difference => BlendMode::Difference,
        M::Exclusion => BlendMode::Exclusion,
        M::Hue => BlendMode::Hue,
        M::Saturation => BlendMode::Saturation,
        M::Color => BlendMode::Color,
        M::Luminosity => BlendMode::Luminosity,
    }
}

/// Every path in a clip path's tree, in the clip's space, into one.
fn flatten(group: &usvg::Group, outer: Affine, into: &mut BezPath) {
    let transform = outer * affine(group.transform());
    for child in group.children() {
        match child {
            usvg::Node::Group(inner) => flatten(inner, transform, into),
            usvg::Node::Path(path) => {
                let mut shape = bez_path(path.data());
                shape.apply_affine(transform);
                into.extend(shape);
            }
            _ => {}
        }
    }
}

fn bez_path(data: &usvg::tiny_skia_path::Path) -> BezPath {
    use usvg::tiny_skia_path::PathSegment;
    let p = |q: usvg::tiny_skia_path::Point| point(q.x, q.y);
    let mut path = BezPath::new();
    for segment in data.segments() {
        match segment {
            PathSegment::MoveTo(a) => path.move_to(p(a)),
            PathSegment::LineTo(a) => path.line_to(p(a)),
            PathSegment::QuadTo(a, b) => path.quad_to(p(a), p(b)),
            PathSegment::CubicTo(a, b, c) => path.curve_to(p(a), p(b), p(c)),
            PathSegment::Close => path.close_path(),
        }
    }
    path
}

/// The area a fill would cover. Fills close open subpaths with a straight
/// line; kurbo's `area` assumes they are closed already.
fn filled_area(path: &BezPath) -> f64 {
    use graphicgene_core::geom::PathEl;
    let mut closed = BezPath::new();
    let mut open = false;
    for el in path.elements() {
        match el {
            PathEl::MoveTo(_) if open => {
                closed.close_path();
                closed.push(*el);
            }
            PathEl::ClosePath => {
                open = false;
                closed.push(*el);
            }
            _ => {
                open = true;
                closed.push(*el);
            }
        }
    }
    if open {
        closed.close_path();
    }
    closed.area().abs()
}

/// `<text>` elements, counted in the source: with its text feature off,
/// `usvg` drops them without a trace.
fn count_text(text: &str) -> usize {
    text.match_indices("<text")
        .filter(|(at, _)| {
            matches!(
                text.as_bytes().get(at + 5),
                Some(b' ' | b'>' | b'\n' | b'\t' | b'\r' | b'/')
            )
        })
        .count()
}
