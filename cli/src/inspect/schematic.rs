//! The schematic of each board (ADR-017 D9): located from the board's
//! source in `bb.toml`, read and drawn by `bb-kicad`, cross-checked against
//! `board.bbm`'s parts, rendered once at startup.
//!
//! No `bb.toml` key is added: a board imported with `kicad =
//! "x.kicad_pro"` has its root `x.kicad_sch` next to it (as `bb-kicad`'s
//! `read_project` finds it), and one imported with `netlist = "x.net"` has
//! `x.kicad_sch` next to the netlist. A missing root, a schematic that
//! does not read, and any problem of the cross-check show the board as a
//! table; none of them fails the run.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bb_kicad::check::{cross_check, Parts};
use bb_kicad::sheet::{read_schematic, Power};
use bb_kicad::svg::{render_page, Annot, SvgOpts};

use crate::project::Source;

/// One page of a drawn board.
pub struct PageInfo {
    /// The route key (ADR-017 Amendment 1): the page's position in page
    /// order, from 0, in decimal. Always a plain name, and unique on the
    /// board, where KiCad's page number is free text that can be missing
    /// or repeated.
    pub key: String,
    /// KiCad's page number, shown only.
    pub number: String,
    pub names: String,
    pub file: String,
    pub w_iu: i64,
    pub h_iu: i64,
}

/// One board's drawing, or why it is a table.
#[derive(Default)]
pub struct Drawing {
    /// Every check of D9 held: the board is drawn.
    pub drawn: bool,
    /// The cross-check's problems (or why there is no schematic).
    pub problems: Vec<String>,
    /// Unknown heads and items this build does not draw.
    pub warnings: Vec<String>,
    pub pages: Vec<PageInfo>,
    /// Route key -> SVG (only when drawn).
    pub svgs: BTreeMap<String, String>,
    /// (reference, pin number) -> (index into `pages`, hidden), for every
    /// pin a page draws (the first page that draws it).
    pub pin_pages: BTreeMap<(String, String), (usize, bool)>,
}

/// The root `.kicad_sch` of a board source: its label (for messages that
/// reach `board.json`; `super::source_label`: as `bb.toml` writes it when
/// that is inside the project, never an absolute path) and its path.
pub fn root_of(project_dir: &Path, source: &Source) -> (String, PathBuf) {
    let rel = match source {
        Source::Netlist(p) | Source::Kicad(p) => p,
    };
    let p = Path::new(rel).with_extension("kicad_sch");
    (super::source_label(project_dir, &p), project_dir.join(p))
}

