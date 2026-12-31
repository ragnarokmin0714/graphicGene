//! The properties panel's view of the selection, and edits made through it.
//!
//! Reading: what the selected nodes have in common — the frame's position,
//! size and rotation, opacity, fill and stroke, and text's family, size,
//! line height and alignment — with `Shared::Mixed` where they differ.
//!
//! Writing: a property edit previews straight into the document and commits
//! as one journal entry, the same shape as a canvas drag. A slider dragged
//! through fifty values, or a number scrubbed across a hundred, is one undo
//! step. Every preview starts again from the state before the edit, so a
//! value dragged back to where it began leaves nothing to undo.
//!
//! Rotation reads counter-clockwise, as in Figma and Illustrator; the
//! document's y axis points down, so that is the negated maths angle.

use crate::align::{self, Distribute};
use crate::color::LinearRgba;
use crate::command::{Command, Journal};
use crate::doc::Document;
use crate::error::Result;
use crate::geom::{Affine, Point, Vec2};
use crate::gesture::Frame;
use crate::node::{
    BlendMode, Brush, Dash, Effects, LineCap, LineJoin, Node, NodeId, NodeKind, Shadow, Stack,
    StackAlign, Stroke, VectorNode,
};
use crate::paint::{ColorStop, Gradient, GradientKind, Paint};
use crate::shape::{MAX_SIDES, MIN_SIDES, Primitive};
use crate::stacks;
use crate::symbols;
use crate::text::{SpanChange, TextAlign, TextNode, TextSpan, TextStyle};

/// The smallest width or height a field can set, in document units: a frame
/// scaled to nothing could never be scaled back.
const MIN_EXTENT: f64 = 0.01;
/// A stroke added by picking a colour gets this width.
pub(crate) const DEFAULT_STROKE_WIDTH: f64 = 1.0;
/// The smallest font size a field can set, in document units.
const MIN_FONT_SIZE: f64 = 1.0;
/// The tightest line height a field can set, as a multiple of the size.
const MIN_LINE_HEIGHT: f64 = 0.5;

/// A value every selected node shares, or not.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shared<T> {
    Same(T),
    Mixed,
}

impl<T: PartialEq> Shared<T> {
    /// `None` when there are no values at all.
    fn of(mut values: impl Iterator<Item = T>) -> Option<Self> {
        let first = values.next()?;
        Some(if values.all(|v| v == first) {
            Shared::Same(first)
        } else {
            Shared::Mixed
        })
    }
}

/// What the properties panel shows for the selection.
#[derive(Debug, Clone, PartialEq)]
pub struct Properties {
    pub count: usize,
    /// The selection frame's top-left corner, in the frame's own
    /// orientation, in document units.
    pub x: f64,
    pub y: f64,
    /// The frame's edge lengths.
    pub width: f64,
    pub height: f64,
    /// Degrees, counter-clockwise, in (-180, 180]. Always 0 for several
    /// nodes, whose shared frame is axis-aligned.
    pub rotation: f64,
    pub opacity: Shared<f32>,
    pub blend_mode: Shared<BlendMode>,
    /// The drop shadow, `Same(None)` for none.
    pub shadow: Shared<Option<Shadow>>,
    /// Layer blur radius; 0 for none.
    pub blur: Shared<f64>,
    /// The fill, `Same(None)` for none. `None` when nothing selected has
    /// paint: groups only.
    pub fill: Option<Shared<Option<Paint>>>,
    /// The stroke colour, `Same(None)` for no stroke, and `None` for groups
    /// only, as for `fill`.
    pub stroke: Option<Shared<Option<LinearRgba>>>,
    /// The width of the strokes there are. `None` when nothing selected has
    /// a stroke, as for the rest of the stroke's style.
    pub stroke_width: Option<Shared<f64>>,
    pub stroke_cap: Option<Shared<LineCap>>,
    pub stroke_join: Option<Shared<LineJoin>>,
    /// Dash length and gap; 0 for a solid line.
    pub stroke_dash: Option<Shared<f64>>,
    pub stroke_gap: Option<Shared<f64>>,
    /// The brush, `Same(None)` for a plain line.
    pub stroke_brush: Option<Shared<Option<Brush>>>,
    /// What the selected text has in common; `None` when there is none.
    pub text: Option<TextProperties>,
    /// The rectangles' corner radii — top-left, top-right, bottom-right,
    /// bottom-left — when anything selected is a rectangle, drawn as one or
    /// a plain path that is one.
    pub corners: Option<[Shared<f64>; 4]>,
    /// The polygons' sides, when anything selected is a polygon.
    pub sides: Option<Shared<u32>>,
    /// The stars' points and inner radius (0 to 1), when any are selected.
    pub star_points: Option<Shared<u32>>,
    pub star_inner: Option<Shared<f64>>,
    /// How many instances the one symbol selected has, the selected ones
    /// included; `None` when anything else is selected.
    pub instances: Option<usize>,
    /// Whether the layers keep their fill and stroke for themselves, when
    /// all are shapes and texts inside symbols' instances.
    pub own_paint: Option<Shared<bool>>,
    /// Likewise their text, of the texts among them.
    pub own_text: Option<Shared<bool>>,
    /// The space between each of several layers and the next, across and
    /// down; `None` with fewer than two.
    pub gap_x: Option<Shared<f64>>,
    pub gap_y: Option<Shared<f64>>,
    /// How the selected groups lay their layers out, if they do; `None`
    /// when anything but groups is selected.
    pub stack: Option<Shared<Option<Stack>>>,
}

