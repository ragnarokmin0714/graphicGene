//! wasm-bindgen bindings: a thin shell over `graphicgene_core::Session`.
//!
//! This is the batching boundary. One call per user interaction, never one
//! call per node — a chatty WASM boundary is the most common way a project
//! like this ends up slow, and it is very hard to undo once the UI depends on
//! the fine-grained shape.
//!
//! Nothing here decides how editing behaves; that is all in the session, so
//! a desktop shell gets the same rules for free. What lives here is what is
//! specific to this shell: node ids as strings, colours as sRGB bytes,
//! results as JSON, the view the canvas shows, and the pixels it is painted
//! from.
//!
//! **The page speaks screen pixels.** Every pointer position and pick
//! tolerance arrives in CSS pixels from the viewport's corner and is mapped
//! into the document here, through the view; the overlay goes back out in
//! screen pixels too. The page never converts coordinates itself.
//!
//! **Pixels never cross the boundary by copy.** `render` redraws only what
//! changed — shifting what it already has when the view only panned — and
//! says where; the page reads those parts in place from wasm memory through
//! `pixelsPtr`.

use std::borrow::Cow;

use graphicgene_core::align::{Align, Distribute};
use graphicgene_core::color::LinearRgba;
use graphicgene_core::command::Command;
use graphicgene_core::doc::Document;
use graphicgene_core::geom::{Affine, BezPath, Ellipse, Point, Rect, Shape, Size, Vec2};
use graphicgene_core::gesture::{GradientEnd, Modifiers, ShapeKind, TransformKind};
use graphicgene_core::guides::GuideAxis;
use graphicgene_core::layers::{Arrange, Drop};
use graphicgene_core::node::{
    BlendMode, Brush, LineCap, LineJoin, Node, NodeId, Shadow, StackAlign, Stroke,
};
use graphicgene_core::paint::{GradientKind, Paint};
use graphicgene_core::path_edit::PressOutcome;
use graphicgene_core::properties::{FillKind, Properties, Property, Shared};
use graphicgene_core::session::Picture;
use graphicgene_core::session::{
    CaretStep, Flip, Grab, LayerKind, Mode, Overlay, PEN_STROKE_WIDTH, PastePlace, Pointer,
    SelectOutcome, Session, Tool,
};
use graphicgene_core::text::TextAlign;
use graphicgene_core::view::{MAX_ZOOM, View};
use graphicgene_render::{
    CpuRenderer, Damage, PixelRect, RenderScene, Renderer, device_area, scroll,
};
use serde_json::{Value, json};
use slotmap::{Key, KeyData};
use tiny_skia::Pixmap;
use wasm_bindgen::Clamped;
use wasm_bindgen::prelude::*;

/// Room left around the artboard when fitting it into the viewport, in
/// screen pixels.
const FIT_PADDING: f64 = 48.0;
/// The backdrop until the page sets its theme's: the light one.
const DEFAULT_BACKDROP: [u8; 3] = [235, 235, 235];

/// Everything the UI talks to.
#[wasm_bindgen]
pub struct Editor {
    session: Session,
    renderer: CpuRenderer,
    /// The viewport's pixels, in device pixels.
    pixmap: Pixmap,
    scene: RenderScene,
    view: View,
    /// The view the pixels were drawn for; `None` when they are not valid.
    shown: Option<View>,
    /// Whether every pixel is what a full redraw would give. Shifting pixels
    /// for a pan leaves edges the old canvas edge cut a hair off, until
    /// `settle` has them redrawn.
    exact: bool,
    /// Whether the page has sized the viewport. Until it does, the viewport
    /// is the artboard at 100% — which is how tests and headless uses see a
    /// document.
    shell_viewport: bool,
    /// Fit the artboard into the viewport at the next chance: a new or a
    /// freshly loaded document.
    fit_pending: bool,
}

#[wasm_bindgen]
impl Editor {
    /// A new document with a `width` × `height` artboard. A document loaded
    /// later brings its own size.
    #[wasm_bindgen(constructor)]
    pub fn new(width: u32, height: u32) -> Result<Editor, JsError> {
        let session = Session::with_artboard(Size::new(width.into(), height.into()));
        let view = View::new(width, height, 1.0);
        let mut scene = RenderScene::default();
        let [r, g, b] = DEFAULT_BACKDROP;
        scene.background = Some(LinearRgba::from_srgb8(r, g, b, 255));
        Ok(Editor {
            pixmap: pixmap_for(&view)?,
            session,
            renderer: CpuRenderer::new(),
            scene,
            view,
            shown: None,
            exact: true,
            shell_viewport: false,
            fit_pending: true,
        })
    }

    /// The canvas's width in device pixels: its backing store must match.
    #[wasm_bindgen(getter)]
    pub fn width(&self) -> u32 {
        self.pixmap.width()
    }

    #[wasm_bindgen(getter)]
    pub fn height(&self) -> u32 {
        self.pixmap.height()
    }

    /// Start dragging a ruler guide: `index` an existing one, or -1 for a
    /// new one along `axis` ("vertical" or "horizontal"), from a ruler. The
    /// pointer's moves go through `pointerMove`; `endGuide` finishes it.
    #[wasm_bindgen(js_name = beginGuide)]
    pub fn begin_guide(&mut self, axis: &str, index: i32, x: f64, y: f64) -> Result<bool, JsError> {
        let axis = match axis {
            "vertical" => GuideAxis::Vertical,
            "horizontal" => GuideAxis::Horizontal,
            _ => return Err(JsError::new("axis is vertical or horizontal")),
        };
        let index = usize::try_from(index).ok();
        let point = self.point(x, y);
        self.session.begin_guide(axis, index, point).map_err(to_js)
    }

    /// Finish a guide drag — with `remove`, dropped back on a ruler — as one
    /// undo step.
    #[wasm_bindgen(js_name = endGuide)]
    pub fn end_guide(&mut self, remove: bool) -> Result<(), JsError> {
        self.session.end_guide(remove).map_err(to_js)
    }

    /// Snap to a grid of `spacing` document units; 0 turns it off.
    #[wasm_bindgen(js_name = setGridSnap)]
    pub fn set_grid_snap(&mut self, spacing: f64) {
        self.session
            .set_grid_snap((spacing > 0.0).then_some(spacing));
    }

    /// Resize the artboard, one undo step; false if it is that size already.
    #[wasm_bindgen(js_name = setArtboard)]
    pub fn set_artboard(&mut self, width: f64, height: f64) -> Result<bool, JsError> {
        self.session.set_artboard(width, height).map_err(to_js)
    }

    /// Pick an artboard, by id, taking up the artboard tool.
    #[wasm_bindgen(js_name = selectArtboard)]
    pub fn select_artboard(&mut self, id: &str) -> Result<bool, JsError> {
        let id = self.id(id)?;
        self.session.select_artboard(id).map_err(to_js)
    }

    /// Add an artboard beside the others, the current one's size, and pick
    /// it.
    #[wasm_bindgen(js_name = addArtboard)]
    pub fn add_artboard(&mut self) -> Result<String, JsError> {
        Ok(encode_id(self.session.add_artboard().map_err(to_js)?))
    }

    /// Put an artboard at `index` in their order; false if it is there.
    #[wasm_bindgen(js_name = moveArtboard)]
    pub fn move_artboard(&mut self, id: &str, index: u32) -> Result<bool, JsError> {
        let id = self.id(id)?;
        self.session
            .move_artboard(id, index as usize)
            .map_err(to_js)
    }

    /// The current artboard's size in document units (see
    /// `Session::current_artboard`).
    #[wasm_bindgen(getter, js_name = artboardWidth)]
    pub fn artboard_width(&self) -> f64 {
        self.current_rect().width()
    }

    #[wasm_bindgen(getter, js_name = artboardHeight)]
    pub fn artboard_height(&self) -> f64 {
        self.current_rect().height()
    }

    /// The current artboard's id and name.
    #[wasm_bindgen(getter, js_name = artboardId)]
    pub fn artboard_id(&self) -> String {
        self.session
            .current_artboard()
            .map_or_else(|_| String::new(), |b| encode_id(b.id))
    }

    #[wasm_bindgen(getter, js_name = artboardName)]
    pub fn artboard_name(&self) -> String {
        self.session
            .current_artboard()
            .map_or_else(|_| String::new(), |b| b.name)
    }

    /// Whether an artboard is picked: the panel then shows it, not the artwork.
    #[wasm_bindgen(getter, js_name = artboardPicked)]
    pub fn artboard_picked(&self) -> bool {
        let doc = self.session.document();
        self.session
            .selection()
            .ids()
            .iter()
            .any(|&id| doc.is_artboard(id))
    }

    /// Every artboard, as JSON: `[{id, name, rect: [x0, y0, x1, y1]}]` in
    /// document units, in order.
    pub fn artboards(&self) -> Result<String, JsError> {
        let list: Vec<Value> = self
            .session
            .document()
            .artboards()
            .into_iter()
            .map(|b| {
                json!({"id": encode_id(b.id), "name": b.name, "rect": [b.rect.x0, b.rect.y0, b.rect.x1, b.rect.y1]})
            })
            .collect();
        to_json(&Value::Array(list))
    }

    // ---- The view ------------------------------------------------------------------

    /// The viewport's size in device pixels, and the device pixel ratio. The
    /// first call also fits the artboard into it.
    #[wasm_bindgen(js_name = setViewport)]
    pub fn set_viewport(&mut self, width: u32, height: u32, dpr: f64) -> Result<(), JsError> {
        self.shell_viewport = true;
        self.view.resize(width, height, dpr);
        if self.fit_pending {
            self.fit(1.0);
        }
        self.sync_pixmap()
    }

    /// Screen pixels per document unit.
    #[wasm_bindgen(getter)]
    pub fn zoom(&self) -> f64 {
        self.view.zoom()
    }

    /// Where the document origin is on screen, in CSS pixels.
    #[wasm_bindgen(getter, js_name = panX)]
    pub fn pan_x(&self) -> f64 {
        self.view.pan().x
    }

    #[wasm_bindgen(getter, js_name = panY)]
    pub fn pan_y(&self) -> f64 {
        self.view.pan().y
    }

    #[wasm_bindgen(getter)]
    pub fn dpr(&self) -> f64 {
        self.view.dpr()
    }

    /// Move the picture by a screen-space offset.
    #[wasm_bindgen(js_name = panBy)]
    pub fn pan_by(&mut self, dx: f64, dy: f64) {
        self.view.pan_by(Vec2::new(dx, dy));
    }

    /// Multiply the zoom by `factor`, keeping the screen point (x, y) still.
    #[wasm_bindgen(js_name = zoomBy)]
    pub fn zoom_by(&mut self, factor: f64, x: f64, y: f64) {
        self.view.zoom_by(factor, Point::new(x, y));
    }

    /// The next power-of-two zoom up, around the viewport's centre.
    #[wasm_bindgen(js_name = zoomIn)]
    pub fn zoom_in(&mut self) {
        let centre = self.centre();
        self.view.zoom_in(centre);
    }

