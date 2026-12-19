//! Integer schematic geometry (ADR-017 D9): KiCad's internal unit, the
//! exact decimal millimetre, and the symbol transform.
//!
//! Every coordinate in a `.kicad_sch` file has at most four decimals of a
//! millimetre, which is KiCad's schematic internal unit of 100 nm, so the
//! drawing model holds integers only and every transform is exact. The
//! transform rules are KiCad's own, checked against the 9.0.9 and 10.0.8
//! tags: the instance angle selects a matrix
//! (`sch_io_kicad_sexpr_parser.cpp`, `case T_at` of the symbol parser), a
//! mirror is applied after it in sheet space (`SCH_SYMBOL::SetOrientation`,
//! `newTransform = temp x m_transform`), and a point is mapped as
//! `X = x1 x + y1 y`, `Y = x2 x + y2 y` (`TRANSFORM::TransformCoordinate`).

/// KiCad's internal unit: 1 = 100 nm = 1e-4 mm.
pub type Iu = i64;
pub const IU_PER_MM: Iu = 10_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pt {
    pub x: Iu,
    pub y: Iu,
}

impl Pt {
    pub const fn new(x: Iu, y: Iu) -> Pt {
        Pt { x, y }
    }
}

impl std::ops::Add for Pt {
    type Output = Pt;
    fn add(self, o: Pt) -> Pt {
        Pt::new(self.x + o.x, self.y + o.y)
    }
}

impl std::ops::Sub for Pt {
    type Output = Pt;
    fn sub(self, o: Pt) -> Pt {
        Pt::new(self.x - o.x, self.y - o.y)
    }
}

/// The largest magnitude `parse_mm` accepts: 1 km, far beyond any sheet,
/// so that sums and products of coordinates stay far from overflow.
const MAX_IU: i64 = 1_000_000 * IU_PER_MM;

/// An exact decimal millimetre ("43.18", "-2.54", "0") as `Iu`; more than
/// four decimals, an exponent or anything not a decimal is an error.
pub fn parse_mm(s: &str) -> Result<Iu, String> {
    let bad = || format!("{s:?} is not a decimal millimetre with at most four decimals");
    let (neg, body) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let (int, frac) = match body.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (body, None),
    };
    if !int.bytes().all(|c| c.is_ascii_digit()) {
        return Err(bad());
    }
    let frac = match frac {
        Some(f) => {
            if f.is_empty() || !f.bytes().all(|c| c.is_ascii_digit()) {
                return Err(bad());
            }
            if f.len() > 4 {
                return Err(format!(
                    "{s:?} has more than four decimals of a millimetre (KiCad's unit is 100 nm)"
                ));
            }
            f
        }
        None => "",
    };
    if int.is_empty() && frac.is_empty() {
        return Err(bad());
    }
    // Leading zeros are fine; the length bound keeps the parse in range.
    let int_trim = int.trim_start_matches('0');
    if int_trim.len() > 7 {
        return Err(format!("{s:?} is out of range"));
    }
    let i: i64 = if int_trim.is_empty() {
        0
    } else {
        int_trim.parse().map_err(|_| bad())?
    };
    let mut f: i64 = 0;
    for k in 0..4 {
        f *= 10;
        if let Some(d) = frac.as_bytes().get(k) {
            f += i64::from(d - b'0');
        }
    }
    let v = i * IU_PER_MM + f;
    if v > MAX_IU {
        return Err(format!("{s:?} is out of range"));
    }
    Ok(if neg { -v } else { v })
}

/// `Iu` as the shortest exact decimal millimetre ("43.18").
pub fn fmt_mm(v: Iu) -> String {
    let neg = v < 0;
    let a = v.unsigned_abs();
    let unit = IU_PER_MM as u64;
    let (i, f) = (a / unit, a % unit);
    let mut s = String::new();
    if neg {
        s.push('-');
    }
    s.push_str(&i.to_string());
    if f != 0 {
        let digits = format!("{f:04}");
        s.push('.');
        s.push_str(digits.trim_end_matches('0'));
    }
    s
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mirror {
    None,
    X,
    Y,
}

/// A symbol transform (KiCad's TRANSFORM): X = x1 x + y1 y, Y = x2 x + y2 y.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Xf {
    pub x1: i8,
    pub y1: i8,
    pub x2: i8,
    pub y2: i8,
}

impl Xf {
    pub const IDENTITY: Xf = Xf {
        x1: 1,
        y1: 0,
        x2: 0,
        y2: 1,
    };

