//! The render scene: a flat snapshot of what to draw.
//!
//! The renderer never walks the live document. Editing and drawing are
//! separate stages so that the document can be mutated freely without the
//! renderer being exposed to partially-applied state, and so the snapshot can
//! later be handed to another thread or a GPU backend unchanged.
//!
//! The scene is kept up to date from the document's change log rather than
//! rebuilt: `update` refreshes only the items of nodes that changed, and
//! reports the area that needs redrawing — where those items were, and where
//! they are now. Only a change to the tree's shape rebuilds it.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use graphicgene_core::color::LinearRgba;
use graphicgene_core::doc::{Changes, Document};
use graphicgene_core::error::Result;
use graphicgene_core::geom::{
    Affine, BezPath, Bounds, Rect, Shape, Vec2, empty_bounds, is_empty_bounds, union,
};
use graphicgene_core::image::Bitmap;
use graphicgene_core::node::{BlendMode, Effects, FillRule, Node, NodeId, NodeKind, Stroke};
use graphicgene_core::paint::Paint;
use graphicgene_core::text::TextLayout;

/// Antialiasing touches up to a pixel beyond a shape's edge — a *device*
/// pixel, whatever the zoom, which is why it is added after the view
/// transform (`device_area`) and not to the document-space bounds.
pub const AA_MARGIN: f64 = 1.0;
/// How far a stroke can reach past its path, in stroke widths: half the
/// width, times the renderer's miter limit of 4 for sharp corners.
const STROKE_REACH: f64 = 2.0;

/// The device pixels a document-space area can touch once drawn through
/// `view` (document to device): what to cull against and what to redraw.
pub fn device_area(view: Affine, area: Bounds) -> Bounds {
    view.transform_rect_bbox(area).inflate(AA_MARGIN, AA_MARGIN)
}

/// What a picture is drawn as until its pixels come: a light grey.
const PICTURE_PENDING: LinearRgba = LinearRgba::new(0.6, 0.6, 0.6, 1.0);

/// One drawable, with its world transform and accumulated opacity baked in.
#[derive(Debug, Clone)]
pub struct RenderItem {
    pub node: NodeId,
    pub transform: Affine,
    pub path: BezPath,
    pub fill: Option<Paint>,
    pub fill_rule: FillRule,
    pub stroke: Option<Stroke>,
    /// What a stroke drawn with a brush covers, filled non-zero in the
    /// stroke's colour, in place of stroking `path`. Costs a fit of curves
    /// to make, so it is shared with the item's next version while the
    /// path, the width and the brush stay: a drag never makes it again.
    pub brushed: Option<Arc<BezPath>>,
    /// A placed picture's pixels, drawn over `path`'s box in place of a
    /// fill. A picture whose pixels have not come yet has none, and is
    /// drawn as its box in `PICTURE_PENDING`.
    pub image: Option<Arc<Bitmap>>,
    /// Glyphs whose span gives them a fill of their own, drawn after
    /// `path`, in the same place.
    pub coloured: Option<Arc<TextLayout>>,
    /// The path's own bounding box, before `transform`: the box a gradient
    /// fill's unit square stretches over.
    pub paint_box: Bounds,
    pub opacity: f32,
    pub blend_mode: BlendMode,
    /// Document-space bounds of everything this item draws, stroke
    /// included; `device_area` adds the antialiasing margin.
    pub bounds: Bounds,
}

/// The page the artwork sits on, drawn under it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Artboard {
    pub rect: Rect,
    pub fill: LinearRgba,
}

