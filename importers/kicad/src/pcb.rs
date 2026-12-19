//! The board layout (ADR-017 Amendment 3): the `.kicad_pcb` reader, its
//! cross-check against the board's parts, and one deterministic SVG per
//! side, the board seen from the front (`top`) and from the back
//! (`bottom`).
//!
//! **Reading.** The file is parsed with [`crate::sexp`] and checked with
//! [`check_pcb_version`]. Lengths become integer nanometres ([`Nm`]) from
//! the exact decimals of the file; a length with more than six decimals is
//! an error. Angles become integer thousandths of a degree ([`Mdeg`]):
//! KiCad 7 to 10 write an angle with C's `%.10g` (`FormatAngle`), so a
//! drifted or computed angle has up to ten significant digits
//! ("39.99999553"), and a non-zero angle below 0.0001 degree comes in
//! exponent form ("1e-05", "-1.421085472e-14"); either is rounded, halves
//! away from zero, from its exact decimal in integers. A
//! net is the last string of an item's `(net ...)`: KiCad 10 writes
//! `(net "GND")`, KiCad 9 writes `(net 3 "GND")` on pads and `(net 3)` on
//! tracks, vias, zones and shapes, which the file's net table names. The
//! graphics on a copper layer of the stack (board `gr_*` and footprint
//! `fp_*`) are copper, with their nets. Items this build does not draw
//! (silkscreen, board and footprint texts, dimensions, images, curves,
//! custom pad primitives, trapezoid deltas, chamfers, the per-layer shapes
//! of pad stacks, zones on no copper layer) are counted, one warning per
//! kind. A group or a generated item (a tuning pattern) only lists its
//! members, which are read as items of their own, so it is no kind.
//!
//! **Geometry without trigonometry.** In the file a pad's position is in
//! its footprint's frame and its angle is the board angle; a back-side
//! footprint is stored already flipped, so no mirror is applied to it.
//! The SVG keeps the file's numbers and lets the browser rotate: a pad is
//! a `<g class="pad">` directly in its layer's group, with the transform
//! `translate(x y) rotate(-a) translate(px py) rotate(-(pa - a))` (its
//! footprint's frame, then its own; the difference taken to (-180, 180]
//! degrees, a zero rotation left out), and its value slot is
//! `rotate(pa)`, so its text stands upright. Footprints are grouped
//! (`<g data-ref=.. transform="translate(x y) rotate(-a)">`) only in the
//! Fab layer; a copper graphic or an Edge.Cuts item held by a footprint is
//! wrapped in its own `<g transform="translate(x y) rotate(-a)">`. SVG turns clockwise where KiCad turns
//! counter-clockwise, hence the minus: SVG's `rotate(-a)` maps (x, y) to
//! (x cos a + y sin a, -x sin a + y cos a), which is KiCad's `RotatePoint`.
//! A pad's `(drill ... (offset x y))` is its copper shape's offset in the
//! pad's frame (KiCad's `PAD::ShapePos`): the copper and the value slot
//! are drawn there, the hole at the pad's position.
//!
//! **The bottom view** wraps everything in `matrix(-1 0 0 1 X 0)` with
//! X = 2 vx + vw, which maps x to X - x: a mirror about the view box's
//! vertical centre line, so the view box stays the same. Inside it every
//! group is written as in the top view. A text must end with a pure
//! translation on screen. For a pad's slot the linear part is
//! M R(-a) R(-(pa - a)) S = M R(-pa) S, with M = diag(-1, 1); since
//! M R(t) M = R(-t) and M M = I, S = R(pa) M solves it, written
//! `rotate(pa) scale(-1 1)` (after `translate(ox oy)` for a pad with a
//! shape offset, which adds no rotation). A reference text is outside any
//! footprint group, so its S is M itself: `translate(x y) scale(-1 1)`.
//!
//! **Bytes.** Every number written is an integer in nanometres or
//! thousandths of a degree, printed as an exact decimal (a pad's half size
//! may end in a half nanometre). The roundrect radius is computed in
//! integers; an arc's centre and radius come from its three points through
//! IEEE 754 `+ - * / sqrt` only (which round the same on every platform),
//! and its flags from exact integer cross and dot products. No `sin`,
//! `cos` or `atan2` reaches an output byte. The copper layers are drawn
//! from the farthest to the one facing the viewer, each in two groups of
//! its own `data-layer`: first its zone fills, its copper graphics and its
//! tracks, then the pads whose copper is on that layer alone, each kind in
//! file order. Between the two, a group `data-layer="through"` holds the
//! vias that face the viewer on that layer (the front layer of their span
//! from the front, its back layer from the back), each with its hole in a
//! `<g data-span="..">`; it is left out where there is none. So a via
//! stands over its facing layer's copper and under that layer's pads and
//! their values, and a blind or buried via under every nearer layer it
//! does not reach. After the copper layers, a last group
//! `data-layer="through"` holds every pad on more than one copper layer
//! (with `data-span` on its group). Every item that spans layers is drawn
//! once, outside any copper layer's group, so that one layer switched off
//! leaves it in view while another layer of its span is shown. The Fab
//! group holds each footprint's graphics (footprints in file order), then
//! the board's own; the outline and reference groups hold theirs in file
//! order. Attributes are in a
//! fixed order, with no date, path or tool string, and only `Vec` and
//! `BTreeMap` iteration.
//! Styling is by class and presentation attribute, never a `style`
//! attribute or element (the inspector page's CSP forbids inline style).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use crate::check::Parts;
use crate::sexp::{self, Sexp};
use crate::svg::pin_id;

/// A length in nanometres (KiCad's PCB internal unit).
pub type Nm = i64;
/// An angle in thousandths of a degree.
pub type Mdeg = i64;

/// The first KiCad 9 layout version.
pub const PCB_KICAD9: u32 = 20241229;
/// The KiCad 10 layout version (the newest this bb accepts).
pub const PCB_KICAD10: u32 = 20260206;
/// The oldest version accepted with an "untested" warning (KiCad 6.0).
pub const PCB_KICAD6: u32 = 20211014;

const NM_PER_MM: Nm = 1_000_000;
/// The largest length `parse_nm` accepts, 10 m: far beyond any board, so
/// that products of coordinates stay far from overflow in `i128`.
const MAX_NM: Nm = 10_000 * NM_PER_MM;
/// The largest angle `parse_mdeg` accepts, in either direction.
const MAX_MDEG: Mdeg = 1_000_000_000;
/// The most decimals `parse_mdeg` reads in an angle's mantissa. KiCad 7
/// to 10 write an angle with `%.10g` (at most ten significant digits, in
/// exponent form below 0.0001 degree); 12 integer digits and 20 decimals
/// stay far inside `i128`.
const MDEG_DECIMALS: usize = 20;
/// The largest exponent's magnitude `parse_mdeg` reads ("1e-999" is
/// refused; KiCad's `%.10g` writes at most three digits).
const MDEG_EXP_DIGITS: usize = 3;
/// A corner ratio's scale: `roundrect_rratio` is kept as an exact decimal
/// times 10^16. KiCad writes it with `FormatDouble2Str`: up to ten
/// significant digits (0.1923076923 on the base board), and with up to 16
/// decimals at or below 0.0001 (0.0000333333333333).
const RRATIO_DIGITS: u32 = 16;
const RRATIO_ONE: i64 = 10_000_000_000_000_000;
/// KiCad's default `roundrect_rratio`, 0.25.
const DEFAULT_RRATIO: i64 = RRATIO_ONE / 4;
/// The view box's margin around the outline, 1 mm.
const MARGIN: Nm = NM_PER_MM;
/// A pad's value slot text height: half the pad's smaller side, within
/// these bounds.
const SLOT_MIN: Nm = 150_000;
const SLOT_MAX: Nm = 500_000;
/// A footprint reference's text height.
const REF_SIZE: Nm = 500_000;

// KiCad's default layer colours, as presentation attributes; the page's
// stylesheet overrides them by class.
const C_FRONT: &str = "#c83434";
const C_BACK: &str = "#4d7fc4";
const C_INNER: [&str; 4] = ["#7fc87f", "#ce7d2c", "#4fcbcb", "#db628b"];
const C_HOLE: &str = "#ffffff";
const C_FAB: &str = "#afafaf";
const C_EDGE: &str = "#d0d2cd";
const C_REF: &str = "#606060";

// The kinds this build does not draw (one warning each, with its count).
const K_BOARD_TEXT: &str = "board texts";
const K_FP_TEXT: &str = "footprint texts";
const K_SILK: &str = "silkscreen items";
const K_DIMENSION: &str = "dimensions";
const K_IMAGE: &str = "images";
const K_CURVE: &str = "curves";
const K_CUSTOM: &str = "custom pads (their anchor shape is drawn)";
const K_TRAPEZOID: &str = "trapezoid pads (drawn as rectangles)";
const K_CHAMFER: &str = "chamfered pads (drawn without their chamfers)";
const K_PADSTACK: &str = "pad stacks (pads and vias drawn with their front shape)";
const K_ZONE_NONCU: &str = "zones on no copper layer";
const K_CU_OFF_STACK: &str = "copper graphics on a layer the layer table lacks";
const K_HATCH: &str = "hatched fills (drawn solid)";

// ---------------------------------------------------------------------------
// The model.

/// A point in nanometres, Y down (the file's coordinates).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Xy {
    pub x: Nm,
    pub y: Nm,
}

impl Xy {
    pub const fn new(x: Nm, y: Nm) -> Xy {
        Xy { x, y }
    }
}

/// One `.kicad_pcb` as read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    /// The label given to the reader (as the project names the file).
    pub file: String,
    pub version: u32,
    /// The copper layer names in the layer table's written order, which is
    /// the stack order (F.Cu first, B.Cu last).
    pub copper: Vec<String>,
    pub footprints: Vec<Footprint>,
    /// Segments and arcs, in file order.
    pub tracks: Vec<Track>,
    pub vias: Vec<Via>,
    /// One entry per `filled_polygon` of a copper zone (keepouts are
    /// skipped), in file order.
    pub zones: Vec<ZoneFill>,
    /// The graphics on a copper layer of the stack, the board's and its
    /// footprints', in file order.
    pub copper_graphics: Vec<CopperGraphic>,
    /// The Edge.Cuts items of the board and of its footprints, in file
    /// order.
    pub outline: Vec<Outline>,
    /// The board's own graphics on F.Fab and B.Fab (outside any
    /// footprint), in file order.
    pub fab: Vec<Fab>,
    /// The version warning, then one line per kind not drawn, with its
    /// count ("not drawn: 5 board texts"), sorted by kind.
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Footprint {
    /// The `Reference` property ("" when it has none).
    pub reference: String,
    /// The library id, the footprint's first argument.
    pub lib_id: String,
    /// On the back (`(layer "B.Cu")`), stored already flipped.
    pub back: bool,
    pub at: Xy,
    pub angle: Mdeg,
    /// In file order.
    pub pads: Vec<Pad>,
    /// Its graphics on F.Fab and B.Fab, in its own frame, in file order.
    pub fab: Vec<Fab>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadKind {
    Smd,
    ThruHole,
    NpThruHole,
    Connect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadShape {
    Rect,
    RoundRect,
    Circle,
    Oval,
    Trapezoid,
    Custom,
}

/// A through-hole pad's hole, centred on the pad's position. A size of 0
/// (`(drill (offset ..))` writes none) draws no hole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drill {
    pub w: Nm,
    pub h: Nm,
    /// `(drill oval ...)`.
    pub oval: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pad {
    pub number: String,
    pub net: Option<String>,
    pub kind: PadKind,
    pub shape: PadShape,
    /// In the footprint's frame.
    pub at: Xy,
    /// The board angle (not relative to the footprint).
    pub angle: Mdeg,
    /// Width and height, in the pad's frame.
    pub size: (Nm, Nm),
    /// The layer names as written ("F.Cu", "*.Cu", "F&B.Cu", "F.Mask", ...).
    pub layers: Vec<String>,
    /// `roundrect_rratio` exactly, times 10^16 (0.25 is 2 500 000 000 000 000).
    pub rratio_e16: i64,
    /// The hole of a `thru_hole` or `np_thru_hole` pad. KiCad keeps none on
    /// an SMD or connect pad, which writes `(drill (offset ..))` for its
    /// shape offset alone.
    pub drill: Option<Drill>,
    /// The copper shape's offset from the pad's position, in the pad's
    /// frame (`(drill ... (offset x y))`; KiCad's `PAD::ShapePos` is the
    /// position plus this offset turned by the pad's angle).
    pub offset: Xy,
    /// A custom pad's anchor is a circle (otherwise a rectangle).
    pub anchor_circle: bool,
    /// Its `(pintype ...)` contains `no_connect` (KiCad's
    /// `PAD::IsNoConnectPad`): the pad of a no-connect pin.
    pub no_connect: bool,
}

/// A segment (`mid` is `None`) or an arc through `mid`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Track {
    pub start: Xy,
    pub mid: Option<Xy>,
    pub end: Xy,
    pub width: Nm,
    pub layer: String,
    pub net: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Via {
    pub at: Xy,
    pub size: Nm,
    pub drill: Nm,
    /// Its two end layers, as written.
    pub layers: Vec<String>,
    pub net: Option<String>,
}

/// One filled polygon of a copper zone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZoneFill {
    pub layer: String,
    pub net: Option<String>,
    pub pts: Vec<PolyPt>,
}

/// A vertex of a polygon, or an arc through `m` from `a` to `b`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolyPt {
    Xy(Xy),
    Arc { a: Xy, m: Xy, b: Xy },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shape {
    Line {
        a: Xy,
        b: Xy,
    },
    Arc {
        a: Xy,
        m: Xy,
        b: Xy,
    },
    /// The radius from the file's centre and end point, rounded to 1 nm.
    Circle {
        c: Xy,
        r: Nm,
    },
    /// A rectangle; `r` is KiCad 10's corner radius (`(radius r)`), 0
    /// for square corners, at most half the shorter side.
    Rect {
        a: Xy,
        b: Xy,
        r: Nm,
    },
    Poly {
        pts: Vec<PolyPt>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Graphic {
    pub shape: Shape,
    pub width: Nm,
    pub filled: bool,
}

/// A graphic on F.Fab (`back` false) or B.Fab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fab {
    pub back: bool,
    pub graphic: Graphic,
}

/// An Edge.Cuts item. A footprint's item is in the footprint's frame,
/// `frame` its position and angle; the board's has none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outline {
    pub graphic: Graphic,
    pub frame: Option<(Xy, Mdeg)>,
}

/// A graphic on a copper layer of the stack (an antenna, a net tie, a
/// copper polygon), with its net when it has one. A footprint's is in the
/// footprint's frame, `frame` its position and angle; the board's has
/// none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopperGraphic {
    pub layer: String,
    pub net: Option<String>,
    pub graphic: Graphic,
    pub frame: Option<(Xy, Mdeg)>,
}