    #[wasm_bindgen(js_name = zoomOut)]
    pub fn zoom_out(&mut self) {
        let centre = self.centre();
        self.view.zoom_out(centre);
    }

    /// Set the zoom, around the viewport's centre.
    #[wasm_bindgen(js_name = zoomTo)]
    pub fn zoom_to(&mut self, zoom: f64) {
        let centre = self.centre();
        self.view.zoom_to(zoom, centre);
    }

    /// Show the whole artboard, as large as it fits.
    #[wasm_bindgen(js_name = zoomToFit)]
    pub fn zoom_to_fit(&mut self) {
        self.fit(MAX_ZOOM);
    }

    /// Fit every artboard in the view: Illustrator's Fit All in Window.
    #[wasm_bindgen(js_name = zoomToFitAll)]
    pub fn zoom_to_fit_all(&mut self) {
        let all = self
            .session
            .document()
            .artboards()
            .into_iter()
            .map(|b| b.rect)
            .reduce(|a, b| a.union(b));
        if let Some(area) = all {
            self.view.fit(area, FIT_PADDING, MAX_ZOOM);
        }
    }

    /// Set zoom and pan exactly, as when restoring a view.
    #[wasm_bindgen(js_name = setView)]
    pub fn set_view(&mut self, zoom: f64, pan_x: f64, pan_y: f64) {
        self.view.set(zoom, Vec2::new(pan_x, pan_y));
    }

    /// The colour around the artboard, as sRGB bytes — the theme's backdrop.
    #[wasm_bindgen(js_name = setBackdrop)]
    pub fn set_backdrop(&mut self, r: u8, g: u8, b: u8) {
        let colour = Some(LinearRgba::from_srgb8(r, g, b, 255));
        if self.scene.background != colour {
            self.scene.background = colour;
            self.shown = None;
        }
    }

    /// Whether every shape is drawn as a thin outline, unfilled.
    pub fn outline(&self) -> bool {
        self.scene.outline
    }

    /// Outline view on or off — the viewer's choice, like the backdrop, so
    /// it redraws everything and is never saved.
    #[wasm_bindgen(js_name = setOutline)]
    pub fn set_outline(&mut self, on: bool) {
        if self.scene.outline != on {
            self.scene.outline = on;
            self.shown = None;
        }
    }

    // ---- Document and history ------------------------------------------------

    /// Add a rectangle. Returns the new node's id as a string the UI can hold.
    #[wasm_bindgen(js_name = addRect)]
    pub fn add_rect(
        &mut self,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        srgb: &[u8],
    ) -> Result<String, JsError> {
        let path = Rect::new(x, y, x + width, y + height).to_path(0.1);
        self.insert(Node::vector("Rectangle", path, Some(colour(srgb)?)))
    }

    #[wasm_bindgen(js_name = addEllipse)]
    pub fn add_ellipse(
        &mut self,
        cx: f64,
        cy: f64,
        rx: f64,
        ry: f64,
        srgb: &[u8],
    ) -> Result<String, JsError> {
        let path = Ellipse::new((cx, cy), (rx, ry), 0.0).to_path(0.1);
        self.insert(Node::vector("Ellipse", path, Some(colour(srgb)?)))
    }

    /// Add a path from an SVG path string.
    #[wasm_bindgen(js_name = addPath)]
    pub fn add_path(&mut self, svg_path: &str, srgb: &[u8]) -> Result<String, JsError> {
        let path = BezPath::from_svg(svg_path).map_err(|e| JsError::new(&e.to_string()))?;
        self.insert(Node::vector("Path", path, Some(colour(srgb)?)))
    }

    #[wasm_bindgen(js_name = setTransform)]
    pub fn set_transform(&mut self, id: &str, m: &[f64]) -> Result<(), JsError> {
        let &[a, b, c, d, e, f] = m else {
            return Err(JsError::new("transform needs 6 coefficients"));
        };
        let id = self.id(id)?;
        let transform = Affine::new([a, b, c, d, e, f]);
        self.session
            .execute(Command::SetTransform { id, transform })
            .map_err(to_js)
    }

    pub fn undo(&mut self) -> Result<bool, JsError> {
        self.session.undo().map_err(to_js)
    }

    pub fn redo(&mut self) -> Result<bool, JsError> {
        self.session.redo().map_err(to_js)
    }

    #[wasm_bindgen(js_name = canUndo)]
    pub fn can_undo(&self) -> bool {
        self.session.can_undo()
    }

    #[wasm_bindgen(js_name = canRedo)]
    pub fn can_redo(&self) -> bool {
        self.session.can_redo()
    }

    /// Whether a press is in progress, so the document holds a preview that
    /// should not be saved yet.
    pub fn busy(&self) -> bool {
        self.session.busy()
    }

    /// The project file. Core does no IO — the caller decides where these
    /// bytes go (IndexedDB on web, `std::fs` on desktop).
    #[wasm_bindgen(js_name = toJson)]
    pub fn to_json(&self) -> Result<String, JsError> {
        self.session.save().map_err(to_js)
    }

    /// Replace the document and fit its artboard into the viewport. Read
    /// `width`, `height` and the artboard size again afterwards.
    #[wasm_bindgen(js_name = loadJson)]
    pub fn load_json(&mut self, text: &str) -> Result<(), JsError> {
        self.session.load(text).map_err(to_js)?;
        self.fit_pending = true;
        if self.shell_viewport {
            self.fit(1.0);
        } else {
            let artboard = self.session.document().primary_artboard().rect;
            self.view = View::new(
                artboard.width().ceil() as u32,
                artboard.height().ceil() as u32,
                1.0,
            );
            self.view.set(1.0, Vec2::new(-artboard.x0, -artboard.y0));
        }
        self.sync_pixmap()
    }

    /// The artwork as SVG, of one artboard — `artboard`, by id, or the
    /// current one when it is empty — or, with `selection`, the selection
    /// alone, cropped to it.
    #[wasm_bindgen(js_name = exportSvg)]
    pub fn export_svg(&self, selection: bool, artboard: &str) -> Result<String, JsError> {
        let doc = self.exported(selection)?;
        let area = self.export_area(&doc, selection, artboard)?;
        graphicgene_core::svg::to_svg_of(&doc, area).map_err(to_js)
    }

    /// A PDF for print, a page per artboard, as Illustrator saves one; with
    /// `selection`, the selection alone on a page its size.
    #[wasm_bindgen(js_name = exportPdf)]
    pub fn export_pdf(&mut self, selection: bool) -> Result<Vec<u8>, JsError> {
        // Text goes out as outlines: lay out what has not been yet.
        self.session.layout().map_err(to_js)?;
        graphicgene_core::pdf::to_pdf(&*self.exported(selection)?).map_err(to_js)
    }

    /// One artboard — `artboard`, or the current one — drawn at `scale`
    /// pixels per document unit, for the page to encode: the browser's PNG
    /// encoder is free, one in the wasm is not. With `transparent`, without
    /// the white page; with `selection`, the selection alone, cropped to
    /// it. An export is not a frame, so its pixels cross as a copy.
    #[wasm_bindgen(js_name = exportImage)]
    pub fn export_image(
        &self,
        scale: f64,
        transparent: bool,
        selection: bool,
        artboard: &str,
    ) -> Result<ExportedImage, JsError> {
        let doc = self.exported(selection)?;
        let area = self.export_area(&doc, selection, artboard)?;
        let image = graphicgene_render::export::image_of(&doc, area, scale, transparent)
            .map_err(|e| JsError::new(&e.to_string()))?;
        Ok(ExportedImage(image))
    }

    /// The area an export of one artboard covers.
    fn export_area(
        &self,
        doc: &Document,
        selection: bool,
        artboard: &str,
    ) -> Result<Rect, JsError> {
        if selection {
            // The selection's own document has one artboard, cut to it.
            return Ok(doc.primary_artboard().rect);
        }
        if !artboard.is_empty() {
            let id = self.id(artboard)?;
            if let Some(board) = doc.artboards().into_iter().find(|b| b.id == id) {
                return Ok(board.rect);
            }
        }
        Ok(self.current_rect())
    }

