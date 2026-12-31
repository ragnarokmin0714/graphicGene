//! Text: a node holding a string and a style, and the layout that turns
//! them into glyph outlines, drawn like any other path.
//!
//! The shaping here is deliberately simple: each character is mapped to a
//! glyph through the font's cmap, advanced by its advance width, and kerned
//! against the glyph before it — OpenType GPOS pair kerning, or the older
//! `kern` table. That sets Latin, Greek and Cyrillic text, and Chinese,
//! Japanese and Korean, the way a browser does, bar ligatures. Scripts that
//! need real shaping — Arabic joining, Indic reordering, Thai marks — do
//! not come out right. A full shaper (rustybuzz, harfrust) would replace
//! `shape_line` when they matter, at 200–300 KB of gzipped wasm against
//! this 41 KB; see ROADMAP.md.
//!
//! Lines break at newlines, and in a box of a fixed width where the next
//! word would not fit; otherwise the box is as wide as its longest line. Each line box follows CSS — the line height split evenly above the
//! font's ascent and below its descent — so the page's editing overlay, a
//! browser text field, lines up with what is drawn.

use std::collections::BTreeSet;
use std::sync::Arc;

use kurbo::{Affine, BezPath, ParamCurveNearest, Point, Rect, Shape, Vec2};
use serde::{Deserialize, Serialize};
use ttf_parser::gpos::{PairAdjustment, PositioningSubtable};
use ttf_parser::{Face, GlyphId, OutlineBuilder, Tag};

use crate::color::LinearRgba;
use crate::fonts::Fonts;
use crate::paint::Paint;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// Regular and bold: the weights the bundled families come in.
pub const REGULAR: u16 = 400;
pub const BOLD: u16 = 700;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextStyle {
    /// A family name; the session's fonts supply its faces.
    pub family: String,
    /// In document units.
    pub size: f64,
    /// A multiple of the size.
    pub line_height: f64,
    pub align: TextAlign,
    /// 100 to 900, as CSS's `font-weight`; written only when not regular.
    #[serde(default = "regular", skip_serializing_if = "is_regular")]
    pub weight: u16,
    /// Room added after every character, in thousandths of its size, as
    /// Illustrator's tracking; negative tightens. Written only when not 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tracking: f64,
}

fn is_zero(value: &f64) -> bool {
    *value == 0.0
}

fn regular() -> u16 {
    REGULAR
}

fn is_regular(weight: &u16) -> bool {
    *weight == REGULAR
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            family: String::new(),
            size: 24.0,
            line_height: 1.2,
            align: TextAlign::Left,
            weight: REGULAR,
            tracking: 0.0,
        }
    }
}

/// Characters `start..end` of a text — counted in characters, not bytes —
/// set differently from the rest: each field given overrides the text's
/// own. A text keeps its spans sorted, apart and never empty.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextSpan {
    pub start: usize,
    pub end: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<Paint>,
}

/// One character's overrides: a span's fields, without its extent.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Overrides {
    pub size: Option<f64>,
    pub weight: Option<u16>,
    pub fill: Option<Paint>,
}

/// A change to a stretch of characters: the panel's size, weight or
/// colour, applied to what is selected while typing.
#[derive(Debug, Clone, PartialEq)]
pub enum SpanChange {
    Size(f64),
    Weight(u16),
    Fill(Paint),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextNode {
    pub content: String,
    pub style: TextStyle,
    pub fill: Option<Paint>,
    /// Stretches set in another size, weight or colour; see `TextSpan`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<TextSpan>,
    /// A fixed width for the text box, in its own units: lines break to fit
    /// it, as Illustrator's area type and Figma's fixed-width text do.
    /// `None`: the box grows with its longest line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// A curve in the node's own space for the text to run along, on one
    /// line, its baseline on the curve: Illustrator's type on a path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve: Option<Box<BezPath>>,
    /// Outlines and the text box, from the layout pass. Not saved: they
    /// follow from the content, the style and the fonts at hand.
    #[serde(skip)]
    pub layout: Option<Arc<TextLayout>>,
    /// What `layout` was made from, to tell when it is out of date.
    #[serde(skip)]
    pub(crate) layout_key: u64,
}

impl TextNode {
    /// Text in one colour, or none.
    pub fn new(content: impl Into<String>, style: TextStyle, fill: Option<LinearRgba>) -> Self {
        Self {
            content: content.into(),
            style,
            fill: fill.map(Paint::Solid),
            spans: Vec::new(),
            width: None,
            curve: None,
            layout: None,
            layout_key: 0,
        }
    }

