//! Drag gestures: move, scale and rotate the selection, draw a new shape, or
//! sweep a marquee.
//!
//! A gesture previews by writing straight into the document, bypassing the
//! journal, and commits as a single journal entry on release — so a drag made
//! of two hundred pointer events is one undo step. Cancelling puts back what
//! was there before the press.
//!
//! Nothing here knows about pointers, screens or zoom. The app layer feeds in
//! document-space points and which modifier keys are held.

use crate::color::LinearRgba;
use crate::command::{Command, Journal};
use crate::doc::Document;
use crate::error::Result;
use crate::geom::{
    Affine, BezPath, Ellipse, Point, Rect, Shape, Vec2, empty_bounds, is_empty_bounds, union,
};
use crate::guides::{self, GuideAxis, Guideline};
use crate::hit;
use crate::node::{Node, NodeId, NodeKind, Stroke};
use crate::paint::Paint;
use crate::selection::Selection;
use crate::shape::Primitive;
use crate::snap::{Guide, SnapTo, Snapper};

/// A drag shorter than this, in document units, counts as a click. Clicking
/// with a shape tool places a default-sized shape instead of a sliver.
const CLICK_SLOP: f64 = 2.0;
const DEFAULT_SHAPE_SIZE: f64 = 100.0;
/// Lines and pencil strokes are drawn this wide, in document units — as
/// the pen's are.
pub const LINE_WIDTH: f64 = 2.0;
/// A pencil stroke keeps a pointer position only this far from the last
/// one kept, in multiples of the pick distance: the rest is jitter.
const PENCIL_STEP: f64 = 0.25;
/// Shift-rotate snaps the frame's absolute angle to multiples of this.
const ROTATE_SNAP: f64 = std::f64::consts::PI / 12.0;
/// Scale factors are kept away from zero so every transform stays invertible;
/// hit-testing depends on inverting them.
const MIN_SCALE: f64 = 1e-3;

/// Modifier keys held during a drag.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    /// Constrain: axis-lock a move, keep proportions, snap rotation, draw a
    /// square or circle.
    pub shift: bool,
    /// From the centre: scale or draw around the middle instead of the
    /// opposite edge.
    pub alt: bool,
    /// Ctrl, or ⌘ on a Mac: no snapping for as long as it is held.
    pub ctrl: bool,
}

/// The box a selection is manipulated through: `rect` in frame space, mapped
/// into the document by `transform`.
///
/// A single node's frame follows the node's own rotation and scale; several
/// nodes share an axis-aligned frame around their combined bounds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub transform: Affine,
    pub rect: Rect,
}

/// How a mirrored frame counts as flipped, before its turn.
enum FrameFlip {
    /// Left to right.
    X,
    /// Top to bottom.
    Y,
}

impl Frame {
    pub fn of(doc: &Document, ids: &[NodeId]) -> Result<Option<Frame>> {
        if let [id] = ids
            && let Some(rect) = doc.get(*id)?.local_bounds()
        {
            return Ok(Some(Frame {
                transform: doc.world_transform(*id)?,
                rect,
            }));
        }
        let mut bounds = empty_bounds();
        for &id in ids {
            bounds = union(bounds, doc.world_bounds(id)?);
        }
        if is_empty_bounds(bounds) {
            return Ok(None);
        }
        Ok(Some(Frame {
            transform: Affine::IDENTITY,
            rect: bounds,
        }))
    }

    /// Frame-space point at unit coordinates: (0, 0) is the top-left corner,
    /// (1, 1) the bottom-right, (0.5, 0.5) the centre.
    pub fn local_at(&self, u: f64, v: f64) -> Point {
        Point::new(
            self.rect.x0 + u * self.rect.width(),
            self.rect.y0 + v * self.rect.height(),
        )
    }

    /// Document-space point at unit coordinates; see `local_at`.
    pub fn point_at(&self, u: f64, v: f64) -> Point {
        self.transform * self.local_at(u, v)
    }

    /// Corners in document space: top-left, top-right, bottom-right,
    /// bottom-left, in frame terms (a rotated frame's "top" may not be up).
    pub fn corners(&self) -> [Point; 4] {
        [
            self.point_at(0.0, 0.0),
            self.point_at(1.0, 0.0),
            self.point_at(1.0, 1.0),
            self.point_at(0.0, 1.0),
        ]
    }

    /// Edge lengths in document units: what a size readout shows.
    pub fn size(&self) -> (f64, f64) {
        let [top_left, top_right, _, bottom_left] = self.corners();
        (
            (top_right - top_left).hypot(),
            (bottom_left - top_left).hypot(),
        )
    }

