//! What a stroke covers, as a shape: for strokes no rasterizer or file
//! format draws by itself — ones drawn with a brush — and for turning any
//! stroke into a filled path.
//!
//! A brush is a nib: an ellipse, turned and flattened as a broad pen's is,
//! that can grow from one end of the path and shrink to the other. The
//! shape is everything the nib passes over. Along a smooth run of the path
//! its two edges are where the nib's own outline runs parallel to the path
//! — exactly, for a nib of one size — fitted with cubics as closely as
//! asked; the nib itself is set down at the ends and at every corner,
//! which are what joins and caps would be. The pieces overlap and all wind
//! the same way, so the whole fills non-zero.

use kurbo::{
    Cap, Ellipse, Join, ParamCurve, ParamCurveArclen, ParamCurveDeriv, PathSeg, StrokeOpts,
};

use crate::geom::{BezPath, Point, Shape, Vec2};
use crate::node::{Brush, LineCap, LineJoin, Stroke};

/// Corners reach at most this many half-widths out: what tiny-skia, SVG
/// and PDF are all told.
pub const MITER_LIMIT: f64 = 4.0;
/// The flattest a nib gets, so that a stroke along it still shows.
const MIN_ROUNDNESS: f64 = 0.02;
/// A turn sharper than this, in radians, is a corner.
const CORNER: f64 = 0.02;

/// What `stroke` covers of the plane, drawn along `path`, to within
/// `accuracy`; filled non-zero.
pub fn outline(path: &BezPath, stroke: &Stroke, accuracy: f64) -> BezPath {
    if let Some(brush) = stroke.brush {
        return brushed(path, stroke.width, &brush, accuracy);
    }
    let mut style = kurbo::Stroke::new(stroke.width)
        .with_caps(match stroke.cap {
            LineCap::Butt => Cap::Butt,
            LineCap::Round => Cap::Round,
            LineCap::Square => Cap::Square,
        })
        .with_join(match stroke.join {
            LineJoin::Miter => Join::Miter,
            LineJoin::Round => Join::Round,
            LineJoin::Bevel => Join::Bevel,
        })
        .with_miter_limit(MITER_LIMIT);
    if let Some(dash) = stroke.dash.filter(|d| d.length > 0.0 && d.gap > 0.0) {
        style = style.with_dashes(0.0, [dash.length, dash.gap]);
    }
    kurbo::stroke(
        path.elements().iter().copied(),
        &style,
        &StrokeOpts::default(),
        accuracy,
    )
}

/// How closely a brushed stroke `width` wide is worked out when it is only
/// to be looked at: finer than shows at the highest zoom's few pixels.
pub fn drawing_accuracy(width: f64) -> f64 {
    (width * 0.004).clamp(0.002, 0.05)
}

/// What a nib as wide as `width` passes over, moved along `path`.
pub fn brushed(path: &BezPath, width: f64, brush: &Brush, accuracy: f64) -> BezPath {
    let mut out = BezPath::new();
    if !(width.is_finite() && width > 0.0) {
        return out;
    }
    let mut segments: Vec<PathSeg> = Vec::new();
    for sub in path.subpaths() {
        segments.clear();
        let closed = sub
            .iter()
            .any(|el| matches!(el, crate::geom::PathEl::ClosePath));
        segments.extend(
            kurbo::segments(sub.iter().copied())
                .filter(|s| s.arclen(1e-3) > 1e-9 && s.eval(0.5).is_finite()),
        );
        line(&segments, closed, width, brush, accuracy, &mut out);
    }
    out
}

/// One subpath's stroke, added to `out`.
fn line(
    segments: &[PathSeg],
    closed: bool,
    width: f64,
    brush: &Brush,
    accuracy: f64,
    out: &mut BezPath,
) {
    let (Some(first), Some(last)) = (segments.first(), segments.last()) else {
        return;
    };
    let lengths: Vec<f64> = segments.iter().map(|s| s.arclen(1e-3)).collect();
    let total: f64 = lengths.iter().sum();
    let nib = Nib::new(width, brush);
    // Where each segment starts and ends, as a share of the whole.
    let mut spans = Vec::with_capacity(segments.len());
    let mut so_far = 0.0;
    for length in &lengths {
        spans.push((so_far / total, (so_far + length) / total));
        so_far += length;
    }

    let turns = |a: &PathSeg, b: &PathSeg| {
        let (from, to) = (tangent(a, 1.0), tangent(b, 0.0));
        from.cross(to).atan2(from.dot(to)).abs() > CORNER
    };
    let seamless = closed && !turns(last, first) && brush.start == 1.0 && brush.end == 1.0;
    if !seamless {
        nib.stamp(first.start(), 0.0, out);
        nib.stamp(last.end(), 1.0, out);
    }
    // The edge on one side goes straight out; the other comes back last.
    let mut back: Vec<[Point; 4]> = Vec::new();
    for (i, segment) in segments.iter().enumerate() {
        let starts = i == 0 || turns(&segments[i - 1], segment);
        if starts && i > 0 {
            nib.stamp(segment.start(), spans[i].0, out);
        }
        let mut edges = Edges {
            segment,
            span: spans[i],
            nib: &nib,
            accuracy,
            out,
            back: &mut back,
        };
        edges.trace(starts);
        let ends = i + 1 == segments.len() || turns(segment, &segments[i + 1]);
        if ends {
            let end = back[back.len() - 1][3];
            out.line_to(end);
            while let Some([p0, p1, p2, _]) = back.pop() {
                out.curve_to(p2, p1, p0);
            }
            out.close_path();
        }
    }
}

/// The nib: half its width along `along`, less across.
struct Nib {
    half: f64,
    roundness: f64,
    along: Vec2,
    start: f64,
    end: f64,
}