    /// What an export draws: the document, or its selection as a document
    /// of its own (`Session::selection_document`).
    fn exported(&self, selection: bool) -> Result<Cow<'_, Document>, JsError> {
        if !selection {
            return Ok(Cow::Borrowed(self.session.document()));
        }
        self.session
            .selection_document()
            .map_err(to_js)?
            .map(Cow::Owned)
            .ok_or_else(|| JsError::new("nothing selected paints anything to export"))
    }

    // ---- Pixels ------------------------------------------------------------------

    /// Bring the pixels up to date. Returns, as a flat list of device pixels:
    /// `[dx, dy, n, x, y, width, height, …]` — first shift the canvas by
    /// (dx, dy), then put back the `n` rects that follow. `[0, 0, 0]` means
    /// nothing changed, as after a selection click or a hover.
    ///
    /// Read the pixels in place with `pixelsPtr`.
    pub fn render(&mut self) -> Result<Vec<i32>, JsError> {
        let changes = self.session.prepare_render().map_err(to_js)?;
        let damage = self
            .scene
            .update(self.session.document(), &changes)
            .map_err(to_js)?;
        let (width, height) = (self.pixmap.width(), self.pixmap.height());
        let device = self.view.to_device();

        let mut everything = damage == Damage::Everything;
        let mut shift = (0, 0);
        let mut dirty = Vec::new();
        match self.shown.map(|shown| self.view.scroll_from(&shown)) {
            None | Some(None) => everything = true,
            Some(Some((0, 0))) => {}
            Some(Some((dx, dy))) if dx.unsigned_abs() >= width || dy.unsigned_abs() >= height => {
                everything = true;
            }
            Some(Some((dx, dy))) => {
                let strips = scroll(&mut self.pixmap, dx, dy);
                dirty.extend(strips.into_iter().map(PixelRect::bounds));
                shift = (dx, dy);
                self.exact = false;
            }
        }
        if let Damage::Region(region) = damage {
            dirty.push(device_area(device, region));
        }
        if everything {
            dirty = vec![Rect::new(0.0, 0.0, width.into(), height.into())];
            shift = (0, 0);
            self.exact = true;
        }

        let mut out = vec![shift.0, shift.1, 0];
        for area in dirty {
            let Some(rect) = PixelRect::covering(area, width, height) else {
                continue;
            };
            self.renderer
                .render(&self.scene, device, rect.bounds(), &mut self.pixmap)
                .map_err(|e| JsError::new(&e.to_string()))?;
            out.extend([rect.x, rect.y, rect.width, rect.height].map(|v| v as i32));
        }
        out[2] = ((out.len() - 3) / 4) as i32;
        self.shown = Some(self.view);
        Ok(out)
    }

    /// Call once a pan has come to rest. Returns whether the pixels need a
    /// full redraw to be exact again; if so, the next `render` does it.
    pub fn settle(&mut self) -> bool {
        if self.exact {
            return false;
        }
        self.shown = None;
        true
    }

    /// Where the canvas pixels start in wasm memory: `width * height * 4`
    /// bytes of RGBA, premultiplied — and opaque, since the backdrop is. The
    /// same address until the viewport changes size; the page must still
    /// rebuild its view whenever wasm memory grows, which detaches the old
    /// buffer.
    #[wasm_bindgen(js_name = pixelsPtr)]
    pub fn pixels_ptr(&self) -> *const u8 {
        self.pixmap.data().as_ptr()
    }

    /// A copy of the canvas pixels. For tests and exports, not for frames.
    #[wasm_bindgen(js_name = pixelBytes)]
    pub fn pixel_bytes(&self) -> Vec<u8> {
        self.pixmap.data().to_vec()
    }

    // ---- Layer panel -------------------------------------------------------------

    /// Changes whenever the layer rows may have: cache `layerTree` on it.
    #[wasm_bindgen(js_name = layersVersion)]
    pub fn layers_version(&self) -> String {
        self.session.layers_version().to_string()
    }

    /// The layer rows, as JSON, in panel order (topmost first, no root).
    #[wasm_bindgen(js_name = layerTree)]
    pub fn layer_tree(&self) -> Result<String, JsError> {
        let rows: Vec<Value> = self
            .session
            .layer_rows()
            .map_err(to_js)?
            .into_iter()
            .map(|row| {
                json!({
                    "id": encode_id(row.id),
                    "depth": row.depth,
                    "selected": row.selected,
                    "name": row.name,
                    "visible": row.visible,
                    "locked": row.locked,
                    "opacity": row.opacity,
                    "mask": row.mask,
                    "clips": row.clips,
                    "symbol": row.symbol,
                    "kind": match row.kind {
                        LayerKind::Group => "group",
                        LayerKind::Vector => "vector",
                        LayerKind::Text => "text",
                        LayerKind::Image => "image",
                    },
                })
            })
            .collect();
        to_json(&Value::Array(rows))
    }

    /// Rename a layer; false for a blank name or the one it has.
    pub fn rename(&mut self, id: &str, name: &str) -> Result<bool, JsError> {
        let id = self.id(id)?;
        self.session.rename(id, name).map_err(to_js)
    }

    /// Show or hide one layer: the eye on its row.
    #[wasm_bindgen(js_name = setVisible)]
    pub fn set_visible(&mut self, id: &str, visible: bool) -> Result<bool, JsError> {
        let id = self.id(id)?;
        self.session.set_visible(&[id], visible).map_err(to_js)
    }

    /// Lock or unlock one layer: the lock on its row.
    #[wasm_bindgen(js_name = setLocked)]
    pub fn set_locked(&mut self, id: &str, locked: bool) -> Result<bool, JsError> {
        let id = self.id(id)?;
        self.session.set_locked(&[id], locked).map_err(to_js)
    }

    /// Hide the selection, or show it if all of it is hidden.
    #[wasm_bindgen(js_name = toggleVisible)]
    pub fn toggle_visible(&mut self) -> Result<bool, JsError> {
        self.session.toggle_visible().map_err(to_js)
    }

    /// Lock the selection, or unlock it if all of it is locked.
    #[wasm_bindgen(js_name = toggleLocked)]
    pub fn toggle_locked(&mut self) -> Result<bool, JsError> {
        self.session.toggle_locked().map_err(to_js)
    }

    /// Move the selected layers where they were dropped: `place` is
    /// "above" or "below" the row `id`, or "inside" it, a group.
    #[wasm_bindgen(js_name = moveSelection)]
    pub fn move_selection(&mut self, id: &str, place: &str) -> Result<bool, JsError> {
        let id = self.id(id)?;
        let drop = match place {
            "above" => Drop::Above(id),
            "below" => Drop::Below(id),
            "inside" => Drop::Inside(id),
            _ => return Err(JsError::new("place is above, below or inside")),
        };
        self.session.move_selection(drop).map_err(to_js)
    }

    /// "forward", "backward", "front" or "back".
    pub fn arrange(&mut self, how: &str) -> Result<bool, JsError> {
        let arrange = match how {
            "forward" => Arrange::Forward,
            "backward" => Arrange::Backward,
            "front" => Arrange::ToFront,
            "back" => Arrange::ToBack,
            _ => return Err(JsError::new("arrange forward, backward, front or back")),
        };
        self.session.arrange(arrange).map_err(to_js)
    }

    /// "left", "center-x", "right", "top", "center-y" or "bottom": line the
    /// selection up with itself, or one node with the artboard.
    pub fn align(&mut self, how: &str) -> Result<bool, JsError> {
        let align = match how {
            "left" => Align::Left,
            "center-x" => Align::CenterX,
            "right" => Align::Right,
            "top" => Align::Top,
            "center-y" => Align::CenterY,
            "bottom" => Align::Bottom,
            _ => {
                return Err(JsError::new(
                    "align left, center-x, right, top, center-y or bottom",
                ));
            }
        };
        self.session.align_selection(align).map_err(to_js)
    }

    /// "horizontal" or "vertical": even gaps between three or more nodes.
    pub fn distribute(&mut self, axis: &str) -> Result<bool, JsError> {
        let axis = match axis {
            "horizontal" => Distribute::Horizontal,
            "vertical" => Distribute::Vertical,
            _ => return Err(JsError::new("distribute horizontal or vertical")),
        };
        self.session.distribute_selection(axis).map_err(to_js)
    }

    /// Paint the selection with the defaults: white filled and stroked black,
    /// text black. One undo step.
    #[wasm_bindgen(js_name = defaultPaint)]
    pub fn default_paint(&mut self) -> Result<bool, JsError> {
        self.session.default_paint().map_err(to_js)
    }

    /// Swap the selection's fill and stroke colours. One undo step.
    #[wasm_bindgen(js_name = swapPaint)]
    pub fn swap_paint(&mut self) -> Result<bool, JsError> {
        self.session.swap_paint().map_err(to_js)
    }

    /// A right-click at screen point (`x`, `y`): pick what is under it,
    /// unless it is picked already, before the menu opens.
    #[wasm_bindgen(js_name = selectUnder)]
    pub fn select_under(&mut self, x: f64, y: f64, tolerance: f64) -> Result<(), JsError> {
        let point = self.view.screen_to_document(Point::new(x, y));
        let tolerance = self.view.screen_distance_to_document(tolerance);
        self.session.select_under(point, tolerance).map_err(to_js)
    }

    /// Put the selection in a new group, which becomes the selection.
    pub fn group(&mut self) -> Result<bool, JsError> {
        self.session.group_selection().map_err(to_js)
    }

    /// Dissolve the selected groups into their parents.
    pub fn ungroup(&mut self) -> Result<bool, JsError> {
        self.session.ungroup_selection().map_err(to_js)
    }

    /// The selected shapes Pathfinder would combine, as JSON — `[{d,
    /// evenOdd}]`, back to front, on the page — for the Pathfinder module;
    /// `null` with fewer than two.
    #[wasm_bindgen(js_name = combineOperands)]
    pub fn combine_operands(&self) -> Result<String, JsError> {
        let Some(shapes) = self.session.combine_operands().map_err(to_js)? else {
            return Ok("null".into());
        };
        let list: Vec<Value> = shapes.iter().map(operand_json).collect();
        to_json(&Value::Array(list))
    }

    /// Replace the selected shapes with what the Pathfinder module made of
    /// them, `how` (`unite`, `minusFront`, `intersect`, `exclude`): SVG path
    /// data on the page. One undo step; false with nothing to place.
    #[wasm_bindgen(js_name = placeCombined)]
    pub fn place_combined(&mut self, how: &str, d: &str) -> Result<bool, JsError> {
        let how = graphicgene_core::boolean::Combine::from_name(how)
            .ok_or_else(|| JsError::new("unknown way to combine"))?;
        self.session
            .place_combined(how, path_data(d)?)
            .map_err(to_js)
    }

    /// Make the selection a symbol, whose copies follow each other's
    /// contents. False with nothing selected, or an instance already.
    #[wasm_bindgen(js_name = createSymbol)]
    pub fn create_symbol(&mut self) -> Result<bool, JsError> {
        self.session.create_symbol().map_err(to_js)
    }

    /// Lay the selection out in a "row" or a "column", or whichever it looks
    /// like with "auto" — the groups selected, else the layers in a new one
    /// — or let its layers lie where they are with "none".
    #[wasm_bindgen(js_name = setStack)]
    pub fn set_stack(&mut self, how: &str) -> Result<bool, JsError> {
        match how {
            "row" => self.session.stack_selection(Some(Distribute::Horizontal)),
            "column" => self.session.stack_selection(Some(Distribute::Vertical)),
            "auto" => self.session.stack_selection(None),
            "none" => self.session.unstack_selection(),
            _ => return Err(JsError::new("expected row, column, auto or none")),
        }
        .map_err(to_js)
    }

    /// Whether the selected layers inside symbols keep their "text", or
    /// their "paint" — fill and stroke — for themselves.
    #[wasm_bindgen(js_name = setOwn)]
    pub fn set_own(&mut self, what: &str, on: bool) -> Result<bool, JsError> {
        let text = match what {
            "text" => true,
            "paint" => false,
            _ => return Err(JsError::new("expected \"text\" or \"paint\"")),
        };
        self.session.set_own(text, on).map_err(to_js)
    }

    /// The selected instances stop following their symbol.
    #[wasm_bindgen(js_name = breakSymbolLink)]
    pub fn break_symbol_link(&mut self) -> Result<bool, JsError> {
        self.session.break_symbol_link().map_err(to_js)
    }

    /// Select every instance of the selected instances' symbols.
    #[wasm_bindgen(js_name = selectInstances)]
    pub fn select_instances(&mut self) -> Result<bool, JsError> {
        self.session.select_instances().map_err(to_js)
    }

    /// Flip the selection about its middle: "horizontal", left to right, or
    /// "vertical", top to bottom.
    pub fn flip(&mut self, axis: &str) -> Result<bool, JsError> {
        let flip = match axis {
            "horizontal" => Flip::Horizontal,
            "vertical" => Flip::Vertical,
            _ => return Err(JsError::new("flip horizontal or vertical")),
        };
        self.session.flip_selection(flip).map_err(to_js)
    }

    /// Close the one open path selected, or make several into one. False
    /// when the selection is anything else.
    #[wasm_bindgen(js_name = joinPaths)]
    pub fn join_paths(&mut self) -> Result<bool, JsError> {
        self.session.join_paths().map_err(to_js)
    }

    /// Turn the selected shapes' strokes into filled shapes. False without
    /// a stroke.
    #[wasm_bindgen(js_name = outlineStrokes)]
    pub fn outline_strokes(&mut self) -> Result<bool, JsError> {
        self.session.outline_strokes().map_err(to_js)
    }

    /// What the Pathfinder module is to combine to set a path `distance`
    /// (document units; negative for inside) off each selected shape, as
    /// JSON: `[{id, how, shapes: [{d, evenOdd}]}]`.
    #[wasm_bindgen(js_name = offsetOperands)]
    pub fn offset_operands(&self, distance: f64) -> Result<String, JsError> {
        let parts = self.session.offset_operands(distance).map_err(to_js)?;
        let list: Vec<Value> = parts
            .iter()
            .map(|part| {
                let inward = part.how == graphicgene_core::boolean::Combine::MinusFront;
                json!({
                    "id": encode_id(part.id),
                    "how": if inward { "minusFront" } else { "unite" },
                    "shapes": part.shapes.iter().map(operand_json).collect::<Vec<_>>(),
                })
            })
            .collect();
        to_json(&Value::Array(list))
    }

    /// Put in the paths the Pathfinder module made — `paths[i]`, SVG path
    /// data on the page, off the shape `ids[i]`. One undo step; false with
    /// none.
    #[wasm_bindgen(js_name = placeOffsets)]
    pub fn place_offsets(
        &mut self,
        distance: f64,
        ids: Vec<String>,
        paths: Vec<String>,
    ) -> Result<bool, JsError> {
        let mut made = Vec::with_capacity(ids.len());
        for (id, d) in ids.iter().zip(&paths) {
            made.push((self.id(id)?, path_data(d)?));
        }
        self.session.place_offsets(distance, made).map_err(to_js)
    }

    /// The knife was used, and `takeKnifeCut` has its cut.
    #[wasm_bindgen(getter, js_name = knifeWaiting)]
    pub fn knife_waiting(&self) -> bool {
        self.session.knife_waiting()
    }

    /// The knife's line and the shapes it is to cut, on the page, for the
    /// Pathfinder module, as JSON: `{line, shapes: [{id, d, evenOdd}]}`.
    /// Handed over once; `null` when it crossed nothing it can cut.
    #[wasm_bindgen(js_name = takeKnifeCut)]
    pub fn take_knife_cut(&mut self) -> Result<String, JsError> {
        let Some(cut) = self.session.take_knife_cut().map_err(to_js)? else {
            return Ok("null".into());
        };
        let shapes: Vec<Value> = cut.shapes.iter().map(operand_json).collect();
        to_json(&json!({"line": cut.line.to_svg(), "shapes": shapes}))
    }

    /// Put the knife's pieces where their shapes were: `paths[i]`, SVG path
    /// data on the page, is a piece of `ids[i]`, whose pieces come
    /// together. One undo step; false when nothing came apart.
    #[wasm_bindgen(js_name = placePieces)]
    pub fn place_pieces(&mut self, ids: Vec<String>, paths: Vec<String>) -> Result<bool, JsError> {
        let mut cut: Vec<(NodeId, Vec<BezPath>)> = Vec::new();
        for (id, d) in ids.iter().zip(&paths) {
            let (id, piece) = (self.id(id)?, path_data(d)?);
            match cut.last_mut() {
                Some((last, pieces)) if *last == id => pieces.push(piece),
                _ => cut.push((id, vec![piece])),
            }
        }
        self.session.place_pieces(cut).map_err(to_js)
    }

    /// The topmost selected shape clips the rest: Illustrator's Make
    /// Clipping Mask. False when there is no shape on top to clip with.
    #[wasm_bindgen(js_name = makeClippingMask)]
    pub fn make_clipping_mask(&mut self) -> Result<bool, JsError> {
        self.session.make_clipping_mask().map_err(to_js)
    }

    /// Run the selected text along the selected path, which goes.
    #[wasm_bindgen(js_name = putTextOnPath)]
    pub fn put_text_on_path(&mut self) -> Result<bool, JsError> {
        self.session.put_text_on_path().map_err(to_js)
    }

    #[wasm_bindgen(js_name = releaseTextFromPath)]
    pub fn release_text_from_path(&mut self) -> Result<bool, JsError> {
        self.session.release_text_from_path().map_err(to_js)
    }

    #[wasm_bindgen(js_name = releaseClippingMask)]
    pub fn release_clipping_mask(&mut self) -> Result<bool, JsError> {
        self.session.release_clipping_mask().map_err(to_js)
    }

    // ---- Pictures --------------------------------------------------------------------
    //
    // The page decodes picture files — the browser has the decoders — and
    // hands over the file and its pixels; see the core's `image.rs`.

    /// Place a picture in the middle of the view, scaled down if it would
    /// not fit in most of it. `width` × `height` is the file's size in
    /// pixels; `rgba` its pixels as decoded, straight alpha, perhaps fewer.
    /// Returns the new layer's id.
    #[wasm_bindgen(js_name = placeImage)]
    #[allow(clippy::too_many_arguments)]
    pub fn place_image(
        &mut self,
        data: &[u8],
        width: u32,
        height: u32,
        pixel_width: u32,
        pixel_height: u32,
        rgba: &[u8],
        name: &str,
    ) -> Result<String, JsError> {
        let screen = self.view.screen_size();
        let centre = self
            .view
            .screen_to_document(Point::new(screen.width / 2.0, screen.height / 2.0));
        let zoom = self.view.zoom();
        let room = Size::new(screen.width / zoom * 0.8, screen.height / zoom * 0.8);
        let picture = Picture {
            data: data.to_vec(),
            width,
            height,
            pixels: (pixel_width, pixel_height, rgba.to_vec()),
            name: name.to_owned(),
        };
        let id = self
            .session
            .place_image(picture, centre, room)
            .map_err(to_js)?;
        Ok(encode_id(id))
    }

    /// Moves when pictures may have come in without pixels: ask
    /// `missingImages` then.
    #[wasm_bindgen(getter, js_name = imagesVersion)]
    pub fn images_version(&self) -> f64 {
        self.session.images_version() as f64
    }

    /// The keys of pictures with no pixels yet, as a JSON array.
    #[wasm_bindgen(js_name = missingImages)]
    pub fn missing_images(&self) -> Result<String, JsError> {
        to_json(&json!(self.session.missing_pixels()))
    }

    /// Picture `key`'s file, to decode; empty for a key not in the document.
    #[wasm_bindgen(js_name = imageFile)]
    pub fn image_file(&self, key: &str) -> Vec<u8> {
        self.session
            .image_file(key)
            .map_or_else(Vec::new, |(_, data)| data.to_vec())
    }

    /// What picture `key`'s file is: `image/png` or `image/jpeg`.
    #[wasm_bindgen(js_name = imageType)]
    pub fn image_type(&self, key: &str) -> String {
        self.session
            .image_file(key)
            .map_or_else(String::new, |(mime, _)| mime.to_owned())
    }

    /// Picture `key`'s decoded pixels, straight alpha. False if they do not
    /// fit its size or the key is not in the document.
    #[wasm_bindgen(js_name = supplyImage)]
    pub fn supply_image(&mut self, key: &str, width: u32, height: u32, rgba: &[u8]) -> bool {
        self.session
            .supply_pixels(key, width, height, rgba.to_vec())
    }

    // ---- Text ------------------------------------------------------------------------
    //
    // Fonts come from the page, which fetches them; the core says which
    // characters it could not set. Typing happens in the page's text field,
    // sent here on every change, and is one undo step when committed.

    /// Take a font's bytes — TrueType or OpenType, not WOFF. Returns its
    /// family name.
    #[wasm_bindgen(js_name = addFont)]
    pub fn add_font(&mut self, bytes: &[u8]) -> Result<String, JsError> {
        self.session.add_font(bytes.to_vec()).map_err(to_js)
    }

    /// A font the user brought — TrueType or OpenType, not WOFF — kept in
    /// the document. Returns its family.
    #[wasm_bindgen(js_name = addDocumentFont)]
    pub fn add_document_font(&mut self, bytes: &[u8]) -> Result<String, JsError> {
        self.session
            .add_document_font(bytes.to_vec())
            .map_err(to_js)
    }

    /// The document's own fonts, as JSON: `[{key, family, weight}]`, for the
    /// page's font menu and its text field.
    #[wasm_bindgen(js_name = documentFonts)]
    pub fn document_fonts(&self) -> Result<String, JsError> {
        let list: Vec<Value> = self
            .session
            .document()
            .fonts()
            .iter()
            .map(|(key, f)| json!({"key": key, "family": f.family, "weight": f.weight}))
            .collect();
        to_json(&Value::Array(list))
    }

    /// One of the document's fonts, by key: its file.
    #[wasm_bindgen(js_name = documentFont)]
    pub fn document_font(&self, key: &str) -> Vec<u8> {
        self.session
            .document()
            .fonts()
            .get(key)
            .map_or_else(Vec::new, |f| f.data.clone())
    }

    /// The families at hand, as a JSON array, first loaded first.
    #[wasm_bindgen(js_name = fontFamilies)]
    pub fn font_families(&self) -> Result<String, JsError> {
        to_json(&json!(self.session.font_families()))
    }

    /// Moves when text is laid out again: ask `missingGlyphs` then.
    #[wasm_bindgen(getter, js_name = glyphsVersion)]
    pub fn glyphs_version(&self) -> f64 {
        self.session.glyphs_version() as f64
    }

    /// Characters no font at hand has in the weight they are wanted in, as
    /// a JSON list of `{family, weight, chars}`.
    #[wasm_bindgen(js_name = missingGlyphs)]
    pub fn missing_glyphs(&mut self) -> Result<String, JsError> {
        self.session.layout().map_err(to_js)?;
        let missing = self.session.missing_glyphs().map_err(to_js)?;
        let list: Vec<Value> = missing
            .into_iter()
            .map(|((family, weight), chars)| {
                json!({"family": family, "weight": weight, "chars": chars.into_iter().collect::<String>()})
            })
            .collect();
        to_json(&Value::Array(list))
    }

    /// The characters selected in the text field, by character, not UTF-16
    /// unit: what the panel's size, weight and colour apply to.
    #[wasm_bindgen(js_name = setTextSelection)]
    pub fn set_text_selection(&mut self, start: u32, end: u32) {
        self.session
            .set_text_selection(start as usize, end as usize);
    }

    /// The place in the text being typed that a press at screen `(x, y)`
    /// means, by character; undefined when nothing is typed.
    #[wasm_bindgen(js_name = textIndexAt)]
    pub fn text_index_at(&mut self, x: f64, y: f64) -> Result<Option<u32>, JsError> {
        let point = self.view.screen_to_document(Point::new(x, y));
        let index = self.session.text_index_at(point).map_err(to_js)?;
        Ok(index.map(|i| i as u32))
    }

    /// Where a caret at `index` goes for a key: "up", "down", "home" or
    /// "end".
    #[wasm_bindgen(js_name = textIndexFrom)]
    pub fn text_index_from(&mut self, index: u32, step: &str) -> Result<Option<u32>, JsError> {
        let step = match step {
            "up" => CaretStep::Up,
            "down" => CaretStep::Down,
            "home" => CaretStep::LineStart,
            "end" => CaretStep::LineEnd,
            other => return Err(JsError::new(&format!("unknown caret step {other}"))),
        };
        let index = self
            .session
            .text_index_from(index as usize, step)
            .map_err(to_js)?;
        Ok(index.map(|i| i as u32))
    }

    /// Turn the selected texts into shapes: a group of paths each. False
    /// with none selected.
    #[wasm_bindgen(js_name = createOutlines)]
    pub fn create_outlines(&mut self) -> Result<bool, JsError> {
        self.session.create_outlines().map_err(to_js)
    }

    /// What the text field holds now; drawn, not recorded.
    #[wasm_bindgen(js_name = previewText)]
    pub fn preview_text(&mut self, content: &str) -> Result<bool, JsError> {
        self.session.preview_text(content).map_err(to_js)
    }

    /// Record the typing as one undo step.
    #[wasm_bindgen(js_name = commitText)]
    pub fn commit_text(&mut self) -> Result<bool, JsError> {
        Ok(self.session.commit_text().map_err(to_js)?.is_some())
    }

    #[wasm_bindgen(js_name = cancelText)]
    pub fn cancel_text(&mut self) -> Result<bool, JsError> {
        self.session.cancel_text().map_err(to_js)
    }

    // ---- Clipboard -------------------------------------------------------------------
    //
    // Text in and out: the page moves it through the system clipboard.

    /// The selection as clipboard text; undefined with nothing selected.
    pub fn copy(&self) -> Result<Option<String>, JsError> {
        self.session.copy_selection().map_err(to_js)
    }

    /// Copy the selection, then delete it as one undo step.
    pub fn cut(&mut self) -> Result<Option<String>, JsError> {
        self.session.cut_selection().map_err(to_js)
    }

    /// Paste clipboard text where it was copied from; false for text that
    /// is not graphicgene nodes.
    pub fn paste(&mut self, text: &str) -> Result<bool, JsError> {
        self.session.paste(text).map_err(to_js)
    }

    /// Paste where it was copied from, and "front" or "back": right above
    /// or below the selection, in its group.
    #[wasm_bindgen(js_name = pasteAt)]
    pub fn paste_at(&mut self, text: &str, place: &str) -> Result<bool, JsError> {
        let place = match place {
            "front" => PastePlace::Front,
            "back" => PastePlace::Back,
            _ => return Err(JsError::new("paste at front or back")),
        };
        self.session.paste_at(text, place).map_err(to_js)
    }

    /// Move the selection as far as the last drag did, copying it first if
    /// that was an Alt-drag. One undo step.
    #[wasm_bindgen(js_name = repeatMove)]
    pub fn repeat_move(&mut self) -> Result<bool, JsError> {
        self.session.repeat_move().map_err(to_js)
    }

    /// Copy the selection in place, each copy right above its original.
    pub fn duplicate(&mut self) -> Result<bool, JsError> {
        self.session.duplicate_selection().map_err(to_js)
    }

    // ---- Properties panel ----------------------------------------------------------
    //
    // Values here are what the user types — document units, degrees — not
    // pointer positions, so they bypass the view. Colours are 4 sRGB bytes.

    /// What the properties panel shows, as JSON: `null` with nothing
    /// selected, else `{count, x, y, width, height, rotation, opacity, fill,
    /// stroke, strokeWidth, strokeCap, strokeJoin, strokeDash, strokeGap}`.
    /// Rotation is in degrees, counter-clockwise. A value the selected nodes
    /// do not share is `"mixed"`. A colour is `[r, g, b, a]`, or `null` for
    /// none; `fill` may instead be a gradient, `{kind, angle, stops: [{color,
    /// offset}]}`. `fill` and `stroke` are left out when only groups are selected,
    /// the stroke's width and style when nothing is stroked. Caps are
    /// "butt", "round" or "square", joins "miter", "round" or "bevel"; a
    /// dash and gap of 0 mean a solid line. Shapes that keep a recipe add
    /// `corners` (four radii: top-left, top-right, bottom-right,
    /// bottom-left), `sides`, `starPoints` and `starInner` (0–1).
    pub fn properties(&mut self) -> Result<String, JsError> {
        self.session.layout().map_err(to_js)?;
        let value = match self.session.properties().map_err(to_js)? {
            Some(properties) => properties_json(&properties),
            None => Value::Null,
        };
        to_json(&value)
    }

    /// Show a change to the selection without recording it: every move of a
    /// slider or a scrubbed number. `change` is JSON with one key — `x`,
    /// `y`, `width`, `height`, `rotation`, `opacity` (0–1), `fill` (a colour
    /// or `null`), `fillKind` ("solid", "linear" or "radial"),
    /// `fillStopColor` (`{index, color}`), `fillStopOffset` (`{index,
    /// offset}`), `fillAngle`, `addFillStop` (any value), `removeFillStop`
    /// (an index), `stroke` (`null`, or `{color, width}`), `strokeColor`,
    /// `strokeWidth`, `strokeCap`, `strokeJoin`, `strokeDash`, `strokeGap`,
    /// `cornerRadius` (a radius for all four, or `{corner, radius}`),
    /// `sides`, `starPoints` or `starInner`.
    /// False when there is nothing it could apply to.
    #[wasm_bindgen(js_name = previewProperty)]
    pub fn preview_property(&mut self, change: &str) -> Result<bool, JsError> {
        let property = parse_property(change)?;
        self.session.preview_property(property).map_err(to_js)
    }

    /// Record the previews as one undo step; true if anything changed.
    #[wasm_bindgen(js_name = commitProperty)]
    pub fn commit_property(&mut self) -> Result<bool, JsError> {
        self.session.commit_property().map_err(to_js)
    }

    /// Drop the previews, restoring what was there before them.
    #[wasm_bindgen(js_name = cancelProperty)]
    pub fn cancel_property(&mut self) -> Result<bool, JsError> {
        self.session.cancel_property().map_err(to_js)
    }

    /// Change the selection as one undo step: a typed value, a stepped one,
    /// a removed fill. Takes the same JSON as `previewProperty`.
    #[wasm_bindgen(js_name = setProperty)]
    pub fn set_property(&mut self, change: &str) -> Result<bool, JsError> {
        let property = parse_property(change)?;
        self.session.set_property(property).map_err(to_js)
    }

    // ---- Selection ---------------------------------------------------------------
    //
    // From here on, (x, y) is a screen point and `tolerance` a screen
    // distance, both in CSS pixels.

    /// A click with the select tool: "drag" (follow with `beginMove`), "hit"
    /// (Shift deselected a node; do nothing) or "miss" (follow with
    /// `beginMarquee`). `tolerance` is how far outside a shape still counts.
    #[wasm_bindgen(js_name = selectAt)]
    pub fn select_at(
        &mut self,
        x: f64,
        y: f64,
        additive: bool,
        tolerance: f64,
    ) -> Result<String, JsError> {
        let outcome = self
            .session
            .select_at(self.point(x, y), additive, self.distance(tolerance))
            .map_err(to_js)?;
        Ok(match outcome {
            SelectOutcome::Drag => "drag",
            SelectOutcome::Hit => "hit",
            SelectOutcome::Miss => "miss",
        }
        .to_owned())
    }

    /// A click on a layer-panel row.
    #[wasm_bindgen(js_name = selectLayer)]
    pub fn select_layer(&mut self, id: &str, additive: bool) -> Result<(), JsError> {
        let id = self.id(id)?;
        self.session.select_layer(id, additive).map_err(to_js)
    }

    #[wasm_bindgen(js_name = selectAll)]
    pub fn select_all(&mut self) -> Result<(), JsError> {
        self.session.select_all().map_err(to_js)
    }

    #[wasm_bindgen(js_name = clearSelection)]
    pub fn clear_selection(&mut self) -> Result<(), JsError> {
        self.session.clear_selection().map_err(to_js)
    }

    #[wasm_bindgen(js_name = selectionCount)]
    pub fn selection_count(&self) -> usize {
        self.session.selection().len()
    }

    /// Track the node under the pointer; true if that changed.
    pub fn hover(&mut self, x: f64, y: f64, tolerance: f64) -> Result<bool, JsError> {
        self.session
            .hover(self.point(x, y), self.distance(tolerance))
            .map_err(to_js)
    }

    #[wasm_bindgen(js_name = clearHover)]
    pub fn clear_hover(&mut self) -> bool {
        self.session.clear_hover()
    }

    /// Delete whatever the current mode has selected, as one undo step.
    #[wasm_bindgen(js_name = deleteSelection)]
    pub fn delete_selection(&mut self) -> Result<bool, JsError> {
        self.session.delete_selection().map_err(to_js)
    }

    /// Move the selection (or selected anchors) by (dx, dy) *document units*,
    /// as one undo step — a nudge is a unit whatever the zoom.
    pub fn nudge(&mut self, dx: f64, dy: f64) -> Result<bool, JsError> {
        self.session.nudge(Vec2::new(dx, dy)).map_err(to_js)
    }

    // ---- Canvas input ----------------------------------------------------------------
    //
    // What the page sends while the pointer is on the canvas; the session
    // decides what a press starts, for the tool in hand. `hit` and `pick`
    // are the screen distances that count as on a shape and on a point.

    /// "select", "direct", "rect", "ellipse", "polygon", "star", "line",
    /// "pen", "pencil", "brush", "text", "eyedropper", "hand", "artboard",
    /// "scissors" or "knife".
    #[wasm_bindgen(getter)]
    pub fn tool(&self) -> String {
        match self.session.tool() {
            Tool::Select => "select",
            Tool::Direct => "direct",
            Tool::Rect => "rect",
            Tool::Ellipse => "ellipse",
            Tool::Polygon => "polygon",
            Tool::Star => "star",
            Tool::Line => "line",
            Tool::Pen => "pen",
            Tool::Pencil => "pencil",
            Tool::Brush => "brush",
            Tool::Text => "text",
            Tool::Eyedropper => "eyedropper",
            Tool::Hand => "hand",
            Tool::Artboard => "artboard",
            Tool::Scissors => "scissors",
            Tool::Knife => "knife",
        }
        .to_owned()
    }

    /// Pick up a tool, finishing a pen path or point editing first.
    #[wasm_bindgen(js_name = setTool)]
    pub fn set_tool(&mut self, tool: &str) -> Result<(), JsError> {
        let tool = match tool {
            "select" => Tool::Select,
            "direct" => Tool::Direct,
            "rect" => Tool::Rect,
            "ellipse" => Tool::Ellipse,
            "polygon" => Tool::Polygon,
            "star" => Tool::Star,
            "line" => Tool::Line,
            "pen" => Tool::Pen,
            "pencil" => Tool::Pencil,
            "brush" => Tool::Brush,
            "text" => Tool::Text,
            "eyedropper" => Tool::Eyedropper,
            "hand" => Tool::Hand,
            "artboard" => Tool::Artboard,
            "scissors" => Tool::Scissors,
            "knife" => Tool::Knife,
            _ => {
                return Err(JsError::new(
                    "tool is select, direct, rect, ellipse, polygon, star, line, pen, pencil, \
                     brush, text, eyedropper, hand, artboard, scissors or knife",
                ));
            }
        };
        self.session.set_tool(tool).map_err(to_js)
    }

    /// A press. `grab` is what the page's handle hit-test found: "scale"
    /// with the handle's unit coordinates (u, v), "rotate", "gradient-start"
    /// or "gradient-end", or "". `srgb`
    /// colours whatever the press starts drawing.
    #[wasm_bindgen(js_name = pointerDown)]
    #[allow(clippy::too_many_arguments)]
    pub fn pointer_down(
        &mut self,
        x: f64,
        y: f64,
        shift: bool,
        alt: bool,
        ctrl: bool,
        grab: &str,
        u: f64,
        v: f64,
        hit: f64,
        pick: f64,
        srgb: &[u8],
    ) -> Result<(), JsError> {
        let grab = match grab {
            "scale" => Some(Grab::Scale { u, v }),
            "rotate" => Some(Grab::Rotate),
            "gradient-start" => Some(Grab::Gradient(GradientEnd::Start)),
            "gradient-end" => Some(Grab::Gradient(GradientEnd::End)),
            _ => None,
        };
        let pointer = self.pointer(x, y, shift, alt, ctrl, hit, pick);
        self.session
            .pointer_down(pointer, grab, colour(srgb)?)
            .map_err(to_js)
    }

    /// A move, pressed or not. True if what is drawn over the artwork
    /// changed: always while pressed, and when the hover changes.
    #[wasm_bindgen(js_name = pointerMove)]
    #[allow(clippy::too_many_arguments)]
    pub fn pointer_move(
        &mut self,
        x: f64,
        y: f64,
        shift: bool,
        alt: bool,
        ctrl: bool,
        hit: f64,
        pick: f64,
    ) -> Result<bool, JsError> {
        let pointer = self.pointer(x, y, shift, alt, ctrl, hit, pick);
        self.session.pointer_move(pointer).map_err(to_js)
    }

    /// Whether moving and drawing snap to other layers and the artboard.
    pub fn snapping(&self) -> bool {
        self.session.snapping()
    }

    #[wasm_bindgen(js_name = setSnapping)]
    pub fn set_snapping(&mut self, on: bool) {
        self.session.set_snapping(on);
    }

    #[wasm_bindgen(js_name = pointerUp)]
    pub fn pointer_up(&mut self) -> Result<(), JsError> {
        self.session.pointer_up().map_err(to_js)
    }

    /// The browser took the pointer away: abandon the drag.
    #[wasm_bindgen(js_name = pointerCancel)]
    pub fn pointer_cancel(&mut self) -> Result<(), JsError> {
        self.session.pointer_cancel().map_err(to_js)
    }

    #[wasm_bindgen(js_name = doubleClick)]
    pub fn double_click(&mut self, x: f64, y: f64, hit: f64, pick: f64) -> Result<(), JsError> {
        let pointer = self.pointer(x, y, false, false, false, hit, pick);
        self.session.double_click(pointer).map_err(to_js)
    }

    /// Back out one level: the drag, the pen path or point editing, the
    /// tool, the selection.
    pub fn escape(&mut self) -> Result<(), JsError> {
        self.session.escape().map_err(to_js)
    }

    /// Finish the pen path or point editing, or start editing points.
    pub fn enter(&mut self) -> Result<(), JsError> {
        self.session.enter().map_err(to_js)
    }

    // ---- Gestures ------------------------------------------------------------------

    #[wasm_bindgen(js_name = beginMove)]
    pub fn begin_move(&mut self, x: f64, y: f64) -> Result<bool, JsError> {
        self.session
            .begin_transform(TransformKind::Move, self.point(x, y))
            .map_err(to_js)
    }

    /// Drag the selection handle at unit coordinates (u, v) of the frame.
    #[wasm_bindgen(js_name = beginScale)]
    pub fn begin_scale(&mut self, u: f64, v: f64, x: f64, y: f64) -> Result<bool, JsError> {
        self.session
            .begin_transform(TransformKind::Scale { u, v }, self.point(x, y))
            .map_err(to_js)
    }

    #[wasm_bindgen(js_name = beginRotate)]
    pub fn begin_rotate(&mut self, x: f64, y: f64) -> Result<bool, JsError> {
        self.session
            .begin_transform(TransformKind::Rotate, self.point(x, y))
            .map_err(to_js)
    }

    /// Start drawing a shape: `shape` is "rect" or "ellipse".
    #[wasm_bindgen(js_name = beginCreate)]
    pub fn begin_create(
        &mut self,
        shape: &str,
        x: f64,
        y: f64,
        srgb: &[u8],
    ) -> Result<(), JsError> {
        let shape = match shape {
            "rect" => ShapeKind::Rect,
            "ellipse" => ShapeKind::Ellipse,
            other => return Err(JsError::new(&format!("unknown shape {other:?}"))),
        };
        self.session
            .begin_create(shape, colour(srgb)?, self.point(x, y))
            .map_err(to_js)
    }

    #[wasm_bindgen(js_name = beginMarquee)]
    pub fn begin_marquee(&mut self, x: f64, y: f64, additive: bool) -> Result<(), JsError> {
        self.session
            .begin_marquee(self.point(x, y), additive)
            .map_err(to_js)
    }

    #[wasm_bindgen(js_name = updateGesture)]
    pub fn update_gesture(
        &mut self,
        x: f64,
        y: f64,
        shift: bool,
        alt: bool,
    ) -> Result<(), JsError> {
        self.session
            .update_gesture(
                self.point(x, y),
                Modifiers {
                    shift,
                    alt,
                    ..Modifiers::default()
                },
            )
            .map_err(to_js)
    }

    /// Finish the gesture. Returns the new node's id when a shape was drawn.
    #[wasm_bindgen(js_name = endGesture)]
    pub fn end_gesture(&mut self) -> Result<Option<String>, JsError> {
        Ok(self.session.end_gesture().map_err(to_js)?.map(encode_id))
    }

    #[wasm_bindgen(js_name = cancelGesture)]
    pub fn cancel_gesture(&mut self) -> Result<bool, JsError> {
        self.session.cancel_gesture().map_err(to_js)
    }

    // ---- Pen and path editing ------------------------------------------------------

    /// A press with the pen tool. The first press starts a new path.
    #[wasm_bindgen(js_name = penPress)]
    pub fn pen_press(
        &mut self,
        x: f64,
        y: f64,
        shift: bool,
        tolerance: f64,
        srgb: &[u8],
    ) -> Result<(), JsError> {
        let stroke = Stroke::solid(colour(srgb)?, PEN_STROKE_WIDTH);
        self.session
            .pen_press(self.point(x, y), shift, self.distance(tolerance), stroke)
            .map_err(to_js)
    }

    #[wasm_bindgen(js_name = penDrag)]
    pub fn pen_drag(&mut self, x: f64, y: f64, shift: bool) -> Result<(), JsError> {
        self.session
            .pen_drag(self.point(x, y), shift)
            .map_err(to_js)
    }

    /// Returns the path's id when the press completed it (closed or ended).
    #[wasm_bindgen(js_name = penRelease)]
    pub fn pen_release(&mut self) -> Result<Option<String>, JsError> {
        Ok(self.session.pen_release().map_err(to_js)?.map(encode_id))
    }

    #[wasm_bindgen(js_name = penHover)]
    pub fn pen_hover(&mut self, x: f64, y: f64, tolerance: f64) -> bool {
        let (point, tolerance) = (self.point(x, y), self.distance(tolerance));
        self.session.pen_hover(point, tolerance)
    }

    #[wasm_bindgen(js_name = penFinish)]
    pub fn pen_finish(&mut self) -> Result<Option<String>, JsError> {
        Ok(self.session.pen_finish().map_err(to_js)?.map(encode_id))
    }

    /// Finish the pen path or stop editing a path; true if either was active.
    #[wasm_bindgen(js_name = finishMode)]
    pub fn finish_mode(&mut self) -> Result<bool, JsError> {
        self.session.finish_mode().map_err(to_js)
    }

    /// "pen", "path", or nothing.
    pub fn mode(&self) -> Option<String> {
        self.session.mode().map(|mode| mode_name(mode).to_owned())
    }

    #[wasm_bindgen(js_name = beginPathEdit)]
    pub fn begin_path_edit(&mut self) -> Result<bool, JsError> {
        self.session.begin_path_edit().map_err(to_js)
    }

    /// "handle", "anchor", "segment" (an anchor was inserted there) or "miss".
    #[wasm_bindgen(js_name = pathPress)]
    pub fn path_press(
        &mut self,
        x: f64,
        y: f64,
        tolerance: f64,
        additive: bool,
    ) -> Result<String, JsError> {
        let outcome = self
            .session
            .path_press(self.point(x, y), self.distance(tolerance), additive)
            .map_err(to_js)?;
        Ok(match outcome {
            PressOutcome::Handle => "handle",
            PressOutcome::Anchor => "anchor",
            PressOutcome::Segment => "segment",
            PressOutcome::Miss => "miss",
        }
        .to_owned())
    }

    #[wasm_bindgen(js_name = pathDrag)]
    pub fn path_drag(&mut self, x: f64, y: f64, shift: bool, alt: bool) -> Result<(), JsError> {
        self.session
            .path_drag(
                self.point(x, y),
                Modifiers {
                    shift,
                    alt,
                    ..Modifiers::default()
                },
            )
            .map_err(to_js)
    }

    #[wasm_bindgen(js_name = pathRelease)]
    pub fn path_release(&mut self) -> Result<bool, JsError> {
        self.session.path_release().map_err(to_js)
    }

    #[wasm_bindgen(js_name = pathCancelDrag)]
    pub fn path_cancel_drag(&mut self) -> Result<(), JsError> {
        self.session.path_cancel_drag().map_err(to_js)
    }

    /// Toggles corner/smooth on an anchor; returns whether editing continues.
    #[wasm_bindgen(js_name = pathDoubleClick)]
    pub fn path_double_click(&mut self, x: f64, y: f64, tolerance: f64) -> Result<bool, JsError> {
        self.session
            .path_double_click(self.point(x, y), self.distance(tolerance))
            .map_err(to_js)
    }

    // ---- Overlay -------------------------------------------------------------------

    /// Everything drawn over the artwork, as JSON, in screen pixels — plus
    /// the artboard's place on screen. Sizes a label shows (frame width and
    /// height, the artboard's size) stay in document units. One call per
    /// frame, not one per node.
    pub fn overlay(&mut self) -> Result<String, JsError> {
        self.session.layout().map_err(to_js)?;
        let overlay = self.session.overlay().map_err(to_js)?;
        let to_screen = self.view.to_screen();
        let mut value = overlay_json(&overlay, to_screen);
        // The pages, for their names and the grid; the current one first
        // as `artboard`, which the page reads for the status bar.
        let current = self.session.current_artboard().map_err(to_js)?;
        let selected = self.session.selection().ids();
        let screen = |r: Rect| {
            let r = to_screen.transform_rect_bbox(r);
            [r.x0, r.y0, r.x1, r.y1]
        };
        value["artboard"] = json!({
            "id": encode_id(current.id),
            "name": current.name,
            "rect": screen(current.rect),
            "width": current.rect.width(),
            "height": current.rect.height(),
        });
        value["artboards"] = self
            .session
            .document()
            .artboards()
            .into_iter()
            .map(|b| {
                json!({
                    "id": encode_id(b.id),
                    "name": b.name,
                    "rect": screen(b.rect),
                    "width": b.rect.width(),
                    "height": b.rect.height(),
                    "current": b.id == current.id,
                    "selected": selected.contains(&b.id),
                })
            })
            .collect::<Vec<_>>()
            .into();
        to_json(&value)
    }
}