// ---------------------------------------------------------------------------
// Numbers.

/// A decimal's parts: its sign, its integer digits without leading zeros
/// (at most 12) and its fraction digits. An exponent, an empty fraction
/// ("1.") or anything not a decimal is an error.
fn dec_parts<'a>(s: &'a str, what: &str) -> Result<(bool, &'a str, &'a str), String> {
    let bad = || format!("{s:?} is not a decimal {what}");
    let (neg, body) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let (int, frac) = match body.split_once('.') {
        Some((i, f)) => {
            if f.is_empty() {
                return Err(bad());
            }
            (i, f)
        }
        None => (body, ""),
    };
    if !int.bytes().chain(frac.bytes()).all(|c| c.is_ascii_digit()) {
        return Err(bad());
    }
    if int.is_empty() && frac.is_empty() {
        return Err(bad());
    }
    let int = int.trim_start_matches('0');
    if int.len() > 12 {
        return Err(format!("{s:?} is out of range ({what})"));
    }
    Ok((neg, int, frac))
}

/// An exact decimal with at most `digits` decimals, scaled by 10^digits
/// ("1.5" with 6 digits is 1 500 000). An exponent, more decimals or
/// anything not a decimal is an error; so is a magnitude above `max`.
fn parse_dec(s: &str, digits: u32, max: i64, what: &str) -> Result<i64, String> {
    let (neg, int, frac) = dec_parts(s, what)?;
    if frac.len() > digits as usize {
        return Err(format!("{s:?} has more than {digits} decimals ({what})"));
    }
    let i: i64 = if int.is_empty() {
        0
    } else {
        int.parse()
            .map_err(|_| format!("{s:?} is not a decimal {what}"))?
    };
    let mut f: i64 = 0;
    for k in 0..digits as usize {
        f *= 10;
        if let Some(d) = frac.as_bytes().get(k) {
            f += i64::from(d - b'0');
        }
    }
    let v = i
        .checked_mul(10i64.pow(digits))
        .and_then(|v| v.checked_add(f))
        .filter(|v| *v <= max)
        .ok_or_else(|| format!("{s:?} is out of range ({what})"))?;
    Ok(if neg { -v } else { v })
}

/// Millimetres ("43.18", "-0.153641") as nanometres; at most six decimals.
pub fn parse_nm(s: &str) -> Result<Nm, String> {
    parse_dec(s, 6, MAX_NM, "length in millimetres")
}

/// Degrees ("90", "-165", "37.5", "39.99999553", "1e-05",
/// "-1.421085472e-14", "3.5e+02") as thousandths, rounded halves away from
/// zero from the exact decimal, in integers: the exponent shifts the
/// decimal point of the mantissa's digits. At most [`MDEG_DECIMALS`]
/// decimals in the mantissa and [`MDEG_EXP_DIGITS`] digits in the
/// exponent; `nan` and `inf` are refused.
pub fn parse_mdeg(s: &str) -> Result<Mdeg, String> {
    const WHAT: &str = "angle in degrees";
    let bad = || format!("{s:?} is not a decimal {WHAT}");
    let (mant, exp) = match s.find(['e', 'E']) {
        Some(i) => {
            let e = &s[i + 1..];
            let digits = e.strip_prefix(['+', '-']).unwrap_or(e);
            if digits.is_empty()
                || digits.len() > MDEG_EXP_DIGITS
                || !digits.bytes().all(|c| c.is_ascii_digit())
            {
                return Err(bad());
            }
            let x: i32 = e.parse().map_err(|_| bad())?;
            (&s[..i], x)
        }
        None => (s, 0),
    };
    let (neg, int, frac) =
        dec_parts(mant, WHAT).map_err(|e| if mant.len() == s.len() { e } else { bad() })?;
    if frac.len() > MDEG_DECIMALS {
        return Err(format!(
            "{s:?} has more than {MDEG_DECIMALS} decimals ({WHAT})"
        ));
    }
    // The mantissa's digits (at most 12 + 20, far inside i128), and the
    // power of ten that takes them to thousandths of a degree.
    let mut v: i128 = 0;
    for d in int.bytes().chain(frac.bytes()) {
        v = v * 10 + i128::from(d - b'0');
    }
    let shift = exp - frac.len() as i32 + 3;
    let m = if shift >= 0 {
        // At most 10^31 times the bound below; anything larger is out of
        // range unless the mantissa is 0.
        match 10i128
            .checked_pow(shift as u32)
            .and_then(|p| v.checked_mul(p))
        {
            Some(m) => m,
            None if v == 0 => 0,
            None => return Err(format!("{s:?} is out of range ({WHAT})")),
        }
    } else if shift < -37 {
        // v < 10^32, so v / 10^38 rounds to 0.
        0
    } else {
        div_round(v, 10i128.pow((-shift) as u32))
    };
    if m > i128::from(MAX_MDEG) {
        return Err(format!("{s:?} is out of range ({WHAT})"));
    }
    let m = m as Mdeg;
    Ok(if neg { -m } else { m })
}

/// `v / 10^digits` as the shortest exact decimal; never "-0".
fn fmt_dec(v: i64, digits: u32) -> String {
    let unit = 10u64.pow(digits);
    let a = v.unsigned_abs();
    let (i, f) = (a / unit, a % unit);
    let mut s = String::new();
    if v < 0 {
        s.push('-');
    }
    let _ = write!(s, "{i}");
    if f != 0 {
        let d = format!("{f:0w$}", w = digits as usize);
        s.push('.');
        s.push_str(d.trim_end_matches('0'));
    }
    s
}

/// Nanometres as the shortest exact decimal millimetre ("43.18").
pub fn fmt_nm(v: Nm) -> String {
    fmt_dec(v, 6)
}

/// Thousandths of a degree as the shortest exact decimal degree.
pub fn fmt_mdeg(v: Mdeg) -> String {
    fmt_dec(v, 3)
}

/// Half of `v` nanometres as an exact decimal millimetre (a pad's half
/// size may end in a half nanometre).
fn fmt_half(v: Nm) -> String {
    fmt_dec(v * 5, 7)
}

/// `n / d` rounded to the nearest integer, halves away from zero.
fn div_round(n: i128, d: i128) -> i128 {
    let (n, d) = if d < 0 { (-n, -d) } else { (n, d) };
    if n >= 0 {
        (2 * n + d) / (2 * d)
    } else {
        -((-2 * n + d) / (2 * d))
    }
}

/// An angle taken to (-180, 180] degrees.
fn norm180(a: Mdeg) -> Mdeg {
    let r = a.rem_euclid(360_000);
    if r > 180_000 {
        r - 360_000
    } else {
        r
    }
}

/// The roundrect corner radius: `rratio x min(w, h)` in integers (the
/// ratio, times 10^16, clamped to KiCad's 0..0.5), rounded half away from
/// zero to 1 nm.
fn round_radius(rratio_e16: i64, w: Nm, h: Nm) -> Nm {
    let r = rratio_e16.clamp(0, RRATIO_ONE / 2);
    div_round(i128::from(r) * i128::from(w.min(h)), i128::from(RRATIO_ONE)) as Nm
}

/// The smallest integer at or above the square root of `v` (`v` >= 0).
fn isqrt_ceil(v: i128) -> Nm {
    let u = v.max(0) as u128;
    let r = u.isqrt();
    (if r * r < u { r + 1 } else { r }) as Nm
}

/// A point's distance from the origin, rounded up to 1 nm (integers only).
fn norm_ceil(p: Xy) -> Nm {
    let (x, y) = (i128::from(p.x), i128::from(p.y));
    isqrt_ceil(x * x + y * y)
}

/// The distance between two points, rounded to 1 nm (IEEE `sqrt`).
fn dist(a: Xy, b: Xy) -> Nm {
    let dx = i128::from(b.x - a.x);
    let dy = i128::from(b.y - a.y);
    ((dx * dx + dy * dy) as f64).sqrt().round() as Nm
}

/// An arc through three points: its centre and radius, rounded to 1 nm,
/// and SVG's flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ArcGeo {
    c: Xy,
    r: Nm,
    large: bool,
    sweep: bool,
}

/// The arc from `a` through `m` to `b`; `None` when the points are
/// collinear. Y points down, so A, M, B turning clockwise on screen is
/// SVG's positive sweep (the cross product of M - A and B - A is
/// positive). The arc is the larger one exactly when the inscribed angle
/// at M is acute (the dot product of A - M and B - M is positive). The
/// centre, relative to A, is the circumcentre through `+ - * /`, and the
/// radius its `sqrt`.
fn arc_geo(a: Xy, m: Xy, b: Xy) -> Option<ArcGeo> {
    let (mx, my) = (i128::from(m.x - a.x), i128::from(m.y - a.y));
    let (bx, by) = (i128::from(b.x - a.x), i128::from(b.y - a.y));
    let cross = mx * by - my * bx;
    if cross == 0 {
        return None;
    }
    let dot = i128::from(a.x - m.x) * i128::from(b.x - m.x)
        + i128::from(a.y - m.y) * i128::from(b.y - m.y);
    let (mxf, myf, bxf, byf) = (mx as f64, my as f64, bx as f64, by as f64);
    let d = 2.0 * (mxf * byf - myf * bxf);
    let sm = mxf * mxf + myf * myf;
    let sb = bxf * bxf + byf * byf;
    let ux = (byf * sm - myf * sb) / d;
    let uy = (mxf * sb - bxf * sm) / d;
    let r = (ux * ux + uy * uy).sqrt();
    Some(ArcGeo {
        c: Xy::new(a.x + ux.round() as Nm, a.y + uy.round() as Nm),
        r: r.round() as Nm,
        large: dot > 0,
        sweep: cross > 0,
    })
}

// ---------------------------------------------------------------------------
// The version gate.

/// The version gate on one layout file. `Ok(Some(w))` carries a warning
/// for an untested (KiCad 6-8) file.
pub fn check_pcb_version(version: u32, file: &str) -> Result<Option<String>, String> {
    if version > PCB_KICAD10 {
        Err(format!(
            "{file}: layout version {version} is newer than this bb supports (up to \
             {PCB_KICAD10}, KiCad 10; ADR-017 Amendment 3). Each newer KiCad needs its own \
             amendment"
        ))
    } else if version >= PCB_KICAD9 {
        Ok(None)
    } else if version >= PCB_KICAD6 {
        Ok(Some(format!(
            "{file}: layout version {version} (KiCad 6-8) is untested (ADR-017 Amendment 3: \
             KiCad 9 and 10 are supported)"
        )))
    } else {
        Err(format!(
            "{file}: layout version {version} is older than KiCad 6; open and save it in a \
             newer KiCad"
        ))
    }
}

// ---------------------------------------------------------------------------
// Reading.

/// Read a layout file; `label` names it in messages and in
/// [`Layout::file`].
pub fn read_layout(path: &Path, label: &str) -> Result<Layout, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{label}: {e}"))?;
    parse_layout(&text, label)
}

/// Read a layout from its text. Every error starts with `label`.
pub fn parse_layout(text: &str, label: &str) -> Result<Layout, String> {
    let root = sexp::parse(text).map_err(|e| format!("{label}: {e}"))?;
    if root.head() != Some("kicad_pcb") {
        return Err(format!("{label}: not a KiCad layout (no (kicad_pcb ...))"));
    }
    let v = root
        .value_of("version")
        .ok_or_else(|| format!("{label}: no (version ...)"))?;
    let version: u32 = v
        .parse()
        .map_err(|_| format!("{label}: version {v:?} is not a number"))?;
    let mut warnings = Vec::new();
    if let Some(w) = check_pcb_version(version, label)? {
        warnings.push(w);
    }
    let copper = copper_layers(&root);
    if copper.is_empty() {
        return Err(format!("{label}: the layer table has no copper layer"));
    }
    let mut rd = Rd {
        nets: net_table(&root),
        undrawn: BTreeMap::new(),
    };
    let mut l = Layout {
        file: label.to_string(),
        version,
        copper,
        ..Layout::default()
    };
    for item in root.args() {
        let Some(h) = item.head() else {
            continue;
        };
        read_item(h, item, &mut rd, &mut l).map_err(|e| format!("{label}: {e}"))?;
    }
    for (kind, n) in &rd.undrawn {
        warnings.push(format!("not drawn: {n} {kind}"));
    }
    l.warnings = warnings;
    Ok(l)
}