/// With more layers than this selected, their gaps are not looked at but
/// called mixed: the panel reads them on every frame of a drag.
const MOST_GAPS: usize = 100;

/// The gaps between `ids`, across and down, each as one if all are as wide.
fn shared_gaps(doc: &Document, ids: &[NodeId]) -> Result<[Option<Shared<f64>>; 2]> {
    if ids.len() > MOST_GAPS {
        return Ok([Some(Shared::Mixed), Some(Shared::Mixed)]);
    }
    Ok(align::gaps(doc, ids)?.map(|gaps| {
        let &first = gaps.first()?;
        Some(if gaps.iter().all(|gap| (gap - first).abs() < 1e-6) {
            Shared::Same(first)
        } else {
            Shared::Mixed
        })
    }))
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextProperties {
    pub family: Shared<String>,
    /// Character by character, spans included.
    pub size: Shared<f64>,
    pub weight: Shared<u16>,
    pub line_height: Shared<f64>,
    /// Thousandths of the size added after each character.
    pub tracking: Shared<f64>,
    pub align: Shared<TextAlign>,
    /// The boxes' fixed width, `Same(None)` when they grow with their text.
    pub width: Shared<Option<f64>>,
}

/// What a fill can be made, in the panel's terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillKind {
    Solid,
    Linear,
    Radial,
}

/// The widest blur a shadow or a layer takes, in document units.
pub const MAX_BLUR: f64 = 250.0;

/// One change the panel can make.
#[derive(Debug, Clone, PartialEq)]
pub enum Property {
    X(f64),
    Y(f64),
    /// The space between each of several layers and the next, across or
    /// down; the first stays where it is.
    Gap(Distribute, f64),
    /// The gap of the stacks there are, and where across them layers sit.
    StackGap(f64),
    StackAlign(StackAlign),
    Width(f64),
    Height(f64),
    /// Degrees, counter-clockwise.
    Rotation(f64),
    Opacity(f32),
    BlendMode(BlendMode),
    /// Give every selected layer this drop shadow, or none.
    Shadow(Option<Shadow>),
    /// Layer blur radius; 0 removes it.
    Blur(f64),
    /// Fill with one colour, or remove the fill.
    Fill(Option<LinearRgba>),
    /// Make the fills there are solid or a gradient; none are added. A
    /// colour becomes a gradient fading from it to clear, a gradient
    /// becomes its first colour, and a gradient of the other kind keeps its
    /// stops.
    FillKind(FillKind),
    /// A gradient fill's stop, by index: its colour.
    FillStopColor {
        index: usize,
        color: LinearRgba,
    },
    /// A gradient fill's stop, by index: its offset, kept between its
    /// neighbours' so the stops stay in order.
    FillStopOffset {
        index: usize,
        offset: f64,
    },
    /// A linear gradient fill's direction: degrees counter-clockwise from
    /// pointing right, in the shape's box.
    FillAngle(f64),
    /// A new stop in the middle of the widest gap, in the colour already
    /// shown there.
    AddFillStop,
    /// Remove a stop by index, if more than two would be left.
    RemoveFillStop(usize),
    /// Set or remove the whole stroke.
    Stroke(Option<Stroke>),
    /// Recolour strokes, keeping each one's width; paths without a stroke
    /// get a thin one.
    StrokeColor(LinearRgba),
    /// Re-width strokes, keeping each one's colour; paths without a stroke
    /// are left alone, as by the rest of the stroke's style.
    StrokeWidth(f64),
    StrokeCap(LineCap),
    StrokeJoin(LineJoin),
    /// The length of a dash; 0 makes the line solid. A solid line gets gaps
    /// as long as its dashes.
    StrokeDash(f64),
    /// The gap between dashes; 0 makes the line solid. A solid line gets
    /// dashes as long as its gaps.
    StrokeGap(f64),
    /// Draw the strokes with a brush, or as plain lines again.
    StrokeBrush(Option<Brush>),
    /// Text only, as are the rest.
    FontFamily(String),
    FontSize(f64),
    /// 100 to 900: 400 regular, 700 bold.
    FontWeight(u16),
    /// A fixed width for text boxes, lines breaking to fit; `None` lets
    /// them grow with their longest line again.
    TextWidth(Option<f64>),
    /// Fix each text box at the width it has now, or let it grow.
    FixedWidth(bool),
    /// A multiple of the font size.
    LineHeight(f64),
    /// Room after each character, in thousandths of its size.
    Tracking(f64),
    TextAlign(TextAlign),
    /// Rectangles' corner radius: one corner by index (top-left,
    /// top-right, bottom-right, bottom-left), or all four.
    CornerRadius {
        corner: Option<usize>,
        radius: f64,
    },
    /// Polygons' number of sides.
    Sides(u32),
    /// Stars' number of points.
    StarPoints(u32),
    /// Stars' inner corners, as a share of the outer radius.
    StarInner(f64),
}

