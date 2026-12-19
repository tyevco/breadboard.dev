//! The schematic drawing model (ADR-017 D9): the sheet hierarchy and every
//! item a page draws, in sheet coordinates.
//!
//! One page per sheet instance (not per file), in page-number order. Each
//! file is parsed once with [`crate::sexp`] and checked with the existing
//! version gate ([`crate::schematic::check_version`]). Library items have
//! their Y negated at read time (KiCad's `parseXY( true )`), instance
//! positions and instance fields do not, and every symbol item is
//! transformed to sheet coordinates here, so a consumer never applies a
//! transform. Connectivity is never computed (ADR-007 D1): a pin's net
//! comes from the caller ([`crate::check::Parts`]).
//!
//! Unknown heads are ignored with a warning; items this build does not
//! draw (junction dots, text boxes, images, tables, buses drawn as plain
//! lines) are warnings too, one per kind and file.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::geom::{parse_angle, parse_mm, pin_dir, Iu, Mirror, Pt, Xf, IU_PER_MM};
use crate::schematic::check_version;
use crate::sexp::{self, Sexp};

/// The first schematic version in which `~` is literal text rather than
/// "empty" (KiCad 10's parser: `m_requiredVersion < 20250318`).
pub const TILDE_LITERAL: u32 = 20250318;

/// KiCad's default text size, 50 mil.
const DEFAULT_TEXT: Iu = 12_700;
/// KiCad's default pin name offset, 20 mil (`DEFAULT_PIN_NAME_OFFSET`).
const DEFAULT_PIN_NAME_OFFSET: Iu = 5_080;

pub struct Schematic {
    pub root_uuid: String,
    /// One page per sheet instance, in page-number order.
    pub pages: Vec<Page>,
    pub warnings: Vec<String>,
}

pub struct Page {
    /// The instance's page number ("1" for the root).
    pub number: String,
    /// The names path, as the netlist writes it ("/", "/LED ring/").
    pub names: String,
    /// The sheet uuid path without the root, as the netlist's `tstamps`
    /// ("/", "/2b7db82f-.../").
    pub tstamps: String,
    /// The file, relative to the root's directory.
    pub file: String,
    /// The paper size.
    pub paper: (Iu, Iu),
    pub symbols: Vec<Sym>,
    pub wires: Vec<(Pt, Pt)>,
    pub labels: Vec<Label>,
    pub no_connects: Vec<Pt>,
    pub notes: Vec<Note>,
    pub sheets: Vec<SheetBox>,
    /// Top-level rectangles, polylines, circles and arcs (outside any
    /// symbol), in sheet coordinates.
    pub graphics: Vec<Graphic>,
}

