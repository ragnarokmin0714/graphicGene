//! Working on paths as a whole: flipping, cutting with the scissors and the
//! knife, joining ends, a stroke turned into a shape, and a path set off
//! from another.
//!
//! The knife and Offset Path need boolean geometry, which is a module of
//! its own (see `boolean.rs`), so they work in two steps as Pathfinder
//! does: the session says which shapes take part, on the page, and takes
//! back what the geometry made of them, as one undo step.

use kurbo::{Cap, Join, StrokeOpts};

use crate::anchors::{AnchorPath, PathHit, Subpath};
use crate::boolean::{Combine, Operand};
use crate::command::Command;
use crate::error::Result;
use crate::geom::{Affine, BezPath, Point, Shape};
use crate::gesture::{self, Frame, Modifiers};
use crate::hit;
use crate::layers;
use crate::node::{
    BlendMode, Effects, FillRule, LineCap, LineJoin, Node, NodeCommon, NodeId, NodeKind, Stroke,
};

use super::Session;

/// How far an outlined or offset curve may stray from the true one, in
/// document units: a twentieth of a pixel at 100%.
const ACCURACY: f64 = 0.05;
/// Corners reach at most this many half-widths out, as strokes' do.
const MITER_LIMIT: f64 = 4.0;

/// Which way to flip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flip {
    /// Left to right.
    Horizontal,
    /// Top to bottom.
    Vertical,
}

/// The knife's stroke while it is drawn.
#[derive(Debug, Clone, Default)]
pub(super) struct KnifeStroke {
    track: Vec<Point>,
    /// Held straight, by Alt or Shift: only the two ends count.
    straight: bool,
    tolerance: f64,
}

/// What the knife is to cut: its line and the shapes it crosses, on the
/// page.
#[derive(Debug, Clone)]
pub struct KnifeCut {
    pub line: BezPath,
    pub shapes: Vec<Operand>,
}

/// One path to offset: shapes to combine `how`, back to front — the shape
/// and a band along its edge, or the band alone for an open path.
#[derive(Debug, Clone)]
pub struct OffsetPart {
    pub id: NodeId,
    pub shapes: Vec<Operand>,
    pub how: Combine,
}

impl Session {
    /// Flip the selection about the centre of its frame, along the page's
    /// axes. One undo step; false with nothing to flip. Artboards stay.
    pub fn flip_selection(&mut self, flip: Flip) -> Result<bool> {
        self.end_interaction()?;
        self.layout()?;
        let ids: Vec<NodeId> = layers::roots(&self.document, self.selection.ids())?
            .into_iter()
            .filter(|&id| !self.document.is_artboard(id))
            .collect();
        let Some(frame) = Frame::of(&self.document, &ids)? else {
            return Ok(false);
        };
        let centre = frame.point_at(0.5, 0.5).to_vec2();
        let mirror = match flip {
            Flip::Horizontal => Affine::FLIP_X,
            Flip::Vertical => Affine::FLIP_Y,
        };
        let delta = Affine::translate(centre) * mirror * Affine::translate(-centre);
        let command = gesture::world_delta_command(&self.document, &ids, delta)?;
        self.execute(command)?;
        Ok(true)
    }

    // ---- Scissors ------------------------------------------------------------------

    /// Cut the outline under `point`: a selected shape's if one is there,
    /// else the topmost. A closed path opens; an open one becomes two
    /// layers, which end up selected. One undo step; false off any outline.
    pub fn cut_at(&mut self, point: Point, tolerance: f64) -> Result<bool> {
        self.end_interaction()?;
        let Some((id, hit)) = self.outline_under(point, tolerance)? else {
            return Ok(false);
        };
        let mut anchors = AnchorPath::from_bez(self.document.vector_path(id)?);
        let at = match hit {
            PathHit::Anchor(at) => at,
            PathHit::Segment { from, t } => anchors.split_segment(from, t),
            PathHit::Handle(..) => return Ok(false),
        };
        let one_line = anchors.subpaths.len() == 1;
        if !anchors.cut(at) {
            return Ok(false);
        }
        // Two pieces of what was one line are two layers. A path with more
        // to it — a hole — or one that clips stays the one layer it is.
        let pieces = if one_line && !self.clips(id)? {
            anchors
                .subpaths
                .drain(..)
                .map(|sub| {
                    AnchorPath {
                        subpaths: vec![sub],
                    }
                    .to_bez()
                })
                .collect()
        } else {
            vec![anchors.to_bez()]
        };
        let (commands, ids) = self.replace_path(id, pieces)?;
        self.execute(Command::Batch(commands))?;
        self.selection.set(ids);
        self.hover = None;
        Ok(true)
    }