impl Editor {
    fn insert(&mut self, node: Node) -> Result<String, JsError> {
        Ok(encode_id(self.session.insert(node).map_err(to_js)?))
    }

    fn id(&self, id: &str) -> Result<NodeId, JsError> {
        let raw: u64 = id.parse().map_err(|_| JsError::new("malformed node id"))?;
        let id = NodeId::from(KeyData::from_ffi(raw));
        if !self.session.document().contains(id) {
            return Err(JsError::new("unknown node id"));
        }
        Ok(id)
    }

    #[allow(clippy::too_many_arguments)]
    fn pointer(
        &self,
        x: f64,
        y: f64,
        shift: bool,
        alt: bool,
        ctrl: bool,
        hit: f64,
        pick: f64,
    ) -> Pointer {
        Pointer {
            point: self.point(x, y),
            modifiers: Modifiers { shift, alt, ctrl },
            hit_tolerance: self.distance(hit),
            pick_tolerance: self.distance(pick),
        }
    }

    /// A screen point, in the document.
    fn point(&self, x: f64, y: f64) -> Point {
        self.view.screen_to_document(Point::new(x, y))
    }

    /// A screen distance, in document units.
    fn distance(&self, screen: f64) -> f64 {
        self.view.screen_distance_to_document(screen)
    }

