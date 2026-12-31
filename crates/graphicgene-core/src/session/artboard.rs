//! The artboard tool, as Illustrator's: a drag on empty canvas draws a new
//! artboard; a press on one picks it, and dragging moves it, with the
//! artwork that lies wholly on it — Illustrator's "move artwork with
//! artboard", on by default there too. A press on a handle of the one
//! picked resizes it, leaving the artwork where it is. All three snap as
//! drags of layers do. Picked, an artboard is the current one
//! (`Session::current_artboard`): what the panel's artboard fields set and
//! a one-artboard export draws.

use crate::command::Command;
use crate::error::Result;
use crate::geom::{Affine, Point, Rect, Size, Vec2};
use crate::gesture::Modifiers;
use crate::node::{Node, NodeId, NodeKind};
use crate::snap::{Guide, Snapper};

use super::{Grab, Session, Tool};

/// An artboard's longest side.
pub(super) const MAX_SIDE: f64 = 100_000.0;
/// Room between an artboard and one added beside it.
const GAP: f64 = 40.0;

/// An artboard tool press, until it is released.
#[derive(Debug, Clone)]
pub(super) enum ArtboardDrag {
    /// From an empty spot: the corner, and where the pointer is now.
    Draw { start: Point, now: Point },
    /// From on an artboard: it, and the layers riding with it, as they
    /// were.
    Move {
        start: Point,
        /// Where the artboard was.
        was: Rect,
        moving: Vec<(NodeId, Affine)>,
    },
    /// From on a handle, at unit coordinates `(u, v)` of the artboard as it
    /// was.
    Resize {
        id: NodeId,
        was: Rect,
        u: f64,
        v: f64,
        /// How far the press was from the handle itself.
        off: Vec2,
    },
}

/// What an artboard drag snaps to, gathered when it starts, and what it has
/// caught on.
#[derive(Debug, Clone, Default)]
pub(super) struct ArtboardSnap {
    snapper: Option<Snapper>,
    pub(super) guides: [Option<Guide>; 2],
}

impl ArtboardSnap {
    /// The shift that brings `b` onto a line, on the axes asked for.
    fn catch(&mut self, b: Rect, axes: (bool, bool), tolerance: f64) -> Vec2 {
        self.guides = [None; 2];
        let Some(snapper) = &self.snapper else {
            return Vec2::ZERO;
        };
        let mut snapped = snapper.snap_box(b, tolerance);
        if !axes.0 {
            (snapped.offset.x, snapped.guides[0]) = (0.0, None);
        }
        if !axes.1 {
            (snapped.offset.y, snapped.guides[1]) = (0.0, None);
        }
        self.guides = snapped.guides;
        snapped.offset
    }
}

/// `was` with the handle at `(u, v)` brought to `to`: whole units, never
/// turned inside out. Shift keeps its proportions, Alt its centre.
fn resized(was: Rect, u: f64, v: f64, to: Point, modifiers: Modifiers) -> Rect {
    // How far the dragged side goes from the side that stays, or from the
    // centre: 1 where it was.
    let grow = |unit: f64, from: f64, size: f64, to: f64| {
        let still = if modifiers.alt { 0.5 } else { 1.0 - unit };
        if unit == 0.5 {
            1.0
        } else {
            (to - (from + still * size)) / ((unit - still) * size)
        }
    };
    let mut x = grow(u, was.x0, was.width(), to.x);
    let mut y = grow(v, was.y0, was.height(), to.y);
    if modifiers.shift {
        let both = if u == 0.5 {
            y
        } else if v == 0.5 {
            x
        } else {
            x.max(y)
        };
        (x, y) = (both, both);
    }
    let side = |unit: f64, from: f64, size: f64, by: f64| {
        let new = (size * by).round().clamp(1.0, MAX_SIDE);
        let still = if modifiers.alt || unit == 0.5 {
            0.5
        } else {
            1.0 - unit
        };
        let from = (from + still * (size - new)).round();
        (from, from + new)
    };
    let (x0, x1) = side(u, was.x0, was.width(), x);
    let (y0, y1) = side(v, was.y0, was.height(), y);
    Rect::new(x0, y0, x1, y1)
}

impl Session {
    /// Pick an artboard, as a press on it with the artboard tool does: from
    /// a list of them. The tool comes to hand, since it is what works on
    /// what is picked.
    pub fn select_artboard(&mut self, id: NodeId) -> Result<bool> {
        if !self.document.is_artboard(id) {
            return Ok(false);
        }
        self.set_tool(Tool::Artboard)?;
        self.selection.set([id]);
        self.active_artboard = Some(id);
        Ok(true)
    }

