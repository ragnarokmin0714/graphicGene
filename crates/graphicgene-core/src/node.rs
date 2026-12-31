//! The node tree.
//!
//! `NodeKind` is an enum rather than a trait object: `dyn` hurts both
//! serialization and hot-path performance, and adding `Raster` / `Component` /
//! `Text` later is a new variant plus match arms the compiler will point us at.

use serde::{Deserialize, Serialize};
use slotmap::new_key_type;

use crate::align::Distribute;
use crate::color::LinearRgba;
use crate::geom::{Affine, BezPath, Bounds, Point, Shape};
use crate::image::ImageNode;
use crate::paint::Paint;
use crate::shape::Primitive;
use crate::text::TextNode;

new_key_type! {
    /// Stable identity for a node, preserved across save/load.
    ///
    /// Components (referencing another node's subtree) and any future
    /// collaboration model both depend on this being stable.
    pub struct NodeId;
}

/// How a node composites onto what is below it: the separable and
/// non-separable modes of CSS, SVG and PDF, under the same names. Blended
/// in sRGB, as browsers blend `mix-blend-mode`, so an exported SVG looks
/// the same; see the renderer's layers for how a group blends as one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BlendMode {
    #[default]
    Normal,
    Darken,
    Multiply,
    ColorBurn,
    Lighten,
    Screen,
    ColorDodge,
    Overlay,
    SoftLight,
    HardLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl BlendMode {
    pub const ALL: [BlendMode; 16] = [
        BlendMode::Normal,
        BlendMode::Darken,
        BlendMode::Multiply,
        BlendMode::ColorBurn,
        BlendMode::Lighten,
        BlendMode::Screen,
        BlendMode::ColorDodge,
        BlendMode::Overlay,
        BlendMode::SoftLight,
        BlendMode::HardLight,
        BlendMode::Difference,
        BlendMode::Exclusion,
        BlendMode::Hue,
        BlendMode::Saturation,
        BlendMode::Color,
        BlendMode::Luminosity,
    ];

    /// The name CSS and SVG use: `color-burn`; `normal` for `Normal`.
    pub fn css(self) -> &'static str {
        match self {
            BlendMode::Normal => "normal",
            BlendMode::Darken => "darken",
            BlendMode::Multiply => "multiply",
            BlendMode::ColorBurn => "color-burn",
            BlendMode::Lighten => "lighten",
            BlendMode::Screen => "screen",
            BlendMode::ColorDodge => "color-dodge",
            BlendMode::Overlay => "overlay",
            BlendMode::SoftLight => "soft-light",
            BlendMode::HardLight => "hard-light",
            BlendMode::Difference => "difference",
            BlendMode::Exclusion => "exclusion",
            BlendMode::Hue => "hue",
            BlendMode::Saturation => "saturation",
            BlendMode::Color => "color",
            BlendMode::Luminosity => "luminosity",
        }
    }

    pub fn from_css(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mode| mode.css() == name)
    }
}

/// A drop shadow: the layer's shape, offset, blurred and in one colour,
/// drawn under it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Shadow {
    /// Document units, on the page: not turned with the layer.
    pub x: f64,
    pub y: f64,
    /// Blur radius in document units, as CSS's `box-shadow` means it: twice
    /// the Gaussian's standard deviation.
    pub blur: f64,
    pub color: LinearRgba,
}

impl Shadow {
    pub const DEFAULT: Shadow = Shadow {
        x: 0.0,
        y: 4.0,
        blur: 8.0,
        color: LinearRgba::new(0.0, 0.0, 0.0, 0.25),
    };
}

/// Effects drawn from a layer's pixels: they make it a layer of its own in
/// the renderer (see `graphicgene_render::scene`).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Effects {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<Shadow>,
    /// Layer blur radius in document units, as for a shadow; 0 for none.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub blur: f64,
}

impl Effects {
    pub fn is_none(&self) -> bool {
        self.shadow.is_none() && self.blur <= 0.0
    }

    /// How far, in document units, the effects can draw outside the layer:
    /// three standard deviations of the widest blur, plus the offset.
    pub fn reach(&self) -> f64 {
        let blur = self.blur.max(0.0) * 1.5;
        let shadow = self
            .shadow
            .map_or(0.0, |s| s.x.abs().max(s.y.abs()) + s.blur.max(0.0) * 1.5);
        blur.max(shadow)
    }
}

fn is_zero(value: &f64) -> bool {
    *value == 0.0
}

