//! CPU renderer, backed by `tiny-skia`.
//!
//! The hard part of vector rendering is tessellation and antialiasing, not
//! reaching the GPU, and `tiny-skia` is the rasterizer behind `resvg` which PNG
//! export will need anyway. See CLAUDE.md for why v0.1 is CPU-first.
//!
//! A redraw covers only the dirty rect it is given. Only the items reaching
//! into that rect are drawn, into a scratch buffer, and only the rect is
//! copied into the target, row by row.
//!
//! The scratch buffer is the target's full size, not the dirty rect's, and
//! that is deliberate. tiny-skia chops curves where they cross the edge of
//! the buffer, and where a curve is chopped changes how it is flattened —
//! so a curve drawn into a rect-sized buffer comes out up to ~20/255 off
//! along its antialiased edge compared with a full redraw, leaving faint
//! seams wherever a region was redrawn. Drawing at the full size keeps every
//! edge exactly as a full redraw draws it; the cost stays proportional to
//! the items touched, since the rest of the scratch is never read. The
//! scratch buffer and the path builder are reused, so a steady drag
//! allocates nothing here once warmed up — except a dashed stroke's pattern
//! and a gradient's stops, which tiny-skia takes as `Vec`s.

use graphicgene_core::color::LinearRgba;
use std::ops::Range;

use graphicgene_core::geom::{Affine, BezPath, Bounds, PathEl, Point, Vec2, union};
use graphicgene_core::node::{BlendMode, FillRule as NodeFillRule, LineCap, LineJoin};
use graphicgene_core::paint::{Gradient, GradientKind, Paint as Fill};
use tiny_skia::{
    BlendMode as SkBlendMode, Color, FillRule, FilterQuality, GradientStop, IntSize,
    LineCap as SkLineCap, LineJoin as SkLineJoin, LinearGradient, Mask, Paint, PathBuilder,
    Pattern, Pixmap, PixmapMut, PixmapPaint, PixmapRef, Point as SkPoint, RadialGradient,
    Rect as SkRect, Shader, SpreadMode, Stroke as SkStroke, StrokeDash, Transform,
};

use crate::RenderError;
use crate::renderer::Renderer;
use crate::scene::{ClipShape, RenderItem, RenderLayer, RenderScene, device_area};

#[derive(Debug, Default)]
pub struct CpuRenderer {
    /// Handed back by each finished path (`Path::clear`), so its allocation
    /// is reused by the next one.
    builder: PathBuilder,
    /// Backing store for partial redraws, the size of the target. Only the
    /// dirty rect of it is ever cleared or read.
    scratch: Vec<u8>,
    /// Buffers for layers (see `RenderLayer`), one per depth of nesting,
    /// and for a layer's clip mask, shadow and blur: reused, like `scratch`.
    pool: Pool,
}

#[derive(Debug, Default)]
struct Pool {
    layers: Vec<Vec<u8>>,
    mask: Vec<u8>,
    shadow: Vec<u8>,
    line: Vec<u32>,
    other_line: Vec<u32>,
}

impl CpuRenderer {
    pub fn new() -> Self {
        Self::default()
    }
}

/// A rectangle of whole pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl PixelRect {
    /// The whole pixels that `area` touches, clipped to a `width` × `height`
    /// target. `None` if nothing is left.
    pub fn covering(area: Bounds, width: u32, height: u32) -> Option<Self> {
        // Before clamping: `max` would quietly turn a NaN into 0.
        if !(area.x0 < area.x1 && area.y0 < area.y1) {
            return None;
        }
        let x0 = area.x0.floor().max(0.0);
        let y0 = area.y0.floor().max(0.0);
        let x1 = area.x1.ceil().min(f64::from(width));
        let y1 = area.y1.ceil().min(f64::from(height));
        if !(x1 > x0 && y1 > y0) {
            return None;
        }
        Some(Self {
            x: x0 as u32,
            y: y0 as u32,
            width: (x1 - x0) as u32,
            height: (y1 - y0) as u32,
        })
    }

    pub fn bounds(self) -> Bounds {
        Bounds::new(
            f64::from(self.x),
            f64::from(self.y),
            f64::from(self.x + self.width),
            f64::from(self.y + self.height),
        )
    }
}

impl Renderer for CpuRenderer {
    type Target = Pixmap;
    type Error = RenderError;

