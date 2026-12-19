//! The schematic renderer on the vendored dial-me-spinner boards and the
//! orientation fixture (ADR-017 D9, gates G1, G2 and G3).
//!
//! `Parts` is built here from `netlist::parse` of the vendored `.net`
//! files; `bb` builds it from `board.bbm`, which gives the same pins and
//! nets for a single board. The SVG golden is
//! `tests/golden/schematic/dms-main.sha256` (G2), with the base board in
//! `dms-base.sha256`; `BB_SCHEMATIC_GOLDEN_UPDATE=1` rewrites both files
//! instead of comparing (`make schematic-golden-update`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use bb_kicad::check::{cross_check, PartPins, Parts};
use bb_kicad::geom::{parse_mm, Pt};
use bb_kicad::netlist;
use bb_kicad::sheet::{read_schematic, read_schematic_texts, Dash, HAlign, Page, Schematic, Shape};
use bb_kicad::svg::{pin_id, render_page, Annot, SvgOpts};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn kicad(board: &str) -> PathBuf {
    repo().join("examples/dial-me-spinner/kicad").join(board)
}

fn root_name(board: &str) -> String {
    format!("dial-me-spinner-{board}.kicad_sch")
}

fn read(board: &str) -> Schematic {
    read_schematic(&kicad(board).join(root_name(board))).unwrap()
}

/// Every `.kicad_sch` of a vendored board, by file name.
fn texts(board: &str) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    for e in std::fs::read_dir(kicad(board)).unwrap() {
        let p = e.unwrap().path();
        let name = p.file_name().unwrap().to_str().unwrap().to_string();
        if name.ends_with(".kicad_sch") {
            m.insert(name, std::fs::read_to_string(&p).unwrap());
        }
    }
    m
}

/// `Parts` from the vendored netlist: every libpart pin of every
/// component, with the net of its node (`None` when it has none).
fn parts(board: &str) -> Parts {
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
    out
}

fn mm(s: &str) -> i64 {
    parse_mm(s).unwrap()
}

fn pt(x: &str, y: &str) -> Pt {
    Pt::new(mm(x), mm(y))
}

// ---------------------------------------------------------------------------
// sheet: the hierarchy and the drawing model of the vendored boards.

#[test]
fn hierarchy_of_the_vendored_boards() {
    let main = read("main");
    assert_eq!(main.root_uuid, "fc48ae6b-820c-5234-a46b-1ec97c7946cc");
    let pages: Vec<(&str, &str, &str)> = main
        .pages
        .iter()
        .map(|p| (p.number.as_str(), p.names.as_str(), p.file.as_str()))
        .collect();
    assert_eq!(
        pages,
        [
            ("1", "/", "dial-me-spinner-main.kicad_sch"),
            ("2", "/Power & link/", "main_power.kicad_sch"),
            ("3", "/MCU, flash & debug/", "mcu.kicad_sch"),
            ("4", "/OLED display & 13 V boost/", "display.kicad_sch"),
            ("5", "/LED ring/", "leds.kicad_sch"),
            ("6", "/Sensors & sounder/", "sensors.kicad_sch"),
            ("7", "/Detent actuator & home sensor/", "detent.kicad_sch"),
        ]
    );
    assert_eq!(
        main.pages[1].tstamps,
        "/f5291bb4-1470-5b34-a72e-617e02f765d6/"
    );
    assert_eq!(main.pages[0].tstamps, "/");
    // The root's six sheet boxes open pages 2-7.
    let boxes: Vec<&str> = main.pages[0]
        .sheets
        .iter()
        .map(|b| b.page.as_str())
        .collect();
    assert_eq!(boxes, ["2", "3", "4", "5", "6", "7"]);
    // Paper: A3 except the display (A2) and the LED ring (A1).
    let paper: Vec<(i64, i64)> = main.pages.iter().map(|p| p.paper).collect();
    let a3 = (4_200_000, 2_970_000);
    assert_eq!(
        paper,
        [
            a3,
            a3,
            a3,
            (5_940_000, 4_200_000),
            (8_410_000, 5_940_000),
            a3,
            a3
        ]
    );
    assert!(main.warnings.is_empty(), "{:?}", main.warnings);

    let base = read("base");
    // Both roots have the same uuid, so pages are keyed by board as well.
    assert_eq!(base.root_uuid, main.root_uuid);
    let pages: Vec<(&str, &str, &str)> = base
        .pages
        .iter()
        .map(|p| (p.number.as_str(), p.names.as_str(), p.file.as_str()))
        .collect();
    assert_eq!(
        pages,
        [
            ("1", "/", "dial-me-spinner-base.kicad_sch"),
            ("2", "/Base board/", "base.kicad_sch"),
        ]
    );
    assert!(base.warnings.is_empty(), "{:?}", base.warnings);

    // The same through the file texts.
    let t = read_schematic_texts(&texts("main"), &root_name("main")).unwrap();
    assert_eq!(t.pages.len(), 7);
}