/// The reader's state: KiCad 9's net table and the undrawn kinds' counts.
struct Rd {
    /// Net number -> name (`(net 3 "GND")` at the top level).
    nets: BTreeMap<String, String>,
    undrawn: BTreeMap<String, usize>,
}

impl Rd {
    fn skip(&mut self, kind: &str) {
        *self.undrawn.entry(kind.to_string()).or_default() += 1;
    }
}

/// The copper layers of the layer table, in their written order.
fn copper_layers(root: &Sexp) -> Vec<String> {
    let Some(t) = root.child("layers") else {
        return Vec::new();
    };
    t.args()
        .iter()
        .filter_map(|e| match e {
            Sexp::List(v) => v.get(1).and_then(Sexp::text),
            _ => None,
        })
        .filter(|n| n.ends_with(".Cu"))
        .map(str::to_string)
        .collect()
}

/// KiCad 9's net table: `(net 3 "GND")` at the top level.
fn net_table(root: &Sexp) -> BTreeMap<String, String> {
    root.children("net")
        .filter_map(|n| {
            let a = n.args();
            Some((
                a.first()?.text()?.to_string(),
                a.get(1)?.text()?.to_string(),
            ))
        })
        .collect()
}

/// An item's net: the last string of its `(net ...)`; a bare number is
/// looked up in the net table (or the zone's `(net_name ...)`). The empty
/// name, net 0 and no net at all are `None`.
fn net_of(item: &Sexp, table: &BTreeMap<String, String>) -> Result<Option<String>, String> {
    let name = match item.child("net") {
        Some(n) => {
            let a = n.args();
            let last_str = a.iter().rev().find_map(|x| match x {
                Sexp::Str(s) => Some(s.as_str()),
                _ => None,
            });
            match last_str {
                Some(s) => s.to_string(),
                None => match a.last().and_then(Sexp::text) {
                    None => String::new(),
                    Some(t) if t.bytes().all(|c| c.is_ascii_digit()) => match table.get(t) {
                        Some(s) => s.clone(),
                        None if t.trim_start_matches('0').is_empty() => String::new(),
                        None => match item.value_of("net_name") {
                            Some(s) => s.to_string(),
                            None => {
                                return Err(format!("net {t} is not in the layout's net table"))
                            }
                        },
                    },
                    Some(t) => t.to_string(),
                },
            }
        }
        None => item.value_of("net_name").unwrap_or("").to_string(),
    };
    Ok((!name.is_empty()).then_some(name))
}

/// `(xy x y)`-shaped arguments as a point.
fn xy_of(s: &Sexp) -> Result<Xy, String> {
    let a = s.args();
    let x = a.first().and_then(Sexp::text).ok_or("missing x")?;
    let y = a.get(1).and_then(Sexp::text).ok_or("missing y")?;
    Ok(Xy::new(parse_nm(x)?, parse_nm(y)?))
}

/// The point of child `name` (`(start x y)`).
fn pt(item: &Sexp, name: &str) -> Result<Xy, String> {
    let c = item.child(name).ok_or_else(|| format!("no ({name} ...)"))?;
    xy_of(c)
}

/// `(at x y [angle])` -> the point and the angle.
fn at_of(a: &Sexp) -> Result<(Xy, Mdeg), String> {
    let p = xy_of(a)?;
    let angle = match a.args().get(2).and_then(Sexp::text) {
        Some(t) => parse_mdeg(t)?,
        None => 0,
    };
    Ok((p, angle))
}

/// `(pts (xy ..) (arc (start ..) (mid ..) (end ..)) ...)`.
fn poly_pts(item: &Sexp) -> Result<Vec<PolyPt>, String> {
    let p = item.child("pts").ok_or("no (pts ...)")?;
    let mut out = Vec::new();
    for c in p.args() {
        match c.head() {
            Some("xy") => out.push(PolyPt::Xy(xy_of(c)?)),
            Some("arc") => out.push(PolyPt::Arc {
                a: pt(c, "start")?,
                m: pt(c, "mid")?,
                b: pt(c, "end")?,
            }),
            _ => {}
        }
    }
    if out.len() < 2 {
        return Err("a polygon with fewer than two points".into());
    }
    Ok(out)
}

fn read_item(h: &str, item: &Sexp, rd: &mut Rd, l: &mut Layout) -> Result<(), String> {
    match h {
        "footprint" => {
            let fp = footprint(item, rd, l)?;
            l.footprints.push(fp);
        }
        "segment" | "arc" => {
            let t = track(h, item, &rd.nets).map_err(|e| format!("a {h}: {e}"))?;
            l.tracks.push(t);
        }
        "via" => {
            let v = via(item, &rd.nets).map_err(|e| format!("a via: {e}"))?;
            if has_padstack(item) {
                rd.skip(K_PADSTACK);
            }
            l.vias.push(v);
        }
        "zone" => zone(item, rd, &mut l.zones).map_err(|e| format!("a zone: {e}"))?,
        "gr_line" | "gr_arc" | "gr_circle" | "gr_rect" | "gr_poly" | "gr_curve" => {
            let read = graphic_of(h, item, rd, &l.copper).map_err(|e| format!("a {h}: {e}"))?;
            if let Some((d, g)) = read {
                match d {
                    Dest::Outline => l.outline.push(Outline {
                        graphic: g,
                        frame: None,
                    }),
                    Dest::Fab(back) => l.fab.push(Fab { back, graphic: g }),
                    Dest::Copper(layer, net) => l.copper_graphics.push(CopperGraphic {
                        layer,
                        net,
                        graphic: g,
                        frame: None,
                    }),
                }
            }
        }
        "gr_text" | "gr_text_box" => rd.skip(K_BOARD_TEXT),
        "dimension" => rd.skip(K_DIMENSION),
        "image" => rd.skip(K_IMAGE),
        "target" => rd.skip("targets"),
        "table" => rd.skip("tables"),
        "barcode" => rd.skip("barcodes"),
        // A group or a generated item (a tuning pattern) only names its
        // members, which are items of their own.
        "version" | "generator" | "generator_version" | "general" | "paper" | "page"
        | "title_block" | "layers" | "setup" | "property" | "properties" | "net" | "net_class"
        | "embedded_fonts" | "embedded_files" | "uuid" | "group" | "generated" => {}
        other => rd.skip(&format!("unknown items ({other})")),
    }
    Ok(())
}

/// A pad's or a via's pad stack in a mode other than KiCad's `normal`
/// (`front_inner_back` or `custom`): its per-layer shapes and sizes are
/// not read, and the item is drawn with its top-level (front) ones.
fn has_padstack(item: &Sexp) -> bool {
    item.child("padstack")
        .is_some_and(|p| p.value_of("mode") != Some("normal"))
}

/// Where a graphic goes by its layer.
enum Dest {
    Outline,
    /// F.Fab (false) or B.Fab (true).
    Fab(bool),
    /// A copper layer of the stack, and the graphic's net.
    Copper(String, Option<String>),
}

/// A board or footprint graphic: Edge.Cuts goes to the outline, F.Fab and
/// B.Fab to the Fab graphics, a copper layer of the stack (`copper`) to
/// the copper graphics with its net; silkscreen and a copper layer the
/// layer table lacks are counted, and other layers (courtyard, mask, user
/// layers) are neither drawn nor counted.
fn graphic_of(
    h: &str,
    item: &Sexp,
    rd: &mut Rd,
    copper: &[String],
) -> Result<Option<(Dest, Graphic)>, String> {
    let d = match item_layer(item) {
        Some("Edge.Cuts") => Dest::Outline,
        Some("F.Fab") => Dest::Fab(false),
        Some("B.Fab") => Dest::Fab(true),
        Some("F.SilkS" | "B.SilkS") => {
            rd.skip(K_SILK);
            return Ok(None);
        }
        Some(n) if copper.iter().any(|c| c == n) => {
            Dest::Copper(n.to_string(), net_of(item, &rd.nets)?)
        }
        Some(n) if n.ends_with(".Cu") => {
            rd.skip(K_CU_OFF_STACK);
            return Ok(None);
        }
        _ => return Ok(None),
    };
    let kind = h.split_once('_').map_or(h, |(_, k)| k);
    if kind == "curve" {
        rd.skip(K_CURVE);
        return Ok(None);
    }
    let g = graphic(kind, item)?;
    // KiCad 10's hatched fills are drawn as a solid area (the outline is
    // never filled).
    if g.filled && !matches!(d, Dest::Outline) && is_hatch(item) {
        rd.skip(K_HATCH);
    }
    Ok(Some((d, g)))
}

/// The layer of a track or a graphic: its `(layer L)`, or else, where
/// KiCad 9 and 10 write `(layers ...)` for one with a solder-mask opening
/// (`(layers "F.Cu" "F.Mask")`: tracks from file version 20241007, shapes
/// from 20241010), the layer it names that is not a mask layer. A mask
/// layer there only opens the mask over the copper (KiCad's
/// `SetLayerSet`), and the mask is not drawn.
fn item_layer(item: &Sexp) -> Option<&str> {
    if let Some(l) = item.value_of("layer") {
        return Some(l);
    }
    let names: Vec<&str> = item
        .child("layers")?
        .args()
        .iter()
        .filter_map(Sexp::text)
        .collect();
    names
        .iter()
        .copied()
        .find(|n| !matches!(*n, "F.Mask" | "B.Mask"))
        .or_else(|| names.first().copied())
}

/// KiCad 10's hatched fills: `hatch`, `reverse_hatch` and `cross_hatch`.
fn is_hatch(item: &Sexp) -> bool {
    matches!(
        item.value_of("fill"),
        Some("hatch" | "reverse_hatch" | "cross_hatch")
    )
}

/// `line`, `arc`, `circle`, `rect` or `poly` (the head without its prefix).
fn graphic(kind: &str, item: &Sexp) -> Result<Graphic, String> {
    let width = match item
        .child("stroke")
        .and_then(|s| s.value_of("width"))
        .or_else(|| item.value_of("width"))
    {
        Some(w) => parse_nm(w)?,
        None => 0,
    };
    // A hatched fill (KiCad 10) is drawn as a solid area, and counted.
    let filled = matches!(item.value_of("fill"), Some("yes" | "solid")) || is_hatch(item);
    let shape = match kind {
        "line" => Shape::Line {
            a: pt(item, "start")?,
            b: pt(item, "end")?,
        },
        "arc" => Shape::Arc {
            a: pt(item, "start")?,
            m: pt(item, "mid")?,
            b: pt(item, "end")?,
        },
        "circle" => {
            let c = pt(item, "center")?;
            let e = pt(item, "end")?;
            Shape::Circle { c, r: dist(c, e) }
        }
        "rect" => {
            let a = pt(item, "start")?;
            let b = pt(item, "end")?;
            // KiCad 10's rounded rectangle (file version 20250829): its
            // radius exactly, at most half the shorter side, as KiCad
            // clamps it.
            let r = match item.value_of("radius") {
                Some(t) => parse_nm(t)?.clamp(0, (a.x - b.x).abs().min((a.y - b.y).abs()) / 2),
                None => 0,
            };
            Shape::Rect { a, b, r }
        }
        "poly" => Shape::Poly {
            pts: poly_pts(item)?,
        },
        other => return Err(format!("unknown graphic {other:?}")),
    };
    Ok(Graphic {
        shape,
        width,
        filled,
    })
}

fn footprint(item: &Sexp, rd: &mut Rd, l: &mut Layout) -> Result<Footprint, String> {
    let lib_id = item
        .args()
        .first()
        .and_then(Sexp::text)
        .unwrap_or("")
        .to_string();
    let mut reference: Option<String> = None;
    for c in item.children("property") {
        let a = c.args();
        if a.first().and_then(Sexp::text) == Some("Reference") {
            reference = a.get(1).and_then(Sexp::text).map(str::to_string);
        }
    }
    if reference.is_none() {
        // KiCad 6 and 7: `(fp_text reference "R1" ...)`.
        for c in item.children("fp_text") {
            let a = c.args();
            if a.first().and_then(Sexp::text) == Some("reference") {
                reference = a.get(1).and_then(Sexp::text).map(str::to_string);
                break;
            }
        }
    }
    let reference = reference.unwrap_or_default();
    let ctx = |e: String| format!("footprint {reference} ({lib_id}): {e}");
    let back = item.value_of("layer") == Some("B.Cu");
    let (at, angle) = match item.child("at") {
        Some(a) => at_of(a).map_err(ctx)?,
        None => (Xy::default(), 0),
    };
    let mut pads = Vec::new();
    let mut fab = Vec::new();
    for c in item.args() {
        let Some(h) = c.head() else {
            continue;
        };
        match h {
            "pad" => pads.push(pad(c, rd).map_err(ctx)?),
            "fp_line" | "fp_arc" | "fp_circle" | "fp_rect" | "fp_poly" | "fp_curve" => {
                if let Some((d, g)) = graphic_of(h, c, rd, &l.copper).map_err(ctx)? {
                    match d {
                        Dest::Outline => l.outline.push(Outline {
                            graphic: g,
                            frame: Some((at, angle)),
                        }),
                        Dest::Fab(b) => fab.push(Fab {
                            back: b,
                            graphic: g,
                        }),
                        Dest::Copper(layer, net) => l.copper_graphics.push(CopperGraphic {
                            layer,
                            net,
                            graphic: g,
                            frame: Some((at, angle)),
                        }),
                    }
                }
            }
            "fp_text" => {
                let a = c.args();
                let kind = a.first().and_then(Sexp::text);
                let text = a.get(1).and_then(Sexp::text);
                let is_ref =
                    matches!(kind, Some("reference" | "value")) || text == Some("${REFERENCE}");
                if !is_ref {
                    rd.skip(K_FP_TEXT);
                }
            }
            "fp_text_box" => rd.skip(K_FP_TEXT),
            // Footprint zones are stored in board coordinates.
            "zone" => zone(c, rd, &mut l.zones).map_err(ctx)?,
            "dimension" => rd.skip(K_DIMENSION),
            "image" => rd.skip(K_IMAGE),
            // A group only names its members (no kind), like anything else
            // not listed here.
            _ => {}
        }
    }
    Ok(Footprint {
        reference,
        lib_id,
        back,
        at,
        angle,
        pads,
        fab,
    })
}