pub fn properties(doc: &Document, ids: &[NodeId]) -> Result<Option<Properties>> {
    let Some(frame) = Frame::of(doc, ids)? else {
        return Ok(None);
    };
    let (u, v) = frame.origin();
    let top_left = frame.point_at(u, v);
    let (width, height) = frame.size();
    let rotation = if ids.len() == 1 {
        counter_clockwise_degrees(frame.angle())
    } else {
        0.0
    };
    let nodes = ids
        .iter()
        .map(|&id| doc.get(id))
        .collect::<Result<Vec<&Node>>>()?;
    let vectors: Vec<&VectorNode> = nodes
        .iter()
        .filter_map(|node| match &node.kind {
            NodeKind::Vector(vector) => Some(vector),
            _ => None,
        })
        .collect();
    let texts: Vec<&TextNode> = nodes
        .iter()
        .filter_map(|node| match &node.kind {
            NodeKind::Text(text) => Some(text),
            _ => None,
        })
        .collect();
    // A text's coloured spans are fills too.
    let fills = vectors
        .iter()
        .map(|v| v.fill.clone())
        .chain(texts.iter().flat_map(|t| {
            std::iter::once(t.fill.clone())
                .chain(t.spans.iter().filter_map(|s| s.fill.clone().map(Some)))
        }));
    let strokes = || vectors.iter().filter_map(|v| v.stroke);
    let recipes: Vec<Primitive> = vectors.iter().filter_map(|v| recipe(v)).collect();
    let radii: Vec<[f64; 4]> = recipes
        .iter()
        .filter_map(|p| match p {
            Primitive::Rect { radii, .. } => Some(*radii),
            _ => None,
        })
        .collect();
    let corners = (!radii.is_empty()).then(|| {
        [0, 1, 2, 3].map(|i| Shared::of(radii.iter().map(|r| r[i])).expect("some rectangle"))
    });
    let polygons = || {
        recipes.iter().filter_map(|p| match p {
            Primitive::Polygon { sides, .. } => Some(*sides),
            _ => None,
        })
    };
    let stars = || {
        recipes.iter().filter_map(|p| match p {
            Primitive::Star { points, inner, .. } => Some((*points, *inner)),
            _ => None,
        })
    };
    let text = (!texts.is_empty()).then(|| TextProperties {
        family: Shared::of(texts.iter().map(|t| t.style.family.clone())).expect("some text"),
        size: Shared::of(
            texts
                .iter()
                .flat_map(|t| resolved(t, |o| o.size, t.style.size)),
        )
        .unwrap_or(Shared::Same(texts[0].style.size)),
        weight: Shared::of(
            texts
                .iter()
                .flat_map(|t| resolved(t, |o| o.weight, t.style.weight)),
        )
        .unwrap_or(Shared::Same(texts[0].style.weight)),
        line_height: Shared::of(texts.iter().map(|t| t.style.line_height)).expect("some text"),
        tracking: Shared::of(texts.iter().map(|t| t.style.tracking)).expect("some text"),
        align: Shared::of(texts.iter().map(|t| t.style.align)).expect("some text"),
        width: Shared::of(texts.iter().map(|t| t.width)).expect("some text"),
    });
    let groups: Option<Vec<Option<Stack>>> = ids
        .iter()
        .map(|&id| {
            let node = doc.get(id).ok()?;
            (matches!(node.kind, NodeKind::Group(_)) && !node.common.clip).then(|| {
                stacks::stack_of(doc, id).map(|&stack| Stack {
                    origin: Point::ZERO,
                    ..stack
                })
            })
        })
        .collect();
    let [gap_x, gap_y] = shared_gaps(doc, ids)?;
    let own: Option<Vec<_>> = ids
        .iter()
        .map(|&id| {
            let text = matches!(doc.get(id).ok()?.kind, NodeKind::Text(_));
            Some((text, symbols::own_of(doc, id)?))
        })
        .collect();
    Ok(Some(Properties {
        count: ids.len(),
        x: top_left.x,
        y: top_left.y,
        width,
        height,
        rotation,
        opacity: Shared::of(nodes.iter().map(|n| n.common.opacity)).unwrap_or(Shared::Same(1.0)),
        blend_mode: Shared::of(nodes.iter().map(|n| n.common.blend_mode))
            .unwrap_or(Shared::Same(BlendMode::Normal)),
        shadow: Shared::of(nodes.iter().map(|n| n.common.effects.shadow))
            .unwrap_or(Shared::Same(None)),
        blur: Shared::of(nodes.iter().map(|n| n.common.effects.blur)).unwrap_or(Shared::Same(0.0)),
        fill: Shared::of(fills),
        stroke: Shared::of(vectors.iter().map(|v| v.stroke.map(|s| s.color))),
        stroke_width: Shared::of(strokes().map(|s| s.width)),
        stroke_cap: Shared::of(strokes().map(|s| s.cap)),
        stroke_join: Shared::of(strokes().map(|s| s.join)),
        stroke_dash: Shared::of(strokes().map(|s| s.dash.map_or(0.0, |d| d.length))),
        stroke_gap: Shared::of(strokes().map(|s| s.dash.map_or(0.0, |d| d.gap))),
        stroke_brush: Shared::of(strokes().map(|s| s.brush)),
        text,
        corners,
        sides: Shared::of(polygons()),
        star_points: Shared::of(stars().map(|(points, _)| points)),
        star_inner: Shared::of(stars().map(|(_, inner)| inner)),
        instances: match Shared::of(ids.iter().map(|&id| symbols::symbol_of(doc, id))) {
            Some(Shared::Same(Some(symbol))) => Some(
                symbols::instances(doc)
                    .iter()
                    .filter(|&&(_, s)| s == symbol)
                    .count(),
            ),
            _ => None,
        },
        gap_x,
        gap_y,
        // Where each starts is its own.
        stack: groups.and_then(|stacks| Shared::of(stacks.into_iter())),
        own_paint: own
            .as_ref()
            .and_then(|own| Shared::of(own.iter().map(|(_, own)| own.paint))),
        own_text: own.and_then(|own| {
            Shared::of(
                own.iter()
                    .filter(|(text, _)| *text)
                    .map(|(_, own)| own.text),
            )
        }),
    }))
}

