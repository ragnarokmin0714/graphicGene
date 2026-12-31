//! The document: an arena of nodes plus a root.
//!
//! Nodes live in a `SlotMap` rather than an `Rc<RefCell<..>>` tree. Arena
//! storage is cache-friendly, serializable, and gives the stable identity that
//! components and any future collaboration model both depend on.
//!
//! The document also keeps a log of what changed since it was last asked
//! (`take_changes`). Every mutation goes through `get_mut`, `attach` or
//! `detach`, so recording there cannot be bypassed — which is what lets the
//! renderer redraw only what moved instead of trusting callers to report it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use slotmap::SlotMap;

use crate::error::{CoreError, Result};
use crate::geom::{Affine, BezPath, Bounds, Point, Rect, Size, empty_bounds, union};
use crate::image::{Bitmap, StoredImage};
use crate::node::{Node, NodeId, NodeKind};

/// A font file kept in a document.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredFont {
    pub family: String,
    pub weight: u16,
    #[serde(with = "crate::image::base64")]
    pub data: Vec<u8>,
}

/// One artboard, as the rest of the core asks for it: on the page.
#[derive(Debug, Clone, PartialEq)]
pub struct Artboard {
    pub id: NodeId,
    pub name: String,
    pub rect: Rect,
}

/// The artboard every v0.1 document was drawn on, and the size of a new one.
pub const DEFAULT_ARTBOARD: Size = Size::new(800.0, 600.0);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Document {
    nodes: SlotMap<NodeId, Node>,
    root: NodeId,
    /// The root of the artboards: a group holding one artboard node per
    /// page, in order, beside the layer tree rather than in it — the
    /// layers, hit-testing and selecting all are about artwork. Missing
    /// from files before version 9; `ensure_artboards` makes it then.
    #[serde(default)]
    boards: Option<NodeId>,
    /// The one page of files before version 9, from (0, 0): read, to make
    /// it the first artboard, and never written again. Files from before
    /// it was recorded were all drawn on the default.
    #[serde(rename = "artboard", default = "default_artboard", skip_serializing)]
    legacy_artboard: Size,
    /// Ruler guides. They draw nothing, so changing them redraws nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    guides: Vec<crate::guides::Guideline>,
    /// Placed pictures' files, by key (see `image.rs`): once each, however
    /// many layers show it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    images: BTreeMap<String, StoredImage>,
    /// Fonts the user brought, kept with the document so it opens the same
    /// anywhere, by a key from their bytes. The bundled families are not
    /// here: whoever opens a document supplies those.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    fonts: BTreeMap<String, StoredFont>,
    /// Not saved: a document fresh from a file has changed "everything".
    #[serde(skip, default = "Changes::everything")]
    changes: Changes,
    /// Bumped on every attach and detach. Not saved.
    #[serde(skip)]
    structure_version: u64,
}

/// What changed in a document since the last `take_changes`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    /// Nodes whose own fields may have changed — transform, path, paint,
    /// visibility and so on. Recorded conservatively: asking for a node
    /// mutably counts, whether or not anything was then written.
    pub nodes: BTreeSet<NodeId>,
    /// The tree's shape changed: a node was attached or detached.
    pub structure: bool,
    /// Treat everything as changed: a new document, or one just loaded.
    pub everything: bool,
}

impl Changes {
    pub fn everything() -> Self {
        Self {
            everything: true,
            ..Self::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        !self.everything && !self.structure && self.nodes.is_empty()
    }
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        let mut nodes = SlotMap::with_key();
        let root = nodes.insert(Node::group("Root"));
        let mut doc = Self {
            nodes,
            root,
            boards: None,
            legacy_artboard: DEFAULT_ARTBOARD,
            guides: Vec::new(),
            images: BTreeMap::new(),
            fonts: BTreeMap::new(),
            changes: Changes::everything(),
            structure_version: 0,
        };
        doc.ensure_artboards();
        doc
    }

