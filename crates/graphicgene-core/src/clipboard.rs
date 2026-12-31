//! Copy, paste and duplicate: nodes as self-contained JSON, pasted with
//! fresh ids.
//!
//! Core does no IO. Copying returns text and pasting takes it; the app layer
//! moves it through the system clipboard. The text is marked and versioned,
//! so a paste can tell its own from whatever else is on the clipboard.
//!
//! Copied nodes carry their place on the page — the top-level ones their
//! world transform — so a paste lands exactly where the copy came from,
//! into this document or another one, as in Figma.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::command::Command;
use crate::doc::{Document, StoredFont};
use crate::error::Result;
use crate::geom::{Affine, Bounds, Shape, Size, empty_bounds, is_empty_bounds, union};
use crate::image::StoredImage;
use crate::layers;
use crate::node::{LineCap, LineJoin, Node, NodeId, NodeKind};

/// Marks clipboard text as graphicgene nodes.
const MARK: &str = "graphicgene/nodes";
const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Clip {
    #[serde(rename = "type")]
    mark: String,
    version: u32,
    nodes: Vec<Tree>,
    /// The files of the pictures among `nodes`, so they paste into another
    /// document too.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    images: BTreeMap<String, StoredImage>,
    /// The user's fonts the text among `nodes` is set in.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    fonts: BTreeMap<String, StoredFont>,
}

/// A node with its descendants inline, instead of as ids into an arena.
#[derive(Serialize, Deserialize)]
pub(crate) struct Tree {
    pub(crate) node: Node,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) children: Vec<Tree>,
}

/// The clipboard text for `ids` and everything inside them; `None` when
/// there is nothing to copy.
pub fn copy(doc: &Document, ids: &[NodeId]) -> Result<Option<String>> {
    let mut nodes = Vec::new();
    for id in layers::roots(doc, ids)? {
        let mut tree = tree(doc, id)?;
        tree.node.common.transform = doc.world_transform(id)?;
        nodes.push(tree);
    }
    if nodes.is_empty() {
        return Ok(None);
    }
    let mut images = BTreeMap::new();
    for tree in &nodes {
        tree.pictures(&mut |key| {
            if let Some(image) = doc.image(key) {
                images.insert(key.to_owned(), image.clone());
            }
        });
    }
    let mut families = std::collections::BTreeSet::new();
    for tree in &nodes {
        tree.families(&mut families);
    }
    let fonts = doc
        .fonts()
        .iter()
        .filter(|(_, font)| families.contains(&font.family))
        .map(|(key, font)| (key.clone(), font.clone()))
        .collect();
    let clip = Clip {
        mark: MARK.to_owned(),
        version: VERSION,
        nodes,
        images,
        fonts,
    };
    Ok(Some(serde_json::to_string(&clip)?))
}

/// Paste clipboard text into `parent` at `index` among its children — on
/// top of it with `None`: the nodes enter the arena with fresh ids, and the
/// command attaches them, each where it was copied from on the page.
/// Returns the command and the new top-level nodes, or `None` for text that
/// is not graphicgene nodes — anything at all may be on the clipboard, and
/// it is not an error.
pub fn paste(
    doc: &mut Document,
    text: &str,
    parent: NodeId,
    index: Option<usize>,
) -> Result<Option<(Command, Vec<NodeId>)>> {
    let Ok(clip) = serde_json::from_str::<Clip>(text) else {
        return Ok(None);
    };
    if clip.mark != MARK || clip.version > VERSION || clip.nodes.is_empty() {
        return Ok(None);
    }
    for (key, image) in clip.images {
        doc.insert_image(key, image);
    }
    for (key, font) in clip.fonts {
        doc.insert_font(key, font);
    }
    let index = index.unwrap_or(doc.children_of(parent)?.len());
    // Copied nodes carry world transforms; inside a moved group they need
    // local ones that land them in the same place.
    let to_local = doc.world_transform(parent)?.inverse();
    let mut commands = Vec::new();
    let mut pasted = Vec::new();
    let mut nodes = clip.nodes;
    settle_symbols(doc, &mut nodes)?;
    for (offset, mut tree) in nodes.into_iter().enumerate() {
        tree.node.common.transform = to_local * tree.node.common.transform;
        let id = instantiate(doc, tree, &mut commands);
        commands.push(Command::Attach {
            id,
            parent,
            index: index + offset,
        });
        pasted.push(id);
    }
    Ok(Some((Command::Batch(commands), pasted)))
}