    /// Redraw the part of `target` that `dirty` touches, from scratch: it is
    /// cleared to the scene's background, then the artboard and every item
    /// that reaches it are drawn through `view`, back to front. Pixels
    /// outside it are left alone.
    fn render(
        &mut self,
        scene: &RenderScene,
        view: Affine,
        dirty: Bounds,
        target: &mut Pixmap,
    ) -> Result<(), RenderError> {
        let (width, height) = (target.width(), target.height());
        let Some(rect) = PixelRect::covering(dirty, width, height) else {
            return Ok(());
        };
        let background = scene
            .background
            .map_or(Color::TRANSPARENT, |c| to_sk_color(c, 1.0));
        let area = rect.bounds();

        // Past half the target, clearing and copying back through the scratch
        // buffer costs more than it saves: redraw the whole target directly.
        let rect_area = u64::from(rect.width) * u64::from(rect.height);
        if rect_area * 2 >= u64::from(width) * u64::from(height) {
            // Everything is cleared, so everything on the target is drawn —
            // not just what reaches the dirty rect.
            let whole = Bounds::new(0.0, 0.0, f64::from(width), f64::from(height));
            target.fill(background);
            let mut canvas = target.as_mut();
            let mut painter = Painter {
                builder: &mut self.builder,
                pool: &mut self.pool,
                view,
            };
            painter.scene(scene, whole, &mut canvas);
            return Ok(());
        }

        let stride = width as usize * 4;
        let len = stride * height as usize;
        if self.scratch.len() < len {
            self.scratch.resize(len, 0);
        }
        let (x0, x1) = (rect.x as usize * 4, (rect.x + rect.width) as usize * 4);
        let rows = rect.y as usize..(rect.y + rect.height) as usize;

        // Clear just the rect to the background; the rest of the scratch
        // buffer may hold anything, since it is never copied out.
        let fill = background.premultiply().to_color_u8();
        let fill = [fill.red(), fill.green(), fill.blue(), fill.alpha()];
        for y in rows.clone() {
            let (pixels, _) = self.scratch[y * stride + x0..y * stride + x1].as_chunks_mut::<4>();
            pixels.fill(fill);
        }
        {
            let mut canvas = PixmapMut::from_bytes(&mut self.scratch[..len], width, height)
                .ok_or(RenderError::BadTargetSize { width, height })?;
            let mut painter = Painter {
                builder: &mut self.builder,
                pool: &mut self.pool,
                view,
            };
            painter.scene(scene, area, &mut canvas);
        }

        let data = target.data_mut();
        for y in rows {
            let span = y * stride + x0..y * stride + x1;
            data[span.clone()].copy_from_slice(&self.scratch[span]);
        }
        Ok(())
    }
}

/// One draw of a scene: the renderer's reused parts, and the view.
struct Painter<'a> {
    builder: &'a mut PathBuilder,
    pool: &'a mut Pool,
    /// Document to device pixels of the target.
    view: Affine,
}

