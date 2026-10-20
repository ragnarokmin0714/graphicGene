//! Shapes that stay what they are: a rectangle keeps its corner radii, a
//! polygon its number of sides, a star its points, so they can be changed
//! later in the properties panel rather than only point by point.
//!
//! The path is still what is drawn, hit-tested and saved; a `Primitive` is
//! the recipe it came from, kept beside it on the node and turned into the
//! path again whenever one of its parameters changes. Editing the path's
//! points makes it a plain path: the recipe no longer describes it, so it
//! is dropped (see `Command::SetPath`).
//!
//! Parameters live in the node's own space, before its transform — like
//! the path — so a rectangle scaled by its handles scales its corners too.

use serde::{Deserialize, Serialize};

use crate::geom::{BezPath, PathEl, Point, Rect, Shape};

/// Paths of curves are flattened to within this, in document units, where
/// kurbo needs a tolerance; rounded corners are four exact curves anyway.
const TOLERANCE: f64 = 0.1;
/// A polygon has at least a triangle's sides; a star at least three points.
pub const MIN_SIDES: u32 = 3;
pub const MAX_SIDES: u32 = 100;

/// The recipe a shape's path was made from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Primitive {
    Rect {
        rect: Rect,
        /// Top-left, top-right, bottom-right, bottom-left; each held to half
        /// the shorter side when the path is made.
        radii: [f64; 4],
    },
    /// A regular polygon inscribed in `rect`, a corner at the top.
    Polygon { rect: Rect, sides: u32 },
    /// A star inscribed in `rect`, a point at the top; the inner corners lie
    /// at `inner` times the outer radius, 0 to 1.
    Star { rect: Rect, points: u32, inner: f64 },
}

impl Primitive {
    pub fn rect(rect: Rect) -> Self {
        Primitive::Rect {
            rect,
            radii: [0.0; 4],
        }
    }

    pub fn polygon(rect: Rect) -> Self {
        Primitive::Polygon { rect, sides: 6 }
    }

    pub fn star(rect: Rect) -> Self {
        Primitive::Star {
            rect,
            points: 5,
            inner: 0.5,
        }
    }

    /// The path this recipe makes.
    pub fn path(&self) -> BezPath {
        match *self {
            Primitive::Rect { rect, radii } => {
                let most = rect.width().abs().min(rect.height().abs()) / 2.0;
                let r = radii.map(|r| {
                    if r.is_finite() {
                        r.clamp(0.0, most)
                    } else {
                        0.0
                    }
                });
                if r == [0.0; 4] {
                    // As plain rectangles always were, corner for corner.
                    rect.to_path(TOLERANCE)
                } else {
                    kurbo::RoundedRect::from_rect(rect, (r[0], r[1], r[2], r[3])).to_path(TOLERANCE)
                }
            }
            Primitive::Polygon { rect, sides } => {
                let corners = sides.clamp(MIN_SIDES, MAX_SIDES) as usize;
                closed((0..corners).map(|i| on_ellipse(rect, i, corners, 1.0)))
            }
            Primitive::Star {
                rect,
                points,
                inner,
            } => {
                let points = points.clamp(MIN_SIDES, MAX_SIDES) as usize;
                let inner = if inner.is_finite() {
                    inner.clamp(0.0, 1.0)
                } else {
                    0.5
                };
                let corners = points * 2;
                closed((0..corners).map(|i| {
                    let scale = if i % 2 == 0 { 1.0 } else { inner };
                    on_ellipse(rect, i, corners, scale)
                }))
            }
        }
    }

    /// The same recipe in a box drawn anew: what drawing it with a tool
    /// writes as the pointer moves.
    pub fn in_rect(&self, rect: Rect) -> Self {
        let mut out = self.clone();
        match &mut out {
            Primitive::Rect { rect: r, .. }
            | Primitive::Polygon { rect: r, .. }
            | Primitive::Star { rect: r, .. } => *r = rect,
        }
        out
    }