    /// Every character's overrides, in order.
    pub fn overrides(&self) -> Vec<Overrides> {
        let mut out = vec![Overrides::default(); self.content.chars().count()];
        for span in &self.spans {
            let end = span.end.min(out.len());
            for o in &mut out[span.start.min(end)..end] {
                *o = Overrides {
                    size: span.size,
                    weight: span.weight,
                    fill: span.fill.clone(),
                };
            }
        }
        out
    }

    /// Spans from per-character overrides: runs of equal ones, merged.
    fn set_overrides(&mut self, overrides: &[Overrides]) {
        self.spans.clear();
        let mut i = 0;
        while i < overrides.len() {
            let o = &overrides[i];
            let mut end = i + 1;
            while end < overrides.len() && overrides[end] == *o {
                end += 1;
            }
            if *o != Overrides::default() {
                self.spans.push(TextSpan {
                    start: i,
                    end,
                    size: o.size,
                    weight: o.weight,
                    fill: o.fill.clone(),
                });
            }
            i = end;
        }
    }

    /// Give characters `start..end` `change`.
    pub fn restyle(&mut self, start: usize, end: usize, change: &SpanChange) {
        let mut overrides = self.overrides();
        let end = end.min(overrides.len());
        for o in &mut overrides[start.min(end)..end] {
            match change {
                SpanChange::Size(size) => o.size = Some(*size),
                SpanChange::Weight(weight) => o.weight = Some(*weight),
                SpanChange::Fill(fill) => o.fill = Some(fill.clone()),
            }
        }
        self.set_overrides(&overrides);
    }

    /// Drop every span's override of one kind — the panel set it for the
    /// whole text.
    pub fn clear_overrides(&mut self, kind: &SpanChange) {
        let mut overrides = self.overrides();
        for o in &mut overrides {
            match kind {
                SpanChange::Size(_) => o.size = None,
                SpanChange::Weight(_) => o.weight = None,
                SpanChange::Fill(_) => o.fill = None,
            }
        }
        self.set_overrides(&overrides);
    }

    /// Take new content, carrying the spans over: what was typed takes the
    /// style of the character before it — or after, at the start — and what
    /// was typed over others, the style of the first of them, as in any text
    /// editor; what was deleted takes its spans with it. The
    /// change is found as the part between what the two share at each end.
    pub fn retext(&mut self, content: &str) {
        if self.spans.is_empty() {
            content.clone_into(&mut self.content);
            return;
        }
        let old: Vec<char> = self.content.chars().collect();
        let new: Vec<char> = content.chars().collect();
        let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let max_suffix = old.len().min(new.len()) - prefix;
        let suffix = old
            .iter()
            .rev()
            .zip(new.iter().rev())
            .take(max_suffix)
            .take_while(|(a, b)| a == b)
            .count();
        let overrides = self.overrides();
        let typed = new.len() - prefix - suffix;
        let like = if prefix < old.len() - suffix {
            overrides[prefix].clone()
        } else if prefix > 0 {
            overrides[prefix - 1].clone()
        } else {
            overrides
                .get(old.len() - suffix)
                .cloned()
                .unwrap_or_default()
        };
        let mut next = Vec::with_capacity(new.len());
        next.extend_from_slice(&overrides[..prefix]);
        next.extend(std::iter::repeat_n(like, typed));
        next.extend_from_slice(&overrides[old.len() - suffix..]);
        content.clone_into(&mut self.content);
        self.set_overrides(&next);
    }

    /// The text box, or where it will be before the first layout: one empty
    /// line.
    pub fn bounds(&self) -> Rect {
        match &self.layout {
            Some(layout) => layout.bounds,
            None => Rect::new(0.0, 0.0, 0.0, self.style.size * self.style.line_height),
        }
    }
}

/// Where one character sits, in the node's own space: the edge a caret
/// before it stands on, and how far it reaches from there. Along a curve
/// both are turned with the glyph.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cell {
    pub top: Point,
    pub bottom: Point,
    pub advance: Vec2,
    /// The line it is on, counted from 0.
    pub line: usize,
}

impl Cell {
    /// An empty cell where this one ends.
    fn after(self) -> Self {
        Self {
            top: self.top + self.advance,
            bottom: self.bottom + self.advance,
            advance: Vec2::ZERO,
            ..self
        }
    }
}

/// One glyph by itself, in the node's own space, with its span's fill if
/// it has one of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct Glyph {
    /// The character it is for, by its place in the content.
    pub at: usize,
    pub fill: Option<Paint>,
    pub path: BezPath,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextLayout {
    /// The outlines of the glyphs in the text's own fill, in the node's
    /// own space: y down, the text box's top-left corner at the origin.
    pub path: BezPath,
    /// Glyphs whose span gives them a fill of their own, by fill.
    pub coloured: Vec<(Paint, BezPath)>,
    /// As wide as the longest line, a line height per line.
    pub bounds: Rect,
    /// Characters no font at hand has in the weight they are wanted in,
    /// by that weight: drawn in another weight or not at all. The app
    /// layer may fetch fonts that have them.
    pub missing: BTreeSet<(u16, char)>,
    /// A cell for every character, and an empty one for the end: where a
    /// caret stands before each.
    pub cells: Vec<Cell>,
}