impl Painter<'_> {
    /// Everything reaching into `area` (device pixels), back to front: the
    /// artboards, then the items and layers.
    fn scene(&mut self, scene: &RenderScene, area: Bounds, canvas: &mut PixmapMut) {
        for artboard in &scene.artboards {
            if !intersects(device_area(self.view, artboard.rect), area) {
                continue;
            }
            let mut paint = Paint {
                anti_alias: true,
                ..Default::default()
            };
            paint.set_color(to_sk_color(artboard.fill, 1.0));
            let [_, b, c, ..] = self.view.as_coeffs();
            if b == 0.0 && c == 0.0 {
                // An unrotated view keeps the artboard a device-space rect, so
                // only its overlap with `area` is filled: the scratch buffer is
                // full-size, and filling the whole page for every small redraw
                // cost more than the redraw. `area`'s edges sit on whole pixels,
                // so cutting there changes no pixel's coverage.
                let page = self.view.transform_rect_bbox(artboard.rect).intersect(area);
                if let Some(rect) = SkRect::from_ltrb(
                    page.x0 as f32,
                    page.y0 as f32,
                    page.x1 as f32,
                    page.y1 as f32,
                ) {
                    canvas.fill_rect(rect, &paint, Transform::identity(), None);
                }
            } else if let Some(rect) = SkRect::from_ltrb(
                artboard.rect.x0 as f32,
                artboard.rect.y0 as f32,
                artboard.rect.x1 as f32,
                artboard.rect.y1 as f32,
            ) {
                canvas.fill_rect(rect, &paint, to_sk_transform(self.view), None);
            }
        }
        if scene.outline {
            // Outline view shows every path as it is: no layer's opacity,
            // clip or effects.
            for item in &scene.items {
                if intersects(device_area(self.view, item.bounds), area) {
                    draw(self.builder, item, self.view, true, canvas);
                }
            }
            return;
        }
        let mut next = 0;
        self.items(
            scene,
            0..scene.items.len(),
            &mut next,
            area,
            canvas,
            (0, 0),
            0,
        );
    }

    /// Items `range` that reach into `area`, and the layers starting among
    /// them, onto `canvas`, whose top-left corner is device pixel `origin`.
    /// `next` is the first layer not yet reached.
    #[allow(clippy::too_many_arguments)]
    fn items(
        &mut self,
        scene: &RenderScene,
        range: Range<usize>,
        next: &mut usize,
        area: Bounds,
        canvas: &mut PixmapMut,
        origin: (i32, i32),
        depth: usize,
    ) {
        let to_canvas = Affine::translate((-f64::from(origin.0), -f64::from(origin.1))) * self.view;
        let mut i = range.start;
        while i < range.end {
            if let Some(layer) = scene.layers.get(*next)
                && layer.items.start == i
            {
                let end = layer.items.end;
                let index = *next;
                *next += 1;
                self.layer(scene, index, next, area, canvas, origin, depth);
                // Past any layer inside it that was not reached.
                while scene.layers.get(*next).is_some_and(|l| l.items.start < end) {
                    *next += 1;
                }
                i = end;
                continue;
            }
            let item = &scene.items[i];
            if intersects(device_area(self.view, item.bounds), area) {
                draw(self.builder, item, to_canvas, false, canvas);
            }
            i += 1;
        }
    }

    /// Layer `index`: its items into a buffer of its own, clipped, its
    /// effects applied, then composited onto `canvas` within `area`.
    ///
    /// The buffer covers the layer's device bounds on the canvas — never a
    /// size that depends on `area` — so that the layer is drawn exactly as a
    /// full redraw draws it (see the module docs on why a buffer's edges
    /// matter). Only the part of it `area` depends on is cleared and drawn:
    /// `area`, grown by how far a blur or a shadow reaches.
    #[allow(clippy::too_many_arguments)]
    fn layer(
        &mut self,
        scene: &RenderScene,
        index: usize,
        next: &mut usize,
        area: Bounds,
        canvas: &mut PixmapMut,
        origin: (i32, i32),
        depth: usize,
    ) {
        let layer = &scene.layers[index];
        let reach = device_area(self.view, layer.bounds);
        if !intersects(reach, area) {
            return;
        }
        let (cw, ch) = (canvas.width(), canvas.height());
        let at = |b: Bounds, o: (i32, i32)| b - Vec2::new(f64::from(o.0), f64::from(o.1));
        let Some(rel) = PixelRect::covering(at(reach, origin), cw, ch) else {
            return;
        };
        let buffer = (origin.0 + rel.x as i32, origin.1 + rel.y as i32);
        let (bw, bh) = (rel.width, rel.height);

        // How far each effect reaches, in device pixels, and so the part of
        // the buffer that `area` depends on.
        let zoom = self.view.determinant().abs().sqrt();
        let blur = boxes(layer.effects.blur * zoom / 2.0);
        let mut needed = grow(area, blur.iter().sum::<usize>());
        let shadow = layer.effects.shadow.map(|shadow| {
            let [a, b, c, d, _, _] = self.view.as_coeffs();
            let offset = (
                (a * shadow.x + c * shadow.y).round() as i32,
                (b * shadow.x + d * shadow.y).round() as i32,
            );
            (shadow, offset, boxes(shadow.blur * zoom / 2.0))
        });
        if let Some((_, offset, radii)) = &shadow {
            let source = area - Vec2::new(f64::from(offset.0), f64::from(offset.1));
            needed = union(needed, grow(source, radii.iter().sum::<usize>()));
        }
        let Some(work) = PixelRect::covering(at(needed, buffer), bw, bh) else {
            return;
        };

        if self.pool.layers.len() <= depth {
            self.pool.layers.resize_with(depth + 1, Vec::new);
        }
        let mut data = std::mem::take(&mut self.pool.layers[depth]);
        let len = bw as usize * bh as usize * 4;
        if data.len() < len {
            data.resize(len, 0);
        }
        clear(&mut data[..len], bw, work);
        let Some(mut buf) = PixmapMut::from_bytes(&mut data[..len], bw, bh) else {
            self.pool.layers[depth] = data;
            return;
        };
        let work_abs = at(work.bounds(), (-buffer.0, -buffer.1));
        self.items(
            scene,
            layer.items.clone(),
            next,
            work_abs,
            &mut buf,
            buffer,
            depth + 1,
        );

        let to_buffer = Affine::translate((-f64::from(buffer.0), -f64::from(buffer.1))) * self.view;
        if let Some(clip) = &layer.clip {
            self.clip(&mut data[..len], bw, bh, work, clip, to_buffer);
        }

        // Where, on the canvas, the layer and its shadow land within `area`.
        let canvas_area = at(area, origin);
        if let Some((shadow, offset, radii)) = shadow {
            let mut pixels = std::mem::take(&mut self.pool.shadow);
            if pixels.len() < len {
                pixels.resize(len, 0);
            }
            let [r, g, b, a] = shadow.color.to_srgb8();
            for y in work.y..work.y + work.height {
                let row = y as usize * bw as usize * 4;
                for x in work.x..work.x + work.width {
                    let i = row + x as usize * 4;
                    let coverage = u32::from(data[i + 3]) * u32::from(a) / 255;
                    let premultiply = |c: u8| ((u32::from(c) * coverage + 127) / 255) as u8;
                    pixels[i..i + 4].copy_from_slice(&[
                        premultiply(r),
                        premultiply(g),
                        premultiply(b),
                        coverage as u8,
                    ]);
                }
            }
            let lines = (&mut self.pool.line, &mut self.pool.other_line);
            box_blur(&mut pixels[..len], bw, work, radii, lines);
            let place = (
                buffer.0 + offset.0 - origin.0,
                buffer.1 + offset.1 - origin.1,
            );
            composite(canvas, &pixels[..len], (bw, bh), place, canvas_area, layer);
            self.pool.shadow = pixels;
        }
        if layer.effects.blur > 0.0 {
            let lines = (&mut self.pool.line, &mut self.pool.other_line);
            box_blur(&mut data[..len], bw, work, blur, lines);
        }
        let place = (buffer.0 - origin.0, buffer.1 - origin.1);
        composite(canvas, &data[..len], (bw, bh), place, canvas_area, layer);
        self.pool.layers[depth] = data;
    }

    /// Keep only what lies inside `clip`, within `work`.
    fn clip(
        &mut self,
        data: &mut [u8],
        width: u32,
        height: u32,
        work: PixelRect,
        clip: &ClipShape,
        to_buffer: Affine,
    ) {
        let mut path = std::mem::take(self.builder);
        append_path(&mut path, &clip.path);
        let Some(shape) = path.finish() else {
            // Nothing to clip to: nothing shows.
            clear(data, width, work);
            return;
        };
        let size = width as usize * height as usize;
        let mut bytes = std::mem::take(&mut self.pool.mask);
        bytes.clear();
        bytes.resize(size, 0);
        if let Some(mut mask) =
            IntSize::from_wh(width, height).and_then(|s| Mask::from_vec(bytes, s))
        {
            let rule = match clip.fill_rule {
                NodeFillRule::NonZero => FillRule::Winding,
                NodeFillRule::EvenOdd => FillRule::EvenOdd,
            };
            mask.fill_path(
                &shape,
                rule,
                true,
                to_sk_transform(to_buffer * clip.transform),
            );
            let coverage = mask.data();
            for y in work.y..work.y + work.height {
                for x in work.x..work.x + work.width {
                    let m = u32::from(coverage[y as usize * width as usize + x as usize]);
                    if m == 255 {
                        continue;
                    }
                    let i = (y as usize * width as usize + x as usize) * 4;
                    for c in &mut data[i..i + 4] {
                        *c = ((u32::from(*c) * m + 127) / 255) as u8;
                    }
                }
            }
            self.pool.mask = mask.take();
        }
        *self.builder = shape.clear();
    }
}