    /// A new, empty document on one artboard of the given size.
    pub fn with_artboard(artboard: Size) -> Self {
        let mut doc = Self {
            legacy_artboard: artboard,
            ..Self::new()
        };
        doc.boards = None;
        doc.ensure_artboards();
        doc
    }

    /// Give a document its artboard root and at least one artboard: a new
    /// one, or one read from a file before version 9, whose single page
    /// becomes "Artboard 1".
    pub fn ensure_artboards(&mut self) {
        let boards = match self.boards.filter(|&b| self.nodes.contains_key(b)) {
            Some(boards) => boards,
            None => {
                let boards = self.nodes.insert(Node::group("Artboards"));
                self.boards = Some(boards);
                boards
            }
        };
        let empty = self.nodes[boards]
            .children()
            .is_none_or(<[NodeId]>::is_empty);
        if empty {
            let size = self.legacy_artboard;
            let board = self
                .nodes
                .insert(Node::artboard("Artboard 1", size.width, size.height));
            self.nodes[board].common.parent = Some(boards);
            if let Some(children) = self.nodes[boards].children_mut() {
                children.push(board);
            }
        }
    }

    /// The artboard root: what new artboards are attached to.
    pub fn boards(&self) -> NodeId {
        self.boards.expect("every document has its artboards")
    }

    /// Every artboard, in order, with its place on the page.
    pub fn artboards(&self) -> Vec<Artboard> {
        let Some(children) = self
            .boards
            .and_then(|b| self.nodes.get(b))
            .and_then(Node::children)
        else {
            return Vec::new();
        };
        children
            .iter()
            .filter_map(|&id| {
                let node = self.nodes.get(id)?;
                let NodeKind::Artboard(board) = &node.kind else {
                    return None;
                };
                let origin = node.common.transform.translation();
                Some(Artboard {
                    id,
                    name: node.common.name.clone(),
                    rect: Rect::new(
                        origin.x,
                        origin.y,
                        origin.x + board.width,
                        origin.y + board.height,
                    ),
                })
            })
            .collect()
    }

    /// The first artboard: where a new document's artwork goes, and what
    /// a page that shows one artboard shows.
    pub fn primary_artboard(&self) -> Artboard {
        self.artboards().into_iter().next().unwrap_or(Artboard {
            id: self.root,
            name: String::new(),
            rect: Rect::from_origin_size(Point::ZERO, DEFAULT_ARTBOARD),
        })
    }

    /// The first artboard's size: all most documents have.
    pub fn artboard(&self) -> Size {
        self.primary_artboard().rect.size()
    }

    /// The artboard `area` is on: the one holding its centre, else the one
    /// it overlaps most, else the first.
    pub fn artboard_for(&self, area: Bounds) -> Artboard {
        let boards = self.artboards();
        let centre = area.center();
        if let Some(board) = boards.iter().find(|b| b.rect.contains(centre)) {
            return board.clone();
        }
        boards
            .iter()
            .map(|b| (b.rect.intersect(area).area().max(0.0), b))
            .filter(|(overlap, _)| *overlap > 0.0)
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map_or_else(|| self.primary_artboard(), |(_, b)| b.clone())
    }

    /// Whether `id` is an artboard.
    pub fn is_artboard(&self, id: NodeId) -> bool {
        matches!(
            self.nodes.get(id).map(|n| &n.kind),
            Some(NodeKind::Artboard(_))
        )
    }

    pub fn guides(&self) -> &[crate::guides::Guideline] {
        &self.guides
    }

    pub(crate) fn guides_mut(&mut self) -> &mut Vec<crate::guides::Guideline> {
        &mut self.guides
    }

    pub fn root(&self) -> NodeId {
        self.root
    }

    pub fn fonts(&self) -> &BTreeMap<String, StoredFont> {
        &self.fonts
    }