impl TextLayout {
    /// The place in the text nearest `point` for a caret: on the line at
    /// that height, or, along a curve, simply the nearest.
    pub fn index_at(&self, point: Point, on_curve: bool) -> usize {
        let line = self
            .cells
            .iter()
            .filter(|c| point.y < c.bottom.y)
            .map(|c| c.line)
            .min()
            .or_else(|| self.cells.last().map(|c| c.line));
        let distance = |c: &Cell| {
            if on_curve {
                kurbo::Line::new(c.top, c.bottom)
                    .nearest(point, 1e-6)
                    .distance_sq
            } else {
                (c.top.x - point.x).abs()
            }
        };
        self.cells
            .iter()
            .enumerate()
            .filter(|(_, c)| on_curve || Some(c.line) == line)
            .min_by(|(_, a), (_, b)| distance(a).total_cmp(&distance(b)))
            .map_or(0, |(i, _)| i)
    }

    /// The place a line above or below `index`, nearest across: what the up
    /// and down keys move a caret to. The start or the end of the text past
    /// its first or last line.
    pub fn index_beside(&self, index: usize, down: bool) -> usize {
        let last = self.cells.len().saturating_sub(1);
        let Some(from) = self.cells.get(index) else {
            return last;
        };
        let line = if down {
            Some(from.line + 1)
        } else {
            from.line.checked_sub(1)
        };
        self.cells
            .iter()
            .enumerate()
            .filter(|(_, c)| Some(c.line) == line)
            .min_by(|(_, a), (_, b)| {
                (a.top.x - from.top.x)
                    .abs()
                    .total_cmp(&(b.top.x - from.top.x).abs())
            })
            .map_or(if down { last } else { 0 }, |(i, _)| i)
    }

    /// The start of `index`'s line, or its end: what Home and End move a
    /// caret to. The end of a line that wraps is before the character that
    /// ends it, since after it is the start of the next.
    pub fn line_edge(&self, index: usize, end: bool) -> usize {
        let line = self.cells.get(index).map(|c| c.line);
        let mut on_line = self
            .cells
            .iter()
            .enumerate()
            .filter(|(_, c)| Some(c.line) == line)
            .map(|(i, _)| i);
        let edge = if end {
            on_line.next_back()
        } else {
            on_line.next()
        };
        edge.unwrap_or(index)
    }

    /// The boxes of characters `start..end`: what shows them selected. A
    /// run of the same height on one straight line is one box.
    pub fn boxes(&self, start: usize, end: usize) -> BezPath {
        let mut path = BezPath::new();
        let end = end.min(self.cells.len());
        let mut run: Option<(Cell, Cell)> = None;
        let mut draw = |(first, last): (Cell, Cell)| {
            let after = last.after();
            path.move_to(first.top);
            path.line_to(after.top);
            path.line_to(after.bottom);
            path.line_to(first.bottom);
            path.close_path();
        };
        for &cell in &self.cells[start.min(end)..end] {
            if cell.advance == Vec2::ZERO {
                continue;
            }
            match &mut run {
                Some((first, last))
                    if cell.line == first.line
                        && cell.advance.y == 0.0
                        && first.advance.y == 0.0
                        && cell.top.y == first.top.y
                        && cell.bottom.y == first.bottom.y =>
                {
                    *last = cell;
                }
                _ => {
                    if let Some(done) = run.replace((cell, cell)) {
                        draw(done);
                    }
                }
            }
        }
        if let Some(done) = run {
            draw(done);
        }
        path
    }

    /// The box of every glyph, whatever its fill.
    pub fn ink_bounds(&self) -> Rect {
        self.coloured
            .iter()
            .map(|(_, path)| path.bounding_box())
            .fold(self.path.bounding_box(), |a, b| a.union(b))
    }
}

/// Set `content` in `style` with the fonts at hand.
pub fn layout(fonts: &Fonts, content: &str, style: &TextStyle) -> TextLayout {
    layout_with(fonts, content, style, &[], None, None)
}

/// Set a text node: its content in its style, character by character as
/// its spans override it.
pub fn layout_text(fonts: &Fonts, text: &TextNode) -> TextLayout {
    lay_out(fonts, text, None)
}

/// A text node's glyphs one by one, where `layout_text` sets them: what
/// turning text into shapes takes. Characters that draw nothing are left
/// out.
pub fn glyphs(fonts: &Fonts, text: &TextNode) -> Vec<Glyph> {
    let mut each = Vec::new();
    lay_out(fonts, text, Some(&mut each));
    each.retain(|g| !g.path.elements().is_empty());
    each
}