    /// The instance's `(at x y angle)` and `(mirror ..)`: rotation first,
    /// then the mirror in sheet space. `angle_deg` is 0, 90, 180 or 270.
    pub fn from_at(angle_deg: i32, mirror: Mirror) -> Result<Xf, String> {
        let rot = match angle_deg {
            0 => Xf::IDENTITY,
            90 => Xf {
                x1: 0,
                y1: 1,
                x2: -1,
                y2: 0,
            },
            180 => Xf {
                x1: -1,
                y1: 0,
                x2: 0,
                y2: -1,
            },
            270 => Xf {
                x1: 0,
                y1: -1,
                x2: 1,
                y2: 0,
            },
            a => {
                return Err(format!(
                    "symbol orientation {a} is not 0, 90, 180 or 270 degrees"
                ))
            }
        };
        Ok(match mirror {
            Mirror::None => rot,
            // (mirror x) negates Y after the rotation, (mirror y) negates X.
            Mirror::X => Xf {
                x1: 1,
                y1: 0,
                x2: 0,
                y2: -1,
            }
            .compose(&rot),
            Mirror::Y => Xf {
                x1: -1,
                y1: 0,
                x2: 0,
                y2: 1,
            }
            .compose(&rot),
        })
    }

    pub fn apply(&self, p: Pt) -> Pt {
        Pt {
            x: Iu::from(self.x1) * p.x + Iu::from(self.y1) * p.y,
            y: Iu::from(self.x2) * p.x + Iu::from(self.y2) * p.y,
        }
    }

    /// `self` after `inner`.
    pub fn compose(&self, inner: &Xf) -> Xf {
        Xf {
            x1: self.x1 * inner.x1 + self.y1 * inner.x2,
            y1: self.x1 * inner.y1 + self.y1 * inner.y2,
            x2: self.x2 * inner.x1 + self.y2 * inner.x2,
            y2: self.x2 * inner.y1 + self.y2 * inner.y2,
        }
    }
}

/// A library pin's direction (body end from the connection point), in
/// the library's Y-down coordinates after the Y negation: 0 -> (1, 0),
/// 90 -> (0, -1), 180 -> (-1, 0), 270 -> (0, 1).
pub fn pin_dir(angle_deg: i32) -> Result<Pt, String> {
    match angle_deg {
        0 => Ok(Pt::new(1, 0)),
        90 => Ok(Pt::new(0, -1)),
        180 => Ok(Pt::new(-1, 0)),
        270 => Ok(Pt::new(0, 1)),
        a => Err(format!(
            "pin orientation {a} is not 0, 90, 180 or 270 degrees"
        )),
    }
}