impl Nib {
    fn new(width: f64, brush: &Brush) -> Self {
        // Counter-clockwise on screen is the negative maths angle.
        let angle = if brush.angle.is_finite() {
            -brush.angle.to_radians()
        } else {
            0.0
        };
        let share = |v: f64| {
            if v.is_finite() {
                v.clamp(0.0, 1.0)
            } else {
                1.0
            }
        };
        Self {
            half: width / 2.0,
            roundness: share(brush.roundness).max(MIN_ROUNDNESS),
            along: Vec2::from_angle(angle),
            start: share(brush.start),
            end: share(brush.end),
        }
    }

    /// Half the nib's width at `at`, a share of the path's length: the
    /// full width in the middle, eased to each end's own.
    fn half_at(&self, at: f64) -> f64 {
        let end = if at < 0.5 { self.start } else { self.end };
        let ease = (at.clamp(0.0, 1.0) * std::f64::consts::PI).sin();
        self.half * (end + (1.0 - end) * ease)
    }

    /// From the nib's middle to where its edge runs along `heading`, on the
    /// left of it on screen.
    fn reach(&self, heading: Vec2, at: f64) -> Vec2 {
        let normal = Vec2::new(heading.y, -heading.x);
        let across = Vec2::new(-self.along.y, self.along.x);
        let a = self.half_at(at);
        let b = a * self.roundness;
        let (u, v) = (normal.dot(self.along) * a, normal.dot(across) * b);
        let h = u.hypot(v);
        if h <= 0.0 {
            return Vec2::ZERO;
        }
        self.along * (a * u / h) + across * (b * v / h)
    }

    /// The nib set down once, at `at`.
    fn stamp(&self, centre: Point, at: f64, out: &mut BezPath) {
        let a = self.half_at(at);
        if a <= 0.0 {
            return;
        }
        let ellipse = Ellipse::new(centre, (a, a * self.roundness), self.along.atan2());
        out.extend(ellipse.path_elements(a * 1e-3));
        out.close_path();
    }
}

/// The two edges of the stroke along one segment.
struct Edges<'a> {
    segment: &'a PathSeg,
    span: (f64, f64),
    nib: &'a Nib,
    accuracy: f64,
    out: &'a mut BezPath,
    back: &'a mut Vec<[Point; 4]>,
}

impl Edges<'_> {
    /// Add this segment's left edge to `out`, and its right to `back`.
    fn trace(&mut self, starts: bool) {
        if starts {
            let start = self.edge(0.0, 1.0);
            self.out.move_to(start);
        }
        // Halves first: an S looks straight from its ends and middle.
        for (from, to) in [(0.0, 0.5), (0.5, 1.0)] {
            self.fit(from, to, 0);
        }
    }

    fn fit(&mut self, from: f64, to: f64, depth: u32) {
        let sides = [1.0, -1.0].map(|side| self.cubic(from, to, side));
        let close = |side: usize, sign: f64| {
            let cubic = kurbo::CubicBez::new(
                sides[side][0],
                sides[side][1],
                sides[side][2],
                sides[side][3],
            );
            [0.25, 0.5, 0.75].iter().all(|&t| {
                let there = self.edge(from + (to - from) * t, sign);
                (cubic.eval(t) - there).hypot() <= self.accuracy
            })
        };
        if depth < 9 && !(close(0, 1.0) && close(1, -1.0)) {
            let middle = (from + to) / 2.0;
            self.fit(from, middle, depth + 1);
            self.fit(middle, to, depth + 1);
            return;
        }
        let [_, p1, p2, p3] = sides[0];
        self.out.curve_to(p1, p2, p3);
        self.back.push(sides[1]);
    }

    /// The cubic that leaves and arrives as the edge does.
    fn cubic(&self, from: f64, to: f64, side: f64) -> [Point; 4] {
        let third = (to - from) / 3.0;
        let (a, b) = (self.edge(from, side), self.edge(to, side));
        let leaving = self.slope(from, side, from, to);
        let arriving = self.slope(to, side, from, to);
        [a, a + leaving * third, b - arriving * third, b]
    }

    fn edge(&self, t: f64, side: f64) -> Point {
        let at = self.span.0 + (self.span.1 - self.span.0) * t;
        let heading = tangent(self.segment, t);
        self.segment.eval(t) + self.nib.reach(heading, at) * side
    }

    /// How fast the edge moves at `t`, looking only between `from` and `to`.
    fn slope(&self, t: f64, side: f64, from: f64, to: f64) -> Vec2 {
        const STEP: f64 = 1e-4;
        let step = STEP * (to - from);
        let (a, b) = ((t - step).max(from), (t + step).min(to));
        (self.edge(b, side) - self.edge(a, side)) / (b - a)
    }
}

/// Which way `segment` heads at `t`, one unit long. A handle on its own
/// anchor leaves no direction there, so it is taken from just beside.
fn tangent(segment: &PathSeg, t: f64) -> Vec2 {
    let slope = match segment {
        PathSeg::Line(line) => line.p1 - line.p0,
        PathSeg::Quad(quad) => quad.deriv().eval(t).to_vec2(),
        PathSeg::Cubic(cubic) => cubic.deriv().eval(t).to_vec2(),
    };
    let size = segment.end() - segment.start();
    if slope.hypot() > 1e-6 * size.hypot().max(1e-6) {
        return slope.normalize();
    }
    let (a, b) = ((t - 1e-3).max(0.0), (t + 1e-3).min(1.0));
    let beside = segment.eval(b) - segment.eval(a);
    if beside.hypot() > 0.0 {
        beside.normalize()
    } else {
        Vec2::new(1.0, 0.0)
    }
}