fn lay_out(fonts: &Fonts, text: &TextNode, each: Option<&mut Vec<Glyph>>) -> TextLayout {
    match &text.curve {
        Some(curve) => layout_on_curve(fonts, text, curve, each),
        None => layout_with(
            fonts,
            &text.content,
            &text.style,
            &text.overrides(),
            text.width.filter(|w| w.is_finite() && *w > 0.0),
            each,
        ),
    }
}

/// `cells` with every gap — a character no font has, a control character —
/// closed: an empty cell where the one before it ends, or where the next
/// begins.
fn filled(cells: Vec<Option<Cell>>, fallback: Cell) -> Vec<Cell> {
    let mut before = cells.iter().flatten().next().map_or(fallback, |c| Cell {
        advance: Vec2::ZERO,
        ..*c
    });
    cells
        .into_iter()
        .map(|cell| {
            let cell = cell.unwrap_or(before);
            before = cell.after();
            cell
        })
        .collect()
}

/// How closely a curve's length is measured, in document units.
const ARCLEN_ACCURACY: f64 = 1e-3;

/// Text along `curve`: one line — a newline is a space — each glyph
/// centred on its place along the curve's length and turned with it, its
/// baseline on the curve. The alignment places the line along the curve;
/// glyphs that would run off either end are not drawn.
fn layout_on_curve(
    fonts: &Fonts,
    text: &TextNode,
    curve: &BezPath,
    mut each: Option<&mut Vec<Glyph>>,
) -> TextLayout {
    use kurbo::{ParamCurve, ParamCurveArclen};
    let style = &text.style;
    let overrides = text.overrides();
    let none = Overrides::default();
    let mut shaper = Shaper::new(fonts, &style.family);
    let (ascent, descent) = shaper.metrics();

    // Each glyph, in order, at its place along the line.
    struct Placed {
        at: usize,
        size: f64,
        index: usize,
        glyph: GlyphId,
        x: f64,
        advance: f64,
        scale: f64,
        fill: Option<Paint>,
    }
    let mut placed = Vec::new();
    let mut x = 0.0;
    let mut previous: Option<(usize, GlyphId, f64)> = None;
    for (i, c) in text.content.chars().enumerate() {
        let c = if c == '\n' || c == '\r' { ' ' } else { c };
        let o = overrides.get(i).unwrap_or(&none);
        let size = o.size.unwrap_or(style.size);
        let weight = o.weight.unwrap_or(style.weight);
        let Some((index, glyph, exact)) = shaper.glyph(c, weight) else {
            if !c.is_control() {
                shaper.missing.insert((weight, c));
            }
            previous = None;
            continue;
        };
        if !exact {
            shaper.missing.insert((weight, c));
        }
        let scale = size / f64::from(shaper.faces[index].units_per_em());
        if let Some((before, left, before_size)) = previous
            && before == index
            && before_size == size
        {
            x += shaper.kerning(index, left, glyph) * scale;
        }
        let advance = f64::from(shaper.faces[index].glyph_hor_advance(glyph).unwrap_or(0)) * scale
            + style.tracking / 1000.0 * size;
        placed.push(Placed {
            at: i,
            size,
            index,
            glyph,
            x,
            advance,
            scale,
            fill: o.fill.clone(),
        });
        x += advance;
        previous = Some((index, glyph, size));
    }

    let segments: Vec<_> = curve.segments().collect();
    let lengths: Vec<f64> = segments.iter().map(|s| s.arclen(ARCLEN_ACCURACY)).collect();
    let total: f64 = lengths.iter().sum();
    let start = match style.align {
        TextAlign::Left => 0.0,
        TextAlign::Center => (total - x) / 2.0,
        TextAlign::Right => total - x,
    };
    // The point at `along` the curve, and the direction it runs there.
    let at = |along: f64| -> Option<(Point, f64)> {
        if !(0.0..=total).contains(&along) {
            return None;
        }
        let point = |segment: &kurbo::PathSeg, t: f64| {
            let (a, b) = if t < 1.0 - 1e-4 {
                (segment.eval(t), segment.eval(t + 1e-4))
            } else {
                (segment.eval(t - 1e-4), segment.eval(t))
            };
            (segment.eval(t), (b - a).atan2())
        };
        let mut left = along;
        for (segment, &length) in segments.iter().zip(&lengths) {
            if left <= length && length > 0.0 {
                return Some(point(segment, segment.inv_arclen(left, ARCLEN_ACCURACY)));
            }
            left -= length;
        }
        // Rounding past the very end: the end.
        segments.last().map(|segment| point(segment, 1.0))
    };

    let mut path = BezPath::new();
    let mut coloured: Vec<(Paint, BezPath)> = Vec::new();
    let mut cells = vec![None; text.content.chars().count() + 1];
    let cell = |frame: Affine, size: f64, advance: f64| {
        let foot = frame * Point::ZERO;
        Cell {
            top: frame * Point::new(0.0, -ascent * size),
            bottom: frame * Point::new(0.0, -descent * size),
            advance: frame * Point::new(advance, 0.0) - foot,
            line: 0,
        }
    };
    let frame_at = |along: f64| {
        let (point, angle) = at(along.clamp(0.0, total)).unwrap_or((Point::ZERO, 0.0));
        Affine::translate(point.to_vec2()) * Affine::rotate(angle)
    };
    // Where the caret stands with nothing on the curve yet.
    let fallback = cell(frame_at(start), style.size, 0.0);
    for glyph in placed {
        let Some((point, angle)) = at(start + glyph.x + glyph.advance / 2.0) else {
            continue;
        };
        let frame = Affine::translate(point.to_vec2())
            * Affine::rotate(angle)
            * Affine::translate((-glyph.advance / 2.0, 0.0));
        cells[glyph.at] = Some(cell(frame, glyph.size, glyph.advance));
        let mut outline = BezPath::new();
        let mut builder = Outline {
            path: &mut outline,
            transform: frame * Affine::scale_non_uniform(glyph.scale, -glyph.scale),
        };
        shaper.faces[glyph.index].outline_glyph(glyph.glyph, &mut builder);
        if let Some(each) = each.as_deref_mut() {
            each.push(Glyph {
                at: glyph.at,
                fill: glyph.fill.clone(),
                path: outline.clone(),
            });
        }
        match glyph.fill {
            Some(fill) => match coloured.iter_mut().find(|(f, _)| *f == fill) {
                Some((_, all)) => all.extend(outline),
                None => coloured.push((fill, outline)),
            },
            None => path.extend(outline),
        }
    }
    let mut layout = TextLayout {
        path,
        coloured,
        bounds: Rect::ZERO,
        missing: shaper.missing,
        cells: filled(cells, fallback),
    };
    let ink = layout.ink_bounds();
    let line = curve.bounding_box();
    layout.bounds = if layout.path.elements().is_empty() && layout.coloured.is_empty() {
        line
    } else {
        ink.union(line)
    };
    layout
}