/// `area` grown by `pixels` on every side.
fn grow(area: Bounds, pixels: usize) -> Bounds {
    let by = pixels as f64 + 1.0;
    area.inflate(by, by)
}

/// Clear `rect` of a `width`-wide RGBA buffer to transparent.
fn clear(data: &mut [u8], width: u32, rect: PixelRect) {
    let stride = width as usize * 4;
    for y in rect.y..rect.y + rect.height {
        let row = y as usize * stride;
        data[row + rect.x as usize * 4..row + (rect.x + rect.width) as usize * 4].fill(0);
    }
}

/// Draw a layer's buffer (`size`, premultiplied) onto `canvas` with its top
/// left at `place`, only within `area` (canvas pixels), with the layer's
/// opacity and blend mode. A whole-pixel offset and no filtering: the
/// pixels go across as they are.
fn composite(
    canvas: &mut PixmapMut,
    data: &[u8],
    size: (u32, u32),
    place: (i32, i32),
    area: Bounds,
    layer: &RenderLayer,
) {
    let Some(pixels) = PixmapRef::from_bytes(data, size.0, size.1) else {
        return;
    };
    let spot = Bounds::new(
        f64::from(place.0),
        f64::from(place.1),
        f64::from(place.0) + f64::from(size.0),
        f64::from(place.1) + f64::from(size.1),
    );
    let Some(rect) = PixelRect::covering(spot.intersect(area), canvas.width(), canvas.height())
    else {
        return;
    };
    let Some(rect) = SkRect::from_xywh(
        rect.x as f32,
        rect.y as f32,
        rect.width as f32,
        rect.height as f32,
    ) else {
        return;
    };
    let paint = Paint {
        shader: Pattern::new(
            pixels,
            SpreadMode::Pad,
            FilterQuality::Nearest,
            layer.opacity,
            Transform::from_translate(place.0 as f32, place.1 as f32),
        ),
        blend_mode: sk_blend(layer.blend_mode),
        anti_alias: false,
        ..Default::default()
    };
    canvas.fill_rect(rect, &paint, Transform::identity(), None);
}