/// KiCad's stroke type of a graphic item (`default` reads as `Solid`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dash {
    Solid,
    Dash,
    Dot,
    DashDot,
    DashDotDot,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Graphic {
    pub shape: Shape,
    pub dash: Dash,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    None,
    Global,
    Local,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sym {
    pub uuid: String,
    pub lib_id: String,
    /// The reference of this instance path ("R40"; "#PWR012" for power).
    pub reference: String,
    pub unit: u32,
    pub unit_count: u32,
    pub power: Power,
    pub value: String,
    pub at: Pt,
    pub xf: Xf,
    /// In sheet coordinates.
    pub shapes: Vec<Shape>,
    pub pins: Vec<Pin>,
    pub fields: Vec<Field>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
    pub number: String,
    pub name: String,
    /// The electrical type ("input", "power_in", ...).
    pub etype: String,
    /// The connection point, in sheet coordinates.
    pub at: Pt,
    /// The body end, in sheet coordinates.
    pub root: Pt,
    pub hidden: bool,
    pub show_name: bool,
    pub show_number: bool,
    /// The library's pin name offset (`pin_names (offset ..)`): above 0 the
    /// name is drawn inside the body, at 0 over the pin.
    pub(crate) name_offset: Iu,
    /// The text heights of the name and the number.
    pub(crate) name_size: Iu,
    pub(crate) number_size: Iu,
    /// The unit direction from the connection point to the body, in sheet
    /// coordinates (known also for a pin of length 0).
    pub(crate) dir: Pt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    None,
    Outline,
    Background,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shape {
    Polyline { pts: Vec<Pt>, fill: Fill },
    Rect { a: Pt, b: Pt, fill: Fill },
    Circle { c: Pt, r: Iu, fill: Fill },
    Arc { start: Pt, mid: Pt, end: Pt },
    Text { at: Pt, text: String, size: Iu },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HAlign {
    Left,
    Center,
    Right,
}

/// A field's vertical placement against its anchor, as drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VAlign {
    Top,
    Center,
    Bottom,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub text: String,
    /// The displayed anchor (the file's position).
    pub at: Pt,
    pub size: Iu,
    /// The justification as drawn: the file's, flipped where the symbol's
    /// transform reverses the text axis (KiCad's
    /// `SCH_FIELD::GetEffectiveHorizJustify`).
    pub align: HAlign,
    /// Drawn vertically (reading upwards): the text angle, swapped when the
    /// symbol is turned by 90 or 270 degrees (`GetDrawRotation`).
    pub vertical: bool,
    pub hidden: bool,
    /// The vertical justification as drawn (`GetEffectiveVertJustify`).
    pub(crate) valign: VAlign,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelKind {
    Local,
    Global,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Label {
    pub kind: LabelKind,
    pub text: String,
    pub at: Pt,
    pub angle: i32,
    /// A global label's shape ("input", "output", "bidirectional", ...).
    pub shape: Option<String>,
    pub size: Iu,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    /// One entry per line of the text (split at its newlines).
    pub lines: Vec<String>,
    pub at: Pt,
    pub angle: i32,
    pub size: Iu,
    pub align: HAlign,
    /// `(justify ... top)`; otherwise centred vertically.
    pub valign_top: bool,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetBox {
    pub name: String,
    pub file: String,
    pub at: Pt,
    pub size: Pt,
    /// The page number of the instance it opens.
    pub page: String,
}

/// Read the hierarchy from its root file. Refuses a cycle, a version the
/// gate refuses, and a missing child file; ignores unknown heads (a
/// warning each).
pub fn read_schematic(root: &Path) -> Result<Schematic, String> {
    let dir = match root.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => Path::new(".").to_path_buf(),
    };
    let name = root
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "the root schematic's path has no file name".to_string())?
        .to_string();
    // A file is named relative to the root's directory, or by its file name
    // when it lies outside it, never by its full path (the inspector serves
    // these names and messages, ADR-017 D11 and Amendment 3; see
    // `Reader::child_file`). The loader gets the reader's key, which is the
    // full path of a file outside the root's directory.
    let base = std::path::absolute(&dir)
        .ok()
        .and_then(|p| p.to_str().map(lexical_abs));
    let mut load = |key: &str| -> Result<String, String> {
        std::fs::read_to_string(dir.join(key)).map_err(|e| e.to_string())
    };
    Reader::new(&mut load, base).read(&name)
}

/// The same from file texts keyed by the path relative to the root's
/// directory (for tests and fixtures).
pub fn read_schematic_texts(
    files: &BTreeMap<String, String>,
    root: &str,
) -> Result<Schematic, String> {
    let mut load = |key: &str| -> Result<String, String> {
        files
            .get(key)
            .cloned()
            .ok_or_else(|| "no such file".to_string())
    };
    Reader::new(&mut load, None).read(root)
}

// ---------------------------------------------------------------------------
// The reader.

struct File {
    sx: Sexp,
    version: u32,
}

struct Reader<'a> {
    /// A file's text by its key (the error without the file's name).
    load: &'a mut dyn FnMut(&str) -> Result<String, String>,
    /// The root's directory as an absolute path ('/'-separated, without
    /// `.` or `..`), when known: an absolute Sheetfile inside it is named
    /// relative to it.
    base: Option<String>,
    /// The files read from outside the root's directory: their key (the
    /// full path) and the name everything returned shows (the file name).
    outside: BTreeMap<String, String>,
    files: BTreeMap<String, File>,
    warnings: Vec<String>,
    seen_warnings: BTreeSet<String>,
    /// A KiCad 6 root's `sheet_instances` (instance path without the root
    /// uuid -> page) and `symbol_instances` (path -> reference, unit), the
    /// fallbacks when an item carries no `instances` of its own.
    legacy_pages: BTreeMap<String, String>,
    legacy_refs: BTreeMap<String, (String, u32)>,
    root_uuid: String,
}

/// One sheet instance to read.
struct Inst {
    file: String,
    /// The instance path as symbols record it: "/<root uuid>/<sheet uuid>...".
    path: String,
    names: String,
    tstamps: String,
    number: String,
}

impl<'a> Reader<'a> {
    fn new(
        load: &'a mut dyn FnMut(&str) -> Result<String, String>,
        base: Option<String>,
    ) -> Reader<'a> {
        Reader {
            load,
            base,
            outside: BTreeMap::new(),
            files: BTreeMap::new(),
            warnings: Vec::new(),
            seen_warnings: BTreeSet::new(),
            legacy_pages: BTreeMap::new(),
            legacy_refs: BTreeMap::new(),
            root_uuid: String::new(),
        }
    }

    fn warn(&mut self, w: String) {
        if self.seen_warnings.insert(w.clone()) {
            self.warnings.push(w);
        }
    }

    fn load_file(&mut self, rel: &str) -> Result<(), String> {
        if self.files.contains_key(rel) {
            return Ok(());
        }
        let text = (self.load)(rel).map_err(|e| format!("read {rel}: {e}"))?;
        let sx = sexp::parse(&text).map_err(|e| format!("{rel}: {e}"))?;
        if sx.head() != Some("kicad_sch") {
            return Err(format!("{rel}: not a KiCad schematic"));
        }
        let version: u32 = sx
            .value_of("version")
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| format!("{rel}: no (version N)"))?;
        if let Some(w) = check_version(version, rel)? {
            self.warn(w);
        }
        self.files.insert(rel.to_string(), File { sx, version });
        Ok(())
    }

    /// The hierarchy, with every file read from outside the root's
    /// directory shown by its file name in the pages, the sheet boxes, the
    /// warnings and the error (its full path is only the reader's key).
    fn read(mut self, root: &str) -> Result<Schematic, String> {
        let res = self.read_tree(root);
        // The longest key first, so that no key's replacement cuts another.
        let mut keys: Vec<(&String, &String)> = self.outside.iter().collect();
        keys.sort_by_key(|(k, _)| std::cmp::Reverse(k.len()));
        let shown = |t: &str| -> String {
            let mut t = t.to_string();
            for (k, v) in &keys {
                t = t.replace(k.as_str(), v);
            }
            t
        };
        let mut sch = res.map_err(|e| shown(&e))?;
        for p in &mut sch.pages {
            p.file = shown(&p.file);
            for b in &mut p.sheets {
                b.file = shown(&b.file);
            }
        }
        for w in &mut sch.warnings {
            *w = shown(w);
        }
        Ok(sch)
    }

    fn read_tree(&mut self, root: &str) -> Result<Schematic, String> {
        self.load_file(root)?;
        let rsx = &self.files[root].sx;
        let root_uuid = rsx
            .value_of("uuid")
            .ok_or_else(|| format!("{root}: the root sheet has no (uuid ...)"))?
            .to_string();
        let mut number = "1".to_string();
        let mut legacy_pages = BTreeMap::new();
        if let Some(si) = rsx.child("sheet_instances") {
            for p in si.children("path") {
                if let (Some(path), Some(page)) =
                    (p.args().first().and_then(Sexp::text), p.value_of("page"))
                {
                    if path == "/" {
                        number = page.to_string();
                    } else {
                        legacy_pages.insert(path.to_string(), page.to_string());
                    }
                }
            }
        }
        let mut legacy_refs = BTreeMap::new();
        if let Some(si) = rsx.child("symbol_instances") {
            for p in si.children("path") {
                if let (Some(path), Some(r)) = (
                    p.args().first().and_then(Sexp::text),
                    p.value_of("reference"),
                ) {
                    let unit = p.value_of("unit").and_then(|u| u.parse().ok()).unwrap_or(1);
                    legacy_refs.insert(path.to_string(), (r.to_string(), unit));
                }
            }
        }
        self.root_uuid = root_uuid.clone();
        self.legacy_pages = legacy_pages;
        self.legacy_refs = legacy_refs;

        let mut pages = Vec::new();
        let mut stack = Vec::new();
        self.walk(
            Inst {
                file: root.to_string(),
                path: format!("/{root_uuid}"),
                names: "/".to_string(),
                tstamps: "/".to_string(),
                number,
            },
            &mut stack,
            &mut pages,
        )?;
        // Page-number order: numeric numbers first, by value, then the
        // rest by text; ties keep the depth-first file order (stable sort).
        pages.sort_by_key(|p| page_key(&p.number));
        Ok(Schematic {
            root_uuid,
            pages,
            warnings: std::mem::take(&mut self.warnings),
        })
    }

    /// The key a sub-sheet's file is read and named by. KiCad resolves a
    /// sheet file against the directory of the file that holds the sheet
    /// (`SCH_IO_KICAD_SEXPR::loadHierarchy`). A relative name under a file
    /// of the root's directory is named relative to that directory
    /// ([`rel_join`]). An absolute name (a leading `/` or `\`, or a drive
    /// letter), or a relative one under a file read from outside, is named
    /// relative to the root's directory when it lies inside it; else its
    /// full path is its key, recorded in `outside` with its file name,
    /// which [`Reader::read`] shows in its place.
    fn child_file(&mut self, parent: &str, name: &str) -> String {
        let full = if is_abs(name) {
            lexical_abs(name)
        } else if self.outside.contains_key(parent) {
            let dir = parent.rfind('/').map_or("", |i| &parent[..i]);
            lexical_abs(&format!("{dir}/{name}"))
        } else {
            return rel_join(parent, name);
        };
        if let Some(rest) = self
            .base
            .as_deref()
            .and_then(|b| full.strip_prefix(b))
            .and_then(|r| r.strip_prefix('/'))
        {
            if !rest.is_empty() {
                return rest.to_string();
            }
        }
        let file = full.rsplit('/').next().unwrap_or("").to_string();
        self.outside.insert(full.clone(), file);
        full
    }

    fn walk(
        &mut self,
        inst: Inst,
        stack: &mut Vec<String>,
        pages: &mut Vec<Page>,
    ) -> Result<(), String> {
        if stack.contains(&inst.file) {
            return Err(format!(
                "{}: the sheet hierarchy is a cycle ({} -> {})",
                inst.file,
                stack.join(" -> "),
                inst.file
            ));
        }
        self.load_file(&inst.file)?;
        stack.push(inst.file.clone());
        // Take the file out of the cache while it is read, so `self` stays
        // free for warnings; it goes back before the children are read.
        let file = self.files.remove(&inst.file).expect("loaded");
        let res = self.page(&inst, &file);
        self.files.insert(inst.file.clone(), file);
        let (page, children) = res?;
        pages.push(page);
        for c in children {
            self.walk(c, stack, pages)?;
        }
        stack.pop();
        Ok(())
    }

    /// Read one page and the instances of its sub-sheets.
    fn page(&mut self, inst: &Inst, f: &File) -> Result<(Page, Vec<Inst>), String> {
        let rel = inst.file.as_str();
        let sx = &f.sx;
        let version = f.version;
        let paper = self.paper(rel, sx);
        let mut libs: BTreeMap<&str, &Sexp> = BTreeMap::new();
        if let Some(ls) = sx.child("lib_symbols") {
            for l in ls.children("symbol") {
                if let Some(n) = l.args().first().and_then(Sexp::text) {
                    libs.insert(n, l);
                }
            }
        }
        let mut page = Page {
            number: inst.number.clone(),
            names: inst.names.clone(),
            tstamps: inst.tstamps.clone(),
            file: inst.file.clone(),
            paper,
            symbols: Vec::new(),
            wires: Vec::new(),
            labels: Vec::new(),
            no_connects: Vec::new(),
            notes: Vec::new(),
            sheets: Vec::new(),
            graphics: Vec::new(),
        };
        let mut children = Vec::new();
        let mut left_out: BTreeMap<String, usize> = BTreeMap::new();
        let mut unknown: BTreeMap<String, usize> = BTreeMap::new();
        for item in sx.args() {
            let Some(head) = item.head() else {
                continue;
            };
            match head {
                "symbol" => {
                    let s = self.symbol(rel, version, &inst.path, item, &libs)?;
                    page.symbols.push(s);
                }
                "wire" => {
                    let pts = pts(item).map_err(|e| format!("{rel}: wire: {e}"))?;
                    for w in pts.windows(2) {
                        page.wires.push((w[0], w[1]));
                    }
                }
                "label" | "global_label" | "hierarchical_label" => {
                    if head == "hierarchical_label" {
                        *left_out
                            .entry("hierarchical_label (drawn as a local label)".into())
                            .or_default() += 1;
                    }
                    page.labels
                        .push(label(item, head).map_err(|e| format!("{rel}: {head}: {e}"))?);
                }
                "no_connect" => {
                    page.no_connects
                        .push(at(item).map_err(|e| format!("{rel}: no_connect: {e}"))?.0);
                }
                "text" => {
                    page.notes
                        .push(note(item).map_err(|e| format!("{rel}: text: {e}"))?);
                }
                "rectangle" | "polyline" | "circle" | "arc" => match shape(item, false, &|p| p) {
                    Ok(Some(shape)) => page.graphics.push(Graphic {
                        shape,
                        dash: dash(item),
                    }),
                    Ok(None) => *left_out.entry(format!("{head} (old form)")).or_default() += 1,
                    Err(e) => return Err(format!("{rel}: {head}: {e}")),
                },
                "bus" | "bus_entry" => {
                    // Drawn as plain lines, with no net (none in the
                    // vendored files).
                    let pts = if head == "bus" {
                        pts(item)
                    } else {
                        bus_entry(item)
                    }
                    .map_err(|e| format!("{rel}: {head}: {e}"))?;
                    *left_out
                        .entry(format!("{head} (drawn as a plain line)"))
                        .or_default() += 1;
                    page.graphics.push(Graphic {
                        shape: Shape::Polyline {
                            pts,
                            fill: Fill::None,
                        },
                        dash: Dash::Solid,
                    });
                }
                "sheet" => {
                    let (sb, child) = self.sheet(inst, item)?;
                    page.sheets.push(sb);
                    children.push(child);
                }
                "junction" | "text_box" | "image" | "table" | "bezier" | "netclass_flag"
                | "directive_label" | "rule_area" | "group" => {
                    *left_out.entry(head.to_string()).or_default() += 1;
                }
                "version" | "generator" | "generator_version" | "uuid" | "paper"
                | "title_block" | "lib_symbols" | "sheet_instances" | "symbol_instances"
                | "embedded_fonts" | "embedded_files" | "bus_alias" => {}
                _ => *unknown.entry(head.to_string()).or_default() += 1,
            }
        }
        for (what, n) in left_out {
            self.warn(format!("{rel}: {n} x {what} not drawn by this build"));
        }
        for (what, n) in unknown {
            self.warn(format!("{rel}: {n} x unknown item ({what}) ignored"));
        }
        Ok((page, children))
    }

    fn paper(&mut self, rel: &str, sx: &Sexp) -> (Iu, Iu) {
        let mm = |a: i64, b: i64| (a * IU_PER_MM, b * IU_PER_MM);
        // US sizes in mils (KiCad's page_info.cpp); 1 mil = 254 Iu.
        let mil = |a: i64, b: i64| (a * 254, b * 254);
        let Some(p) = sx.child("paper") else {
            self.warn(format!("{rel}: no (paper ...); drawn as A4"));
            return mm(297, 210);
        };
        let args = p.args();
        let name = args.first().and_then(Sexp::text).unwrap_or("");
        let size = match name {
            "A5" => mm(210, 148),
            "A4" => mm(297, 210),
            "A3" => mm(420, 297),
            "A2" => mm(594, 420),
            "A1" => mm(841, 594),
            "A0" => mm(1189, 841),
            "A" | "USLetter" => mil(11_000, 8_500),
            "B" | "USLedger" => mil(17_000, 11_000),
            "C" => mil(22_000, 17_000),
            "D" => mil(34_000, 22_000),
            "E" => mil(44_000, 34_000),
            "USLegal" => mil(14_000, 8_500),
            "GERBER" => mil(32_000, 32_000),
            "User" => {
                let w = args.get(1).and_then(Sexp::text).map(parse_mm);
                let h = args.get(2).and_then(Sexp::text).map(parse_mm);
                match (w, h) {
                    (Some(Ok(w)), Some(Ok(h))) if w > 0 && h > 0 => (w, h),
                    _ => {
                        self.warn(format!("{rel}: a User paper without a size; drawn as A4"));
                        mm(297, 210)
                    }
                }
            }
            other => {
                self.warn(format!("{rel}: unknown paper {other:?}; drawn as A4"));
                mm(297, 210)
            }
        };
        let portrait = args
            .iter()
            .any(|a| matches!(a, Sexp::Atom(s) if s == "portrait"));
        if portrait && name != "User" {
            (size.1, size.0)
        } else {
            size
        }
    }

    /// A sheet symbol and the instance it opens.
    fn sheet(&mut self, parent: &Inst, item: &Sexp) -> Result<(SheetBox, Inst), String> {
        let rel = parent.file.as_str();
        let (pos, _) = at(item).map_err(|e| format!("{rel}: sheet: {e}"))?;
        let size = item
            .child("size")
            .ok_or_else(|| format!("{rel}: sheet without (size ...)"))
            .and_then(|s| xy_args(s).map_err(|e| format!("{rel}: sheet size: {e}")))?;
        let uuid = item
            .value_of("uuid")
            .ok_or_else(|| format!("{rel}: sheet without (uuid ...)"))?;
        let mut name = None;
        let mut file = None;
        for p in item.children("property") {
            let a = p.args();
            let key = a.first().and_then(Sexp::text);
            let val = a.get(1).and_then(Sexp::text);
            match key {
                Some("Sheetname" | "Sheet name") => name = val,
                Some("Sheetfile" | "Sheet file") => file = val,
                _ => {}
            }
        }
        let name = name.unwrap_or("").to_string();
        let file = file.ok_or_else(|| format!("{rel}: sheet {name:?} names no file"))?;
        let file = self.child_file(rel, file);
        // The page number of this instance: the entry for the parent's
        // instance path, or a KiCad 6 root's sheet_instances.
        let mut page = None;
        if let Some(insts) = item.child("instances") {
            for proj in insts.children("project") {
                for p in proj.children("path") {
                    if p.args().first().and_then(Sexp::text) == Some(parent.path.as_str()) {
                        if let Some(n) = p.value_of("page") {
                            page = Some(n.to_string());
                        }
                    }
                }
            }
        }
        let tstamps = format!("{}{uuid}/", parent.tstamps);
        if page.is_none() {
            let legacy = tstamps.trim_end_matches('/').to_string();
            page = self.legacy_pages.get(&legacy).cloned();
        }
        let page = match page {
            Some(p) => p,
            None => {
                self.warn(format!(
                    "{rel}: sheet {name:?} has no page number for this instance"
                ));
                String::new()
            }
        };
        Ok((
            SheetBox {
                name: name.clone(),
                file: file.clone(),
                at: pos,
                size,
                page: page.clone(),
            },
            Inst {
                file,
                path: format!("{}/{uuid}", parent.path),
                names: format!("{}{name}/", parent.names),
                tstamps,
                number: page,
            },
        ))
    }

    fn symbol(
        &mut self,
        rel: &str,
        version: u32,
        inst_path: &str,
        item: &Sexp,
        libs: &BTreeMap<&str, &Sexp>,
    ) -> Result<Sym, String> {
        let lib_id = item.value_of("lib_id").unwrap_or("").to_string();
        let uuid = item.value_of("uuid").unwrap_or("").to_string();
        let (pos, angle) = at(item).map_err(|e| format!("{rel}: symbol {uuid}: {e}"))?;
        let mirror = match item.value_of("mirror") {
            None => Mirror::None,
            Some("x") => Mirror::X,
            Some("y") => Mirror::Y,
            Some(m) => return Err(format!("{rel}: symbol {uuid}: mirror {m:?} is not x or y")),
        };
        let xf = Xf::from_at(angle, mirror).map_err(|e| format!("{rel}: symbol {uuid}: {e}"))?;
        let mut unit: u32 = item
            .value_of("unit")
            .and_then(|u| u.parse().ok())
            .unwrap_or(1);
        let body = item
            .value_of("body_style")
            .or_else(|| item.value_of("convert"))
            .and_then(|u| u.parse::<u32>().ok())
            .unwrap_or(1);
        let mut reference = None;
        if let Some(insts) = item.child("instances") {
            for proj in insts.children("project") {
                for p in proj.children("path") {
                    if p.args().first().and_then(Sexp::text) == Some(inst_path) {
                        reference = p.value_of("reference").map(str::to_string);
                        if let Some(u) = p.value_of("unit").and_then(|u| u.parse().ok()) {
                            unit = u;
                        }
                    }
                }
            }
        }
        if reference.is_none() {
            // A KiCad 6 root's symbol_instances, keyed without the root.
            let tail = inst_path
                .strip_prefix(&format!("/{}", self.root_uuid))
                .unwrap_or("");
            if let Some((r, u)) = self.legacy_refs.get(&format!("{tail}/{uuid}")) {
                reference = Some(r.clone());
                unit = *u;
            }
        }
        let tilde = version < TILDE_LITERAL;
        let empty_tilde = |s: &str| -> String {
            if tilde && s == "~" {
                String::new()
            } else {
                s.to_string()
            }
        };
        let mut props: Vec<(&Sexp, String, String)> = Vec::new();
        for p in item.children("property") {
            let a = p.args();
            let key = a.first().and_then(Sexp::text).unwrap_or("").to_string();
            let val = empty_tilde(a.get(1).and_then(Sexp::text).unwrap_or(""));
            props.push((p, key, val));
        }
        let prop = |k: &str| props.iter().find(|p| p.1 == k).map(|p| p.2.clone());
        let reference = match reference {
            Some(r) => r,
            None => {
                let r = prop("Reference").unwrap_or_default();
                self.warn(format!(
                    "{rel}: symbol {r:?} ({uuid}) has no reference for instance path {inst_path}; \
                     its Reference field is used"
                ));
                r
            }
        };
        let value = prop("Value").unwrap_or_default();
        let lib_key = item.value_of("lib_name").unwrap_or(&lib_id);
        let place = |p: Pt| pos + xf.apply(p);
        let mut sym = Sym {
            uuid,
            lib_id: lib_id.clone(),
            reference,
            unit,
            unit_count: 1,
            power: Power::None,
            value,
            at: pos,
            xf,
            shapes: Vec::new(),
            pins: Vec::new(),
            fields: Vec::new(),
        };
        match libs.get(lib_key) {
            None => self.warn(format!(
                "{rel}: {}: no library symbol {lib_key:?} in the file; drawn without a body",
                sym.reference
            )),
            Some(lib) => self.lib_items(rel, version, lib, body, &place, &mut sym)?,
        }
        for (p, key, val) in &props {
            let (fpos, fangle) = if p.child("at").is_some() {
                at(p).map_err(|e| format!("{rel}: {key} field: {e}"))?
            } else {
                (pos, 0)
            };
            let e = effects(p);
            let (align, valign, vertical) = field_align(&xf, fangle, e.hjust, e.vjust);
            sym.fields.push(Field {
                name: key.clone(),
                text: if key == "Reference" {
                    sym.reference.clone()
                } else {
                    val.clone()
                },
                at: fpos,
                size: e.size,
                align,
                vertical,
                hidden: e.hidden,
                valign,
            });
        }
        Ok(sym)
    }

    /// The library symbol's graphics and pins for the instance's unit and
    /// body style, in sheet coordinates.
    fn lib_items(
        &mut self,
        rel: &str,
        version: u32,
        lib: &Sexp,
        body: u32,
        place: &dyn Fn(Pt) -> Pt,
        sym: &mut Sym,
    ) -> Result<(), String> {
        let refname = sym.reference.clone();
        sym.power = match lib.child("power") {
            None => Power::None,
            Some(p) => match p.args().first().and_then(Sexp::text) {
                Some("local") => Power::Local,
                _ => Power::Global,
            },
        };
        let (names_hidden, name_offset) = match lib.child("pin_names") {
            Some(pn) => (
                flag(pn, "hide"),
                pn.value_of("offset")
                    .map(parse_mm)
                    .transpose()
                    .map_err(|e| format!("{rel}: {refname}: pin_names offset: {e}"))?
                    .unwrap_or(DEFAULT_PIN_NAME_OFFSET),
            ),
            None => (false, DEFAULT_PIN_NAME_OFFSET),
        };
        let numbers_hidden = lib.child("pin_numbers").is_some_and(|p| flag(p, "hide"));
        if lib.child("extends").is_some() && lib.children("symbol").next().is_none() {
            self.warn(format!(
                "{rel}: {refname}: library symbol {:?} extends another and is not flattened",
                lib.args().first().and_then(Sexp::text).unwrap_or("")
            ));
        }
        let mut units = 1u32;
        let mut has_style2 = false;
        let tilde = version < TILDE_LITERAL;
        for sub in lib.children("symbol") {
            let Some((u, st)) = sub.args().first().and_then(Sexp::text).and_then(unit_style) else {
                self.warn(format!(
                    "{rel}: {refname}: a sub-symbol name is not <name>_<unit>_<style>; ignored"
                ));
                continue;
            };
            units = units.max(u);
            if st >= 2 {
                has_style2 = true;
            }
            if !(u == 0 || u == sym.unit) || st > 1 {
                continue;
            }
            for g in sub.args() {
                match g.head() {
                    Some("pin") => {
                        let pin = lib_pin(g, tilde, place)
                            .map_err(|e| format!("{rel}: {refname}: pin: {e}"))?;
                        let shape = g.args().get(1).and_then(Sexp::text).unwrap_or("line");
                        if shape != "line" {
                            self.warn(format!(
                                "{rel}: pin shape {shape:?} is drawn as a plain line"
                            ));
                        }
                        sym.pins.push(Pin {
                            show_name: !names_hidden,
                            show_number: !numbers_hidden,
                            name_offset,
                            ..pin
                        });
                    }
                    Some(h @ ("polyline" | "rectangle" | "circle" | "arc" | "text")) => {
                        match shape(g, true, place) {
                            Ok(Some(s)) => sym.shapes.push(s),
                            Ok(None) => self
                                .warn(format!("{rel}: a library {h} in an old form is not drawn")),
                            Err(e) => return Err(format!("{rel}: {refname}: {h}: {e}")),
                        }
                    }
                    Some(h @ ("bezier" | "text_box")) => {
                        self.warn(format!(
                            "{rel}: library {h} items are not drawn by this build"
                        ));
                    }
                    _ => {}
                }
            }
        }
        if body >= 2 && has_style2 {
            self.warn(format!(
                "{rel}: {refname}: body style {body} (de Morgan) is drawn as style 1"
            ));
        }
        sym.unit_count = units;
        Ok(())
    }
}