#[derive(Debug, Clone, Default)]
pub struct RenderScene {
    /// Back to front.
    pub items: Vec<RenderItem>,
    /// Runs of `items` drawn into a buffer of their own and composited as
    /// one, by where they start, outer before inner (see `RenderLayer`).
    pub layers: Vec<RenderLayer>,
    /// What the canvas is cleared to before drawing — the backdrop around
    /// the artboard. `None` is transparent.
    pub background: Option<LinearRgba>,
    /// The pages, drawn under the artwork; taken from the document on every
    /// rebuild.
    pub artboards: Vec<Artboard>,
    /// Draw every item as a hairline of its path, unfilled — Illustrator's
    /// outline view, for finding shapes under others. Per-viewer, like
    /// `background`: a renderer reads it, the document never holds it.
    pub outline: bool,
    /// Where each vector node's item is in `items`.
    index: HashMap<NodeId, usize>,
    /// Where each layer's node is in `layers`.
    layer_index: HashMap<NodeId, usize>,
    /// During a rebuild, the items it replaces that had a `brushed` shape.
    replaced: HashMap<NodeId, RenderItem>,
}

/// A node drawn into a buffer of its own, then composited onto what is
/// under it as one picture — what a group's opacity, blend mode, clipping
/// mask and effects need, and a shape's effects. Its items are the run
/// `items` of the scene's list, drawn with their opacity relative to it.
///
/// A node is a layer only when it needs to be (`isolates`): a plain group
/// is no more than a transform, and its shapes draw straight onto the
/// canvas, as they always have.
#[derive(Debug, Clone)]
pub struct RenderLayer {
    pub node: NodeId,
    pub items: Range<usize>,
    pub opacity: f32,
    pub blend_mode: BlendMode,
    /// A clipping mask's shape, on the page.
    pub clip: Option<ClipShape>,
    pub effects: Effects,
    /// Document-space bounds of everything the layer draws, effects
    /// included, and no further than its clip.
    pub bounds: Bounds,
}

/// The shape a clipping mask clips to.
#[derive(Debug, Clone)]
pub struct ClipShape {
    pub path: BezPath,
    /// The shape's own space to the document.
    pub transform: Affine,
    pub fill_rule: FillRule,
}

/// The part of the canvas an update invalidated.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Damage {
    /// Nothing on screen changed.
    None,
    /// Only this document-space area needs redrawing; map it with
    /// `device_area`.
    Region(Bounds),
    /// Redraw everything.
    Everything,
}

impl RenderScene {
    /// Flatten a document into a draw list, back to front.
    pub fn build(doc: &Document) -> Result<Self> {
        let mut scene = Self::default();
        scene.rebuild(doc)?;
        Ok(scene)
    }

    /// Bring the scene up to date with `changes` and report what to redraw.
    ///
    /// Items are refreshed in place for each changed node and its subtree.
    /// A change to the tree's shape — or a node appearing or disappearing,
    /// or becoming a layer or ceasing to be one — changes the lists
    /// themselves, so the scene is rebuilt and everything redrawn; those
    /// are single events, never the per-frame path.
    pub fn update(&mut self, doc: &Document, changes: &Changes) -> Result<Damage> {
        if changes.everything || changes.structure {
            self.rebuild(doc)?;
            return Ok(Damage::Everything);
        }
        let mut region = empty_bounds();
        for &changed in &changes.nodes {
            // An artboard moved or resized: rare enough to redraw it all.
            if doc.is_artboard(changed) {
                self.rebuild(doc)?;
                return Ok(Damage::Everything);
            }
            if !doc.contains(changed) || !doc.is_attached(changed) {
                continue;
            }
            // A clipping mask's shape is drawn as its group's clip.
            let mut id = changed;
            if let Some(parent) = doc.get(id)?.common.parent
                && clip_shape(doc, parent, Affine::IDENTITY)?.is_some()
                && doc.children_of(parent)?.last() == Some(&id)
            {
                id = parent;
            }
            let (transform, opacity, visible) = ancestry(doc, id)?;
            if !self.refresh(doc, id, transform, opacity, visible, &mut region)? {
                self.rebuild(doc)?;
                return Ok(Damage::Everything);
            }
            // The layers around it may have grown or shrunk, and a shadow
            // or a blur moves with what it is made from.
            let mut cursor = doc.get(id)?.common.parent;
            while let Some(ancestor) = cursor {
                if let Some(&i) = self.layer_index.get(&ancestor) {
                    let before = self.layers[i].bounds;
                    self.layers[i].bounds = self.layer_bounds(i);
                    if !self.layers[i].effects.is_none() {
                        region = union(union(region, before), self.layers[i].bounds);
                    }
                }
                cursor = doc.get(ancestor)?.common.parent;
            }
        }
        Ok(if is_empty_bounds(region) {
            Damage::None
        } else {
            Damage::Region(region)
        })
    }