    /// Keep a font file under `key`, unless it is there already. Returns
    /// whether it was new. Like a picture, not an undoable change.
    pub fn insert_font(&mut self, key: String, font: StoredFont) -> bool {
        if self.fonts.contains_key(&key) {
            return false;
        }
        self.fonts.insert(key, font);
        true
    }

    pub fn images(&self) -> &BTreeMap<String, StoredImage> {
        &self.images
    }

    pub fn image(&self, key: &str) -> Option<&StoredImage> {
        self.images.get(key)
    }

    /// Store a picture's file under `key`, unless it is there already.
    /// Returns whether it was new. Not an undoable change: what is stored
    /// stays, as detached nodes do, and saving drops what nothing shows.
    pub fn insert_image(&mut self, key: String, image: StoredImage) -> bool {
        if self.images.contains_key(&key) {
            return false;
        }
        self.images.insert(key, image);
        true
    }

    /// The decoded pixels for picture `key`; the layers showing it redraw.
    /// False for a key not in the store.
    pub fn supply_pixels(&mut self, key: &str, pixels: Bitmap) -> bool {
        let Some(image) = self.images.get_mut(key) else {
            return false;
        };
        image.pixels = Some(Arc::new(pixels));
        let showing: Vec<NodeId> = self
            .nodes
            .iter()
            .filter(|(_, node)| matches!(&node.kind, NodeKind::Image(i) if i.image == key))
            .map(|(id, _)| id)
            .collect();
        for id in showing {
            self.changes.nodes.insert(id);
        }
        true
    }

    /// Pictures in the store with no pixels yet, for the page to decode.
    pub fn missing_pixels(&self) -> Vec<String> {
        self.images
            .iter()
            .filter(|(_, image)| image.pixels.is_none())
            .map(|(key, _)| key.clone())
            .collect()
    }

    pub fn get(&self, id: NodeId) -> Result<&Node> {
        self.nodes.get(id).ok_or(CoreError::MissingNode(id))
    }

    /// Mutable access to a node. Records the node as changed.
    pub fn get_mut(&mut self, id: NodeId) -> Result<&mut Node> {
        let node = self.nodes.get_mut(id).ok_or(CoreError::MissingNode(id))?;
        self.changes.nodes.insert(id);
        Ok(node)
    }

    /// What changed since the last `take_changes`, without taking it: for
    /// the layout pass, which runs just before.
    pub fn pending_changes(&self) -> &Changes {
        &self.changes
    }

    /// Everything that changed since the last call, leaving the log empty.
    pub fn take_changes(&mut self) -> Changes {
        std::mem::take(&mut self.changes)
    }

    /// Counts attaches and detaches since the document was created or
    /// loaded: anything showing the tree's shape can cache on it.
    pub fn structure_version(&self) -> u64 {
        self.structure_version
    }

    fn structure_changed(&mut self, id: NodeId) {
        self.changes.structure = true;
        self.changes.nodes.insert(id);
        self.structure_version += 1;
    }

    /// Whether any node, in the tree or not, is an instance of a symbol.
    pub fn has_symbols(&self) -> bool {
        self.nodes.values().any(|node| node.common.symbol.is_some())
    }

    /// Whether any group, in the tree or not, lays its children out.
    pub fn has_stacks(&self) -> bool {
        self.nodes
            .values()
            .any(|node| matches!(&node.kind, NodeKind::Group(group) if group.stack.is_some()))
    }

    /// A number no symbol here has had, counting those undone.
    pub fn new_symbol(&self) -> u32 {
        self.nodes
            .values()
            .filter_map(|node| node.common.symbol)
            .max()
            .map_or(1, |last| last.wrapping_add(1).max(1))
    }