/// A shape's recipe: the one it keeps, or for a plain path that is a
/// rectangle, a rectangle's — so rectangles drawn before shapes kept their
/// recipe take corner radii too.
fn recipe(vector: &VectorNode) -> Option<Primitive> {
    vector
        .primitive
        .as_deref()
        .cloned()
        .or_else(|| Primitive::infer(&vector.path))
}

/// What one selected node looked like when the edit began.
#[derive(Debug, Clone)]
struct Snapshot {
    id: NodeId,
    transform: Affine,
    opacity: f32,
    blend_mode: BlendMode,
    effects: Effects,
    kind: Look,
}

/// What an edit can change beyond the transform and opacity.
#[derive(Debug, Clone)]
enum Look {
    Other,
    Group {
        stack: Option<Stack>,
    },
    Vector {
        fill: Option<Paint>,
        stroke: Option<Stroke>,
        path: crate::geom::BezPath,
        primitive: Option<Box<Primitive>>,
    },
    Text {
        fill: Option<Paint>,
        style: TextStyle,
        spans: Vec<TextSpan>,
        width: Option<f64>,
    },
}

impl Look {
    fn of(node: &Node) -> Self {
        match &node.kind {
            // A picture has nothing to set but what every layer has.
            NodeKind::Image(_) | NodeKind::Artboard(_) => Look::Other,
            NodeKind::Group(group) => Look::Group { stack: group.stack },
            NodeKind::Vector(v) => Look::Vector {
                fill: v.fill.clone(),
                stroke: v.stroke,
                path: v.path.clone(),
                primitive: v.primitive.clone(),
            },
            NodeKind::Text(t) => Look::Text {
                fill: t.fill.clone(),
                style: t.style.clone(),
                spans: t.spans.clone(),
                width: t.width,
            },
        }
    }
}

/// An edit through the properties panel, from the first preview to its
/// commit or cancel.
#[derive(Debug, Clone)]
pub struct PropertyEdit {
    base: Vec<Snapshot>,
}

impl PropertyEdit {
    pub fn begin(doc: &Document, ids: &[NodeId]) -> Result<Self> {
        let mut base = Vec::with_capacity(ids.len());
        for &id in ids {
            let node = doc.get(id)?;
            base.push(Snapshot {
                id,
                transform: node.common.transform,
                opacity: node.common.opacity,
                blend_mode: node.common.blend_mode,
                effects: node.common.effects,
                kind: Look::of(node),
            });
        }
        Ok(Self { base })
    }

    /// Show `property` applied to the nodes as they were when the edit began.
    pub fn preview(&self, doc: &mut Document, property: Property) -> Result<()> {
        self.restore(doc)?;
        let ids: Vec<NodeId> = self.base.iter().map(|s| s.id).collect();
        apply(doc, &ids, &property)
    }

    /// Record what the previews left as one journal entry. Returns false,
    /// recording nothing, if the nodes ended where they began.
    pub fn commit(self, doc: &mut Document, journal: &mut Journal) -> Result<bool> {
        let mut commands = Vec::new();
        for snapshot in &self.base {
            let node = doc.get(snapshot.id)?;
            let id = snapshot.id;
            if node.common.transform != snapshot.transform {
                let transform = node.common.transform;
                commands.push(Command::SetTransform { id, transform });
            }
            if node.common.opacity != snapshot.opacity {
                let opacity = node.common.opacity;
                commands.push(Command::SetOpacity { id, opacity });
            }
            if node.common.blend_mode != snapshot.blend_mode {
                let blend_mode = node.common.blend_mode;
                commands.push(Command::SetBlendMode { id, blend_mode });
            }
            if node.common.effects != snapshot.effects {
                let effects = node.common.effects;
                commands.push(Command::SetEffects { id, effects });
            }
            match (&node.kind, &snapshot.kind) {
                (NodeKind::Group(group), Look::Group { stack }) if group.stack != *stack => {
                    let stack = group.stack;
                    commands.push(Command::SetStack { id, stack });
                }
                (
                    NodeKind::Vector(v),
                    Look::Vector {
                        fill,
                        stroke,
                        path,
                        primitive,
                    },
                ) => {
                    if v.fill != *fill {
                        let fill = v.fill.clone();
                        commands.push(Command::SetFill { id, fill });
                    }
                    if v.stroke != *stroke {
                        commands.push(Command::SetStroke {
                            id,
                            stroke: v.stroke,
                        });
                    }
                    if v.path != *path || v.primitive != *primitive {
                        commands.push(Command::SetShape {
                            id,
                            path: v.path.clone(),
                            primitive: v.primitive.clone(),
                        });
                    }
                }
                (
                    NodeKind::Text(t),
                    Look::Text {
                        fill,
                        style,
                        spans,
                        width,
                    },
                ) => {
                    if t.width != *width {
                        commands.push(Command::SetTextWidth { id, width: t.width });
                    }
                    if t.fill != *fill {
                        let fill = t.fill.clone();
                        commands.push(Command::SetFill { id, fill });
                    }
                    if t.style != *style {
                        let style = t.style.clone();
                        commands.push(Command::SetTextStyle { id, style });
                    }
                    if t.spans != *spans {
                        commands.push(Command::SetText {
                            id,
                            content: t.content.clone(),
                            spans: t.spans.clone(),
                        });
                    }
                }
                _ => {}
            }
        }
        self.restore(doc)?;
        if commands.is_empty() {
            return Ok(false);
        }
        journal.execute(doc, Command::Batch(commands))?;
        Ok(true)
    }