/// Fields every node has, whatever its kind.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeCommon {
    pub name: String,
    pub transform: Affine,
    pub opacity: f32,
    pub blend_mode: BlendMode,
    /// A group that is a clipping mask: its topmost child — a shape — is not
    /// drawn, and the rest are drawn only inside it, as in Illustrator.
    /// Ignored on anything but a group.
    pub clip: bool,
    #[serde(default, skip_serializing_if = "Effects::is_none")]
    pub effects: Effects,
    pub visible: bool,
    pub locked: bool,
    /// The symbol a group is an instance of, by number: its contents follow
    /// those of the others (see `symbols.rs`). Ignored on anything but a
    /// group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<u32>,
    /// What the layer keeps of its own when the instance it is in follows
    /// the others. Ignored outside an instance.
    #[serde(default, skip_serializing_if = "Own::is_none")]
    pub own: Own,
    pub parent: Option<NodeId>,
}

/// What a layer inside a symbol's instance keeps of its own: a button's
/// label, say, when every other thing about the buttons is to follow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Own {
    /// A text's characters, with the styles of its stretches.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub text: bool,
    /// Fill and stroke.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paint: bool,
}

impl Own {
    pub fn is_none(&self) -> bool {
        *self == Self::default()
    }
}

impl Default for NodeCommon {
    fn default() -> Self {
        Self {
            name: String::new(),
            transform: Affine::IDENTITY,
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            clip: false,
            effects: Effects::default(),
            visible: true,
            locked: false,
            symbol: None,
            own: Own::default(),
            parent: None,
        }
    }
}

/// How a stroke's open ends are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LineCap {
    /// Square, ending at the end point.
    #[default]
    Butt,
    Round,
    /// Square, reaching half the width past the end point.
    Square,
}

/// How a stroke turns a corner.
///
/// A miter is cut off where it would reach past four half-widths — the
/// limit tiny-skia and SVG both use by default — which is what the
/// renderer's damage rects allow for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LineJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

/// A dashed stroke: `length` of line, then `gap`, repeating from the start
/// of the path. In document units, not multiples of the width.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Dash {
    pub length: f64,
    pub gap: f64,
}

/// A brush to draw a stroke with, instead of a line as wide everywhere:
/// Illustrator's calligraphic brush and its width profiles in one. The
/// stroke's width is the nib's; its caps, joins and dashes do not apply.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Brush {
    /// The nib's short side as a share of its long one: 1 is round.
    pub roundness: f64,
    /// The way the nib's long side points, in degrees, counter-clockwise.
    pub angle: f64,
    /// The width where the path starts and where it ends, as shares of the
    /// width in the middle: 1 and 1 is as wide everywhere, 0 a point.
    pub start: f64,
    pub end: f64,
}

impl Brush {
    /// A broad pen held at 45°.
    pub const CALLIGRAPHIC: Brush = Brush {
        roundness: 0.2,
        angle: 45.0,
        start: 1.0,
        end: 1.0,
    };
    /// A round brush, coming to a point at both ends.
    pub const TAPERED: Brush = Brush {
        roundness: 1.0,
        angle: 0.0,
        start: 0.0,
        end: 0.0,
    };
}

/// A path's outline paint. The style fields are left out of the file when
/// they hold their defaults, so a plain stroke reads as it always did.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    pub color: LinearRgba,
    pub width: f64,
    #[serde(default, skip_serializing_if = "is_default")]
    pub cap: LineCap,
    #[serde(default, skip_serializing_if = "is_default")]
    pub join: LineJoin,
    /// None for a solid line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dash: Option<Dash>,
    /// None for a plain line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brush: Option<Brush>,
}

impl Stroke {
    /// A solid stroke with butt caps and miter joins.
    pub const fn solid(color: LinearRgba, width: f64) -> Self {
        Self {
            color,
            width,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            dash: None,
            brush: None,
        }
    }
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// Which parts of a path that crosses itself, or has paths inside paths,
/// are filled: SVG's `fill-rule`. With `EvenOdd` a path inside another
/// cuts a hole whichever way it runs; with `NonZero` only one that runs
/// the other way does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FillRule {
    #[default]
    NonZero,
    EvenOdd,
}