fn pad(item: &Sexp, rd: &mut Rd) -> Result<Pad, String> {
    let a = item.args();
    let number = a.first().and_then(Sexp::text).unwrap_or("").to_string();
    let ctx = |e: String| format!("pad {number:?}: {e}");
    let kind = match a.get(1).and_then(Sexp::text) {
        Some("smd") => PadKind::Smd,
        Some("thru_hole") => PadKind::ThruHole,
        Some("np_thru_hole") => PadKind::NpThruHole,
        Some("connect") => PadKind::Connect,
        other => return Err(ctx(format!("unknown pad type {other:?}"))),
    };
    let shape = match a.get(2).and_then(Sexp::text) {
        Some("rect") => PadShape::Rect,
        Some("roundrect") => PadShape::RoundRect,
        Some("circle") => PadShape::Circle,
        Some("oval") => PadShape::Oval,
        Some("trapezoid") => PadShape::Trapezoid,
        Some("custom") => PadShape::Custom,
        other => return Err(ctx(format!("unknown pad shape {other:?}"))),
    };
    let at_item = item
        .child("at")
        .ok_or_else(|| ctx("no (at ...)".to_string()))?;
    let (at, angle) = at_of(at_item).map_err(ctx)?;
    let size_item = item
        .child("size")
        .ok_or_else(|| ctx("no (size ...)".to_string()))?;
    let s = xy_of(size_item).map_err(ctx)?;
    let layers: Vec<String> = item
        .child("layers")
        .map(|l| {
            l.args()
                .iter()
                .filter_map(Sexp::text)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let rratio_e16 = match item.value_of("roundrect_rratio") {
        Some(t) => parse_dec(t, RRATIO_DIGITS, RRATIO_ONE, "corner ratio").map_err(ctx)?,
        None => DEFAULT_RRATIO,
    };
    // KiCad keeps a hole only on a through-hole pad (its reader sets an SMD
    // or connect pad's drill size to 0); the offset is the copper's.
    let (drill, offset) = match item.child("drill") {
        Some(d) => {
            let (hole, offset) = drill_of(d).map_err(ctx)?;
            let through = matches!(kind, PadKind::ThruHole | PadKind::NpThruHole);
            (through.then_some(hole), offset)
        }
        None => (None, Xy::default()),
    };
    let net = net_of(item, &rd.nets).map_err(ctx)?;
    let anchor_circle = item.child("options").and_then(|o| o.value_of("anchor")) == Some("circle");
    let no_connect = item
        .value_of("pintype")
        .is_some_and(|t| t.contains("no_connect"));
    match shape {
        PadShape::Trapezoid => rd.skip(K_TRAPEZOID),
        PadShape::Custom => rd.skip(K_CUSTOM),
        _ => {}
    }
    if item.child("chamfer").is_some_and(|c| !c.args().is_empty()) {
        rd.skip(K_CHAMFER);
    }
    if has_padstack(item) {
        rd.skip(K_PADSTACK);
    }
    Ok(Pad {
        number,
        net,
        kind,
        shape,
        at,
        angle,
        size: (s.x, s.y),
        layers,
        rratio_e16,
        drill,
        offset,
        anchor_circle,
        no_connect,
    })
}

/// `(drill d)`, `(drill oval w [h])` or `(drill)` with no size, each with
/// an optional `(offset x y)`: the hole (0 x 0 without a size; KiCad
/// writes a size only when it is above 0, and the drill section whenever
/// the size or the shape offset is) and the copper shape's offset.
fn drill_of(d: &Sexp) -> Result<(Drill, Xy), String> {
    let mut oval = false;
    let mut dims = Vec::new();
    let mut offset = Xy::default();
    for a in d.args() {
        match a {
            Sexp::Atom(t) if t == "oval" => oval = true,
            Sexp::List(_) => {
                if a.head() == Some("offset") {
                    offset = xy_of(a)?;
                }
            }
            _ => {
                if let Some(t) = a.text() {
                    dims.push(parse_nm(t)?);
                }
            }
        }
    }
    let (w, h) = match dims.as_slice() {
        [] => (0, 0),
        [w] => (*w, *w),
        [w, h] => (*w, *h),
        _ => return Err("a drill with more than two sizes".into()),
    };
    Ok((Drill { w, h, oval }, offset))
}

fn track(h: &str, item: &Sexp, nets: &BTreeMap<String, String>) -> Result<Track, String> {
    let start = pt(item, "start")?;
    let end = pt(item, "end")?;
    let mid = if h == "arc" {
        Some(pt(item, "mid")?)
    } else {
        None
    };
    let width = parse_nm(item.value_of("width").ok_or("no (width ...)")?)?;
    let layer = item_layer(item).ok_or("no (layer ...)")?.to_string();
    Ok(Track {
        start,
        mid,
        end,
        width,
        layer,
        net: net_of(item, nets)?,
    })
}

fn via(item: &Sexp, nets: &BTreeMap<String, String>) -> Result<Via, String> {
    let at = pt(item, "at")?;
    let size = parse_nm(item.value_of("size").ok_or("no (size ...)")?)?;
    let drill = match item.value_of("drill") {
        Some(t) => parse_nm(t)?,
        None => 0,
    };
    let layers: Vec<String> = item
        .child("layers")
        .map(|l| {
            l.args()
                .iter()
                .filter_map(Sexp::text)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Ok(Via {
        at,
        size,
        drill,
        layers,
        net: net_of(item, nets)?,
    })
}

/// A copper zone's filled polygons; a keepout has none and is skipped. A
/// zone whose `(layer ..)` or `(layers ..)` names no copper layer (a
/// silkscreen or mask zone) is counted and not drawn.
fn zone(item: &Sexp, rd: &mut Rd, out: &mut Vec<ZoneFill>) -> Result<(), String> {
    if item.child("keepout").is_some() {
        return Ok(());
    }
    let zone_layer = item.value_of("layer");
    let named: Vec<&str> = match item.child("layers") {
        Some(ls) => ls.args().iter().filter_map(Sexp::text).collect(),
        None => zone_layer.into_iter().collect(),
    };
    if !named.is_empty() && !named.iter().any(|n| n.ends_with(".Cu")) {
        rd.skip(K_ZONE_NONCU);
        return Ok(());
    }
    let net = net_of(item, &rd.nets)?;
    for f in item.children("filled_polygon") {
        let layer = f
            .value_of("layer")
            .or(zone_layer)
            .ok_or("a filled polygon without a layer")?
            .to_string();
        out.push(ZoneFill {
            layer,
            net: net.clone(),
            pts: poly_pts(f)?,
        });
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Layers.

/// The copper layers a layer list names, as indices into `copper` (stack
/// order): `*.Cu` is every copper layer, `F&B.Cu` the two outer ones.
fn copper_of(layers: &[String], copper: &[String]) -> Vec<usize> {
    let mut on = vec![false; copper.len()];
    let mut set = |name: &str| {
        if let Some(i) = copper.iter().position(|c| c == name) {
            on[i] = true;
        }
    };
    for name in layers {
        match name.as_str() {
            "*.Cu" => {
                for c in copper {
                    set(c.as_str());
                }
            }
            "F&B.Cu" => {
                set("F.Cu");
                set("B.Cu");
            }
            n => set(n),
        }
    }
    on.iter()
        .enumerate()
        .filter(|(_, b)| **b)
        .map(|(i, _)| i)
        .collect()
}

/// A via's span: the indices of its front-most and back-most layers.
fn via_span(v: &Via, copper: &[String]) -> Option<(usize, usize)> {
    let idx: Vec<usize> = v
        .layers
        .iter()
        .filter_map(|n| copper.iter().position(|c| c == n))
        .collect();
    Some((*idx.iter().min()?, *idx.iter().max()?))
}

// ---------------------------------------------------------------------------
// The cross-check.

/// What to put on the drawing and what to check it against.
pub struct PcbAnnot<'a> {
    pub board: &'a str,
    /// `board.bbm`'s parts of this board (net names as `board.bbm` writes
    /// them).
    pub parts: &'a Parts,
    /// PCB net name -> board net name (ADR-007 D7: `<board>:<name>` when
    /// the project has more than one board, else the name).
    pub qualify: &'a dyn Fn(&str) -> String,
    /// The board's nets (`board.bbm` names).
    pub nets: &'a BTreeSet<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PcbCheck {
    pub footprints: usize,
    /// Every pad of every footprint (paste-only apertures included).
    pub pads: usize,
    /// References of the footprints that are not parts, in file order.
    pub extra_footprints: Vec<String>,
    /// Amendment 3's four problems, one line each, sorted; any problem
    /// means the layout is not drawn.
    pub problems: Vec<String>,
    /// The layout's own warnings ([`Layout::warnings`]: the version and the
    /// kinds not drawn), then the cross-check's two kinds, sorted.
    pub warnings: Vec<String>,
}

impl PcbCheck {
    /// No problem: the layout is drawn.
    pub fn drawable(&self) -> bool {
        self.problems.is_empty()
    }
}

/// A PCB net's board net name (`annot.qualify`).
fn board_net(annot: &PcbAnnot<'_>, n: &str) -> String {
    (annot.qualify)(n)
}

/// A pad's board net. KiCad's netlist updater gives the second and later
/// pads of one footprint's no-connect pin the nets `<net>_1`, `<net>_2`,
/// ... (`BOARD_NETLIST_UPDATER::updateComponentPadConnections`, KiCad 9 and
/// 10, which may skip a suffix that names a schematic net, so any digits),
/// and no netlist has them. On a pad whose pin type says `no_connect`,
/// a net that is not a board net but is a board net's name followed by
/// `_` and digits is that board net.
fn pad_net(p: &Pad, annot: &PcbAnnot<'_>) -> Option<String> {
    let n = p.net.as_deref()?;
    let q = board_net(annot, n);
    if p.no_connect && !annot.nets.contains(&q) {
        if let Some((base, k)) = n.rsplit_once('_') {
            if !k.is_empty() && k.bytes().all(|c| c.is_ascii_digit()) {
                let qb = board_net(annot, base);
                if annot.nets.contains(&qb) {
                    return Some(qb);
                }
            }
        }
    }
    Some(q)
}

/// A net name for a message: quoted, or "(none)".
fn show(n: Option<&str>) -> String {
    match n {
        Some(n) => format!("{n:?}"),
        None => "(none)".to_string(),
    }
}

/// The layout against the board's parts (ADR-017 Amendment 3). A pad's
/// board net is [`pad_net`]'s (a no-connect pin's second pad, `<net>_1`,
/// is its pin's net). Problems:
/// a part's pad whose board net is not its pin's net; a part's pad with a
/// net whose number is not one of the part's pins; a part pin with no pad
/// on its footprint; a part on more than one footprint. Warnings: a part
/// with no footprint; a copper net that is not a board net (one line per
/// net, with its count of items). A pad on no copper layer (a paste
/// aperture) is counted but not checked.
pub fn cross_check_pcb(l: &Layout, annot: &PcbAnnot<'_>) -> PcbCheck {
    let mut problems = Vec::new();
    let mut own = Vec::new();
    let mut extra = Vec::new();
    let mut pads = 0;
    // Part reference -> footprints; (reference, pin) with a copper pad;
    // PCB net -> copper items whose board net is not a board net.
    let mut on: BTreeMap<&str, usize> = BTreeMap::new();
    let mut padded: BTreeSet<(&str, &str)> = BTreeSet::new();
    let mut foreign: BTreeMap<&str, usize> = BTreeMap::new();
    for fp in &l.footprints {
        pads += fp.pads.len();
        let r = fp.reference.as_str();
        let part = annot.parts.get(r);
        if part.is_some() {
            *on.entry(r).or_default() += 1;
        } else {
            extra.push(fp.reference.clone());
        }
        for p in &fp.pads {
            if copper_of(&p.layers, &l.copper).is_empty() {
                continue;
            }
            let pad_net = pad_net(p, annot);
            if let (Some(n), Some(q)) = (p.net.as_deref(), pad_net.as_ref()) {
                if !annot.nets.contains(q) {
                    *foreign.entry(n).or_default() += 1;
                }
            }
            let Some(part) = part else {
                continue;
            };
            let num = p.number.as_str();
            match part.pins.get(num) {
                Some(pin_net) => {
                    padded.insert((r, num));
                    if pad_net.as_deref() != pin_net.as_deref() {
                        problems.push(format!(
                            "{r} pad {num}: its net {} is not its pin's net {}",
                            show(pad_net.as_deref()),
                            show(pin_net.as_deref())
                        ));
                    }
                }
                None => {
                    if pad_net.is_some() {
                        problems.push(format!(
                            "{r} pad {num} has net {} but is not a pin of {r}",
                            show(pad_net.as_deref())
                        ));
                    }
                }
            }
        }
    }
    let other = l
        .tracks
        .iter()
        .map(|t| t.net.as_deref())
        .chain(l.vias.iter().map(|v| v.net.as_deref()))
        .chain(l.zones.iter().map(|z| z.net.as_deref()))
        .chain(l.copper_graphics.iter().map(|g| g.net.as_deref()));
    for n in other.flatten() {
        if !annot.nets.contains(&board_net(annot, n)) {
            *foreign.entry(n).or_default() += 1;
        }
    }
    for (r, part) in annot.parts {
        match on.get(r.as_str()) {
            None => own.push(format!("{r} is not on the layout")),
            Some(&k) => {
                if k > 1 {
                    problems.push(format!("{r} is on {k} footprints"));
                }
                for (num, net) in &part.pins {
                    if !padded.contains(&(r.as_str(), num.as_str())) {
                        problems.push(format!(
                            "{r} pin {num} (net {}) has no pad on its footprint",
                            show(net.as_deref())
                        ));
                    }
                }
            }
        }
    }
    for (n, k) in &foreign {
        own.push(format!("copper net {n:?} is not a board net ({k} items)"));
    }
    problems.sort();
    own.sort();
    let mut warnings = l.warnings.clone();
    warnings.extend(own);
    PcbCheck {
        footprints: l.footprints.len(),
        pads,
        extra_footprints: extra,
        problems,
        warnings,
    }
}

// ---------------------------------------------------------------------------
// The view box.

#[derive(Default)]
struct BBox {
    b: Option<(Nm, Nm, Nm, Nm)>,
}

impl BBox {
    fn add(&mut self, p: Xy) {
        self.b = Some(match self.b {
            None => (p.x, p.y, p.x, p.y),
            Some((x0, y0, x1, y1)) => (x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y)),
        });
    }
    fn add_r(&mut self, c: Xy, r: Nm) {
        self.add(Xy::new(c.x - r, c.y - r));
        self.add(Xy::new(c.x + r, c.y + r));
    }
}

/// An arc's box: its end points, its mid point, and each axis extreme of
/// its circle that lies on M's side of the chord.
fn arc_bbox(a: Xy, m: Xy, b: Xy, bb: &mut BBox) {
    bb.add(a);
    bb.add(m);
    bb.add(b);
    let Some(g) = arc_geo(a, m, b) else {
        return;
    };
    let side = |p: Xy| {
        (i128::from(b.x - a.x) * i128::from(p.y - a.y)
            - i128::from(b.y - a.y) * i128::from(p.x - a.x))
        .signum()
    };
    let sm = side(m);
    for p in [
        Xy::new(g.c.x + g.r, g.c.y),
        Xy::new(g.c.x - g.r, g.c.y),
        Xy::new(g.c.x, g.c.y + g.r),
        Xy::new(g.c.x, g.c.y - g.r),
    ] {
        if side(p) == sm {
            bb.add(p);
        }
    }
}

fn shape_bbox(s: &Shape, bb: &mut BBox) {
    match s {
        Shape::Line { a, b } | Shape::Rect { a, b, .. } => {
            bb.add(*a);
            bb.add(*b);
        }
        Shape::Arc { a, m, b } => arc_bbox(*a, *m, *b, bb),
        Shape::Circle { c, r } => bb.add_r(*c, *r),
        Shape::Poly { pts } => poly_bbox(pts, bb),
    }
}

fn poly_bbox(pts: &[PolyPt], bb: &mut BBox) {
    for p in pts {
        match *p {
            PolyPt::Xy(q) => bb.add(q),
            PolyPt::Arc { a, m, b } => arc_bbox(a, m, b, bb),
        }
    }
}

/// KiCad's `RotatePoint` for a multiple of 90 degrees, exactly.
fn rot90(p: Xy, a: Mdeg) -> Xy {
    match a.rem_euclid(360_000) / 90_000 {
        1 => Xy::new(p.y, -p.x),
        2 => Xy::new(-p.x, -p.y),
        3 => Xy::new(-p.y, p.x),
        _ => p,
    }
}

/// A box given in a frame (position, angle), added in board coordinates:
/// exactly for a multiple of 90 degrees, otherwise as the circle about the
/// frame's origin through the box's farthest corner (no trigonometry).
fn add_framed(local: &BBox, at: Xy, a: Mdeg, bb: &mut BBox) {
    let Some((x0, y0, x1, y1)) = local.b else {
        return;
    };
    let corners = [
        Xy::new(x0, y0),
        Xy::new(x1, y0),
        Xy::new(x0, y1),
        Xy::new(x1, y1),
    ];
    if a.rem_euclid(90_000) == 0 {
        for c in corners {
            let p = rot90(c, a);
            bb.add(Xy::new(at.x + p.x, at.y + p.y));
        }
    } else {
        let r = corners.into_iter().map(norm_ceil).max().unwrap_or(0);
        bb.add_r(at, r);
    }
}

/// The view box `(x, y, w, h)`: the outline's bounding box plus 1 mm, or,
/// without an outline, the items' box plus 1 mm.
pub fn view_box(l: &Layout) -> (Nm, Nm, Nm, Nm) {
    let mut bb = BBox::default();
    for o in &l.outline {
        match o.frame {
            None => shape_bbox(&o.graphic.shape, &mut bb),
            Some((at, a)) => {
                let mut local = BBox::default();
                shape_bbox(&o.graphic.shape, &mut local);
                add_framed(&local, at, a, &mut bb);
            }
        }
    }
    if bb.b.is_none() {
        items_bbox(l, &mut bb);
    }
    match bb.b {
        Some((x0, y0, x1, y1)) => (
            x0 - MARGIN,
            y0 - MARGIN,
            x1 - x0 + 2 * MARGIN,
            y1 - y0 + 2 * MARGIN,
        ),
        None => (-MARGIN, -MARGIN, 2 * MARGIN, 2 * MARGIN),
    }
}

/// The copper items' box: tracks and vias with their widths, zone fills,
/// copper graphics, and each footprint as the circle about its origin that
/// holds its pads.
fn items_bbox(l: &Layout, bb: &mut BBox) {
    for t in &l.tracks {
        let hw = (t.width + 1) / 2;
        bb.add_r(t.start, hw);
        bb.add_r(t.end, hw);
        if let Some(m) = t.mid {
            let mut local = BBox::default();
            arc_bbox(t.start, m, t.end, &mut local);
            if let Some((x0, y0, x1, y1)) = local.b {
                bb.add_r(Xy::new(x0, y0), hw);
                bb.add_r(Xy::new(x1, y1), hw);
            }
        }
    }
    for v in &l.vias {
        bb.add_r(v.at, (v.size + 1) / 2);
    }
    for z in &l.zones {
        poly_bbox(&z.pts, bb);
    }
    for g in &l.copper_graphics {
        match g.frame {
            None => shape_bbox(&g.graphic.shape, bb),
            Some((at, a)) => {
                let mut local = BBox::default();
                shape_bbox(&g.graphic.shape, &mut local);
                add_framed(&local, at, a, bb);
            }
        }
    }
    for fp in &l.footprints {
        let r = fp
            .pads
            .iter()
            .map(|p| {
                let half = Xy::new((p.size.0 + 1) / 2, (p.size.1 + 1) / 2);
                norm_ceil(p.at) + norm_ceil(p.offset) + norm_ceil(half)
            })
            .max()
            .unwrap_or(0);
        bb.add_r(fp.at, r);
    }
}

// ---------------------------------------------------------------------------
// Rendering.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Top,
    Bottom,
}

impl Side {
    /// "top" or "bottom".
    pub fn key(self) -> &'static str {
        match self {
            Side::Top => "top",
            Side::Bottom => "bottom",
        }
    }
}

/// A pad's id: `d-<board>-<ref>-<pad>`, each component escaped as in
/// [`crate::svg::pin_id`] (`[A-Za-z0-9.]` kept, every other byte as
/// `_XX`), and `-<k>` when the (reference, pad number) pair occurs more
/// than once on the board, `k` its 0-based place in file order.
pub fn pad_id(board: &str, reference: &str, pad: &str, occurrence: Option<usize>) -> String {
    let mut s = String::from("d");
    for c in [board, reference, pad] {
        s.push('-');
        for b in c.bytes() {
            if b.is_ascii_alphanumeric() || b == b'.' {
                s.push(b as char);
            } else {
                let _ = write!(s, "_{b:02X}");
            }
        }
    }
    if let Some(k) = occurrence {
        let _ = write!(s, "-{k}");
    }
    s
}

/// XML-escaped text: `&`, `<`, `>`, `"` and `'`; a control character
/// that XML 1.0 forbids becomes U+FFFD (as in `svg.rs`).
fn esc(t: &str) -> String {
    let mut o = String::with_capacity(t.len());
    for c in t.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            '\t' | '\n' | '\r' => o.push(c),
            c if (c as u32) < 0x20 => o.push('\u{fffd}'),
            c => o.push(c),
        }
    }
    o
}