    /// Put everything back as it was before the edit.
    pub fn cancel(self, doc: &mut Document) -> Result<()> {
        self.restore(doc)
    }

    fn restore(&self, doc: &mut Document) -> Result<()> {
        for snapshot in &self.base {
            let node = doc.get_mut(snapshot.id)?;
            node.common.transform = snapshot.transform;
            node.common.opacity = snapshot.opacity;
            node.common.blend_mode = snapshot.blend_mode;
            node.common.effects = snapshot.effects;
            match (&mut node.kind, &snapshot.kind) {
                (NodeKind::Group(group), Look::Group { stack }) => group.stack = *stack,
                (
                    NodeKind::Vector(v),
                    Look::Vector {
                        fill,
                        stroke,
                        path,
                        primitive,
                    },
                ) => {
                    v.fill.clone_from(fill);
                    v.stroke = *stroke;
                    v.path.clone_from(path);
                    v.primitive.clone_from(primitive);
                }
                (
                    NodeKind::Text(t),
                    Look::Text {
                        fill,
                        style,
                        spans,
                        width,
                    },
                ) => {
                    t.width = *width;
                    t.fill.clone_from(fill);
                    t.style.clone_from(style);
                    t.spans.clone_from(spans);
                }
                _ => {}
            }
        }
        Ok(())
    }
}