    fn centre(&self) -> Point {
        let size = self.view.screen_size();
        Point::new(size.width / 2.0, size.height / 2.0)
    }

    /// Fit the current artboard in the view.
    fn fit(&mut self, max_zoom: f64) {
        let area = self.current_rect();
        self.view.fit(area, FIT_PADDING, max_zoom);
        self.fit_pending = false;
    }

    fn current_rect(&self) -> Rect {
        self.session.current_artboard().map_or_else(
            |_| self.session.document().primary_artboard().rect,
            |b| b.rect,
        )
    }

    /// Match the pixmap to the viewport, dropping the pixels if it changes.
    fn sync_pixmap(&mut self) -> Result<(), JsError> {
        if (self.pixmap.width(), self.pixmap.height()) != self.view.device_size() {
            self.pixmap = pixmap_for(&self.view)?;
            self.shown = None;
        }
        Ok(())
    }
}

/// A shape for the Pathfinder module.
fn operand_json(shape: &graphicgene_core::boolean::Operand) -> Value {
    json!({"id": encode_id(shape.id), "d": shape.path.to_svg(), "evenOdd": shape.even_odd})
}

fn path_data(d: &str) -> Result<BezPath, JsError> {
    BezPath::from_svg(d).map_err(|e| JsError::new(&e.to_string()))
}

