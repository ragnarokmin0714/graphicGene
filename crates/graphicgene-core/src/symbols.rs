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
//! There is no list of symbols kept apart from the artwork: a symbol lasts
//! as long as an instance of it does, and another is placed by copying one.

use crate::clipboard::{instantiate, tree};
use crate::command::Command;
use crate::doc::Document;
use crate::error::Result;
use crate::layers;
use crate::node::{NodeId, NodeKind};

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
/// looking and placed the same inside them.
pub(crate) fn alike(doc: &Document, a: NodeId, b: NodeId) -> Result<bool> {
    let (a, b) = (tree(doc, a)?, tree(doc, b)?);
    Ok(a.node.common.clip == b.node.common.clip
        && a.children.len() == b.children.len()
        && serde_json::to_string(&a.children)? == serde_json::to_string(&b.children)?)
}

/// The command that gives `to` copies of what is in `from`, for what it had.
fn copy_contents(doc: &mut Document, from: NodeId, to: NodeId) -> Result<Command> {
    let mut commands: Vec<Command> = doc
        .children_of(to)?
        .iter()
        .map(|&id| Command::Detach { id })
        .collect();
    let source = tree(doc, from)?;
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
        // Whether a group clips is about what is in it.
        Command::SetClip { id, .. } => into.push(*id),
        // Not a change to look at, and one `follow` makes itself.
        Command::SetSymbol { .. } => {}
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