/// The radii of three box blurs that together come close to a Gaussian of
/// standard deviation `sigma` pixels — the usual stand-in, three passes
/// of a running sum instead of a kernel per pixel.
fn boxes(sigma: f64) -> [usize; 3] {
    // NaN too: a blur of no size.
    if sigma.is_nan() || sigma <= 0.3 {
        return [0; 3];
    }
    let ideal = (12.0 * sigma * sigma / 3.0 + 1.0).sqrt();
    let mut lower = ideal.floor() as i64;
    if lower % 2 == 0 {
        lower -= 1;
    }
    let upper = lower + 2;
    let l = lower as f64;
    let m = ((12.0 * sigma * sigma - 3.0 * l * l - 12.0 * l - 9.0) / (-4.0 * l - 4.0)).round();
    let width = |i: usize| if (i as f64) < m { lower } else { upper };
    [0, 1, 2].map(|i| ((width(i) - 1) / 2).max(0) as usize)
}

/// Blur `rect` of a `width`-wide RGBA buffer by three boxes of `radii`,
/// across then down. Pixels outside `rect` count as transparent and are
/// left as they are.
fn box_blur(
    data: &mut [u8],
    width: u32,
    rect: PixelRect,
    radii: [usize; 3],
    (a, b): (&mut Vec<u32>, &mut Vec<u32>),
) {
    if radii == [0; 3] {
        return;
    }
    let stride = width as usize * 4;
    let (x0, y0) = (rect.x as usize, rect.y as usize);
    let (w, h) = (rect.width as usize, rect.height as usize);
    for channel in 0..4 {
        for y in 0..h {
            let at = |x: usize| (y0 + y) * stride + (x0 + x) * 4 + channel;
            blur_line(data, w, at, radii, (&mut *a, &mut *b));
        }
        for x in 0..w {
            let at = |y: usize| (y0 + y) * stride + (x0 + x) * 4 + channel;
            blur_line(data, h, at, radii, (&mut *a, &mut *b));
        }
    }
}

/// One row or column of `n` values, found at `at(i)`, through each box:
/// `a` and `b` are reused lines, read from one and written to the other.
fn blur_line(
    data: &mut [u8],
    n: usize,
    at: impl Fn(usize) -> usize,
    radii: [usize; 3],
    (a, b): (&mut Vec<u32>, &mut Vec<u32>),
) {
    a.clear();
    a.extend((0..n).map(|i| u32::from(data[at(i)])));
    for r in radii {
        if r == 0 {
            continue;
        }
        let span = 2 * r as u32 + 1;
        // A running sum over the window, zero beyond the ends.
        let mut sum: u32 = a.iter().take(r + 1).sum();
        b.clear();
        for i in 0..n {
            b.push((sum + span / 2) / span);
            if i + r + 1 < n {
                sum += a[i + r + 1];
            }
            if i >= r {
                sum -= a[i - r];
            }
        }
        std::mem::swap(a, b);
    }
    for (i, &v) in a.iter().enumerate() {
        data[at(i)] = v.min(255) as u8;
    }
}