/// One line, laid out from x = 0 on its own baseline.
struct Line {
    path: BezPath,
    coloured: Vec<(Paint, BezPath)>,
    /// To the end of its last glyph, spaces after it not counted.
    width: f64,
    /// The largest size on it, which sets its height.
    size: f64,
    /// To the end of everything on it, spaces included.
    end: f64,
    /// Each character's place in the content, and its x, advance and size.
    places: Vec<(usize, f64, f64, f64)>,
    /// The character the line ends before — a newline, or the end of the
    /// text — when it is a paragraph's last.
    ends_at: Option<usize>,
    /// Its glyphs one by one, when they are asked for.
    each: Vec<Glyph>,
}

/// A glyph shaped and placed along its paragraph.
struct Placed {
    /// Its character's place in the content.
    at: usize,
    index: usize,
    glyph: GlyphId,
    c: char,
    /// How far kerning moves it against the glyph before it.
    kern: f64,
    advance: f64,
    scale: f64,
    size: f64,
    fill: Option<Paint>,
}

/// Characters a line may break after, or before: a space, or either side
/// of a CJK character, as browsers break Chinese and Japanese.
fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF)
}

/// Punctuation a line never starts with: it belongs with what it closes.
fn no_break_before(c: char) -> bool {
    "，。、；：！？）」』】》〉〕…,.;:!?)]}%".contains(c)
}