/// Numeric page numbers first, by value; then the others by text.
fn page_key(n: &str) -> (u64, String) {
    let v = if !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()) {
        n.parse().unwrap_or(u64::MAX)
    } else {
        u64::MAX
    };
    (v, n.to_string())
}

/// `<name>_<unit>_<style>` -> (unit, style).
fn unit_style(name: &str) -> Option<(u32, u32)> {
    let mut it = name.rsplitn(3, '_');
    let st = it.next()?.parse().ok()?;
    let u = it.next()?.parse().ok()?;
    it.next()?;
    Some((u, st))
}

/// A path that does not depend on the directory it is read from: a
/// leading `/` or `\`, or a drive letter and a colon (a Windows path,
/// which names no file here and is only shown by its file name).
fn is_abs(name: &str) -> bool {
    let b = name.as_bytes();
    name.starts_with('/')
        || name.starts_with('\\')
        || (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':')
}

/// An absolute path with `\` as `/` and without `.`, `..` or empty
/// components (lexically: a `..` drops the component before it, none above
/// the root), keeping a drive prefix.
fn lexical_abs(path: &str) -> String {
    let p = path.replace('\\', "/");
    let (head, rest) = match p.find('/') {
        Some(0) => ("", &p[1..]),
        Some(i) if p[..i].ends_with(':') => (&p[..i], &p[i + 1..]),
        _ => ("", p.as_str()),
    };
    let mut out: Vec<&str> = Vec::new();
    for part in rest.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            x => out.push(x),
        }
    }
    format!("{head}/{}", out.join("/"))
}