fn sk_blend(mode: BlendMode) -> SkBlendMode {
    match mode {
        BlendMode::Normal => SkBlendMode::SourceOver,
        BlendMode::Darken => SkBlendMode::Darken,
        BlendMode::Multiply => SkBlendMode::Multiply,
        BlendMode::ColorBurn => SkBlendMode::ColorBurn,
        BlendMode::Lighten => SkBlendMode::Lighten,
        BlendMode::Screen => SkBlendMode::Screen,
        BlendMode::ColorDodge => SkBlendMode::ColorDodge,
        BlendMode::Overlay => SkBlendMode::Overlay,
        BlendMode::SoftLight => SkBlendMode::SoftLight,
        BlendMode::HardLight => SkBlendMode::HardLight,
        BlendMode::Difference => SkBlendMode::Difference,
        BlendMode::Exclusion => SkBlendMode::Exclusion,
        BlendMode::Hue => SkBlendMode::Hue,
        BlendMode::Saturation => SkBlendMode::Saturation,
        BlendMode::Color => SkBlendMode::Color,
        BlendMode::Luminosity => SkBlendMode::Luminosity,
    }
}

/// Shift `target`'s pixels by (`dx`, `dy`) — what a pan does to a picture
/// that has not otherwise changed — and return the strips left uncovered,
/// which the caller must redraw. A shift of a whole dimension or more leaves
/// nothing to reuse, and returns the whole target.
pub fn scroll(target: &mut Pixmap, dx: i32, dy: i32) -> Vec<PixelRect> {
    let (width, height) = (target.width() as i32, target.height() as i32);
    if dx.abs() >= width || dy.abs() >= height {
        let whole = Bounds::new(0.0, 0.0, f64::from(width), f64::from(height));
        return PixelRect::covering(whole, width as u32, height as u32)
            .into_iter()
            .collect();
    }
    let stride = width as usize * 4;
    let span = (width - dx.abs()) as usize * 4;
    let (from_x, to_x) = if dx >= 0 {
        (0, dx as usize * 4)
    } else {
        (dx.unsigned_abs() as usize * 4, 0)
    };
    let data = target.data_mut();
    let mut copy_row = |y: i32| {
        let source = y - dy;
        if (0..height).contains(&source) {
            let from = source as usize * stride + from_x;
            data.copy_within(from..from + span, y as usize * stride + to_x);
        }
    };
    // Walk the rows against the direction of travel, so none is overwritten
    // before it has been copied.
    if dy > 0 {
        (0..height).rev().for_each(&mut copy_row);
    } else {
        (0..height).for_each(&mut copy_row);
    }

    let (w, h) = (width as u32, height as u32);
    let mut exposed = Vec::with_capacity(2);
    match dy.signum() {
        1 => exposed.push(PixelRect {
            x: 0,
            y: 0,
            width: w,
            height: dy as u32,
        }),
        -1 => exposed.push(PixelRect {
            x: 0,
            y: (height + dy) as u32,
            width: w,
            height: dy.unsigned_abs(),
        }),
        _ => {}
    }
    match dx.signum() {
        1 => exposed.push(PixelRect {
            x: 0,
            y: 0,
            width: dx as u32,
            height: h,
        }),
        -1 => exposed.push(PixelRect {
            x: (width + dx) as u32,
            y: 0,
            width: dx.unsigned_abs(),
            height: h,
        }),
        _ => {}
    }
    exposed
}

/// What outline view draws every path in.
const OUTLINE_COLOR: LinearRgba = LinearRgba::BLACK;