/// Copy `ids` in place, each copy directly above its original in the same
/// parent. Returns the command and the copies; `None` with nothing to copy.
pub fn duplicate(doc: &mut Document, ids: &[NodeId]) -> Result<Option<(Command, Vec<NodeId>)>> {
    let mut originals = layers::roots(doc, ids)?;
    if originals.is_empty() {
        return Ok(None);
    }
    // Topmost first: a copy shifts the places above its original, never the
    // ones below, where the originals still to copy are.
    originals.reverse();
    let mut commands = Vec::new();
    let mut copies = Vec::new();
    for original in originals {
        let parent = doc.get(original)?.common.parent;
        let Some(parent) = parent else { continue };
        let index = doc
            .children_of(parent)?
            .iter()
            .position(|&c| c == original)
            .map_or(0, |i| i + 1);
        let tree = tree(doc, original)?;
        let id = instantiate(doc, tree, &mut commands);
        commands.push(Command::Attach { id, parent, index });
        copies.push(id);
    }
    copies.reverse();
    Ok(Some((Command::Batch(commands), copies)))
}

/// Instances copied here stay instances of their symbol. Ones from another
/// document, whose number is taken here by something else — or by what
/// theirs has since become — get a number of their own.
fn settle_symbols(doc: &Document, nodes: &mut [Tree]) -> Result<()> {
    let mut found: BTreeMap<u32, String> = BTreeMap::new();
    for tree in nodes.iter() {
        tree.symbols(&mut found)?;
    }
    if found.is_empty() || !doc.has_symbols() {
        return Ok(());
    }
    let here = crate::symbols::instances(doc);
    let mut next = found
        .keys()
        .next_back()
        .map_or(1, |last| last.wrapping_add(1).max(doc.new_symbol()));
    let mut renumbered = BTreeMap::new();
    for (symbol, contents) in found {
        if let Some(&(id, _)) = here.iter().find(|&&(_, s)| s == symbol)
            && serde_json::to_string(&tree(doc, id)?.children)? != contents
        {
            renumbered.insert(symbol, next);
            next = next.wrapping_add(1);
        }
    }
    for tree in nodes {
        tree.renumber(&renumbered);
    }
    Ok(())
}

impl Tree {
    /// The contents of each symbol with an instance in this tree, as text.
    fn symbols(&self, into: &mut BTreeMap<u32, String>) -> Result<()> {
        if let Some(symbol) = self.node.common.symbol
            && !into.contains_key(&symbol)
        {
            into.insert(symbol, serde_json::to_string(&self.children)?);
        }
        self.children
            .iter()
            .try_for_each(|child| child.symbols(into))
    }

    fn renumber(&mut self, symbols: &BTreeMap<u32, u32>) {
        if let Some(new) = self.node.common.symbol.and_then(|s| symbols.get(&s)) {
            self.node.common.symbol = Some(*new);
        }
        for child in &mut self.children {
            child.renumber(symbols);
        }
    }

    /// The families of every text in this tree.
    fn families(&self, into: &mut std::collections::BTreeSet<String>) {
        if let NodeKind::Text(text) = &self.node.kind {
            into.insert(text.style.family.clone());
        }
        for child in &self.children {
            child.families(into);
        }
    }

    /// Call `f` with the key of every picture in this tree.
    fn pictures(&self, f: &mut impl FnMut(&str)) {
        if let NodeKind::Image(image) = &self.node.kind {
            f(&image.image);
        }
        for child in &self.children {
            child.pictures(f);
        }
    }
}

/// The layers `ids`, with everything inside them, as a document of their
/// own on an artboard cropped to what they paint — strokes included — at
/// the same scale: how a selection is exported, by the exporters a
/// document has. Each keeps where it is on the page and the opacity its
/// groups gave it; pictures keep their files and pixels, text its layout.
/// `None` when they paint nothing.
pub fn extract(doc: &Document, ids: &[NodeId]) -> Result<Option<Document>> {
    let roots = layers::roots(doc, ids)?;
    let mut area = empty_bounds();
    for &id in &roots {
        area = union(area, painted(doc, id, doc.world_transform(id)?)?);
    }
    if is_empty_bounds(area) || area.width() <= 0.0 || area.height() <= 0.0 {
        return Ok(None);
    }
    let mut out = Document::with_artboard(Size::new(area.width(), area.height()));
    let shift = Affine::translate((-area.x0, -area.y0));
    let root = out.root();
    for (index, &id) in roots.iter().enumerate() {
        let mut tree = tree(doc, id)?;
        tree.node.common.transform = shift * doc.world_transform(id)?;
        let mut parent = doc.get(id)?.common.parent;
        while let Some(p) = parent {
            let node = doc.get(p)?;
            tree.node.common.opacity *= node.common.opacity;
            parent = node.common.parent;
        }
        let mut keys = Vec::new();
        tree.pictures(&mut |key| keys.push(key.to_owned()));
        for key in keys {
            if let Some(image) = doc.image(&key) {
                out.insert_image(key, image.clone());
            }
        }
        let id = place(&mut out, tree);
        out.attach(id, root, index)?;
    }
    Ok(Some(out))
}