    /// Add an artboard right of all the others, the current one's size, and
    /// pick it. One undo step.
    pub fn add_artboard(&mut self) -> Result<NodeId> {
        self.end_interaction()?;
        let like = self.current_artboard()?.rect;
        let right = self
            .document
            .artboards()
            .iter()
            .map(|b| b.rect.x1)
            .fold(like.x1, f64::max);
        let corner = Point::new((right + GAP).round(), like.y0);
        let id = self.insert_artboard(corner, like.size())?;
        self.select_artboard(id)?;
        Ok(id)
    }

    /// Put an artboard at `index` in their order, which is the order of a
    /// PDF's pages. One undo step; false if it is there already.
    pub fn move_artboard(&mut self, id: NodeId, index: usize) -> Result<bool> {
        self.end_interaction()?;
        let boards = self.document.boards();
        let order = self.document.children_of(boards)?;
        let index = index.min(order.len().saturating_sub(1));
        let Some(at) = order.iter().position(|&b| b == id) else {
            return Ok(false);
        };
        if at == index {
            return Ok(false);
        }
        self.execute(Command::Batch(vec![
            Command::Detach { id },
            Command::Attach {
                id,
                parent: boards,
                index,
            },
        ]))?;
        Ok(true)
    }

    /// A new artboard, last in order, under the first free "Artboard N".
    fn insert_artboard(&mut self, corner: Point, size: Size) -> Result<NodeId> {
        let taken = self.document.artboards();
        let name = (taken.len() + 1..)
            .map(|n| format!("Artboard {n}"))
            .find(|name| taken.iter().all(|b| b.name != *name))
            .expect("numbers do not run out");
        let mut node = Node::artboard(name, size.width, size.height);
        node.common.transform = Affine::translate(corner.to_vec2());
        let parent = self.document.boards();
        self.execute(Command::InsertNode {
            parent,
            index: taken.len(),
            node: Box::new(node),
        })?;
        Ok(self.document.children_of(parent)?[taken.len()])
    }

    pub(super) fn artboard_press(&mut self, point: Point, grab: Option<Grab>) -> Result<()> {
        if let Some(Grab::Scale { u, v }) = grab
            && let [id] = *self.selection.ids()
            && let Some(board) = self.document.artboards().into_iter().find(|b| b.id == id)
        {
            let was = board.rect;
            let handle = Point::new(was.x0 + u * was.width(), was.y0 + v * was.height());
            self.artboard_drag = Some(ArtboardDrag::Resize {
                id,
                was,
                u,
                v,
                off: point - handle,
            });
            return self.gather_artboard_snap(&[id]);
        }
        // The topmost artboard under the press: the last in order.
        let picked = self
            .document
            .artboards()
            .into_iter()
            .rev()
            .find(|b| b.rect.contains(point));
        let Some(board) = picked else {
            self.gather_artboard_snap(&[])?;
            let start = point + self.catch_artboard(point, Rect::ZERO, (true, true), false);
            self.artboard_drag = Some(ArtboardDrag::Draw { start, now: start });
            return Ok(());
        };
        self.selection.set([board.id]);
        self.active_artboard = Some(board.id);
        let mut moving = vec![(board.id, self.document.get(board.id)?.common.transform)];
        // Top-level layers wholly on it ride along, unless locked.
        for &id in self.document.children_of(self.document.root())? {
            let node = self.document.get(id)?;
            if node.common.locked || !node.common.visible {
                continue;
            }
            let b = self.document.world_bounds(id)?;
            if !crate::geom::is_empty_bounds(b)
                && board.rect.contains(Point::new(b.x0, b.y0))
                && board.rect.contains(Point::new(b.x1, b.y1))
            {
                moving.push((id, node.common.transform));
            }
        }
        let ids: Vec<NodeId> = moving.iter().map(|&(id, _)| id).collect();
        self.artboard_drag = Some(ArtboardDrag::Move {
            start: point,
            was: board.rect,
            moving,
        });
        self.gather_artboard_snap(&ids)
    }

    /// Gather what an artboard drag that moves `moving` can snap to.
    fn gather_artboard_snap(&mut self, moving: &[NodeId]) -> Result<()> {
        self.artboard_snap = ArtboardSnap {
            snapper: match self.snap_to() {
                Some(to) => Some(Snapper::new(&self.document, moving, to)?),
                None => None,
            },
            guides: [None; 2],
        };
        Ok(())
    }

    /// The shift that snaps `b`, moved by `by`, unless `held_off`.
    fn catch_artboard(&mut self, by: Point, b: Rect, axes: (bool, bool), held_off: bool) -> Vec2 {
        if held_off || self.snap_held_off {
            self.artboard_snap.guides = [None; 2];
            return Vec2::ZERO;
        }
        let tolerance = self.snap_tolerance;
        self.artboard_snap.catch(b + by.to_vec2(), axes, tolerance)
    }

