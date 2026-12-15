//! DirectComposition's visual tree and how a target's picture is made
//! from it (#206). The COM side (the device, targets, visuals, clips) is
//! in `api`; this is the tree's data and the composition.
//!
//! A visual has an offset, a 2D transform, a clip, content (a swap chain
//! for composition) and children in z-order, bottom first. A point of a
//! visual's own space goes to its parent's as `transform(p) + offset`,
//! and its clip (a rectangle in its own space, applied before the
//! transform, as DirectComposition does; a clip object's may have round
//! corners, #380) holds for its content and its children. The transform
//! is a matrix or a transform object (#377), which is taken as it is at
//! each composition. Composing a target walks its root's tree into a
//! list of [`Layer`]s, each a picture placed and clipped in the target's
//! space, and [`compose`] draws them bottom first.
//!
//! Effects (#378): a visual's effect (an effect group, or a 3D transform
//! object) applies to its whole subtree. Its 3D transform, seen flat,
//! comes before the visual's 2D transform and offset; its opacity fades
//! the subtree composed on its own (a group layer, as DirectComposition's
//! off-screen surface for an effect), or each picture alone in MULTIPLY
//! opacity mode. A visual's composite mode (source over, destination
//! invert, min blend) says how its pictures go onto what is below;
//! INHERIT modes are the parent's. An [`Animation`] is a function of
//! time a property may be bound to ([`Bound`]).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// A 2D affine transform (D2D_MATRIX_3X2_F): x' = m11 x + m21 y + dx,
/// y' = m12 x + m22 y + dy, kept as [m11, m12, m21, m22, dx, dy].
pub type Matrix = [f32; 6];

pub const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `a` then `b`.
pub fn then(a: &Matrix, b: &Matrix) -> Matrix {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

pub fn apply(m: &Matrix, x: f32, y: f32) -> (f32, f32) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

pub fn invert(m: &Matrix) -> Option<Matrix> {
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-12 {
        return None;
    }
    let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
    Some([a, b, c, d, -(m[4] * a + m[5] * c), -(m[4] * b + m[5] * d)])
}

/// A 3D transform (D3DMATRIX): rows of four, a point a row vector on
/// the left, the offset in the last row.
pub type Matrix3D = [f32; 16];

pub const IDENTITY_3D: Matrix3D = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

/// `a` then `b`, in 3D.
pub fn then_3d(a: &Matrix3D, b: &Matrix3D) -> Matrix3D {
    let mut out = [0.0; 16];
    for row in 0..4 {
        for column in 0..4 {
            out[row * 4 + column] = (0..4).map(|k| a[row * 4 + k] * b[k * 4 + column]).sum();
        }
    }
    out
}

/// A 2D transform as a 3D one (z unchanged).
pub fn to_3d(m: &Matrix) -> Matrix3D {
    [m[0], m[1], 0.0, 0.0, m[2], m[3], 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, m[4], m[5], 0.0, 1.0]
}

/// A 3D transform seen from the front with no perspective: what it does
/// to the plane z = 0, x and y kept.
pub fn flatten(m: &Matrix3D) -> Matrix {
    [m[0], m[1], m[4], m[5], m[12], m[13]]
}

/// A DirectComposition transform object (#377): what
/// IDCompositionDevice's Create*Transform* make. Each 2D one is a
/// [`Matrix`] once its properties are known, a 3D one a [`Matrix3D`];
/// angles are in degrees, clockwise on the screen (y down). Groups hold
/// other transform objects, applied first to last.
#[derive(Clone, Debug, PartialEq)]
pub enum Transform {
    /// Offset x, y.
    Translate([f32; 2]),
    /// Scale x, y, centre x, y.
    Scale([f32; 4]),
    /// Angle, centre x, y.
    Rotate([f32; 3]),
    /// Angle x, angle y, centre x, y.
    Skew([f32; 4]),
    Matrix(Matrix),
    Group(Vec<u32>),
    /// Offset x, y, z.
    Translate3D([f32; 3]),
    /// Scale x, y, z, centre x, y, z.
    Scale3D([f32; 6]),
    /// Angle, axis x, y, z, centre x, y, z.
    Rotate3D([f32; 7]),
    Matrix3D(Matrix3D),
    Group3D(Vec<u32>),
}

impl Transform {
    /// What Create*Transform* makes: one that changes nothing (scale 1,
    /// the rotation axis z).
    pub fn translate() -> Self {
        Transform::Translate([0.0; 2])
    }
    pub fn scale() -> Self {
        Transform::Scale([1.0, 1.0, 0.0, 0.0])
    }
    pub fn rotate() -> Self {
        Transform::Rotate([0.0; 3])
    }
    pub fn skew() -> Self {
        Transform::Skew([0.0; 4])
    }
    pub fn matrix() -> Self {
        Transform::Matrix(IDENTITY)
    }
    pub fn translate_3d() -> Self {
        Transform::Translate3D([0.0; 3])
    }
    pub fn scale_3d() -> Self {
        Transform::Scale3D([1.0, 1.0, 1.0, 0.0, 0.0, 0.0])
    }
    pub fn rotate_3d() -> Self {
        Transform::Rotate3D([0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0])
    }
    pub fn matrix_3d() -> Self {
        Transform::Matrix3D(IDENTITY_3D)
    }

    /// Whether it is a 2D one (IDCompositionTransform): what a visual's
    /// SetTransform and a 2D group take.
    pub fn is_2d(&self) -> bool {
        matches!(self, Self::Translate(_) | Self::Scale(_) | Self::Rotate(_) | Self::Skew(_) | Self::Matrix(_) | Self::Group(_))
    }

    /// Its properties, in the order of its setters (a matrix's elements
    /// row by row).
    pub fn properties(&mut self) -> &mut [f32] {
        match self {
            Self::Translate(p) => p,
            Self::Scale(p) | Self::Skew(p) => p,
            Self::Rotate(p) => p,
            Self::Matrix(m) => m,
            Self::Translate3D(p) => p,
            Self::Scale3D(p) => p,
            Self::Rotate3D(p) => p,
            Self::Matrix3D(m) => m,
            Self::Group(_) | Self::Group3D(_) => &mut [],
        }
    }

    /// The transform objects a group holds.
    pub fn members(&self) -> &[u32] {
        match self {
            Self::Group(m) | Self::Group3D(m) => m,
            _ => &[],
        }
    }

    /// It as a 3D transform; `lookup` finds a group's members (one
    /// missing, or a group nested too deep, counts as none).
    pub fn matrix_3d_of(&self, lookup: &dyn Fn(u32) -> Option<Transform>) -> Matrix3D {
        self.resolve(lookup, 0)
    }

    /// It as a 2D transform (a 3D one flattened, [`flatten`]).
    pub fn matrix_of(&self, lookup: &dyn Fn(u32) -> Option<Transform>) -> Matrix {
        flatten(&self.resolve(lookup, 0))
    }

    fn resolve(&self, lookup: &dyn Fn(u32) -> Option<Transform>, depth: usize) -> Matrix3D {
        let about = |m: Matrix3D, c: [f32; 3]| {
            let to = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -c[0], -c[1], -c[2], 1.0];
            let back = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, c[0], c[1], c[2], 1.0];
            then_3d(&then_3d(&to, &m), &back)
        };
        let scale = |s: [f32; 3]| [s[0], 0.0, 0.0, 0.0, 0.0, s[1], 0.0, 0.0, 0.0, 0.0, s[2], 0.0, 0.0, 0.0, 0.0, 1.0];
        match self {
            Self::Translate([x, y]) => to_3d(&[1.0, 0.0, 0.0, 1.0, *x, *y]),
            Self::Translate3D([x, y, z]) => {
                let mut m = IDENTITY_3D;
                m[12..15].copy_from_slice(&[*x, *y, *z]);
                m
            }
            Self::Scale([sx, sy, cx, cy]) => about(scale([*sx, *sy, 1.0]), [*cx, *cy, 0.0]),
            Self::Scale3D([sx, sy, sz, cx, cy, cz]) => about(scale([*sx, *sy, *sz]), [*cx, *cy, *cz]),
            Self::Rotate([angle, cx, cy]) => about(rotation(*angle, [0.0, 0.0, 1.0]), [*cx, *cy, 0.0]),
            Self::Rotate3D([angle, ax, ay, az, cx, cy, cz]) => about(rotation(*angle, [*ax, *ay, *az]), [*cx, *cy, *cz]),
            Self::Skew([ax, ay, cx, cy]) => {
                let (tx, ty) = (ax.to_radians().tan(), ay.to_radians().tan());
                about(to_3d(&[1.0, ty, tx, 1.0, 0.0, 0.0]), [*cx, *cy, 0.0])
            }
            Self::Matrix(m) => to_3d(m),
            Self::Matrix3D(m) => *m,
            Self::Group(members) | Self::Group3D(members) => {
                if depth > 16 {
                    return IDENTITY_3D;
                }
                members
                    .iter()
                    .filter_map(|&t| lookup(t))
                    .fold(IDENTITY_3D, |m, t| then_3d(&m, &t.resolve(lookup, depth + 1)))
            }
        }
    }
}