fn find<'a>(s: &'a Schematic, reference: &str) -> (&'a Page, &'a bb_kicad::sheet::Sym) {
    for p in &s.pages {
        for sym in &p.symbols {
            if sym.reference == reference {
                return (p, sym);
            }
        }
    }
    panic!("{reference} not found");
}

#[test]
fn u40_vcc_pin_is_placed_exactly() {
    let main = read("main");
    let (page, u40) = find(&main, "U40");
    assert_eq!(page.names, "/Detent actuator & home sensor/");
    assert_eq!(u40.at, pt("43.18", "63.5"));
    assert_eq!(u40.value, "DRV8837DSGR");
    let vcc = u40.pins.iter().find(|p| p.name == "VCC").unwrap();
    assert_eq!(vcc.number, "8");
    assert_eq!(vcc.etype, "power_in");
    assert_eq!(vcc.at, pt("30.48", "59.69"));
    assert_eq!(vcc.root, pt("33.02", "59.69"));
    // A wire starts there and runs to the +3V3 symbol at (27.94, 59.69).
    assert!(page
        .wires
        .contains(&(pt("30.48", "59.69"), pt("27.94", "59.69"))));
    let pwr = page
        .symbols
        .iter()
        .find(|s| s.reference == "#PWR07001")
        .unwrap();
    assert_eq!(pwr.value, "+3V3");
    assert_eq!(pwr.pins[0].at, pt("27.94", "59.69"));
    // The Reference field at its file position, right/bottom justified.
    let r = u40.fields.iter().find(|f| f.name == "Reference").unwrap();
    assert_eq!(
        (r.at, r.align, r.vertical),
        (pt("30.48", "50.04"), HAlign::Right, false)
    );
    // The multi-unit Q1 of the base board: two symbols, units 1 and 2.
    let base = read("base");
    let q1: Vec<(u32, u32)> = base.pages[1]
        .symbols
        .iter()
        .filter(|s| s.reference == "Q1")
        .map(|s| (s.unit, s.unit_count))
        .collect();
    assert_eq!(q1, [(1, 2), (2, 2)]);
}

#[test]
fn top_level_graphics_and_notes() {
    let main = read("main");
    let rects = |p: &Page| {
        p.graphics
            .iter()
            .filter(|g| matches!(g.shape, Shape::Rect { .. }))
            .count()
    };
    let counts: Vec<usize> = main.pages[1..].iter().map(rects).collect();
    // Pages 2-7: main_power, mcu, display, leds, sensors, detent.
    assert_eq!(counts, [7, 8, 5, 7, 6, 5]);
    let mut sorted = counts.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, [5, 5, 6, 7, 7, 8]);
    assert!(main
        .pages
        .iter()
        .flat_map(|p| &p.graphics)
        .all(|g| g.dash == Dash::Dash && matches!(g.shape, Shape::Rect { .. })));
    let base = read("base");
    assert_eq!(rects(&base.pages[1]), 6);
    assert_eq!(
        main.pages.iter().map(|p| p.graphics.len()).sum::<usize>(),
        38
    );

    // A multi-line note of leds.kicad_sch: its lines, left and top aligned,
    // italic.
    let leds = &main.pages[4];
    assert_eq!(leds.file, "leds.kicad_sch");
    let n = leds
        .notes
        .iter()
        .find(|n| n.lines[0].starts_with("220R series"))
        .unwrap();
    assert_eq!(n.lines.len(), 8);
    assert_eq!(
        n.lines[1],
        "100k pull-down R41 on LED_DIN_R holds DIN low while P0.06 is"
    );
    assert_eq!(
        n.lines[7],
        "would back-power the ring through its ESD diode."
    );
    assert_eq!((n.at, n.angle, n.size), (pt("15.24", "40.64"), 0, 12_700));
    assert_eq!(n.align, HAlign::Left);
    assert!(n.valign_top && n.italic && !n.bold);
    // A bold heading.
    let h = leds
        .notes
        .iter()
        .find(|n| n.lines == ["LED data input"])
        .unwrap();
    assert!(h.bold);
}

