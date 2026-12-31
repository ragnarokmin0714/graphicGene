//! Auto layout: groups that keep their layers in a row or a column, a set
//! gap apart — Figma's, in its first form.
//!
//! Where the layers go follows from their order, their sizes and the
//! group's `Stack` alone, and the layout pass puts them there (`arrange`),
//! writing nothing to the journal: whatever an edit, an undo or a font that
//! has just arrived makes of the sizes, the next pass sets right. That is
//! also what lets a symbol's instances each fit labels of their own.
//!
//! The order is the layer panel's, from the top: the first row there is the
//! leftmost or the uppermost layer. During a drag nothing is arranged; its
//! release puts the layers in the order of where they were let go.

use crate::align::Distribute;
use crate::command::Command;
use crate::doc::Document;
use crate::error::Result;
use crate::geom::{Affine, Bounds, Point, Vec2, is_empty_bounds, union};
use crate::node::{NodeId, NodeKind, Stack, StackAlign};

/// Below this, in the group's units, a layer already counts as in place.
const SETTLED: f64 = 1e-9;
/// The gap for a stack made of one layer, or of layers that overlap.
const GAP: f64 = 10.0;

/// The stack `id` is, if it is one. A clipping mask is none: its shape is
/// where it is for a reason.
pub fn stack_of(doc: &Document, id: NodeId) -> Option<&Stack> {
    let node = doc.get(id).ok()?;
    match &node.kind {
        NodeKind::Group(group) if !node.common.clip => group.stack.as_ref(),
        _ => None,
    }
}

/// Whether `id` sits in a stack, which decides where it goes.
pub fn in_stack(doc: &Document, id: NodeId) -> bool {
    doc.get(id)
        .ok()
        .and_then(|node| node.common.parent)
        .is_some_and(|parent| stack_of(doc, parent).is_some())
}

/// Put every stack's layers in place, inner stacks first. Writes only what
/// is not there yet.
pub(crate) fn arrange(doc: &mut Document) -> Result<()> {
    if !doc.has_stacks() {
        return Ok(());
    }
    let mut stacks = doc.walk();
    stacks.retain(|&id| stack_of(doc, id).is_some());
    for &id in stacks.iter().rev() {
        let Some(&stack) = stack_of(doc, id) else {
            continue;
        };
        let boxes = boxes(doc, id)?;
        let widest = boxes
            .iter()
            .map(|(_, b)| along(b, other(stack.axis)).1)
            .fold(0.0, f64::max);
        let mut next = 0.0;
        for (child, b) in boxes {
            let (start, length) = along(&b, stack.axis);
            let (side, breadth) = along(&b, other(stack.axis));
            let room = match stack.align {
                StackAlign::Start => 0.0,
                StackAlign::Center => (widest - breadth) / 2.0,
                StackAlign::End => widest - breadth,
            };
            let offset = match stack.axis {
                Distribute::Horizontal => {
                    Vec2::new(stack.origin.x + next - start, stack.origin.y + room - side)
                }
                Distribute::Vertical => {
                    Vec2::new(stack.origin.x + room - side, stack.origin.y + next - start)
                }
            };
            next += length + stack.gap;
            if offset.hypot() > SETTLED {
                let common = &mut doc.get_mut(child)?.common;
                common.transform = Affine::translate(offset) * common.transform;
            }
        }
    }
    Ok(())
}

/// The commands that make group `id` a stack along `axis`, its layers in
/// the order they are in now and about as far apart, starting where they
/// do. A stack already only turns.
pub(crate) fn stack_commands(doc: &Document, id: NodeId, axis: Distribute) -> Result<Vec<Command>> {
    if let Some(&stack) = stack_of(doc, id) {
        return Ok(if stack.axis == axis {
            Vec::new()
        } else {
            vec![Command::SetStack {
                id,
                stack: Some(Stack { axis, ..stack }),
            }]
        });
    }
    let mut boxes = boxes(doc, id)?;
    let Some(all) = boxes.iter().map(|&(_, b)| b).reduce(union) else {
        return Ok(Vec::new());
    };
    boxes.sort_by(|a, b| along(&a.1, axis).0.total_cmp(&along(&b.1, axis).0));
    let gaps: Vec<f64> = boxes
        .windows(2)
        .map(|pair| {
            let (start, length) = along(&pair[0].1, axis);
            along(&pair[1].1, axis).0 - start - length
        })
        .collect();
    let mean = gaps.iter().sum::<f64>() / gaps.len().max(1) as f64;
    let mut commands = vec![Command::SetStack {
        id,
        stack: Some(Stack {
            axis,
            gap: if mean > 0.0 { mean.round() } else { GAP },
            align: StackAlign::Start,
            origin: Point::new(all.x0, all.y0),
        }),
    }];
    // As they are, so that undo knows to put them back: the pass that moves
    // them records nothing.
    for &child in doc.children_of(id)? {
        commands.push(Command::SetTransform {
            id: child,
            transform: doc.get(child)?.common.transform,
        });
    }
    commands.extend(order_commands(doc, id, axis)?);
    Ok(commands)
}

/// The commands that put `id`'s layers in the order they lie along `axis`,
/// by their middles; none if they are.
pub(crate) fn order_commands(doc: &Document, id: NodeId, axis: Distribute) -> Result<Vec<Command>> {
    let mut placed = doc
        .children_of(id)?
        .iter()
        .map(|&child| {
            let b = doc.bounds_in_parent(child)?;
            let (start, length) = along(&b, axis);
            Ok((child, start + length / 2.0))
        })
        .collect::<Result<Vec<_>>>()?;
    // The first along the axis is the last painted.
    placed.sort_by(|a, b| b.1.total_cmp(&a.1));
    let order: Vec<NodeId> = placed.into_iter().map(|(child, _)| child).collect();
    if order == doc.children_of(id)? {
        return Ok(Vec::new());
    }
    let attach = order
        .iter()
        .enumerate()
        .map(|(index, &child)| Command::Attach {
            id: child,
            parent: id,
            index,
        });
    Ok(order
        .iter()
        .map(|&child| Command::Detach { id: child })
        .chain(attach)
        .collect())
}

/// Which way layers with these boxes seem to run.
pub(crate) fn natural_axis(boxes: impl Iterator<Item = Bounds> + Clone) -> Distribute {
    // Which of the two they are spread out more along, for their sizes.
    let sum = boxes
        .clone()
        .fold(Vec2::ZERO, |sum, b| sum + b.size().to_vec2());
    let all = boxes.reduce(union).unwrap_or(Bounds::ZERO);
    if all.width() * sum.y >= all.height() * sum.x {
        Distribute::Horizontal
    } else {
        Distribute::Vertical
    }
}

/// The layers of `id` that show, in the order they are laid out, with their
/// boxes in the group's own space.
fn boxes(doc: &Document, id: NodeId) -> Result<Vec<(NodeId, Bounds)>> {
    let mut boxes = Vec::new();
    for &child in doc.children_of(id)?.iter().rev() {
        let b = doc.bounds_in_parent(child)?;
        if doc.get(child)?.common.visible && !is_empty_bounds(b) {
            boxes.push((child, b));
        }
    }
    Ok(boxes)
}

/// A box's start and length along `axis`.
fn along(b: &Bounds, axis: Distribute) -> (f64, f64) {
    match axis {
        Distribute::Horizontal => (b.x0, b.width()),
        Distribute::Vertical => (b.y0, b.height()),
    }
}

fn other(axis: Distribute) -> Distribute {
    match axis {
        Distribute::Horizontal => Distribute::Vertical,
        Distribute::Vertical => Distribute::Horizontal,
    }
}
