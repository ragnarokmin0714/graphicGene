//! The geometry of Pathfinder: shapes combined into one — united, the front
//! ones cut out of the back one, their overlap, or everything but it — and
//! of the knife, which cuts one apart along a line.
//!
//! The core decides which shapes take part, puts them on the page, and
//! places the result (`graphicgene_core::boolean`); this does only the
//! geometry, with `linesweeper`, on kurbo's curves directly, so a result
//! keeps its curves. It is a crate and a wasm module of its own because
//! `linesweeper` measured +168 KB raw, +64 KB gzipped, in the main module —
//! a twelfth of it, for something used now and then. The page fetches it
//! the first time Pathfinder is used.

use kurbo::{BezPath, ParamCurve, PathEl, Point, Rect, Shape as _, Vec2};
use linesweeper::{BinaryOp, FillRule as SweepRule, binary_op};

#[cfg(target_arch = "wasm32")]
mod wasm;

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
    /// The name the page and the core use: `unite`, `minusFront`,
    /// `intersect`, `exclude`.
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

/// A shape to combine: its outline on the page, and whether it fills
/// even-odd.
pub struct Shape {
    pub path: BezPath,
    pub even_odd: bool,
}

/// `shapes`, back to front, combined `how`: simple contours, holes running
/// against their outsides, so the result fills the same under either rule.
/// `None` when nothing is left, or the geometry could not be worked out
/// (a NaN or an infinity in a path).
///
/// Each shape is settled first — its open subpaths closed, as its fill
/// closes them, and an even-odd shape made into plain contours — so shapes
/// with different fill rules combine as they are drawn.
pub fn combine(shapes: &[Shape], how: Combine) -> Option<BezPath> {
    let mut settled = shapes.iter().map(|s| {
        let rule = if s.even_odd {
            SweepRule::EvenOdd
        } else {
            SweepRule::NonZero
        };
        contours(&closed(&s.path), &BezPath::new(), rule, BinaryOp::Union)
    });
    let mut result = settled.next()??;
    let op = match how {
        Combine::Unite => BinaryOp::Union,
        Combine::MinusFront => BinaryOp::Difference,
        Combine::Intersect => BinaryOp::Intersection,
        Combine::Exclude => BinaryOp::Xor,
    };
    for shape in settled {
        result = contours(&result, &shape?, SweepRule::NonZero, op)?;
    }
    (!result.elements().is_empty()).then_some(result)
}

/// `shape` cut apart along `line`: its pieces, each an outside with the
/// holes in it. A line that stops short is carried on straight until it is
/// past the shape, so a stroke across it always parts it. Fewer than two
/// pieces mean it was not cut; none, that its geometry could not be worked
/// out.
///
/// The line is closed round the far side of the page, which makes it the
/// edge of a region; the shape inside that region and the shape outside it
/// meet exactly along the line. Even-odd, so that a line crossing itself
/// still has different sides of it everywhere.
pub fn divide(shape: &Shape, line: &BezPath) -> Vec<BezPath> {
    let rule = if shape.even_odd {
        SweepRule::EvenOdd
    } else {
        SweepRule::NonZero
    };
    let nothing = BezPath::new();
    let cut = |settled: BezPath| {
        let bounds = settled.bounding_box();
        let side = contours(
            &beyond(line, bounds)?,
            &nothing,
            SweepRule::EvenOdd,
            BinaryOp::Union,
        )?;
        let mut pieces = islands(&settled, &side, BinaryOp::Intersection)?;
        pieces.extend(islands(&settled, &side, BinaryOp::Difference)?);
        // Slivers where the line runs along an edge.
        let least = bounds.area() * 1e-7;
        pieces.retain(|piece| piece.area().abs() > least);
        Some(pieces)
    };
    contours(&closed(&shape.path), &nothing, rule, BinaryOp::Union)
        .and_then(cut)
        .unwrap_or_default()
}

/// The parts of `a op b` that do not touch each other but at points.
fn islands(a: &BezPath, b: &BezPath, op: BinaryOp) -> Option<Vec<BezPath>> {
    let found = binary_op(a, b, SweepRule::NonZero, op).ok()?;
    let all: Vec<_> = found.contours().collect();
    Some(
        found
            .contours()
            .zip(0..)
            .filter(|(contour, _)| contour.outer)
            .map(|(contour, i)| {
                let mut piece = contour.path.clone();
                for hole in all.iter().filter(|c| c.parent.is_some_and(|p| p.0 == i)) {
                    piece.extend(hole.path.iter());
                }
                piece
            })
            .collect(),
    )
}

/// `line`, carried on at both ends until well outside `bounds` and closed
/// round the outside. An end already outside goes straight out from the
/// middle, so it cannot cross the bounds again; one inside goes on the way
/// it was heading.
fn beyond(line: &BezPath, bounds: Rect) -> Option<BezPath> {
    let first = line.segments().next()?;
    let last = line.segments().last()?;
    let centre = bounds.center();
    let far = 2.0 * (bounds.width().hypot(bounds.height())).max(1.0);
    let out = |end: Point, heading: Vec2| {
        let way = if bounds.contains(end) || end == centre {
            heading
        } else {
            end - centre
        };
        let way = if way.hypot() > 0.0 {
            way.normalize()
        } else {
            Vec2::new(1.0, 0.0)
        };
        end + way * ((end - centre).hypot() + far)
    };
    let start = out(first.start(), first.start() - first.eval(0.01));
    let end = out(last.end(), last.end() - last.eval(0.99));

    let mut path = BezPath::new();
    path.move_to(start);
    path.line_to(first.start());
    path.extend(line.elements().iter().skip(1).copied());
    path.line_to(end);
    // Back round the outside, in chords that stay clear of the bounds.
    let (from, to) = ((end - centre).atan2(), (start - centre).atan2());
    const CHORDS: u32 = 12;
    let turn = (to - from).rem_euclid(std::f64::consts::TAU);
    for i in 0..=CHORDS {
        let angle = from + turn * f64::from(i) / f64::from(CHORDS);
        path.line_to(centre + Vec2::from_angle(angle) * far);
    }
    path.close_path();
    Some(path)
}

fn contours(a: &BezPath, b: &BezPath, rule: SweepRule, op: BinaryOp) -> Option<BezPath> {
    let found = binary_op(a, b, rule, op).ok()?;
    let mut out = BezPath::new();
    for contour in found.contours() {
        out.extend(contour.path.iter());
    }
    Some(out)
}

/// `path` with every open subpath closed, as its fill closes it.
fn closed(path: &BezPath) -> BezPath {
    let mut out = BezPath::new();
    let mut open = false;
    for &el in path.elements() {
        match el {
            PathEl::MoveTo(_) => {
                if open {
                    out.close_path();
                }
                out.push(el);
                open = false;
            }
            PathEl::ClosePath => {
                out.push(el);
                open = false;
            }
            _ => {
                out.push(el);
                open = true;
            }
        }
    }
    if open {
        out.close_path();
    }
    out
}