/// What `id` and its visible descendants paint, on the page: a stroke's
/// outline, not just its path, so a thick or mitred edge is not cut off.
fn painted(doc: &Document, id: NodeId, world: Affine) -> Result<Bounds> {
    let node = doc.get(id)?;
    if !node.common.visible {
        return Ok(empty_bounds());
    }
    let mut area = match &node.kind {
        NodeKind::Vector(vector) => {
            let mut area = if vector.fill.is_some() {
                world.transform_rect_bbox(vector.path.bounding_box())
            } else {
                empty_bounds()
            };
            if let Some(stroke) = vector.stroke {
                let style = kurbo::Stroke::new(stroke.width)
                    .with_caps(match stroke.cap {
                        LineCap::Butt => kurbo::Cap::Butt,
                        LineCap::Round => kurbo::Cap::Round,
                        LineCap::Square => kurbo::Cap::Square,
                    })
                    .with_join(match stroke.join {
                        LineJoin::Miter => kurbo::Join::Miter,
                        LineJoin::Round => kurbo::Join::Round,
                        LineJoin::Bevel => kurbo::Join::Bevel,
                    })
                    .with_miter_limit(4.0);
                let outline = kurbo::stroke(
                    vector.path.elements().iter().copied(),
                    &style,
                    &kurbo::StrokeOpts::default(),
                    0.1,
                );
                area = union(area, world.transform_rect_bbox(outline.bounding_box()));
            }
            area
        }
        _ => node
            .local_bounds()
            .map_or_else(empty_bounds, |b| world.transform_rect_bbox(b)),
    };
    for &child in doc.children_of(id)? {
        let child_world = world * doc.get(child)?.common.transform;
        area = union(area, painted(doc, child, child_world)?);
    }
    Ok(area)
}

/// Put a tree's nodes into `doc` as they are, attached to each other but
/// not to a parent: for a document being built, not edited, so no
/// commands. Returns the top node's id.
fn place(doc: &mut Document, tree: Tree) -> NodeId {
    let Tree { mut node, children } = tree;
    if let NodeKind::Group(group) = &mut node.kind {
        group.children.clear();
    }
    node.common.parent = None;
    let id = doc.insert_detached(node);
    for (index, child) in children.into_iter().enumerate() {
        let child = place(doc, child);
        // A group holds its children: attaching cannot fail.
        let _ = doc.attach(child, id, index);
    }
    id
}

/// `id` and its descendants, cut loose from the arena: no parent, and a
/// group's children inline rather than as ids.
pub(crate) fn tree(doc: &Document, id: NodeId) -> Result<Tree> {
    let mut node = doc.get(id)?.clone();
    node.common.parent = None;
    let mut children = Vec::new();
    if let NodeKind::Group(group) = &mut node.kind {
        for child in std::mem::take(&mut group.children) {
            children.push(tree(doc, child)?);
        }
    }
    Ok(Tree { node, children })
}

/// Put a tree's nodes in the arena, unattached, and add the commands that
/// attach each child to its parent. Returns the top node's id.
///
/// The tree came off the clipboard, so it is not trusted to be well formed:
/// ids inside it are dropped, and so are children under anything but a
/// group.
pub(crate) fn instantiate(doc: &mut Document, tree: Tree, commands: &mut Vec<Command>) -> NodeId {
    let Tree { mut node, children } = tree;
    node.common.parent = None;
    let children = match &mut node.kind {
        NodeKind::Group(group) => {
            group.children.clear();
            children
        }
        NodeKind::Vector(_) | NodeKind::Text(_) | NodeKind::Image(_) | NodeKind::Artboard(_) => {
            Vec::new()
        }
    };
    let id = doc.insert_detached(node);
    for (index, child) in children.into_iter().enumerate() {
        let child = instantiate(doc, child, commands);
        commands.push(Command::Attach {
            id: child,
            parent: id,
            index,
        });
    }
    id
}