fn draw(
    builder: &mut PathBuilder,
    item: &RenderItem,
    view: Affine,
    outline: bool,
    canvas: &mut PixmapMut,
) {
    if let Some(layout) = &item.coloured {
        for (fill, glyphs) in &layout.coloured {
            draw_glyphs(builder, glyphs, fill, item, view, outline, canvas);
        }
    }
    let mut path = std::mem::take(builder);
    append_path(&mut path, &item.path);
    let Some(path) = path.finish() else {
        // An empty or degenerate path: nothing to draw, and nothing to reuse.
        return;
    };

    // Composed in f64 before narrowing, so zooming does not compound the
    // f32 rounding of two separate transforms.
    let transform = to_sk_transform(view * item.transform);

    if outline {
        // Width 0 is tiny-skia's hairline: one device pixel at any zoom,
        // whatever the item's own transform. Opacity does not apply — the
        // point is to see every shape.
        let mut paint = Paint {
            anti_alias: true,
            ..Default::default()
        };
        paint.set_color(to_sk_color(OUTLINE_COLOR, 1.0));
        let hairline = SkStroke {
            width: 0.0,
            ..Default::default()
        };
        canvas.stroke_path(&path, &paint, &hairline, transform, None);
        *builder = path.clear();
        return;
    }

    // A picture's pixels are borrowed as they are, not copied: they are
    // the 8-bit sRGB, premultiplied, that tiny-skia draws in.
    if let Some(bitmap) = &item.image
        && let Some(pixels) = PixmapRef::from_bytes(&bitmap.rgba, bitmap.width, bitmap.height)
    {
        let paint = PixmapPaint {
            opacity: item.opacity,
            quality: FilterQuality::Bilinear,
            blend_mode: sk_blend(item.blend_mode),
        };
        // The pixels sit at one per unit from the origin, the picture's own
        // space; scaled to its box should the two ever disagree.
        let scale = Affine::scale_non_uniform(
            item.paint_box.width() / bitmap.width as f64,
            item.paint_box.height() / bitmap.height as f64,
        );
        let at = to_sk_transform(view * item.transform * scale);
        canvas.draw_pixmap(0, 0, pixels, &paint, at, None);
        *builder = path.clear();
        return;
    }

    // A shape's own blend mode applies to its fill and its stroke apiece;
    // a layer's is applied once, to the layer (see `Painter::layer`).
    let blend_mode = sk_blend(item.blend_mode);
    if let Some(fill) = &item.fill {
        let mut paint = Paint {
            anti_alias: true,
            blend_mode,
            ..Default::default()
        };
        match fill {
            Fill::Solid(color) => paint.set_color(to_sk_color(*color, item.opacity)),
            Fill::Gradient(gradient) => {
                paint.shader = gradient_shader(gradient, item.paint_box, item.opacity);
            }
        }
        let rule = match item.fill_rule {
            NodeFillRule::NonZero => FillRule::Winding,
            NodeFillRule::EvenOdd => FillRule::EvenOdd,
        };
        canvas.fill_path(&path, &paint, rule, transform, None);
    }

    if let Some(stroke) = item.stroke
        && item.brushed.is_none()
    {
        let mut paint = Paint {
            anti_alias: true,
            blend_mode,
            ..Default::default()
        };
        paint.set_color(to_sk_color(stroke.color, item.opacity));
        let sk_stroke = SkStroke {
            width: stroke.width as f32,
            line_cap: match stroke.cap {
                LineCap::Butt => SkLineCap::Butt,
                LineCap::Round => SkLineCap::Round,
                LineCap::Square => SkLineCap::Square,
            },
            line_join: match stroke.join {
                LineJoin::Miter => SkLineJoin::Miter,
                LineJoin::Round => SkLineJoin::Round,
                LineJoin::Bevel => SkLineJoin::Bevel,
            },
            // The one allocation in a draw, and only for dashed strokes:
            // tiny-skia takes the pattern as a Vec. None for a pattern it
            // cannot draw (no length at all), which then draws solid.
            dash: stroke
                .dash
                .and_then(|d| StrokeDash::new(vec![d.length as f32, d.gap as f32], 0.0)),
            ..Default::default()
        };
        canvas.stroke_path(&path, &paint, &sk_stroke, transform, None);
    }

    *builder = path.clear();
    if let (Some(brushed), Some(stroke)) = (&item.brushed, item.stroke) {
        let mut path = std::mem::take(builder);
        append_path(&mut path, brushed);
        let Some(path) = path.finish() else {
            return;
        };
        let mut paint = Paint {
            anti_alias: true,
            blend_mode,
            ..Default::default()
        };
        paint.set_color(to_sk_color(stroke.color, item.opacity));
        canvas.fill_path(&path, &paint, FillRule::Winding, transform, None);
        *builder = path.clear();
    }
}