/// Read, cross-check and render one board. `label` is the root as the
/// project names it (never an absolute path, which would reach
/// `board.json`).
pub fn draw(board: &str, root: Option<(&str, &Path)>, parts: &Parts) -> Drawing {
    let mut d = Drawing::default();
    let Some((label, path)) = root else {
        d.problems
            .push("no schematic: the board's source names no KiCad file".to_string());
        return d;
    };
    if !path.is_file() {
        d.problems.push(format!(
            "no schematic: {label} is not there (shown as a table)"
        ));
        return d;
    }
    let s = match read_schematic(path) {
        Ok(s) => s,
        Err(e) => {
            d.problems.push(format!("{label}: {e}"));
            return d;
        }
    };
    d.warnings.clone_from(&s.warnings);
    // A page number that is missing or repeated names no single sheet: the
    // sheet is still drawn and served by its key, but a sheet link that
    // carries that number cannot be followed (the page says so).
    let mut by_number: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for pg in &s.pages {
        by_number
            .entry(pg.number.as_str())
            .or_default()
            .push(pg.names.as_str());
    }
    for (n, sheets) in &by_number {
        if n.is_empty() {
            for names in sheets {
                d.warnings.push(format!(
                    "sheet {names} has no page number: it is listed by its position, and a \
                     sheet link to it cannot be followed"
                ));
            }
        } else if sheets.len() > 1 {
            d.warnings.push(format!(
                "page number {n:?} is carried by {} sheets ({}): a sheet link with that number \
                 cannot be followed",
                sheets.len(),
                sheets.join(", ")
            ));
        }
    }
    for (idx, pg) in s.pages.iter().enumerate() {
        d.pages.push(PageInfo {
            key: idx.to_string(),
            number: pg.number.clone(),
            names: pg.names.clone(),
            file: pg.file.clone(),
            w_iu: pg.paper.0,
            h_iu: pg.paper.1,
        });
        for sym in pg
            .symbols
            .iter()
            .filter(|x| x.power == Power::None && !x.reference.starts_with('#'))
        {
            for p in &sym.pins {
                d.pin_pages
                    .entry((sym.reference.clone(), p.number.clone()))
                    .and_modify(|e| {
                        // A visible drawing of the pin wins over a hidden one.
                        if e.1 && !p.hidden {
                            *e = (idx, false);
                        }
                    })
                    .or_insert((idx, p.hidden));
            }
        }
    }
    let check = cross_check(&s, parts);
    d.problems.clone_from(&check.problems);
    if !check.drawable() {
        return d;
    }
    d.drawn = true;
    let annot = Annot { board, parts };
    let opts = SvgOpts { value_slots: true };
    for (idx, pg) in s.pages.iter().enumerate() {
        d.svgs
            .insert(idx.to_string(), render_page(pg, &annot, &opts));
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
    }

    /// ADR-017 G1, review note 2.7: the SVGs the inspector serves for E1's
    /// main board, rendered with `Parts` from `board.bbm`, equal stream A's
    /// golden ones (rendered from the netlist's parts): for a single board
    /// the display names are the KiCad names, so the served SVGs are the
    /// golden ones byte for byte.
    #[test]
    fn served_svgs_equal_the_golden() {
        let dir = repo().join("examples/dial-me-spinner");
        let bbm =
            bbcore::board::Board::parse(&std::fs::read_to_string(dir.join("board.bbm")).unwrap())
                .unwrap();
        let scope = crate::elab::InspectScope::default();
        let map = crate::inspect::map::build(&bbm, &scope, &[], "main:U10", &[]);
        let p = crate::project::Project::read(&dir).unwrap();
        let (label, root) = root_of(&dir, &p.boards[0].source);
        assert_eq!(label, "kicad/main/dial-me-spinner-main.kicad_sch");
        let d = draw("main", Some((&label, &root)), &map.boards[0].parts);
        assert!(d.drawn, "{:?}", d.problems);
        assert!(d.problems.is_empty());
        assert_eq!(d.svgs.len(), 7);
        let mut text = String::new();
        for (page, svg) in d.pages.iter().map(|p| (&p.number, &d.svgs[&p.key])) {
            text.push_str(&format!(
                "{}  main/{page}.svg\n",
                bbpkg::sha256::hex_digest(svg.as_bytes())
            ));
        }
        let want =
            std::fs::read_to_string(repo().join("tests/golden/schematic/dms-main.sha256")).unwrap();
        assert_eq!(text, want);
        // Every pin of board.bbm is drawn on a page.
        assert_eq!(d.pin_pages.len(), 657);
    }

    /// ADR-017 Amendment 1: KiCad's page numbers are free text, so a sheet
    /// is routed by its position. E1's main board with page 3 renumbered
    /// "2" (a repeat), page 4 without a number and page 5 as "5 / A?#"
    /// (no plain name): every page is still drawn and served under its
    /// own key, no SVG replaces another, and the repeated and missing
    /// numbers are warnings that name the sheets.
    #[test]
    fn free_text_page_numbers_route_by_position() {
        let from = repo().join("examples/dial-me-spinner/kicad/main");
        let tmp = std::env::temp_dir().join(format!("bb-inspect-pages-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        for e in std::fs::read_dir(&from).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_some_and(|x| x == "kicad_sch") {
                std::fs::copy(&p, tmp.join(p.file_name().unwrap())).unwrap();
            }
        }
        let root = tmp.join("dial-me-spinner-main.kicad_sch");
        let text = std::fs::read_to_string(&root).unwrap();
        for n in ["3", "4", "5"] {
            assert_eq!(text.matches(&format!("(page \"{n}\")")).count(), 1);
        }
        let text = text
            .replace("(page \"3\")", "(page \"2\")")
            .replace("\t\t\t\t\t(page \"4\")\n", "")
            .replace("(page \"5\")", "(page \"5 / A?#\")");
        std::fs::write(&root, text).unwrap();
        let dir = repo().join("examples/dial-me-spinner");
        let bbm =
            bbcore::board::Board::parse(&std::fs::read_to_string(dir.join("board.bbm")).unwrap())
                .unwrap();
        let scope = crate::elab::InspectScope::default();
        let map = crate::inspect::map::build(&bbm, &scope, &[], "main:U10", &[]);
        let d = draw("main", Some(("x.kicad_sch", &root)), &map.boards[0].parts);
        let _ = std::fs::remove_dir_all(&tmp);
        assert!(d.drawn, "{:?}", d.problems);
        let numbers: Vec<&str> = d.pages.iter().map(|p| p.number.as_str()).collect();
        // In page order as `bb-kicad` sorts it (numbers first, then the
        // rest as text).
        assert_eq!(numbers, ["1", "2", "2", "6", "7", "", "5 / A?#"]);
        let keys: Vec<&str> = d.pages.iter().map(|p| p.key.as_str()).collect();
        assert_eq!(keys, ["0", "1", "2", "3", "4", "5", "6"]);
        assert_eq!(d.svgs.len(), 7, "one SVG per page, none overwritten");
        for k in &keys {
            // The key is a plain route name, served as it is.
            assert!(k.bytes().all(|c| c.is_ascii_digit()));
            assert!(d.svgs[*k].starts_with("<svg "));
        }
        assert_ne!(d.svgs["1"], d.svgs["2"], "the two pages numbered 2 differ");
        let w = d.warnings.join("\n");
        assert!(
            w.contains("page number \"2\" is carried by 2 sheets"),
            "{w}"
        );
        assert!(
            w.contains("has no page number: it is listed by its position"),
            "{w}"
        );
        // Every pin still has its page, by index.
        assert_eq!(d.pin_pages.len(), 657);
        assert!(d.pin_pages.values().all(|(i, _)| *i < d.pages.len()));
    }

    /// ADR-017 D11 and Amendment 3: a child sheet that is missing is named
    /// by its path relative to the root, as its parent's Sheetfile writes
    /// it, never by the project's absolute path (the problems reach
    /// board.json). E1's main sheets copied to a temporary directory at an
    /// absolute path, `sensors.kicad_sch` removed.
    #[test]
    fn a_missing_child_sheet_is_named_relative() {
        let from = repo().join("examples/dial-me-spinner/kicad/main");
        let tmp = std::env::temp_dir().join(format!("bb-inspect-child-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let dir = tmp.join("proj/kicad/main");
        std::fs::create_dir_all(&dir).unwrap();
        for e in std::fs::read_dir(&from).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_some_and(|x| x == "kicad_sch") {
                std::fs::copy(&p, dir.join(p.file_name().unwrap())).unwrap();
            }
        }
        std::fs::remove_file(dir.join("sensors.kicad_sch")).unwrap();
        let proj = tmp.join("proj");
        assert!(proj.is_absolute());
        let src = Source::Netlist("kicad/main/dial-me-spinner-main.net".into());
        let (label, root) = root_of(&proj, &src);
        let d = draw("main", Some((&label, &root)), &Parts::new());
        let _ = std::fs::remove_dir_all(&tmp);
        assert!(!d.drawn && d.svgs.is_empty());
        assert_eq!(d.problems.len(), 1, "{:?}", d.problems);
        assert!(
            d.problems[0]
                .starts_with("kicad/main/dial-me-spinner-main.kicad_sch: read sensors.kicad_sch: "),
            "{:?}",
            d.problems
        );
        let abs = tmp.to_string_lossy();
        assert!(
            !d.problems.iter().any(|p| p.contains(&*abs)),
            "{:?}",
            d.problems
        );
    }

    /// The same for a Sheetfile written as an absolute path: inside the
    /// root's directory it is named relative to it (the page list, the
    /// sheet SVG's `data-file` and its sheet box's `File:` text, as for a
    /// relative Sheetfile); outside it and missing, the problem names its
    /// file name alone. E1's main sheets copied to a temporary directory,
    /// the root's `Sheetfile "sensors.kicad_sch"` rewritten.
    #[test]
    fn an_absolute_sheetfile_is_named_without_its_path() {
        let from = repo().join("examples/dial-me-spinner/kicad/main");
        let tmp = std::env::temp_dir().join(format!("bb-inspect-abs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let dir = tmp.join("proj/kicad/main");
        std::fs::create_dir_all(&dir).unwrap();
        for e in std::fs::read_dir(&from).unwrap() {
            let p = e.unwrap().path();
            if p.extension().is_some_and(|x| x == "kicad_sch") {
                std::fs::copy(&p, dir.join(p.file_name().unwrap())).unwrap();
            }
        }
        let root = dir.join("dial-me-spinner-main.kicad_sch");
        let text = std::fs::read_to_string(&root).unwrap();
        let rel = "(property \"Sheetfile\" \"sensors.kicad_sch\"";
        assert_eq!(text.matches(rel).count(), 1);
        let proj = tmp.join("proj");
        assert!(proj.is_absolute());
        let src = Source::Netlist("kicad/main/dial-me-spinner-main.net".into());
        let abs = tmp.to_string_lossy().into_owned();
        let bbm = bbcore::board::Board::parse(
            &std::fs::read_to_string(repo().join("examples/dial-me-spinner/board.bbm")).unwrap(),
        )
        .unwrap();
        let scope = crate::elab::InspectScope::default();
        let map = crate::inspect::map::build(&bbm, &scope, &[], "main:U10", &[]);
        let parts = &map.boards[0].parts;
        // Inside: the same pages and SVGs as with the relative name.
        let (label, root_path) = root_of(&proj, &src);
        let want = draw("main", Some((&label, &root_path)), parts);
        assert!(want.drawn, "{:?}", want.problems);
        let inside = dir.join("sensors.kicad_sch");
        std::fs::write(
            &root,
            text.replace(
                rel,
                &format!("(property \"Sheetfile\" \"{}\"", inside.display()),
            ),
        )
        .unwrap();
        let d = draw("main", Some((&label, &root_path)), parts);
        let files: Vec<&str> = d.pages.iter().map(|p| p.file.as_str()).collect();
        let want_files: Vec<&str> = want.pages.iter().map(|p| p.file.as_str()).collect();
        assert!(d.drawn, "{:?}", d.problems);
        assert_eq!(files, want_files);
        assert!(files.contains(&"sensors.kicad_sch"), "{files:?}");
        assert_eq!(d.svgs, want.svgs);
        assert!(!d.svgs.values().any(|v| v.contains(&abs)));
        // Outside and missing.
        let outside = tmp.join("elsewhere/sensors.kicad_sch");
        std::fs::write(
            &root,
            text.replace(
                rel,
                &format!("(property \"Sheetfile\" \"{}\"", outside.display()),
            ),
        )
        .unwrap();
        let d = draw("main", Some((&label, &root_path)), parts);
        let _ = std::fs::remove_dir_all(&tmp);
        assert!(!d.drawn);
        assert_eq!(d.problems.len(), 1, "{:?}", d.problems);
        assert!(
            d.problems[0]
                .starts_with("kicad/main/dial-me-spinner-main.kicad_sch: read sensors.kicad_sch: "),
            "{:?}",
            d.problems
        );
        assert!(!d.problems[0].contains(&abs), "{:?}", d.problems);
    }

    /// A board without its schematic, or with a stale one, is a table with
    /// the reason; nothing fails.
    #[test]
    fn missing_and_stale_schematics_are_tables() {
        let d = draw("main", None, &Parts::new());
        assert!(!d.drawn && d.svgs.is_empty() && !d.problems.is_empty());
        let nowhere = repo().join("examples/no-such/x.kicad_sch");
        let d = draw("main", Some(("x.kicad_sch", &nowhere)), &Parts::new());
        assert!(!d.drawn);
        assert!(
            d.problems[0].contains("x.kicad_sch is not there"),
            "{:?}",
            d.problems
        );
        assert!(!d.problems[0].contains(&*repo().to_string_lossy()));
        // The vendored main board against no parts: every symbol is a
        // problem of check 1, so it is a table.
        let root =
            repo().join("examples/dial-me-spinner/kicad/main/dial-me-spinner-main.kicad_sch");
        let d = draw("main", Some(("m.kicad_sch", &root)), &Parts::new());
        assert!(!d.drawn && !d.problems.is_empty() && d.svgs.is_empty());
        assert_eq!(d.pages.len(), 7, "the pages are still listed");
    }
}