    pub fn bounds(&self) -> Option<Bounds> {
        self.items
            .iter()
            .map(|i| i.bounds)
            .chain(self.layers.iter().map(|l| l.bounds))
            .reduce(|a, b| a.union(b))
    }

    fn rebuild(&mut self, doc: &Document) -> Result<()> {
        self.replaced = self
            .items
            .drain(..)
            .filter(|item| item.brushed.is_some())
            .map(|item| (item.node, item))
            .collect();
        self.index.clear();
        self.layers.clear();
        self.layer_index.clear();
        self.artboards = doc
            .artboards()
            .into_iter()
            .map(|board| Artboard {
                rect: board.rect,
                fill: LinearRgba::WHITE,
            })
            .collect();
        let visited = self.visit(doc, doc.root(), Affine::IDENTITY, 1.0);
        self.replaced = HashMap::new();
        visited
    }

    fn visit(
        &mut self,
        doc: &Document,
        id: NodeId,
        parent_transform: Affine,
        parent_opacity: f32,
    ) -> Result<()> {
        let node = doc.get(id)?;
        if !node.common.visible || node.common.opacity <= 0.0 {
            return Ok(());
        }
        let transform = parent_transform * node.common.transform;
        let layer = isolates(doc, id)?.then_some(self.layers.len());
        let opacity = match layer {
            Some(_) => {
                self.layers.push(RenderLayer {
                    node: id,
                    items: self.items.len()..self.items.len(),
                    opacity: parent_opacity * node.common.opacity,
                    blend_mode: node.common.blend_mode,
                    clip: clip_shape(doc, id, transform)?,
                    effects: node.common.effects,
                    bounds: empty_bounds(),
                });
                1.0
            }
            None => parent_opacity * node.common.opacity,
        };
        let blend = if layer.is_some() {
            BlendMode::Normal
        } else {
            node.common.blend_mode
        };

        let before = self.replaced.get(&id);
        if let Some(item) = item(doc, id, node, transform, opacity, blend, before) {
            self.index.insert(id, self.items.len());
            self.items.push(item);
        }
        for &child in drawn_children(doc, id)? {
            self.visit(doc, child, transform, opacity)?;
        }
        if let Some(i) = layer {
            self.layers[i].items.end = self.items.len();
            if self.layers[i].items.is_empty() {
                // Nothing in it is drawn; nor is anything nested in it.
                self.layers.truncate(i);
            } else {
                self.layers[i].bounds = self.layer_bounds(i);
                self.layer_index.insert(id, i);
            }
        }
        Ok(())
    }