    /// The shape the scissors would cut at `point`.
    pub(super) fn outline_under(
        &self,
        point: Point,
        tolerance: f64,
    ) -> Result<Option<(NodeId, PathHit)>> {
        if !self.selection_locked()? {
            for &id in self.selection.ids().iter().rev() {
                if self.document.is_attached(id)
                    && let Some(found) = hit::outline_at(&self.document, id, point, tolerance)?
                {
                    return Ok(Some(found));
                }
            }
        }
        hit::outline_at(&self.document, self.document.root(), point, tolerance)
    }

    // ---- Joining -------------------------------------------------------------------

    /// Join open ends, as Illustrator's Join: one open path is closed;
    /// several become one, each joined to the nearest end of what there is
    /// so far. Ends that meet become one anchor, others get a straight
    /// line. The topmost keeps its place and look. One undo step; false
    /// without an open path, or with anything else selected.
    pub fn join_paths(&mut self) -> Result<bool> {
        self.end_interaction()?;
        let ids = layers::roots(&self.document, self.selection.ids())?;
        let mut open: Vec<(NodeId, Subpath)> = Vec::with_capacity(ids.len());
        for &id in &ids {
            let NodeKind::Vector(vector) = &self.document.get(id)?.kind else {
                return Ok(false);
            };
            let mut anchors = AnchorPath::from_bez(&vector.path);
            anchors.apply_affine(self.document.world_transform(id)?);
            let mut subpaths = anchors.subpaths;
            match (subpaths.pop(), subpaths.is_empty()) {
                (Some(sub), true) if !sub.closed && sub.anchors.len() >= 2 => open.push((id, sub)),
                _ => return Ok(false),
            }
        }
        let Some((top, mut line)) = open.pop() else {
            return Ok(false);
        };
        let mut commands = Vec::new();
        if open.is_empty() && !line.close() {
            return Ok(false);
        }
        while !open.is_empty() {
            let (start, end) = ends(&line);
            // Which path, by which of its ends, to which of ours.
            let mut best = (0, false, false, f64::INFINITY);
            for (i, (_, other)) in open.iter().enumerate() {
                let (first, last) = ends(other);
                for (ours, at_start) in [(end, false), (start, true)] {
                    for (theirs, by_last) in [(first, false), (last, true)] {
                        let d = (theirs - ours).hypot();
                        if d < best.3 {
                            best = (i, at_start, by_last, d);
                        }
                    }
                }
            }
            let (i, at_start, by_last, _) = best;
            let (id, other) = open.remove(i);
            commands.push(Command::Detach { id });
            line = if at_start {
                let other = if by_last { other } else { other.reversed() };
                other.joined(line)
            } else {
                let other = if by_last { other.reversed() } else { other };
                line.joined(other)
            };
        }
        let mut path = AnchorPath {
            subpaths: vec![line],
        }
        .to_bez();
        path.apply_affine(self.document.world_transform(top)?.inverse());
        commands.push(Command::SetPath { id: top, path });
        self.execute(Command::Batch(commands))?;
        self.selection.set([top]);
        Ok(true)
    }

    // ---- Outlining strokes ---------------------------------------------------------

    /// Turn the selected shapes' strokes into shapes filled with their
    /// colour, as Illustrator's Outline Stroke. A shape with a fill as well
    /// becomes a group of the two. Nothing looks different; one undo step,
    /// false without a stroke.
    pub fn outline_strokes(&mut self) -> Result<bool> {
        self.end_interaction()?;
        let mut commands = Vec::new();
        let mut selected: Vec<NodeId> = self.selection.ids().to_vec();
        for id in self.shapes_selected()? {
            let node = self.document.get(id)?;
            let NodeKind::Vector(vector) = &node.kind else {
                continue;
            };
            let Some(stroke) = vector.stroke.filter(|s| s.width > 0.0) else {
                continue;
            };
            let scale = self
                .document
                .world_transform(id)?
                .determinant()
                .abs()
                .sqrt();
            let outline = stroked(&vector.path, &stroke, ACCURACY / scale.max(1e-9));
            if outline.elements().is_empty() {
                continue;
            }
            let mut line = Node::vector("Stroke", outline, Some(stroke.color));
            let common = NodeCommon {
                parent: None,
                ..node.common.clone()
            };
            let became = if vector.fill.is_none() {
                line.common = common;
                self.document.insert_detached(line)
            } else {
                let mut fill = Node::vector("Fill", vector.path.clone(), None);
                if let NodeKind::Vector(shape) = &mut fill.kind {
                    shape.fill = vector.fill.clone();
                    shape.fill_rule = vector.fill_rule;
                    shape.primitive = vector.primitive.clone();
                }
                let mut group = Node::group("");
                group.common = common;
                // One shape's fill and stroke each take its opacity; a
                // group's children take it together. Only with effects,
                // which draw the shape as one picture, is that the same.
                if group.common.effects == Effects::default() {
                    for part in [&mut fill, &mut line] {
                        part.common.opacity = group.common.opacity;
                        part.common.blend_mode = group.common.blend_mode;
                    }
                    group.common.opacity = 1.0;
                    group.common.blend_mode = BlendMode::Normal;
                }
                let group = self.document.insert_detached(group);
                for (i, part) in [fill, line].into_iter().enumerate() {
                    let part = self.document.insert_detached(part);
                    self.document.attach(part, group, i)?;
                }
                group
            };
            let (parent, index) = self.place_of(id)?;
            commands.push(Command::Detach { id });
            commands.push(Command::Attach {
                id: became,
                parent,
                index,
            });
            for s in &mut selected {
                if *s == id {
                    *s = became;
                }
            }
        }
        if !self.execute_all(commands)? {
            return Ok(false);
        }
        self.selection.set(selected);
        self.hover = None;
        Ok(true)
    }

