//! The pencil: a hand-drawn line, smoothed into a few curves.
//!
//! The pointer's track is thinned first — Ramer–Douglas–Peucker keeps only
//! the points that stray more than a tolerance from a straight line between
//! the ones kept — and what is left is joined by Catmull–Rom curves, which
//! pass through every kept point and turn smoothly at each. The result is
//! an ordinary path of cubic beziers, edited point by point like any other.

use crate::geom::{BezPath, Point};

/// The path a pencil stroke along `points` makes, smoothed to within
/// `tolerance` (document units). `None` for a track too short to be a line.
pub fn smooth(points: &[Point], tolerance: f64) -> Option<BezPath> {
    let kept = simplify(points, tolerance.max(1e-6));
    if kept.len() < 2 || (kept[kept.len() - 1] - kept[0]).hypot() < 1e-9 && kept.len() == 2 {
        return None;
    }
    let mut path = BezPath::new();
    path.move_to(kept[0]);
    if kept.len() == 2 {
        path.line_to(kept[1]);
        return Some(path);
    }
    let at = |i: isize| kept[i.clamp(0, kept.len() as isize - 1) as usize];
    for i in 0..kept.len() as isize - 1 {
        let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
        let c1 = p1 + (p2 - p0) / 6.0;
        let c2 = p2 - (p3 - p1) / 6.0;
        path.curve_to(c1, c2, p2);
    }
    Some(path)
}

/// Ramer–Douglas–Peucker: the first and last points, and every point that
/// lies further than `tolerance` from the line through its kept neighbours.
fn simplify(points: &[Point], tolerance: f64) -> Vec<Point> {
    // Repeated points first: a pointer at rest reports the same spot.
    let mut track: Vec<Point> = Vec::with_capacity(points.len());
    for &p in points {
        if track.last() != Some(&p) {
            track.push(p);
        }
    }
    if track.len() < 3 {
        return track;
    }
    let mut keep = vec![false; track.len()];
    keep[0] = true;
    keep[track.len() - 1] = true;
    let mut stack = vec![(0, track.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        let (mut far, mut index) = (0.0, None);
        for i in a + 1..b {
            let d = distance_to_segment(track[i], track[a], track[b]);
            if d > far {
                far = d;
                index = Some(i);
            }
        }
        if let Some(i) = index
            && far > tolerance
        {
            keep[i] = true;
            stack.push((a, i));
            stack.push((i, b));
        }
    }
    track
        .into_iter()
        .zip(keep)
        .filter_map(|(p, k)| k.then_some(p))
        .collect()
}

fn distance_to_segment(p: Point, a: Point, b: Point) -> f64 {
    let ab = b - a;
    let length = ab.hypot2();
    if length == 0.0 {
        return (p - a).hypot();
    }
    let t = ((p - a).dot(ab) / length).clamp(0.0, 1.0);
    (p - (a + ab * t)).hypot()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{PathEl, Shape};

    #[test]
    fn a_wobbly_straight_stroke_becomes_a_straight_line() {
        let track: Vec<Point> = (0..=100)
            .map(|i| Point::new(i as f64, if i % 2 == 0 { 0.2 } else { -0.2 }))
            .collect();
        let path = smooth(&track, 1.0).unwrap();
        assert_eq!(path.elements().len(), 2, "two points: {path:?}");
        assert!(matches!(path.elements()[1], PathEl::LineTo(_)));
    }

    #[test]
    fn a_curve_keeps_its_shape_in_a_few_smooth_segments() {
        let track: Vec<Point> = (0..=180)
            .map(|deg| {
                let a = (deg as f64).to_radians();
                Point::new(100.0 * a.cos(), 100.0 * a.sin())
            })
            .collect();
        let path = smooth(&track, 1.0).unwrap();
        let curves = path.elements().len() - 1;
        assert!(
            (3..30).contains(&curves),
            "a handful of curves, not 180: {curves}"
        );
        // It still passes through the ends and stays near the arc.
        let b = path.bounding_box();
        assert!(
            (b.x0 + 100.0).abs() < 1.5 && (b.x1 - 100.0).abs() < 1.5,
            "{b:?}"
        );
        assert!((b.y1 - 100.0).abs() < 2.0, "{b:?}");
    }

    #[test]
    fn a_click_draws_nothing() {
        assert!(smooth(&[Point::new(5.0, 5.0)], 1.0).is_none());
        assert!(smooth(&[Point::new(5.0, 5.0), Point::new(5.0, 5.0)], 1.0).is_none());
    }
}