fn apply(doc: &mut Document, ids: &[NodeId], property: &Property) -> Result<()> {
    match *property {
        Property::X(_)
        | Property::Y(_)
        | Property::Width(_)
        | Property::Height(_)
        | Property::Rotation(_) => {
            let Some(frame) = Frame::of(doc, ids)? else {
                return Ok(());
            };
            if let Some(delta) = frame_delta(&frame, ids.len(), property) {
                move_nodes(doc, ids, delta)?;
            }
        }
        Property::Gap(axis, gap) => {
            if gap.is_finite() {
                for (id, offset) in align::gap_moves(doc, ids, axis, gap)? {
                    move_nodes(doc, &[id], Affine::translate(offset))?;
                }
            }
        }
        Property::StackGap(gap) if !gap.is_finite() => {}
        Property::StackGap(_) | Property::StackAlign(_) => {
            for &id in ids {
                if stacks::stack_of(doc, id).is_none() {
                    continue;
                }
                if let NodeKind::Group(group) = &mut doc.get_mut(id)?.kind
                    && let Some(stack) = &mut group.stack
                {
                    match *property {
                        Property::StackGap(gap) => stack.gap = gap,
                        Property::StackAlign(align) => stack.align = align,
                        _ => {}
                    }
                }
            }
        }
        Property::Opacity(opacity) => {
            let opacity = if opacity.is_finite() {
                opacity.clamp(0.0, 1.0)
            } else {
                1.0
            };
            for &id in ids {
                doc.get_mut(id)?.common.opacity = opacity;
            }
        }
        Property::BlendMode(mode) => {
            for &id in ids {
                doc.get_mut(id)?.common.blend_mode = mode;
            }
        }
        Property::Shadow(shadow) => {
            // Within reason: a blur past this would only cost time.
            let shadow = shadow
                .filter(|s| s.x.is_finite() && s.y.is_finite())
                .map(|s| Shadow {
                    blur: if s.blur.is_finite() {
                        s.blur.clamp(0.0, MAX_BLUR)
                    } else {
                        0.0
                    },
                    ..s
                });
            for &id in ids {
                doc.get_mut(id)?.common.effects.shadow = shadow;
            }
        }
        Property::Blur(blur) => {
            let blur = if blur.is_finite() {
                blur.clamp(0.0, MAX_BLUR)
            } else {
                0.0
            };
            for &id in ids {
                doc.get_mut(id)?.common.effects.blur = blur;
            }
        }
        Property::Fill(color) => {
            let fill = color.map(Paint::Solid);
            paint(doc, ids, |v| v.fill.clone_from(&fill))?;
            text(doc, ids, |t| {
                t.fill.clone_from(&fill);
                t.clear_overrides(&SpanChange::Fill(Paint::Solid(LinearRgba::BLACK)));
            })?;
        }
        Property::FillKind(kind) => fills(doc, ids, |fill| {
            let made = match (kind, &*fill) {
                (FillKind::Solid, Paint::Solid(_)) => return,
                (FillKind::Solid, paint) => Paint::Solid(paint.first_color()),
                (FillKind::Linear, Paint::Gradient(g)) if g.kind == GradientKind::Linear => return,
                (FillKind::Radial, Paint::Gradient(g)) if g.kind == GradientKind::Radial => return,
                (_, paint) => {
                    let kind = if kind == FillKind::Linear {
                        GradientKind::Linear
                    } else {
                        GradientKind::Radial
                    };
                    Paint::Gradient(match paint {
                        Paint::Solid(color) => Gradient::fading(kind, *color),
                        Paint::Gradient(g) => Gradient::new(kind, g.stops.clone()),
                    })
                }
            };
            *fill = made;
        })?,
        Property::FillStopColor { index, color } => gradients(doc, ids, |g| {
            if let Some(stop) = g.stops.get_mut(index) {
                stop.color = color;
            }
        })?,
        Property::FillStopOffset { index, offset } if offset.is_finite() => {
            gradients(doc, ids, |g| {
                if index >= g.stops.len() {
                    return;
                }
                let low = index.checked_sub(1).map_or(0.0, |i| g.stops[i].offset);
                let high = g.stops.get(index + 1).map_or(1.0, |s| s.offset);
                g.stops[index].offset = offset.clamp(low, high);
            })?;
        }
        Property::FillAngle(degrees) if degrees.is_finite() => gradients(doc, ids, |g| {
            if g.kind == GradientKind::Linear {
                g.set_angle(degrees);
            }
        })?,
        Property::AddFillStop => gradients(doc, ids, |g| {
            let widest = (0..g.stops.len() - 1)
                .max_by(|&a, &b| {
                    let gap = |i: usize| g.stops[i + 1].offset - g.stops[i].offset;
                    gap(a).total_cmp(&gap(b))
                })
                .unwrap_or(0);
            let offset = (g.stops[widest].offset + g.stops[widest + 1].offset) / 2.0;
            let color = g.color_at(offset);
            g.stops.insert(widest + 1, ColorStop { offset, color });
        })?,
        Property::RemoveFillStop(index) => gradients(doc, ids, |g| {
            if g.stops.len() > 2 && index < g.stops.len() {
                g.stops.remove(index);
            }
        })?,
        Property::FillStopOffset { .. } | Property::FillAngle(_) => {}
        Property::Stroke(stroke) => paint(doc, ids, |v| v.stroke = stroke)?,
        Property::StrokeColor(color) => paint(doc, ids, |v| {
            v.stroke = Some(match v.stroke {
                Some(stroke) => Stroke { color, ..stroke },
                None => Stroke::solid(color, DEFAULT_STROKE_WIDTH),
            });
        })?,
        Property::StrokeWidth(width) => {
            let width = if width.is_finite() {
                width.max(0.0)
            } else {
                DEFAULT_STROKE_WIDTH
            };
            paint(doc, ids, |v| {
                if let Some(stroke) = &mut v.stroke {
                    stroke.width = width;
                }
            })?;
        }
        Property::StrokeCap(cap) => strokes(doc, ids, |s| s.cap = cap)?,
        Property::StrokeJoin(join) => strokes(doc, ids, |s| s.join = join)?,
        Property::StrokeDash(length) => {
            let length = length_or_zero(length);
            strokes(doc, ids, |s| {
                s.dash = (length > 0.0).then(|| Dash {
                    length,
                    gap: s.dash.map_or(length, |d| d.gap),
                });
            })?;
        }
        Property::StrokeGap(gap) => {
            let gap = length_or_zero(gap);
            strokes(doc, ids, |s| {
                s.dash = (gap > 0.0).then(|| Dash {
                    length: s.dash.map_or(gap, |d| d.length),
                    gap,
                });
            })?;
        }
        Property::StrokeBrush(brush) => {
            let brush = brush.map(|b| {
                let share = |v: f64| {
                    if v.is_finite() {
                        v.clamp(0.0, 1.0)
                    } else {
                        1.0
                    }
                };
                Brush {
                    roundness: share(b.roundness),
                    angle: if b.angle.is_finite() { b.angle } else { 0.0 },
                    start: share(b.start),
                    end: share(b.end),
                }
            });
            strokes(doc, ids, |s| s.brush = brush)?;
        }
        Property::FontFamily(ref family) => text(doc, ids, |t| t.style.family.clone_from(family))?,
        Property::FontSize(size) if size.is_finite() => {
            text(doc, ids, |t| {
                t.style.size = size.max(MIN_FONT_SIZE);
                t.clear_overrides(&SpanChange::Size(0.0));
            })?;
        }
        Property::TextWidth(width) => {
            let width = width.filter(|w| w.is_finite()).map(|w| w.max(1.0));
            text(doc, ids, |t| {
                if t.curve.is_none() {
                    t.width = width;
                }
            })?;
        }
        Property::FixedWidth(fixed) => text(doc, ids, |t| {
            if t.curve.is_none() {
                t.width = fixed.then(|| t.bounds().width().max(1.0));
            }
        })?,
        Property::FontWeight(weight) => text(doc, ids, |t| {
            t.style.weight = weight.clamp(100, 900);
            t.clear_overrides(&SpanChange::Weight(0));
        })?,
        Property::LineHeight(height) if height.is_finite() => {
            text(doc, ids, |t| {
                t.style.line_height = height.max(MIN_LINE_HEIGHT)
            })?;
        }
        Property::TextAlign(align) => text(doc, ids, |t| t.style.align = align)?,
        Property::Tracking(tracking) if tracking.is_finite() => {
            // Past -1000 every character would sit on the one before it.
            text(doc, ids, |t| {
                t.style.tracking = tracking.clamp(-900.0, 10_000.0)
            })?;
        }
        Property::FontSize(_) | Property::LineHeight(_) | Property::Tracking(_) => {}
        Property::CornerRadius { corner, radius } => {
            let radius = length_or_zero(radius);
            recipes(doc, ids, |p| {
                if let Primitive::Rect { radii, .. } = p {
                    match corner {
                        Some(i) if i < 4 => radii[i] = radius,
                        Some(_) => {}
                        None => *radii = [radius; 4],
                    }
                }
            })?;
        }
        Property::Sides(n) => recipes(doc, ids, |p| {
            if let Primitive::Polygon { sides, .. } = p {
                *sides = n.clamp(MIN_SIDES, MAX_SIDES);
            }
        })?,
        Property::StarPoints(n) => recipes(doc, ids, |p| {
            if let Primitive::Star { points, .. } = p {
                *points = n.clamp(MIN_SIDES, MAX_SIDES);
            }
        })?,
        Property::StarInner(share) if share.is_finite() => recipes(doc, ids, |p| {
            if let Primitive::Star { inner, .. } = p {
                *inner = share.clamp(0.0, 1.0);
            }
        })?,
        Property::StarInner(_) => {}
    }
    Ok(())
}