    // ---- Offset Path ---------------------------------------------------------------

    /// What Offset Path is to combine for each selected shape, to set a path
    /// `distance` outside it — inside, when negative. An open path without
    /// a fill gets one all round it.
    pub fn offset_operands(&self, distance: f64) -> Result<Vec<OffsetPart>> {
        let mut parts = Vec::new();
        if !distance.is_finite() || distance == 0.0 {
            return Ok(parts);
        }
        for id in self.shapes_selected()? {
            let NodeKind::Vector(vector) = &self.document.get(id)?.kind else {
                continue;
            };
            let Some(path) = self.outline(id)? else {
                continue;
            };
            let encloses = vector.fill.is_some() || is_closed(&vector.path);
            let edge = if encloses {
                closed(&path)
            } else {
                path.clone()
            };
            let style = kurbo::Stroke::new(2.0 * distance.abs())
                .with_caps(Cap::Butt)
                .with_join(Join::Miter)
                .with_miter_limit(MITER_LIMIT);
            let band = Operand {
                id,
                path: kurbo::stroke(edge, &style, &StrokeOpts::default(), ACCURACY),
                even_odd: false,
            };
            let shape = Operand {
                id,
                path,
                even_odd: vector.fill_rule == FillRule::EvenOdd,
            };
            parts.push(OffsetPart {
                id,
                shapes: if encloses {
                    vec![shape, band]
                } else {
                    vec![band]
                },
                how: if encloses && distance < 0.0 {
                    Combine::MinusFront
                } else {
                    Combine::Unite
                },
            });
        }
        Ok(parts)
    }

    /// Put the offset paths in, on the page, each with its original's look:
    /// behind it when set outside (`distance` positive), in front when
    /// inside. They become the selection. One undo step; false with none.
    pub fn place_offsets(&mut self, distance: f64, made: Vec<(NodeId, BezPath)>) -> Result<bool> {
        self.end_interaction()?;
        let mut commands = Vec::new();
        let mut ids = Vec::new();
        for (id, path) in self.back_to_front(made)?.into_iter().rev() {
            if path.elements().is_empty() {
                continue;
            }
            let (parent, index) = self.place_of(id)?;
            let new = self.copy_with_path(id, path)?;
            commands.push(Command::Attach {
                id: new,
                parent,
                index: if distance < 0.0 { index + 1 } else { index },
            });
            ids.push(new);
        }
        if !self.execute_all(commands)? {
            return Ok(false);
        }
        self.selection.set(ids);
        Ok(true)
    }

    // ---- Knife ---------------------------------------------------------------------

    pub(super) fn knife_press(&mut self, point: Point, modifiers: Modifiers, tolerance: f64) {
        self.knife = Some(KnifeStroke {
            track: vec![point],
            straight: modifiers.alt || modifiers.shift,
            tolerance,
        });
    }

    pub(super) fn knife_drag(&mut self, point: Point, modifiers: Modifiers) {
        let Some(knife) = &mut self.knife else {
            return;
        };
        knife.straight = modifiers.alt || modifiers.shift;
        if knife.straight {
            let start = knife.track[0];
            let end = if modifiers.shift {
                crate::anchors::constrain_45(start, point)
            } else {
                point
            };
            knife.track.truncate(1);
            knife.track.push(end);
        } else if knife
            .track
            .last()
            .is_none_or(|last| (*last - point).hypot() >= knife.tolerance / 4.0)
        {
            knife.track.push(point);
        }
    }

