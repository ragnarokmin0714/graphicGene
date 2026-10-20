//! Pathfinder: shapes combined into one — united, the front ones cut out of
//! the back one, their overlap, or everything but it — as Illustrator's
//! Pathfinder panel does.
//!
//! The core owns the rules: which shapes take part, put on the page, and
//! where the result goes and how it looks. The geometry itself is
//! `graphicgene-pathfinder`, a wasm module of its own the page fetches on
//! first use (its boolean-operation library would grow this module by a
//! twelfth). So combining is two steps: `operands` hands the shapes out,
//! and `place_command` takes the result back, as one undo step. Natively,
//! `Session::combine_with` runs both with the geometry in between.
//!
//! A group takes part as all the shapes in it. Text, pictures, and groups
//! holding them are left out, and left alone.

use crate::command::Command;
use crate::doc::Document;
use crate::error::Result;
use crate::geom::{Affine, BezPath};
use crate::layers;
use crate::node::{FillRule, Node, NodeCommon, NodeId, NodeKind};

/// How the shapes combine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Combine {
    /// Everything any of them covers.
    Unite,
    /// The backmost, with every shape in front of it cut out.
    MinusFront,
    /// Only what all of them cover.
    Intersect,
    /// What an odd number of them cover: the overlaps cut out.
    Exclude,
}

impl Combine {
    /// `unite`, `minusFront`, `intersect`, `exclude`: the names the page
    /// and the Pathfinder module use.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "unite" => Combine::Unite,
            "minusFront" => Combine::MinusFront,
            "intersect" => Combine::Intersect,
            "exclude" => Combine::Exclude,
            _ => return None,
        })
    }
}

/// One shape to combine: its outline on the page.
#[derive(Debug, Clone)]
pub struct Operand {
    pub id: NodeId,
    pub path: BezPath,
    pub even_odd: bool,
}

/// The shapes among `ids` that take part, back to front, on the page; with
/// the layers they come from. `None` with fewer than two shapes.
pub fn operands(doc: &Document, ids: &[NodeId]) -> Result<Option<(Vec<NodeId>, Vec<Operand>)>> {
    let mut taking_part = Vec::new();
    let mut shapes = Vec::new();
    for root in layers::roots(doc, ids)? {
        let Some(found) = shapes_in(doc, root)? else {
            continue;
        };
        if found.is_empty() {
            continue;
        }
        taking_part.push(root);
        shapes.extend(found);
    }
    Ok((shapes.len() >= 2).then_some((taking_part, shapes)))
}

/// The command that replaces the shapes among `ids` with `result` — their
/// combination, on the page — and the new shape. `None` when there were
/// not two shapes to combine, or nothing is left.
///
/// The new shape takes the look of the topmost shape — of the backmost for
/// Minus Front, which keeps what is left of it — and its place in the
/// layers. It enters the arena unattached; the command attaches it.
pub fn place_command(
    doc: &mut Document,
    ids: &[NodeId],
    how: Combine,
    result: BezPath,
) -> Result<Option<(Command, NodeId)>> {
    let Some((taking_part, shapes)) = operands(doc, ids)? else {
        return Ok(None);
    };
    if result.elements().is_empty() {
        return Ok(None);
    }
    let style_from = match how {
        Combine::MinusFront => shapes[0].id,
        _ => shapes[shapes.len() - 1].id,
    };
    let top = *taking_part.last().expect("two shapes or more");
    let parent = doc.get(top)?.common.parent.unwrap_or(doc.root());
    let children = doc.children_of(parent)?;
    let at = children
        .iter()
        .position(|&c| c == top)
        .unwrap_or(children.len());
    // The topmost's place, counted without the layers that go.
    let index = children[..at]
        .iter()
        .filter(|c| !taking_part.contains(c))
        .count();

    let source = doc.get(style_from)?;
    let NodeKind::Vector(look) = &source.kind else {
        return Ok(None);
    };
    let mut vector = look.clone();
    let mut path = result;
    path.apply_affine(doc.world_transform(parent)?.inverse());
    vector.path = path;
    vector.fill_rule = FillRule::NonZero;
    vector.primitive = None;
    let node = Node {
        common: NodeCommon {
            transform: Affine::IDENTITY,
            parent: None,
            visible: true,
            locked: false,
            clip: false,
            ..source.common.clone()
        },
        kind: NodeKind::Vector(vector),
    };
    let id = doc.insert_detached(node);

    let mut commands: Vec<Command> = taking_part
        .iter()
        .map(|&id| Command::Detach { id })
        .collect();
    commands.push(Command::Attach { id, parent, index });
    Ok(Some((Command::Batch(commands), id)))
}

/// The shapes `id` brings, on the page: itself if it is one, everything in
/// it if it is a group. `None` for a layer that cannot take part — text, a
/// picture, or a group holding one.
fn shapes_in(doc: &Document, id: NodeId) -> Result<Option<Vec<Operand>>> {
    let node = doc.get(id)?;
    if !node.common.visible {
        return Ok(Some(Vec::new()));
    }
    match &node.kind {
        NodeKind::Vector(vector) => {
            let mut path = vector.path.clone();
            path.apply_affine(doc.world_transform(id)?);
            Ok(Some(vec![Operand {
                id,
                path,
                even_odd: vector.fill_rule == FillRule::EvenOdd,
            }]))
        }
        NodeKind::Group(group) => {
            let mut all = Vec::new();
            for &child in &group.children {
                match shapes_in(doc, child)? {
                    Some(found) => all.extend(found),
                    None => return Ok(None),
                }
            }
            Ok(Some(all))
        }
        NodeKind::Text(_) | NodeKind::Image(_) | NodeKind::Artboard(_) => Ok(None),
    }
}