// ---------------------------------------------------------------------------
// check: the cross-check against the netlist's parts.

#[test]
fn vendored_boards_are_clean() {
    for (board, comps, pins) in [("main", 201, 657), ("base", 21, 81)] {
        let s = read(board);
        let p = parts(board);
        let c = cross_check(&s, &p);
        assert_eq!(
            (c.components, c.pins, c.pins_drawn),
            (comps, pins, pins),
            "{board}"
        );
        assert!(c.problems.is_empty(), "{board}: {:#?}", c.problems);
        assert!(c.drawable());
        // Every pin of the parts is connected in these netlists (KiCad
        // writes an unconnected pin on its own `unconnected-(...)` net).
        let unconnected = p
            .values()
            .flat_map(|pp| pp.pins.values())
            .filter(|n| n.as_deref().is_some_and(|n| n.starts_with("unconnected-")))
            .count();
        assert_eq!(unconnected, if board == "main" { 22 } else { 2 });
    }
}

/// Remove the balanced S-expression that starts at `needle`.
fn cut(text: &str, needle: &str) -> String {
    let i = text
        .find(needle)
        .unwrap_or_else(|| panic!("{needle:?} not found"));
    let mut depth = 0i32;
    let mut in_str = false;
    let b = text.as_bytes();
    let mut j = i;
    loop {
        match b[j] {
            b'"' if b[j - 1] != b'\\' => in_str = !in_str,
            b'(' if !in_str => depth += 1,
            b')' if !in_str => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        j += 1;
    }
    format!("{}{}", &text[..i], &text[j + 1..])
}

#[test]
fn negative_controls_make_the_board_a_table() {
    let p = parts("main");
    let root = root_name("main");
    let edit = |f: &dyn Fn(&str) -> String| {
        let mut t = texts("main");
        let d = t.get_mut("detent.kicad_sch").unwrap();
        *d = f(d);
        let s = read_schematic_texts(&t, &root).unwrap();
        cross_check(&s, &p)
    };

    // A moved symbol: U40 one grid step to the right. Its pins dangle.
    let at = "(lib_id \"dial_spinner:DRV8837DSGR\")\n\t\t(at 43.18 63.5 0)";
    let c = edit(&|d: &str| {
        assert_eq!(d.matches(at).count(), 1);
        d.replacen(
            at,
            "(lib_id \"dial_spinner:DRV8837DSGR\")\n\t\t(at 44.45 63.5 0)",
            1,
        )
    });
    assert!(!c.drawable());
    let pg = "check 4: page 7 (/Detent actuator & home sensor/): U40";
    let want: Vec<String> = [
        "pin 8 (net +3V3, 41 nodes) at (31.75, 59.69) mm",
        "pin 6 (net MOT_A_IN1, 2 nodes) at (31.75, 62.23) mm",
        "pin 5 (net MOT_A_IN2, 2 nodes) at (31.75, 64.77) mm",
        "pin 7 (net MOT_NSLEEP, 4 nodes) at (31.75, 67.31) mm",
        "pin 2 (net /Detent actuator & home sensor/MOT_A_OUT1, 2 nodes) at (57.15, 62.23) mm",
        "pin 3 (net /Detent actuator & home sensor/MOT_A_OUT2, 2 nodes) at (57.15, 64.77) mm",
        "pin 1 (net VSYS, 19 nodes) at (44.45, 53.34) mm",
        "pin 4 (net GND, 191 nodes) at (44.45, 73.66) mm",
        // The exposed pad, hidden under pin 4: a pin of the same symbol
        // does not count as something to touch.
        "pin 9 (net GND, 191 nodes) at (44.45, 73.66) mm",
    ]
    .iter()
    .map(|p| format!("{pg} {p} touches nothing"))
    .collect();
    assert_eq!(c.problems, want);
    assert_eq!(c.pins_drawn, 657);

    // A renamed reference: U40 annotated as U99.
    let c = edit(&|d: &str| {
        assert_eq!(d.matches("(reference \"U40\")").count(), 1);
        d.replace("(reference \"U40\")", "(reference \"U99\")")
    });
    assert_eq!(
        c.problems,
        [
            "check 1: page 7 (/Detent actuator & home sensor/): symbol U99 \
             (dial_spinner:DRV8837DSGR) is not a component of the board",
            "check 2: U40 (sheet /Detent actuator & home sensor/) is not drawn",
        ]
    );
    assert!(!c.drawable());
    assert_eq!(c.pins_drawn, 657 - 9);

    // A removed pin: the DRV8837's VCC pin is gone from the library
    // symbol, so pin 8 of U40 and U41 is not drawn.
    let c = edit(&|d: &str| cut(d, "(pin power_in line\n\t\t\t\t\t(at -12.7 3.81 0)"));
    assert_eq!(
        c.problems,
        [
            "check 3: U40 pin 8 is not drawn",
            "check 3: U41 pin 8 is not drawn"
        ]
    );
    assert!(!c.drawable());
    assert_eq!(c.pins_drawn, 655);
}

// ---------------------------------------------------------------------------
// svg: determinism, one element per pin, ids, slots.

fn render_all(board: &str, s: &Schematic, p: &Parts) -> Vec<String> {
    let annot = Annot { board, parts: p };
    let opts = SvgOpts { value_slots: true };
    s.pages
        .iter()
        .map(|pg| render_page(pg, &annot, &opts))
        .collect()
}

/// Attribute `name` of the first tag in `s`.
fn attr<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let k = format!(" {name}=\"");
    let i = s.find(&k)? + k.len();
    let j = s[i..].find('"')?;
    Some(&s[i..i + j])
}

