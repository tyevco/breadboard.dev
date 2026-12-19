//! The layout reader, its cross-check and its SVGs (ADR-017 Amendment 3,
//! gate G1) on the hand-written fixtures and the two vendored layouts.
//!
//! `Parts` and the board's nets are built here from `netlist::parse` of
//! the vendored `.net` files, as in `tests/schematic.rs`; `bb` builds them
//! from `board.bbm`, which gives the same pins and nets for a single
//! board. The SVG goldens are `tests/golden/pcb/dms-main.sha256` and
//! `dms-base.sha256`, one line per view; `BB_PCB_GOLDEN_UPDATE=1` rewrites
//! both instead of comparing (`make pcb-golden-update`), and
//! `BB_PCB_SVG_OUT=<dir>` also writes the SVGs there for review (a relative
//! `<dir>` is taken from the repository root, not from `importers/kicad`,
//! where cargo runs this test).
//!
//! The copper self-check computes, in `f64` and in this test only, each
//! pad's board position with KiCad's `RotatePoint` and checks every track
//! end against the pads, vias and other tracks. It gates the two facts the
//! renderer relies on: a pad's position is in its footprint's frame and
//! its angle is the board's, and a back footprint is stored already
//! flipped. Two negative controls (the rotation's sign flipped, the back
//! side mirrored again) must fail it.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use bb_kicad::check::{PartPins, Parts};
use bb_kicad::netlist;
use bb_kicad::pcb::{
    check_pcb_version, cross_check_pcb, pad_id, parse_layout, read_layout, render_layout, view_box,
    Layout, PadKind, PadShape, PcbAnnot, PolyPt, Shape, Side, Track, Xy,
};
use bb_kicad::svg::pin_id;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture(name: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/pcb")
        .join(name);
    std::fs::read_to_string(p).unwrap()
}

fn kicad(board: &str) -> PathBuf {
    repo().join("examples/dial-me-spinner/kicad").join(board)
}

/// The layout as the dial-me-spinner project names it (relative to
/// `examples/dial-me-spinner`), so the SVGs equal those `bb` serves.
fn label(board: &str) -> String {
    format!("kicad/{board}/dial-me-spinner-{board}.kicad_pcb")
}

/// A single board's net names: PCB names are board names.
fn ident(n: &str) -> String {
    n.to_string()
}

/// A vendored layout, read once per test binary.
fn layout(board: &str) -> &'static Layout {
    static MAIN: OnceLock<Layout> = OnceLock::new();
    static BASE: OnceLock<Layout> = OnceLock::new();
    let cell = match board {
        "main" => &MAIN,
        "base" => &BASE,
        _ => panic!("no board {board}"),
    };
    cell.get_or_init(|| {
        let path = kicad(board).join(format!("dial-me-spinner-{board}.kicad_pcb"));
        read_layout(&path, &label(board)).unwrap()
    })
}

/// `Parts` and the nets from the vendored netlist, read once per test
/// binary: every libpart pin of every component, with the net of its node
/// (`None` when it has none).
fn parts_nets(board: &str) -> &'static (Parts, BTreeSet<String>) {
    static MAIN: OnceLock<(Parts, BTreeSet<String>)> = OnceLock::new();
    static BASE: OnceLock<(Parts, BTreeSet<String>)> = OnceLock::new();
    let cell = match board {
        "main" => &MAIN,
        "base" => &BASE,
        _ => panic!("no board {board}"),
    };
    cell.get_or_init(|| {
        let path = kicad(board).join(format!("dial-me-spinner-{board}.net"));
        let n = netlist::parse(&std::fs::read_to_string(&path).unwrap(), "net").unwrap();
        let mut node_net: BTreeMap<(String, String), String> = BTreeMap::new();
        for net in &n.nets {
            for (r, p) in &net.nodes {
                node_net.insert((r.clone(), p.clone()), net.name.clone());
            }
        }
        let mut out = Parts::new();
        for c in &n.components {
            let mut pins = BTreeMap::new();
            for lp in &n.libparts[&(c.lib.clone(), c.part.clone())] {
                let net = node_net.get(&(c.reference.clone(), lp.number.clone()));
                pins.insert(lp.number.clone(), net.cloned());
            }
            out.insert(
                c.reference.clone(),
                PartPins {
                    sheet: c.sheet.clone(),
                    pins,
                },
            );
        }
        let nets = n.nets.iter().map(|x| x.name.clone()).collect();
        (out, nets)
    })
}

/// The copper layers a layer list names, as indices into `copper`.
fn copper_of(layers: &[String], copper: &[String]) -> Vec<usize> {
    (0..copper.len())
        .filter(|&i| {
            layers.iter().any(|n| {
                n == "*.Cu"
                    || *n == copper[i]
                    || (n == "F&B.Cu" && (copper[i] == "F.Cu" || copper[i] == "B.Cu"))
            })
        })
        .collect()
}

/// The `data-layer` of every layer group, in order.
fn layers_of(svg: &str) -> Vec<&str> {
    let open = "<g class=\"layer\" data-layer=\"";
    svg.match_indices(open)
        .map(|(i, _)| {
            let r = &svg[i + open.len()..];
            &r[..r.find('"').unwrap()]
        })
        .collect()
}

/// The `data-layer` of the layer group that holds `needle`.
fn layer_of<'a>(svg: &'a str, needle: &str) -> &'a str {
    let i = svg
        .find(needle)
        .unwrap_or_else(|| panic!("{needle} is not in the SVG"));
    let open = "<g class=\"layer\" data-layer=\"";
    let j = svg[..i].rfind(open).expect("inside a layer group") + open.len();
    &svg[j..j + svg[j..].find('"').unwrap()]
}

/// Each layer group's `data-layer` and its text, from its opening tag to
/// the next group's (the groups are not nested).
fn groups_of(svg: &str) -> Vec<(&str, &str)> {
    let open = "<g class=\"layer\" data-layer=\"";
    let at: Vec<usize> = svg.match_indices(open).map(|(i, _)| i).collect();
    at.iter()
        .enumerate()
        .map(|(k, &i)| {
            let r = &svg[i + open.len()..];
            let end = at.get(k + 1).copied().unwrap_or(svg.len());
            (&r[..r.find('"').unwrap()], &svg[i..end])
        })
        .collect()
}

/// Each pad group's `id` and `data-pin`, in order.
fn pads_of(svg: &str) -> Vec<(&str, &str)> {
    let open = "<g class=\"pad\" id=\"";
    let pin = "data-pin=\"";
    svg.match_indices(open)
        .map(|(i, _)| {
            let rest = &svg[i + open.len()..];
            let id = &rest[..rest.find('"').unwrap()];
            let at = rest.find(pin).unwrap() + pin.len();
            (id, &rest[at..at + rest[at..].find('"').unwrap()])
        })
        .collect()
}

// ---------------------------------------------------------------------------
// The hand-written fixtures.

/// The fixture's parts: U1-U11 and SW1, pin 1 on /A or /B, pin 2 on GND,
/// and U11's pin 3 on /A. H1 (a mounting hole) is not a part, nor is U11's
/// unplated pad "" (no net).
fn fixture_parts() -> Parts {
    let mut p = Parts::new();
    for (r, n1) in [
        ("U1", "/A"),
        ("U2", "/A"),
        ("U3", "/B"),
        ("U4", "/B"),
        ("U5", "/A"),
        ("U6", "/A"),
        ("U7", "/A"),
        ("U8", "/B"),
        ("U9", "/B"),
        ("U10", "/A"),
        ("U11", "/A"),
        ("SW1", "/A"),
    ] {
        let mut pins = BTreeMap::new();
        pins.insert("1".to_string(), Some(n1.to_string()));
        pins.insert("2".to_string(), Some("GND".to_string()));
        p.insert(
            r.to_string(),
            PartPins {
                sheet: "/".to_string(),
                pins,
            },
        );
    }
    p.get_mut("U11")
        .unwrap()
        .pins
        .insert("3".to_string(), Some("/A".to_string()));
    p
}

fn fixture_nets() -> BTreeSet<String> {
    ["/A", "/B", "GND"].into_iter().map(String::from).collect()
}

