//! Symbols: groups whose contents follow each other, so that a change
//! inside one shows in all of them — Illustrator's symbols, and the ground
//! for Figma's components.
//!
//! An instance is an ordinary group carrying its symbol's number
//! (`NodeCommon::symbol`), with contents of its own. Everything that draws,
//! hits, measures, exports or saves layers therefore needs no notion of a
//! symbol; the price is a copy of the contents per instance. What is the
//! instance's own is what sits on the group: its place, name, opacity,
//! blend mode, effects, whether it shows and is locked.
//!
//! Following happens in the journal, which every edit goes through: once a
//! command has run, `follow` looks for the instances it changed the inside
//! of and brings the others of the same symbol in line, as part of the same
//! undo step. A drag changes only the instance it is in until its release.
//!
//! A layer inside an instance can keep its text, or its fill and stroke, for
//! itself (`NodeCommon::own`): neither goes to the others from there, nor
//! comes from them. Layers are told to be each other's by name and kind, so
//! adding or reordering some does not mix up who keeps what.
//!
//! There is no list of symbols kept apart from the artwork: a symbol lasts
//! as long as an instance of it does, and another is placed by copying one.

use crate::clipboard::{Tree, instantiate, tree};
use crate::command::Command;
use crate::doc::Document;
use crate::error::Result;
use crate::geom::Affine;
use crate::layers;
use crate::node::{Node, NodeId, NodeKind, Own, Stack};

/// Every instance in the layer tree with its symbol, in paint order.
pub fn instances(doc: &Document) -> Vec<(NodeId, u32)> {
    if !doc.has_symbols() {
        return Vec::new();
    }
    doc.walk()
        .into_iter()
        .filter_map(|id| Some((id, symbol_of(doc, id)?)))
        .collect()
}

/// The symbol `id` is an instance of. Only groups are.
pub fn symbol_of(doc: &Document, id: NodeId) -> Option<u32> {
    let node = doc.get(id).ok()?;
    matches!(node.kind, NodeKind::Group(_))
        .then_some(node.common.symbol)
        .flatten()
}

/// Bring the other instances in line with those whose contents `command`
/// changed; `inverse` is what undoes it, which knows where things were
/// taken from. Returns what undoes the following, or `None` if there was
/// none to do.
pub(crate) fn follow(
    doc: &mut Document,
    command: &Command,
    inverse: &Command,
) -> Result<Option<Command>> {
    if !doc.has_symbols() {
        return Ok(None);
    }
    let mut changed = Vec::new();
    contents_changed(doc, command, &mut changed);
    contents_changed(doc, inverse, &mut changed);
    let mut sources: Vec<(usize, NodeId, u32)> = Vec::new();
    for id in changed {
        if let Some((source, symbol, depth)) = nearest_instance(doc, id)
            && !sources.iter().any(|&(_, _, s)| s == symbol)
        {
            sources.push((depth, source, symbol));
        }
    }
    // Inner symbols first: the outer ones then copy what they became.
    sources.sort_by_key(|&(depth, ..)| std::cmp::Reverse(depth));

    let mut inverses = Vec::new();
    let mut run = |doc: &mut Document, command: Command| -> Result<()> {
        match command.apply(doc) {
            Ok(inverse) => {
                inverses.push(inverse);
                Ok(())
            }
            Err(e) => {
                for inverse in inverses.iter().rev() {
                    let _ = inverse.apply(doc);
                }
                Err(e)
            }
        }
    };
    for (_, source, symbol) in sources {
        if !doc.is_attached(source) {
            continue;
        }
        for (other, s) in instances(doc) {
            if s != symbol || other == source || !doc.is_attached(other) {
                continue;
            }
            // An instance put inside another of the same symbol would hold
            // itself without end: it becomes an ordinary group.
            if layers::is_ancestor(doc, source, other)? {
                run(
                    doc,
                    Command::SetSymbol {
                        id: other,
                        symbol: None,
                    },
                )?;
            }
        }
        for (other, s) in instances(doc) {
            if s != symbol
                || other == source
                || !doc.is_attached(other)
                || layers::is_ancestor(doc, other, source)?
                || alike(doc, source, other)?
            {
                continue;
            }
            let copy = copy_contents(doc, source, other)?;
            run(doc, copy)?;
        }
    }
    inverses.reverse();
    Ok((!inverses.is_empty()).then_some(Command::Batch(inverses)))
}

/// Whether two groups hold the same: the same layers in the same order,
/// looking and placed the same inside them, but for what one of them keeps
/// of its own.
pub(crate) fn alike(doc: &Document, a: NodeId, b: NodeId) -> Result<bool> {
    let (mut a, b) = (tree(doc, a)?, tree(doc, b)?);
    keep_own(&mut a, &b);
    Ok(a.node.common.clip == b.node.common.clip
        && stack(&a.node) == stack(&b.node)
        && a.children.len() == b.children.len()
        && serde_json::to_string(&a.children)? == serde_json::to_string(&b.children)?)
}

