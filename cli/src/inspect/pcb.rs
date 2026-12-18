//! The layout of each board (ADR-017 Amendment 3): located from the board's
//! source in `bb.toml` as the schematic is, read and drawn by `bb-kicad`,
//! cross-checked against `board.bbm`'s parts, rendered once at startup as
//! two SVGs, the board seen from the front (`top`) and from the back
//! (`bottom`).
//!
//! No `bb.toml` key is added: the layout is the `x.kicad_pcb` next to the
//! board's `x.kicad_pro` or `x.net`. A board without one has no layout
//! (`pcb: null` in `board.json`). A layout that does not read, has a
//! version this `bb` refuses, or fails the cross-check is listed with its
//! reasons and not drawn. None of these fails the run, and the layout is
//! not board content: `board.bbm` and `bb.lock` never depend on it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use bb_kicad::check::Parts;
use bb_kicad::pcb::{cross_check_pcb, read_layout, render_layout, view_box, PcbAnnot, Side};

use crate::project::Source;

/// The two views, in the order `board.json` lists them.
pub const SIDES: [Side; 2] = [Side::Top, Side::Bottom];

/// One board's layout, or why it is not drawn.
#[derive(Default)]
pub struct Drawing {
    /// A layout file is next to the board's source. Without one, the
    /// board has no layout and nothing else here is set.
    pub present: bool,
    /// The file as `file_of` labels it (never an absolute path, which
    /// would reach `board.json` and the SVGs' `data-file`).
    pub file: String,
    /// The layout read and passed the cross-check: both views are drawn.
    pub drawn: bool,
    /// Why it is not drawn: the read error, or the cross-check's problems.
    pub problems: Vec<String>,
    /// The reader's warnings (the version, the kinds it does not draw) and
    /// the cross-check's.
    pub warnings: Vec<String>,
    /// Side key ("top", "bottom") -> SVG (only when drawn).
    pub svgs: BTreeMap<String, String>,
    /// The view box's size, in nanometres.
    pub w_nm: i64,
    pub h_nm: i64,
    pub footprints: usize,
    pub pads: usize,
    /// References of the footprints that are not parts, in file order.
    pub extra_footprints: Vec<String>,
    /// The copper layers in stack order (F.Cu first, B.Cu last).
    pub layers: Vec<String>,
}

/// The layout file of a board source: its label (for messages,
/// `board.json` and the SVGs; `super::source_label`: as `bb.toml` writes
/// it when that is inside the project, never an absolute path) and its
/// path.
pub fn file_of(project_dir: &Path, source: &Source) -> (String, PathBuf) {
    let rel = match source {
        Source::Netlist(p) | Source::Kicad(p) => p,
    };
    let p = Path::new(rel).with_extension("kicad_pcb");
    (super::source_label(project_dir, &p), project_dir.join(p))
}

/// A board net's name from a PCB net name (ADR-007 D7): `<board>:<name>`
/// in a project of more than one board, else the name.
pub fn qualify(board: &str, multi: bool, name: &str) -> String {
    if multi {
        format!("{board}:{name}")
    } else {
        name.to_string()
    }
}