/// Change the shapes' recipes, and remake their paths from them. A plain
/// path that is a rectangle takes a rectangle's recipe first.
fn recipes(
    doc: &mut Document,
    ids: &[NodeId],
    mut change: impl FnMut(&mut Primitive),
) -> Result<()> {
    for &id in ids {
        let NodeKind::Vector(vector) = &doc.get(id)?.kind else {
            continue;
        };
        let Some(mut primitive) = recipe(vector) else {
            continue;
        };
        let before = primitive.clone();
        change(&mut primitive);
        if primitive == before {
            continue;
        }
        if let NodeKind::Vector(vector) = &mut doc.get_mut(id)?.kind {
            vector.path = primitive.path();
            vector.primitive = Some(Box::new(primitive));
        }
    }
    Ok(())
}

/// Change the fills there are, of shapes and text; none are added.
fn fills(doc: &mut Document, ids: &[NodeId], mut change: impl FnMut(&mut Paint)) -> Result<()> {
    for &id in ids {
        match &mut doc.get_mut(id)?.kind {
            NodeKind::Vector(VectorNode {
                fill: Some(fill), ..
            })
            | NodeKind::Text(TextNode {
                fill: Some(fill), ..
            }) => change(fill),
            _ => {}
        }
    }
    Ok(())
}

/// Change the gradient fills there are.
fn gradients(
    doc: &mut Document,
    ids: &[NodeId],
    mut change: impl FnMut(&mut Gradient),
) -> Result<()> {
    fills(doc, ids, |fill| {
        if let Paint::Gradient(gradient) = fill {
            change(gradient);
        }
    })
}

/// Change the strokes there are; paths without one are left alone.
fn strokes(doc: &mut Document, ids: &[NodeId], mut change: impl FnMut(&mut Stroke)) -> Result<()> {
    paint(doc, ids, |v| {
        if let Some(stroke) = &mut v.stroke {
            change(stroke);
        }
    })
}

/// A typed dash or gap length: negative and non-numbers count as none.
fn length_or_zero(length: f64) -> f64 {
    if length.is_finite() {
        length.max(0.0)
    } else {
        0.0
    }
}

/// The change to a span a property makes: size, weight and a solid
/// colour can be given to characters; the rest only to the whole text.
pub fn span_change(property: &Property) -> Option<SpanChange> {
    Some(match *property {
        Property::FontSize(size) if size.is_finite() => SpanChange::Size(size.max(MIN_FONT_SIZE)),
        Property::FontWeight(weight) => SpanChange::Weight(weight.clamp(100, 900)),
        Property::Fill(Some(color)) => SpanChange::Fill(Paint::Solid(color)),
        _ => return None,
    })
}