/// A rotation by `angle` degrees about `axis` through the origin,
/// clockwise on the screen about z (as D2D's), the identity about no
/// axis.
fn rotation(angle: f32, axis: [f32; 3]) -> Matrix3D {
    let length = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
    if length == 0.0 || !length.is_finite() {
        return IDENTITY_3D;
    }
    let [x, y, z] = axis.map(|v| v / length);
    let (s, c) = angle.to_radians().sin_cos();
    let t = 1.0 - c;
    // Rodrigues' rotation for column vectors, transposed for rows.
    let col = [
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c],
    ];
    let mut m = IDENTITY_3D;
    for row in 0..3 {
        for column in 0..3 {
            m[row * 4 + column] = col[column][row];
        }
    }
    m
}

/// A rectangle (left, top, right, bottom).
pub type Bounds = [f32; 4];

/// The bounds of `r` after `m`.
pub fn transform_bounds(m: &Matrix, r: &Bounds) -> Bounds {
    let corners = [apply(m, r[0], r[1]), apply(m, r[2], r[1]), apply(m, r[0], r[3]), apply(m, r[2], r[3])];
    let mut out = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for (x, y) in corners {
        out[0] = out[0].min(x);
        out[1] = out[1].min(y);
        out[2] = out[2].max(x);
        out[3] = out[3].max(y);
    }
    out
}

fn intersect(a: &Bounds, b: &Bounds) -> Bounds {
    [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])]
}

/// An IDCompositionRectangleClip (#380): a rectangle and the radii of
/// its corners, [`RADII`] in order. A corner with either radius 0 is
/// square; one with both is a quarter of an ellipse.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RectClip {
    pub rect: Bounds,
    pub radii: [f32; 8],
}

/// The radii of a [`RectClip`], in the order of its setters: each
/// corner's x then y.
pub const RADII: [&str; 8] =
    ["TopLeftX", "TopLeftY", "TopRightX", "TopRightY", "BottomLeftX", "BottomLeftY", "BottomRightX", "BottomRightY"];

impl Default for RectClip {
    /// What CreateRectangleClip makes: no edge, square corners.
    fn default() -> Self {
        Self { rect: [f32::MIN, f32::MIN, f32::MAX, f32::MAX], radii: [0.0; 8] }
    }
}

impl RectClip {
    pub fn rect(rect: Bounds) -> Self {
        Self { rect, ..Self::default() }
    }

    /// Whether a corner is round.
    pub fn rounded(&self) -> bool {
        self.radii.chunks_exact(2).any(|r| r[0] > 0.0 && r[1] > 0.0)
    }

    /// The radii, each negative one as 0, all scaled down together where
    /// two corners on a side would overlap (as CSS and Direct2D's rounded
    /// rectangles do).
    pub fn radii(&self) -> [f32; 8] {
        let r = self.radii.map(|v| if v > 0.0 { v } else { 0.0 });
        let (w, h) = (self.rect[2] - self.rect[0], self.rect[3] - self.rect[1]);
        let mut f = 1.0f32;
        for (side, a, b) in [(w, r[0], r[2]), (w, r[4], r[6]), (h, r[1], r[5]), (h, r[3], r[7])] {
            if a + b > side && a + b > 0.0 {
                f = f.min(side.max(0.0) / (a + b));
            }
        }
        r.map(|v| v * f)
    }

    /// Whether the point (`x`, `y`) of the clip's space is inside: in
    /// the rectangle (left and top edges in, right and bottom out, as a
    /// pixel centre is taken) and not outside a round corner's ellipse.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        let [l, t, r, b] = self.rect;
        if !(x >= l && x < r && y >= t && y < b) {
            return false;
        }
        let radii = self.radii();
        // Each corner: its radii and the centre of its ellipse.
        let corners = [
            (radii[0], radii[1], l + radii[0], t + radii[1], x < l + radii[0] && y < t + radii[1]),
            (radii[2], radii[3], r - radii[2], t + radii[3], x > r - radii[2] && y < t + radii[3]),
            (radii[4], radii[5], l + radii[4], b - radii[5], x < l + radii[4] && y > b - radii[5]),
            (radii[6], radii[7], r - radii[6], b - radii[7], x > r - radii[6] && y > b - radii[7]),
        ];
        corners.iter().all(|&(rx, ry, cx, cy, within)| {
            if !within || rx <= 0.0 || ry <= 0.0 {
                return true;
            }
            let (dx, dy) = ((x - cx) / rx, (y - cy) / ry);
            dx * dx + dy * dy <= 1.0
        })
    }
}

/// A visual's clip.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Clip {
    #[default]
    None,
    /// SetClip(const D2D_RECT_F&).
    Rect(Bounds),
    /// SetClip(IDCompositionClip*): a rectangle clip object.
    Object(u32),
}

/// DCOMPOSITION_COMPOSITE_MODE and DCOMPOSITION_OPACITY_MODE's
/// INHERIT: the parent's (the root's parent's: source over, a layer).
pub const INHERIT: u32 = 0xFFFF_FFFF;
/// DCOMPOSITION_COMPOSITE_MODE_SOURCE_OVER: premultiplied alpha over.
pub const SOURCE_OVER: u32 = 0;
/// ..._DESTINATION_INVERT: the source inverts what is below it.
pub const DESTINATION_INVERT: u32 = 1;
/// ..._MIN_BLEND: each colour channel the smaller of the two.
pub const MIN_BLEND: u32 = 2;
/// DCOMPOSITION_OPACITY_MODE_LAYER: the subtree is composed on its own
/// at full opacity, then blended onto what is below with the opacity.
pub const OPACITY_LAYER: u32 = 0;
/// DCOMPOSITION_OPACITY_MODE_MULTIPLY: each picture in the subtree
/// takes the opacity on its own.
pub const OPACITY_MULTIPLY: u32 = 1;

/// An IDCompositionEffectGroup (#378): an opacity and a 3D transform
/// object (0: none) for a visual's subtree.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectGroup {
    pub opacity: f32,
    pub transform: u32,
}

impl Default for EffectGroup {
    fn default() -> Self {
        Self { opacity: 1.0, transform: 0 }
    }
}

/// A visual's effect as it is when composed: an effect group's opacity
/// (0 to 1) and 3D transform, or a 3D transform object alone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Effect {
    pub opacity: f32,
    pub transform: Option<Matrix3D>,
}

/// A segment of an animation function (#378), from its begin offset on
/// (t: seconds since then).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Segment {
    /// constant + linear t + quadratic t^2 + cubic t^3.
    Cubic([f32; 4]),
    /// bias + amplitude sin(2 pi frequency t + phase degrees).
    Sinusoidal([f32; 4]),
    /// The function's last `duration` seconds before this segment, over
    /// and over.
    Repeat(f64),
}

/// Why an animation refused a segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnimationError {
    /// Not after the last one, negative, or a repeat or end first.
    Order,
    /// After End (until Reset).
    Ended,
}

/// An IDCompositionAnimation's function (#378): segments in order of
/// their begin offsets (seconds from the function's start), an end
/// with the value held after it, and the absolute start that
/// SetAbsoluteBeginTime gave (seconds on the composition clock).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Animation {
    pub begin: Option<f64>,
    pub segments: Vec<(f64, Segment)>,
    pub end: Option<(f64, f32)>,
}

impl Animation {
    /// AddCubic, AddSinusoidal, AddRepeat: each after the one before,
    /// a repeat never first.
    pub fn add(&mut self, offset: f64, segment: Segment) -> Result<(), AnimationError> {
        if self.end.is_some() {
            return Err(AnimationError::Ended);
        }
        let after = self.segments.last().is_none_or(|(last, _)| offset > *last);
        let first_repeat = self.segments.is_empty() && matches!(segment, Segment::Repeat(_));
        if !offset.is_finite() || offset < 0.0 || !after || first_repeat {
            return Err(AnimationError::Order);
        }
        self.segments.push((offset, segment));
        Ok(())
    }

    /// End(offset, value): after a segment, later than its start.
    pub fn end(&mut self, offset: f64, value: f32) -> Result<(), AnimationError> {
        if self.end.is_some() {
            return Err(AnimationError::Ended);
        }
        match self.segments.last() {
            Some((last, _)) if offset > *last && offset.is_finite() => {
                self.end = Some((offset, value));
                Ok(())
            }
            _ => Err(AnimationError::Order),
        }
    }