fn overlay_json(overlay: &Overlay, to_screen: Affine) -> Value {
    let point = |p: Point| {
        let s = to_screen * p;
        [s.x, s.y]
    };
    let line = |&(a, b): &(Point, Point)| {
        let (a, b) = (to_screen * a, to_screen * b);
        [a.x, a.y, b.x, b.y]
    };
    let path = |p: &BezPath| {
        let mut p = p.clone();
        p.apply_affine(to_screen);
        p.to_svg()
    };
    let rect = |r: Rect| {
        let r = to_screen.transform_rect_bbox(r);
        [r.x0, r.y0, r.x1, r.y1]
    };
    let frame = overlay.frame.map(|frame| {
        let (width, height) = frame.size();
        json!({
            "corners": frame.corners().map(point),
            "width": width,
            "height": height,
        })
    });
    let mut value = json!({
        "mode": overlay.mode.map(mode_name),
        "frame": frame,
        "outlines": overlay.outlines.iter().map(path).collect::<Vec<_>>(),
        "hover": overlay.hover.as_ref().map(path),
        "marquee": overlay.marquee.map(rect),
        "knife": overlay.knife.as_ref().map(path),
        "locked": overlay.locked,
        "gesture": overlay.gesture,
        "guides": overlay
            .guides
            .iter()
            .flatten()
            .map(|g| line(&(g.from, g.to)))
            .collect::<Vec<_>>(),
    });
    // Each guide where it crosses the screen: an x for a vertical one, a y
    // for a horizontal one.
    value["rulers"] = json!(
        overlay
            .rulers
            .iter()
            .map(|g| {
                let on_screen = to_screen * Point::new(g.at, g.at);
                match g.axis {
                    GuideAxis::Vertical => json!({"axis": "vertical", "at": on_screen.x}),
                    GuideAxis::Horizontal => json!({"axis": "horizontal", "at": on_screen.y}),
                }
            })
            .collect::<Vec<_>>()
    );
    if let Some(g) = &overlay.gradient {
        value["gradient"] = json!({
            "start": point(g.start),
            "end": point(g.end),
            "radial": g.radial,
        });
    }
    if let Some(pen) = &overlay.pen {
        value["pen"] = json!({
            "anchors": pen.anchors.iter().copied().map(point).collect::<Vec<_>>(),
            "handles": pen.handles.iter().map(line).collect::<Vec<_>>(),
            "preview": pen.preview.as_ref().map(path),
            "closable": pen.closable,
        });
    }
    if let Some(edit) = &overlay.path {
        value["path"] = json!({
            "outline": path(&edit.outline),
            "anchors": edit.anchors.iter().map(|&(at, selected)| json!({
                "at": point(at),
                "selected": selected,
            })).collect::<Vec<_>>(),
            "handles": edit.handles.iter().map(line).collect::<Vec<_>>(),
        });
    }
    // Where the page puts its text field: the text box's space to the
    // screen as a CSS matrix, and the type to set it in.
    if let Some(text) = &overlay.text {
        let [a, b, c, d, e, f] = (to_screen * text.transform).as_coeffs();
        value["text"] = json!({
            "id": encode_id(text.id),
            "matrix": [a, b, c, d, e, f],
            "content": text.content,
            "family": text.style.family,
            "size": text.style.size,
            "lineHeight": text.style.line_height,
            "tracking": text.style.tracking,
            "align": align_name(text.style.align),
            "width": text.bounds.width(),
            "height": text.bounds.height(),
            "wrap": text.wrap,
        });
        // What the field cannot show, already on the screen.
        if let Some(marks) = &text.marks {
            let to_screen = to_screen * text.transform;
            let line = |&(a, b): &(Point, Point)| {
                let (a, b) = (to_screen * a, to_screen * b);
                [a.x, a.y, b.x, b.y]
            };
            let path = |p: &BezPath| {
                let mut p = p.clone();
                p.apply_affine(to_screen);
                p.to_svg()
            };
            value["text"]["marks"] = json!({
                "caret": line(&marks.caret),
                "selection": path(&marks.selection),
                "area": path(&marks.area),
            });
        }
    }
    value
}