/// The `data-net` of a copper item: its board net when that is one of the
/// board's nets, else empty.
fn net_attr(net: Option<&str>, annot: &PcbAnnot<'_>) -> String {
    board_attr(net.map(|n| board_net(annot, n)), annot)
}

/// A board net as `data-net`: escaped when it is one of the board's nets,
/// else empty.
fn board_attr(q: Option<String>, annot: &PcbAnnot<'_>) -> String {
    match q {
        Some(q) if annot.nets.contains(&q) => esc(&q),
        _ => String::new(),
    }
}

/// A footprint's frame: `translate(x y) rotate(-a)` (no rotation at 0).
fn frame_xf(at: Xy, a: Mdeg) -> String {
    let mut s = format!("translate({} {})", fmt_nm(at.x), fmt_nm(at.y));
    if a != 0 {
        let _ = write!(s, " rotate({})", fmt_mdeg(-a));
    }
    s
}

fn copper_colour(i: usize, n: usize) -> &'static str {
    if i == 0 {
        C_FRONT
    } else if i + 1 == n {
        C_BACK
    } else {
        C_INNER[(i - 1) % C_INNER.len()]
    }
}

/// `A..` to `b` through `m` (or `L..` when collinear), after a point at `a`.
fn arc_to(d: &mut String, a: Xy, m: Xy, b: Xy) {
    match arc_geo(a, m, b) {
        Some(g) => {
            let _ = write!(
                d,
                "A{} {} 0 {} {} {} {}",
                fmt_nm(g.r),
                fmt_nm(g.r),
                u8::from(g.large),
                u8::from(g.sweep),
                fmt_nm(b.x),
                fmt_nm(b.y)
            );
        }
        None => {
            let _ = write!(d, "L{} {}", fmt_nm(b.x), fmt_nm(b.y));
        }
    }
}

fn arc_d(a: Xy, m: Xy, b: Xy) -> String {
    let mut d = format!("M{} {}", fmt_nm(a.x), fmt_nm(a.y));
    arc_to(&mut d, a, m, b);
    d
}

fn line_d(a: Xy, b: Xy) -> String {
    format!(
        "M{} {}L{} {}",
        fmt_nm(a.x),
        fmt_nm(a.y),
        fmt_nm(b.x),
        fmt_nm(b.y)
    )
}

fn poly_d(pts: &[PolyPt], close: bool) -> String {
    let mut d = String::new();
    for (i, p) in pts.iter().enumerate() {
        let cmd = if i == 0 { 'M' } else { 'L' };
        match *p {
            PolyPt::Xy(q) => {
                let _ = write!(d, "{cmd}{} {}", fmt_nm(q.x), fmt_nm(q.y));
            }
            PolyPt::Arc { a, m, b } => {
                let _ = write!(d, "{cmd}{} {}", fmt_nm(a.x), fmt_nm(a.y));
                arc_to(&mut d, a, m, b);
            }
        }
    }
    if close {
        d.push('Z');
    }
    d
}

/// A rounded rectangle's ` rx=".." ry=".."` (nothing for square corners).
fn rect_r(r: Nm) -> String {
    if r > 0 {
        format!(" rx=\"{}\" ry=\"{}\"", fmt_nm(r), fmt_nm(r))
    } else {
        String::new()
    }
}

/// One graphic element of class `class`; `fill` is the colour of a filled
/// shape (`None`: never filled).
fn shape_el(s: &mut String, class: &str, g: &Graphic, fill: Option<&str>) {
    let sw = fmt_nm(g.width);
    let fill_attr = match fill {
        Some(c) if g.filled => format!(" fill=\"{c}\""),
        _ => String::new(),
    };
    match &g.shape {
        Shape::Line { a, b } => {
            let _ = writeln!(
                s,
                "<line class=\"{class}\" x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" \
                 stroke-width=\"{sw}\"/>",
                fmt_nm(a.x),
                fmt_nm(a.y),
                fmt_nm(b.x),
                fmt_nm(b.y)
            );
        }
        Shape::Arc { a, m, b } => {
            let _ = writeln!(
                s,
                "<path class=\"{class}\" d=\"{}\" stroke-width=\"{sw}\"/>",
                arc_d(*a, *m, *b)
            );
        }
        Shape::Circle { c, r } => {
            let _ = writeln!(
                s,
                "<circle class=\"{class}\" cx=\"{}\" cy=\"{}\" r=\"{}\" stroke-width=\"{sw}\"\
                 {fill_attr}/>",
                fmt_nm(c.x),
                fmt_nm(c.y),
                fmt_nm(*r)
            );
        }
        Shape::Rect { a, b, r } => {
            let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
            let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
            let _ = writeln!(
                s,
                "<rect class=\"{class}\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"{} \
                 stroke-width=\"{sw}\"{fill_attr}/>",
                fmt_nm(x0),
                fmt_nm(y0),
                fmt_nm(x1 - x0),
                fmt_nm(y1 - y0),
                rect_r(*r)
            );
        }
        Shape::Poly { pts } => {
            let _ = writeln!(
                s,
                "<path class=\"{class}\" d=\"{}\" stroke-width=\"{sw}\"{fill_attr}/>",
                poly_d(pts, true)
            );
        }
    }
}