/// How a group lays its children out.
fn stack(node: &Node) -> Option<Stack> {
    match &node.kind {
        NodeKind::Group(group) => group.stack,
        _ => None,
    }
}

/// Make what is in `from`, one instance, what another, `to`, is to become:
/// the same, but for what either keeps of its own — and for the places of
/// layers in a stack, which each instance works out from its own sizes.
fn keep_own(from: &mut Tree, to: &Tree) {
    let placed = stack(&from.node).is_some() && !from.node.common.clip;
    keep_own_among(&mut from.children, &to.children, placed);
}

fn keep_own_among(from: &mut [Tree], to: &[Tree], placed: bool) {
    let kin = matched(
        &from
            .iter()
            .map(|t| kind_and_name(&t.node))
            .collect::<Vec<_>>(),
        &to.iter()
            .map(|t| kind_and_name(&t.node))
            .collect::<Vec<_>>(),
    );
    for (tree, kin) in from.iter_mut().zip(kin) {
        let Some(kin) = kin.map(|i| &to[i]) else {
            // A layer the other does not have yet.
            keep_own_among(&mut tree.children, &[], false);
            tree.node.common.own = Own::default();
            continue;
        };
        if placed {
            let [a, b, c, d, ..] = tree.node.common.transform.as_coeffs();
            let [.., x, y] = kin.node.common.transform.as_coeffs();
            tree.node.common.transform = Affine::new([a, b, c, d, x, y]);
        }
        let (mine, theirs) = (tree.node.common.own, kin.node.common.own);
        let keep = Own {
            text: mine.text || theirs.text,
            paint: mine.paint || theirs.paint,
        };
        tree.node.common.own = theirs;
        match (&mut tree.node.kind, &kin.node.kind) {
            (NodeKind::Text(text), NodeKind::Text(kin)) => {
                if keep.text {
                    text.content.clone_from(&kin.content);
                    text.spans.clone_from(&kin.spans);
                }
                if keep.paint {
                    text.fill.clone_from(&kin.fill);
                }
            }
            (NodeKind::Vector(vector), NodeKind::Vector(kin)) if keep.paint => {
                vector.fill.clone_from(&kin.fill);
                vector.stroke = kin.stroke;
            }
            _ => {}
        }
        keep_own(tree, kin);
    }
}

type KindAndName<'a> = (std::mem::Discriminant<NodeKind>, &'a str);

fn kind_and_name(node: &Node) -> KindAndName<'_> {
    (std::mem::discriminant(&node.kind), &node.common.name)
}

/// For each of one instance's layers, which of another's is the same one:
/// the first of its kind and name not spoken for, the one in its place
/// before others — or the one in its place of its kind, if it was renamed.
fn matched(of: &[KindAndName], among: &[KindAndName]) -> Vec<Option<usize>> {
    let mut free = vec![true; among.len()];
    let mut found = vec![None; of.len()];
    for i in 0..of.len() {
        if among.get(i) == Some(&of[i]) {
            free[i] = false;
            found[i] = Some(i);
        }
    }
    for i in 0..of.len() {
        if found[i].is_none()
            && let Some(j) = (0..among.len()).find(|&j| free[j] && among[j] == of[i])
        {
            free[j] = false;
            found[i] = Some(j);
        }
    }
    for i in 0..of.len() {
        if found[i].is_none() && among.get(i).is_some_and(|a| free[i] && a.0 == of[i].0) {
            free[i] = false;
            found[i] = Some(i);
        }
    }
    found
}

/// The layer of `other`, an instance, that `id` is in `instance`.
fn counterpart(doc: &Document, instance: NodeId, other: NodeId, id: NodeId) -> Option<NodeId> {
    let mut chain = Vec::new();
    let mut cursor = id;
    while cursor != instance {
        chain.push(cursor);
        cursor = doc.get(cursor).ok()?.common.parent?;
    }
    let mut at = (instance, other);
    for id in chain.into_iter().rev() {
        let (mine, theirs) = (doc.children_of(at.0).ok()?, doc.children_of(at.1).ok()?);
        let list = |ids: &'_ [NodeId]| -> Option<Vec<KindAndName<'_>>> {
            ids.iter()
                .map(|&id| Some(kind_and_name(doc.get(id).ok()?)))
                .collect()
        };
        let kin = matched(&list(mine)?, &list(theirs)?);
        let index = mine.iter().position(|&m| m == id)?;
        at = (id, theirs[kin[index]?]);
    }
    Some(at.1)
}

/// What can be kept of its own of `id`, if it is inside an instance.
pub fn own_of(doc: &Document, id: NodeId) -> Option<Own> {
    let node = doc.get(id).ok()?;
    nearest_instance(doc, node.common.parent?)?;
    matches!(node.kind, NodeKind::Vector(_) | NodeKind::Text(_)).then_some(node.common.own)
}