    /// The frame's rotation in radians, clockwise on screen since the
    /// document's y axis points down: the angle of its top edge. A mirrored
    /// frame counts as flipped and then turned, whichever flip leaves the
    /// smaller turn, so a shape flipped either way still reads 0°.
    pub fn angle(&self) -> f64 {
        let [a, b, ..] = self.transform.as_coeffs();
        match self.flip() {
            Some(FrameFlip::X) => (-b).atan2(-a),
            Some(FrameFlip::Y) | None => b.atan2(a),
        }
    }

    /// Unit coordinates of the corner a position is read from: the top-left
    /// as it looks before the frame's turn, whichever of the frame's own
    /// corners a flip has put there.
    pub fn origin(&self) -> (f64, f64) {
        match self.flip() {
            Some(FrameFlip::X) => (1.0, 0.0),
            Some(FrameFlip::Y) => (0.0, 1.0),
            None => (0.0, 0.0),
        }
    }

    fn flip(&self) -> Option<FrameFlip> {
        let [a, ..] = self.transform.as_coeffs();
        (self.transform.determinant() < 0.0).then(|| {
            // Turned a quarter, give or take a rounding error, is left to right.
            if a <= 1e-9 * self.transform.determinant().abs().sqrt() {
                FrameFlip::X
            } else {
                FrameFlip::Y
            }
        })
    }

    fn then(self, delta: Affine) -> Frame {
        Frame {
            transform: delta * self.transform,
            rect: self.rect,
        }
    }
}

/// What a drag on the selection does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TransformKind {
    Move,
    /// Drag the handle at unit coordinates `(u, v)` of the frame — a corner is
    /// `(0|1, 0|1)`, an edge midpoint has one coordinate at `0.5`.
    Scale {
        u: f64,
        v: f64,
    },
    Rotate,
}

/// Which end of a gradient a drag moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradientEnd {
    /// A linear gradient's first colour; a radial one's centre.
    Start,
    /// A linear gradient's last colour; a point on a radial one's circle.
    End,
}

/// A transform finished by a drag, as Transform Again repeats it on whatever
/// is selected then: a move by the same distance, a turn by the same angle
/// about the selection's own centre, a scale by the same factors about the
/// same place on its frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Repeat {
    Move(Vec2),
    /// Radians, clockwise on screen.
    Rotate(f64),
    Scale {
        sx: f64,
        sy: f64,
        /// The fixed point, in unit coordinates of the frame.
        anchor: (f64, f64),
    },
}