fn align_name(align: TextAlign) -> &'static str {
    match align {
        TextAlign::Left => "left",
        TextAlign::Center => "center",
        TextAlign::Right => "right",
    }
}

/// An exported image: straight-alpha RGBA rows, ready for `ImageData`.
#[wasm_bindgen]
pub struct ExportedImage(graphicgene_render::export::Image);

#[wasm_bindgen]
impl ExportedImage {
    #[wasm_bindgen(getter)]
    pub fn width(&self) -> u32 {
        self.0.width
    }

    #[wasm_bindgen(getter)]
    pub fn height(&self) -> u32 {
        self.0.height
    }

    /// A copy of the pixels, as a `Uint8ClampedArray`.
    pub fn pixels(&self) -> Clamped<Vec<u8>> {
        Clamped(self.0.pixels.clone())
    }
}

fn properties_json(p: &Properties) -> Value {
    fn shared<T>(value: Shared<T>, to_value: impl Fn(T) -> Value) -> Value {
        match value {
            Shared::Same(v) => to_value(v),
            Shared::Mixed => json!("mixed"),
        }
    }
    let colour = |c: Option<LinearRgba>| c.map_or(Value::Null, |c| json!(c.to_srgb8()));
    let mut out = json!({
        "count": p.count,
        "x": p.x,
        "y": p.y,
        "width": p.width,
        "height": p.height,
        "rotation": p.rotation,
        "opacity": shared(p.opacity, |o| json!(o)),
        "blendMode": shared(p.blend_mode, |m| json!(m.css())),
        "shadow": shared(p.shadow, |s| {
            s.map_or(Value::Null, |s| {
                json!({"x": s.x, "y": s.y, "blur": s.blur, "color": s.color.to_srgb8()})
            })
        }),
        "blur": shared(p.blur, |b| json!(b)),
    });
    if let Some(fill) = p.fill.clone() {
        out["fill"] = shared(fill, |fill| fill.map_or(Value::Null, |f| paint_json(&f)));
    }
    if let Some(stroke) = p.stroke {
        out["stroke"] = shared(stroke, colour);
    }
    if let Some(width) = p.stroke_width {
        out["strokeWidth"] = shared(width, |w| json!(w));
    }
    if let Some(cap) = p.stroke_cap {
        out["strokeCap"] = shared(cap, |c| json!(cap_name(c)));
    }
    if let Some(join) = p.stroke_join {
        out["strokeJoin"] = shared(join, |j| json!(join_name(j)));
    }
    if let Some(dash) = p.stroke_dash {
        out["strokeDash"] = shared(dash, |d| json!(d));
    }
    if let Some(gap) = p.stroke_gap {
        out["strokeGap"] = shared(gap, |g| json!(g));
    }
    if let Some(brush) = p.stroke_brush {
        out["strokeBrush"] = shared(brush, |b| {
            b.map_or(Value::Null, |b| {
                json!({"roundness": b.roundness, "angle": b.angle, "start": b.start, "end": b.end})
            })
        });
    }
    if let Some(corners) = p.corners {
        out["corners"] = json!(corners.map(|c| shared(c, |r| json!(r))));
    }
    if let Some(sides) = p.sides {
        out["sides"] = shared(sides, |n| json!(n));
    }
    if let Some(points) = p.star_points {
        out["starPoints"] = shared(points, |n| json!(n));
    }
    if let Some(inner) = p.star_inner {
        out["starInner"] = shared(inner, |n| json!(n));
    }
    if let Some(instances) = p.instances {
        out["instances"] = json!(instances);
    }
    if let (Some(x), Some(y)) = (p.gap_x, p.gap_y) {
        out["gapX"] = shared(x, |gap| json!(gap));
        out["gapY"] = shared(y, |gap| json!(gap));
    }
    if let Some(stack) = p.stack {
        out["stack"] = shared(stack, |stack| match stack {
            None => Value::Null,
            Some(stack) => json!({
                "axis": match stack.axis {
                    Distribute::Horizontal => "row",
                    Distribute::Vertical => "column",
                },
                "gap": stack.gap,
                "align": match stack.align {
                    StackAlign::Start => "start",
                    StackAlign::Center => "center",
                    StackAlign::End => "end",
                },
            }),
        });
    }
    if let Some(own) = p.own_paint {
        out["ownPaint"] = shared(own, |on| json!(on));
    }
    if let Some(own) = p.own_text {
        out["ownText"] = shared(own, |on| json!(on));
    }
    if let Some(text) = &p.text {
        out["text"] = json!({
            "family": shared(text.family.clone(), |f| json!(f)),
            "size": shared(text.size, |s| json!(s)),
            "weight": shared(text.weight, |w| json!(w)),
            "lineHeight": shared(text.line_height, |h| json!(h)),
            "tracking": shared(text.tracking, |t| json!(t)),
            "align": shared(text.align, |a| json!(align_name(a))),
            "boxWidth": shared(text.width, |w| json!(w)),
        });
    }
    out
}