    /// The knife let go: its stroke waits for `take_knife_cut`. A click cuts
    /// nothing.
    pub(super) fn knife_release(&mut self) {
        let Some(knife) = self.knife.take() else {
            return;
        };
        let long = knife
            .track
            .iter()
            .any(|p| (*p - knife.track[0]).hypot() > knife.tolerance);
        if long {
            self.knife_cut = crate::pencil::smooth(&knife.track, knife.tolerance / 4.0);
        }
    }

    pub(super) fn knife_cancel(&mut self) {
        self.knife = None;
    }

    /// The knife's stroke so far, to draw over the artwork.
    pub(super) fn knife_line(&self) -> Option<BezPath> {
        let mut points = self.knife.as_ref()?.track.iter();
        let mut path = BezPath::new();
        path.move_to(*points.next()?);
        points.for_each(|p| path.line_to(*p));
        Some(path)
    }

    /// Whether the knife was used and nothing has been cut yet.
    pub fn knife_waiting(&self) -> bool {
        self.knife_cut.is_some()
    }

    /// What the knife's last stroke is to cut, once: the shapes selected, or
    /// with none selected every one on the canvas, of those it reaches.
    /// Only shapes that enclose something are cut — lines are for the
    /// scissors. `None` when it reached nothing.
    pub fn take_knife_cut(&mut self) -> Result<Option<KnifeCut>> {
        let Some(line) = self.knife_cut.take() else {
            return Ok(None);
        };
        let ids = if self.selection.is_empty() {
            self.shapes_in(
                self.document.children_of(self.document.root())?.to_vec(),
                true,
            )?
        } else if self.selection_locked()? {
            Vec::new()
        } else {
            self.shapes_in(self.selection.ids().to_vec(), true)?
        };
        let reach = line.bounding_box();
        let mut shapes = Vec::new();
        for id in ids {
            let NodeKind::Vector(vector) = &self.document.get(id)?.kind else {
                continue;
            };
            let Some(path) = self.outline(id)? else {
                continue;
            };
            if (vector.fill.is_some() || is_closed(&vector.path))
                && path.bounding_box().overlaps(reach)
            {
                shapes.push(Operand {
                    id,
                    path,
                    even_odd: vector.fill_rule == FillRule::EvenOdd,
                });
            }
        }
        Ok((!shapes.is_empty()).then_some(KnifeCut { line, shapes }))
    }

    /// Put the knife's pieces, on the page, where their shapes were, with
    /// the same look. They become the selection. One undo step; false when
    /// nothing came apart.
    pub fn place_pieces(&mut self, cut: Vec<(NodeId, Vec<BezPath>)>) -> Result<bool> {
        self.end_interaction()?;
        let mut commands = Vec::new();
        let mut ids = Vec::new();
        // Front to back, so that adding pieces moves no index still to use.
        for (id, pieces) in self.back_to_front(cut)?.into_iter().rev() {
            if pieces.len() < 2 {
                continue;
            }
            let to_local = self.document.world_transform(id)?.inverse();
            let pieces = pieces.into_iter().map(|p| to_local * p).collect();
            let (replace, made) = self.replace_path(id, pieces)?;
            commands.extend(replace);
            ids.extend(made);
        }
        if !self.execute_all(commands)? {
            return Ok(false);
        }
        self.selection.set(ids);
        self.hover = None;
        Ok(true)
    }

    // ---- Shared --------------------------------------------------------------------

    /// The shapes in the selection, inside groups too, back to front;
    /// without those that clip, whose outline shows nothing.
    fn shapes_selected(&self) -> Result<Vec<NodeId>> {
        let ids = self.selection.ids().to_vec();
        self.shapes_in(ids, false)
    }

    /// The shapes in `ids` and in the groups among them, back to front;
    /// `reachable` leaves out what is hidden or locked.
    fn shapes_in(&self, ids: Vec<NodeId>, reachable: bool) -> Result<Vec<NodeId>> {
        let mut found = Vec::new();
        let mut within = layers::roots(&self.document, &ids)?;
        while let Some(id) = within.pop() {
            let node = self.document.get(id)?;
            if reachable && (!node.common.visible || node.common.locked) {
                continue;
            }
            match &node.kind {
                NodeKind::Vector(_) if !self.clips(id)? => found.push(id),
                NodeKind::Group(group) => within.extend_from_slice(&group.children),
                _ => {}
            }
        }
        found.reverse();
        Ok(found)
    }

    /// Whether `id` is the shape its group clips with.
    fn clips(&self, id: NodeId) -> Result<bool> {
        let parent = self.document.get(id)?.common.parent;
        Ok(parent.is_some_and(|p| self.document.clip_child(p) == Some(id)))
    }