fn layout_with(
    fonts: &Fonts,
    content: &str,
    style: &TextStyle,
    overrides: &[Overrides],
    wrap: Option<f64>,
    mut each: Option<&mut Vec<Glyph>>,
) -> TextLayout {
    let mut shaper = Shaper::new(fonts, &style.family);
    // Vertical metrics come from the family's first face — or, lacking
    // one, from whatever font there is, or a common shape of font.
    let (ascent, descent) = shaper.metrics();

    let chars: Vec<char> = content.chars().collect();
    let none = Overrides::default();
    let mut lines = Vec::new();
    let mut start = 0;
    for end in (0..=chars.len()).filter(|&i| i == chars.len() || chars[i] == '\n') {
        // The paragraph's glyphs, shaped once.
        let mut placed: Vec<Placed> = Vec::new();
        let mut previous: Option<(usize, GlyphId, f64)> = None;
        let mut biggest: f64 = 0.0;
        for (i, &c) in chars.iter().enumerate().take(end).skip(start) {
            let o = overrides.get(i).unwrap_or(&none);
            let size = o.size.unwrap_or(style.size);
            let weight = o.weight.unwrap_or(style.weight);
            biggest = biggest.max(size);
            if c == '\r' {
                continue;
            }
            let Some((index, glyph, exact)) = shaper.glyph(c, weight) else {
                if !c.is_control() {
                    shaper.missing.insert((weight, c));
                }
                previous = None;
                continue;
            };
            if !exact {
                shaper.missing.insert((weight, c));
            }
            let scale = size / f64::from(shaper.faces[index].units_per_em());
            let kern = match previous {
                Some((before, left, before_size)) if before == index && before_size == size => {
                    shaper.kerning(index, left, glyph) * scale
                }
                _ => 0.0,
            };
            let advance = f64::from(shaper.faces[index].glyph_hor_advance(glyph).unwrap_or(0))
                * scale
                + style.tracking / 1000.0 * size;
            placed.push(Placed {
                at: i,
                index,
                glyph,
                c,
                kern,
                advance,
                scale,
                size,
                fill: o.fill.clone(),
            });
            previous = Some((index, glyph, size));
        }
        // An empty paragraph is as tall as the text there would be.
        let empty_size = overrides
            .get(start.saturating_sub(1))
            .and_then(|o| o.size)
            .unwrap_or(style.size);
        for range in breaks(&placed, wrap) {
            let mut line = draw_line(&shaper, &placed[range], each.is_some());
            if line.size == 0.0 {
                line.size = if biggest > 0.0 { biggest } else { empty_size };
            }
            lines.push(line);
        }
        if let Some(last) = lines.last_mut() {
            last.ends_at = Some(end);
        }
        start = end + 1;
    }

    let longest = lines.iter().map(|l| l.width).fold(0.0, f64::max);
    let width = wrap.unwrap_or(longest);
    let mut path = BezPath::new();
    let mut coloured: Vec<(Paint, BezPath)> = Vec::new();
    let mut y = 0.0;
    let mut cells = vec![None; chars.len() + 1];
    for (row, line) in lines.into_iter().enumerate() {
        let height = line.size * style.line_height;
        let baseline = (height - (ascent - descent) * line.size) / 2.0 + ascent * line.size;
        let x = match style.align {
            TextAlign::Left => 0.0,
            TextAlign::Center => (width - line.width) / 2.0,
            TextAlign::Right => width - line.width,
        };
        let at = Affine::translate((x, y + baseline));
        let cell = |from: f64, advance: f64, size: f64| Cell {
            top: at * Point::new(from, -ascent * size),
            bottom: at * Point::new(from, -descent * size),
            advance: Vec2::new(advance, 0.0),
            line: row,
        };
        let mut end_size = line.size;
        for &(i, from, advance, size) in &line.places {
            cells[i] = Some(cell(from, advance, size));
            end_size = size;
        }
        if let Some(i) = line.ends_at {
            cells[i] = Some(cell(line.end, 0.0, end_size));
        }
        if let Some(each) = each.as_deref_mut() {
            each.extend(line.each.into_iter().map(|g| Glyph {
                path: at * g.path,
                ..g
            }));
        }
        path.extend(at * line.path);
        for (fill, glyphs) in line.coloured {
            match coloured.iter_mut().find(|(f, _)| *f == fill) {
                Some((_, all)) => all.extend(at * glyphs),
                None => coloured.push((fill, at * glyphs)),
            }
        }
        y += height;
    }
    TextLayout {
        path,
        coloured,
        bounds: Rect::new(0.0, 0.0, width, y),
        missing: shaper.missing,
        // The end of the text always has a cell, so there is one to copy.
        cells: filled(
            cells,
            Cell {
                top: Point::ZERO,
                bottom: Point::new(0.0, style.size),
                advance: Vec2::ZERO,
                line: 0,
            },
        ),
    }
}

/// Where a paragraph's lines start and end, as ranges of its glyphs: all
/// of it on one line without a width to fit, else broken greedily — at the
/// last place a line may break before it runs over, or, for a word longer
/// than the width, before the glyph that runs over. Spaces at the end of a
/// line hang past the width.
fn breaks(placed: &[Placed], wrap: Option<f64>) -> Vec<std::ops::Range<usize>> {
    let Some(width) = wrap else {
        return std::iter::once(0..placed.len()).collect();
    };
    let mut lines = Vec::new();
    let mut start = 0;
    while start < placed.len() {
        let mut x = 0.0;
        let mut last_break: Option<usize> = None;
        let mut end = placed.len();
        for i in start..placed.len() {
            let g = &placed[i];
            if i > start && g.c != ' ' && !no_break_before(g.c) {
                let before = placed[i - 1].c;
                if before == ' ' || is_cjk(before) || is_cjk(g.c) {
                    last_break = Some(i);
                }
            }
            let kern = if i > start { g.kern } else { 0.0 };
            x += kern + g.advance;
            if g.c != ' ' && x > width + 1e-9 && i > start {
                end = last_break.unwrap_or(i);
                break;
            }
        }
        lines.push(start..end);
        start = end;
    }
    if lines.is_empty() {
        lines.push(0..0);
    }
    lines
}