impl FillRule {
    /// Whether a point the path winds around `winding` times is filled.
    pub fn fills(self, winding: i32) -> bool {
        match self {
            FillRule::NonZero => winding != 0,
            FillRule::EvenOdd => winding % 2 != 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VectorNode {
    pub path: BezPath,
    pub fill: Option<Paint>,
    /// Written only when it is `EvenOdd`: shapes drawn here are never.
    #[serde(default, skip_serializing_if = "is_default")]
    pub fill_rule: FillRule,
    pub stroke: Option<Stroke>,
    /// What the path was made from, while it still is that: a rectangle
    /// with its corner radii, a polygon, a star. `None` for a plain path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primitive: Option<Box<Primitive>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GroupNode {
    pub children: Vec<NodeId>,
    /// Keeps the children in a row or a column (see `stacks.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<Stack>,
}

/// How a group lays its children out.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Stack {
    pub axis: Distribute,
    /// Between each child and the next, in the group's units; negative
    /// overlaps them.
    pub gap: f64,
    pub align: StackAlign,
    /// Where the first child starts, in the group's own space.
    pub origin: Point,
}

/// Where a stack's children sit across it, against the broadest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum StackAlign {
    /// Top of a row, left of a column.
    #[default]
    Start,
    Center,
    End,
}

/// The kinds of node a document can hold.
///
/// Later: `Raster` (pixel buffers), `Component` (reference + overrides).
/// Neither exists yet — see the scope rule in CLAUDE.md.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum NodeKind {
    Group(GroupNode),
    Vector(VectorNode),
    Text(TextNode),
    /// A placed picture (see `image.rs`).
    Image(ImageNode),
    /// A page the artwork is laid out on (see `Document::artboards`).
    Artboard(ArtboardNode),
}

/// An artboard: a page of `width` × `height` from its own origin, placed by
/// its transform, which only ever moves it. It draws white, under all the
/// artwork, and is what exports cut the page to. Artboards are nodes, with
/// ids and undo like any other, but sit under the document's own artboard
/// root rather than among the layers — Illustrator's artboards, laid out so
/// that they can one day hold layers, as Figma's frames do.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ArtboardNode {
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Node {
    #[serde(flatten)]
    pub common: NodeCommon,
    pub kind: NodeKind,
}

impl Node {
    pub fn group(name: impl Into<String>) -> Self {
        Self {
            common: NodeCommon {
                name: name.into(),
                ..Default::default()
            },
            kind: NodeKind::Group(GroupNode::default()),
        }
    }

    /// A path filled with one colour, or not filled; no stroke.
    pub fn vector(name: impl Into<String>, path: BezPath, fill: Option<LinearRgba>) -> Self {
        Self {
            common: NodeCommon {
                name: name.into(),
                ..Default::default()
            },
            kind: NodeKind::Vector(VectorNode {
                path,
                fill: fill.map(Paint::Solid),
                fill_rule: FillRule::NonZero,
                stroke: None,
                primitive: None,
            }),
        }
    }

    pub fn text(name: impl Into<String>, text: TextNode) -> Self {
        Self {
            common: NodeCommon {
                name: name.into(),
                ..Default::default()
            },
            kind: NodeKind::Text(text),
        }
    }

    pub fn image(name: impl Into<String>, image: ImageNode) -> Self {
        Self {
            common: NodeCommon {
                name: name.into(),
                ..Default::default()
            },
            kind: NodeKind::Image(image),
        }
    }

    pub fn artboard(name: impl Into<String>, width: f64, height: f64) -> Self {
        Self {
            common: NodeCommon {
                name: name.into(),
                ..Default::default()
            },
            kind: NodeKind::Artboard(ArtboardNode { width, height }),
        }
    }

    pub fn children(&self) -> Option<&[NodeId]> {
        match &self.kind {
            NodeKind::Group(g) => Some(&g.children),
            NodeKind::Vector(_)
            | NodeKind::Text(_)
            | NodeKind::Image(_)
            | NodeKind::Artboard(_) => None,
        }
    }

    pub fn children_mut(&mut self) -> Option<&mut Vec<NodeId>> {
        match &mut self.kind {
            NodeKind::Group(g) => Some(&mut g.children),
            NodeKind::Vector(_)
            | NodeKind::Text(_)
            | NodeKind::Image(_)
            | NodeKind::Artboard(_) => None,
        }
    }

    /// Bounds in this node's own coordinate space, before `transform`. For
    /// text, the text box; for a picture, the picture.
    pub fn local_bounds(&self) -> Option<Bounds> {
        match &self.kind {
            NodeKind::Vector(v) => Some(v.path.bounding_box()),
            NodeKind::Text(t) => Some(t.bounds()),
            NodeKind::Image(i) => Some(i.bounds()),
            NodeKind::Artboard(a) => Some(Bounds::new(0.0, 0.0, a.width, a.height)),
            NodeKind::Group(_) => None,
        }
    }
}