#[test]
fn svgs_are_deterministic_with_one_element_per_pin() {
    for board in ["main", "base"] {
        let s = read(board);
        let p = parts(board);
        let a = render_all(board, &s, &p);
        let b = render_all(board, &read(board), &p);
        assert_eq!(a, b, "{board}: two renders differ");

        let mut ids: BTreeMap<String, usize> = BTreeMap::new();
        let mut pin_elems: BTreeMap<String, usize> = BTreeMap::new();
        let mut slots = 0;
        for svg in &a {
            assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""));
            assert!(svg.ends_with("</svg>\n"));
            // No style attribute or element, no script.
            assert!(
                !svg.contains(" style=") && !svg.contains("<style") && !svg.contains("<script")
            );
            // Ids are unique within a page and over the board.
            let mut page_ids = BTreeSet::new();
            for part in svg.split(" id=\"").skip(1) {
                let id = &part[..part.find('"').unwrap()];
                assert!(
                    page_ids.insert(id.to_string()),
                    "{board}: {id} twice on a page"
                );
                *ids.entry(id.to_string()).or_default() += 1;
            }
            // Each pin element: its id is pin_id of its data attributes, a
            // visible one has a slot parallel to its pin, centred on its
            // midpoint, on the side away from the pin number.
            for g in svg.split("<g class=\"pin\"").skip(1) {
                let head = &g[..g.find('>').unwrap()];
                let id = attr(head, "id").unwrap();
                let (bd, r, pn) = (
                    attr(head, "data-board").unwrap(),
                    attr(head, "data-ref").unwrap(),
                    attr(head, "data-pin").unwrap(),
                );
                assert_eq!(bd, board);
                assert_eq!(id, pin_id(bd, r, pn));
                assert!(attr(head, "data-name").is_some() && attr(head, "data-net").is_some());
                *pin_elems.entry(id.to_string()).or_default() += 1;
                let net = attr(head, "data-net").unwrap();
                assert_eq!(
                    Some(net.replace("&amp;", "&").as_str()),
                    p[r].pins[pn].as_deref(),
                    "{id}"
                );
                if head.contains("data-hidden=\"1\"") {
                    assert!(head.ends_with('/'), "{id}: a hidden pin has no content");
                    continue;
                }
                let body = &g[..g.find("</g>").unwrap()];
                let slot = body.find("<text class=\"pv\"").map(|i| &body[i..]);
                let slot = slot.unwrap_or_else(|| panic!("{id}: no slot"));
                slots += 1;
                assert_eq!(attr(slot, "font-size"), Some("1"));
                let line = body.find("<line").map(|i| &body[i..]);
                let Some(line) = line else { continue };
                let (x1, y1, x2, y2) = (
                    mm(attr(line, "x1").unwrap()),
                    mm(attr(line, "y1").unwrap()),
                    mm(attr(line, "x2").unwrap()),
                    mm(attr(line, "y2").unwrap()),
                );
                let (sx, sy) = (mm(attr(slot, "x").unwrap()), mm(attr(slot, "y").unwrap()));
                let rotated = attr(slot, "transform").is_some();
                if x1 == x2 {
                    assert!(rotated, "{id}: a vertical pin's slot is vertical");
                    assert_eq!(sy, (y1 + y2).div_euclid(2), "{id}");
                    assert_eq!((sx - x1).abs(), 2_032, "{id}");
                } else {
                    assert_eq!(y1, y2, "{id}: pins are horizontal or vertical");
                    assert!(!rotated, "{id}: a horizontal pin's slot is horizontal");
                    assert_eq!(sx, (x1 + x2).div_euclid(2), "{id}");
                    assert_eq!((sy - y1).abs(), 2_032, "{id}");
                }
                // The number, when drawn, is on the other side.
                if let Some(i) = body.find("<text class=\"pnum\"") {
                    let num = &body[i..];
                    let (nx, ny) = (mm(attr(num, "x").unwrap()), mm(attr(num, "y").unwrap()));
                    if x1 == x2 {
                        assert!((nx - x1).signum() == -(sx - x1).signum(), "{id}");
                    } else {
                        assert!((ny - y1).signum() == -(sy - y1).signum(), "{id}");
                    }
                }
            }
        }
        // Every pin of the parts has exactly one element.
        let want: BTreeSet<String> = p
            .iter()
            .flat_map(|(r, pp)| pp.pins.keys().map(move |n| pin_id(board, r, n)))
            .collect();
        let got: BTreeSet<String> = pin_elems.keys().cloned().collect();
        assert_eq!(got, want, "{board}");
        assert!(pin_elems.values().all(|n| *n == 1), "{board}");
        assert!(ids.values().all(|n| *n == 1), "{board}: an id on two pages");
        let hidden = a
            .iter()
            .map(|s| s.matches("data-hidden=\"1\"").count())
            .sum::<usize>();
        assert_eq!(slots + hidden, want.len(), "{board}");
        // Hidden pins stacked under visible ones: the DRV8837s' exposed
        // pads, four MDBT50Q pins, one each on the TPD4E05U06 and the
        // LIS2DW12; six on the base board's USB-C receptacle.
        assert_eq!(hidden, if board == "main" { 8 } else { 6 }, "{board}");
    }
}