    /// Reset: no segments (the absolute begin time stays).
    pub fn reset(&mut self) {
        self.segments.clear();
        self.end = None;
    }

    /// The function's value `t` seconds after its start: before its
    /// first segment begins, that segment's first value; from its end
    /// on, the end value. None: it has no segment.
    pub fn value_at(&self, t: f64) -> Option<f32> {
        let t = if t.is_finite() { t.max(0.0) } else { 0.0 };
        if let Some((end, value)) = self.end {
            if t >= end {
                return Some(value);
            }
        }
        self.value_in(t, self.segments.len(), 0)
    }

    /// The value at `t` of the function made of the first `upto`
    /// segments.
    fn value_in(&self, t: f64, upto: usize, depth: usize) -> Option<f32> {
        let segments = &self.segments[..upto.min(self.segments.len())];
        let first = segments.first()?;
        let (index, t) = match segments.iter().rposition(|(offset, _)| *offset <= t) {
            Some(i) => (i, t),
            None => (0, first.0),
        };
        let (offset, segment) = segments[index];
        let local = t - offset;
        Some(match segment {
            Segment::Cubic([d, c, b, a]) => {
                let (a, b, c, d) = (f64::from(a), f64::from(b), f64::from(c), f64::from(d));
                (((a * local + b) * local + c) * local + d) as f32
            }
            Segment::Sinusoidal([bias, amplitude, frequency, phase]) => {
                let angle = local * f64::from(frequency) * 2.0 * core::f64::consts::PI + f64::from(phase).to_radians();
                (f64::from(bias) + f64::from(amplitude) * angle.sin()) as f32
            }
            Segment::Repeat(duration) => {
                // A repeat in a repeat ends somewhere.
                if depth > 16 {
                    return None;
                }
                let back = if duration > 0.0 && duration.is_finite() { offset - duration + local % duration } else { offset };
                // Just before the repeat began: the segments before it.
                let back = if back >= offset { offset - f64::EPSILON.max(offset * f64::EPSILON) } else { back };
                return self.value_in(back.max(0.0), index, depth + 1);
            }
        })
    }
}

/// An animation bound to a property (#378): a copy of the function as
/// it was when bound (changing the animation object afterwards does not
/// change the property), and when it started: the Commit after the
/// binding, unless the function has an absolute begin time.
#[derive(Clone, Debug, PartialEq)]
pub struct Bound {
    pub animation: Animation,
    pub start: Option<f64>,
}

impl Bound {
    pub fn new(animation: Animation) -> Self {
        Self { animation, start: None }
    }

    /// The property's value at `now` (seconds on the composition clock);
    /// not started yet: the function's first value.
    pub fn value(&self, now: f64) -> Option<f32> {
        let begin = self.animation.begin.or(self.start);
        self.animation.value_at(begin.map_or(0.0, |b| now - b))
    }
}

/// An IDCompositionVisual.
#[derive(Clone, Debug, PartialEq)]
pub struct Visual {
    pub offset: (f32, f32),
    pub transform: Matrix,
    /// SetTransform(IDCompositionTransform*) (#377): the object, which
    /// takes the place of `transform` at composition, as its properties
    /// are then (0: none).
    pub transform_object: u32,
    pub clip: Clip,
    /// A swap chain (or 0).
    pub content: u32,
    /// Children, bottom first.
    pub children: Vec<u32>,
    /// SetEffect (#378): an effect group or a transform object (0: none).
    pub effect: u32,
    /// SetCompositeMode: a DCOMPOSITION_COMPOSITE_MODE.
    pub composite: u32,
    /// SetOpacityMode: a DCOMPOSITION_OPACITY_MODE.
    pub opacity_mode: u32,
}

impl Default for Visual {
    fn default() -> Self {
        Self {
            offset: (0.0, 0.0),
            transform: IDENTITY,
            transform_object: 0,
            clip: Clip::None,
            content: 0,
            children: Vec::new(),
            effect: 0,
            composite: INHERIT,
            opacity_mode: INHERIT,
        }
    }
}

impl Visual {
    /// Its space into its parent's.
    pub fn to_parent(&self) -> Matrix {
        let mut m = self.transform;
        m[4] += self.offset.0;
        m[5] += self.offset.1;
        m
    }

    /// AddVisual(visual, insertAbove, referenceVisual): with no reference,
    /// on top of the others (insertAbove FALSE) or below them all (TRUE);
    /// else just above or below the reference.
    pub fn add(&mut self, child: u32, above: bool, reference: u32) {
        self.children.retain(|&c| c != child);
        let at = self.children.iter().position(|&c| c == reference);
        let index = match (at, above) {
            (None, false) => self.children.len(),
            (None, true) => 0,
            (Some(i), true) => i + 1,
            (Some(i), false) => i,
        };
        self.children.insert(index, child);
    }
}

/// A side of a surface's tiles.
pub const TILE: u32 = 256;

/// A rectangle of whole pixels (left, top, right, bottom), as a RECT.
pub type Rect = [u32; 4];

/// The pixels of an IDCompositionSurface or IDCompositionVirtualSurface
/// (#235): ARGB words, kept in [`TILE`]-sized tiles so that a virtual
/// surface may be as large as DirectComposition allows (Firefox makes
/// them 1M x 1M and draws near the middle) while only what was drawn
/// takes memory. A pixel never drawn (or trimmed away) is transparent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    tiles: std::collections::BTreeMap<(u32, u32), Vec<u32>>,
}

impl Pixels {
    pub fn new(width: u32, height: u32) -> Self {
        Self { width, height, tiles: Default::default() }
    }

    /// The tiles that hold pixels.
    pub fn tile_count(&self) -> usize {
        self.tiles.len()
    }

    /// `r` cut to the surface.
    fn clamp(&self, r: &Rect) -> Rect {
        [r[0].min(self.width), r[1].min(self.height), r[2].min(self.width), r[3].min(self.height)]
    }

    /// Put `src` (a `r`-sized picture, rows top first) at `r`; what is
    /// outside the surface is dropped.
    pub fn write(&mut self, r: &Rect, src: &[u32]) {
        let stride = r[2].saturating_sub(r[0]) as usize;
        let c = self.clamp(r);
        for y in c[1]..c[3] {
            let mut x = c[0];
            while x < c[2] {
                let (tx, ty) = (x / TILE, y / TILE);
                let end = ((tx + 1) * TILE).min(c[2]);
                let tile = self.tiles.entry((tx, ty)).or_insert_with(|| vec![0; (TILE * TILE) as usize]);
                let row = ((y % TILE) * TILE) as usize;
                let from = (y - r[1]) as usize * stride + (x - r[0]) as usize;
                let n = (end - x) as usize;
                if let Some(s) = src.get(from..from + n) {
                    tile[row + (x % TILE) as usize..row + (x % TILE) as usize + n].copy_from_slice(s);
                }
                x = end;
            }
        }
    }

    /// The pixels in `r` (transparent where nothing is), rows top first.
    pub fn read(&self, r: &Rect) -> Vec<u32> {
        let (w, h) = (r[2].saturating_sub(r[0]), r[3].saturating_sub(r[1]));
        let mut out = vec![0u32; w as usize * h as usize];
        let c = self.clamp(r);
        for y in c[1]..c[3] {
            let mut x = c[0];
            while x < c[2] {
                let (tx, ty) = (x / TILE, y / TILE);
                let end = ((tx + 1) * TILE).min(c[2]);
                if let Some(tile) = self.tiles.get(&(tx, ty)) {
                    let row = ((y % TILE) * TILE + x % TILE) as usize;
                    let to = (y - r[1]) as usize * w as usize + (x - r[0]) as usize;
                    let n = (end - x) as usize;
                    out[to..to + n].copy_from_slice(&tile[row..row + n]);
                }
                x = end;
            }
        }
        out
    }

    /// Keep only the pixels for which `keep(x, y)` holds; tiles left
    /// with nothing go.
    fn retain(&mut self, keep: impl Fn(u32, u32) -> bool) {
        self.tiles.retain(|&(tx, ty), tile| {
            let mut any = false;
            for (i, p) in tile.iter_mut().enumerate() {
                let (x, y) = (tx * TILE + i as u32 % TILE, ty * TILE + i as u32 / TILE);
                if !keep(x, y) {
                    *p = 0;
                } else if *p != 0 {
                    any = true;
                }
            }
            any
        });
    }