/// Glyphs a text's span colours, in their own fill but the text's place,
/// opacity and blend mode.
fn draw_glyphs(
    builder: &mut PathBuilder,
    glyphs: &BezPath,
    fill: &Fill,
    item: &RenderItem,
    view: Affine,
    outline: bool,
    canvas: &mut PixmapMut,
) {
    let mut path = std::mem::take(builder);
    append_path(&mut path, glyphs);
    let Some(path) = path.finish() else {
        return;
    };
    let transform = to_sk_transform(view * item.transform);
    let mut paint = Paint {
        anti_alias: true,
        blend_mode: sk_blend(item.blend_mode),
        ..Default::default()
    };
    if outline {
        paint.set_color(to_sk_color(OUTLINE_COLOR, 1.0));
        let hairline = SkStroke {
            width: 0.0,
            ..Default::default()
        };
        canvas.stroke_path(&path, &paint, &hairline, transform, None);
    } else {
        match fill {
            Fill::Solid(color) => paint.set_color(to_sk_color(*color, item.opacity)),
            Fill::Gradient(gradient) => {
                paint.shader = gradient_shader(gradient, item.paint_box, item.opacity);
            }
        }
        canvas.fill_path(&path, &paint, FillRule::Winding, transform, None);
    }
    *builder = path.clear();
}

fn to_sk_transform(affine: Affine) -> Transform {
    let [a, b, c, d, e, f] = affine.as_coeffs().map(|v| v as f32);
    Transform::from_row(a, b, c, d, e, f)
}

/// tiny-skia works in 8-bit sRGB; the document works in linear f32.
/// This conversion is the boundary, and it only ever runs outward.
/// A gradient as tiny-skia draws it. The gradient lives in the unit square
/// of the path's box; the shader's transform stretches that square over the
/// box, and the fill's transform takes it on to the device, as it does the
/// path. Its stops are the one allocation in such a draw.
///
/// A box with no width or height cannot hold a gradient, and tiny-skia
/// declines one there; the last colour fills it instead, which is what
/// tiny-skia does for any gradient that collapses to a point.
fn gradient_shader(gradient: &Gradient, paint_box: Bounds, opacity: f32) -> Shader<'static> {
    let stops: Vec<GradientStop> = gradient
        .stops
        .iter()
        .map(|stop| GradientStop::new(stop.offset as f32, to_sk_color(stop.color, opacity)))
        .collect();
    let last = gradient
        .stops
        .last()
        .map_or(LinearRgba::TRANSPARENT, |s| s.color);
    let unit = Transform::from_row(
        paint_box.width() as f32,
        0.0,
        0.0,
        paint_box.height() as f32,
        paint_box.x0 as f32,
        paint_box.y0 as f32,
    );
    let point = |p: Point| SkPoint::from_xy(p.x as f32, p.y as f32);
    let (start, end) = (point(gradient.start), point(gradient.end));
    let shader = match gradient.kind {
        GradientKind::Linear => LinearGradient::new(start, end, stops, SpreadMode::Pad, unit),
        GradientKind::Radial => {
            let radius = (gradient.end - gradient.start).hypot() as f32;
            RadialGradient::new(start, 0.0, start, radius, stops, SpreadMode::Pad, unit)
        }
    };
    shader.unwrap_or(Shader::SolidColor(to_sk_color(last, opacity)))
}

fn to_sk_color(color: LinearRgba, opacity: f32) -> tiny_skia::Color {
    let [r, g, b, a] = LinearRgba {
        a: color.a * opacity.clamp(0.0, 1.0),
        ..color
    }
    .to_srgb8();
    tiny_skia::Color::from_rgba8(r, g, b, a)
}

fn append_path(builder: &mut PathBuilder, path: &graphicgene_core::geom::BezPath) {
    for el in path.elements() {
        match el {
            PathEl::MoveTo(p) => builder.move_to(p.x as f32, p.y as f32),
            PathEl::LineTo(p) => builder.line_to(p.x as f32, p.y as f32),
            PathEl::QuadTo(c, p) => builder.quad_to(c.x as f32, c.y as f32, p.x as f32, p.y as f32),
            PathEl::CurveTo(c1, c2, p) => builder.cubic_to(
                c1.x as f32,
                c1.y as f32,
                c2.x as f32,
                c2.y as f32,
                p.x as f32,
                p.y as f32,
            ),
            PathEl::ClosePath => builder.close(),
        }
    }
}

fn intersects(a: Bounds, b: Bounds) -> bool {
    a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1
}
