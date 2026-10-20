//! The artboard tool, as Illustrator's: a drag on empty canvas draws a new
//! artboard; a press on one picks it, and dragging moves it, with the
//! artwork that lies wholly on it — Illustrator's "move artwork with
//! artboard", on by default there too. Picked, an artboard is the current
//! one (`Session::current_artboard`): what the panel's artboard fields set
//! and a one-artboard export draws.

use crate::command::Command;
use crate::error::Result;
use crate::geom::{Affine, Point, Rect, Vec2};
use crate::node::{Node, NodeId};

use super::Session;

/// An artboard tool press, until it is released.
#[derive(Debug, Clone)]
pub(super) enum ArtboardDrag {
    /// From an empty spot: the corner, and where the pointer is now.
    Draw { start: Point, now: Point },
    /// From on an artboard: it, and the layers riding with it, as they
    /// were.
    Move {
        start: Point,
        moving: Vec<(NodeId, Affine)>,
    },
}

impl Session {
    pub(super) fn artboard_press(&mut self, point: Point) -> Result<()> {
        // The topmost artboard under the press: the last in order.
        let picked = self
            .document
            .artboards()
            .into_iter()
            .rev()
            .find(|b| b.rect.contains(point));
        let Some(board) = picked else {
            self.artboard_drag = Some(ArtboardDrag::Draw {
                start: point,
                now: point,
            });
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
        self.artboard_drag = Some(ArtboardDrag::Move {
            start: point,
            moving,
        });
        Ok(())
    }

    pub(super) fn artboard_move(&mut self, point: Point) -> Result<()> {
        match &mut self.artboard_drag {
            Some(ArtboardDrag::Draw { now, .. }) => *now = point,
            Some(ArtboardDrag::Move { start, moving }) => {
                let shift = Affine::translate(point - *start);
                for (id, original) in moving.clone() {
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
        match self.artboard_drag.take() {
            Some(ArtboardDrag::Draw { start, now }) => {
                let rect = Rect::from_points(start, now);
                let least = self.snap_tolerance.max(1.0);
                if rect.width() <= least || rect.height() <= least {
                    self.selection.clear();
                    return Ok(());
                }
                let boards = self.document.boards();
                let count = self.document.artboards().len();
                let mut node = Node::artboard(
                    format!("Artboard {}", count + 1),
                    rect.width().round(),
                    rect.height().round(),
                );
                let corner = Vec2::new(rect.x0.round(), rect.y0.round());
                node.common.transform = Affine::translate(corner);
                self.execute(Command::InsertNode {
                    parent: boards,
                    index: count,
                    node: Box::new(node),
                })?;
                let id = self.document.children_of(boards)?[count];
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
            None => {}
        }
        Ok(())
    }

    /// Put an artboard drag back as it was.
    pub(super) fn artboard_cancel(&mut self) -> Result<()> {
        if let Some(ArtboardDrag::Move { moving, .. }) = self.artboard_drag.take() {
            for (id, original) in moving {
                self.document.get_mut(id)?.common.transform = original;
            }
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