/// A copper graphic: `class="cug"` with its `data-net` as a track has it,
/// stroked at its width, and filled (with the layer's colour, inherited)
/// only when the file fills it.
fn copper_graphic_el(s: &mut String, g: &Graphic, net: &str) {
    let sw = fmt_nm(g.width);
    let fill = if g.filled { "" } else { " fill=\"none\"" };
    match &g.shape {
        Shape::Line { a, b } => {
            let _ = writeln!(
                s,
                "<line class=\"cug\" data-net=\"{net}\" x1=\"{}\" y1=\"{}\" x2=\"{}\" \
                 y2=\"{}\" stroke-width=\"{sw}\"/>",
                fmt_nm(a.x),
                fmt_nm(a.y),
                fmt_nm(b.x),
                fmt_nm(b.y)
            );
        }
        Shape::Arc { a, m, b } => {
            let _ = writeln!(
                s,
                "<path class=\"cug\" data-net=\"{net}\" d=\"{}\" fill=\"none\" \
                 stroke-width=\"{sw}\"/>",
                arc_d(*a, *m, *b)
            );
        }
        Shape::Circle { c, r } => {
            let _ = writeln!(
                s,
                "<circle class=\"cug\" data-net=\"{net}\" cx=\"{}\" cy=\"{}\" r=\"{}\"{fill} \
                 stroke-width=\"{sw}\"/>",
                fmt_nm(c.x),
                fmt_nm(c.y),
                fmt_nm(*r)
            );
        }
        Shape::Rect { a, b, r } => {
            let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
            let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
            let _ = writeln!(
                s,
                "<rect class=\"cug\" data-net=\"{net}\" x=\"{}\" y=\"{}\" width=\"{}\" \
                 height=\"{}\"{}{fill} stroke-width=\"{sw}\"/>",
                fmt_nm(x0),
                fmt_nm(y0),
                fmt_nm(x1 - x0),
                fmt_nm(y1 - y0),
                rect_r(*r)
            );
        }
        Shape::Poly { pts } => {
            let _ = writeln!(
                s,
                "<path class=\"cug\" data-net=\"{net}\" d=\"{}\"{fill} stroke-width=\"{sw}\"/>",
                poly_d(pts, true)
            );
        }
    }
}

/// Everything per pad the layer groups need, computed once per view.
struct PadInfo {
    id: String,
    /// The pad's copper layers, as indices into the stack (empty: no
    /// copper, a paste-only aperture, not drawn).
    cu: Vec<usize>,
}

/// The ids and copper spans of every pad, by footprint, in file order.
fn pad_info(l: &Layout, board: &str) -> Vec<Vec<PadInfo>> {
    let mut count: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for fp in &l.footprints {
        for p in &fp.pads {
            *count
                .entry((fp.reference.as_str(), p.number.as_str()))
                .or_default() += 1;
        }
    }
    let mut seen: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    let mut out = Vec::with_capacity(l.footprints.len());
    for fp in &l.footprints {
        let mut v = Vec::with_capacity(fp.pads.len());
        for p in &fp.pads {
            let key = (fp.reference.as_str(), p.number.as_str());
            let occurrence = if count.get(&key).copied().unwrap_or(0) > 1 {
                let k = seen.entry(key).or_default();
                let o = *k;
                *k += 1;
                Some(o)
            } else {
                None
            };
            v.push(PadInfo {
                id: pad_id(board, &fp.reference, &p.number, occurrence),
                cu: copper_of(&p.layers, &l.copper),
            });
        }
        out.push(v);
    }
    out
}

/// One complete SVG document of the layout seen from `side`
/// (deterministic bytes; ADR-017 Amendment 3).
pub fn render_layout(l: &Layout, side: Side, annot: &PcbAnnot<'_>) -> String {
    let (vx, vy, vw, vh) = view_box(l);
    let bottom = side == Side::Bottom;
    let mut s = String::with_capacity(256 * 1024);
    let _ = writeln!(
        s,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{} {} {} {}\" width=\"{}mm\" \
         height=\"{}mm\" class=\"pcb\" data-board=\"{}\" data-side=\"{}\" data-file=\"{}\" \
         font-family=\"sans-serif\" stroke-linecap=\"round\" stroke-linejoin=\"round\">",
        fmt_nm(vx),
        fmt_nm(vy),
        fmt_nm(vw),
        fmt_nm(vh),
        fmt_nm(vw),
        fmt_nm(vh),
        esc(annot.board),
        side.key(),
        // The file name only, so that one layout gives the same bytes
        // however the project names its directory (the label stays in
        // board.json).
        esc(Path::new(&l.file)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&l.file))
    );
    if bottom {
        let _ = writeln!(
            s,
            "<g transform=\"matrix(-1 0 0 1 {} 0)\">",
            fmt_nm(2 * vx + vw)
        );
    }
    let info = pad_info(l, annot.board);
    let spans: Vec<Option<(usize, usize)>> =
        l.vias.iter().map(|v| via_span(v, &l.copper)).collect();
    let n = l.copper.len();
    // Top: from the back (B.Cu) to the front; bottom: from the front to
    // the back, so the layer facing the viewer is drawn last. Each layer:
    // its items, the vias that face the viewer on it, its pads.
    let order: Vec<usize> = if bottom {
        (0..n).collect()
    } else {
        (0..n).rev().collect()
    };
    for li in order {
        copper_layer(&mut s, l, li, annot);
        via_slot(&mut s, l, li, side, annot, &spans);
        pad_layer(&mut s, l, li, side, annot, &info);
    }
    through_layer(&mut s, l, side, annot, &info);
    fab_layer(&mut s, l, bottom);
    outline_layer(&mut s, l);
    refs_layer(&mut s, l, bottom);
    if bottom {
        s.push_str("</g>\n");
    }
    s.push_str("</svg>\n");
    s
}

/// A span's `data-span`: its copper layers' names in stack order.
fn span_attr(l: &Layout, layers: impl Iterator<Item = usize>) -> String {
    let names: Vec<String> = layers.map(|i| esc(&l.copper[i])).collect();
    names.join(" ")
}

/// The layer of a span that faces the viewer: its front layer from the
/// front, its back layer from the back (indices into the stack, the front
/// first).
fn facing((front, back): (usize, usize), side: Side) -> usize {
    match side {
        Side::Top => front,
        Side::Bottom => back,
    }
}

/// The opening tag of a copper layer's group (its items' or its pads').
fn layer_open(s: &mut String, l: &Layout, li: usize) {
    let c = copper_colour(li, l.copper.len());
    let _ = writeln!(
        s,
        "<g class=\"layer\" data-layer=\"{}\" fill=\"{c}\" stroke=\"{c}\" stroke-width=\"0\">",
        esc(&l.copper[li])
    );
}

/// The first group of a copper layer: its zone fills, copper graphics and
/// tracks, each kind in file order.
fn copper_layer(s: &mut String, l: &Layout, li: usize, annot: &PcbAnnot<'_>) {
    let name = &l.copper[li];
    layer_open(s, l, li);
    for z in l.zones.iter().filter(|z| z.layer == *name) {
        let _ = writeln!(
            s,
            "<path class=\"zone\" data-net=\"{}\" d=\"{}\"/>",
            net_attr(z.net.as_deref(), annot),
            poly_d(&z.pts, true)
        );
    }
    for g in l.copper_graphics.iter().filter(|g| g.layer == *name) {
        let net = net_attr(g.net.as_deref(), annot);
        match g.frame {
            None => copper_graphic_el(s, &g.graphic, &net),
            Some((at, a)) => {
                let _ = writeln!(s, "<g transform=\"{}\">", frame_xf(at, a));
                copper_graphic_el(s, &g.graphic, &net);
                s.push_str("</g>\n");
            }
        }
    }
    for t in l.tracks.iter().filter(|t| t.layer == *name) {
        let d = match t.mid {
            Some(m) => arc_d(t.start, m, t.end),
            None => line_d(t.start, t.end),
        };
        let _ = writeln!(
            s,
            "<path class=\"trk\" data-net=\"{}\" d=\"{d}\" fill=\"none\" stroke-width=\"{}\"/>",
            net_attr(t.net.as_deref(), annot),
            fmt_nm(t.width)
        );
    }
    s.push_str("</g>\n");
}

/// The vias that face the viewer on copper layer `li` (the front layer of
/// their span from the front, its back layer from the back), each in file
/// order with its hole in a `<g data-span="..">` (its copper layers from
/// its front layer to its back one), in a group `data-layer="through"` of
/// their own, written when there is one, between the layer's items and its
/// pads: a via stands over the copper of its facing layer and under that
/// layer's pads and their values, and under every layer nearer the viewer
/// that it does not reach (a blind or buried via). Being outside the
/// layer's group, a switched-off layer does not hide it: the page shows it
/// while any layer of its span is shown, in the tone of the nearest of them.
fn via_slot(
    s: &mut String,
    l: &Layout,
    li: usize,
    side: Side,
    annot: &PcbAnnot<'_>,
    via_spans: &[Option<(usize, usize)>],
) {
    let mut open = false;
    for (v, span) in l.vias.iter().zip(via_spans) {
        let Some(span) = *span else {
            continue;
        };
        if facing(span, side) != li {
            continue;
        }
        if !open {
            let c = copper_colour(li, l.copper.len());
            let _ = writeln!(
                s,
                "<g class=\"layer\" data-layer=\"through\" fill=\"{c}\" stroke=\"{c}\" \
                 stroke-width=\"0\">"
            );
            open = true;
        }
        let _ = writeln!(s, "<g data-span=\"{}\">", span_attr(l, span.0..=span.1));
        let (cx, cy) = (fmt_nm(v.at.x), fmt_nm(v.at.y));
        let _ = writeln!(
            s,
            "<circle class=\"via\" data-net=\"{}\" cx=\"{cx}\" cy=\"{cy}\" r=\"{}\"/>",
            net_attr(v.net.as_deref(), annot),
            fmt_half(v.size)
        );
        if v.drill > 0 {
            let _ = writeln!(
                s,
                "<circle class=\"hole\" cx=\"{cx}\" cy=\"{cy}\" r=\"{}\" fill=\"{C_HOLE}\"/>",
                fmt_half(v.drill)
            );
        }
        s.push_str("</g>\n");
    }
    if open {
        s.push_str("</g>\n");
    }
}

/// The second group of a copper layer: the pads whose copper is on this
/// layer alone, in file order (a pad on more than one copper layer is
/// drawn once, in [`through_layer`]).
fn pad_layer(
    s: &mut String,
    l: &Layout,
    li: usize,
    side: Side,
    annot: &PcbAnnot<'_>,
    info: &[Vec<PadInfo>],
) {
    layer_open(s, l, li);
    for (fp, fi) in l.footprints.iter().zip(info) {
        for (p, pi) in fp.pads.iter().zip(fi) {
            if pi.cu == [li] {
                pad_el(s, fp, p, &pi.id, side, annot, None);
            }
        }
    }
    s.push_str("</g>\n");
}

/// The pads whose copper is on more than one layer (through-hole pads,
/// unplated holes), after the copper layers' groups (so over all of them),
/// in file order and each drawn once, so its id stays unique, in the group
/// `data-layer="through"`. Each carries `data-span`, its copper layers as
/// its layer list names them, in stack order: the page shows it while any
/// layer of its span is shown, and its value on the nearest of them. The
/// group's presentation colour is the facing layer's.
fn through_layer(
    s: &mut String,
    l: &Layout,
    side: Side,
    annot: &PcbAnnot<'_>,
    info: &[Vec<PadInfo>],
) {
    let n = l.copper.len();
    let c = match side {
        Side::Top => copper_colour(0, n),
        Side::Bottom => copper_colour(n - 1, n),
    };
    let _ = writeln!(
        s,
        "<g class=\"layer\" data-layer=\"through\" fill=\"{c}\" stroke=\"{c}\" stroke-width=\"0\">"
    );
    for (fp, fi) in l.footprints.iter().zip(info) {
        for (p, pi) in fp.pads.iter().zip(fi) {
            if pi.cu.len() > 1 {
                let span = span_attr(l, pi.cu.iter().copied());
                pad_el(s, fp, p, &pi.id, side, annot, Some(&span));
            }
        }
    }
    s.push_str("</g>\n");
}

/// A rectangle centred on the origin (or on `c`), optionally rounded.
fn centred_rect(s: &mut String, class: &str, c: Xy, w: Nm, h: Nm, r: Option<String>, fill: &str) {
    let _ = write!(
        s,
        "<rect class=\"{class}\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"",
        fmt_half(2 * c.x - w),
        fmt_half(2 * c.y - h),
        fmt_nm(w),
        fmt_nm(h)
    );
    if let Some(r) = r {
        let _ = write!(s, " rx=\"{r}\" ry=\"{r}\"");
    }
    s.push_str(fill);
    s.push_str("/>");
}