impl Repeat {
    /// The document-space change that repeats this on `frame`.
    pub fn delta(self, frame: &Frame) -> Affine {
        match self {
            Repeat::Move(offset) => Affine::translate(offset),
            Repeat::Rotate(angle) => Affine::rotate_about(angle, frame.point_at(0.5, 0.5)),
            Repeat::Scale { sx, sy, anchor } => {
                let at = frame.local_at(anchor.0, anchor.1).to_vec2();
                let scale = Affine::translate(at)
                    * Affine::scale_non_uniform(sx, sy)
                    * Affine::translate(-at);
                frame.transform * scale * frame.transform.inverse()
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeKind {
    Rect,
    Ellipse,
    Polygon,
    Star,
    /// A straight line, stroked rather than filled.
    Line,
}

impl ShapeKind {
    fn name(self) -> &'static str {
        match self {
            ShapeKind::Rect => "Rectangle",
            ShapeKind::Ellipse => "Ellipse",
            ShapeKind::Polygon => "Polygon",
            ShapeKind::Star => "Star",
            ShapeKind::Line => "Line",
        }
    }

    /// The recipe a shape drawn into `rect` keeps, if it keeps one.
    fn primitive(self, rect: Rect) -> Option<Primitive> {
        match self {
            ShapeKind::Rect => Some(Primitive::rect(rect)),
            ShapeKind::Polygon => Some(Primitive::polygon(rect)),
            ShapeKind::Star => Some(Primitive::star(rect)),
            ShapeKind::Ellipse | ShapeKind::Line => None,
        }
    }

    /// The path drawn between the press and the pointer: across `rect`, or
    /// for a line from `from` to `to`.
    fn path(self, rect: Rect, from: Point, to: Point) -> BezPath {
        match self {
            ShapeKind::Ellipse => Ellipse::from_rect(rect).to_path(0.1),
            ShapeKind::Line => {
                let mut path = BezPath::new();
                path.move_to(from);
                path.line_to(to);
                path
            }
            _ => self.primitive(rect).map(|p| p.path()).unwrap_or_default(),
        }
    }

    /// Write what is drawn so far into `id`.
    fn write(
        self,
        doc: &mut Document,
        id: NodeId,
        rect: Rect,
        from: Point,
        to: Point,
    ) -> Result<()> {
        doc.write_shape(id, self.path(rect, from, to), self.primitive(rect))
    }
}

#[derive(Debug, Clone)]
enum Kind {
    Transform {
        kind: TransformKind,
        /// The frame at the press, which every update is measured against.
        frame: Frame,
        originals: Vec<Original>,
        /// The document-space change the current pointer position implies.
        delta: Affine,
        /// With snapping on: what to snap to.
        snap: Option<Snapper>,
        /// The selection's box on the page at the press, which a move snaps.
        bounds: Rect,
        /// A scale's fixed point at the last update, in unit coordinates of
        /// the frame: what Transform Again scales about.
        anchor: (f64, f64),
    },
    /// Dragging a ruler guide, new or not.
    Guideline {
        index: usize,
        /// The guides at the press, put back on cancel.
        original: Vec<Guideline>,
    },
    /// Dragging one end of a shape's gradient.
    Gradient {
        id: NodeId,
        end: GradientEnd,
        /// The fill at the press, put back on cancel.
        original: Paint,
        /// From the unit square of the shape's box to the page, and back.
        from_unit: Affine,
        to_unit: Affine,
    },
    Create {
        shape: ShapeKind,
        id: NodeId,
        snapper: Option<Snapper>,
    },
    Marquee {
        additive: bool,
    },
    /// A pencil stroke: the pointer's track, smoothed on release.
    Pencil {
        id: NodeId,
        track: Vec<Point>,
        /// The last pick distance, which the smoothing follows.
        tolerance: f64,
    },
}

/// A node's transform at the press, and its parent's world transform, which
/// together turn a document-space delta back into a local transform.
#[derive(Debug, Clone, Copy)]
struct Original {
    id: NodeId,
    local: Affine,
    parent_world: Affine,
}

/// One press-drag-release interaction.
#[derive(Debug, Clone)]
pub struct Gesture {
    kind: Kind,
    start: Point,
    current: Point,
    /// The selection at the press, restored on cancel and extended by an
    /// additive marquee.
    base: Vec<NodeId>,
    /// What the last update snapped to, to draw.
    guides: [Option<Guide>; 2],
}

impl Gesture {
    /// Start moving, scaling or rotating the selection. `None` if nothing
    /// selected has any extent to manipulate. A move snaps (see `update`)
    /// if `snapping`.
    pub fn transform(
        doc: &Document,
        selection: &Selection,
        kind: TransformKind,
        start: Point,
        snap_to: Option<SnapTo>,
    ) -> Result<Option<Gesture>> {
        let ids = selection.ids();
        let Some(frame) = Frame::of(doc, ids)? else {
            return Ok(None);
        };
        let mut bounds: Option<Rect> = None;
        for &id in ids {
            let b = doc.world_bounds(id)?;
            bounds = Some(bounds.map_or(b, |a| a.union(b)));
        }
        // Moves snap; so do scale handles on a frame square to the page,
        // whose edges run along the lines there are to catch.
        let snaps = match kind {
            TransformKind::Move => true,
            TransformKind::Scale { .. } => is_square_to_page(&frame),
            TransformKind::Rotate => false,
        };
        let snap = match snap_to {
            Some(to) if snaps => Some(Snapper::new(doc, ids, to)?),
            _ => None,
        };
        let mut originals = Vec::with_capacity(ids.len());
        for &id in ids {
            originals.push(Original {
                id,
                local: doc.get(id)?.common.transform,
                parent_world: doc.parent_world_transform(id)?,
            });
        }
        Ok(Some(Gesture {
            kind: Kind::Transform {
                kind,
                frame,
                originals,
                delta: Affine::IDENTITY,
                snap,
                bounds: bounds.unwrap_or(frame.rect),
                anchor: (0.5, 0.5),
            },
            start,
            current: start,
            base: ids.to_vec(),
            guides: [None; 2],
        }))
    }

    /// Start drawing a new shape from `start`. The node is attached right away
    /// so it renders while being drawn, but it only reaches the journal on
    /// commit, and it becomes the selection. With `snap`, a tolerance, both
    /// corners snap: the press now, the pointer as it moves.
    pub fn create(
        doc: &mut Document,
        selection: &mut Selection,
        shape: ShapeKind,
        fill: LinearRgba,
        start: Point,
        snap: Option<(SnapTo, f64)>,
    ) -> Result<Gesture> {
        let mut guides = [None; 2];
        let mut start = start;
        let snapper = match snap {
            Some((to, tolerance)) => {
                let snapper = Snapper::new(doc, &[], to)?;
                let snapped = snapper.snap_point(start, tolerance);
                start += snapped.offset;
                guides = snapped.guides;
                Some(snapper)
            }
            None => None,
        };
        let root = doc.root();
        let index = doc.children_of(root)?.len();
        let mut node = Node::vector(shape.name(), BezPath::new(), Some(fill));
        if shape == ShapeKind::Line
            && let NodeKind::Vector(vector) = &mut node.kind
        {
            vector.fill = None;
            vector.stroke = Some(Stroke::solid(fill, LINE_WIDTH));
        }
        let id = doc.insert_detached(node);
        shape.write(doc, id, Rect::from_points(start, start), start, start)?;
        doc.attach(id, root, index)?;
        let base = selection.ids().to_vec();
        selection.set([id]);
        Ok(Gesture {
            kind: Kind::Create { shape, id, snapper },
            start,
            current: start,
            base,
            guides,
        })
    }

    /// Start dragging one end of the gradient filling `id`. `None` unless it
    /// is a shape with a gradient fill and a box with some width and height.
    pub fn gradient(
        doc: &Document,
        id: NodeId,
        end: GradientEnd,
        start: Point,
    ) -> Result<Option<Gesture>> {
        let node = doc.get(id)?;
        let NodeKind::Vector(vector) = &node.kind else {
            return Ok(None);
        };
        let Some(original @ Paint::Gradient(_)) = vector.fill.clone() else {
            return Ok(None);
        };
        let Some(from_unit) = unit_to_page(doc, id)? else {
            return Ok(None);
        };
        Ok(Some(Gesture {
            kind: Kind::Gradient {
                id,
                end,
                original,
                from_unit,
                to_unit: from_unit.inverse(),
            },
            start,
            current: start,
            base: vec![id],
            guides: [None; 2],
        }))
    }

    /// Start dragging the guide at `index`, or with `None` a new one along
    /// `axis`, from a ruler. The guide is in the document while it moves;
    /// the journal hears of it on release.
    pub fn guideline(
        doc: &mut Document,
        axis: GuideAxis,
        index: Option<usize>,
        start: Point,
    ) -> Result<Option<Gesture>> {
        let original = doc.guides().to_vec();
        let index = match index {
            Some(i) if i < original.len() => i,
            Some(_) => return Ok(None),
            None => {
                let at = match axis {
                    GuideAxis::Vertical => start.x,
                    GuideAxis::Horizontal => start.y,
                };
                doc.guides_mut().push(Guideline {
                    axis,
                    at: guides::round(at),
                });
                original.len()
            }
        };
        Ok(Some(Gesture {
            kind: Kind::Guideline { index, original },
            start,
            current: start,
            base: Vec::new(),
            guides: [None; 2],
        }))
    }

    /// Finish a guide drag: keep where it went, or with `remove` — dropped
    /// back on a ruler — take it away. One undo step either way.
    pub fn commit_guideline(
        self,
        doc: &mut Document,
        journal: &mut Journal,
        remove: bool,
    ) -> Result<()> {
        let Kind::Guideline { index, original } = self.kind else {
            return Ok(());
        };
        let mut finals = doc.guides().to_vec();
        if remove && index < finals.len() {
            finals.remove(index);
        }
        *doc.guides_mut() = original.clone();
        if finals != original {
            journal.execute(doc, Command::SetGuides { guides: finals })?;
        }
        Ok(())
    }

    /// Start a pencil stroke in `color`. Like a new shape, the node renders
    /// while it is drawn and reaches the journal only on release.
    pub fn pencil(
        doc: &mut Document,
        selection: &mut Selection,
        color: LinearRgba,
        start: Point,
    ) -> Result<Gesture> {
        let root = doc.root();
        let index = doc.children_of(root)?.len();
        let mut node = Node::vector("Pencil", BezPath::new(), None);
        if let NodeKind::Vector(vector) = &mut node.kind {
            vector.stroke = Some(Stroke::solid(color, LINE_WIDTH));
            vector.path.move_to(start);
        }
        let id = doc.insert_detached(node);
        doc.attach(id, root, index)?;
        let base = selection.ids().to_vec();
        Ok(Gesture {
            kind: Kind::Pencil {
                id,
                track: vec![start],
                tolerance: 1.0,
            },
            start,
            current: start,
            base,
            guides: [None; 2],
        })
    }

    /// Start a marquee. With `additive`, what it sweeps is added to the
    /// current selection rather than replacing it.
    pub fn marquee(selection: &Selection, start: Point, additive: bool) -> Gesture {
        Gesture {
            kind: Kind::Marquee { additive },
            start,
            current: start,
            base: selection.ids().to_vec(),
            guides: [None; 2],
        }
    }

    /// Follow the pointer to `point`, previewing the result in the document.
    /// A move or a new shape snaps to lines within `tolerance` (document
    /// units) unless Ctrl is held; an axis Shift locks stays locked.
    pub fn update(
        &mut self,
        doc: &mut Document,
        selection: &mut Selection,
        point: Point,
        modifiers: Modifiers,
        tolerance: f64,
    ) -> Result<()> {
        self.current = point;
        self.guides = [None; 2];
        match &mut self.kind {
            Kind::Transform {
                kind,
                frame,
                originals,
                delta,
                snap,
                bounds,
                anchor,
            } => {
                let mut point = point;
                if let TransformKind::Scale { u, v } = *kind {
                    *anchor = if modifiers.alt {
                        (0.5, 0.5)
                    } else {
                        (1.0 - u, 1.0 - v)
                    };
                    // The dragged handle follows the pointer exactly, so
                    // snapping the pointer snaps the edge. Not while Shift
                    // keeps proportions: one axis would pull the other off.
                    if let Some(snapper) = snap
                        && !modifiers.ctrl
                        && !modifiers.shift
                    {
                        let mut snapped = snapper.snap_point(point, tolerance);
                        if is_mid(u) {
                            snapped.offset.x = 0.0;
                            snapped.guides[0] = None;
                        }
                        if is_mid(v) {
                            snapped.offset.y = 0.0;
                            snapped.guides[1] = None;
                        }
                        point += snapped.offset;
                        self.guides = snapped.guides;
                    }
                }
                *delta = transform_delta(*kind, frame, self.start, point, modifiers);
                if *kind == TransformKind::Move
                    && let Some(snapper) = snap
                    && !modifiers.ctrl
                {
                    let d = delta.translation();
                    let mut snapped = snapper.snap_box(*bounds + d, tolerance);
                    if modifiers.shift && d.x == 0.0 {
                        snapped.offset.x = 0.0;
                        snapped.guides[0] = None;
                    }
                    if modifiers.shift && d.y == 0.0 {
                        snapped.offset.y = 0.0;
                        snapped.guides[1] = None;
                    }
                    *delta = Affine::translate(d + snapped.offset);
                    self.guides = snapped.guides;
                }
                for original in originals.iter() {
                    doc.get_mut(original.id)?.common.transform = moved(original, *delta);
                }
            }
            Kind::Gradient {
                id,
                end,
                from_unit,
                to_unit,
                ..
            } => {
                let mut point = point;
                if modifiers.shift {
                    // Shift turns the gradient in steps of 45° on the page,
                    // about the end that stays put.
                    if let Some(gradient) = gradient_of(doc, *id)? {
                        let fixed = match end {
                            GradientEnd::Start => gradient.end,
                            GradientEnd::End => gradient.start,
                        };
                        let fixed = *from_unit * fixed;
                        let d = point - fixed;
                        let step = std::f64::consts::FRAC_PI_4;
                        let angle = (d.atan2() / step).round() * step;
                        point = fixed + Vec2::from_angle(angle) * d.hypot();
                    }
                }
                let at = *to_unit * point;
                if let NodeKind::Vector(vector) = &mut doc.get_mut(*id)?.kind
                    && let Some(Paint::Gradient(gradient)) = &mut vector.fill
                {
                    match end {
                        GradientEnd::Start => gradient.start = at,
                        GradientEnd::End => gradient.end = at,
                    }
                }
            }
            Kind::Create { shape, id, snapper } => {
                let mut point = point;
                if let Some(snapper) = snapper
                    && !modifiers.ctrl
                {
                    let snapped = snapper.snap_point(point, tolerance);
                    point += snapped.offset;
                    self.guides = snapped.guides;
                }
                let rect = drawn_rect(self.start, point, modifiers);
                let to = if *shape == ShapeKind::Line {
                    line_end(self.start, point, modifiers)
                } else {
                    point
                };
                let from = if *shape == ShapeKind::Line && modifiers.alt {
                    self.start - (to - self.start)
                } else {
                    self.start
                };
                shape.write(doc, *id, rect, from, to)?;
            }
            Kind::Guideline { index, .. } => {
                if let Some(guide) = doc.guides_mut().get_mut(*index) {
                    guide.at = guides::round(match guide.axis {
                        GuideAxis::Vertical => point.x,
                        GuideAxis::Horizontal => point.y,
                    });
                }
            }
            Kind::Pencil {
                id,
                track,
                tolerance: last,
            } => {
                *last = tolerance;
                let far = track
                    .last()
                    .is_none_or(|&p| (point - p).hypot() >= tolerance * PENCIL_STEP);
                if far {
                    track.push(point);
                    if let NodeKind::Vector(vector) = &mut doc.get_mut(*id)?.kind {
                        vector.path.line_to(point);
                    }
                }
            }
            Kind::Marquee { additive } => {
                let hits = hit::nodes_in_rect(doc, Rect::from_points(self.start, point))?;
                if *additive {
                    selection.set(self.base.iter().copied().chain(hits));
                } else {
                    selection.set(hits);
                }
            }
        }
        Ok(())
    }

    /// Finish the gesture as a single journal entry. Returns the new node's
    /// id when a shape was drawn.
    pub fn commit(
        self,
        doc: &mut Document,
        journal: &mut Journal,
        selection: &mut Selection,
    ) -> Result<Option<NodeId>> {
        let dragged = (self.current - self.start).hypot() >= CLICK_SLOP;
        match self.kind {
            Kind::Transform {
                originals, delta, ..
            } => {
                // Put the press-time transforms back, then apply the final
                // ones through the journal so undo records where they came from.
                for original in &originals {
                    doc.get_mut(original.id)?.common.transform = original.local;
                }
                if delta != Affine::IDENTITY {
                    let commands = originals
                        .iter()
                        .map(|original| Command::SetTransform {
                            id: original.id,
                            transform: moved(original, delta),
                        })
                        .collect();
                    journal.execute(doc, Command::Batch(commands))?;
                }
                Ok(None)
            }
            Kind::Create { shape, id, .. } => {
                if !dragged {
                    let size = (DEFAULT_SHAPE_SIZE, DEFAULT_SHAPE_SIZE);
                    let rect = Rect::from_origin_size(self.start, size);
                    let end = self.start + Vec2::new(DEFAULT_SHAPE_SIZE, 0.0);
                    shape.write(doc, id, rect, self.start, end)?;
                }
                // Re-attach through the journal: undo then detaches the node
                // and redo re-attaches the same id, path and all.
                let (parent, index) = doc.detach(id)?;
                journal.execute(doc, Command::Attach { id, parent, index })?;
                selection.set([id]);
                Ok(Some(id))
            }
            Kind::Gradient { id, original, .. } => {
                let NodeKind::Vector(vector) = &mut doc.get_mut(id)?.kind else {
                    return Ok(None);
                };
                let fill = vector.fill.replace(original.clone());
                if fill != Some(original) {
                    journal.execute(doc, Command::SetFill { id, fill })?;
                }
                Ok(None)
            }
            Kind::Guideline { .. } => {
                self.commit_guideline(doc, journal, false)?;
                Ok(None)
            }
            Kind::Pencil {
                id,
                track,
                tolerance,
            } => {
                let (parent, index) = doc.detach(id)?;
                // A click, or a scribble on one spot, draws nothing.
                let Some(path) = crate::pencil::smooth(&track, tolerance / 2.0) else {
                    selection.set(self.base);
                    return Ok(None);
                };
                doc.write_path(id, path)?;
                journal.execute(doc, Command::Attach { id, parent, index })?;
                selection.set([id]);
                Ok(Some(id))
            }
            Kind::Marquee { .. } => Ok(None),
        }
    }

    /// Abandon the gesture, leaving the document and selection as they were
    /// at the press.
    pub fn cancel(self, doc: &mut Document, selection: &mut Selection) -> Result<()> {
        match self.kind {
            Kind::Transform { originals, .. } => {
                for original in &originals {
                    doc.get_mut(original.id)?.common.transform = original.local;
                }
            }
            Kind::Create { id, .. } | Kind::Pencil { id, .. } => {
                // Left detached in the arena; save purges unreachable nodes.
                doc.detach(id)?;
            }
            Kind::Gradient { id, original, .. } => {
                if let NodeKind::Vector(vector) = &mut doc.get_mut(id)?.kind {
                    vector.fill = Some(original);
                }
            }
            Kind::Guideline { original, .. } => {
                *doc.guides_mut() = original;
                // A guide drag leaves the selection alone.
                return Ok(());
            }
            Kind::Marquee { .. } => {}
        }
        selection.set(self.base);
        Ok(())
    }

    /// How far a move has carried the selection so far, in document space;
    /// `None` for anything but a move that went somewhere.
    pub fn translation(&self) -> Option<Vec2> {
        match &self.kind {
            Kind::Transform {
                kind: TransformKind::Move,
                delta,
                ..
            } if *delta != Affine::IDENTITY => Some(delta.translation()),
            _ => None,
        }
    }

    /// Where the press was.
    pub fn start(&self) -> Point {
        self.start
    }

    /// A move of the selection (perhaps of copies Alt made of it).
    pub fn is_move(&self) -> bool {
        matches!(
            self.kind,
            Kind::Transform {
                kind: TransformKind::Move,
                ..
            }
        )
    }

    /// What Transform Again would repeat of this drag; `None` for anything
    /// but a transform that changed something.
    pub fn repeatable(&self) -> Option<Repeat> {
        let Kind::Transform {
            kind,
            frame,
            delta,
            anchor,
            ..
        } = &self.kind
        else {
            return None;
        };
        if *delta == Affine::IDENTITY {
            return None;
        }
        Some(match kind {
            TransformKind::Move => Repeat::Move(delta.translation()),
            TransformKind::Rotate => {
                let [a, b, ..] = delta.as_coeffs();
                Repeat::Rotate(b.atan2(a))
            }
            TransformKind::Scale { .. } => {
                // The factors in the frame's own terms.
                let [sx, _, _, sy, ..] =
                    (frame.transform.inverse() * *delta * frame.transform).as_coeffs();
                Repeat::Scale {
                    sx,
                    sy,
                    anchor: *anchor,
                }
            }
        })
    }

    /// Where the selection frame is right now, for drawing handles during a
    /// transform. A rotated multi-selection keeps its rotated frame for the
    /// whole drag instead of re-fitting an ever-growing axis-aligned box.
    pub fn frame(&self) -> Option<Frame> {
        match &self.kind {
            Kind::Transform { frame, delta, .. } => Some(frame.then(*delta)),
            _ => None,
        }
    }

    /// The guides for what the last update snapped to.
    pub fn guides(&self) -> [Option<Guide>; 2] {
        self.guides
    }

    /// The marquee rectangle, while one is being swept.
    pub fn marquee_rect(&self) -> Option<Rect> {
        match self.kind {
            Kind::Marquee { .. } => Some(Rect::from_points(self.start, self.current)),
            _ => None,
        }
    }

    /// A short name for the UI, e.g. to pick a cursor.
    pub fn label(&self) -> &'static str {
        match &self.kind {
            Kind::Transform { kind, .. } => match kind {
                TransformKind::Move => "move",
                TransformKind::Scale { .. } => "scale",
                TransformKind::Rotate => "rotate",
            },
            Kind::Create { .. } | Kind::Pencil { .. } => "create",
            Kind::Marquee { .. } => "marquee",
            Kind::Gradient { .. } => "gradient",
            Kind::Guideline { .. } => "guide",
        }
    }
}

/// The map from the unit square of `id`'s box — where a gradient lives — to
/// the page. `None` for a box with no width or height.
pub fn unit_to_page(doc: &Document, id: NodeId) -> Result<Option<Affine>> {
    let Some(b) = doc.get(id)?.local_bounds() else {
        return Ok(None);
    };
    if b.width() < 1e-9 || b.height() < 1e-9 {
        return Ok(None);
    }
    let unit = Affine::translate((b.x0, b.y0)) * Affine::scale_non_uniform(b.width(), b.height());
    Ok(Some(doc.world_transform(id)? * unit))
}

fn gradient_of(doc: &Document, id: NodeId) -> Result<Option<crate::paint::Gradient>> {
    Ok(match &doc.get(id)?.kind {
        NodeKind::Vector(vector) => match &vector.fill {
            Some(Paint::Gradient(gradient)) => Some(gradient.clone()),
            _ => None,
        },
        _ => None,
    })
}

/// The frame's edges run along the page's axes: not turned or skewed.
fn is_square_to_page(frame: &Frame) -> bool {
    let [_, b, c, ..] = frame.transform.as_coeffs();
    b.abs() < 1e-9 && c.abs() < 1e-9
}

/// A command that applies the document-space `delta` to each node in `ids` —
/// what arrow-key nudges use. One command, so one undo step.
pub fn world_delta_command(doc: &Document, ids: &[NodeId], delta: Affine) -> Result<Command> {
    let mut commands = Vec::with_capacity(ids.len());
    for &id in ids {
        let original = Original {
            id,
            local: doc.get(id)?.common.transform,
            parent_world: doc.parent_world_transform(id)?,
        };
        commands.push(Command::SetTransform {
            id,
            transform: moved(&original, delta),
        });
    }
    Ok(Command::Batch(commands))
}

/// The local transform that puts `original` where `delta` moves it in
/// document space.
fn moved(original: &Original, delta: Affine) -> Affine {
    original.parent_world.inverse() * delta * original.parent_world * original.local
}

fn transform_delta(
    kind: TransformKind,
    frame: &Frame,
    start: Point,
    point: Point,
    modifiers: Modifiers,
) -> Affine {
    match kind {
        TransformKind::Move => {
            let mut d = point - start;
            if modifiers.shift {
                if d.x.abs() >= d.y.abs() {
                    d.y = 0.0;
                } else {
                    d.x = 0.0;
                }
            }
            Affine::translate(d)
        }

        TransformKind::Scale { u, v } => {
            // Work in frame space, where the frame is an axis-aligned rect and
            // scaling is a plain scale about an anchor point.
            let q = frame.transform.inverse() * point;
            let handle = frame.local_at(u, v);
            let anchor = if modifiers.alt {
                frame.local_at(0.5, 0.5)
            } else {
                frame.local_at(1.0 - u, 1.0 - v)
            };
            let on_x = !is_mid(u);
            let on_y = !is_mid(v);
            let factor = |q: f64, handle: f64, anchor: f64| {
                let span = handle - anchor;
                if span.abs() < 1e-9 {
                    1.0
                } else {
                    (q - anchor) / span
                }
            };
            let mut sx = if on_x {
                factor(q.x, handle.x, anchor.x)
            } else {
                1.0
            };
            let mut sy = if on_y {
                factor(q.y, handle.y, anchor.y)
            } else {
                1.0
            };
            if modifiers.shift {
                match (on_x, on_y) {
                    (true, true) => {
                        let m = sx.abs().max(sy.abs());
                        sx = m.copysign(sx);
                        sy = m.copysign(sy);
                    }
                    (true, false) => sy = sx.abs(),
                    (false, true) => sx = sy.abs(),
                    (false, false) => {}
                }
            }
            let scale = Affine::translate(anchor.to_vec2())
                * Affine::scale_non_uniform(away_from_zero(sx), away_from_zero(sy))
                * Affine::translate(-anchor.to_vec2());
            frame.transform * scale * frame.transform.inverse()
        }

        TransformKind::Rotate => {
            let center = frame.point_at(0.5, 0.5);
            let from = (start - center).atan2();
            let to = (point - center).atan2();
            let mut angle = to - from;
            if modifiers.shift {
                let base = frame.angle();
                angle = ((base + angle) / ROTATE_SNAP).round() * ROTATE_SNAP - base;
            }
            Affine::rotate_about(angle, center)
        }
    }
}

/// Where a line drawn from `start` ends: at the pointer, or with Shift
/// the nearest step of 45° at the same length.
fn line_end(start: Point, point: Point, modifiers: Modifiers) -> Point {
    if !modifiers.shift {
        return point;
    }
    let d = point - start;
    let step = std::f64::consts::FRAC_PI_4;
    let angle = (d.atan2() / step).round() * step;
    start + Vec2::from_angle(angle) * d.hypot()
}

/// The rectangle a shape tool draws between the press and the pointer.
fn drawn_rect(start: Point, point: Point, modifiers: Modifiers) -> Rect {
    let mut d = point - start;
    if modifiers.shift {
        let side = d.x.abs().max(d.y.abs());
        d = Vec2::new(side.copysign(d.x), side.copysign(d.y));
    }
    if modifiers.alt {
        Rect::from_center_size(start, (2.0 * d.x.abs(), 2.0 * d.y.abs()))
    } else {
        Rect::from_points(start, start + d)
    }
}

fn is_mid(t: f64) -> bool {
    (t - 0.5).abs() < 1e-9
}

fn away_from_zero(s: f64) -> f64 {
    if s.abs() < MIN_SCALE {
        MIN_SCALE.copysign(s)
    } else {
        s
    }
}