/// The values of characters `start..end` of text `id`, in place of the
/// whole text's: what the panel shows while they are selected.
pub fn of_characters(
    doc: &Document,
    id: NodeId,
    start: usize,
    end: usize,
    p: &mut Properties,
) -> Result<()> {
    let NodeKind::Text(text) = &doc.get(id)?.kind else {
        return Ok(());
    };
    let overrides = text.overrides();
    let picked = &overrides[start.min(overrides.len())..end.min(overrides.len())];
    if picked.is_empty() {
        return Ok(());
    }
    if let Some(t) = &mut p.text {
        t.size =
            Shared::of(picked.iter().map(|o| o.size.unwrap_or(text.style.size))).unwrap_or(t.size);
        t.weight = Shared::of(picked.iter().map(|o| o.weight.unwrap_or(text.style.weight)))
            .unwrap_or(t.weight);
    }
    p.fill = Shared::of(
        picked
            .iter()
            .map(|o| o.fill.clone().or_else(|| text.fill.clone())),
    );
    Ok(())
}

/// One property of each of a text's characters: its span's, else the
/// text's own.
fn resolved<T: Copy>(
    text: &TextNode,
    field: impl Fn(&crate::text::Overrides) -> Option<T>,
    own: T,
) -> Vec<T> {
    if text.spans.is_empty() {
        return vec![own];
    }
    let all: Vec<T> = text
        .overrides()
        .iter()
        .map(|o| field(o).unwrap_or(own))
        .collect();
    if all.is_empty() { vec![own] } else { all }
}

fn text(doc: &mut Document, ids: &[NodeId], mut change: impl FnMut(&mut TextNode)) -> Result<()> {
    for &id in ids {
        if let NodeKind::Text(text) = &mut doc.get_mut(id)?.kind {
            change(text);
        }
    }
    Ok(())
}

/// The document-space change a position, size or rotation field asks for,
/// or `None` for no change. No change has to be caught here: an identity
/// composed through a rotated parent comes back a few ulps off, and would
/// record an undo step for retyping a value.
fn frame_delta(frame: &Frame, count: usize, property: &Property) -> Option<Affine> {
    let (Property::X(value)
    | Property::Y(value)
    | Property::Width(value)
    | Property::Height(value)
    | Property::Rotation(value)) = *property
    else {
        return None;
    };
    if !value.is_finite() {
        return None;
    }
    let (u, v) = frame.origin();
    let top_left = frame.point_at(u, v);
    let (width, height) = frame.size();
    let delta = match *property {
        Property::X(x) => Affine::translate(Vec2::new(x - top_left.x, 0.0)),
        Property::Y(y) => Affine::translate(Vec2::new(0.0, y - top_left.y)),
        Property::Width(w) => scale_from_corner(frame, stretch(w, width)?, 1.0)?,
        Property::Height(h) => scale_from_corner(frame, 1.0, stretch(h, height)?)?,
        Property::Rotation(degrees) => {
            let current = if count == 1 {
                counter_clockwise_degrees(frame.angle())
            } else {
                0.0
            };
            // The short way round, so 360° on an unrotated node is no turn.
            let turn = (degrees - current).rem_euclid(360.0);
            let turn = if turn > 180.0 { turn - 360.0 } else { turn };
            // Counter-clockwise on screen is the negative maths angle, as y
            // points down.
            Affine::rotate_about(-turn.to_radians(), frame.point_at(0.5, 0.5))
        }
        _ => return None,
    };
    (delta != Affine::IDENTITY).then_some(delta)
}

/// The factor that takes an edge of length `old` to `new`, if it has any
/// length to scale.
fn stretch(new: f64, old: f64) -> Option<f64> {
    (old >= 1e-9).then(|| new.max(MIN_EXTENT) / old)
}

/// Scale in the frame's own space about the corner its position is read
/// from, so a rotated node keeps its corner and its angle. `None` when neither factor changes
/// anything.
fn scale_from_corner(frame: &Frame, sx: f64, sy: f64) -> Option<Affine> {
    if sx == 1.0 && sy == 1.0 {
        return None;
    }
    let (u, v) = frame.origin();
    let corner = frame.local_at(u, v).to_vec2();
    let scale =
        Affine::translate(corner) * Affine::scale_non_uniform(sx, sy) * Affine::translate(-corner);
    Some(frame.transform * scale * frame.transform.inverse())
}

/// Apply a document-space change to each node through its parent.
fn move_nodes(doc: &mut Document, ids: &[NodeId], delta: Affine) -> Result<()> {
    for &id in ids {
        let parent = doc.parent_world_transform(id)?;
        let node = doc.get_mut(id)?;
        node.common.transform = parent.inverse() * delta * parent * node.common.transform;
    }
    Ok(())
}

fn paint(
    doc: &mut Document,
    ids: &[NodeId],
    mut change: impl FnMut(&mut VectorNode),
) -> Result<()> {
    for &id in ids {
        if let NodeKind::Vector(vector) = &mut doc.get_mut(id)?.kind {
            change(vector);
        }
    }
    Ok(())
}

/// A maths angle (radians, clockwise on screen since y points down) as the
/// panel shows it: degrees, counter-clockwise, in (-180, 180], with float
/// noise and negative zero cleaned up.
fn counter_clockwise_degrees(angle: f64) -> f64 {
    let mut degrees = -angle.to_degrees();
    if degrees <= -180.0 {
        degrees += 360.0;
    } else if degrees > 180.0 {
        degrees -= 360.0;
    }
    let rounded = (degrees * 1e6).round() / 1e6;
    if rounded == 0.0 { 0.0 } else { rounded }
}