    pub(super) fn artboard_move(&mut self, point: Point, modifiers: Modifiers) -> Result<()> {
        match self.artboard_drag.clone() {
            Some(ArtboardDrag::Resize { id, was, u, v, off }) => {
                let to = point - off;
                // A corner kept in proportion goes where the proportions
                // say; a side's handle moves on one axis.
                let free = (u != 0.5, v != 0.5);
                let kept = modifiers.shift && free == (true, true);
                let to = to + self.catch_artboard(to, Rect::ZERO, free, kept);
                self.place_artboard(id, resized(was, u, v, to, modifiers))?;
            }
            Some(ArtboardDrag::Draw { start, .. }) => {
                let now = point + self.catch_artboard(point, Rect::ZERO, (true, true), false);
                self.artboard_drag = Some(ArtboardDrag::Draw { start, now });
            }
            Some(ArtboardDrag::Move { start, was, moving }) => {
                let by = point - start;
                let by = by + self.catch_artboard(by.to_point(), was, (true, true), false);
                let shift = Affine::translate(by);
                for (id, original) in moving {
                    self.document.get_mut(id)?.common.transform = shift * original;
                }
            }
            None => {}
        }
        Ok(())
    }

    /// The press ended: a new artboard drawn, or the one picked moved — one
    /// undo step either way. A click on empty canvas picks nothing.
    pub(super) fn artboard_release(&mut self) -> Result<()> {
        self.artboard_snap = ArtboardSnap::default();
        match self.artboard_drag.take() {
            Some(ArtboardDrag::Draw { start, now }) => {
                let rect = Rect::from_points(start, now);
                let least = self.snap_tolerance.max(1.0);
                if rect.width() <= least || rect.height() <= least {
                    self.selection.clear();
                    return Ok(());
                }
                let corner = Point::new(rect.x0.round(), rect.y0.round());
                let size = Size::new(rect.width().round(), rect.height().round());
                let id = self.insert_artboard(corner, size)?;
                self.selection.set([id]);
                self.active_artboard = Some(id);
            }
            Some(ArtboardDrag::Move { moving, .. }) => {
                let mut commands = Vec::new();
                for (id, original) in moving {
                    let node = self.document.get_mut(id)?;
                    let now = node.common.transform;
                    if now != original {
                        // Back as it was, so the command records the move.
                        node.common.transform = original;
                        commands.push(Command::SetTransform { id, transform: now });
                    }
                }
                if !commands.is_empty() {
                    self.execute(Command::Batch(commands))?;
                }
            }
            Some(ArtboardDrag::Resize { id, was, .. }) => {
                let now = self
                    .document
                    .artboards()
                    .into_iter()
                    .find(|b| b.id == id)
                    .map_or(was, |b| b.rect);
                if now != was {
                    // Back as it was, so the command records the change.
                    self.place_artboard(id, was)?;
                    self.execute(Command::Batch(vec![
                        Command::SetTransform {
                            id,
                            transform: Affine::translate(now.origin().to_vec2()),
                        },
                        Command::SetArtboard {
                            id,
                            size: now.size(),
                        },
                    ]))?;
                }
            }
            None => {}
        }
        Ok(())
    }

    /// Write an artboard's place and size, unrecorded: a drag's preview.
    fn place_artboard(&mut self, id: NodeId, rect: Rect) -> Result<()> {
        let node = self.document.get_mut(id)?;
        node.common.transform = Affine::translate(rect.origin().to_vec2());
        if let NodeKind::Artboard(board) = &mut node.kind {
            board.width = rect.width();
            board.height = rect.height();
        }
        Ok(())
    }

    /// Put an artboard drag back as it was.
    pub(super) fn artboard_cancel(&mut self) -> Result<()> {
        self.artboard_snap = ArtboardSnap::default();
        match self.artboard_drag.take() {
            Some(ArtboardDrag::Move { moving, .. }) => {
                for (id, original) in moving {
                    self.document.get_mut(id)?.common.transform = original;
                }
            }
            Some(ArtboardDrag::Resize { id, was, .. }) => self.place_artboard(id, was)?,
            Some(ArtboardDrag::Draw { .. }) | None => {}
        }
        Ok(())
    }

    /// The artboard being drawn, for the overlay to show.
    pub(super) fn artboard_being_drawn(&self) -> Option<Rect> {
        match &self.artboard_drag {
            Some(ArtboardDrag::Draw { start, now }) => Some(Rect::from_points(*start, *now)),
            _ => None,
        }
    }
}