#[test]
fn text_is_escaped_in_the_drawing() {
    let s = read("main");
    let p = parts("main");
    let a = render_all("main", &s, &p);
    // The root's sheet names hold "&" and the root note an em dash.
    assert!(a[0].contains(">Power &amp; link</text>"));
    assert!(a[0].contains("data-names=\"/\""));
    assert!(a[1].contains("data-names=\"/Power &amp; link/\""));
    assert!(a[0].contains("dial-me-spinner rev A \u{2014} generated"));
    // Pin names with KiCad's overbar markup.
    assert!(a[2].contains("data-name=\"~{CS}\""));
    assert!(a[2].contains("<tspan text-decoration=\"overline\">CS</tspan>"));
    // A board id that needs escaping in the id and in the attributes.
    let annot = Annot {
        board: "a&b",
        parts: &p,
    };
    let detent = s
        .pages
        .iter()
        .find(|p| p.file == "detent.kicad_sch")
        .unwrap();
    let svg = render_page(detent, &annot, &SvgOpts { value_slots: false });
    assert!(svg.contains("data-board=\"a&amp;b\""));
    assert!(svg.contains("id=\"p-a_26b-U40-8\""));
    assert!(!svg.contains("class=\"pv\""));
}

// ---------------------------------------------------------------------------
// G2: the golden hashes.