#[test]
fn fixture_reads() {
    let l = parse_layout(&fixture("orient.kicad_pcb"), "orient.kicad_pcb").unwrap();
    assert_eq!(l.file, "orient.kicad_pcb");
    assert_eq!(l.version, 20260206);
    assert_eq!(l.copper, ["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"]);
    let refs: Vec<&str> = l.footprints.iter().map(|f| f.reference.as_str()).collect();
    assert_eq!(
        refs,
        ["U1", "U2", "U3", "U4", "U5", "U6", "U7", "U8", "U9", "U10", "SW1", "H1", "U11"]
    );
    let pads: usize = l.footprints.iter().map(|f| f.pads.len()).sum();
    assert_eq!(pads, 30);
    assert_eq!(
        (
            l.tracks.len(),
            l.vias.len(),
            l.zones.len(),
            l.outline.len(),
            l.fab.len(),
            l.copper_graphics.len()
        ),
        (5, 1, 2, 2, 1, 4)
    );
    // Each angle on each side, as written.
    let side_angle: Vec<(bool, i64)> = l.footprints[..10]
        .iter()
        .map(|f| (f.back, f.angle))
        .collect();
    assert_eq!(
        side_angle,
        [
            (false, 0),
            (false, 90_000),
            (false, 180_000),
            (false, 270_000),
            (false, -165_000),
            (true, 0),
            (true, 90_000),
            (true, 180_000),
            (true, 270_000),
            (true, -165_000)
        ]
    );
    assert_eq!(l.footprints[0].at, Xy::new(10_000_000, 10_000_000));
    assert_eq!(l.footprints[5].pads[0].at, Xy::new(-1_000_000, -500_000));
    // Every pad shape and type.
    let kinds: BTreeSet<String> = l
        .footprints
        .iter()
        .flat_map(|f| f.pads.iter().map(|p| format!("{:?} {:?}", p.kind, p.shape)))
        .collect();
    for want in [
        "Smd Rect",
        "Smd RoundRect",
        "Smd Circle",
        "Smd Oval",
        "Smd Trapezoid",
        "Smd Custom",
        "ThruHole Circle",
        "ThruHole Oval",
        "ThruHole Rect",
        "NpThruHole Circle",
        "Connect Circle",
    ] {
        assert!(kinds.contains(want), "{want}: {kinds:?}");
    }
    let u3 = &l.footprints[2];
    assert_eq!(
        (u3.pads[1].kind, u3.pads[1].shape, u3.pads[1].angle),
        (PadKind::ThruHole, PadShape::Oval, 270_000)
    );
    let d = u3.pads[1].drill.unwrap();
    assert_eq!((d.w, d.h, d.oval), (1_000_000, 1_300_000, true));
    assert_eq!(u3.pads[1].offset, Xy::default());
    // `(drill 1 (offset 0.1 0))`: the hole, and the copper's offset.
    let u8_2 = &l.footprints[7].pads[1];
    assert_eq!(
        (u8_2.drill.map(|d| (d.w, d.h, d.oval)), u8_2.offset),
        (Some((1_000_000, 1_000_000, false)), Xy::new(100_000, 0))
    );
    // U11: a footprint at KiCad's drifted 39.99999553 degrees (40), a
    // connect pad, an SMD pad with `(drill (offset 0.2 0))` (no hole,
    // the copper's offset), a through-hole pad with a pad stack, and an
    // unplated pad on `F&B.Cu`.
    let u11 = &l.footprints[12];
    assert_eq!(
        (u11.reference.as_str(), u11.back, u11.at, u11.angle),
        ("U11", false, Xy::new(40_000_000, 20_000_000), 40_000)
    );
    assert!(u11.pads.iter().all(|p| p.angle == 40_000));
    let p = &u11.pads;
    assert_eq!(
        (p[0].kind, p[0].shape, p[0].drill, p[0].offset),
        (PadKind::Connect, PadShape::Circle, None, Xy::default())
    );
    assert_eq!(
        (p[1].kind, p[1].drill, p[1].offset),
        (PadKind::Smd, None, Xy::new(200_000, 0))
    );
    assert_eq!(
        (p[2].kind, p[2].size, p[2].drill.map(|d| d.w)),
        (PadKind::ThruHole, (1_200_000, 1_200_000), Some(700_000))
    );
    assert_eq!(
        (p[3].kind, p[3].net.as_deref()),
        (PadKind::NpThruHole, None)
    );
    assert_eq!(p[3].layers, ["F&B.Cu", "*.Mask"]);
    let u5 = &l.footprints[4];
    assert!(u5.pads[1].anchor_circle);
    assert_eq!(u5.pads[0].angle, 195_000);
    assert_eq!(l.footprints[3].pads[1].rratio_e16, 1_500_000_000_000_000);
    // Nets in KiCad 10's form; pads without one.
    assert_eq!(l.footprints[0].pads[0].net.as_deref(), Some("/A"));
    assert_eq!(l.footprints[0].pads[2].net, None);
    assert_eq!(l.footprints[11].pads[0].net, None);
    // The arc track, the via, the zone fills (the keepout skipped), the
    // second with an arc in its points.
    assert_eq!(l.tracks[1].mid, Some(Xy::new(12_500_000, 12_000_000)));
    assert_eq!(l.vias[0].layers, ["F.Cu", "B.Cu"]);
    assert_eq!(
        (l.zones[0].layer.as_str(), l.zones[0].net.as_deref()),
        ("F.Cu", Some("GND"))
    );
    assert_eq!(
        (l.zones[1].layer.as_str(), l.zones[1].net.as_deref()),
        ("B.Cu", Some("GND"))
    );
    assert_eq!(
        l.zones[1].pts,
        [
            PolyPt::Xy(Xy::new(52_000_000, 34_000_000)),
            PolyPt::Arc {
                a: Xy::new(56_000_000, 34_000_000),
                m: Xy::new(57_000_000, 36_000_000),
                b: Xy::new(56_000_000, 38_000_000)
            },
            PolyPt::Xy(Xy::new(52_000_000, 38_000_000)),
        ]
    );
    // Copper graphics: U11's line on F.Cu in its frame, without a net; the
    // board's polygon on B.Cu, filled, with its net and an arc.
    let g = &l.copper_graphics;
    assert_eq!(
        (g[0].layer.as_str(), g[0].net.as_deref(), g[0].frame),
        (
            "F.Cu",
            None,
            Some((Xy::new(40_000_000, 20_000_000), 40_000))
        )
    );
    assert_eq!(
        (
            g[1].layer.as_str(),
            g[1].net.as_deref(),
            g[1].frame,
            g[1].graphic.filled
        ),
        ("B.Cu", Some("GND"), None, true)
    );
    assert!(
        matches!(&g[1].graphic.shape, Shape::Poly { pts } if matches!(pts[1], PolyPt::Arc { .. })),
        "{:?}",
        g[1].graphic.shape
    );
    // KiCad 9 and 10's solder-mask openings, `(layers "F.Cu" "F.Mask")`
    // in place of `(layer ..)`: the track and the copper polygon are on
    // their copper layer, with their nets. KiCad 10's rounded rectangle
    // keeps its radius, and its hatched fill is filled (and counted).
    let t = &l.tracks[4];
    assert_eq!(
        (t.layer.as_str(), t.net.as_deref(), t.start, t.end),
        (
            "F.Cu",
            Some("/A"),
            Xy::new(12_000_000, 36_000_000),
            Xy::new(18_000_000, 36_000_000)
        )
    );
    assert_eq!(
        (
            g[2].layer.as_str(),
            g[2].net.as_deref(),
            g[2].graphic.filled
        ),
        ("B.Cu", Some("GND"), true)
    );
    assert_eq!(
        (
            g[3].layer.as_str(),
            g[3].net.as_deref(),
            g[3].graphic.filled,
            &g[3].graphic.shape
        ),
        (
            "F.Cu",
            Some("GND"),
            true,
            &Shape::Rect {
                a: Xy::new(26_000_000, 35_000_000),
                b: Xy::new(30_000_000, 37_000_000),
                r: 500_000
            }
        )
    );
    assert!(matches!(
        l.outline[1].graphic.shape,
        Shape::Rect { r: 1_000_000, .. }
    ));
    // A radius above half the shorter side is KiCad's clamp, half of it.
    let big = fixture("orient.kicad_pcb").replacen("(radius 0.5)", "(radius 5)", 1);
    let lb = parse_layout(&big, "orient.kicad_pcb").unwrap();
    assert!(matches!(
        lb.copper_graphics[3].graphic.shape,
        Shape::Rect { r: 1_000_000, .. }
    ));
    // The footprint's Edge.Cuts circle keeps its frame; the board's has
    // none.
    assert_eq!(
        l.outline[0].frame,
        Some((Xy::new(55_000_000, 20_000_000), 0))
    );
    assert_eq!(l.outline[1].frame, None);
    assert!(l.fab[0].back);
    assert_eq!(
        view_box(&l),
        (-1_000_000, -1_000_000, 62_000_000, 42_000_000)
    );
    // One line per kind not drawn, with its count: U11's pad stack and the
    // via's are one kind; the groups and the generated item are none.
    assert_eq!(
        l.warnings,
        [
            "not drawn: 1 board texts",
            "not drawn: 1 chamfered pads (drawn without their chamfers)",
            "not drawn: 1 custom pads (their anchor shape is drawn)",
            "not drawn: 1 footprint texts",
            "not drawn: 1 hatched fills (drawn solid)",
            "not drawn: 2 pad stacks (pads and vias drawn with their front shape)",
            "not drawn: 1 silkscreen items",
            "not drawn: 1 trapezoid pads (drawn as rectangles)",
        ]
    );
}

#[test]
fn kicad9_net_forms() {
    let l = parse_layout(&fixture("orient9.kicad_pcb"), "orient9.kicad_pcb").unwrap();
    assert_eq!(l.version, 20241229);
    assert!(l.warnings.is_empty(), "{:?}", l.warnings);
    assert_eq!(l.copper, ["F.Cu", "B.Cu"]);
    // `(net 2 "/A")` on pads, `(net 2)` on tracks and vias, `(net 1)
    // (net_name "GND")` on a zone.
    let pad_nets: Vec<Option<&str>> = l
        .footprints
        .iter()
        .flat_map(|f| f.pads.iter().map(|p| p.net.as_deref()))
        .collect();
    assert_eq!(pad_nets, [Some("/A"), Some("GND"), Some("/A"), Some("GND")]);
    assert!(l.tracks.iter().all(|t| t.net.as_deref() == Some("/A")));
    assert_eq!(l.vias[0].net.as_deref(), Some("/A"));
    assert_eq!(l.zones[0].net.as_deref(), Some("GND"));
    // The cross-check and the drawing work as for KiCad 10's form.
    let mut parts = Parts::new();
    for r in ["R1", "R2"] {
        let mut pins = BTreeMap::new();
        pins.insert("1".to_string(), Some("/A".to_string()));
        pins.insert("2".to_string(), Some("GND".to_string()));
        parts.insert(
            r.to_string(),
            PartPins {
                sheet: "/".to_string(),
                pins,
            },
        );
    }
    let nets: BTreeSet<String> = ["/A", "GND"].into_iter().map(String::from).collect();
    let annot = PcbAnnot {
        board: "k9",
        parts: &parts,
        qualify: &ident,
        nets: &nets,
    };
    let c = cross_check_pcb(&l, &annot);
    assert!(
        c.drawable() && c.extra_footprints.is_empty() && c.warnings.is_empty(),
        "{c:?}"
    );
    let top = render_layout(&l, Side::Top, &annot);
    assert!(
        top.contains(
            "<path class=\"trk\" data-net=\"/A\" d=\"M10 10.775L10 15\" fill=\"none\" \
             stroke-width=\"0.25\"/>\n"
        ),
        "{top}"
    );
    assert!(top.contains("<path class=\"zone\" data-net=\"GND\" d=\"M1 17L29 17L29 19L1 19Z\"/>\n"));
    assert!(top.contains("id=\"d-k9-R2-1\" data-pin=\"p-k9-R2-1\" data-net=\"/A\""));
}