/// One line's glyphs, drawn from x = 0 on its baseline.
fn draw_line(shaper: &Shaper, glyphs: &[Placed], separate: bool) -> Line {
    let mut line = Line {
        path: BezPath::new(),
        coloured: Vec::new(),
        width: 0.0,
        size: 0.0,
        end: 0.0,
        places: Vec::with_capacity(glyphs.len()),
        ends_at: None,
        each: Vec::new(),
    };
    let mut x = 0.0;
    for (i, g) in glyphs.iter().enumerate() {
        line.size = line.size.max(g.size);
        if i > 0 {
            x += g.kern;
        }
        let target = match &g.fill {
            Some(fill) => {
                let at = match line.coloured.iter().position(|(f, _)| f == fill) {
                    Some(at) => at,
                    None => {
                        line.coloured.push((fill.clone(), BezPath::new()));
                        line.coloured.len() - 1
                    }
                };
                &mut line.coloured[at].1
            }
            None => &mut line.path,
        };
        let transform = Affine::translate((x, 0.0)) * Affine::scale_non_uniform(g.scale, -g.scale);
        let mut outline = Outline {
            path: target,
            transform,
        };
        shaper.faces[g.index].outline_glyph(g.glyph, &mut outline);
        if separate {
            let mut path = BezPath::new();
            let mut outline = Outline {
                path: &mut path,
                transform,
            };
            shaper.faces[g.index].outline_glyph(g.glyph, &mut outline);
            line.each.push(Glyph {
                at: g.at,
                fill: g.fill.clone(),
                path,
            });
        }
        line.places.push((g.at, x, g.advance, g.size));
        x += g.advance;
        if g.c != ' ' {
            line.width = x;
        }
    }
    line.end = x;
    line
}

struct Shaper<'a> {
    /// The family's own faces, then every other face, as fallback.
    faces: Vec<Face<'a>>,
    /// Whether each of `faces` is the family's own, and its weight.
    own: Vec<bool>,
    weights: Vec<u16>,
    /// Each face's GPOS kerning lookups, found the first time it kerns.
    kern_lookups: Vec<Option<Vec<u16>>>,
    missing: BTreeSet<(u16, char)>,
    /// Where the previous character of each weight was found: text tends
    /// to stay in one face, and a family sliced for the web has a hundred.
    last_face: Vec<(u16, usize)>,
}

impl<'a> Shaper<'a> {
    fn new(fonts: &'a Fonts, family: &str) -> Self {
        let mut faces = Vec::new();
        let mut own = Vec::new();
        let mut weights = Vec::new();
        for (face, is_own, weight) in fonts.faces_for(family) {
            faces.push(face);
            own.push(is_own);
            weights.push(weight);
        }
        Self {
            kern_lookups: vec![None; faces.len()],
            faces,
            own,
            weights,
            missing: BTreeSet::new(),
            last_face: Vec::new(),
        }
    }

    /// Ascent and descent, as fractions of the size.
    fn metrics(&self) -> (f64, f64) {
        self.faces.first().map_or((0.8, -0.2), |face| {
            let em = f64::from(face.units_per_em());
            (
                f64::from(face.ascender()) / em,
                f64::from(face.descender()) / em,
            )
        })
    }

    /// The face to set `c` in at `weight`: the family's own in that weight,
    /// then any family's in that weight, then the family's in another, then
    /// any. With whether it is in the weight wanted, from the family's own
    /// faces or a fallback's — if not, the caller reports it missing, so
    /// the font with it can be fetched.
    fn glyph(&mut self, c: char, weight: u16) -> Option<(usize, GlyphId, bool)> {
        let found = |face: &Face| face.glyph_index(c).filter(|g| g.0 != 0);
        // The family's faces are slices of one font, so the one that had
        // the last character is as good as any — and likeliest.
        if let Some(&(_, last)) = self.last_face.iter().find(|(w, _)| *w == weight)
            && self.own[last]
            && let Some(glyph) = found(&self.faces[last])
        {
            return Some((last, glyph, true));
        }
        let tiers = [
            |own: bool, exact: bool| own && exact,
            |own: bool, exact: bool| !own && exact,
            |own: bool, exact: bool| own && !exact,
            |own: bool, exact: bool| !own && !exact,
        ];
        for (tier, wanted) in tiers.iter().enumerate() {
            let hit = (0..self.faces.len())
                .filter(|&i| wanted(self.own[i], self.weights[i] == weight))
                .find_map(|i| found(&self.faces[i]).map(|g| (i, g)));
            if let Some((index, glyph)) = hit {
                if tier == 0 {
                    self.last_face.retain(|(w, _)| *w != weight);
                    self.last_face.push((weight, index));
                }
                return Some((index, glyph, tier < 2));
            }
        }
        None
    }