    /// IDCompositionVirtualSurface::Resize: pixels beyond the new size
    /// are discarded; those within it stay.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.width = width;
        self.height = height;
        self.retain(|x, y| x < width && y < height);
    }

    /// IDCompositionVirtualSurface::Trim: only the pixels inside one of
    /// `rects` stay (none: all go).
    pub fn trim(&mut self, rects: &[Rect]) {
        self.retain(|x, y| rects.iter().any(|r| x >= r[0] && x < r[2] && y >= r[1] && y < r[3]));
    }

    /// IDCompositionSurface::Scroll: the pixels of `scroll` (within
    /// `clip`) move by (dx, dy); what they leave keeps its pixels, what
    /// they land on outside `clip` does not change.
    pub fn scroll(&mut self, scroll: &Rect, clip: &Rect, dx: i32, dy: i32) {
        let src = self.read(scroll);
        let (w, h) = (scroll[2].saturating_sub(scroll[0]) as i64, scroll[3].saturating_sub(scroll[1]) as i64);
        let c = self.clamp(clip);
        for y in 0..h {
            for x in 0..w {
                let (tx, ty) = (scroll[0] as i64 + x + dx as i64, scroll[1] as i64 + y + dy as i64);
                if tx < c[0] as i64 || ty < c[1] as i64 || tx >= c[2] as i64 || ty >= c[3] as i64 {
                    continue;
                }
                let p = src[(y * w + x) as usize];
                self.write(&[tx as u32, ty as u32, tx as u32 + 1, ty as u32 + 1], &[p]);
            }
        }
    }

    /// The tiles as pictures: (left, top, width, height, pixels), each
    /// cut to the surface.
    pub fn pieces(&self) -> Vec<(u32, u32, u32, u32, Vec<u32>)> {
        let mut out = Vec::new();
        for (&(tx, ty), tile) in &self.tiles {
            let (x, y) = (tx * TILE, ty * TILE);
            let (w, h) = (TILE.min(self.width.saturating_sub(x)), TILE.min(self.height.saturating_sub(y)));
            if w == 0 || h == 0 {
                continue;
            }
            let pixels = if w == TILE {
                tile[..(TILE * h) as usize].to_vec()
            } else {
                tile.chunks_exact(TILE as usize).take(h as usize).flat_map(|row| row[..w as usize].iter().copied()).collect()
            };
            out.push((x, y, w, h, pixels));
        }
        out
    }
}

/// A visual's content: pictures in its own space, (left, top, width,
/// height, pixels, blend) each. A swap chain is one at (0, 0); a surface
/// is one per tile it holds.
pub type Content = Vec<(u32, u32, u32, u32, Vec<u32>, bool)>;

/// A picture placed in the target: its pixels (ARGB, premultiplied when
/// `blend`), the transform from its space to the target's, and the clip
/// in the target's space.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
    pub to_target: Matrix,
    pub clip: Bounds,
    /// Blend over what is below (premultiplied alpha); else copy.
    pub blend: bool,
    /// The clips with round corners that hold for it (#380), each with
    /// the transform from the target's space to the clip's: a pixel
    /// shows only where its centre is inside every one. `clip` is their
    /// bounds already.
    pub rounded: Vec<(Matrix, RectClip)>,
    /// The opacity it is drawn with, 0 to 1 (#378).
    pub opacity: f32,
    /// How it goes onto what is below: a DCOMPOSITION_COMPOSITE_MODE.
    pub mode: u32,
    /// A visual's subtree with an effect (#378): these layers composed
    /// on their own into a picture of the target's size, which is then
    /// this layer's (`pixels` is unused, `to_target` the identity).
    pub group: Vec<Layer>,
}

impl Layer {
    /// A picture drawn as is: opaque or source over, fully opaque.
    pub fn picture(width: u32, height: u32, pixels: Vec<u32>, to_target: Matrix, clip: Bounds, blend: bool) -> Self {
        Self { width, height, pixels, to_target, clip, blend, rounded: Vec::new(), opacity: 1.0, mode: SOURCE_OVER, group: Vec::new() }
    }

    /// Whether the target's point (`x`, `y`) is inside its round clips.
    fn inside_rounded(&self, x: f32, y: f32) -> bool {
        self.rounded.iter().all(|(back, clip)| {
            let (cx, cy) = apply(back, x, y);
            clip.contains(cx, cy)
        })
    }

    /// Its pixel `src` drawn onto `dst`.
    fn put(&self, src: u32, dst: u32) -> u32 {
        let src = if self.blend { src } else { src | 0xFF00_0000 };
        let src = if self.opacity < 1.0 { fade(src, self.opacity) } else { src };
        match self.mode {
            DESTINATION_INVERT => invert_under(src, dst),
            MIN_BLEND => darkest(src, dst),
            _ if !self.blend && self.opacity >= 1.0 => src,
            _ => over(src, dst),
        }
    }
}

/// The layers of `visual`'s tree, bottom first. `visual(va)` looks a
/// visual up, `clip_of(va)` a clip object, `content(va)` a swap chain's
/// or a surface's pictures, `effect_of(va)` an effect object as it is
/// now (#378).
pub fn layers(
    root: u32,
    visual: &dyn Fn(u32) -> Option<Visual>,
    clip_of: &dyn Fn(u32) -> Option<RectClip>,
    content: &dyn Fn(u32) -> Option<Content>,
    effect_of: &dyn Fn(u32) -> Option<Effect>,
) -> Vec<Layer> {
    let mut out = Vec::new();
    let everything = [f32::MIN, f32::MIN, f32::MAX, f32::MAX];
    let lookup = Lookup { visual, clip_of, content, effect_of };
    let from_parent = Inherited { composite: SOURCE_OVER, opacity_mode: OPACITY_LAYER, opacity: 1.0 };
    walk(root, &IDENTITY, &everything, &[], from_parent, &lookup, &mut out, 0);
    out
}

struct Lookup<'a> {
    visual: &'a dyn Fn(u32) -> Option<Visual>,
    clip_of: &'a dyn Fn(u32) -> Option<RectClip>,
    content: &'a dyn Fn(u32) -> Option<Content>,
    effect_of: &'a dyn Fn(u32) -> Option<Effect>,
}

/// What a visual takes from its parent: the composite and opacity modes
/// (for its INHERIT ones), and the opacity its pictures are drawn with
/// (the multiplied opacities of the ancestors in MULTIPLY mode).
#[derive(Clone, Copy)]
struct Inherited {
    composite: u32,
    opacity_mode: u32,
    opacity: f32,
}

#[allow(clippy::too_many_arguments)]
fn walk(
    va: u32,
    parent: &Matrix,
    parent_clip: &Bounds,
    parent_rounded: &[(Matrix, RectClip)],
    from_parent: Inherited,
    lookup: &Lookup,
    out: &mut Vec<Layer>,
    depth: usize,
) {
    let Some(v) = (lookup.visual)(va) else { return };
    if depth > 64 {
        return;
    }
    let effect = if v.effect != 0 { (lookup.effect_of)(v.effect) } else { None };
    // An effect's 3D transform is in the visual's own space (its
    // bitmap's), before its 2D transform and offset; seen flat (#378).
    let own = match effect.and_then(|e| e.transform) {
        Some(t) => then(&flatten(&t), &v.to_parent()),
        None => v.to_parent(),
    };
    let m = then(&own, parent);
    let own_clip = match v.clip {
        Clip::None => None,
        Clip::Rect(r) => Some(RectClip::rect(r)),
        Clip::Object(o) => (lookup.clip_of)(o),
    };
    let clip = match &own_clip {
        Some(c) => intersect(parent_clip, &transform_bounds(&m, &c.rect)),
        None => *parent_clip,
    };
    if clip[0] >= clip[2] || clip[1] >= clip[3] {
        return;
    }
    let mut rounded = parent_rounded.to_vec();
    if let Some(c) = own_clip.filter(RectClip::rounded) {
        match invert(&m) {
            Some(back) => rounded.push((back, c)),
            None => return,
        }
    }
    let composite = if v.composite == INHERIT { from_parent.composite } else { v.composite };
    let opacity_mode = if v.opacity_mode == INHERIT { from_parent.opacity_mode } else { v.opacity_mode };
    let opacity = effect.map_or(1.0, |e| e.opacity.clamp(0.0, 1.0));
    if opacity <= 0.0 || from_parent.opacity <= 0.0 {
        // Faded out: nothing shows, but there is a picture (of nothing
        // here) to show, not none.
        out.push(Layer::picture(0, 0, Vec::new(), IDENTITY, clip, true));
        return;
    }
    // An effect in layer mode composes the subtree on its own (what
    // DirectComposition's off-screen surface for an effect is), at full
    // opacity, and blends that with the opacity and composite mode.
    let grouped = effect.is_some() && opacity_mode != OPACITY_MULTIPLY;
    let inside = if grouped {
        Inherited { composite: SOURCE_OVER, opacity_mode, opacity: 1.0 }
    } else {
        Inherited { composite, opacity_mode, opacity: from_parent.opacity * opacity }
    };
    let mut group = Vec::new();
    let into = if grouped { &mut group } else { &mut *out };
    if v.content != 0 {
        for (x, y, width, height, pixels, blend) in (lookup.content)(v.content).unwrap_or_default() {
            let to_target = then(&[1.0, 0.0, 0.0, 1.0, x as f32, y as f32], &m);
            let mut layer = Layer::picture(width, height, pixels, to_target, clip, blend);
            layer.rounded = rounded.clone();
            layer.opacity = inside.opacity;
            layer.mode = inside.composite;
            into.push(layer);
        }
    }
    for child in &v.children {
        walk(*child, &m, &clip, &rounded, inside, lookup, into, depth + 1);
    }
    if grouped && !group.is_empty() {
        let mut layer = Layer::picture(0, 0, Vec::new(), IDENTITY, clip, true);
        layer.opacity = from_parent.opacity * opacity;
        layer.mode = composite;
        layer.group = group;
        out.push(layer);
    }
}