    /// A rectangle drawn before shapes kept their recipe: a closed path of
    /// four straight sides square to its own axes. What lets older
    /// rectangles take a corner radius too.
    pub fn infer(path: &BezPath) -> Option<Primitive> {
        let els = path.elements();
        let mut points = Vec::with_capacity(4);
        for (i, el) in els.iter().enumerate() {
            match (i, el) {
                (0, PathEl::MoveTo(p)) => points.push(*p),
                (1..=4, PathEl::LineTo(p)) => points.push(*p),
                (_, PathEl::ClosePath) if i == els.len() - 1 => {}
                _ => return None,
            }
        }
        // kurbo writes the starting corner again before closing.
        if points.len() == 5 && points[4] == points[0] {
            points.pop();
        }
        let [a, b, c, d] = <[Point; 4]>::try_from(points).ok()?;
        let square = (a.y == b.y && b.x == c.x && c.y == d.y && d.x == a.x)
            || (a.x == b.x && b.y == c.y && c.x == d.x && d.y == a.y);
        let rect = Rect::from_points(a, c);
        (square && rect.width() > 0.0 && rect.height() > 0.0).then(|| Primitive::rect(rect))
    }
}

/// Corner `i` of `n` around the ellipse inscribed in `rect`, starting at
/// the top, at `scale` of the way out from the centre.
fn on_ellipse(rect: Rect, i: usize, n: usize, scale: f64) -> Point {
    let angle = -std::f64::consts::FRAC_PI_2 + std::f64::consts::TAU * i as f64 / n as f64;
    let c = rect.center();
    Point::new(
        c.x + angle.cos() * rect.width() / 2.0 * scale,
        c.y + angle.sin() * rect.height() / 2.0 * scale,
    )
}

fn closed(points: impl Iterator<Item = Point>) -> BezPath {
    let mut path = BezPath::new();
    for (i, p) in points.enumerate() {
        if i == 0 {
            path.move_to(p);
        } else {
            path.line_to(p);
        }
    }
    path.close_path();
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_square_cornered_rectangle_is_the_path_it_always_was() {
        let rect = Rect::new(10.0, 20.0, 110.0, 70.0);
        assert_eq!(Primitive::rect(rect).path(), rect.to_path(TOLERANCE));
        assert_eq!(
            Primitive::infer(&rect.to_path(TOLERANCE)),
            Some(Primitive::rect(rect))
        );
    }

    #[test]
    fn corners_round_up_to_half_the_shorter_side() {
        let rect = Rect::new(0.0, 0.0, 100.0, 40.0);
        let huge = Primitive::Rect {
            rect,
            radii: [500.0; 4],
        };
        let pill = Primitive::Rect {
            rect,
            radii: [20.0; 4],
        };
        assert_eq!(huge.path(), pill.path(), "a pill at most");
        let b = huge.path().bounding_box();
        assert!(
            (b.x0 - rect.x0).abs() < 1e-9 && (b.x1 - rect.x1).abs() < 1e-9,
            "{b:?}"
        );
        assert!(
            (b.y0 - rect.y0).abs() < 1e-9 && (b.y1 - rect.y1).abs() < 1e-9,
            "{b:?}"
        );
    }

    #[test]
    fn polygons_and_stars_stand_on_a_point_at_the_top() {
        let rect = Rect::new(0.0, 0.0, 100.0, 100.0);
        let hexagon = Primitive::polygon(rect).path();
        assert_eq!(hexagon.elements().len(), 7, "six corners, closed");
        let Some(PathEl::MoveTo(top)) = hexagon.elements().first().copied() else {
            panic!()
        };
        assert!((top.x - 50.0).abs() < 1e-9 && top.y.abs() < 1e-9);
        let star = Primitive::star(rect).path();
        assert_eq!(star.elements().len(), 11, "five points, five inner corners");
    }

    #[test]
    fn only_a_four_sided_box_is_taken_for_a_rectangle() {
        let mut tilted = BezPath::new();
        tilted.move_to((0.0, 0.0));
        tilted.line_to((10.0, 1.0));
        tilted.line_to((9.0, 11.0));
        tilted.line_to((-1.0, 10.0));
        tilted.close_path();
        assert_eq!(Primitive::infer(&tilted), None);
        let triangle = Primitive::Polygon {
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            sides: 3,
        }
        .path();
        assert_eq!(Primitive::infer(&triangle), None);
    }
}