    /// How far `right` moves against `left`, in font units: the GPOS `kern`
    /// feature, applied lookup by lookup as a shaper would, else the older
    /// `kern` table.
    fn kerning(&mut self, index: usize, left: GlyphId, right: GlyphId) -> f64 {
        let face = &self.faces[index];
        if let Some(gpos) = face.tables().gpos {
            let lookups = self.kern_lookups[index].get_or_insert_with(|| {
                let kern = Tag::from_bytes(b"kern");
                let mut indices: Vec<u16> = gpos
                    .features
                    .into_iter()
                    .filter(|feature| feature.tag == kern)
                    .flat_map(|feature| feature.lookup_indices)
                    .collect();
                indices.sort_unstable();
                indices.dedup();
                indices
            });
            if !lookups.is_empty() {
                let mut total = 0.0;
                for &lookup in lookups.iter() {
                    let Some(lookup) = gpos.lookups.get(lookup) else {
                        continue;
                    };
                    // Within a lookup, the first subtable that covers the
                    // pair is the one that applies.
                    for subtable in lookup.subtables.into_iter::<PositioningSubtable>() {
                        if let PositioningSubtable::Pair(pair) = subtable
                            && let Some(adjust) = pair_adjustment(pair, left, right)
                        {
                            total += f64::from(adjust);
                            break;
                        }
                    }
                }
                return total;
            }
        }
        face.tables()
            .kern
            .into_iter()
            .flat_map(|kern| kern.subtables)
            .filter(|table| table.horizontal && !table.variable && !table.has_cross_stream)
            .find_map(|table| table.glyphs_kerning(left, right))
            .map_or(0.0, f64::from)
    }
}

/// A pair adjustment's advance change for the first glyph, if it covers
/// the pair.
fn pair_adjustment(pair: PairAdjustment, left: GlyphId, right: GlyphId) -> Option<i16> {
    match pair {
        PairAdjustment::Format1 { coverage, sets } => {
            let (first, _) = sets.get(coverage.get(left)?)?.get(right)?;
            Some(first.x_advance)
        }
        PairAdjustment::Format2 {
            coverage,
            classes,
            matrix,
        } => {
            coverage.get(left)?;
            let (first, _) = matrix.get((classes.0.get(left), classes.1.get(right)))?;
            Some(first.x_advance)
        }
    }
}

/// Glyph outlines into a path: font units, y up, through `transform`.
struct Outline<'a> {
    path: &'a mut BezPath,
    transform: Affine,
}

impl Outline<'_> {
    fn point(&self, x: f32, y: f32) -> Point {
        self.transform * Point::new(f64::from(x), f64::from(y))
    }
}

impl OutlineBuilder for Outline<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let p = self.point(x, y);
        self.path.move_to(p);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.point(x, y);
        self.path.line_to(p);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (c, p) = (self.point(x1, y1), self.point(x, y));
        self.path.quad_to(c, p);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (c1, c2, p) = (self.point(x1, y1), self.point(x2, y2), self.point(x, y));
        self.path.curve_to(c1, c2, p);
    }

    fn close(&mut self) {
        self.path.close_path();
    }
}

/// A hash of what a layout depends on, so the layout pass can skip text
/// that has not changed since.
pub(crate) fn layout_key(fonts: &Fonts, text: &TextNode) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    fonts.version().hash(&mut hasher);
    text.content.hash(&mut hasher);
    text.style.family.hash(&mut hasher);
    text.style.size.to_bits().hash(&mut hasher);
    text.style.line_height.to_bits().hash(&mut hasher);
    text.style.align.hash(&mut hasher);
    text.style.weight.hash(&mut hasher);
    text.style.tracking.to_bits().hash(&mut hasher);
    text.width.map(f64::to_bits).hash(&mut hasher);
    if let Some(curve) = &text.curve {
        curve.to_svg().hash(&mut hasher);
    }
    for span in &text.spans {
        (span.start, span.end, span.weight).hash(&mut hasher);
        span.size.map(f64::to_bits).hash(&mut hasher);
        // A fill only changes which glyphs go where.
        format!("{:?}", span.fill).hash(&mut hasher);
    }
    // Never 0, which means "not laid out".
    hasher.finish() | 1
}