/// One pad: its group (footprint and pad transforms), its copper shape
/// at the shape offset, its hole at the pad's position and its empty value
/// slot at the copper's centre. `span` is the `data-span` of a pad whose
/// copper is on more than one layer.
fn pad_el(
    s: &mut String,
    fp: &Footprint,
    p: &Pad,
    id: &str,
    side: Side,
    annot: &PcbAnnot<'_>,
    span: Option<&str>,
) {
    let data_pin = match annot.parts.get(&fp.reference) {
        Some(pp) if pp.pins.contains_key(&p.number) => {
            pin_id(annot.board, &fp.reference, &p.number)
        }
        _ => String::new(),
    };
    let mut xf = frame_xf(fp.at, fp.angle);
    let _ = write!(xf, " translate({} {})", fmt_nm(p.at.x), fmt_nm(p.at.y));
    let rel = norm180(p.angle - fp.angle);
    if rel != 0 {
        let _ = write!(xf, " rotate({})", fmt_mdeg(-rel));
    }
    let span = match span {
        Some(sp) => format!(" data-span=\"{sp}\""),
        None => String::new(),
    };
    let _ = write!(
        s,
        "<g class=\"pad\" id=\"{id}\" data-pin=\"{data_pin}\" data-net=\"{}\" data-ref=\"{}\" \
         data-pad=\"{}\"{span} transform=\"{xf}\">",
        board_attr(pad_net(p, annot), annot),
        esc(&fp.reference),
        esc(&p.number)
    );
    let (w, h) = p.size;
    // An unplated hole has copper only where its pad is larger than it.
    let copper = match (p.kind, p.drill) {
        (PadKind::NpThruHole, Some(d)) => w > d.w || h > d.h,
        (PadKind::NpThruHole, None) => false,
        _ => true,
    };
    // The copper is centred at the shape offset (in the pad's frame, which
    // the group's transform turns with the pad, as KiCad's ShapePos does).
    let o = p.offset;
    let centre = if o == Xy::default() {
        String::new()
    } else {
        format!(" cx=\"{}\" cy=\"{}\"", fmt_nm(o.x), fmt_nm(o.y))
    };
    if copper {
        match p.shape {
            PadShape::Circle => {
                let _ = write!(s, "<circle class=\"cu\"{centre} r=\"{}\"/>", fmt_half(w));
            }
            PadShape::Custom if p.anchor_circle => {
                let _ = write!(s, "<circle class=\"cu\"{centre} r=\"{}\"/>", fmt_half(w));
            }
            PadShape::Oval => centred_rect(s, "cu", o, w, h, Some(fmt_half(w.min(h))), ""),
            PadShape::RoundRect => {
                let r = round_radius(p.rratio_e16, w, h);
                centred_rect(s, "cu", o, w, h, (r > 0).then(|| fmt_nm(r)), "");
            }
            PadShape::Rect | PadShape::Trapezoid | PadShape::Custom => {
                centred_rect(s, "cu", o, w, h, None, "");
            }
        }
    }
    // The hole, at the pad's position.
    if let (PadKind::ThruHole | PadKind::NpThruHole, Some(d)) = (p.kind, p.drill) {
        let fill = format!(" fill=\"{C_HOLE}\"");
        if d.w > 0 && d.h > 0 {
            if d.oval && d.w != d.h {
                let r = Some(fmt_half(d.w.min(d.h)));
                centred_rect(s, "hole", Xy::default(), d.w, d.h, r, &fill);
            } else {
                let _ = write!(s, "<circle class=\"hole\" r=\"{}\"{fill}/>", fmt_half(d.w));
            }
        }
    }
    // The value slot: at the copper's centre (translate(ox oy) in the
    // pad's frame), upright (rotate(pa)), and unmirrored in the bottom view
    // (scale(-1 1); see the module comment). The translation adds no
    // rotation, so the slot's linear part is as without it.
    let size = (w.min(h) / 2).clamp(SLOT_MIN, SLOT_MAX);
    let mut sx = String::new();
    if o != Xy::default() {
        let _ = write!(sx, "translate({} {})", fmt_nm(o.x), fmt_nm(o.y));
    }
    if p.angle != 0 {
        if !sx.is_empty() {
            sx.push(' ');
        }
        let _ = write!(sx, "rotate({})", fmt_mdeg(p.angle));
    }
    if side == Side::Bottom {
        if !sx.is_empty() {
            sx.push(' ');
        }
        sx.push_str("scale(-1 1)");
    }
    let _ = write!(
        s,
        "<text class=\"pv\" font-size=\"{}\" text-anchor=\"middle\" \
         dominant-baseline=\"central\"",
        fmt_nm(size)
    );
    if !sx.is_empty() {
        let _ = write!(s, " transform=\"{sx}\"");
    }
    s.push_str("></text></g>\n");
}

/// F.Fab (top) or B.Fab (bottom): each footprint's graphics in its frame,
/// then the board's own.
fn fab_layer(s: &mut String, l: &Layout, bottom: bool) {
    let name = if bottom { "B.Fab" } else { "F.Fab" };
    let _ = writeln!(
        s,
        "<g class=\"layer\" data-layer=\"{name}\" fill=\"none\" stroke=\"{C_FAB}\">"
    );
    for fp in &l.footprints {
        if !fp.fab.iter().any(|f| f.back == bottom) {
            continue;
        }
        let _ = writeln!(
            s,
            "<g data-ref=\"{}\" transform=\"{}\">",
            esc(&fp.reference),
            frame_xf(fp.at, fp.angle)
        );
        for f in fp.fab.iter().filter(|f| f.back == bottom) {
            shape_el(s, "fab", &f.graphic, Some(C_FAB));
        }
        s.push_str("</g>\n");
    }
    for f in l.fab.iter().filter(|f| f.back == bottom) {
        shape_el(s, "fab", &f.graphic, Some(C_FAB));
    }
    s.push_str("</g>\n");
}

fn outline_layer(s: &mut String, l: &Layout) {
    let _ = writeln!(
        s,
        "<g class=\"layer\" data-layer=\"Edge.Cuts\" fill=\"none\" stroke=\"{C_EDGE}\">"
    );
    for o in &l.outline {
        match o.frame {
            None => shape_el(s, "outline", &o.graphic, None),
            Some((at, a)) => {
                let _ = writeln!(s, "<g transform=\"{}\">", frame_xf(at, a));
                shape_el(s, "outline", &o.graphic, None);
                s.push_str("</g>\n");
            }
        }
    }
    s.push_str("</g>\n");
}