    /// The parent of `id`, and its place in it.
    fn place_of(&self, id: NodeId) -> Result<(NodeId, usize)> {
        let parent = self
            .document
            .get(id)?
            .common
            .parent
            .unwrap_or(self.document.root());
        let siblings = self.document.children_of(parent)?;
        let index = siblings.iter().position(|&c| c == id).unwrap_or(0);
        Ok((parent, index))
    }

    /// `made`, for shapes still in the document, in paint order: what came
    /// back from the geometry module may be in any, and late.
    fn back_to_front<T>(&self, made: Vec<(NodeId, T)>) -> Result<Vec<(NodeId, T)>> {
        let top = self.document.children_of(self.document.root())?.to_vec();
        let order = self.shapes_in(top, false)?;
        let mut placed: Vec<(usize, NodeId, T)> = made
            .into_iter()
            .filter_map(|(id, what)| {
                let at = order.iter().position(|&o| o == id)?;
                Some((at, id, what))
            })
            .collect();
        placed.sort_by_key(|&(at, ..)| at);
        Ok(placed.into_iter().map(|(_, id, what)| (id, what)).collect())
    }

    /// An unattached copy of the shape `id` with another path, given on the
    /// page.
    fn copy_with_path(&mut self, id: NodeId, path: BezPath) -> Result<NodeId> {
        let to_local = self.document.world_transform(id)?.inverse();
        let copy = self.with_path(id, to_local * path)?;
        Ok(self.document.insert_detached(copy))
    }

    /// The shape `id` with another path, given in its own space.
    fn with_path(&self, id: NodeId, path: BezPath) -> Result<Node> {
        let mut node = self.document.get(id)?.clone();
        node.common.parent = None;
        if let NodeKind::Vector(vector) = &mut node.kind {
            vector.path = path;
            vector.primitive = None;
        }
        Ok(node)
    }

    /// The commands that make the shape `id` into `pieces`, in its own
    /// space: it keeps the first, and each other is a copy of it just above.
    /// Returns every piece's id too.
    fn replace_path(
        &mut self,
        id: NodeId,
        pieces: Vec<BezPath>,
    ) -> Result<(Vec<Command>, Vec<NodeId>)> {
        let (parent, index) = self.place_of(id)?;
        let mut commands = Vec::with_capacity(pieces.len());
        let mut ids = Vec::with_capacity(pieces.len());
        for (i, path) in pieces.into_iter().enumerate() {
            if i == 0 {
                commands.push(Command::SetPath { id, path });
                ids.push(id);
                continue;
            }
            let piece = self.with_path(id, path)?;
            let piece = self.document.insert_detached(piece);
            commands.push(Command::Attach {
                id: piece,
                parent,
                index: index + i,
            });
            ids.push(piece);
        }
        Ok((commands, ids))
    }
}

/// The outline of `path` drawn with `stroke`, filled non-zero.
fn stroked(path: &BezPath, stroke: &Stroke, accuracy: f64) -> BezPath {
    let mut style = kurbo::Stroke::new(stroke.width)
        .with_caps(match stroke.cap {
            LineCap::Butt => Cap::Butt,
            LineCap::Round => Cap::Round,
            LineCap::Square => Cap::Square,
        })
        .with_join(match stroke.join {
            LineJoin::Miter => Join::Miter,
            LineJoin::Round => Join::Round,
            LineJoin::Bevel => Join::Bevel,
        })
        .with_miter_limit(MITER_LIMIT);
    if let Some(dash) = stroke.dash.filter(|d| d.length > 0.0 && d.gap > 0.0) {
        style = style.with_dashes(0.0, [dash.length, dash.gap]);
    }
    kurbo::stroke(
        path.elements().iter().copied(),
        &style,
        &StrokeOpts::default(),
        accuracy,
    )
}

fn ends(sub: &Subpath) -> (Point, Point) {
    let at = |i: usize| sub.anchors[i].point;
    (at(0), at(sub.anchors.len() - 1))
}

/// Whether every subpath encloses something: is closed, or ends where it
/// began.
fn is_closed(path: &BezPath) -> bool {
    let anchors = AnchorPath::from_bez(path);
    !anchors.is_empty() && anchors.subpaths.iter().all(|sub| sub.closed)
}

/// `path` with every subpath closed, as its fill closes it.
fn closed(path: &BezPath) -> BezPath {
    let mut anchors = AnchorPath::from_bez(path);
    for sub in &mut anchors.subpaths {
        sub.close();
    }
    anchors.to_bez()
}