/// A property change from the page: JSON with exactly one key. Parsed by
/// hand from a `Value`: a derived enum does the same in twice the wasm.
fn parse_property(change: &str) -> Result<Property, JsError> {
    let invalid = |why: &str| JsError::new(&format!("invalid property change: {why}"));
    let value: Value = serde_json::from_str(change).map_err(|e| invalid(&e.to_string()))?;
    let Some((key, value)) = value
        .as_object()
        .filter(|o| o.len() == 1)
        .and_then(|o| o.iter().next())
    else {
        return Err(invalid("expected an object with one key"));
    };
    let number = || value.as_f64().ok_or_else(|| invalid("expected a number"));
    let colour =
        |value: &Value| colour_value(value).ok_or_else(|| invalid("expected [r, g, b, a]"));
    let index = |value: &Value| {
        value
            .as_u64()
            .and_then(|i| usize::try_from(i).ok())
            .ok_or_else(|| invalid("expected a stop index"))
    };
    Ok(match key.as_str() {
        "x" => Property::X(number()?),
        "y" => Property::Y(number()?),
        "stackGap" => Property::StackGap(number()?),
        "stackAlign" => Property::StackAlign(match value.as_str() {
            Some("start") => StackAlign::Start,
            Some("center") => StackAlign::Center,
            Some("end") => StackAlign::End,
            _ => return Err(invalid("expected start, center or end")),
        }),
        "gapX" => Property::Gap(Distribute::Horizontal, number()?),
        "gapY" => Property::Gap(Distribute::Vertical, number()?),
        "width" => Property::Width(number()?),
        "height" => Property::Height(number()?),
        "rotation" => Property::Rotation(number()?),
        "opacity" => Property::Opacity(number()? as f32),
        "blendMode" => Property::BlendMode(
            value
                .as_str()
                .and_then(BlendMode::from_css)
                .ok_or_else(|| invalid("expected a CSS blend mode"))?,
        ),
        "shadow" if value.is_null() => Property::Shadow(None),
        "shadow" => {
            let field = |name: &str| {
                value
                    .get(name)
                    .and_then(Value::as_f64)
                    .ok_or_else(|| invalid("expected a shadow's x, y and blur"))
            };
            let color = value
                .get("color")
                .ok_or_else(|| invalid("expected a shadow's colour"))?;
            Property::Shadow(Some(Shadow {
                x: field("x")?,
                y: field("y")?,
                blur: field("blur")?,
                color: colour(color)?,
            }))
        }
        "blur" => Property::Blur(number()?),
        "fill" if value.is_null() => Property::Fill(None),
        "fill" => Property::Fill(Some(colour(value)?)),
        "fillKind" => Property::FillKind(match value.as_str() {
            Some("solid") => FillKind::Solid,
            Some("linear") => FillKind::Linear,
            Some("radial") => FillKind::Radial,
            _ => return Err(invalid("expected solid, linear or radial")),
        }),
        "fillStopColor" => Property::FillStopColor {
            index: index(&value["index"])?,
            color: colour(&value["color"])?,
        },
        "fillStopOffset" => Property::FillStopOffset {
            index: index(&value["index"])?,
            offset: value["offset"]
                .as_f64()
                .ok_or_else(|| invalid("expected an offset"))?,
        },
        "fillAngle" => Property::FillAngle(number()?),
        "addFillStop" => Property::AddFillStop,
        "removeFillStop" => Property::RemoveFillStop(index(value)?),
        "stroke" if value.is_null() => Property::Stroke(None),
        "stroke" => Property::Stroke(Some(Stroke::solid(
            colour(&value["color"])?,
            value["width"]
                .as_f64()
                .ok_or_else(|| invalid("a stroke needs a width"))?,
        ))),
        "strokeColor" => Property::StrokeColor(colour(value)?),
        "strokeWidth" => Property::StrokeWidth(number()?),
        "strokeCap" => Property::StrokeCap(match value.as_str() {
            Some("butt") => LineCap::Butt,
            Some("round") => LineCap::Round,
            Some("square") => LineCap::Square,
            _ => return Err(invalid("expected butt, round or square")),
        }),
        "strokeJoin" => Property::StrokeJoin(match value.as_str() {
            Some("miter") => LineJoin::Miter,
            Some("round") => LineJoin::Round,
            Some("bevel") => LineJoin::Bevel,
            _ => return Err(invalid("expected miter, round or bevel")),
        }),
        "strokeDash" => Property::StrokeDash(number()?),
        "strokeGap" => Property::StrokeGap(number()?),
        "strokeBrush" if value.is_null() => Property::StrokeBrush(None),
        "strokeBrush" => {
            let part = |name: &str| {
                value[name]
                    .as_f64()
                    .ok_or_else(|| invalid("a brush needs roundness, angle, start and end"))
            };
            Property::StrokeBrush(Some(Brush {
                roundness: part("roundness")?,
                angle: part("angle")?,
                start: part("start")?,
                end: part("end")?,
            }))
        }
        "fontFamily" => Property::FontFamily(
            value
                .as_str()
                .ok_or_else(|| invalid("expected a family name"))?
                .to_owned(),
        ),
        "fontSize" => Property::FontSize(number()?),
        "fontWeight" => Property::FontWeight(number()? as u16),
        "textWidth" if value.is_null() => Property::TextWidth(None),
        "textWidth" => Property::TextWidth(Some(number()?)),
        "fixedWidth" => Property::FixedWidth(
            value
                .as_bool()
                .ok_or_else(|| invalid("expected true or false"))?,
        ),
        "lineHeight" => Property::LineHeight(number()?),
        "tracking" => Property::Tracking(number()?),
        "textAlign" => Property::TextAlign(match value.as_str() {
            Some("left") => TextAlign::Left,
            Some("center") => TextAlign::Center,
            Some("right") => TextAlign::Right,
            _ => return Err(invalid("expected left, center or right")),
        }),
        "cornerRadius" => match value.as_f64() {
            Some(radius) => Property::CornerRadius {
                corner: None,
                radius,
            },
            None => Property::CornerRadius {
                corner: Some(
                    value["corner"]
                        .as_u64()
                        .filter(|c| *c < 4)
                        .ok_or_else(|| invalid("expected a corner 0 to 3"))?
                        as usize,
                ),
                radius: value["radius"]
                    .as_f64()
                    .ok_or_else(|| invalid("expected a radius"))?,
            },
        },
        "sides" => Property::Sides(count(number()?)),
        "starPoints" => Property::StarPoints(count(number()?)),
        "starInner" => Property::StarInner(number()?),
        _ => return Err(invalid(&format!("unknown property {key}"))),
    })
}

/// A whole number of sides or points from a typed value.
fn count(n: f64) -> u32 {
    if n.is_finite() {
        n.round().clamp(0.0, f64::from(u32::MAX)) as u32
    } else {
        0
    }
}

/// A fill for the page: a solid colour as `[r, g, b, a]`, as fills always
/// were; a gradient as `{kind, angle, stops: [{color, offset}]}`, the angle
/// in degrees counter-clockwise in the shape's box.
fn paint_json(paint: &Paint) -> Value {
    match paint {
        Paint::Solid(color) => json!(color.to_srgb8()),
        Paint::Gradient(gradient) => json!({
            "kind": match gradient.kind {
                GradientKind::Linear => "linear",
                GradientKind::Radial => "radial",
            },
            "angle": gradient.angle(),
            "stops": gradient
                .stops
                .iter()
                .map(|stop| json!({"color": stop.color.to_srgb8(), "offset": stop.offset}))
                .collect::<Vec<_>>(),
        }),
    }
}

fn cap_name(cap: LineCap) -> &'static str {
    match cap {
        LineCap::Butt => "butt",
        LineCap::Round => "round",
        LineCap::Square => "square",
    }
}

fn join_name(join: LineJoin) -> &'static str {
    match join {
        LineJoin::Miter => "miter",
        LineJoin::Round => "round",
        LineJoin::Bevel => "bevel",
    }
}

/// `[r, g, b, a]` in sRGB bytes.
fn colour_value(value: &Value) -> Option<LinearRgba> {
    let byte = |c: &Value| c.as_u64().and_then(|c| u8::try_from(c).ok());
    match value.as_array()?.as_slice() {
        [r, g, b, a] => Some(LinearRgba::from_srgb8(
            byte(r)?,
            byte(g)?,
            byte(b)?,
            byte(a)?,
        )),
        _ => None,
    }
}

fn mode_name(mode: Mode) -> &'static str {
    match mode {
        Mode::Pen => "pen",
        Mode::PathEdit => "path",
        Mode::Text => "text",
    }
}

/// A pixmap covering the viewport in device pixels.
fn pixmap_for(view: &View) -> Result<Pixmap, JsError> {
    let (width, height) = view.device_size();
    Pixmap::new(width, height).ok_or_else(|| JsError::new("invalid viewport size"))
}

fn colour(srgb: &[u8]) -> Result<LinearRgba, JsError> {
    let &[r, g, b, a] = srgb else {
        return Err(JsError::new("colour must be 4 sRGB bytes"));
    };
    Ok(LinearRgba::from_srgb8(r, g, b, a))
}

/// Node ids cross the boundary as opaque strings.
///
/// Encoded from the slotmap key rather than searched for: id lookup runs on
/// every frame of a drag, so it has to be O(1). The UI must treat these as
/// opaque and only echo back what it was given.
fn encode_id(id: NodeId) -> String {
    id.data().as_ffi().to_string()
}

fn to_json(value: &Value) -> Result<String, JsError> {
    serde_json::to_string(value).map_err(|e| JsError::new(&e.to_string()))
}

fn to_js(e: graphicgene_core::error::CoreError) -> JsError {
    JsError::new(&e.to_string())
}