    pub fn contains(&self, id: NodeId) -> bool {
        self.nodes.contains_key(id)
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Put a node in the arena without attaching it to a parent.
    ///
    /// Undo works by *detaching* rather than deleting, so a node's `NodeId`
    /// survives undo/redo cycles and references to it stay valid.
    pub fn insert_detached(&mut self, node: Node) -> NodeId {
        self.nodes.insert(node)
    }

    pub fn attach(&mut self, id: NodeId, parent: NodeId, index: usize) -> Result<()> {
        if !self.nodes.contains_key(id) {
            return Err(CoreError::MissingNode(id));
        }
        let parent_node = self
            .nodes
            .get_mut(parent)
            .ok_or(CoreError::MissingNode(parent))?;
        let children = parent_node
            .children_mut()
            .ok_or(CoreError::NotAContainer { parent, child: id })?;
        if index > children.len() {
            return Err(CoreError::BadChildIndex {
                index,
                len: children.len(),
            });
        }
        children.insert(index, id);
        self.nodes[id].common.parent = Some(parent);
        self.structure_changed(id);
        Ok(())
    }

    /// Detach a node from its parent, leaving it in the arena.
    ///
    /// Returns where it was, so the operation can be inverted exactly.
    pub fn detach(&mut self, id: NodeId) -> Result<(NodeId, usize)> {
        let parent = self
            .nodes
            .get(id)
            .ok_or(CoreError::MissingNode(id))?
            .common
            .parent
            .ok_or(CoreError::MissingNode(id))?;
        let children = self.nodes[parent]
            .children_mut()
            .ok_or(CoreError::NotAContainer { parent, child: id })?;
        let index = children
            .iter()
            .position(|c| *c == id)
            .ok_or(CoreError::MissingNode(id))?;
        children.remove(index);
        self.nodes[id].common.parent = None;
        self.structure_changed(id);
        Ok((parent, index))
    }

    /// The path of a vector node.
    pub fn vector_path(&self, id: NodeId) -> Result<&BezPath> {
        match &self.get(id)?.kind {
            NodeKind::Vector(vector) => Ok(&vector.path),
            _ => Err(CoreError::NotAVector(id)),
        }
    }

    /// Replace a vector node's path without going through the journal.
    ///
    /// Only for previews during a gesture, which then commit the final path
    /// as a `Command::SetPath` (or restore the original on cancel). Anything
    /// else must use the command, or undo loses track.
    /// A path and the recipe it comes from, written together while a shape
    /// is drawn; see `write_path`.
    pub(crate) fn write_shape(
        &mut self,
        id: NodeId,
        path: BezPath,
        primitive: Option<crate::shape::Primitive>,
    ) -> Result<()> {
        match &mut self.get_mut(id)?.kind {
            NodeKind::Vector(vector) => {
                vector.path = path;
                vector.primitive = primitive.map(Box::new);
                Ok(())
            }
            _ => Err(CoreError::NotAVector(id)),
        }
    }

    pub(crate) fn write_path(&mut self, id: NodeId, path: BezPath) -> Result<()> {
        match &mut self.get_mut(id)?.kind {
            NodeKind::Vector(vector) => {
                vector.path = path;
                Ok(())
            }
            _ => Err(CoreError::NotAVector(id)),
        }
    }

    /// Whether `id` is reachable from the root, or is an artboard. Undo detaches rather than
    /// deletes, so a live id is not necessarily part of the document.
    pub fn is_attached(&self, id: NodeId) -> bool {
        let mut cursor = id;
        loop {
            if cursor == self.root || Some(cursor) == self.boards {
                return true;
            }
            match self.nodes.get(cursor).and_then(|node| node.common.parent) {
                Some(parent) => cursor = parent,
                None => return false,
            }
        }
    }

    /// World transform of `id`'s parent: what maps its local transform into
    /// document space. Identity for the root.
    pub fn parent_world_transform(&self, id: NodeId) -> Result<Affine> {
        match self.get(id)?.common.parent {
            Some(parent) => self.world_transform(parent),
            None => Ok(Affine::IDENTITY),
        }
    }

    pub fn children_of(&self, id: NodeId) -> Result<&[NodeId]> {
        Ok(self.get(id)?.children().unwrap_or(&[]))
    }

    /// Accumulated transform from the document root down to `id`.
    pub fn world_transform(&self, id: NodeId) -> Result<Affine> {
        let mut transform = Affine::IDENTITY;
        let mut chain = Vec::new();
        let mut cursor = Some(id);
        while let Some(current) = cursor {
            let node = self.get(current)?;
            chain.push(node.common.transform);
            cursor = node.common.parent;
        }
        for t in chain.iter().rev() {
            transform *= *t;
        }
        Ok(transform)
    }

    /// The shape a clipping mask clips to: a clip group's topmost child,
    /// when it is a shape. `None` for anything else.
    pub fn clip_child(&self, id: NodeId) -> Option<NodeId> {
        let node = self.nodes.get(id)?;
        let NodeKind::Group(group) = &node.kind else {
            return None;
        };
        let &top = group.children.last()?;
        (node.common.clip && matches!(self.nodes.get(top)?.kind, NodeKind::Vector(_)))
            .then_some(top)
    }

    /// Bounds of a subtree in document space. A clipping mask's are its
    /// shape's: nothing shows outside it.
    pub fn world_bounds(&self, id: NodeId) -> Result<Bounds> {
        self.bounds_at(id, self.world_transform(id)?)
    }

    /// The same in the space of the group it is in.
    pub fn bounds_in_parent(&self, id: NodeId) -> Result<Bounds> {
        self.bounds_at(id, self.get(id)?.common.transform)
    }

    /// The same where `transform` takes the node's own space.
    fn bounds_at(&self, id: NodeId, transform: Affine) -> Result<Bounds> {
        if let Some(clip) = self.clip_child(id) {
            return self.bounds_at(clip, transform * self.get(clip)?.common.transform);
        }
        let mut bounds = match self.get(id)?.local_bounds() {
            Some(b) => transform.transform_rect_bbox(b),
            None => empty_bounds(),
        };
        for &child in self.children_of(id)? {
            let child_at = transform * self.get(child)?.common.transform;
            bounds = union(bounds, self.bounds_at(child, child_at)?);
        }
        Ok(bounds)
    }

    /// Depth-first walk from the root, parents before children.
    ///
    /// This is the order the render scene is built in.
    pub fn walk(&self) -> Vec<NodeId> {
        let mut out = Vec::with_capacity(self.nodes.len());
        let mut stack = vec![self.root];
        while let Some(id) = stack.pop() {
            out.push(id);
            if let Some(children) = self.nodes[id].children() {
                for child in children.iter().rev() {
                    stack.push(*child);
                }
            }
        }
        out
    }

    /// Drop arena entries that are not reachable from the root.
    ///
    /// Detached-but-live nodes are what undo depends on, so this must only run
    /// when the undo history is being discarded (save, close, explicit purge).
    pub fn purge_unreachable(&mut self) {
        let mut reachable: std::collections::HashSet<NodeId> = self.walk().into_iter().collect();
        if let Some(boards) = self.boards {
            reachable.insert(boards);
            if let Some(children) = self.nodes.get(boards).and_then(Node::children) {
                reachable.extend(children.iter().copied());
            }
        }
        self.nodes.retain(|id, _| reachable.contains(&id));
        let shown: BTreeSet<String> = self
            .nodes
            .values()
            .filter_map(|node| match &node.kind {
                NodeKind::Image(image) => Some(image.image.clone()),
                _ => None,
            })
            .collect();
        self.images.retain(|key, _| shown.contains(key));
        let families: BTreeSet<String> = self
            .nodes
            .values()
            .filter_map(|node| match &node.kind {
                NodeKind::Text(text) => Some(text.style.family.clone()),
                _ => None,
            })
            .collect();
        self.fonts.retain(|_, font| families.contains(&font.family));
    }
}

fn default_artboard() -> Size {
    DEFAULT_ARTBOARD
}