/// An angle in whole degrees from a file token ("90", "90.0", "-90"),
/// normalised to 0..360. A fractional angle is an error.
pub(crate) fn parse_angle(s: &str) -> Result<i32, String> {
    // Degrees are written like millimetres; reuse the exact parser.
    let v = parse_mm(s).map_err(|_| format!("{s:?} is not an angle in degrees"))?;
    if v % IU_PER_MM != 0 {
        return Err(format!("{s:?} is not a whole number of degrees"));
    }
    let d = (v / IU_PER_MM) % 360;
    let d = if d < 0 { d + 360 } else { d };
    Ok(d as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_mm_exact_values_and_refusals() {
        assert_eq!(parse_mm("43.18"), Ok(431_800));
        assert_eq!(parse_mm("-2.54"), Ok(-25_400));
        assert_eq!(parse_mm("0"), Ok(0));
        assert_eq!(parse_mm("-0"), Ok(0));
        assert_eq!(parse_mm("1.27"), Ok(12_700));
        assert_eq!(parse_mm("0.0001"), Ok(1));
        assert_eq!(parse_mm("115.062"), Ok(1_150_620));
        assert_eq!(parse_mm("39.9284"), Ok(399_284));
        assert_eq!(parse_mm(".5"), Ok(5_000));
        assert_eq!(parse_mm("+3"), Ok(30_000));
        assert_eq!(parse_mm("007.10"), Ok(71_000));
        // More than four decimals, exponents and anything else.
        assert!(parse_mm("0.00001").unwrap_err().contains("four decimals"));
        assert!(parse_mm("1.23456").is_err());
        assert!(parse_mm("1e3").is_err());
        assert!(parse_mm("1.0e-3").is_err());
        assert!(parse_mm("").is_err());
        assert!(parse_mm("-").is_err());
        assert!(parse_mm(".").is_err());
        assert!(parse_mm("1.").is_err());
        assert!(parse_mm("1,5").is_err());
        assert!(parse_mm(" 1").is_err());
        assert!(parse_mm("nan").is_err());
        assert!(parse_mm("--1").is_err());
        assert!(parse_mm("99999999999999999999").is_err());
    }

    #[test]
    fn fmt_mm_is_the_shortest_exact_decimal() {
        assert_eq!(fmt_mm(431_800), "43.18");
        assert_eq!(fmt_mm(-25_400), "-2.54");
        assert_eq!(fmt_mm(0), "0");
        assert_eq!(fmt_mm(1), "0.0001");
        assert_eq!(fmt_mm(-1), "-0.0001");
        assert_eq!(fmt_mm(10_000), "1");
        assert_eq!(fmt_mm(4_200_000), "420");
        assert_eq!(fmt_mm(1_150_620), "115.062");
        for s in [
            "43.18", "-2.54", "0", "0.0001", "420", "-115.062", "39.9284",
        ] {
            assert_eq!(fmt_mm(parse_mm(s).unwrap()), s);
        }
    }

    /// KiCad's `SCH_SYMBOL::SetOrientation` composition, written out: the
    /// new transform is `temp x old`, entry by entry as in its source.
    fn kicad_set_orientation(old: Xf, temp: Xf) -> Xf {
        Xf {
            x1: old.x1 * temp.x1 + old.x2 * temp.y1,
            y1: old.y1 * temp.x1 + old.y2 * temp.y1,
            x2: old.x1 * temp.x2 + old.x2 * temp.y2,
            y2: old.y1 * temp.x2 + old.y2 * temp.y2,
        }
    }

    #[test]
    fn transforms_match_kicad() {
        let rot = [
            (0, Xf::IDENTITY),
            (
                90,
                Xf {
                    x1: 0,
                    y1: 1,
                    x2: -1,
                    y2: 0,
                },
            ),
            (
                180,
                Xf {
                    x1: -1,
                    y1: 0,
                    x2: 0,
                    y2: -1,
                },
            ),
            (
                270,
                Xf {
                    x1: 0,
                    y1: -1,
                    x2: 1,
                    y2: 0,
                },
            ),
        ];
        let mx = Xf {
            x1: 1,
            y1: 0,
            x2: 0,
            y2: -1,
        };
        let my = Xf {
            x1: -1,
            y1: 0,
            x2: 0,
            y2: 1,
        };
        for (a, r) in rot {
            assert_eq!(Xf::from_at(a, Mirror::None).unwrap(), r);
            assert_eq!(
                Xf::from_at(a, Mirror::X).unwrap(),
                kicad_set_orientation(r, mx),
                "{a} x"
            );
            assert_eq!(
                Xf::from_at(a, Mirror::Y).unwrap(),
                kicad_set_orientation(r, my),
                "{a} y"
            );
        }
        // The literal matrices of the twelve orientations.
        let lit = |x1, y1, x2, y2| Xf { x1, y1, x2, y2 };
        let want = [
            (0, Mirror::None, lit(1, 0, 0, 1)),
            (0, Mirror::X, lit(1, 0, 0, -1)),
            (0, Mirror::Y, lit(-1, 0, 0, 1)),
            (90, Mirror::None, lit(0, 1, -1, 0)),
            (90, Mirror::X, lit(0, 1, 1, 0)),
            (90, Mirror::Y, lit(0, -1, -1, 0)),
            (180, Mirror::None, lit(-1, 0, 0, -1)),
            (180, Mirror::X, lit(-1, 0, 0, 1)),
            (180, Mirror::Y, lit(1, 0, 0, -1)),
            (270, Mirror::None, lit(0, -1, 1, 0)),
            (270, Mirror::X, lit(0, -1, -1, 0)),
            (270, Mirror::Y, lit(0, 1, 1, 0)),
        ];
        for (a, m, x) in want {
            assert_eq!(Xf::from_at(a, m).unwrap(), x, "{a} {m:?}");
        }
        // Mirroring both ways equals a 180 degree rotation.
        assert_eq!(
            my.compose(&mx.compose(&Xf::IDENTITY)),
            Xf::from_at(180, Mirror::None).unwrap()
        );
        assert!(Xf::from_at(45, Mirror::None).is_err());
        assert!(Xf::from_at(-90, Mirror::None).is_err());
    }

    #[test]
    fn apply_and_compose() {
        let r90 = Xf::from_at(90, Mirror::None).unwrap();
        // U40's VCC pin: library (-12.7, 3.81) -> Y negated (-12.7, -3.81).
        let p = Pt::new(-127_000, -38_100);
        assert_eq!(Xf::IDENTITY.apply(p), p);
        assert_eq!(r90.apply(Pt::new(10, 0)), Pt::new(0, -10));
        assert_eq!(r90.apply(Pt::new(0, 10)), Pt::new(10, 0));
        // Four quarter turns are the identity; compose agrees with apply.
        let mut x = Xf::IDENTITY;
        for _ in 0..4 {
            x = r90.compose(&x);
        }
        assert_eq!(x, Xf::IDENTITY);
        for a in [0, 90, 180, 270] {
            for m in [Mirror::None, Mirror::X, Mirror::Y] {
                let o = Xf::from_at(a, m).unwrap();
                let i = Xf::from_at(90, Mirror::X).unwrap();
                assert_eq!(o.compose(&i).apply(p), o.apply(i.apply(p)));
            }
        }
    }

    #[test]
    fn pin_directions() {
        assert_eq!(pin_dir(0), Ok(Pt::new(1, 0)));
        assert_eq!(pin_dir(90), Ok(Pt::new(0, -1)));
        assert_eq!(pin_dir(180), Ok(Pt::new(-1, 0)));
        assert_eq!(pin_dir(270), Ok(Pt::new(0, 1)));
        assert!(pin_dir(45).is_err());
    }

    #[test]
    fn angles() {
        assert_eq!(parse_angle("0"), Ok(0));
        assert_eq!(parse_angle("90"), Ok(90));
        assert_eq!(parse_angle("90.0"), Ok(90));
        assert_eq!(parse_angle("-90"), Ok(270));
        assert_eq!(parse_angle("450"), Ok(90));
        assert!(parse_angle("12.5").is_err());
        assert!(parse_angle("x").is_err());
    }
}