/// A sub-sheet's file relative to the root's directory: KiCad resolves a
/// sheet file against the directory of the file that holds the sheet
/// (`SCH_IO_KICAD_SEXPR::loadHierarchy`). A `..` above the root's
/// directory is kept; an absolute path stays as it is (the reader names
/// one by [`Reader::child_file`] instead).
fn rel_join(base: &str, name: &str) -> String {
    if name.starts_with('/') {
        return name.to_string();
    }
    let joined = match base.rfind('/') {
        Some(i) => format!("{}/{}", &base[..i], name),
        None => name.to_string(),
    };
    let mut out: Vec<&str> = Vec::new();
    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if matches!(out.last(), None | Some(&"..")) {
                    out.push("..");
                } else {
                    out.pop();
                }
            }
            p => out.push(p),
        }
    }
    out.join("/")
}

/// Whether `node` sets `name`: a bare atom `name`, `(name)` or `(name yes)`.
fn flag(node: &Sexp, name: &str) -> bool {
    node.args().iter().any(|a| match a {
        Sexp::Atom(s) => s == name,
        Sexp::List(_) if a.head() == Some(name) => {
            !matches!(a.args().first().and_then(Sexp::text), Some("no" | "false"))
        }
        _ => false,
    })
}

fn num(s: Option<&Sexp>, what: &str) -> Result<Iu, String> {
    let t = s
        .and_then(Sexp::text)
        .ok_or_else(|| format!("missing {what}"))?;
    parse_mm(t)
}

