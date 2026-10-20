//! The geometry of Pathfinder: shapes combined into one — united, the front
//! ones cut out of the back one, their overlap, or everything but it.
//!
//! The core decides which shapes take part, puts them on the page, and
//! places the result (`graphicgene_core::boolean`); this does only the
//! geometry, with `linesweeper`, on kurbo's curves directly, so a result
//! keeps its curves. It is a crate and a wasm module of its own because
//! `linesweeper` measured +168 KB raw, +64 KB gzipped, in the main module —
//! a twelfth of it, for something used now and then. The page fetches it
//! the first time Pathfinder is used.

use kurbo::{BezPath, PathEl};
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