/// Premultiplied `src` over `dst`.
fn over(src: u32, dst: u32) -> u32 {
    let a = src >> 24;
    if a == 255 {
        return src;
    }
    if a == 0 {
        return dst;
    }
    let inv = 255 - a;
    let mix = |shift: u32| {
        let s = (src >> shift) & 0xFF;
        let d = (dst >> shift) & 0xFF;
        ((s + (d * inv + 127) / 255).min(255)) << shift
    };
    mix(24) | mix(16) | mix(8) | mix(0)
}

/// Premultiplied `src` with each channel times `opacity`.
fn fade(src: u32, opacity: f32) -> u32 {
    let k = (opacity.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    let scale = |shift: u32| ((((src >> shift) & 0xFF) * k + 127) / 255) << shift;
    scale(24) | scale(16) | scale(8) | scale(0)
}

/// DESTINATION_INVERT: each colour channel s (1 - d) + d (1 - sa), so
/// opaque white inverts what is below and transparent leaves it; the
/// alpha as source over.
fn invert_under(src: u32, dst: u32) -> u32 {
    let inv = 255 - (src >> 24);
    let mix = |shift: u32| {
        let s = (src >> shift) & 0xFF;
        let d = (dst >> shift) & 0xFF;
        (((s * (255 - d) + d * inv + 127) / 255).min(255)) << shift
    };
    (over(src, dst) & 0xFF00_0000) | mix(16) | mix(8) | mix(0)
}

/// MIN_BLEND: each colour channel the smaller of the source over what
/// is below and what is below (a transparent source changes nothing);
/// the alpha as source over.
fn darkest(src: u32, dst: u32) -> u32 {
    let blended = over(src, dst);
    let pick = |shift: u32| ((blended >> shift) & 0xFF).min((dst >> shift) & 0xFF) << shift;
    (blended & 0xFF00_0000) | pick(16) | pick(8) | pick(0)
}

/// Draw `layers` bottom first into a `width` x `height` picture (ARGB,
/// transparent black where nothing is). Each target pixel takes the
/// layer pixel under its centre (nearest).
/// Nothing for a window larger than a surface may be (its client size
/// is the window's, any i32, #351).
pub fn compose(width: u32, height: u32, layers: &[Layer]) -> Vec<u32> {
    if !crate::win32::gfx::surface_fits(width.min(i32::MAX as u32) as i32, height.min(i32::MAX as u32) as i32) {
        return Vec::new();
    }
    let mut out = vec![0u32; width as usize * height as usize];
    for layer in layers {
        if layer.group.is_empty() {
            draw(&mut out, width, height, layer);
            continue;
        }
        // A group: composed on its own, then drawn as one picture.
        let picture = compose(width, height, &layer.group);
        let mut flat = Layer::picture(width, height, picture, IDENTITY, layer.clip, true);
        flat.rounded = layer.rounded.clone();
        flat.opacity = layer.opacity;
        flat.mode = layer.mode;
        draw(&mut out, width, height, &flat);
    }
    out
}

fn draw(out: &mut [u32], width: u32, height: u32, layer: &Layer) {
    let Some(back) = invert(&layer.to_target) else { return };
    let area = intersect(&layer.clip, &transform_bounds(&layer.to_target, &[0.0, 0.0, layer.width as f32, layer.height as f32]));
    let x0 = area[0].max(0.0).floor() as i64;
    let y0 = area[1].max(0.0).floor() as i64;
    let x1 = (area[2].min(width as f32).ceil() as i64).min(width as i64);
    let y1 = (area[3].min(height as f32).ceil() as i64).min(height as i64);
    // Placed at whole pixels, unscaled (WebRender's layers and the
    // default swap chain): rows at a time.
    let m = &layer.to_target;
    if m[..4] == [1.0, 0.0, 0.0, 1.0] && m[4].fract() == 0.0 && m[5].fract() == 0.0 {
        let (tx, ty) = (m[4] as i64, m[5] as i64);
        let clip_x0 = layer.clip[0].max(0.0).ceil() as i64;
        let clip_y0 = layer.clip[1].max(0.0).ceil() as i64;
        let (x0, y0) = (x0.max(clip_x0).max(tx), y0.max(clip_y0).max(ty));
        let x1 = x1.min(layer.clip[2].min(width as f32).floor() as i64).min(tx + layer.width as i64);
        let y1 = y1.min(layer.clip[3].min(height as f32).floor() as i64).min(ty + layer.height as i64);
        let round = !layer.rounded.is_empty();
        for y in y0..y1 {
            let from = ((y - ty) as u32 * layer.width) as usize;
            for x in x0..x1 {
                if round && !layer.inside_rounded(x as f32 + 0.5, y as f32 + 0.5) {
                    continue;
                }
                let Some(&src) = layer.pixels.get(from + (x - tx) as usize) else { break };
                let at = (y as u32 * width + x as u32) as usize;
                out[at] = layer.put(src, out[at]);
            }
        }
        return;
    }
    for y in y0..y1 {
        let cy = y as f32 + 0.5;
        if cy < layer.clip[1] || cy >= layer.clip[3] {
            continue;
        }
        for x in x0..x1 {
            let cx = x as f32 + 0.5;
            if cx < layer.clip[0] || cx >= layer.clip[2] || !layer.inside_rounded(cx, cy) {
                continue;
            }
            let (sx, sy) = apply(&back, cx, cy);
            if sx < 0.0 || sy < 0.0 {
                continue;
            }
            let (sx, sy) = (sx as u32, sy as u32);
            if sx >= layer.width || sy >= layer.height {
                continue;
            }
            let Some(&src) = layer.pixels.get((sy * layer.width + sx) as usize) else { continue };
            let at = (y as u32 * width + x as u32) as usize;
            out[at] = layer.put(src, out[at]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_child_goes_through_its_own_transform_then_its_offset_then_its_parents() {
        let parent = Visual { offset: (10.0, 0.0), ..Visual::default() };
        let child = Visual { offset: (0.0, 5.0), transform: [2.0, 0.0, 0.0, 2.0, 1.0, 1.0], ..Visual::default() };
        let m = then(&child.to_parent(), &parent.to_parent());
        assert_eq!(apply(&m, 3.0, 4.0), (17.0, 14.0));
    }

    #[test]
    fn add_visual_puts_a_child_where_direct_composition_does() {
        let mut v = Visual::default();
        // WebRender adds its layers back to front: (FALSE, NULL) each.
        v.add(1, false, 0);
        v.add(2, false, 0);
        v.add(3, true, 0);
        assert_eq!(v.children, [3, 1, 2]);
        v.add(4, true, 1);
        v.add(5, false, 1);
        assert_eq!(v.children, [3, 5, 1, 4, 2]);
        // Adding one again moves it.
        v.add(3, false, 0);
        assert_eq!(v.children, [5, 1, 4, 2, 3]);
    }

    fn solid(width: u32, height: u32, color: u32) -> Vec<u32> {
        vec![color; (width * height) as usize]
    }

    #[test]
    fn a_tree_of_two_swap_chains_composes_with_offset_scale_and_clip() {
        // The root shows a 4x4 red swap chain; a child at (2, 1), scaled
        // twice, shows a 1x1 half-transparent blue one, its clip cutting
        // its right half (the clip is in the child's own space).
        let visuals = |va: u32| -> Option<Visual> {
            match va {
                1 => Some(Visual { content: 10, children: vec![2], ..Visual::default() }),
                2 => Some(Visual {
                    offset: (2.0, 1.0),
                    transform: [2.0, 0.0, 0.0, 2.0, 0.0, 0.0],
                    clip: Clip::Object(30),
                    content: 20,
                    ..Visual::default()
                }),
                _ => None,
            }
        };
        let clips = |va: u32| (va == 30).then_some(RectClip::rect([0.0, 0.0, 0.5, 1.0]));
        let contents = |va: u32| match va {
            10 => Some(vec![(0, 0, 4, 4, solid(4, 4, 0xFFFF_0000), false)]),
            20 => Some(vec![(0, 0, 1, 1, vec![0x8000_0080], true)]),
            _ => None,
        };
        let list = layers(1, &visuals, &clips, &contents, &|_| None);
        assert_eq!(list.len(), 2);
        let out = compose(4, 4, &list);
        // #351: a window's client size of 64Ki x 64Ki is no picture, not
        // 16 GiB of one.
        assert!(compose(0x1_0000, 0x1_0000, &list).is_empty());
        let at = |x: u32, y: u32| out[(y * 4 + x) as usize];
        assert_eq!(at(0, 0), 0xFFFF_0000);
        // (2,1) and (2,2): blue over red; (3,1) is clipped off.
        assert_eq!(at(2, 1), 0xFF7F_0080);
        assert_eq!(at(2, 2), 0xFF7F_0080);
        assert_eq!(at(3, 1), 0xFFFF_0000);
        assert_eq!(at(1, 1), 0xFFFF_0000);
    }

    #[test]
    fn an_empty_clip_hides_a_visual_and_its_children() {
        let visuals = |va: u32| -> Option<Visual> {
            match va {
                1 => Some(Visual { clip: Clip::Rect([0.0, 0.0, 0.0, 0.0]), content: 10, children: vec![2], ..Visual::default() }),
                2 => Some(Visual { content: 10, ..Visual::default() }),
                _ => None,
            }
        };
        let contents = |_| Some(vec![(0, 0, 1, 1, vec![0xFFFF_FFFF], false)]);
        assert!(layers(1, &visuals, &|_| None, &contents, &|_| None).is_empty());
    }

    #[test]
    fn a_virtual_surface_takes_memory_only_where_it_was_drawn() {
        // Firefox's: 1M x 1M, its tiles drawn near (512K, 512K) (#235).
        let far = 512 * 1024 - 3;
        let mut s = Pixels::new(1 << 20, 1 << 20);
        let rect = [far, far + 2, far + 6, far + 4];
        let picture: Vec<u32> = (1..=12).collect();
        s.write(&rect, &picture);
        // Six by two pixels across a tile corner: four tiles.
        assert_eq!(s.tile_count(), 4);
        assert_eq!(s.read(&rect), picture);
        // Around them, nothing (transparent).
        assert_eq!(s.read(&[far - 1, far + 2, far + 1, far + 3]), [0, 1]);
        assert_eq!(s.read(&[0, 0, 2, 1]), [0, 0]);
        // Beyond its size: dropped on writing, transparent on reading.
        let mut small = Pixels::new(2, 2);
        small.write(&[1, 1, 3, 2], &[5, 6]);
        assert_eq!(small.read(&[0, 0, 3, 2]), [0, 0, 0, 0, 5, 0]);
    }

    #[test]
    fn resize_and_trim_discard_pixels_outside_what_stays() {
        let mut s = Pixels::new(600, 4);
        s.write(&[0, 0, 600, 1], &vec![7; 600]);
        assert_eq!(s.tile_count(), 3);
        // Trim to two rectangles: everything else goes, and tiles left
        // empty with it.
        s.trim(&[[0, 0, 2, 1], [10, 0, 11, 4]]);
        assert_eq!(s.read(&[0, 0, 12, 1]), [7, 7, 0, 0, 0, 0, 0, 0, 0, 0, 7, 0]);
        assert_eq!(s.tile_count(), 1);
        s.resize(1, 4);
        assert_eq!(s.read(&[0, 0, 12, 1]), [7, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        // Growing again does not bring them back.
        s.resize(600, 4);
        assert_eq!(s.read(&[0, 0, 2, 1]), [7, 0]);
        s.trim(&[]);
        assert_eq!(s.tile_count(), 0);
    }

    #[test]
    fn scroll_moves_pixels_within_the_clip() {
        let mut s = Pixels::new(4, 1);
        s.write(&[0, 0, 4, 1], &[1, 2, 3, 4]);
        // The first three one right, clipped to the first three columns:
        // the third pixel's move is cut off; the first keeps its pixel.
        s.scroll(&[0, 0, 3, 1], &[0, 0, 3, 1], 1, 0);
        assert_eq!(s.read(&[0, 0, 4, 1]), [1, 1, 2, 4]);
    }

    #[test]
    fn a_surface_composes_tile_by_tile_where_its_visual_puts_it() {
        // A surface with a 2x1 picture at (300, 10), its visual moved back
        // by (299, 9): the picture lands at (1, 1).
        let mut s = Pixels::new(1024, 1024);
        s.write(&[300, 10, 302, 11], &[0xFFFF_0000, 0xFF00_FF00]);
        let pieces: Content = s.pieces().into_iter().map(|(x, y, w, h, p)| (x, y, w, h, p, true)).collect();
        assert_eq!(pieces.len(), 1);
        assert_eq!((pieces[0].0, pieces[0].1, pieces[0].2, pieces[0].3), (256, 0, 256, 256));
        let visuals = |va: u32| (va == 1).then(|| Visual { offset: (-299.0, -9.0), content: 10, ..Visual::default() });
        let list = layers(1, &visuals, &|_| None, &|_| Some(pieces.clone()), &|_| None);
        let out = compose(4, 3, &list);
        assert_eq!(&out[4..8], &[0, 0xFFFF_0000, 0xFF00_FF00, 0]);
        assert!(out[..4].iter().chain(&out[8..]).all(|p| *p == 0));
    }

    /// An 8x8 opaque red picture on the root, under a clip object: the
    /// composed picture as rows of 'R' (red) and '.' (nothing).
    fn clipped(root: Visual, child: Option<Visual>, clip: RectClip, size: u32) -> Vec<String> {
        let visuals = move |va: u32| match va {
            1 => Some(root.clone()),
            2 => child.clone(),
            _ => None,
        };
        let clips = move |va: u32| (va == 30).then_some(clip);
        let contents = move |va: u32| (va == 10).then(|| vec![(0, 0, size, size, solid(size, size, 0xFFFF_0000), false)]);
        let out = compose(8, 8, &layers(1, &visuals, &clips, &contents, &|_| None));
        out.chunks(8).map(|row| row.iter().map(|p| if *p == 0xFFFF_0000 { 'R' } else { '.' }).collect()).collect()
    }

    /// An 8x8 circle by pixel centres: a pixel shows where its centre
    /// (x + 0.5, y + 0.5) is within 4 of (4, 4).
    const CIRCLE: [&str; 8] = ["..RRRR..", ".RRRRRR.", "RRRRRRRR", "RRRRRRRR", "RRRRRRRR", "RRRRRRRR", ".RRRRRR.", "..RRRR.."];

    #[test]
    fn a_rounded_clip_drops_the_pixels_outside_its_corners_ellipses() {
        // #380: Firefox's rounded clips. Radii of 4 on an 8x8 rectangle:
        // a circle, through the whole-pixel path (no scale).
        let root = Visual { clip: Clip::Object(30), content: 10, ..Visual::default() };
        let circle = RectClip { rect: [0.0, 0.0, 8.0, 8.0], radii: [4.0; 8] };
        assert_eq!(clipped(root.clone(), None, circle, 8), CIRCLE);
        // The same through the scaled path: a 4x4 picture shown twice as
        // large, its clip (in its own space) a 4x4 circle of radius 2.
        let scaled = Visual { transform: [2.0, 0.0, 0.0, 2.0, 0.0, 0.0], ..root.clone() };
        let small = RectClip { rect: [0.0, 0.0, 4.0, 4.0], radii: [2.0; 8] };
        assert_eq!(clipped(scaled, None, small, 4), CIRCLE);
        // Corners of their own: top-left 4 wide and 2 high, top-right
        // square (one radius 0), bottom-left 2 by 2, bottom-right none.
        let mixed = RectClip { rect: [0.0, 0.0, 8.0, 8.0], radii: [4.0, 2.0, 0.0, 5.0, 2.0, 2.0, 0.0, 0.0] };
        let want = [".RRRRRRR", "RRRRRRRR", "RRRRRRRR", "RRRRRRRR", "RRRRRRRR", "RRRRRRRR", "RRRRRRRR", ".RRRRRRR"];
        assert_eq!(clipped(root, None, mixed, 8), want);
    }

    #[test]
    fn a_rounded_clip_holds_for_the_children_in_their_own_places() {
        // The clip is on the root (which shows nothing); a child moved
        // by (2, 0) shows the picture: what it shows is cut by the
        // root's circle, not by one moved with it.
        let root = Visual { clip: Clip::Object(30), children: vec![2], ..Visual::default() };
        let child = Visual { offset: (2.0, 0.0), content: 10, ..Visual::default() };
        let circle = RectClip { rect: [0.0, 0.0, 8.0, 8.0], radii: [4.0; 8] };
        let want: Vec<String> = CIRCLE.iter().map(|row| format!("..{}", &row[2..])).collect();
        assert_eq!(clipped(root, Some(child), circle, 8), want);
    }

    #[test]
    fn radii_too_large_for_the_rectangle_shrink_together() {
        // 10 on each corner of an 8x8: as 4 (a circle), as Direct2D and
        // CSS do; negative ones count as none.
        let big = RectClip { rect: [0.0, 0.0, 8.0, 8.0], radii: [10.0; 8] };
        assert_eq!(big.radii(), [4.0; 8]);
        let root = Visual { clip: Clip::Object(30), content: 10, ..Visual::default() };
        assert_eq!(clipped(root, None, big, 8), CIRCLE);
        let negative = RectClip { rect: [0.0, 0.0, 8.0, 8.0], radii: [-1.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0] };
        assert!(!negative.rounded());
        assert!(negative.contains(0.1, 0.1));
        // A rectangle clip with square corners keeps the fast path's
        // layers free of round clips.
        assert!(!RectClip::default().rounded());
    }

    fn near(a: &[f32], b: &[f32]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4)
    }

    #[test]
    fn each_2d_transform_object_is_the_matrix_direct2d_would_make() {
        // #377, D2D1::Matrix3x2F's Translation, Scale, Rotation and Skew,
        // each about its centre.
        let none = |_| None;
        let at = |t: &Transform, x: f32, y: f32| apply(&t.matrix_of(&none), x, y);
        assert_eq!(Transform::translate().matrix_of(&none), IDENTITY);
        assert_eq!(Transform::scale().matrix_of(&none), IDENTITY);
        assert_eq!(at(&Transform::Translate([3.0, -2.0]), 1.0, 1.0), (4.0, -1.0));
        // Twice as wide, half as high, about (10, 10): the centre stays.
        let scale = Transform::Scale([2.0, 0.5, 10.0, 10.0]);
        assert_eq!(at(&scale, 10.0, 10.0), (10.0, 10.0));
        assert_eq!(at(&scale, 12.0, 14.0), (14.0, 12.0));
        // 90 degrees about (1, 1): clockwise on the screen (y down), so
        // the point right of the centre goes below it.
        let (x, y) = at(&Transform::Rotate([90.0, 1.0, 1.0]), 2.0, 1.0);
        assert!(near(&[x, y], &[1.0, 2.0]), "{x} {y}");
        // 45 degrees of x skew about (0, 2): x moves by y - 2.
        let (x, y) = at(&Transform::Skew([45.0, 0.0, 0.0, 2.0]), 1.0, 5.0);
        assert!(near(&[x, y], &[4.0, 5.0]), "{x} {y}");
        let (x, y) = at(&Transform::Skew([0.0, 45.0, 0.0, 0.0]), 3.0, 1.0);
        assert!(near(&[x, y], &[3.0, 4.0]), "{x} {y}");
        let m = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        assert_eq!(Transform::Matrix(m).matrix_of(&none), m);
        // Their properties in setter order.
        let mut rotate = Transform::rotate();
        rotate.properties()[0] = 30.0;
        assert_eq!(rotate, Transform::Rotate([30.0, 0.0, 0.0]));
        assert!(Transform::Group(Vec::new()).properties().is_empty());
    }

    #[test]
    fn a_group_applies_its_transforms_first_to_last_as_they_are_when_composed() {
        let objects = |t: &[(u32, Transform)]| {
            let t = t.to_vec();
            move |va: u32| t.iter().find(|(v, _)| *v == va).map(|(_, t)| t.clone())
        };
        let group = Transform::Group(vec![1, 2]);
        // Move by (1, 0), then twice as large: (0, 0) lands on (2, 0).
        let lookup = objects(&[(1, Transform::Translate([1.0, 0.0])), (2, Transform::Scale([2.0, 2.0, 0.0, 0.0]))]);
        assert_eq!(apply(&group.matrix_of(&lookup), 0.0, 0.0), (2.0, 0.0));
        // The other way round: (1, 0).
        assert_eq!(apply(&Transform::Group(vec![2, 1]).matrix_of(&lookup), 0.0, 0.0), (1.0, 0.0));
        // A member changed after grouping counts; a group in a group
        // too; one gone counts as none.
        let lookup = objects(&[(1, Transform::Translate([5.0, 0.0])), (2, Transform::Group(vec![1, 9]))]);
        assert_eq!(apply(&group.matrix_of(&lookup), 0.0, 0.0), (10.0, 0.0));
        // A group holding itself ends.
        let lookup = objects(&[(1, Transform::Group(vec![1]))]);
        assert_eq!(Transform::Group(vec![1]).matrix_of(&lookup), IDENTITY);
        assert_eq!(group.members(), [1, 2]);
    }

    #[test]
    fn a_3d_transform_flattens_onto_the_screen_and_agrees_with_the_2d_ones() {
        let none = |_| None;
        // About z, a 3D rotation is the 2D one.
        let two = Transform::Rotate([30.0, 4.0, 2.0]).matrix_of(&none);
        let three = Transform::Rotate3D([30.0, 0.0, 0.0, 1.0, 4.0, 2.0, 0.0]).matrix_of(&none);
        assert!(near(&two, &three), "{two:?} {three:?}");
        // 60 degrees about y: x is halved (cos 60) seen from the front.
        let m = Transform::Rotate3D([60.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0]).matrix_of(&none);
        assert!(near(&m, &[0.5, 0.0, 0.0, 1.0, 0.0, 0.0]), "{m:?}");
        // No axis: nothing.
        assert_eq!(Transform::Rotate3D([60.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]).matrix_3d_of(&none), IDENTITY_3D);
        // An offset in z does not show; one in x and y does.
        assert_eq!(Transform::Translate3D([1.0, 2.0, 7.0]).matrix_of(&none), [1.0, 0.0, 0.0, 1.0, 1.0, 2.0]);
        assert_eq!(Transform::Translate3D([1.0, 2.0, 7.0]).matrix_3d_of(&none)[12..15], [1.0, 2.0, 7.0]);
        let scale = Transform::Scale3D([2.0, 3.0, 4.0, 1.0, 1.0, 1.0]).matrix_3d_of(&none);
        assert_eq!((scale[0], scale[5], scale[10], scale[12], scale[13], scale[14]), (2.0, 3.0, 4.0, -1.0, -2.0, -3.0));
        let mut m = IDENTITY_3D;
        m[12] = 9.0;
        assert_eq!(Transform::Matrix3D(m).matrix_of(&none), [1.0, 0.0, 0.0, 1.0, 9.0, 0.0]);
        // A 3D group may hold 2D transforms: translate, then rotate 90
        // about z: (1, 0) goes to (0, 1).
        let lookup = |va: u32| match va {
            1 => Some(Transform::Translate([1.0, 0.0])),
            2 => Some(Transform::Rotate3D([90.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0])),
            _ => None,
        };
        let m = Transform::Group3D(vec![1, 2]).matrix_of(&lookup);
        let (x, y) = apply(&m, 0.0, 0.0);
        assert!(near(&[x, y], &[0.0, 1.0]), "{m:?}");
        assert!(!Transform::translate_3d().is_2d() && Transform::skew().is_2d());
    }

    /// A root (visual 1) over a 4x1 window whose children are 2..: each
    /// shows a solid 2x1 picture (content 10 + its number) at its offset.
    fn tree(root: Visual, children: Vec<(Visual, u32)>, effects: &[(u32, Effect)]) -> Vec<u32> {
        let mut root = root;
        root.children = (2..2 + children.len() as u32).collect();
        let pictures: Vec<u32> = children.iter().map(|(_, color)| *color).collect();
        let kids: Vec<Visual> = children.into_iter().enumerate().map(|(i, (v, _))| Visual { content: 12 + i as u32, ..v }).collect();
        let visuals = move |va: u32| match va {
            1 => Some(root.clone()),
            n => kids.get(n.checked_sub(2)? as usize).cloned(),
        };
        let contents = move |va: u32| {
            let color = *pictures.get(va.checked_sub(12)? as usize)?;
            Some(vec![(0, 0, 2, 1, vec![color; 2], true)])
        };
        let effects = effects.to_vec();
        let effect_of = move |va: u32| effects.iter().find(|(e, _)| *e == va).map(|(_, e)| *e);
        compose(4, 1, &layers(1, &visuals, &|_| None, &contents, &effect_of))
    }

    const RED: u32 = 0xFFFF_0000;
    const BLUE: u32 = 0xFF00_00FF;

    #[test]
    fn an_effect_groups_opacity_fades_the_subtree_as_one_layer_or_each_picture_alone() {
        // #378: red at x 0-1, blue at 1-2 over it; the root's effect
        // group has opacity one half.
        let half = [(40, Effect { opacity: 0.5, transform: None })];
        let kids = || vec![(Visual::default(), RED), (Visual { offset: (1.0, 0.0), ..Visual::default() }, BLUE)];
        let root = Visual { effect: 40, ..Visual::default() };
        // A layer (the default): the two composed first, then faded:
        // where they overlap only the blue shows, half transparent.
        assert_eq!(tree(root.clone(), kids(), &half), [0x8080_0000, 0x8000_0080, 0x8000_0080, 0]);
        // Multiply: each faded on its own, the red shows through.
        let multiply = Visual { opacity_mode: OPACITY_MULTIPLY, ..root.clone() };
        assert_eq!(tree(multiply.clone(), kids(), &half), [0x8080_0000, 0xC040_0080, 0x8000_0080, 0]);
        // A child inherits its parent's multiply mode and opacity:
        // another half on the blue makes it a quarter.
        let mut quarter = kids();
        quarter[1].0.effect = 41;
        let both = [half[0], (41, Effect { opacity: 0.5, transform: None })];
        assert_eq!(tree(multiply, quarter, &both)[2], 0x4000_0040);
        // Opacity 0 hides it all (an empty layer: the window shows
        // nothing, not what it showed before); an effect object gone is
        // none.
        assert_eq!(tree(root.clone(), kids(), &[(40, Effect { opacity: 0.0, transform: None })]), [0; 4]);
        assert_eq!(tree(root, kids(), &[]), [RED, BLUE, BLUE, 0]);
    }

    #[test]
    fn an_effects_3d_transform_applies_in_the_visuals_own_space_before_its_offset() {
        // The child's 2x1 picture at offset (2, 0), its effect half as
        // wide (a 3D scale about the origin): x 0-1 of its space, then
        // moved by 2 (scaled after the offset, it would be at x 1).
        let none = |_| None;
        let scale = Transform::Scale3D([0.5, 1.0, 1.0, 0.0, 0.0, 0.0]).matrix_3d_of(&none);
        let child = Visual { offset: (2.0, 0.0), effect: 40, ..Visual::default() };
        let out = tree(Visual::default(), vec![(child, RED)], &[(40, Effect { opacity: 1.0, transform: Some(scale) })]);
        // Half as wide: one pixel at x 2.
        assert_eq!(out, [0, 0, RED, 0]);
        // 60 degrees about y, seen flat: half as wide too.
        let turned = Transform::Rotate3D([60.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0]).matrix_3d_of(&none);
        let child = Visual { effect: 40, ..Visual::default() };
        assert_eq!(tree(Visual::default(), vec![(child, RED)], &[(40, Effect { opacity: 1.0, transform: Some(turned) })]), [RED, 0, 0, 0]);
    }

    #[test]
    fn composite_modes_invert_or_take_the_darker_of_what_is_below() {
        let white = 0xFFFF_FFFFu32;
        let grey = 0xFF80_8080u32;
        let kids = |mode: u32, top: u32| vec![(Visual::default(), RED), (Visual { offset: (1.0, 0.0), composite: mode, ..Visual::default() }, top)];
        // Destination invert: white over red is cyan; over nothing
        // (black), white.
        assert_eq!(tree(Visual::default(), kids(DESTINATION_INVERT, white), &[]), [RED, 0xFF00_FFFF, white, 0]);
        // A transparent source changes nothing.
        assert_eq!(tree(Visual::default(), kids(DESTINATION_INVERT, 0), &[])[1], RED);
        // Min blend: per channel, the smaller.
        assert_eq!(tree(Visual::default(), kids(MIN_BLEND, grey), &[]), [RED, 0xFF80_0000, 0xFF00_0000, 0]);
        // Source over: as before.
        assert_eq!(tree(Visual::default(), kids(SOURCE_OVER, grey), &[])[1], grey);
        // A child with INHERIT takes its parent's mode: the root's.
        let root = Visual { composite: MIN_BLEND, ..Visual::default() };
        let mut inheriting = kids(INHERIT, grey);
        inheriting[0].0.composite = SOURCE_OVER;
        assert_eq!(tree(root, inheriting, &[])[1], 0xFF80_0000);
    }

    #[test]
    fn under_an_effect_what_is_below_is_only_the_effects_layer() {
        // SetEffect's off-screen surface: the root shows red; visual 3
        // (an effect, or none) holds visual 4, white, inverting.
        let compose_with = |effect: u32| {
            let visuals = move |va: u32| match va {
                1 => Some(Visual { content: 10, children: vec![3], ..Visual::default() }),
                3 => Some(Visual { effect, children: vec![4], ..Visual::default() }),
                4 => Some(Visual { content: 11, composite: DESTINATION_INVERT, ..Visual::default() }),
                _ => None,
            };
            let contents = |va: u32| Some(vec![(0, 0, 1, 1, vec![if va == 10 { RED } else { 0xFFFF_FFFF }], true)]);
            let effect_of = |va: u32| (va == 40).then_some(Effect { opacity: 1.0, transform: None });
            compose(1, 1, &layers(1, &visuals, &|_| None, &contents, &effect_of))[0]
        };
        // No effect: the red is inverted to cyan.
        assert_eq!(compose_with(0), 0xFF00_FFFF);
        // In the effect's layer there is nothing to invert: white,
        // drawn over the red.
        assert_eq!(compose_with(40), 0xFFFF_FFFF);
    }

    #[test]
    fn an_animation_function_is_its_segments_in_turn_then_its_end() {
        // The docs' example: t^3 - 6t^2 + 12t for 4 s (0 to 16), then
        // -4t + 16 for 4 s (16 to 0), then the last 6 s over again until
        // the end at 20 s, which holds 5.
        let mut a = Animation::default();
        assert_eq!(a.value_at(1.0), None);
        assert_eq!(a.add(0.0, Segment::Repeat(1.0)), Err(AnimationError::Order));
        assert_eq!(a.end(1.0, 0.0), Err(AnimationError::Order));
        a.add(0.0, Segment::Cubic([0.0, 12.0, -6.0, 1.0])).unwrap();
        a.add(4.0, Segment::Cubic([16.0, -4.0, 0.0, 0.0])).unwrap();
        // Not after the last one: refused.
        assert_eq!(a.add(4.0, Segment::Cubic([0.0; 4])), Err(AnimationError::Order));
        a.add(8.0, Segment::Repeat(6.0)).unwrap();
        a.end(20.0, 5.0).unwrap();
        assert_eq!(a.add(21.0, Segment::Cubic([0.0; 4])), Err(AnimationError::Ended));
        assert_eq!(a.end(22.0, 0.0), Err(AnimationError::Ended));
        let at = |t: f64| a.value_at(t).unwrap();
        assert_eq!((at(-1.0), at(0.0), at(2.0), at(4.0), at(6.0)), (0.0, 0.0, 8.0, 16.0, 8.0));
        // 8 s on: 2 s again (8), 4 s again (16), and around once more.
        assert_eq!((at(8.0), at(10.0), at(14.0), at(16.0)), (8.0, 16.0, 8.0, 16.0));
        assert_eq!((at(20.0), at(100.0)), (5.0, 5.0));
        // Reset: nothing, and segments may be added again.
        a.reset();
        assert_eq!(a.value_at(1.0), None);
        a.add(1.0, Segment::Sinusoidal([1.0, 2.0, 0.25, 90.0])).unwrap();
        // Before its first segment begins, that segment's first value:
        // 1 + 2 sin(90 degrees).
        assert!((at_of(&a, 0.0) - 3.0).abs() < 1e-5);
        // A second later (a quarter turn): 1 + 2 sin(180 degrees).
        assert!((at_of(&a, 2.0) - 1.0).abs() < 1e-5);
    }

    fn at_of(a: &Animation, t: f64) -> f32 {
        a.value_at(t).unwrap()
    }

    #[test]
    fn a_bound_animation_runs_from_its_commit_or_its_absolute_begin_time() {
        let mut a = Animation::default();
        a.add(0.0, Segment::Cubic([10.0, 1.0, 0.0, 0.0])).unwrap();
        let mut bound = Bound::new(a.clone());
        // Not started (bound, no Commit yet): its first value.
        assert_eq!(bound.value(500.0), Some(10.0));
        bound.start = Some(100.0);
        assert_eq!(bound.value(103.0), Some(13.0));
        // An absolute begin time wins over the Commit's.
        a.begin = Some(90.0);
        let bound = Bound { animation: a, start: Some(100.0) };
        assert_eq!(bound.value(103.0), Some(23.0));
        // Before it begins: its first value.
        assert_eq!(bound.value(50.0), Some(10.0));
    }
}