/// The references of the footprints on the viewed side, at their origins,
/// upright (and unmirrored in the bottom view).
fn refs_layer(s: &mut String, l: &Layout, bottom: bool) {
    let _ = writeln!(
        s,
        "<g class=\"layer\" data-layer=\"refs\" fill=\"{C_REF}\" stroke=\"none\">"
    );
    for fp in &l.footprints {
        if fp.back != bottom || fp.reference.is_empty() {
            continue;
        }
        let mut xf = format!("translate({} {})", fmt_nm(fp.at.x), fmt_nm(fp.at.y));
        if bottom {
            xf.push_str(" scale(-1 1)");
        }
        let _ = writeln!(
            s,
            "<text class=\"ref\" transform=\"{xf}\" font-size=\"{}\" text-anchor=\"middle\" \
             dominant-baseline=\"central\">{}</text>",
            fmt_nm(REF_SIZE),
            esc(&fp.reference)
        );
    }
    s.push_str("</g>\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_are_exact_nanometres() {
        assert_eq!(parse_nm("43.18"), Ok(43_180_000));
        assert_eq!(parse_nm("-0.153641"), Ok(-153_641));
        assert_eq!(parse_nm("0"), Ok(0));
        assert_eq!(parse_nm("-0"), Ok(0));
        assert_eq!(parse_nm("0.000001"), Ok(1));
        assert_eq!(parse_nm("+2.5"), Ok(2_500_000));
        assert_eq!(parse_nm(".5"), Ok(500_000));
        assert_eq!(parse_nm("131.699999"), Ok(131_699_999));
        // More than six decimals, exponents and anything else.
        assert!(parse_nm("1.0000001")
            .unwrap_err()
            .contains("more than 6 decimals"));
        assert!(parse_nm("1e3").is_err());
        assert!(parse_nm("").is_err());
        assert!(parse_nm("-").is_err());
        assert!(parse_nm(".").is_err());
        assert!(parse_nm("1.").is_err());
        assert!(parse_nm("1,5").is_err());
        assert!(parse_nm("nan").is_err());
        assert!(parse_nm("20000").is_err());
        assert!(parse_nm("99999999999999999999").is_err());
        // The writer: shortest exact decimals, never "-0".
        assert_eq!(fmt_nm(43_180_000), "43.18");
        assert_eq!(fmt_nm(-153_641), "-0.153641");
        assert_eq!(fmt_nm(0), "0");
        assert_eq!(fmt_nm(1), "0.000001");
        assert_eq!(fmt_nm(-1), "-0.000001");
        assert_eq!(fmt_half(1), "0.0000005");
        assert_eq!(fmt_half(-600_000), "-0.3");
        assert_eq!(fmt_half(0), "0");
        for s in [
            "43.18",
            "-2.54",
            "0",
            "0.000001",
            "420",
            "-115.062",
            "131.699999",
        ] {
            assert_eq!(fmt_nm(parse_nm(s).unwrap()), s);
        }
    }

    #[test]
    fn angles_are_exact_thousandths() {
        assert_eq!(parse_mdeg("90"), Ok(90_000));
        assert_eq!(parse_mdeg("-165"), Ok(-165_000));
        assert_eq!(parse_mdeg("37.5"), Ok(37_500));
        assert_eq!(parse_mdeg("-0"), Ok(0));
        // KiCad's drifted and computed angles: any number of decimals up to
        // 20, rounded to 0.001 degree, halves away from zero.
        assert_eq!(parse_mdeg("39.99999553"), Ok(40_000));
        assert_eq!(parse_mdeg("51.42857143"), Ok(51_429));
        assert_eq!(parse_mdeg("-51.42857143"), Ok(-51_429));
        assert_eq!(parse_mdeg("-0.0005"), Ok(-1));
        assert_eq!(parse_mdeg("0.0005"), Ok(1));
        assert_eq!(parse_mdeg("0.0004999"), Ok(0));
        assert_eq!(parse_mdeg("-0.0004"), Ok(0));
        assert_eq!(parse_mdeg("0.0001"), Ok(0));
        assert_eq!(parse_mdeg("359.9995"), Ok(360_000));
        assert_eq!(parse_mdeg("0.00000000000000000001"), Ok(0));
        assert_eq!(parse_mdeg("1000000"), Ok(MAX_MDEG));
        assert!(parse_mdeg("1000000.0005").is_err());
        assert!(parse_mdeg("0.000000000000000000001")
            .unwrap_err()
            .contains("more than 20 decimals"));
        // KiCad 7-10's `%.10g`: a tiny angle, or a drift, in exponent form.
        assert_eq!(parse_mdeg("1e-05"), Ok(0));
        assert_eq!(parse_mdeg("-1.421085472e-14"), Ok(0));
        assert_eq!(parse_mdeg("3.5e+02"), Ok(350_000));
        assert_eq!(parse_mdeg("1e3"), Ok(1_000_000));
        assert_eq!(parse_mdeg("1E3"), Ok(1_000_000));
        assert_eq!(parse_mdeg("5e-4"), Ok(1));
        assert_eq!(parse_mdeg("-5e-4"), Ok(-1));
        assert_eq!(parse_mdeg("4.999e-4"), Ok(0));
        assert_eq!(parse_mdeg("1.2345e1"), Ok(12_345));
        assert_eq!(parse_mdeg("9e-999"), Ok(0));
        assert_eq!(parse_mdeg("0e999"), Ok(0));
        assert_eq!(parse_mdeg("1e6"), Ok(MAX_MDEG));
        assert!(parse_mdeg("1e7").unwrap_err().contains("out of range"));
        assert!(parse_mdeg("1e999").unwrap_err().contains("out of range"));
        for bad in [
            "", "-", ".", "1.", "4O", "+-1", "nan", "inf", "1e", "1e+", "e5", "1e-0x", "1e1.5",
            "1e--1", "1e-1000", "1.e5", "1e5e5",
        ] {
            assert!(parse_mdeg(bad).is_err(), "{bad:?}");
        }
        assert_eq!(fmt_mdeg(-165_000), "-165");
        assert_eq!(fmt_mdeg(37_500), "37.5");
        assert_eq!(fmt_mdeg(0), "0");
        assert_eq!(norm180(450_000), 90_000);
        assert_eq!(norm180(-270_000), 90_000);
        assert_eq!(norm180(180_000), 180_000);
        assert_eq!(norm180(-180_000), 180_000);
        assert_eq!(norm180(360_000), 0);
        assert_eq!(norm180(-90_000), -90_000);
    }

    #[test]
    fn roundrect_radius_in_integers() {
        let ratio = |s: &str| parse_dec(s, RRATIO_DIGITS, RRATIO_ONE, "ratio").unwrap();
        assert_eq!(ratio("0.25"), DEFAULT_RRATIO);
        assert_eq!(ratio("0.1923076923"), 1_923_076_923_000_000);
        // FormatDouble2Str's 16 decimals at or below 0.0001.
        assert_eq!(ratio("0.0000333333333333"), 333_333_333_333);
        assert!(parse_dec("0.12345678901234567", RRATIO_DIGITS, RRATIO_ONE, "r").is_err());
        // 0.25 x 0.54 mm.
        assert_eq!(round_radius(ratio("0.25"), 540_000, 640_000), 135_000);
        // The base board's ten-digit ratio on a 0.26 mm side:
        // 49 999.999 998 nm, rounded to 50 000.
        assert_eq!(
            round_radius(ratio("0.1923076923"), 260_000, 300_000),
            50_000
        );
        // 0.5 nm and 1.5 nm round away from zero; 0.4 nm to zero.
        assert_eq!(round_radius(ratio("0.25"), 2, 2), 1);
        assert_eq!(round_radius(ratio("0.25"), 6, 8), 2);
        assert_eq!(round_radius(ratio("0.1"), 4, 4), 0);
        // KiCad's ratio is at most 0.5.
        assert_eq!(round_radius(ratio("0.6"), 1000, 1000), 500);
        assert_eq!(round_radius(-5, 1000, 1000), 0);
        assert_eq!(div_round(-3, 2), -2);
        assert_eq!(div_round(3, -2), -2);
        assert_eq!(div_round(5, 4), 1);
    }

    fn mm(x: &str, y: &str) -> Xy {
        Xy::new(parse_nm(x).unwrap(), parse_nm(y).unwrap())
    }

    #[test]
    fn arcs_from_three_points() {
        // A quarter circle of radius 5 mm about the origin, from 0 to 90
        // degrees through (3, 4): clockwise on screen (Y down).
        let g = arc_geo(mm("5", "0"), mm("3", "4"), mm("0", "5")).unwrap();
        assert_eq!(
            g,
            ArcGeo {
                c: Xy::new(0, 0),
                r: 5_000_000,
                large: false,
                sweep: true
            }
        );
        assert_eq!(
            arc_d(mm("5", "0"), mm("3", "4"), mm("0", "5")),
            "M5 0A5 5 0 0 1 0 5"
        );
        // The other way round through (-4, -3): three quarters.
        let g = arc_geo(mm("5", "0"), mm("-4", "-3"), mm("0", "5")).unwrap();
        assert_eq!(
            (g.c, g.r, g.large, g.sweep),
            (Xy::new(0, 0), 5_000_000, true, false)
        );
        // A semicircle is not the large arc; collinear points are a line.
        let g = arc_geo(mm("11", "10.5"), mm("12.5", "12"), mm("14", "10.5")).unwrap();
        assert_eq!(
            (g.c, g.r, g.large, g.sweep),
            (mm("12.5", "10.5"), 1_500_000, false, false)
        );
        assert!(arc_geo(mm("0", "0"), mm("1", "1"), mm("2", "2")).is_none());
        assert_eq!(arc_d(mm("0", "0"), mm("1", "1"), mm("2", "2")), "M0 0L2 2");
        // The arc's box takes only the extremes on the arc.
        let mut bb = BBox::default();
        arc_bbox(mm("5", "0"), mm("3", "4"), mm("0", "5"), &mut bb);
        assert_eq!(bb.b, Some((0, 0, 5_000_000, 5_000_000)));
        let mut bb = BBox::default();
        arc_bbox(mm("5", "0"), mm("-4", "-3"), mm("0", "5"), &mut bb);
        assert_eq!(bb.b, Some((-5_000_000, -5_000_000, 5_000_000, 5_000_000)));
    }

    #[test]
    fn copper_layer_lists() {
        let copper: Vec<String> = ["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"]
            .into_iter()
            .map(String::from)
            .collect();
        let of = |names: &[&str]| {
            let v: Vec<String> = names.iter().map(|n| n.to_string()).collect();
            copper_of(&v, &copper)
        };
        assert_eq!(of(&["*.Cu", "*.Mask"]), [0, 1, 2, 3]);
        assert_eq!(of(&["F&B.Cu", "*.Mask"]), [0, 3]);
        assert_eq!(of(&["B.Cu", "B.Mask", "B.Paste"]), [3]);
        assert_eq!(of(&["In2.Cu", "F.Cu"]), [0, 2]);
        assert!(of(&["F.Paste"]).is_empty());
        assert!(of(&["In7.Cu"]).is_empty());
    }

    #[test]
    fn pad_ids_escape_and_count() {
        assert_eq!(pad_id("main", "U1", "1", None), "d-main-U1-1");
        assert_eq!(pad_id("a&b", "SW-1", "1", Some(2)), "d-a_26b-SW_2D1-1-2");
        assert_eq!(pad_id("main", "H1", "", None), "d-main-H1-");
        assert_eq!(pad_id("b", "U_2", "A.1", Some(0)), "d-b-U_5F2-A.1-0");
        // The same escaping as the pin ids, so the two stay parallel.
        assert_eq!(
            pad_id("a-b", "c", "1", None)[1..],
            crate::svg::pin_id("a-b", "c", "1")[1..]
        );
    }

    const NETS9: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew")
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user))
  (net 0 "") (net 1 "GND") (net 2 "VCC")
  (footprint "x:y" (layer "F.Cu") (at 1 2)
    (property "Reference" "R1" (at 0 0 0) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "GND"))
    (pad "2" smd rect (at 1 0) (size 1 1) (layers "F.Cu") (net 0 "")))
  (segment (start 0 0) (end 1 0) (width 0.2) (layer "F.Cu") (net 2))
  (segment (start 0 0) (end 1 0) (width 0.2) (layer "B.Cu") (net "VCC"))
  (via (at 0 0) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 0))
  (zone (net 1) (net_name "GND") (layer "F.Cu")
    (filled_polygon (layer "F.Cu") (pts (xy 0 0) (xy 1 0) (xy 1 1))))
)"#;

    #[test]
    fn both_net_forms() {
        let l = parse_layout(NETS9, "n.kicad_pcb").unwrap();
        assert!(l.warnings.is_empty(), "{:?}", l.warnings);
        assert_eq!(l.copper, ["F.Cu", "B.Cu"]);
        let fp = &l.footprints[0];
        assert_eq!(fp.reference, "R1");
        assert_eq!(fp.pads[0].net.as_deref(), Some("GND"));
        assert_eq!(fp.pads[1].net, None);
        assert_eq!(l.tracks[0].net.as_deref(), Some("VCC"));
        assert_eq!(l.tracks[1].net.as_deref(), Some("VCC"));
        assert_eq!(l.vias[0].net, None);
        assert_eq!(l.zones[0].net.as_deref(), Some("GND"));
        // A number the net table does not have is an error.
        let bad = NETS9.replace("(net 2))", "(net 7))");
        let e = parse_layout(&bad, "n.kicad_pcb").unwrap_err();
        assert!(e.starts_with("n.kicad_pcb: a segment: net 7"), "{e}");
    }

    const KINDS: &str = r#"(kicad_pcb (version 20260206) (generator "pcbnew")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user) (1 "F.Mask" user)
    (25 "Edge.Cuts" user))
  (footprint "x:y" (layer "F.Cu") (at 10 10 51.42857143)
    (property "Reference" "Q1" (at 0 0 0) (layer "F.SilkS"))
    (pad "1" smd rect (at 0 0 51.42857143) (size 1 1) (drill (offset 0.5 0))
      (layers "F.Cu" "F.Mask") (net "GND"))
    (pad "2" connect circle (at 2 0 51.42857143) (size 1 1) (drill (offset -0.25 0.5))
      (layers "F.Cu" "F.Mask") (net "GND"))
    (pad "3" thru_hole circle (at 4 0 51.42857143) (size 1.6 1.6) (drill 0.8)
      (layers "*.Cu" "*.Mask") (net "GND")
      (padstack (mode front_inner_back) (layer "Inner" (shape circle) (size 1.2 1.2))
        (layer "B.Cu" (shape rect) (size 1.4 1.4))))
    (pad "4" thru_hole circle (at 6 0 51.42857143) (size 1.6 1.6) (drill 0.8)
      (layers "*.Cu" "*.Mask") (net "GND") (padstack (mode normal)))
    (fp_line (start 0 0) (end 2 0) (stroke (width 0.2) (type solid)) (layer "F.Cu"))
    (fp_line (start 0 0) (end 2 0) (stroke (width 0.2) (type solid)) (layer "In3.Cu"))
    (group "" (uuid "g1") (members "m1")))
  (gr_circle (center 1 1) (end 2 1) (stroke (width 0.1) (type solid)) (fill yes)
    (layer "B.Cu") (net "GND"))
  (via (at 0 0) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "GND")
    (padstack (mode front_inner_back) (layer "Inner" (size 0.5)) (layer "B.Cu" (size 0.8))))
  (zone (net "") (layer "F.SilkS")
    (filled_polygon (layer "F.SilkS") (pts (xy 0 0) (xy 1 0) (xy 1 1))))
  (zone (net "GND") (layers "F&B.Cu")
    (filled_polygon (layer "F.Cu") (pts (xy 0 0) (xy 1 0) (xy 1 1)))
    (filled_polygon (layer "B.Cu") (pts (xy 0 0) (xy 1 0) (xy 1 1))))
  (group "" (uuid "g2") (members "m2" "m3"))
  (generated (uuid "g3") (type tuning_pattern) (name "Tuning Pattern") (layer "F.Cu")
    (members "m4"))
)"#;

    #[test]
    fn offsets_pad_stacks_copper_graphics_and_no_kinds() {
        let l = parse_layout(KINDS, "k.kicad_pcb").unwrap();
        // Groups and generated items are no kind; a normal pad stack is
        // none either.
        assert_eq!(
            l.warnings,
            [
                "not drawn: 1 copper graphics on a layer the layer table lacks",
                "not drawn: 2 pad stacks (pads and vias drawn with their front shape)",
                "not drawn: 1 zones on no copper layer",
            ]
        );
        let fp = &l.footprints[0];
        assert_eq!(fp.angle, 51_429);
        // A drill with no size: an SMD or connect pad keeps no hole, only
        // its shape offset.
        let p = &fp.pads;
        assert_eq!(
            (p[0].kind, p[0].drill, p[0].offset, p[0].angle),
            (PadKind::Smd, None, Xy::new(500_000, 0), 51_429)
        );
        assert_eq!(
            (p[1].kind, p[1].drill, p[1].offset),
            (PadKind::Connect, None, Xy::new(-250_000, 500_000))
        );
        assert_eq!(
            (p[2].drill, p[2].offset),
            (
                Some(Drill {
                    w: 800_000,
                    h: 800_000,
                    oval: false
                }),
                Xy::default()
            )
        );
        // The pad stack's per-layer entries do not replace the front size.
        assert_eq!(p[2].size, (1_600_000, 1_600_000));
        assert_eq!(l.vias[0].size, 600_000);
        // Copper graphics: the footprint's in its frame, the board's with
        // its net; the zone on F.SilkS is not read, the F&B.Cu one is.
        assert_eq!(l.copper_graphics.len(), 2);
        assert_eq!(
            (
                l.copper_graphics[0].layer.as_str(),
                l.copper_graphics[0].net.as_deref(),
                l.copper_graphics[0].frame
            ),
            (
                "F.Cu",
                None,
                Some((Xy::new(10_000_000, 10_000_000), 51_429))
            )
        );
        assert_eq!(
            (
                l.copper_graphics[1].layer.as_str(),
                l.copper_graphics[1].net.as_deref(),
                l.copper_graphics[1].frame,
                l.copper_graphics[1].graphic.filled
            ),
            ("B.Cu", Some("GND"), None, true)
        );
        let fills: Vec<&str> = l.zones.iter().map(|z| z.layer.as_str()).collect();
        assert_eq!(fills, ["F.Cu", "B.Cu"]);
        // A drill with three sizes is refused.
        let bad = KINDS.replacen("(drill 0.8)", "(drill 0.8 0.9 1)", 1);
        let e = parse_layout(&bad, "k.kicad_pcb").unwrap_err();
        assert!(
            e.contains("pad \"3\": a drill with more than two sizes"),
            "{e}"
        );
    }

    /// ADR-017 Amendment 3, the view box: an Edge.Cuts item held by a
    /// footprint at an angle that is not a multiple of 90 degrees counts as
    /// the circle about the footprint's origin through the item's farthest
    /// local corner (no trigonometry), so the box can be larger than the
    /// exact one; at 90 degrees it is exact.
    #[test]
    fn view_box_of_a_turned_footprint_edge() {
        let at = |a: &str| {
            format!(
                r#"(kicad_pcb (version 20260206) (generator "pcbnew")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (footprint "x:slot" (layer "F.Cu") (at 10 10 {a})
    (property "Reference" "H1" (at 0 0 0) (layer "F.SilkS"))
    (fp_line (start 0 0) (end 3 4) (stroke (width 0.1) (type solid)) (layer "Edge.Cuts")))
)"#
            )
        };
        // At 45 degrees: the circle of radius |(3, 4)| = 5 mm about (10, 10),
        // plus the 1 mm margin.
        let l = parse_layout(&at("45"), "t.kicad_pcb").unwrap();
        assert_eq!(
            l.outline[0].frame,
            Some((Xy::new(10_000_000, 10_000_000), 45_000))
        );
        assert_eq!(view_box(&l), (4_000_000, 4_000_000, 12_000_000, 12_000_000));
        // At 90 degrees, exactly: (0, 0)..(3, 4) turned is (0, -3)..(4, 0).
        let l = parse_layout(&at("90"), "t.kicad_pcb").unwrap();
        assert_eq!(view_box(&l), (9_000_000, 6_000_000, 6_000_000, 5_000_000));
    }

    #[test]
    fn the_version_gate() {
        assert_eq!(check_pcb_version(PCB_KICAD10, "x"), Ok(None));
        assert_eq!(check_pcb_version(PCB_KICAD9, "x"), Ok(None));
        let e = check_pcb_version(PCB_KICAD10 + 1, "x").unwrap_err();
        assert!(e.contains("newer") && e.contains("amendment"), "{e}");
        let w = check_pcb_version(20230121, "x").unwrap().unwrap();
        assert!(w.contains("untested"), "{w}");
        assert!(check_pcb_version(PCB_KICAD6, "x").unwrap().is_some());
        let e = check_pcb_version(PCB_KICAD6 - 1, "x").unwrap_err();
        assert!(e.contains("older"), "{e}");
        let e = parse_layout("(kicad_pcb (version 20171130))", "old.kicad_pcb").unwrap_err();
        assert!(
            e.starts_with("old.kicad_pcb: layout version 20171130"),
            "{e}"
        );
        assert!(parse_layout("(kicad_sch (version 20250114))", "x").is_err());
    }
}