/// A no-connect pin's second and later pads (KiCad 9 and 10): KiCad's
/// netlist updater names their nets `<net>_1`, `<net>_2`, ..., which no
/// netlist has. On a pad whose `pintype` says `no_connect`, such a net is
/// its pin's net: J1's two mounting pads "MP" of one pin, J2's stacked pin
/// on pads 1-3. A no-connect pad on a net that is itself a board net
/// (J3's "/B_1") keeps it. Without the pin type the suffix is a problem.
#[test]
fn no_connect_pads_keep_their_pins_net() {
    let text = fixture("noconnect.kicad_pcb");
    let l = parse_layout(&text, "noconnect.kicad_pcb").unwrap();
    let mp = "unconnected-(J1-MountPin-PadMP)";
    let nc = "unconnected-(J2-NC-Pad1)";
    let p = &l.footprints[0].pads;
    assert_eq!(
        p.iter().map(|x| x.no_connect).collect::<Vec<_>>(),
        [false, true, true]
    );
    let mut parts = Parts::new();
    let mut part = |r: &str, pins: &[(&str, &str)]| {
        parts.insert(
            r.to_string(),
            PartPins {
                sheet: "/".to_string(),
                pins: pins
                    .iter()
                    .map(|(k, n)| (k.to_string(), Some(n.to_string())))
                    .collect(),
            },
        );
    };
    part("J1", &[("1", "/A"), ("MP", mp)]);
    part("J2", &[("1", nc), ("2", nc), ("3", nc)]);
    part("J3", &[("1", "/B_1")]);
    let nets: BTreeSet<String> = ["/A", "/B", "/B_1", mp, nc]
        .into_iter()
        .map(String::from)
        .collect();
    let annot = PcbAnnot {
        board: "nc",
        parts: &parts,
        qualify: &ident,
        nets: &nets,
    };
    let c = cross_check_pcb(&l, &annot);
    assert!(
        c.problems.is_empty() && c.warnings.is_empty(),
        "{:?} {:?}",
        c.problems,
        c.warnings
    );
    // The second pad's data-net is its pin's board net.
    let top = render_layout(&l, Side::Top, &annot);
    let ids: Vec<(&str, &str)> = pads_of(&top);
    assert_eq!(ids.len(), 7);
    for (id, net) in [
        ("d-nc-J1-MP-0", mp),
        ("d-nc-J1-MP-1", mp),
        ("d-nc-J2-1", nc),
        ("d-nc-J2-2", nc),
        ("d-nc-J2-3", nc),
        ("d-nc-J3-1", "/B_1"),
    ] {
        let want = format!("id=\"{id}\" data-pin=\"{}\" data-net=\"{net}\"", {
            let (r, k) = id[5..].split_once('-').unwrap();
            pin_id("nc", r, k.split('-').next().unwrap())
        });
        assert!(top.contains(&want), "{want}\n{top}");
    }
    // In a project of several boards the rule works on board names.
    let q = |n: &str| format!("a:{n}");
    let qnets: BTreeSet<String> = nets.iter().map(|n| q(n)).collect();
    let mut qparts = parts.clone();
    for pp in qparts.values_mut() {
        for n in pp.pins.values_mut() {
            *n = n.as_deref().map(q);
        }
    }
    let qa = PcbAnnot {
        board: "a",
        parts: &qparts,
        qualify: &q,
        nets: &qnets,
    };
    let c = cross_check_pcb(&l, &qa);
    assert!(c.problems.is_empty() && c.warnings.is_empty(), "{c:?}");
    // The negative control: the same `_1` without a no-connect pin type.
    let plain = text.replacen(
        "(net \"unconnected-(J1-MountPin-PadMP)_1\")\n\t\t\t(pinfunction \"MountPin\")\n\t\t\t(pintype \"passive+no_connect\")",
        "(net \"unconnected-(J1-MountPin-PadMP)_1\")\n\t\t\t(pinfunction \"MountPin\")\n\t\t\t(pintype \"passive\")",
        1,
    );
    assert_ne!(plain, text);
    let l2 = parse_layout(&plain, "noconnect.kicad_pcb").unwrap();
    let c = cross_check_pcb(&l2, &annot);
    assert_eq!(
        c.problems,
        [format!(
            "J1 pad MP: its net \"{mp}_1\" is not its pin's net \"{mp}\""
        )]
    );
    assert_eq!(
        c.warnings,
        [format!(
            "copper net \"{mp}_1\" is not a board net (1 items)"
        )]
    );
    // A suffix of a name that is no board net is not one either.
    let other = text.replacen(&format!("{nc}_2"), "unconnected-(J9-X-Pad1)_2", 1);
    let c = cross_check_pcb(
        &parse_layout(&other, "noconnect.kicad_pcb").unwrap(),
        &annot,
    );
    assert_eq!(
        c.problems,
        [format!(
            "J2 pad 3: its net \"unconnected-(J9-X-Pad1)_2\" is not its pin's net \"{nc}\""
        )]
    );
}

/// Without an Edge.Cuts item the view box is the copper items' box plus
/// 1 mm: orient9 without its outline rectangle. The tracks and the via
/// with their widths, the zone fill (1..29, 17..19 mm), and each footprint
/// as the circle about its origin that holds its pads: R1 at (10, 10),
/// radius 0.775 mm + ceil(|(0.45, 0.475)|) = 1.429313 mm.
#[test]
fn view_box_without_outline() {
    let text = fixture("orient9.kicad_pcb");
    let (head, rest) = text.split_once("\t(gr_rect").unwrap();
    let tail = &rest[rest.find("\t(segment").unwrap()..];
    let l = parse_layout(&format!("{head}{tail}"), "bare.kicad_pcb").unwrap();
    assert!(l.outline.is_empty());
    assert_eq!(l.footprints.len(), 2);
    assert_eq!(view_box(&l), (0, 7_570_687, 30_000_000, 12_429_313));
}

#[test]
fn version_gate() {
    let text = fixture("orient.kicad_pcb");
    let with = |v: &str| text.replacen("(version 20260206)", &format!("(version {v})"), 1);
    let e = parse_layout(&with("20260301"), "x.kicad_pcb").unwrap_err();
    assert!(
        e.starts_with("x.kicad_pcb: ")
            && e.contains("20260301")
            && e.contains("newer")
            && e.contains("its own amendment"),
        "{e}"
    );
    let e = parse_layout(&with("20210108"), "x.kicad_pcb").unwrap_err();
    assert!(e.contains("older than KiCad 6"), "{e}");
    // KiCad 6-8: read, with the warning first.
    let l = parse_layout(&with("20221018"), "x.kicad_pcb").unwrap();
    assert!(l.warnings[0].contains("untested"), "{:?}", l.warnings);
    assert_eq!(l.footprints.len(), 13);
    let l = parse_layout(&with("20241229"), "x.kicad_pcb").unwrap();
    assert!(l.warnings[0].starts_with("not drawn: "), "{:?}", l.warnings);
    assert_eq!(check_pcb_version(20260206, "x"), Ok(None));
    assert_eq!(check_pcb_version(20241229, "x"), Ok(None));
    assert!(check_pcb_version(20211014, "x").unwrap().is_some());
    assert!(check_pcb_version(20211013, "x").is_err());
    assert!(check_pcb_version(20260207, "x").is_err());
}