fn sha256_hex(data: &[u8]) -> String {
    sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn golden(board: &str) {
    let s = read(board);
    let p = parts(board);
    let svgs = render_all(board, &s, &p);
    let mut text = String::new();
    for (page, svg) in s.pages.iter().zip(&svgs) {
        text.push_str(&format!(
            "{}  {board}/{}.svg\n",
            sha256_hex(svg.as_bytes()),
            page.number
        ));
    }
    let path = repo().join(format!("tests/golden/schematic/dms-{board}.sha256"));
    if std::env::var("BB_SCHEMATIC_GOLDEN_UPDATE").as_deref() == Ok("1") {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &text).unwrap();
        // The SVGs themselves, for review, next to the target directory.
        if let Ok(dir) = std::env::var("BB_SCHEMATIC_SVG_OUT") {
            let d = Path::new(&dir).join(board);
            std::fs::create_dir_all(&d).unwrap();
            for (page, svg) in s.pages.iter().zip(&svgs) {
                std::fs::write(d.join(format!("{}.svg", page.number)), svg).unwrap();
            }
        }
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "{}: {e}; write it with BB_SCHEMATIC_GOLDEN_UPDATE=1 (make schematic-golden-update)",
            path.display()
        )
    });
    assert_eq!(
        text,
        want,
        "{board}: the SVGs differ from {} (a change to the drawing needs a reviewed \
         BB_SCHEMATIC_GOLDEN_UPDATE=1 run)",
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

// ---------------------------------------------------------------------------
// G3: the orientation fixture.

/// Every pin of the fixture at its hand-computed connection point: the
/// symbol at its grid position plus M (x, -y) of the library point, with
/// M from KiCad's table and the mirror applied after the rotation.
/// Columns: reference, pin, angle, mirror, x, y (mm). The fixture is
/// generated from the same rules by a script independent of this crate;
/// each pin ends on a wire that leads to a label.
const ORIENT: &[(&str, &str, i32, &str, &str, &str)] = &[
    ("U1", "1", 0, "-", "20.32", "27.94"),
    ("U1", "2", 0, "-", "30.48", "31.75"),
    ("U1", "3", 0, "-", "25.4", "36.83"),
    ("U2", "1", 0, "x", "45.72", "33.02"),
    ("U2", "2", 0, "x", "55.88", "29.21"),
    ("U2", "3", 0, "x", "50.8", "24.13"),
    ("U3", "1", 0, "y", "81.28", "27.94"),
    ("U3", "2", 0, "y", "71.12", "31.75"),
    ("U3", "3", 0, "y", "76.2", "36.83"),
    ("U4", "1", 90, "-", "99.06", "35.56"),
    ("U4", "2", 90, "-", "102.87", "25.4"),
    ("U4", "3", 90, "-", "107.95", "30.48"),
    ("U5", "1", 90, "x", "124.46", "25.4"),
    ("U5", "2", 90, "x", "128.27", "35.56"),
    ("U5", "3", 90, "x", "133.35", "30.48"),
    ("U6", "1", 90, "y", "154.94", "35.56"),
    ("U6", "2", 90, "y", "151.13", "25.4"),
    ("U6", "3", 90, "y", "146.05", "30.48"),
    ("U7", "1", 180, "-", "30.48", "63.5"),
    ("U7", "2", 180, "-", "20.32", "59.69"),
    ("U7", "3", 180, "-", "25.4", "54.61"),
    ("U8", "1", 180, "x", "55.88", "58.42"),
    ("U8", "2", 180, "x", "45.72", "62.23"),
    ("U8", "3", 180, "x", "50.8", "67.31"),
    ("U9", "1", 180, "y", "71.12", "63.5"),
    ("U9", "2", 180, "y", "81.28", "59.69"),
    ("U9", "3", 180, "y", "76.2", "54.61"),
    ("U10", "1", 270, "-", "104.14", "55.88"),
    ("U10", "2", 270, "-", "100.33", "66.04"),
    ("U10", "3", 270, "-", "95.25", "60.96"),
    ("U11", "1", 270, "x", "129.54", "66.04"),
    ("U11", "2", 270, "x", "125.73", "55.88"),
    ("U11", "3", 270, "x", "120.65", "60.96"),
    ("U12", "1", 270, "y", "149.86", "55.88"),
    ("U12", "2", 270, "y", "153.67", "66.04"),
    ("U12", "3", 270, "y", "158.75", "60.96"),
    ("R1", "1", 0, "-", "25.4", "102.87"),
    ("R1", "2", 0, "-", "25.4", "110.49"),
    ("R2", "1", 0, "x", "50.8", "110.49"),
    ("R2", "2", 0, "x", "50.8", "102.87"),
    ("R3", "1", 0, "y", "76.2", "102.87"),
    ("R3", "2", 0, "y", "76.2", "110.49"),
    ("R4", "1", 90, "-", "97.79", "106.68"),
    ("R4", "2", 90, "-", "105.41", "106.68"),
    ("R5", "1", 90, "x", "123.19", "106.68"),
    ("R5", "2", 90, "x", "130.81", "106.68"),
    ("R6", "1", 90, "y", "156.21", "106.68"),
    ("R6", "2", 90, "y", "148.59", "106.68"),
    ("R7", "1", 180, "-", "25.4", "140.97"),
    ("R7", "2", 180, "-", "25.4", "133.35"),
    ("R8", "1", 180, "x", "50.8", "133.35"),
    ("R8", "2", 180, "x", "50.8", "140.97"),
    ("R9", "1", 180, "y", "76.2", "140.97"),
    ("R9", "2", 180, "y", "76.2", "133.35"),
    ("R10", "1", 270, "-", "105.41", "137.16"),
    ("R10", "2", 270, "-", "97.79", "137.16"),
    ("R11", "1", 270, "x", "130.81", "137.16"),
    ("R11", "2", 270, "x", "123.19", "137.16"),
    ("R12", "1", 270, "y", "148.59", "137.16"),
    ("R12", "2", 270, "y", "156.21", "137.16"),
];

fn orient_text() -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/orient/orient.kicad_sch"),
    )
    .unwrap()
}