/// `(xy x y)` or `(at x y ...)`-shaped arguments as a point.
fn xy_args(s: &Sexp) -> Result<Pt, String> {
    let a = s.args();
    Ok(Pt::new(num(a.first(), "x")?, num(a.get(1), "y")?))
}

/// `(at x y [angle])` -> the point and the angle in degrees.
fn at(item: &Sexp) -> Result<(Pt, i32), String> {
    let a = item.child("at").ok_or("no (at ...)")?;
    let p = xy_args(a)?;
    let angle = match a.args().get(2).and_then(Sexp::text) {
        Some(t) => parse_angle(t)?,
        None => 0,
    };
    Ok((p, angle))
}

/// `(pts (xy ..) ...)`.
fn pts(item: &Sexp) -> Result<Vec<Pt>, String> {
    let p = item.child("pts").ok_or("no (pts ...)")?;
    let v = p
        .children("xy")
        .map(xy_args)
        .collect::<Result<Vec<_>, _>>()?;
    if v.len() < 2 {
        return Err("fewer than two points".into());
    }
    Ok(v)
}

/// A bus entry: `(at x y) (size dx dy)`.
fn bus_entry(item: &Sexp) -> Result<Vec<Pt>, String> {
    let (a, _) = at(item)?;
    let s = item.child("size").ok_or("no (size ...)")?;
    let d = xy_args(s)?;
    Ok(vec![a, a + d])
}

fn dash(item: &Sexp) -> Dash {
    match item.child("stroke").and_then(|s| s.value_of("type")) {
        Some("dash") => Dash::Dash,
        Some("dot") => Dash::Dot,
        Some("dash_dot") => Dash::DashDot,
        Some("dash_dot_dot") => Dash::DashDotDot,
        _ => Dash::Solid,
    }
}

fn fill(item: &Sexp) -> Fill {
    match item.child("fill").and_then(|f| f.value_of("type")) {
        Some("outline") => Fill::Outline,
        Some("background" | "color") => Fill::Background,
        _ => Fill::None,
    }
}