#[test]
fn fixture_cross_check() {
    let text = fixture("orient.kicad_pcb");
    let l = parse_layout(&text, "orient.kicad_pcb").unwrap();
    let parts = fixture_parts();
    let nets = fixture_nets();
    let check = |parts: &Parts, nets: &BTreeSet<String>, l: &Layout| {
        cross_check_pcb(
            l,
            &PcbAnnot {
                board: "t",
                parts,
                qualify: &ident,
                nets,
            },
        )
    };
    let c = check(&parts, &nets, &l);
    assert_eq!((c.footprints, c.pads), (13, 30));
    assert_eq!(c.extra_footprints, ["H1"]);
    assert!(c.problems.is_empty(), "{:?}", c.problems);
    assert_eq!(c.warnings, l.warnings);
    assert!(c.drawable());

    // A pad whose net is not its pin's.
    let mut p = parts.clone();
    p.get_mut("U1")
        .unwrap()
        .pins
        .insert("1".into(), Some("GND".into()));
    assert_eq!(
        check(&p, &nets, &l).problems,
        [r#"U1 pad 1: its net "/A" is not its pin's net "GND""#]
    );
    // A pad with a net whose number is not a pin.
    let mut p = parts.clone();
    p.get_mut("U2").unwrap().pins.remove("2");
    assert_eq!(
        check(&p, &nets, &l).problems,
        [r#"U2 pad 2 has net "GND" but is not a pin of U2"#]
    );
    // A pin with no pad.
    let mut p = parts.clone();
    p.get_mut("U4")
        .unwrap()
        .pins
        .insert("3".into(), Some("GND".into()));
    assert_eq!(
        check(&p, &nets, &l).problems,
        [r#"U4 pin 3 (net "GND") has no pad on its footprint"#]
    );
    // A part on two footprints.
    let twice = parse_layout(
        &text.replace("\"Reference\" \"H1\"", "\"Reference\" \"U1\""),
        "orient.kicad_pcb",
    )
    .unwrap();
    let c = check(&parts, &nets, &twice);
    assert_eq!(c.problems, ["U1 is on 2 footprints"]);
    assert!(c.extra_footprints.is_empty() && !c.drawable());

    // Warnings only: a part not on the layout, a copper net that is not a
    // board net (one line per net, with its count of items).
    let mut p = parts.clone();
    p.insert(
        "R99".into(),
        PartPins {
            sheet: "/".into(),
            pins: [("1".to_string(), None)].into_iter().collect(),
        },
    );
    let c = check(&p, &nets, &l);
    assert!(c.problems.is_empty(), "{:?}", c.problems);
    assert_eq!(
        c.warnings.last().map(String::as_str),
        Some("R99 is not on the layout")
    );
    let mut fewer = nets.clone();
    fewer.remove("/B");
    let c = check(&parts, &fewer, &l);
    assert!(c.problems.is_empty(), "{:?}", c.problems);
    assert_eq!(
        c.warnings.last().map(String::as_str),
        Some(r#"copper net "/B" is not a board net (5 items)"#)
    );
    // Its copper is drawn without a board net.
    let annot = PcbAnnot {
        board: "t",
        parts: &parts,
        qualify: &ident,
        nets: &fewer,
    };
    let top = render_layout(&l, Side::Top, &annot);
    assert!(top.contains("<path class=\"trk\" data-net=\"\" d=\"M20 20L30 20\""));
    // A copper graphic's net is a copper net like a track's.
    let foreign = text.replacen(
        "(net \"GND\")\n\t\t(uuid \"0f000000-0000-4000-8000-000000002004\")",
        "(net \"/C\")\n\t\t(uuid \"0f000000-0000-4000-8000-000000002004\")",
        1,
    );
    assert_ne!(foreign, text);
    let l = parse_layout(&foreign, "orient.kicad_pcb").unwrap();
    let c = check(&parts, &nets, &l);
    assert!(c.problems.is_empty(), "{:?}", c.problems);
    assert_eq!(
        c.warnings.last().map(String::as_str),
        Some(r#"copper net "/C" is not a board net (1 items)"#)
    );
    let annot = PcbAnnot {
        board: "t",
        parts: &parts,
        qualify: &ident,
        nets: &nets,
    };
    let top = render_layout(&l, Side::Top, &annot);
    assert!(top.contains("<path class=\"cug\" data-net=\"\" d=\"M44 34L47 34A2.5 2.5 0 0 1 47 38"));
}

#[test]
fn fixture_svg() {
    let l = parse_layout(&fixture("orient.kicad_pcb"), "orient.kicad_pcb").unwrap();
    let parts = fixture_parts();
    let nets = fixture_nets();
    let annot = PcbAnnot {
        board: "t",
        parts: &parts,
        qualify: &ident,
        nets: &nets,
    };
    let top = render_layout(&l, Side::Top, &annot);
    let bottom = render_layout(&l, Side::Bottom, &annot);
    assert_eq!(top, render_layout(&l, Side::Top, &annot), "the same bytes");
    assert_eq!(
        bottom,
        render_layout(&l, Side::Bottom, &annot),
        "the same bytes"
    );

    // The root, the mirror and the layer order.
    assert!(
        top.starts_with(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="-1 -1 62 42" width="62mm" height="42mm" class="pcb" data-board="t" data-side="top" data-file="orient.kicad_pcb" font-family="sans-serif""#
        ),
        "{top}"
    );
    assert!(bottom.contains(r#" data-side="bottom" "#));
    assert!(!top.contains("matrix("));
    assert!(bottom.contains("<g transform=\"matrix(-1 0 0 1 60 0)\">\n"));
    assert!(top.ends_with("</g>\n</svg>\n"));
    assert!(bottom.ends_with("</g>\n</g>\n</svg>\n"));
    // Each copper layer in two groups (its items, its pads), the vias that
    // face the viewer on it between them (the fixture's one via goes
    // through: F.Cu from the front, B.Cu from the back), then the pads on
    // more than one layer.
    assert_eq!(
        layers_of(&top),
        [
            "B.Cu",
            "B.Cu",
            "In2.Cu",
            "In2.Cu",
            "In1.Cu",
            "In1.Cu",
            "F.Cu",
            "through",
            "F.Cu",
            "through",
            "F.Fab",
            "Edge.Cuts",
            "refs"
        ]
    );
    assert_eq!(
        layers_of(&bottom),
        [
            "F.Cu",
            "F.Cu",
            "In1.Cu",
            "In1.Cu",
            "In2.Cu",
            "In2.Cu",
            "B.Cu",
            "through",
            "B.Cu",
            "through",
            "B.Fab",
            "Edge.Cuts",
            "refs"
        ]
    );
    assert!(top.contains(
        "<g class=\"layer\" data-layer=\"F.Cu\" fill=\"#c83434\" stroke=\"#c83434\" \
         stroke-width=\"0\">\n"
    ));
    // The items that span layers take the facing layer's colour.
    assert_eq!(
        top.matches(
            "<g class=\"layer\" data-layer=\"through\" fill=\"#c83434\" stroke=\"#c83434\" \
             stroke-width=\"0\">\n"
        )
        .count(),
        2
    );
    assert_eq!(
        bottom
            .matches(
                "<g class=\"layer\" data-layer=\"through\" fill=\"#4d7fc4\" \
                 stroke=\"#4d7fc4\" stroke-width=\"0\">\n"
            )
            .count(),
        2
    );
    for svg in [&top, &bottom] {
        assert!(!svg.contains(" style=") && !svg.contains("<style"));
    }

    // Pads: (fragment, its layer in the top view, in the bottom view).
    // A pad's group is translate(x y) rotate(-a) for its footprint, then
    // translate(px py) rotate(-(pa - a)); its slot is rotate(pa), with
    // scale(-1 1) in the bottom view.
    let slot = |size: &str, rot: &str, bottom: bool| {
        let mut t = String::from(rot);
        if bottom {
            if !t.is_empty() {
                t.push(' ');
            }
            t.push_str("scale(-1 1)");
        }
        let xf = if t.is_empty() {
            String::new()
        } else {
            format!(" transform=\"{t}\"")
        };
        format!(
            "<text class=\"pv\" font-size=\"{size}\" text-anchor=\"middle\" \
             dominant-baseline=\"central\"{xf}></text></g>\n"
        )
    };
    let pads: [(&str, &str, &str, &str, &str, &str); 15] = [
        (
            r##"<g class="pad" id="d-t-U1-1" data-pin="p-t-U1-1" data-net="/A" data-ref="U1" data-pad="1" transform="translate(10 10) translate(-1 0.5)"><rect class="cu" x="-0.3" y="-0.4" width="0.6" height="0.8"/>"##,
            "0.3",
            "",
            "F.Cu",
            "F.Cu",
            "rect",
        ),
        (
            r##"<g class="pad" id="d-t-U1-2" data-pin="p-t-U1-2" data-net="GND" data-ref="U1" data-pad="2" transform="translate(10 10) translate(1 0.5)"><rect class="cu" x="-0.3" y="-0.4" width="0.6" height="0.8" rx="0.15" ry="0.15"/>"##,
            "0.3",
            "",
            "F.Cu",
            "F.Cu",
            "roundrect",
        ),
        (
            r##"<g class="pad" id="d-t-U2-2" data-pin="p-t-U2-2" data-net="GND" data-ref="U2" data-pad="2" transform="translate(20 10) rotate(-90) translate(1 0.5) rotate(-90)"><rect class="cu" x="-0.3" y="-0.5" width="0.6" height="1" rx="0.3" ry="0.3"/>"##,
            "0.3",
            "rotate(180)",
            "F.Cu",
            "F.Cu",
            "oval at 90",
        ),
        (
            r##"<g class="pad" id="d-t-U3-2" data-pin="p-t-U3-2" data-net="GND" data-ref="U3" data-pad="2" data-span="F.Cu In1.Cu In2.Cu B.Cu" transform="translate(30 10) rotate(-180) translate(1.27 0) rotate(-90)"><rect class="cu" x="-0.85" y="-1" width="1.7" height="2" rx="0.85" ry="0.85"/><rect class="hole" x="-0.5" y="-0.65" width="1" height="1.3" rx="0.5" ry="0.5" fill="#ffffff"/>"##,
            "0.5",
            "rotate(270)",
            "through",
            "through",
            "through-hole oval with an oval drill",
        ),
        (
            r##"<g class="pad" id="d-t-U4-2" data-pin="p-t-U4-2" data-net="GND" data-ref="U4" data-pad="2" transform="translate(40 10) rotate(-270) translate(1 0.5)"><rect class="cu" x="-0.25" y="-0.4" width="0.5" height="0.8" rx="0.075" ry="0.075"/>"##,
            "0.25",
            "rotate(270)",
            "F.Cu",
            "F.Cu",
            "roundrect at 270",
        ),
        (
            r##"<g class="pad" id="d-t-U5-1" data-pin="p-t-U5-1" data-net="/A" data-ref="U5" data-pad="1" transform="translate(50 10) rotate(165) translate(-1 0.5)"><rect class="cu" x="-0.3" y="-0.4" width="0.6" height="0.8"/>"##,
            "0.3",
            "rotate(195)",
            "F.Cu",
            "F.Cu",
            "trapezoid at -165 (pa - a = 360)",
        ),
        (
            r##"<g class="pad" id="d-t-U5-2" data-pin="p-t-U5-2" data-net="GND" data-ref="U5" data-pad="2" transform="translate(50 10) rotate(165) translate(1 0.5) rotate(-90)"><circle class="cu" r="0.25"/>"##,
            "0.25",
            "rotate(285)",
            "F.Cu",
            "F.Cu",
            "custom with a circle anchor (pa - a = 450)",
        ),
        (
            r##"<g class="pad" id="d-t-U7-2" data-pin="p-t-U7-2" data-net="GND" data-ref="U7" data-pad="2" transform="translate(20 30) rotate(-90) translate(1 -0.5) rotate(90)"><rect class="cu" x="-0.3" y="-0.5" width="0.6" height="1" rx="0.3" ry="0.3"/>"##,
            "0.3",
            "",
            "B.Cu",
            "B.Cu",
            "back oval at 90",
        ),
        (
            r##"<g class="pad" id="d-t-U8-2" data-pin="p-t-U8-2" data-net="GND" data-ref="U8" data-pad="2" data-span="F.Cu In1.Cu In2.Cu B.Cu" transform="translate(30 30) rotate(-180) translate(1.27 0)"><circle class="cu" cx="0.1" cy="0" r="0.85"/><circle class="hole" r="0.5" fill="#ffffff"/>"##,
            "0.5",
            "translate(0.1 0) rotate(180)",
            "through",
            "through",
            "back through-hole with a shape offset: the copper and the slot at the offset, \
             the hole at the pad",
        ),
        (
            r##"<g class="pad" id="d-t-U10-1" data-pin="p-t-U10-1" data-net="/A" data-ref="U10" data-pad="1" transform="translate(50 30) rotate(165) translate(-1 -0.5)"><rect class="cu" x="-0.3" y="-0.4" width="0.6" height="0.8"/>"##,
            "0.3",
            "rotate(195)",
            "B.Cu",
            "B.Cu",
            "back rect at -165",
        ),
        (
            r##"<g class="pad" id="d-t-H1-" data-pin="" data-net="" data-ref="H1" data-pad="" data-span="F.Cu In1.Cu In2.Cu B.Cu" transform="translate(55 20) translate(0 0)"><circle class="hole" r="1.1" fill="#ffffff"/>"##,
            "0.5",
            "",
            "through",
            "through",
            "unplated hole, not a part",
        ),
        (
            r##"<g class="pad" id="d-t-U11-1" data-pin="p-t-U11-1" data-net="/A" data-ref="U11" data-pad="1" transform="translate(40 20) rotate(-40) translate(-1 0)"><circle class="cu" r="0.4"/>"##,
            "0.4",
            "rotate(40)",
            "F.Cu",
            "F.Cu",
            "connect pad at the drifted 39.99999553 degrees (40)",
        ),
        (
            r##"<g class="pad" id="d-t-U11-2" data-pin="p-t-U11-2" data-net="GND" data-ref="U11" data-pad="2" transform="translate(40 20) rotate(-40) translate(1 0)"><rect class="cu" x="-0.1" y="-0.4" width="0.6" height="0.8"/>"##,
            "0.3",
            "translate(0.2 0) rotate(40)",
            "F.Cu",
            "F.Cu",
            "SMD pad with (drill (offset 0.2 0)): no hole, the copper at the offset",
        ),
        (
            r##"<g class="pad" id="d-t-U11-3" data-pin="p-t-U11-3" data-net="/A" data-ref="U11" data-pad="3" data-span="F.Cu In1.Cu In2.Cu B.Cu" transform="translate(40 20) rotate(-40) translate(0 1.5)"><circle class="cu" r="0.6"/><circle class="hole" r="0.35" fill="#ffffff"/>"##,
            "0.5",
            "rotate(40)",
            "through",
            "through",
            "through-hole pad with a pad stack, drawn with its front shape",
        ),
        (
            r##"<g class="pad" id="d-t-U11-" data-pin="" data-net="" data-ref="U11" data-pad="" data-span="F.Cu B.Cu" transform="translate(40 20) rotate(-40) translate(0 -1.5)"><circle class="hole" r="0.5" fill="#ffffff"/>"##,
            "0.5",
            "rotate(40)",
            "through",
            "through",
            "unplated pad on F&B.Cu: spans F.Cu and B.Cu only",
        ),
    ];
    for (head, size, rot, on_top, on_bottom, what) in pads {
        let t = format!("{head}{}", slot(size, rot, false));
        let b = format!("{head}{}", slot(size, rot, true));
        assert!(top.contains(&t), "{what}: top\n{t}\n{top}");
        assert!(bottom.contains(&b), "{what}: bottom\n{b}\n{bottom}");
        assert_eq!(layer_of(&top, &t), on_top, "{what}: top");
        assert_eq!(layer_of(&bottom, &b), on_bottom, "{what}: bottom");
    }
    // Repeated pad numbers: every occurrence carries its place.
    for (id, pin) in [
        ("d-t-SW1-1-0", "p-t-SW1-1"),
        ("d-t-SW1-1-1", "p-t-SW1-1"),
        ("d-t-SW1-2-0", "p-t-SW1-2"),
        ("d-t-SW1-2-1", "p-t-SW1-2"),
    ] {
        assert!(
            top.contains(&format!("id=\"{id}\" data-pin=\"{pin}\"")),
            "{id}"
        );
    }
    assert!(top.contains(r#"id="d-t-SW1-1-1" data-pin="p-t-SW1-1" data-net="/A" data-ref="SW1" data-pad="1" transform="translate(10 20) translate(2 -1)">"#));
    assert_eq!(pad_id("t", "SW1", "1", Some(1)), "d-t-SW1-1-1");
    // Every copper pad once in each view; the paste aperture is not drawn.
    for svg in [&top, &bottom] {
        let ids: Vec<&str> = pads_of(svg).into_iter().map(|(id, _)| id).collect();
        let unique: BTreeSet<&str> = ids.iter().copied().collect();
        assert_eq!((ids.len(), unique.len()), (29, 29));
        assert!(!svg.contains("id=\"d-t-U1-\""));
    }
    // Every slot of the bottom view is unmirrored, none of the top view.
    assert_eq!(bottom.matches("<text class=\"pv\"").count(), 29);
    assert_eq!(bottom.matches("scale(-1 1)\"></text>").count(), 29);
    assert!(!top.contains("scale("));

    // Copper items with their nets, each in its layer's group.
    for (frag, layer) in [
        (
            "<path class=\"zone\" data-net=\"GND\" d=\"M1 25L8 25L8 38L1 38Z\"/>\n",
            "F.Cu",
        ),
        (
            "<path class=\"trk\" data-net=\"/A\" d=\"M9 10.5L5 10.5\" fill=\"none\" \
             stroke-width=\"0.25\"/>\n",
            "F.Cu",
        ),
        (
            "<path class=\"trk\" data-net=\"GND\" d=\"M11 10.5A1.5 1.5 0 0 0 14 10.5\" \
             fill=\"none\" stroke-width=\"0.25\"/>\n",
            "F.Cu",
        ),
        (
            "<path class=\"trk\" data-net=\"/A\" d=\"M5 10.5L5 20\" fill=\"none\" \
             stroke-width=\"0.25\"/>\n",
            "B.Cu",
        ),
        (
            "<path class=\"trk\" data-net=\"/B\" d=\"M20 20L30 20\" fill=\"none\" \
             stroke-width=\"0.2\"/>\n",
            "In1.Cu",
        ),
    ] {
        assert_eq!(layer_of(&top, frag), layer, "{frag}");
        assert_eq!(layer_of(&bottom, frag), layer, "{frag}");
    }
    // The via: drawn once, with its hole, in a group of the items that span
    // layers (its facing layer's, between that layer's items and its pads),
    // its span from its front layer to its back one.
    let via = "<g data-span=\"F.Cu In1.Cu In2.Cu B.Cu\">\n<circle class=\"via\" data-net=\"/A\" \
               cx=\"5\" cy=\"10.5\" r=\"0.3\"/>\n<circle class=\"hole\" cx=\"5\" cy=\"10.5\" \
               r=\"0.15\" fill=\"#ffffff\"/>\n</g>\n";
    assert_eq!(layer_of(&top, via), "through");
    assert_eq!(layer_of(&bottom, via), "through");
    for svg in [&top, &bottom] {
        assert_eq!(svg.matches("<circle class=\"via\"").count(), 1);
        // Every pad on more than one copper layer once, with its span;
        // none on one layer has a span.
        let spans: Vec<&str> = pads_of(svg)
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| {
                let i = svg.find(&format!("id=\"{id}\"")).unwrap();
                let end = i + svg[i..].find('>').unwrap();
                svg[i..end].contains(" data-span=")
            })
            .collect();
        assert_eq!(
            spans,
            [
                "d-t-U3-1",
                "d-t-U3-2",
                "d-t-U8-1",
                "d-t-U8-2",
                "d-t-H1-",
                "d-t-U11-3",
                "d-t-U11-"
            ]
        );
        for id in &spans {
            assert_eq!(layer_of(svg, &format!("id=\"{id}\"")), "through", "{id}");
        }
    }
    // KiCad 9 and 10's items with a solder-mask opening, `(layers "F.Cu"
    // "F.Mask")`: a track and a copper polygon with its net, each on its
    // copper layer. KiCad 10's rounded rectangle (the outline's 1 mm, a
    // copper rectangle's 0.5 mm) and its hatched fill, drawn solid.
    let masked_trk = "<path class=\"trk\" data-net=\"/A\" d=\"M12 36L18 36\" fill=\"none\" \
                      stroke-width=\"0.25\"/>\n";
    let masked_cug = "<path class=\"cug\" data-net=\"GND\" d=\"M20 35L24 35L24 37L20 37Z\" \
                      stroke-width=\"0\"/>\n";
    let hatched = "<rect class=\"cug\" data-net=\"GND\" x=\"26\" y=\"35\" width=\"4\" \
                   height=\"2\" rx=\"0.5\" ry=\"0.5\" stroke-width=\"0.1\"/>\n";
    for (frag, layer) in [
        (masked_trk, "F.Cu"),
        (masked_cug, "B.Cu"),
        (hatched, "F.Cu"),
    ] {
        assert_eq!(layer_of(&top, frag), layer, "{frag}");
        assert_eq!(layer_of(&bottom, frag), layer, "{frag}");
    }
    // A zone fill with an arc in its points, and the copper graphics: the
    // board's filled polygon on B.Cu with its net, U11's line on F.Cu in
    // its footprint's frame, without one.
    let zone_arc = "<path class=\"zone\" data-net=\"GND\" d=\"M52 34L56 34A2.5 2.5 0 0 1 56 38L52 \
                    38Z\"/>\n";
    let cug_board = "<path class=\"cug\" data-net=\"GND\" d=\"M44 34L47 34A2.5 2.5 0 0 1 47 38L44 \
                     38Z\" stroke-width=\"0\"/>\n";
    let cug_fp = "<g transform=\"translate(40 20) rotate(-40)\">\n<line class=\"cug\" \
                  data-net=\"\" x1=\"-0.6\" y1=\"0\" x2=\"0.6\" y2=\"0\" stroke-width=\"0.2\"/>\n\
                  </g>\n";
    for (frag, layer) in [(zone_arc, "B.Cu"), (cug_board, "B.Cu"), (cug_fp, "F.Cu")] {
        assert_eq!(layer_of(&top, frag), layer, "{frag}");
        assert_eq!(layer_of(&bottom, frag), layer, "{frag}");
    }
    // A copper layer: its group of zone fills, copper graphics and tracks,
    // the vias that face the viewer on it, then its group of the pads on
    // that layer alone, each kind in file order; after the copper layers,
    // the pads on more than one layer.
    // Each fragment found after the previous one (a repeated group opening
    // is its next occurrence).
    let order = |svg: &str, frags: &[&str]| {
        let mut at = 0;
        for f in frags {
            let i = svg[at..]
                .find(f)
                .unwrap_or_else(|| panic!("{f} is not in the SVG after byte {at} ({frags:?})"));
            at += i + f.len();
        }
    };
    order(
        &top,
        &[
            "<g class=\"layer\" data-layer=\"F.Cu\"",
            "<path class=\"zone\" data-net=\"GND\" d=\"M1 25L8 25L8 38L1 38Z\"/>",
            cug_fp,
            "<path class=\"trk\" data-net=\"/A\" d=\"M9 10.5L5 10.5\"",
            "<path class=\"trk\" data-net=\"GND\" d=\"M11 10.5A1.5 1.5 0 0 0 14 10.5\"",
            "<g class=\"layer\" data-layer=\"through\"",
            via,
            "<g class=\"layer\" data-layer=\"F.Cu\"",
            "id=\"d-t-U1-1\"",
            "id=\"d-t-U11-2\"",
            "<g class=\"layer\" data-layer=\"through\"",
            "id=\"d-t-U3-1\"",
            "id=\"d-t-U11-\"",
            "<g class=\"layer\" data-layer=\"F.Fab\"",
        ],
    );
    order(
        &top,
        &[
            "<g class=\"layer\" data-layer=\"B.Cu\"",
            zone_arc,
            cug_board,
            "<path class=\"trk\" data-net=\"/A\" d=\"M5 10.5L5 20\"",
            "<g class=\"layer\" data-layer=\"B.Cu\"",
            "id=\"d-t-U6-1\"",
            "id=\"d-t-U10-2\"",
            "<g class=\"layer\" data-layer=\"In2.Cu\"",
        ],
    );
    // From the back the through via faces on B.Cu: after B.Cu's items,
    // before its pads, and after every other layer.
    order(
        &bottom,
        &[
            "<g class=\"layer\" data-layer=\"F.Cu\"",
            "id=\"d-t-U1-1\"",
            "<g class=\"layer\" data-layer=\"B.Cu\"",
            "<path class=\"trk\" data-net=\"/A\" d=\"M5 10.5L5 20\"",
            "<g class=\"layer\" data-layer=\"through\"",
            via,
            "<g class=\"layer\" data-layer=\"B.Cu\"",
            "id=\"d-t-U6-1\"",
            "<g class=\"layer\" data-layer=\"through\"",
            "id=\"d-t-U3-1\"",
        ],
    );

    // Fab graphics in their footprint's frame, each side its own.
    let u1_fab = "<g data-ref=\"U1\" transform=\"translate(10 10)\">\n<rect class=\"fab\" \
                  x=\"-1.5\" y=\"-1\" width=\"3\" height=\"2\" stroke-width=\"0.1\"/>\n</g>\n";
    assert_eq!(layer_of(&top, u1_fab), "F.Fab");
    assert!(!bottom.contains(u1_fab));
    assert!(
        top.contains("<circle class=\"fab\" cx=\"0\" cy=\"0\" r=\"0.5\" stroke-width=\"0.1\"/>\n")
    );
    assert!(top.contains(
        "<g data-ref=\"U3\" transform=\"translate(30 10) rotate(-180)\">\n<path class=\"fab\" \
         d=\"M-1 -1A1.25 1.25 0 0 1 1 -1\" stroke-width=\"0.1\"/>\n</g>\n"
    ));
    assert!(top.contains(
        "<g data-ref=\"U5\" transform=\"translate(50 10) rotate(165)\">\n<path class=\"fab\" \
         d=\"M-1.5 -1L-1 -1L-1.5 -0.5Z\" stroke-width=\"0.1\" fill=\"#afafaf\"/>\n</g>\n"
    ));
    let u6_fab = "<g data-ref=\"U6\" transform=\"translate(10 30)\">\n<path class=\"fab\" \
                  d=\"M-1.5 -1L-1 -1L-1.5 -0.5Z\" stroke-width=\"0.1\" fill=\"#afafaf\"/>\n</g>\n";
    assert_eq!(layer_of(&bottom, u6_fab), "B.Fab");
    assert!(!top.contains(u6_fab));
    let board_fab =
        "<line class=\"fab\" x1=\"2\" y1=\"39\" x2=\"58\" y2=\"39\" stroke-width=\"0.1\"/>\n";
    assert_eq!(layer_of(&bottom, board_fab), "B.Fab");
    assert!(!top.contains(board_fab));

    // The outline, the footprint's item in its frame.
    let outline =
        "<g transform=\"translate(55 20)\">\n<circle class=\"outline\" cx=\"0\" cy=\"0\" \
                   r=\"1.5\" stroke-width=\"0.1\"/>\n</g>\n<rect class=\"outline\" x=\"0\" y=\"0\" \
                   width=\"60\" height=\"40\" rx=\"1\" ry=\"1\" stroke-width=\"0.1\"/>\n";
    assert_eq!(layer_of(&top, outline), "Edge.Cuts");
    assert_eq!(layer_of(&bottom, outline), "Edge.Cuts");

    // References: the viewed side's, upright and reading left to right.
    let r = |at: &str, name: &str| {
        format!(
            "<text class=\"ref\" transform=\"{at}\" font-size=\"0.5\" text-anchor=\"middle\" \
             dominant-baseline=\"central\">{name}</text>\n"
        )
    };
    assert_eq!(layer_of(&top, &r("translate(10 10)", "U1")), "refs");
    assert!(top.contains(&r("translate(55 20)", "H1")));
    assert!(top.contains(&r("translate(40 20)", "U11")));
    assert!(!top.contains(">U6</text>"));
    assert_eq!(
        layer_of(&bottom, &r("translate(50 30) scale(-1 1)", "U10")),
        "refs"
    );
    assert!(!bottom.contains(">U1</text>"));
}

/// A via in a pad and blind vias under pads of other nets (ADR-017
/// Amendment 3, the review's drawing order): each via is drawn between its
/// facing layer's items and that layer's pads, so a pad and its value stand
/// over a via in it, and a via that does not reach a nearer layer stays
/// under that layer's copper. U1's pad 17 holds a through via at its centre;
/// R1's front pad stands over a blind In1.Cu-B.Cu via of another net; U2's
/// back pad over a blind F.Cu-In2.Cu one.
#[test]
fn via_order() {
    let text = r#"(kicad_pcb
	(version 20260206)
	(generator "pcbnew")
	(generator_version "10.0")
	(layers
		(0 "F.Cu" signal)
		(4 "In1.Cu" signal)
		(6 "In2.Cu" signal)
		(2 "B.Cu" signal)
		(25 "Edge.Cuts" user)
		(35 "F.Fab" user)
		(33 "B.Fab" user)
	)
	(footprint "Fixture:EP"
		(layer "F.Cu")
		(at 10 10)
		(property "Reference" "U1" (at 0 -2 0) (layer "F.SilkS"))
		(pad "17" smd rect (at 0 0) (size 2.6 2.6) (layers "F.Cu" "F.Mask") (net "GND"))
	)
	(footprint "Fixture:R"
		(layer "F.Cu")
		(at 20 10)
		(property "Reference" "R1" (at 0 -2 0) (layer "F.SilkS"))
		(pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask") (net "/B"))
	)
	(footprint "Fixture:R"
		(layer "B.Cu")
		(at 30 10)
		(property "Reference" "U2" (at 0 2 0) (layer "B.SilkS"))
		(pad "1" smd rect (at 0 0) (size 1 1) (layers "B.Cu" "B.Mask") (net "/B"))
	)
	(segment (start 8 12) (end 12 12) (width 0.25) (layer "F.Cu") (net "GND"))
	(segment (start 8 14) (end 12 14) (width 0.25) (layer "B.Cu") (net "GND"))
	(via (at 10 10) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "GND"))
	(via blind (at 20 10) (size 0.4) (drill 0.2) (layers "In1.Cu" "B.Cu") (net "/A"))
	(via blind (at 30 10) (size 0.4) (drill 0.2) (layers "F.Cu" "In2.Cu") (net "/A"))
)
"#;
    let l = parse_layout(text, "vias.kicad_pcb").unwrap();
    assert_eq!(l.vias.len(), 3);
    let parts = Parts::new();
    let nets = fixture_nets();
    let annot = PcbAnnot {
        board: "t",
        parts: &parts,
        qualify: &ident,
        nets: &nets,
    };
    let top = render_layout(&l, Side::Top, &annot);
    let bottom = render_layout(&l, Side::Bottom, &annot);
    let via = |net: &str, span: &str, x: u32| {
        format!("<g data-span=\"{span}\">\n<circle class=\"via\" data-net=\"{net}\" cx=\"{x}\" cy=\"10\"")
    };
    let thru = via("GND", "F.Cu In1.Cu In2.Cu B.Cu", 10);
    let blind_back = via("/A", "In1.Cu In2.Cu B.Cu", 20);
    let blind_front = via("/A", "F.Cu In1.Cu In2.Cu", 30);
    let g = |n: &str| format!("<g class=\"layer\" data-layer=\"{n}\"");
    let (f, i1, i2, b, t) = (g("F.Cu"), g("In1.Cu"), g("In2.Cu"), g("B.Cu"), g("through"));
    let f_trk = "<path class=\"trk\" data-net=\"GND\" d=\"M8 12L12 12\"";
    let b_trk = "<path class=\"trk\" data-net=\"GND\" d=\"M8 14L12 14\"";
    // Each fragment found after the previous one.
    let order = |svg: &str, frags: &[&str]| {
        let mut at = 0;
        for fr in frags {
            let i = svg[at..]
                .find(fr)
                .unwrap_or_else(|| panic!("{fr} is not in the SVG after byte {at} ({frags:?})"));
            at += i + fr.len();
        }
    };
    for svg in [&top, &bottom] {
        for v in [&thru, &blind_back, &blind_front] {
            assert_eq!(svg.matches(v.as_str()).count(), 1, "{v}");
            assert_eq!(layer_of(svg, v), "through", "{v}");
        }
    }
    // From the front: the blind In1.Cu-B.Cu via faces on In1.Cu, between
    // its items and its pads, and so under F.Cu and R1's pad; the through
    // via and the F.Cu-In2.Cu one face on F.Cu, after its track and before
    // its pads (U1's pad 17 over the via in it).
    assert_eq!(
        layers_of(&top),
        [
            "B.Cu",
            "B.Cu",
            "In2.Cu",
            "In2.Cu",
            "In1.Cu",
            "through",
            "In1.Cu",
            "F.Cu",
            "through",
            "F.Cu",
            "through",
            "F.Fab",
            "Edge.Cuts",
            "refs"
        ]
    );
    order(
        &top,
        &[
            &b,
            b_trk,
            &b,
            "id=\"d-t-U2-1\"",
            &i1,
            &t,
            &blind_back,
            &i1,
            &f,
            f_trk,
            &t,
            &thru,
            &blind_front,
            &f,
            "id=\"d-t-U1-17\"",
            "<text class=\"pv\"",
            "id=\"d-t-R1-1\"",
        ],
    );
    // From the back: the F.Cu-In2.Cu via faces on In2.Cu, under B.Cu and
    // U2's pad; the other two face on B.Cu, after its track and before its
    // pads.
    assert_eq!(
        layers_of(&bottom),
        [
            "F.Cu",
            "F.Cu",
            "In1.Cu",
            "In1.Cu",
            "In2.Cu",
            "through",
            "In2.Cu",
            "B.Cu",
            "through",
            "B.Cu",
            "through",
            "B.Fab",
            "Edge.Cuts",
            "refs"
        ]
    );
    order(
        &bottom,
        &[
            &f,
            f_trk,
            &f,
            "id=\"d-t-U1-17\"",
            "id=\"d-t-R1-1\"",
            &i2,
            &t,
            &blind_front,
            &i2,
            &b,
            b_trk,
            &t,
            &thru,
            &blind_back,
            &b,
            "id=\"d-t-U2-1\"",
            "<text class=\"pv\"",
        ],
    );
}

// ---------------------------------------------------------------------------
// The vendored layouts.

#[test]
fn vendored_counts() {
    for (board, fps, pads, tracks, vias, fills) in [
        ("main", 209, 699, 2436, 366, 84),
        ("base", 25, 102, 284, 123, 8),
    ] {
        let l = layout(board);
        assert_eq!(l.version, 20260206, "{board}");
        assert_eq!(l.file, label(board));
        assert_eq!(l.copper, ["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"], "{board}");
        let n_pads: usize = l.footprints.iter().map(|f| f.pads.len()).sum();
        assert_eq!(
            (
                l.footprints.len(),
                n_pads,
                l.tracks.len(),
                l.vias.len(),
                l.zones.len()
            ),
            (fps, pads, tracks, vias, fills),
            "{board}"
        );
        assert!(l.tracks.iter().all(|t| t.mid.is_none()), "{board}: no arcs");
        assert!(
            !l.warnings.is_empty() && l.warnings.iter().all(|w| w.starts_with("not drawn: ")),
            "{board}: {:?}",
            l.warnings
        );
    }
    assert_eq!(
        layout("main").footprints.iter().filter(|f| f.back).count(),
        37
    );
    // The round main board (an Edge.Cuts circle of 32 mm about (100,
    // 100)) and the base board's outline of lines, each plus 1 mm.
    assert_eq!(
        view_box(layout("main")),
        (67_000_000, 67_000_000, 66_000_000, 66_000_000)
    );
    assert_eq!(
        view_box(layout("base")),
        (76_000_000, 76_009_046, 59_600_000, 47_981_907)
    );
}

#[test]
fn vendored_cross_check() {
    let extras: [(&str, &[&str]); 2] = [
        (
            "main",
            &["H4", "H5", "FID3", "FID1", "FID2", "FID5", "FID6", "FID4"],
        ),
        ("base", &["H1", "FID1", "FID2", "FID3"]),
    ];
    for (board, extra) in extras {
        let l = layout(board);
        let (parts, nets) = parts_nets(board);
        let annot = PcbAnnot {
            board,
            parts,
            qualify: &ident,
            nets,
        };
        let c = cross_check_pcb(l, &annot);
        assert!(c.problems.is_empty(), "{board}: {:#?}", c.problems);
        assert!(c.drawable());
        assert_eq!(c.extra_footprints, extra, "{board}");
        assert_eq!(
            c.warnings, l.warnings,
            "{board}: no warning beyond the undrawn kinds"
        );
        let pads: usize = l.footprints.iter().map(|f| f.pads.len()).sum();
        assert_eq!(
            (c.footprints, c.pads),
            (l.footprints.len(), pads),
            "{board}"
        );
    }
}

// ---------------------------------------------------------------------------
// The copper self-check (f64, in this test only).

const TOL: f64 = 1e-3;

fn mm(v: i64) -> f64 {
    v as f64 / 1e6
}

fn deg(v: i64) -> f64 {
    v as f64 / 1e3
}

/// KiCad's `RotatePoint` (Y down; a positive angle turns counter-clockwise
/// on screen).
fn rotate(x: f64, y: f64, d: f64) -> (f64, f64) {
    let (s, c) = d.to_radians().sin_cos();
    (x * c + y * s, -x * s + y * c)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Variant {
    Correct,
    /// Negative control: the footprint rotation's sign flipped.
    RotationFlipped,
    /// Negative control: back-side footprints mirrored again.
    BackMirrored,
}

/// A pad on the board.
struct PadG {
    x: f64,
    y: f64,
    angle: f64,
    hw: f64,
    hh: f64,
    round: bool,
    net: Option<String>,
}

impl PadG {
    fn holds(&self, x: f64, y: f64) -> bool {
        let (lx, ly) = rotate(x - self.x, y - self.y, -self.angle);
        if self.round {
            lx.hypot(ly) <= self.hw + TOL
        } else {
            lx.abs() <= self.hw + TOL && ly.abs() <= self.hh + TOL
        }
    }
}

/// A straight piece of a track (an arc as its two chords).
struct Body {
    track: usize,
    a: (f64, f64),
    b: (f64, f64),
    hw: f64,
}

#[derive(Debug, Default)]
struct Ends {
    total: usize,
    on_pad: usize,
    /// On a pad, but on none of its own net.
    wrong_net: usize,
    on_via: usize,
    on_track: usize,
    dangling: usize,
}

/// (layer, 1 mm cell) -> item indices.
type Grid = HashMap<(usize, i64, i64), Vec<usize>>;

fn cell(v: f64) -> i64 {
    v.floor() as i64
}

fn put(g: &mut Grid, li: usize, (x0, y0, x1, y1): (f64, f64, f64, f64), i: usize) {
    for cx in cell(x0)..=cell(x1) {
        for cy in cell(y0)..=cell(y1) {
            g.entry((li, cx, cy)).or_default().push(i);
        }
    }
}

fn seg_dist(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    let u = if l2 <= 0.0 {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0)
    };
    (a.0 + u * dx - p.0).hypot(a.1 + u * dy - p.1)
}

/// Every track end: on a pad of the same copper layer (and then on one of
/// its own net), on a via, on another track (a shared end, or within half
/// the other track's width of its body), or dangling.
fn self_check(l: &Layout, v: Variant) -> Ends {
    let mut pads: Vec<PadG> = Vec::new();
    let mut pad_grid = Grid::new();
    for fp in &l.footprints {
        let fa = if v == Variant::RotationFlipped {
            -deg(fp.angle)
        } else {
            deg(fp.angle)
        };
        for p in &fp.pads {
            let layers = copper_of(&p.layers, &l.copper);
            if layers.is_empty() {
                continue;
            }
            let px = if v == Variant::BackMirrored && fp.back {
                -mm(p.at.x)
            } else {
                mm(p.at.x)
            };
            let (rx, ry) = rotate(px, mm(p.at.y), fa);
            // The copper is at the shape offset, turned by the pad's board
            // angle (KiCad's `PAD::ShapePos`).
            let (ox, oy) = rotate(mm(p.offset.x), mm(p.offset.y), deg(p.angle));
            let g = PadG {
                x: mm(fp.at.x) + rx + ox,
                y: mm(fp.at.y) + ry + oy,
                angle: deg(p.angle),
                hw: mm(p.size.0) / 2.0,
                hh: mm(p.size.1) / 2.0,
                round: p.shape == PadShape::Circle
                    || (p.shape == PadShape::Custom && p.anchor_circle),
                net: p.net.clone(),
            };
            let r = g.hw.hypot(g.hh) + TOL;
            for li in layers {
                put(
                    &mut pad_grid,
                    li,
                    (g.x - r, g.y - r, g.x + r, g.y + r),
                    pads.len(),
                );
            }
            pads.push(g);
        }
    }
    // Vias, on every layer (all of them go through on these boards).
    let mut via_grid = Grid::new();
    for (i, via) in l.vias.iter().enumerate() {
        let r = mm(via.size) / 2.0 + TOL;
        let (x, y) = (mm(via.at.x), mm(via.at.y));
        put(&mut via_grid, 0, (x - r, y - r, x + r, y + r), i);
    }
    let layer_of_track = |t: &Track| {
        l.copper
            .iter()
            .position(|c| *c == t.layer)
            .expect("a track on a copper layer")
    };
    // Track bodies and exact end points, by layer.
    let mut bodies: Vec<Body> = Vec::new();
    let mut body_grid = Grid::new();
    let mut ends: HashMap<(usize, i64, i64), usize> = HashMap::new();
    for (ti, t) in l.tracks.iter().enumerate() {
        let li = layer_of_track(t);
        for e in [t.start, t.end] {
            *ends.entry((li, e.x, e.y)).or_default() += 1;
        }
        let pts: Vec<Xy> = match t.mid {
            Some(m) => vec![t.start, m, t.end],
            None => vec![t.start, t.end],
        };
        let hw = mm(t.width) / 2.0;
        for w in pts.windows(2) {
            let a = (mm(w[0].x), mm(w[0].y));
            let b = (mm(w[1].x), mm(w[1].y));
            let r = hw + TOL;
            put(
                &mut body_grid,
                li,
                (
                    a.0.min(b.0) - r,
                    a.1.min(b.1) - r,
                    a.0.max(b.0) + r,
                    a.1.max(b.1) + r,
                ),
                bodies.len(),
            );
            bodies.push(Body {
                track: ti,
                a,
                b,
                hw,
            });
        }
    }
    let mut out = Ends::default();
    for (ti, t) in l.tracks.iter().enumerate() {
        let li = layer_of_track(t);
        for e in [t.start, t.end] {
            out.total += 1;
            let (x, y) = (mm(e.x), mm(e.y));
            let key = (li, cell(x), cell(y));
            let hits: Vec<&PadG> = pad_grid
                .get(&key)
                .map(|v| {
                    v.iter()
                        .map(|&i| &pads[i])
                        .filter(|p| p.holds(x, y))
                        .collect()
                })
                .unwrap_or_default();
            if !hits.is_empty() {
                out.on_pad += 1;
                if !hits.iter().any(|p| p.net == t.net) {
                    out.wrong_net += 1;
                }
                continue;
            }
            let on_via = via_grid.get(&(0, cell(x), cell(y))).is_some_and(|v| {
                v.iter().any(|&i| {
                    let via = &l.vias[i];
                    (mm(via.at.x) - x).hypot(mm(via.at.y) - y) <= mm(via.size) / 2.0 + TOL
                })
            });
            if on_via {
                out.on_via += 1;
                continue;
            }
            let shared = ends.get(&(li, e.x, e.y)).copied().unwrap_or(0) > 1;
            let tee = body_grid.get(&key).is_some_and(|v| {
                v.iter().any(|&i| {
                    let b = &bodies[i];
                    b.track != ti && seg_dist((x, y), b.a, b.b) <= b.hw + TOL
                })
            });
            if shared || tee {
                out.on_track += 1;
                continue;
            }
            out.dangling += 1;
        }
    }
    out
}

#[test]
fn copper_self_check() {
    let main = self_check(layout("main"), Variant::Correct);
    assert_eq!(main.total, 2 * 2436);
    // The four ends on no pad, via or track are GND stubs into the pour.
    assert_eq!((main.wrong_net, main.dangling), (0, 4), "main: {main:?}");
    assert!(
        main.on_pad > 0 && main.on_via > 0 && main.on_track > 0,
        "{main:?}"
    );
    let base = self_check(layout("base"), Variant::Correct);
    assert_eq!((base.wrong_net, base.dangling), (0, 0), "base: {base:?}");
    // The negative controls fail it: the prototype measured 323 and 211
    // ends on another net's pad, and so does this check.
    for (v, want) in [
        (Variant::RotationFlipped, 323),
        (Variant::BackMirrored, 211),
    ] {
        let e = self_check(layout("main"), v);
        assert_eq!(e.wrong_net, want, "{v:?} must fail the check: {e:?}");
    }
}

// ---------------------------------------------------------------------------
// The SVG goldens.

fn sha256_hex(data: &[u8]) -> String {
    sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Both views of a vendored board: every pad id once, every copper pad
/// drawn (the paste apertures are not copper: main has four, base eight),
/// and every part pin's pad present with its `data-pin`.
fn svg_invariants(board: &str, side: Side, svg: &str, parts: &Parts) {
    let key = side.key();
    assert!(svg.contains(&format!("data-side=\"{key}\"")));
    assert!(svg.contains(&format!("data-board=\"{board}\"")));
    assert!(
        !svg.contains(" style=") && !svg.contains("<style"),
        "{board} {key}"
    );
    let pads = pads_of(svg);
    let ids: BTreeSet<&str> = pads.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids.len(), pads.len(), "{board} {key}: a repeated pad id");
    let want = if board == "main" { 699 - 4 } else { 102 - 8 };
    assert_eq!(pads.len(), want, "{board} {key}");
    // Every via once, with its span, in a group `through` of its own facing
    // layer, between that layer's items and its pads; every pad on more
    // than one copper layer once, with its span, in the last group
    // `through`, after the copper layers; no other item in either, and no
    // span anywhere else.
    let groups = groups_of(svg);
    let names: Vec<&str> = groups.iter().map(|(n, _)| *n).collect();
    let last = names.iter().rposition(|n| *n == "through").unwrap();
    assert!(
        names[last + 1].ends_with(".Fab"),
        "{board} {key}: {names:?}"
    );
    let vias = if board == "main" { 366 } else { 123 };
    // Main: 27 plated and 5 unplated through-hole pads; base: 4 and 3.
    let spanning = if board == "main" { 32 } else { 7 };
    let mut slot_vias = 0;
    for (k, (name, body)) in groups.iter().enumerate() {
        let inner: Vec<&str> = body.lines().collect();
        let inner = &inner[1..inner.len() - 1];
        if *name != "through" {
            assert!(
                !body.contains(" data-span="),
                "{board} {key}: a span in {name}"
            );
            continue;
        }
        if k == last {
            assert_eq!(
                inner.len(),
                spanning,
                "{board} {key}: the pads on more than one layer"
            );
            for line in inner {
                assert!(
                    line.starts_with("<g class=\"pad\" ")
                        && line.contains(" data-span=\"")
                        && line.ends_with("</g>"),
                    "{board} {key}: {line} in the last through group"
                );
            }
            continue;
        }
        // A via slot: after its layer's items, before its pads.
        let layer = names[k - 1];
        assert!(
            layer.ends_with(".Cu") && names[k + 1] == layer,
            "{board} {key}: a through group between {layer} and {}",
            names[k + 1]
        );
        let mut i = 0;
        while i < inner.len() {
            let span = inner[i]
                .strip_prefix("<g data-span=\"")
                .and_then(|r| r.strip_suffix("\">"))
                .unwrap_or_else(|| panic!("{board} {key}: {} in a via slot", inner[i]));
            let span: Vec<&str> = span.split(' ').collect();
            let facing = if side == Side::Top {
                span[0]
            } else {
                span[span.len() - 1]
            };
            assert_eq!(facing, layer, "{board} {key}: a via of {span:?}");
            assert!(
                inner[i + 1].starts_with("<circle class=\"via\" "),
                "{}",
                inner[i + 1]
            );
            i += 2;
            if inner[i].starts_with("<circle class=\"hole\" ") {
                i += 1;
            }
            assert_eq!(inner[i], "</g>", "{board} {key}: a via slot");
            i += 1;
            slot_vias += 1;
        }
    }
    assert_eq!(
        svg.matches("<circle class=\"via\"").count(),
        vias,
        "{board} {key}"
    );
    assert_eq!(slot_vias, vias, "{board} {key}: every via in a via slot");
    // Both boards' vias all go through: from the front they face on F.Cu,
    // from the back on B.Cu.
    let facing = if side == Side::Top { "F.Cu" } else { "B.Cu" };
    assert_eq!(
        names.iter().filter(|n| **n == "through").count(),
        2,
        "{board} {key}: {names:?}"
    );
    assert_eq!(
        names[names.iter().position(|n| *n == "through").unwrap() - 1],
        facing
    );
    assert_eq!(
        svg.matches(" data-span=").count(),
        vias + spanning,
        "{board} {key}"
    );
    let pins: BTreeSet<&str> = pads.iter().map(|(_, p)| *p).collect();
    for (r, pp) in parts {
        for n in pp.pins.keys() {
            assert!(
                pins.contains(pin_id(board, r, n).as_str()),
                "{board} {key}: no pad for {r} pin {n}"
            );
        }
    }
}

/// The negative controls of [`svg_invariants`]' groups: main's front view
/// with a track or a zone fill moved into a group `through`, or with the
/// vias drawn after the facing layer's pads (in the last group, as the
/// first review fix did), each fails it.
#[test]
fn svg_invariants_negative() {
    let l = layout("main");
    let (parts, nets) = parts_nets("main");
    let annot = PcbAnnot {
        board: "main",
        parts,
        qualify: &ident,
        nets,
    };
    let svg = render_layout(l, Side::Top, &annot);
    svg_invariants("main", Side::Top, &svg, parts);
    let through = "<g class=\"layer\" data-layer=\"through\"";
    let slot = svg.find(through).unwrap();
    let last = svg.rfind(through).unwrap();
    assert!(slot < last);
    let line_at = |s: &str, i: usize| i + s[i..].find('\n').unwrap() + 1;
    // Move the line that starts at `from` to just after the opening line
    // of the group at `to`.
    let moved = |from: usize, to: usize| {
        let line = &svg[from..line_at(&svg, from)];
        let at = line_at(&svg, to);
        let mut out = String::new();
        if from < at {
            out.push_str(&svg[..from]);
            out.push_str(&svg[from + line.len()..at]);
            out.push_str(line);
            out.push_str(&svg[at..]);
        } else {
            out.push_str(&svg[..at]);
            out.push_str(line);
            out.push_str(&svg[at..from]);
            out.push_str(&svg[from + line.len()..]);
        }
        out
    };
    let trk = svg.find("<path class=\"trk\"").unwrap();
    let zone = svg.find("<path class=\"zone\"").unwrap();
    // The via slot's vias, drawn in the last group instead.
    let slot_end = slot + svg[slot..].find("\n</g>\n<g class=\"layer\"").unwrap() + 1;
    let body = &svg[line_at(&svg, slot)..slot_end];
    let mut late = String::new();
    late.push_str(&svg[..slot]);
    let rest = &svg[slot_end + "</g>\n".len()..];
    let k = rest.rfind(through).unwrap();
    let k = k + rest[k..].find('\n').unwrap() + 1;
    late.push_str(&rest[..k]);
    late.push_str(body);
    late.push_str(&rest[k..]);
    for (what, bad) in [
        ("a track in the last through group", moved(trk, last)),
        ("a zone fill in the via slot", moved(zone, slot)),
        ("the vias after the pads", late),
    ] {
        assert_ne!(bad, svg, "{what}");
        let r = std::panic::catch_unwind(|| svg_invariants("main", Side::Top, &bad, parts));
        assert!(r.is_err(), "svg_invariants passes {what}");
    }
}

fn golden(board: &str) {
    let l = layout(board);
    let (parts, nets) = parts_nets(board);
    let annot = PcbAnnot {
        board,
        parts,
        qualify: &ident,
        nets,
    };
    assert!(cross_check_pcb(l, &annot).drawable());
    let mut text = String::new();
    let mut svgs = Vec::new();
    for side in [Side::Top, Side::Bottom] {
        let svg = render_layout(l, side, &annot);
        svg_invariants(board, side, &svg, parts);
        text.push_str(&format!(
            "{}  {board}-{}.svg\n",
            sha256_hex(svg.as_bytes()),
            side.key()
        ));
        svgs.push((side, svg));
    }
    let path = repo().join(format!("tests/golden/pcb/dms-{board}.sha256"));
    if std::env::var("BB_PCB_GOLDEN_UPDATE").as_deref() == Ok("1") {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &text).unwrap();
        // The SVGs themselves, for review; a relative directory is taken
        // from the repository root (cargo runs this test in
        // `importers/kicad`).
        if let Ok(dir) = std::env::var("BB_PCB_SVG_OUT") {
            let d = repo().join(dir);
            std::fs::create_dir_all(&d).unwrap();
            for (side, svg) in &svgs {
                std::fs::write(d.join(format!("{board}-{}.svg", side.key())), svg).unwrap();
            }
        }
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "{}: {e}; write it with BB_PCB_GOLDEN_UPDATE=1 (make pcb-golden-update)",
            path.display()
        )
    });
    assert_eq!(
        text,
        want,
        "{board}: the SVGs differ from {} (a change to the drawing needs a reviewed \
         BB_PCB_GOLDEN_UPDATE=1 run)",
        path.display()
    );
}

#[test]
fn golden_main() {
    golden("main");
}

#[test]
fn golden_base() {
    golden("base");
}

/// SHA-256 (FIPS 180-4) for the golden hashes. A copy of `bbpkg`'s (and of
/// `tests/schematic.rs`'s), so that `bb-kicad` keeps no dependency.
mod sha256 {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    fn compress(h: &mut [u32; 8], block: &[u8]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(block[4 * i..4 * i + 4].try_into().unwrap());
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = *h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *x = x.wrapping_add(y);
        }
    }

    pub fn digest(data: &[u8]) -> [u8; 32] {
        let mut h: [u32; 8] = [
            0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
            0x5be0cd19,
        ];
        let mut m = data.to_vec();
        let bits = (data.len() as u64).wrapping_mul(8);
        m.push(0x80);
        while m.len() % 64 != 56 {
            m.push(0);
        }
        m.extend_from_slice(&bits.to_be_bytes());
        for block in m.chunks(64) {
            compress(&mut h, block);
        }
        let mut out = [0u8; 32];
        for (i, w) in h.iter().enumerate() {
            out[4 * i..4 * i + 4].copy_from_slice(&w.to_be_bytes());
        }
        out
    }

    #[test]
    fn fips_vectors() {
        let hex = |d: [u8; 32]| d.iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(
            hex(digest(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