/// The fixture's parts: every ASYM pin k on net A, B or C, every R pin on
/// D or E, so each net has twelve nodes and check 4 applies to every pin.
fn orient_parts() -> Parts {
    let mut p = Parts::new();
    for k in 1..=12 {
        let mut u = BTreeMap::new();
        for (n, net) in [("1", "A"), ("2", "B"), ("3", "C")] {
            u.insert(n.to_string(), Some(net.to_string()));
        }
        p.insert(
            format!("U{k}"),
            PartPins {
                sheet: "/".into(),
                pins: u,
            },
        );
        let mut r = BTreeMap::new();
        for (n, net) in [("1", "D"), ("2", "E")] {
            r.insert(n.to_string(), Some(net.to_string()));
        }
        p.insert(
            format!("R{k}"),
            PartPins {
                sheet: "/".into(),
                pins: r,
            },
        );
    }
    p
}

fn orient(text: String) -> Schematic {
    let mut files = BTreeMap::new();
    files.insert("orient.kicad_sch".to_string(), text);
    read_schematic_texts(&files, "orient.kicad_sch").unwrap()
}

#[test]
fn twelve_orientations() {
    let s = orient(orient_text());
    assert_eq!(s.pages.len(), 1);
    let page = &s.pages[0];
    assert_eq!(page.symbols.len(), 24);
    let mut got = Vec::new();
    for sym in &page.symbols {
        for p in &sym.pins {
            got.push((sym.reference.as_str(), p.number.as_str(), p.at));
        }
    }
    let want: Vec<(&str, &str, Pt)> = ORIENT.iter().map(|e| (e.0, e.1, pt(e.4, e.5))).collect();
    assert_eq!(got, want);
    // Each symbol's orientation as the file gives it, and the pin root one
    // pin length towards the body.
    for (sym, chunk) in page
        .symbols
        .iter()
        .zip(ORIENT.chunks(3).take(12).chain(ORIENT[36..].chunks(2)))
    {
        let (a, m) = (chunk[0].2, chunk[0].3);
        let mirror = match m {
            "x" => bb_kicad::geom::Mirror::X,
            "y" => bb_kicad::geom::Mirror::Y,
            _ => bb_kicad::geom::Mirror::None,
        };
        assert_eq!(
            sym.xf,
            bb_kicad::geom::Xf::from_at(a, mirror).unwrap(),
            "{}",
            sym.reference
        );
        for p in &sym.pins {
            let d = p.root - p.at;
            let len = if sym.reference.starts_with('U') {
                25_400
            } else {
                12_700
            };
            assert_eq!(d.x.abs() + d.y.abs(), len, "{} {}", sym.reference, p.number);
            assert!(d.x == 0 || d.y == 0);
        }
    }
    // Every pin ends on a wire whose other end carries a label.
    let ends: BTreeSet<Pt> = page.wires.iter().flat_map(|(a, b)| [*a, *b]).collect();
    let labels: BTreeSet<Pt> = page.labels.iter().map(|l| l.at).collect();
    for (r, n, p) in &want {
        assert!(ends.contains(p), "{r} pin {n} is not on a wire end");
        let w = page.wires.iter().find(|(a, _)| a == p).unwrap();
        assert!(
            labels.contains(&w.1),
            "{r} pin {n}: its wire leads to no label"
        );
    }
    let c = cross_check(&s, &orient_parts());
    assert_eq!((c.components, c.pins, c.pins_drawn), (24, 60, 60));
    assert!(c.problems.is_empty(), "{:#?}", c.problems);
    // The renderer: every pin element and slot, deterministically.
    let parts = orient_parts();
    let annot = Annot {
        board: "orient",
        parts: &parts,
    };
    let svg = render_page(page, &annot, &SvgOpts { value_slots: true });
    assert_eq!(
        svg,
        render_page(page, &annot, &SvgOpts { value_slots: true })
    );
    assert_eq!(svg.matches("<g class=\"pin\"").count(), 60);
    assert_eq!(svg.matches("<text class=\"pv\"").count(), 60);
}

#[test]
fn a_wrong_mirror_dangles() {
    // U2 is (0, mirror x); written as mirror y its pins miss their wires.
    let text = orient_text();
    let u2 = "(at 50.8 30.48 0) (mirror x)";
    assert_eq!(text.matches(u2).count(), 1);
    let s = orient(text.replace(u2, "(at 50.8 30.48 0) (mirror y)"));
    let c = cross_check(&s, &orient_parts());
    assert_eq!(
        c.problems,
        [
            "check 4: page 1 (/): U2 pin 1 (net A, 12 nodes) at (55.88, 27.94) mm touches nothing",
            "check 4: page 1 (/): U2 pin 2 (net B, 12 nodes) at (45.72, 31.75) mm touches nothing",
            "check 4: page 1 (/): U2 pin 3 (net C, 12 nodes) at (50.8, 36.83) mm touches nothing",
        ]
    );
    assert!(!c.drawable());
}

/// SHA-256 (FIPS 180-4) for the golden hashes. A copy of `bbpkg`'s, so
/// that `bb-kicad` keeps no dependency (`Cargo.lock` unchanged).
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
        assert_eq!(
            hex(digest(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex(digest(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }
}