/// Read, cross-check and render one board's layout. `file` is the layout
/// as the project names it and its path; `parts` and `nets` are the
/// board's parts and nets from `board.bbm`; `multi` is true when the
/// project has more than one board.
pub fn draw(
    board: &str,
    file: Option<(&str, &Path)>,
    parts: &Parts,
    nets: &BTreeSet<String>,
    multi: bool,
) -> Drawing {
    let mut d = Drawing::default();
    let Some((label, path)) = file else {
        return d;
    };
    if !path.is_file() {
        return d;
    }
    d.present = true;
    d.file = label.to_string();
    let l = match read_layout(path, label) {
        Ok(l) => l,
        Err(e) => {
            // Named once: the reader may name the file itself.
            d.problems.push(if e.starts_with(label) {
                e
            } else {
                format!("{label}: {e}")
            });
            return d;
        }
    };
    d.layers.clone_from(&l.copper);
    let q = |n: &str| -> String { qualify(board, multi, n) };
    let annot = PcbAnnot {
        board,
        parts,
        qualify: &q,
        nets,
    };
    let c = cross_check_pcb(&l, &annot);
    d.footprints = c.footprints;
    d.pads = c.pads;
    d.extra_footprints.clone_from(&c.extra_footprints);
    d.problems.clone_from(&c.problems);
    // The cross-check's warnings (the reader's among them), and any of the
    // reader's they leave out, each once.
    for w in c.warnings.iter().chain(l.warnings.iter()) {
        if !d.warnings.contains(w) {
            d.warnings.push(w.clone());
        }
    }
    let (_, _, w, h) = view_box(&l);
    d.w_nm = w;
    d.h_nm = h;
    if !c.drawable() {
        return d;
    }
    d.drawn = true;
    for side in SIDES {
        d.svgs
            .insert(side.key().to_string(), render_layout(&l, side, &annot));
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
    }

    /// The board nets of `board` in a map.
    fn nets_of(map: &crate::inspect::map::InspectMap, board: &str) -> BTreeSet<String> {
        map.nets
            .iter()
            .filter(|(_, n)| n.board == board)
            .map(|(k, _)| k.clone())
            .collect()
    }

    fn map_of(dir: &Path) -> crate::inspect::map::InspectMap {
        let bbm =
            bbcore::board::Board::parse(&std::fs::read_to_string(dir.join("board.bbm")).unwrap())
                .unwrap();
        let scope = crate::elab::InspectScope::default();
        crate::inspect::map::build(&bbm, &scope, &[], "main:U10", &[])
    }

    /// ADR-017 Amendment 3: E1's main board, with `Parts` and nets from
    /// `board.bbm`: drawn, both views, the counts the amendment measured,
    /// every part pin's pad present with its `data-pin`, every pad id
    /// once, the same bytes twice, and the served SVGs equal stream A's
    /// golden ones (for a single board the display names are KiCad's).
    #[test]
    fn layout_of_e1() {
        let dir = repo().join("examples/dial-me-spinner");
        let map = map_of(&dir);
        let p = crate::project::Project::read(&dir).unwrap();
        let (label, path) = file_of(&dir, &p.boards[0].source);
        assert_eq!(label, "kicad/main/dial-me-spinner-main.kicad_pcb");
        let nets = nets_of(&map, "main");
        let parts = &map.boards[0].parts;
        let d = draw("main", Some((&label, &path)), parts, &nets, false);
        assert!(d.present && d.drawn, "{:?}", d.problems);
        assert!(d.problems.is_empty(), "{:?}", d.problems);
        assert_eq!((d.footprints, d.pads), (209, 699));
        assert_eq!(d.extra_footprints.len(), 8, "{:?}", d.extra_footprints);
        assert_eq!(d.layers.first().map(String::as_str), Some("F.Cu"));
        assert_eq!(d.layers.last().map(String::as_str), Some("B.Cu"));
        assert!(d.w_nm > 0 && d.h_nm > 0);
        assert_eq!(
            d.svgs.keys().map(String::as_str).collect::<Vec<_>>(),
            ["bottom", "top"]
        );
        for (side, svg) in &d.svgs {
            assert!(svg.starts_with("<svg "), "{side}");
            assert!(svg.contains(&format!("data-side=\"{side}\"")), "{side}");
            assert!(svg.contains("data-board=\"main\""), "{side}");
            assert!(!svg.contains("style="), "{side}: no style attribute");
            assert!(!svg.contains("<style"), "{side}: no style element");
            assert!(!svg.contains(&*repo().to_string_lossy()), "{side}: no path");
            // 699 pads less the four paste apertures of U40 and U41 (on
            // B.Paste only: no copper, not drawn).
            assert_eq!(svg.matches("<g class=\"pad\"").count(), 695, "{side}");
            // Every pin of board.bbm's parts has its pad, linked to the
            // pin's id on the sheets.
            for (r, pp) in parts {
                for n in pp.pins.keys() {
                    let id = bb_kicad::svg::pin_id("main", r, n);
                    assert!(
                        svg.contains(&format!("data-pin=\"{id}\"")),
                        "{side}: no pad for {r} pin {n}"
                    );
                }
            }
            // Every pad id once.
            let mut ids: Vec<&str> = svg
                .match_indices("<g class=\"pad\" id=\"")
                .map(|(i, m)| {
                    let rest = &svg[i + m.len()..];
                    &rest[..rest.find('"').unwrap()]
                })
                .collect();
            let n = ids.len();
            ids.sort_unstable();
            ids.dedup();
            assert_eq!(ids.len(), n, "{side}: a repeated pad id");
        }
        let again = draw("main", Some((&label, &path)), parts, &nets, false);
        assert_eq!(d.svgs, again.svgs, "the same bytes twice");
        // Stream A's goldens: one line per view, "<sha256>  <name>", the
        // name ending in the side.
        let want =
            std::fs::read_to_string(repo().join("tests/golden/pcb/dms-main.sha256")).unwrap();
        let mut seen = 0;
        for line in want.lines().filter(|l| !l.trim().is_empty()) {
            let (hash, name) = line.split_once("  ").unwrap_or_else(|| {
                panic!(
                    "tests/golden/pcb/dms-main.sha256: {line:?} is not a \"<sha256>  <name>\" \
                     line; run make pcb-golden-update (and review the SVGs)"
                )
            });
            let stem = name.trim().trim_end_matches(".svg");
            let side = if stem.ends_with("top") {
                "top"
            } else if stem.ends_with("bottom") {
                "bottom"
            } else {
                continue;
            };
            assert_eq!(
                bbpkg::sha256::hex_digest(d.svgs[side].as_bytes()),
                hash,
                "{name}"
            );
            seen += 1;
        }
        assert_eq!(seen, 2, "both views in {want}");
    }

    /// In a project of more than one board, every copper net is the
    /// importer's qualified name (`base:GND`), so the cross-check holds on
    /// both boards of the system and no unqualified net reaches the SVG.
    #[test]
    fn system_layouts_are_qualified() {
        let dir = repo().join("examples/dial-me-spinner/system");
        let map = map_of(&dir);
        assert_eq!(map.boards.len(), 2);
        let p = crate::project::Project::read(&dir).unwrap();
        for (board, fps, pads, extra) in [("main", 209, 699, 8), ("base", 25, 102, 4)] {
            let src = &p.boards.iter().find(|b| b.id == board).unwrap().source;
            let (label, path) = file_of(&dir, src);
            // The source leaves the project directory (../kicad): the file
            // name alone.
            assert_eq!(label, format!("dial-me-spinner-{board}.kicad_pcb"));
            let mb = map.boards.iter().find(|b| b.name == board).unwrap();
            let d = draw(
                board,
                Some((&label, &path)),
                &mb.parts,
                &nets_of(&map, board),
                true,
            );
            assert!(d.drawn, "{board}: {:?}", d.problems);
            assert_eq!(d.file, label);
            assert_eq!(
                (d.footprints, d.pads, d.extra_footprints.len()),
                (fps, pads, extra),
                "{board}"
            );
            let svg = &d.svgs["top"];
            // The SVG names its file without a directory outside the
            // project and without a rooted path.
            let name = std::path::Path::new(&label).file_name().unwrap();
            assert!(
                svg.contains(&format!("data-file=\"{}\"", name.to_string_lossy())),
                "{board}"
            );
            assert!(!svg.contains("data-file=\"/") && !svg.contains("data-file=\".."));
            assert!(
                svg.contains(&format!("data-net=\"{board}:GND\"")),
                "{board}"
            );
            for (i, m) in svg.match_indices("data-net=\"") {
                let rest = &svg[i + m.len()..];
                let v = &rest[..rest.find('"').unwrap()];
                assert!(
                    v.is_empty() || v.starts_with(&format!("{board}:")),
                    "{board}: an unqualified net {v:?}"
                );
            }
        }
        assert_eq!(qualify("base", true, "GND"), "base:GND");
        let leaf = "/LED ring/LED_DIN";
        assert_eq!(qualify("main", false, leaf), leaf);
    }

    /// A board without a layout has none; a layout that does not read is
    /// listed with its reason and not drawn; nothing fails.
    #[test]
    fn missing_and_unreadable_layouts() {
        let parts = Parts::new();
        let nets = BTreeSet::new();
        let d = draw("main", None, &parts, &nets, false);
        assert!(!d.present && !d.drawn);
        assert!(d.svgs.is_empty() && d.problems.is_empty());
        let nowhere = repo().join("examples/no-such/x.kicad_pcb");
        let d = draw(
            "main",
            Some(("x.kicad_pcb", &nowhere)),
            &parts,
            &nets,
            false,
        );
        assert!(!d.present && !d.drawn && d.file.is_empty());
        let tmp = std::env::temp_dir().join(format!("bb-inspect-pcb-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let bad = tmp.join("x.kicad_pcb");
        std::fs::write(&bad, "(kicad_pcb (version 20171130) (generator pcbnew))\n").unwrap();
        let lbl = "kicad/x.kicad_pcb";
        let d = draw("main", Some((lbl, &bad)), &parts, &nets, false);
        // The same layout named by an absolute source outside the project:
        // labelled by its file name, in `file` and in the problems.
        let e1 = repo().join("examples/dial-me-spinner");
        let abs = Source::Netlist(tmp.join("x.net").to_string_lossy().into_owned());
        let (alabel, apath) = file_of(&e1, &abs);
        let da = draw("main", Some((&alabel, &apath)), &parts, &nets, false);
        let _ = std::fs::remove_dir_all(&tmp);
        assert_eq!((alabel.as_str(), apath), ("x.kicad_pcb", bad));
        assert!(da.present && !da.drawn);
        assert_eq!(da.file, "x.kicad_pcb");
        assert!(
            da.problems[0].starts_with("x.kicad_pcb"),
            "{:?}",
            da.problems
        );
        assert!(
            !da.problems
                .iter()
                .any(|p| p.contains(&*tmp.to_string_lossy())),
            "{:?}",
            da.problems
        );
        assert!(d.present && !d.drawn && d.svgs.is_empty());
        assert_eq!(d.file, lbl);
        assert!(
            !d.problems.is_empty() && d.problems[0].starts_with(lbl),
            "{:?}",
            d.problems
        );
        // Never an absolute path: the problems reach board.json (D11).
        assert!(
            !d.problems[0].contains(&*tmp.to_string_lossy()),
            "{:?}",
            d.problems
        );
    }

    /// cli-pcb-1, D11: a label is never an absolute path. A source inside
    /// the project keeps its path as `bb.toml` writes it; an absolute one,
    /// or one that leaves the project directory, is named by its path
    /// relative to the project when it lies inside it, else by its file
    /// name. The schematic's root is named by the same rule.
    #[test]
    fn labels_are_never_absolute() {
        let e1 = repo().join("examples/dial-me-spinner");
        let sys = e1.join("system");
        let net = e1.join("kicad/main/dial-me-spinner-main.net");
        assert!(net.is_absolute());
        let abs = Source::Netlist(net.to_string_lossy().into_owned());
        let inside = "kicad/main/dial-me-spinner-main.kicad_pcb";
        let (label, path) = file_of(&e1, &abs);
        assert_eq!(label, inside);
        assert!(path.is_file());
        // A project directory given relative to the working directory.
        let cwd = std::env::current_dir().unwrap();
        let in_cwd = Source::Netlist(cwd.join("proj/kicad/x.net").to_string_lossy().into_owned());
        assert_eq!(file_of(Path::new("proj"), &in_cwd).0, "kicad/x.kicad_pcb");
        assert_eq!(file_of(Path::new("other"), &in_cwd).0, "x.kicad_pcb");
        // Outside the project: the file name alone.
        assert_eq!(file_of(&sys, &abs).0, "dial-me-spinner-main.kicad_pcb");
        let up = Source::Netlist("../kicad/main/dial-me-spinner-main.net".into());
        assert_eq!(file_of(&sys, &up).0, "dial-me-spinner-main.kicad_pcb");
        // Out and back in: the path inside the project.
        let back =
            Source::Kicad("../dial-me-spinner/kicad/main/dial-me-spinner-main.kicad_pro".into());
        assert_eq!(file_of(&e1, &back).0, inside);
        // Inside, as written.
        let dot = Source::Netlist("./kicad/main/dial-me-spinner-main.net".into());
        assert_eq!(
            file_of(&e1, &dot).0,
            "./kicad/main/dial-me-spinner-main.kicad_pcb"
        );
        let rel = Source::Netlist("kicad/x/../main/dial-me-spinner-main.net".into());
        assert_eq!(
            file_of(&e1, &rel).0,
            "kicad/x/../main/dial-me-spinner-main.kicad_pcb"
        );
        // The schematic's root.
        let root = crate::inspect::schematic::root_of;
        assert_eq!(
            root(&e1, &abs).0,
            "kicad/main/dial-me-spinner-main.kicad_sch"
        );
        assert_eq!(root(&sys, &abs).0, "dial-me-spinner-main.kicad_sch");
        assert_eq!(root(&sys, &up).0, "dial-me-spinner-main.kicad_sch");
    }
}