/// A graphic item. `lib` negates Y (library items); `place` maps a point
/// to sheet coordinates. `Ok(None)` for a form this reader does not draw
/// (an arc without its mid point).
fn shape(item: &Sexp, lib: bool, place: &dyn Fn(Pt) -> Pt) -> Result<Option<Shape>, String> {
    let ny = |p: Pt| if lib { Pt::new(p.x, -p.y) } else { p };
    let pt = |name: &str| -> Result<Pt, String> {
        let c = item.child(name).ok_or_else(|| format!("no ({name} ...)"))?;
        Ok(place(ny(xy_args(c)?)))
    };
    Ok(Some(match item.head() {
        Some("polyline") => Shape::Polyline {
            pts: pts(item)?.into_iter().map(|p| place(ny(p))).collect(),
            fill: fill(item),
        },
        Some("rectangle") => Shape::Rect {
            a: pt("start")?,
            b: pt("end")?,
            fill: fill(item),
        },
        Some("circle") => Shape::Circle {
            c: pt("center")?,
            r: num(
                item.child("radius").and_then(|r| r.args().first()),
                "radius",
            )?,
            fill: fill(item),
        },
        Some("arc") => {
            if item.child("mid").is_none() {
                return Ok(None);
            }
            Shape::Arc {
                start: pt("start")?,
                mid: pt("mid")?,
                end: pt("end")?,
            }
        }
        Some("text") => {
            let (p, _) = at(item)?;
            Shape::Text {
                at: place(ny(p)),
                text: item
                    .args()
                    .first()
                    .and_then(Sexp::text)
                    .unwrap_or("")
                    .to_string(),
                size: effects(item).size,
            }
        }
        _ => return Ok(None),
    }))
}

/// A library pin before the symbol's display flags.
fn lib_pin(g: &Sexp, tilde: bool, place: &dyn Fn(Pt) -> Pt) -> Result<Pin, String> {
    let etype = g
        .args()
        .first()
        .and_then(Sexp::text)
        .unwrap_or("unspecified")
        .to_string();
    let (lp, angle) = at(g)?;
    let lp = Pt::new(lp.x, -lp.y);
    let len = num(g.child("length").and_then(|l| l.args().first()), "length")?;
    let d = pin_dir(angle)?;
    let root = lp + Pt::new(d.x * len, d.y * len);
    let text_of = |name: &str| -> (String, Iu) {
        match g.child(name) {
            Some(n) => {
                let t = n.args().first().and_then(Sexp::text).unwrap_or("");
                let t = if tilde && t == "~" { "" } else { t };
                (t.to_string(), effects(n).size)
            }
            None => (String::new(), DEFAULT_TEXT),
        }
    };
    let (name, name_size) = text_of("name");
    let (number, number_size) = text_of("number");
    Ok(Pin {
        number,
        name,
        etype,
        at: place(lp),
        root: place(root),
        hidden: flag(g, "hide"),
        show_name: true,
        show_number: true,
        name_offset: DEFAULT_PIN_NAME_OFFSET,
        name_size,
        number_size,
        dir: place(d) - place(Pt::new(0, 0)),
    })
}

/// The text effects of an item: size, justification, style, visibility.
struct Effects {
    size: Iu,
    /// +1 left, 0 centre, -1 right.
    hjust: i8,
    /// +1 top, 0 centre, -1 bottom.
    vjust: i8,
    bold: bool,
    italic: bool,
    hidden: bool,
}

fn effects(node: &Sexp) -> Effects {
    let mut e = Effects {
        size: DEFAULT_TEXT,
        hjust: 0,
        vjust: 0,
        bold: false,
        italic: false,
        hidden: flag(node, "hide"),
    };
    let Some(ef) = node.child("effects") else {
        return e;
    };
    if let Some(f) = ef.child("font") {
        if let Some(h) = f
            .child("size")
            .and_then(|s| s.args().first())
            .and_then(Sexp::text)
            .and_then(|t| parse_mm(t).ok())
        {
            e.size = h;
        }
        e.bold = flag(f, "bold");
        e.italic = flag(f, "italic");
    }
    if let Some(j) = ef.child("justify") {
        for a in j.args() {
            match a.text() {
                Some("left") => e.hjust = 1,
                Some("right") => e.hjust = -1,
                Some("top") => e.vjust = 1,
                Some("bottom") => e.vjust = -1,
                _ => {}
            }
        }
    }
    e.hidden |= flag(ef, "hide");
    e
}

/// A field's drawn justification and orientation (KiCad's
/// `SCH_FIELD::GetDrawRotation`, `IsHorizJustifyFlipped` and
/// `IsVertJustifyFlipped`): KiCad centres the text on its transformed box,
/// which is the file position with the justification flipped wherever
/// the transform reverses the text's axis.
fn field_align(xf: &Xf, text_angle: i32, hjust: i8, vjust: i8) -> (HAlign, VAlign, bool) {
    // Fields are horizontal or vertical (reading upwards).
    let a_vert = text_angle % 180 == 90;
    let draw_vert = a_vert ^ (xf.y1 != 0);
    let frame = |vert: bool| -> (Pt, Pt) {
        if vert {
            (Pt::new(0, -1), Pt::new(1, 0))
        } else {
            (Pt::new(1, 0), Pt::new(0, 1))
        }
    };
    let (along_a, down_a) = frame(a_vert);
    let (along_d, down_d) = frame(draw_vert);
    let dot = |a: Pt, b: Pt| a.x * b.x + a.y * b.y;
    let sh = i64::from(hjust) * dot(xf.apply(along_a), along_d);
    let sv = i64::from(vjust) * dot(xf.apply(down_a), down_d);
    let h = match sh.signum() {
        1 => HAlign::Left,
        -1 => HAlign::Right,
        _ => HAlign::Center,
    };
    let v = match sv.signum() {
        1 => VAlign::Top,
        -1 => VAlign::Bottom,
        _ => VAlign::Center,
    };
    (h, v, draw_vert)
}

fn label(item: &Sexp, head: &str) -> Result<Label, String> {
    let (p, angle) = at(item)?;
    Ok(Label {
        kind: if head == "global_label" {
            LabelKind::Global
        } else {
            LabelKind::Local
        },
        text: item
            .args()
            .first()
            .and_then(Sexp::text)
            .unwrap_or("")
            .to_string(),
        at: p,
        angle,
        shape: if head == "label" {
            None
        } else {
            item.value_of("shape").map(str::to_string)
        },
        size: effects(item).size,
    })
}