/// The commands that make `id` keep `own` for itself. What it no longer
/// keeps goes back to what the other instances have.
pub(crate) fn own_commands(doc: &Document, id: NodeId, own: Own) -> Result<Vec<Command>> {
    let node = doc.get(id)?;
    let Some(before) = own_of(doc, id).filter(|before| *before != own) else {
        return Ok(Vec::new());
    };
    let mut commands = vec![Command::SetOwn { id, own }];
    let Some((instance, symbol, _)) = node.common.parent.and_then(|p| nearest_instance(doc, p))
    else {
        return Ok(commands);
    };
    // The first that does not keep the same of its own speaks for them all.
    let others: Vec<&Node> = instances(doc)
        .into_iter()
        .filter(|&(other, s)| s == symbol && other != instance)
        .filter_map(|(other, _)| doc.get(counterpart(doc, instance, other, id)?).ok())
        .collect();
    if before.text
        && !own.text
        && let Some(NodeKind::Text(text)) =
            others.iter().find(|n| !n.common.own.text).map(|n| &n.kind)
    {
        commands.push(Command::SetText {
            id,
            content: text.content.clone(),
            spans: text.spans.clone(),
        });
    }
    if before.paint
        && !own.paint
        && let Some(kin) = others.iter().find(|n| !n.common.own.paint)
    {
        let (fill, stroke) = match &kin.kind {
            NodeKind::Vector(v) => (v.fill.clone(), Some(v.stroke)),
            NodeKind::Text(t) => (t.fill.clone(), None),
            _ => return Ok(commands),
        };
        commands.push(Command::SetFill { id, fill });
        if let Some(stroke) = stroke {
            commands.push(Command::SetStroke { id, stroke });
        }
    }
    Ok(commands)
}

/// The commands that make every layer directly of `id`'s — not of an
/// instance inside it — keep nothing: for a group about to become a symbol,
/// or no longer one.
pub(crate) fn forget_own(doc: &Document, id: NodeId, into: &mut Vec<Command>) -> Result<()> {
    if !doc.get(id)?.common.own.is_none() {
        into.push(Command::SetOwn {
            id,
            own: Own::default(),
        });
    }
    if matches!(doc.get(id)?.kind, NodeKind::Group(_)) {
        for &child in doc.children_of(id)? {
            if symbol_of(doc, child).is_none() {
                forget_own(doc, child, into)?;
            }
        }
    }
    Ok(())
}

/// The command that gives `to` copies of what is in `from`, for what it had,
/// but for what either keeps of its own.
fn copy_contents(doc: &mut Document, from: NodeId, to: NodeId) -> Result<Command> {
    let mut commands: Vec<Command> = doc
        .children_of(to)?
        .iter()
        .map(|&id| Command::Detach { id })
        .collect();
    let mut source = tree(doc, from)?;
    let had = tree(doc, to)?;
    keep_own(&mut source, &had);
    if stack(&source.node) != stack(&had.node) {
        commands.push(Command::SetStack {
            id: to,
            stack: stack(&source.node),
        });
    }
    if doc.get(to)?.common.clip != source.node.common.clip {
        commands.push(Command::SetClip {
            id: to,
            clip: source.node.common.clip,
        });
    }
    for (index, child) in source.children.into_iter().enumerate() {
        let id = instantiate(doc, child, &mut commands);
        commands.push(Command::Attach {
            id,
            parent: to,
            index,
        });
    }
    Ok(Command::Batch(commands))
}

/// The groups `command` changes the inside of: the parent of each layer it
/// touches, and the one it puts a layer into. Read once the command, and so
/// not yet its inverse, has run: a layer taken away has no parent any more,
/// but its inverse says where it goes back.
fn contents_changed(doc: &Document, command: &Command, into: &mut Vec<NodeId>) {
    match command {
        Command::Batch(commands) => {
            for command in commands {
                contents_changed(doc, command, into);
            }
        }
        Command::InsertNode { parent, .. } | Command::Attach { parent, .. } => into.push(*parent),
        // Whether a group clips or lays out is about what is in it.
        Command::SetClip { id, .. } | Command::SetStack { id, .. } => into.push(*id),
        // Not a change to look at, and one `follow` makes itself.
        Command::SetSymbol { .. } | Command::SetOwn { .. } => {}
        _ => {
            if let Some(parent) = command
                .target()
                .and_then(|id| doc.get(id).ok()?.common.parent)
            {
                into.push(parent);
            }
        }
    }
}

/// The innermost instance `id` is in, or is, with its symbol and how deep
/// it sits.
fn nearest_instance(doc: &Document, id: NodeId) -> Option<(NodeId, u32, usize)> {
    let mut cursor = Some(id);
    while let Some(at) = cursor {
        let node = doc.get(at).ok()?;
        if let Some(symbol) = symbol_of(doc, at) {
            let mut depth = 0;
            let mut above = node.common.parent;
            while let Some(parent) = above {
                depth += 1;
                above = doc.get(parent).ok()?.common.parent;
            }
            return Some((at, symbol, depth));
        }
        cursor = node.common.parent;
    }
    None
}