    /// Recompute the items of `id`'s subtree, growing `region` by where each
    /// one was and now is. Returns false if an item or a layer would have
    /// to appear or disappear, which only a rebuild can do.
    fn refresh(
        &mut self,
        doc: &Document,
        id: NodeId,
        parent_transform: Affine,
        parent_opacity: f32,
        parent_visible: bool,
        region: &mut Bounds,
    ) -> Result<bool> {
        let node = doc.get(id)?;
        // The same test `visit` applies, carried down the subtree.
        let visible = parent_visible && node.common.visible && node.common.opacity > 0.0;
        let transform = parent_transform * node.common.transform;
        let isolated = visible && isolates(doc, id)?;
        let layer = match (isolated, self.layer_index.get(&id)) {
            (true, Some(&i)) => Some(i),
            (false, None) => None,
            // A layer appearing or going, or one that was empty.
            _ => return Ok(false),
        };
        let opacity = match layer {
            Some(i) => {
                let clip = clip_shape(doc, id, transform)?;
                if clip.is_some() != self.layers[i].clip.is_some() {
                    // The topmost child starts or stops being drawn.
                    return Ok(false);
                }
                let fresh = RenderLayer {
                    node: id,
                    items: self.layers[i].items.clone(),
                    opacity: parent_opacity * node.common.opacity,
                    blend_mode: node.common.blend_mode,
                    clip,
                    effects: node.common.effects,
                    bounds: self.layers[i].bounds,
                };
                self.layers[i] = fresh;
                1.0
            }
            None => parent_opacity * node.common.opacity,
        };
        let blend = if layer.is_some() {
            BlendMode::Normal
        } else {
            node.common.blend_mode
        };

        let fresh = if visible {
            let before = self.index.get(&id).map(|&i| &self.items[i]);
            item(doc, id, node, transform, opacity, blend, before)
        } else {
            None
        };
        match (fresh, self.index.get(&id)) {
            (Some(fresh), Some(&i)) => {
                *region = union(union(*region, self.items[i].bounds), fresh.bounds);
                self.items[i] = fresh;
            }
            (None, None) => {}
            _ => return Ok(false),
        }
        for &child in drawn_children(doc, id)? {
            if !self.refresh(doc, child, transform, opacity, visible, region)? {
                return Ok(false);
            }
        }
        if let Some(i) = layer {
            // Where it drew before and where it draws now: its opacity,
            // blend, clip or effects may be what changed.
            let before = self.layers[i].bounds;
            self.layers[i].bounds = self.layer_bounds(i);
            *region = union(union(*region, before), self.layers[i].bounds);
        }
        Ok(true)
    }

    /// What layer `i` draws: its items and the layers inside it, spread by
    /// its effects, and held to its clip.
    fn layer_bounds(&self, i: usize) -> Bounds {
        let layer = &self.layers[i];
        let mut bounds = self.items[layer.items.clone()]
            .iter()
            .map(|item| item.bounds)
            .fold(empty_bounds(), union);
        for inner in &self.layers[i + 1..] {
            if inner.items.start >= layer.items.end {
                break;
            }
            bounds = union(bounds, inner.bounds);
        }
        if is_empty_bounds(bounds) {
            return bounds;
        }
        if let Some(clip) = &layer.clip {
            let shape = clip.transform.transform_rect_bbox(clip.path.bounding_box());
            bounds = bounds.intersect(shape);
            if bounds.width() < 0.0 || bounds.height() < 0.0 {
                return empty_bounds();
            }
        }
        let mut spread = bounds;
        if layer.effects.blur > 0.0 {
            let r = layer.effects.blur * 1.5;
            spread = union(spread, bounds.inflate(r, r));
        }
        if let Some(shadow) = layer.effects.shadow {
            let r = shadow.blur.max(0.0) * 1.5;
            let moved = bounds + Vec2::new(shadow.x, shadow.y);
            spread = union(spread, moved.inflate(r, r));
        }
        spread
    }
}

/// Whether `id` is drawn as a layer of its own (see `RenderLayer`): a
/// group with an opacity, a blend mode, a clipping mask or effects, or
/// anything with effects.
pub fn isolates(doc: &Document, id: NodeId) -> Result<bool> {
    let node = doc.get(id)?;
    if !node.common.effects.is_none() {
        return Ok(true);
    }
    Ok(match node.kind {
        NodeKind::Group(_) => {
            id != doc.root()
                && (node.common.opacity < 1.0
                    || node.common.blend_mode != BlendMode::Normal
                    || clip_shape(doc, id, Affine::IDENTITY)?.is_some())
        }
        _ => false,
    })
}

/// A clipping mask's shape: a clip group's topmost child, if it is a shape
/// to clip with. `world` is the group's own transform to the page.
fn clip_shape(doc: &Document, id: NodeId, world: Affine) -> Result<Option<ClipShape>> {
    let node = doc.get(id)?;
    let NodeKind::Group(group) = &node.kind else {
        return Ok(None);
    };
    if !node.common.clip {
        return Ok(None);
    }
    let Some(&top) = group.children.last() else {
        return Ok(None);
    };
    let child = doc.get(top)?;
    Ok(match &child.kind {
        NodeKind::Vector(vector) => Some(ClipShape {
            path: vector.path.clone(),
            transform: world * child.common.transform,
            fill_rule: vector.fill_rule,
        }),
        _ => None,
    })
}