fn note(item: &Sexp) -> Result<Note, String> {
    let (p, angle) = at(item)?;
    let e = effects(item);
    let text = item.args().first().and_then(Sexp::text).unwrap_or("");
    Ok(Note {
        lines: text.split('\n').map(str::to_string).collect(),
        at: p,
        angle,
        size: e.size,
        align: match e.hjust {
            1 => HAlign::Left,
            -1 => HAlign::Right,
            _ => HAlign::Center,
        },
        valign_top: e.vjust == 1,
        bold: e.bold,
        italic: e.italic,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sch(version: u32, body: &str) -> BTreeMap<String, String> {
        let mut m = BTreeMap::new();
        m.insert(
            "r.kicad_sch".to_string(),
            format!(
                "(kicad_sch (version {version}) (generator \"eeschema\") (uuid \"root-uuid\") \
                 (paper \"A4\")\n{body})"
            ),
        );
        m
    }

    const LIB: &str = r#"(lib_symbols
      (symbol "power:P" (power) (pin_names (offset 0) (hide yes))
        (symbol "P_1_1" (pin power_in line (at 0 0 90) (length 0) (name "~") (number "1"))))
      (symbol "power:PG" (power global)
        (symbol "PG_1_1" (pin power_in line (at 0 0 90) (length 0) (name "") (number "1"))))
      (symbol "power:PL" (power local)
        (symbol "PL_1_1" (pin power_in line (at 0 0 90) (length 0) (name "") (number "1"))))
      (symbol "Device:R" (pin_numbers (hide yes)) (pin_names (offset 0))
        (symbol "R_0_1" (rectangle (start -1.016 2.54) (end 1.016 -2.54) (fill (type none))))
        (symbol "R_1_1"
          (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
          (pin passive line (at 0 -3.81 90) (length 1.27) hide (name "x") (number "2")))))"#;

    fn inst(lib: &str, r: &str, x: &str, extra: &str) -> String {
        format!(
            "(symbol (lib_id \"{lib}\") (at {x} 10 0) (unit 1) {extra} (uuid \"u-{r}\")
               (property \"Reference\" \"{r}\" (at 0 0 0)) (property \"Value\" \"~\" (at 0 0 0))
               (instances (project \"p\" (path \"/root-uuid\" (reference \"{r}\") (unit 1)))))"
        )
    }

    #[test]
    fn power_tokens_and_tilde_by_version() {
        let body = format!(
            "{LIB}\n{}\n{}\n{}\n{}",
            inst("power:P", "#PWR1", "10", ""),
            inst("power:PG", "#PWR2", "20", ""),
            inst("power:PL", "#PWR3", "30", ""),
            inst("Device:R", "R1", "40", "")
        );
        for (version, empty) in [(20250114, true), (TILDE_LITERAL, false), (20260306, false)] {
            let s = read_schematic_texts(&sch(version, &body), "r.kicad_sch").unwrap();
            assert_eq!(s.root_uuid, "root-uuid");
            assert_eq!(s.pages.len(), 1);
            let p = &s.pages[0];
            assert_eq!((p.number.as_str(), p.names.as_str()), ("1", "/"));
            assert_eq!(p.tstamps, "/");
            assert_eq!(p.paper, (2_970_000, 2_100_000));
            let powers: Vec<Power> = p.symbols.iter().map(|s| s.power).collect();
            assert_eq!(
                powers,
                [Power::Global, Power::Global, Power::Local, Power::None]
            );
            let r = &p.symbols[3];
            assert_eq!(r.reference, "R1");
            // `~` is empty text only below version 20250318.
            let want = if empty { "" } else { "~" };
            assert_eq!(r.pins[0].name, want, "{version}");
            assert_eq!(r.value, want, "{version}");
            assert_eq!(p.symbols[0].pins[0].name, want);
            // Pin flags: the second pin is hidden (bare atom form), numbers
            // hidden for the symbol, names shown at offset 0.
            assert!(!r.pins[0].hidden && r.pins[1].hidden);
            assert!(r.pins.iter().all(|p| !p.show_number && p.show_name));
            assert_eq!(r.pins[0].name_offset, 0);
            // R1 at (40, 10): pin 1 at library (0, 3.81) is above the body.
            assert_eq!(r.pins[0].at, Pt::new(400_000, 61_900));
            assert_eq!(r.pins[0].root, Pt::new(400_000, 74_600));
            assert_eq!(
                r.shapes,
                [Shape::Rect {
                    a: Pt::new(389_840, 74_600),
                    b: Pt::new(410_160, 125_400),
                    fill: Fill::None
                }]
            );
            assert!(s.warnings.is_empty(), "{:?}", s.warnings);
        }
    }

    #[test]
    fn fields_flip_with_the_transform() {
        // A left/bottom field on an upright symbol stays left/bottom; turned
        // by 180 degrees it flips both ways; mirrored in y it flips
        // horizontally only; turned by 90 degrees a horizontal field is
        // drawn vertically.
        let r0 = Xf::from_at(0, Mirror::None).unwrap();
        let r90 = Xf::from_at(90, Mirror::None).unwrap();
        let r180 = Xf::from_at(180, Mirror::None).unwrap();
        let my = Xf::from_at(0, Mirror::Y).unwrap();
        let mx = Xf::from_at(0, Mirror::X).unwrap();
        assert_eq!(
            field_align(&r0, 0, 1, -1),
            (HAlign::Left, VAlign::Bottom, false)
        );
        assert_eq!(
            field_align(&r180, 0, 1, -1),
            (HAlign::Right, VAlign::Top, false)
        );
        assert_eq!(
            field_align(&my, 0, 1, -1),
            (HAlign::Right, VAlign::Bottom, false)
        );
        assert_eq!(
            field_align(&mx, 0, 1, -1),
            (HAlign::Left, VAlign::Top, false)
        );
        assert_eq!(
            field_align(&r90, 0, 1, 0),
            (HAlign::Left, VAlign::Center, true)
        );
        // The vendored +3V3 at 90 degrees: Value at text angle 90, justify
        // left, is drawn horizontally and right-aligned (left of its anchor).
        assert_eq!(
            field_align(&r90, 90, 1, 0),
            (HAlign::Right, VAlign::Center, false)
        );
        assert_eq!(
            field_align(&r0, 0, 0, 0),
            (HAlign::Center, VAlign::Center, false)
        );
    }

    #[test]
    fn hierarchy_instances_cycles_and_missing_files() {
        let mut files = BTreeMap::new();
        let sheet = |uuid: &str, name: &str, file: &str, page: &str, parent: &str| {
            format!(
                "(sheet (at 10 10) (size 20 10) (uuid \"{uuid}\") \
                 (property \"Sheetname\" \"{name}\") (property \"Sheetfile\" \"{file}\") \
                 (instances (project \"p\" (path \"{parent}\" (page \"{page}\")))))"
            )
        };
        files.insert(
            "top.kicad_sch".to_string(),
            format!(
                "(kicad_sch (version 20250114) (uuid \"R\") (paper \"A3\") {} {} \
                 (sheet_instances (path \"/\" (page \"1\"))))",
                sheet("s2", "Second", "sub/b.kicad_sch", "10", "/R"),
                sheet("s1", "First", "sub/b.kicad_sch", "2", "/R"),
            ),
        );
        // One sheet symbol in a file used twice: one page entry per
        // instance path of the file holding it.
        files.insert(
            "sub/b.kicad_sch".to_string(),
            "(kicad_sch (version 20250114) (uuid \"B\") (paper \"A4\" portrait) \
             (sheet (at 10 10) (size 20 10) (uuid \"l1\") \
             (property \"Sheetname\" \"Leaf\") (property \"Sheetfile\" \"c.kicad_sch\") \
             (instances (project \"p\" (path \"/R/s1\" (page \"3\")) (path \"/R/s2\" (page \"11\"))))))"
                .to_string(),
        );
        files.insert(
            "sub/c.kicad_sch".to_string(),
            "(kicad_sch (version 20250114) (uuid \"C\") (paper \"User\" 100 50.5) (junction (at 1 1)) (frobnicate))"
                .to_string(),
        );
        let s = read_schematic_texts(&files, "top.kicad_sch").unwrap();
        let got: Vec<(&str, &str, &str, &str)> = s
            .pages
            .iter()
            .map(|p| {
                (
                    p.number.as_str(),
                    p.names.as_str(),
                    p.tstamps.as_str(),
                    p.file.as_str(),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                ("1", "/", "/", "top.kicad_sch"),
                ("2", "/First/", "/s1/", "sub/b.kicad_sch"),
                ("3", "/First/Leaf/", "/s1/l1/", "sub/c.kicad_sch"),
                ("10", "/Second/", "/s2/", "sub/b.kicad_sch"),
                ("11", "/Second/Leaf/", "/s2/l1/", "sub/c.kicad_sch"),
            ]
        );
        assert_eq!(s.pages[1].paper, (2_100_000, 2_970_000));
        assert_eq!(s.pages[2].paper, (1_000_000, 505_000));
        let boxes: Vec<(&str, &str)> = s.pages[0]
            .sheets
            .iter()
            .map(|b| (b.name.as_str(), b.page.as_str()))
            .collect();
        assert_eq!(boxes, [("Second", "10"), ("First", "2")]);
        assert_eq!(s.pages[1].sheets[0].file, "sub/c.kicad_sch");
        // One warning per kind and file, even with two instances.
        assert_eq!(
            s.warnings,
            [
                "sub/c.kicad_sch: 1 x junction not drawn by this build",
                "sub/c.kicad_sch: 1 x unknown item (frobnicate) ignored",
            ]
        );

        // A cycle is refused.
        let mut cyc = files.clone();
        cyc.insert(
            "sub/c.kicad_sch".to_string(),
            format!(
                "(kicad_sch (version 20250114) (uuid \"C\") (paper \"A4\") {})",
                sheet("x", "Loop", "b.kicad_sch", "4", "/R/s1/l1")
            ),
        );
        let e = read_schematic_texts(&cyc, "top.kicad_sch").err().unwrap();
        assert!(e.contains("cycle"), "{e}");
        // A missing child file and a version the gate refuses.
        let mut miss = files.clone();
        miss.remove("sub/c.kicad_sch");
        let e = read_schematic_texts(&miss, "top.kicad_sch").err().unwrap();
        assert!(e.contains("sub/c.kicad_sch"), "{e}");
        let mut new = files.clone();
        new.insert(
            "sub/c.kicad_sch".to_string(),
            "(kicad_sch (version 20990101) (uuid \"C\") (paper \"A4\"))".to_string(),
        );
        let e = read_schematic_texts(&new, "top.kicad_sch").err().unwrap();
        assert!(e.contains("newer"), "{e}");
    }

    /// An absolute Sheetfile names its file by the file name alone in the
    /// pages, the sheet boxes, the warnings and the error (ADR-017 D11): a
    /// file outside the root's directory, a relative child of it (resolved
    /// against its own directory, as KiCad does), and a missing Windows
    /// path.
    #[test]
    fn absolute_sheet_files_are_named_without_their_path() {
        let sheet = |uuid: &str, file: &str, page: &str, parent: &str| {
            format!(
                "(sheet (at 10 10) (size 20 10) (uuid \"{uuid}\") \
                 (property \"Sheetname\" \"{uuid}\") (property \"Sheetfile\" \"{file}\") \
                 (instances (project \"p\" (path \"{parent}\" (page \"{page}\")))))"
            )
        };
        let mut files = BTreeMap::new();
        files.insert(
            "top.kicad_sch".to_string(),
            format!(
                "(kicad_sch (version 20250114) (uuid \"R\") (paper \"A4\") {} \
                 (sheet_instances (path \"/\" (page \"1\"))))",
                sheet("o", "/home/someone/shared/./lib/o.kicad_sch", "2", "/R"),
            ),
        );
        // Newer than this build reads: a warning that names the file.
        files.insert(
            "/home/someone/shared/lib/o.kicad_sch".to_string(),
            format!(
                "(kicad_sch (version 20990101) (uuid \"O\") (paper \"A4\") {})",
                sheet("p", "../p.kicad_sch", "3", "/R/o"),
            ),
        );
        files.insert(
            "/home/someone/shared/p.kicad_sch".to_string(),
            "(kicad_sch (version 20250114) (uuid \"P\") (paper \"A4\"))".to_string(),
        );
        let r = read_schematic_texts(&files, "top.kicad_sch");
        // 20990101 is refused, not warned: read it at a version it takes.
        assert!(r.is_err());
        let e = r.err().unwrap();
        assert!(e.starts_with("o.kicad_sch: "), "{e}");
        assert!(!e.contains("/home"), "{e}");
        files.insert(
            "/home/someone/shared/lib/o.kicad_sch".to_string(),
            format!(
                "(kicad_sch (version 20250114) (uuid \"O\") (paper \"A4\") {} (frobnicate))",
                sheet("p", "../p.kicad_sch", "3", "/R/o"),
            ),
        );
        let s = read_schematic_texts(&files, "top.kicad_sch").unwrap();
        let got: Vec<&str> = s.pages.iter().map(|p| p.file.as_str()).collect();
        assert_eq!(got, ["top.kicad_sch", "o.kicad_sch", "p.kicad_sch"]);
        assert_eq!(s.pages[0].sheets[0].file, "o.kicad_sch");
        assert_eq!(s.pages[1].sheets[0].file, "p.kicad_sch");
        assert!(!s.warnings.is_empty());
        assert!(
            s.warnings.iter().all(|w| !w.contains("/home")),
            "{:?}",
            s.warnings
        );
        // A missing file outside, written as a Windows path.
        let mut win = files.clone();
        win.insert(
            "top.kicad_sch".to_string(),
            format!(
                "(kicad_sch (version 20250114) (uuid \"R\") (paper \"A4\") {})",
                sheet("w", "D:\\\\work\\\\w.kicad_sch", "2", "/R"),
            ),
        );
        let e = read_schematic_texts(&win, "top.kicad_sch").err().unwrap();
        assert_eq!(e, "read w.kicad_sch: no such file");
        // The helpers.
        assert!(is_abs("/a") && is_abs("\\\\srv\\x") && is_abs("C:/x") && is_abs("c:\\x"));
        assert!(!is_abs("a/b") && !is_abs("../b") && !is_abs("x"));
        assert_eq!(lexical_abs("/a/./b/../c//d"), "/a/c/d");
        assert_eq!(lexical_abs("D:\\w\\..\\x.kicad_sch"), "D:/x.kicad_sch");
        assert_eq!(lexical_abs("/../a"), "/a");
    }

    #[test]
    fn helpers() {
        assert_eq!(unit_style("R_0_1"), Some((0, 1)));
        assert_eq!(unit_style("Q_Dual_NMOS_S1G1D2S2G2D1_2_1"), Some((2, 1)));
        assert_eq!(unit_style("R_x_1"), None);
        assert_eq!(unit_style("1_1"), None);
        assert_eq!(rel_join("a/b.kicad_sch", "../c.kicad_sch"), "c.kicad_sch");
        assert_eq!(
            rel_join("r.kicad_sch", "../lib/c.kicad_sch"),
            "../lib/c.kicad_sch"
        );
        assert_eq!(
            rel_join("a/b.kicad_sch", "../../c.kicad_sch"),
            "../c.kicad_sch"
        );
        assert_eq!(
            rel_join("a/b.kicad_sch", "./s/./c.kicad_sch"),
            "a/s/c.kicad_sch"
        );
        assert_eq!(
            rel_join("a/b.kicad_sch", "/abs/c.kicad_sch"),
            "/abs/c.kicad_sch"
        );
        assert!(page_key("2") < page_key("10"));
        assert!(page_key("10") < page_key("A"));
        let s = sexp::parse("(pin (hide yes) (x no) bare)").unwrap();
        assert!(flag(&s, "hide") && flag(&s, "bare") && !flag(&s, "x") && !flag(&s, "y"));
    }
}