/// The children drawn as themselves: all but a clipping mask's shape.
fn drawn_children(doc: &Document, id: NodeId) -> Result<&[NodeId]> {
    let children = doc.children_of(id)?;
    if clip_shape(doc, id, Affine::IDENTITY)?.is_some() {
        return Ok(&children[..children.len() - 1]);
    }
    Ok(children)
}

/// The accumulated transform and opacity above `id`, and whether every
/// ancestor is drawn at all — the state `visit` would arrive at `id` with.
/// Opacity starts again at each layer, which carries its own.
fn ancestry(doc: &Document, id: NodeId) -> Result<(Affine, f32, bool)> {
    let mut chain = Vec::new();
    let mut cursor = doc.get(id)?.common.parent;
    while let Some(ancestor) = cursor {
        chain.push(ancestor);
        cursor = doc.get(ancestor)?.common.parent;
    }
    let (mut transform, mut opacity, mut visible) = (Affine::IDENTITY, 1.0f32, true);
    for &ancestor in chain.iter().rev() {
        let common = &doc.get(ancestor)?.common;
        transform *= common.transform;
        opacity = if isolates(doc, ancestor)? {
            1.0
        } else {
            opacity * common.opacity
        };
        visible &= common.visible && common.opacity > 0.0;
    }
    Ok((transform, opacity, visible))
}

/// What `node` draws itself, if anything: a vector's path, text's glyph
/// outlines once the layout pass has set them, or a picture. `before` is
/// what it drew last, for what can be kept.
fn item(
    doc: &Document,
    id: NodeId,
    node: &Node,
    transform: Affine,
    opacity: f32,
    blend_mode: BlendMode,
    before: Option<&RenderItem>,
) -> Option<RenderItem> {
    let picture;
    let pending;
    let mut image = None;
    let mut coloured = None;
    let (path, fill, fill_rule, stroke) = match &node.kind {
        NodeKind::Vector(vector) => (&vector.path, &vector.fill, vector.fill_rule, vector.stroke),
        NodeKind::Text(text) => {
            let layout = text.layout.as_ref()?;
            if !layout.coloured.is_empty() {
                coloured = Some(layout.clone());
            }
            (&layout.path, &text.fill, FillRule::NonZero, None)
        }
        NodeKind::Image(node) => {
            picture = node.bounds().to_path(0.1);
            image = doc.image(&node.image).and_then(|i| i.pixels.clone());
            pending = image.is_none().then_some(Paint::Solid(PICTURE_PENDING));
            (&picture, &pending, FillRule::NonZero, None)
        }
        NodeKind::Group(_) | NodeKind::Artboard(_) => return None,
    };
    let reach = stroke.map_or(0.0, |s: Stroke| s.width * STROKE_REACH);
    let paint_box = match &coloured {
        Some(layout) => layout.ink_bounds(),
        None => path.bounding_box(),
    };
    let bounds = transform.transform_rect_bbox(paint_box.inflate(reach, reach));
    Some(RenderItem {
        node: id,
        transform,
        path: path.clone(),
        // A clone allocates only for a gradient, for its stops.
        fill: fill.clone(),
        fill_rule,
        stroke,
        brushed: stroke
            .filter(|s| s.brush.is_some())
            .map(|s| brushed(path, &s, before)),
        image,
        coloured,
        paint_box,
        opacity,
        blend_mode,
        bounds,
    })
}

/// What a stroke drawn with a brush covers: `before`'s, if the path, the
/// width and the brush are still the same.
fn brushed(path: &BezPath, stroke: &Stroke, before: Option<&RenderItem>) -> Arc<BezPath> {
    if let Some(before) = before
        && let (Some(kept), Some(last)) = (&before.brushed, before.stroke)
        && (last.width, last.brush) == (stroke.width, stroke.brush)
        && before.path == *path
    {
        return kept.clone();
    }
    let accuracy = graphicgene_core::stroke::drawing_accuracy(stroke.width);
    Arc::new(graphicgene_core::stroke::outline(path, stroke, accuracy))
}
