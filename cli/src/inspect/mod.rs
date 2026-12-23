//! The board inspector, `bb run --inspect <port>` (ADR-017).
//!
//! While a `--gdb` run lasts, `bb` serves a read-only view of the whole
//! board on `127.0.0.1`, behind a per-run token: `board.json` (what does
//! not change), one SVG per schematic sheet with a stable id per pin, two
//! SVGs per layout (Amendment 3: the front and the back, a pad per pin),
//! and `snapshot.json` (the board's state now, with a long-poll). A thin
//! page (`page/`) reads those and nothing else; a later viewer panel reads
//! the same resources (D2).
//!
//! Passive: the inspector's analog outputs reach no output file and no
//! engine reads them (D5), its probe adds no boundary and never fails
//! (D6), the server reads copies (D10), and nothing is written to `--out`,
//! `run.json` or the project.
//!
//! - [`map`]: board nets and pins to the kernel nets they show;
//! - [`probe`]: the kernel view, published at every exchange;
//! - [`snapshot`]: `snapshot.json` from one consistent read;
//! - [`server`]: the std-only HTTP subset;
//! - [`schematic`]: locating, drawing and cross-checking the sheets;
//! - [`pcb`]: the same for the layout (Amendment 3);
//! - `expect`: the kernel's expectations, read from the run's own
//!   evaluator (`NetSampler::assertions`, D6).

mod expect;
pub mod map;
pub mod pcb;
pub mod probe;
pub mod schematic;
pub mod server;
pub mod snapshot;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex};

use bb_analog_ngspice::OutputBinding;
use bbcore::assert::{AtWhat, AtWhen, Kind, Sel, Spec};
use bbcore::cjson::Json;
use bbcore::Time;

use map::{inspect_net, InspectMap};
use probe::{InspectProbe, KernelView};

/// The bound of D1 on the estimate of D5.
pub const INSPECT_SAVE_MAX_MB: u64 = 2048;

pub struct Prepared {
    pub map: InspectMap,
    /// The analog outputs of D5, in node order.
    pub outputs: Vec<OutputBinding>,
    /// `board.json`, canonical.
    pub board_json: String,
    /// Route ("main/4": a board and a page's key) -> SVG.
    pub sheets: BTreeMap<String, String>,
    /// Route ("main/top": a board and a side) -> the layout's SVG
    /// (Amendment 3).
    pub layouts: BTreeMap<String, String>,
    /// Empty when the image has no usable `.symtab`.
    pub symbols: crate::image::Symbols,
    /// The estimate of D5, in MB (printed at startup).
    pub save_mb: u64,
    /// The run has assertions.
    have_asserts: bool,
}

/// What `prepare` reads. `run` builds it before the assertion specs move
/// into the kernel.
pub struct Inputs<'a> {
    /// `prepare` reads the project's `board.bbm` from here (current: `bb
    /// run` has already refused a stale one).
    pub project_dir: &'a std::path::Path,
    /// The CPU target's reference (`main:U10`).
    pub target: &'a str,
    pub scope: &'a crate::elab::InspectScope,
    pub asserts: &'a [Spec],
    /// `(kernel net, SPICE node)` of the analog nets the assertions read.
    pub assert_nodes: &'a [(String, String)],
    pub binds: &'a [crate::devices::Bind],
    /// The run's ELF image; a symbol problem gives no symbol, never an
    /// error.
    pub image: &'a std::path::Path,
    /// `--for` and the lattice cell, for the memory estimate of D5.
    pub duration: Time,
    pub quantum: Time,
}

/// The memory estimate of D5: `n` saved node vectors, at least one point
/// per lattice cell, 8 bytes a point. Bytes.
fn save_bytes(n: usize, duration: Time, quantum: Time) -> u128 {
    let q = u128::from(quantum.as_fs().max(1));
    let cells = u128::from(duration.as_fs()).div_ceil(q);
    n as u128 * cells * 8
}

/// After elaboration, before any engine starts. Errors only for what
/// fails the run (an unreadable `board.bbm`, the memory bound); a
/// schematic, layout or symbol problem gives a table, an undrawn layout or
/// no symbol.
pub fn prepare(i: &Inputs<'_>) -> Result<Prepared, String> {
    let bbm_path = i.project_dir.join(crate::import::BOARD_FILE);
    let text = std::fs::read_to_string(&bbm_path)
        .map_err(|e| format!("--inspect: read {}: {e}", bbm_path.display()))?;
    let bbm = bbcore::board::Board::parse(&text)
        .map_err(|e| format!("--inspect: {}: {e}", bbm_path.display()))?;
    let mut map = map::build(&bbm, i.scope, i.binds, i.target, i.assert_nodes);

    // D5: one analog output per deck node of a board net in the scope and
    // per open fault's node, node 0 excepted.
    let mut nodes: BTreeSet<String> = i
        .scope
        .nodes
        .values()
        .filter(|n| n.as_str() != "0")
        .cloned()
        .collect();
    nodes.extend(i.scope.opened.values().map(|n| n.to_ascii_lowercase()));
    let outputs: Vec<OutputBinding> = nodes
        .iter()
        .map(|n| OutputBinding {
            pin: inspect_net(n),
            node: n.clone(),
        })
        .collect();
    let bytes = save_bytes(outputs.len(), i.duration, i.quantum);
    if bytes > u128::from(INSPECT_SAVE_MAX_MB) * 1_000_000 {
        return Err(format!(
            "--inspect: the {} node vectors it saves over --for {} would take at least {} MB \
             ({} nodes x {} lattice cells x 8 bytes), above the inspector's bound of {} MB \
             (ADR-017 D1, D5): shorten --for, or narrow the bench's [analog] nets",
            outputs.len(),
            i.duration,
            bytes / 1_000_000,
            outputs.len(),
            u128::from(i.duration.as_fs()).div_ceil(u128::from(i.quantum.as_fs().max(1))),
            INSPECT_SAVE_MAX_MB
        ));
    }
    let save_mb = u64::try_from(bytes / 1_000_000).unwrap_or(u64::MAX);

    // D9: each board's schematic, from its source in bb.toml.
    let sources: BTreeMap<String, crate::project::Source> =
        match crate::project::Project::read(i.project_dir) {
            Ok(p) => p.boards.into_iter().map(|b| (b.id, b.source)).collect(),
            Err(_) => BTreeMap::new(),
        };
    let mut drawings: BTreeMap<String, schematic::Drawing> = BTreeMap::new();
    let mut sheets = BTreeMap::new();
    for b in &mut map.boards {
        let root = sources
            .get(&b.name)
            .map(|s| schematic::root_of(i.project_dir, s));
        b.root = root.as_ref().map(|r| r.1.clone());
        let d = schematic::draw(
            &b.name,
            root.as_ref().map(|(l, p)| (l.as_str(), p.as_path())),
            &b.parts,
        );
        for (key, svg) in &d.svgs {
            sheets.insert(format!("{}/{key}", b.name), svg.clone());
        }
        drawings.insert(b.name.clone(), d);
    }

    // Amendment 3: each board's layout, next to its source. Its copper nets
    // are named as the importer names nets (ADR-007 D7: qualified in a
    // project of more than one board).
    let multi = map.boards.len() > 1;
    let mut pcbs: BTreeMap<String, pcb::Drawing> = BTreeMap::new();
    let mut layouts = BTreeMap::new();
    for b in &map.boards {
        let file = sources.get(&b.name).map(|s| pcb::file_of(i.project_dir, s));
        let nets: BTreeSet<String> = map
            .nets
            .iter()
            .filter(|(_, n)| n.board == b.name)
            .map(|(k, _)| k.clone())
            .collect();
        let mut d = pcb::draw(
            &b.name,
            file.as_ref().map(|(l, p)| (l.as_str(), p.as_path())),
            &b.parts,
            &nets,
            multi,
        );
        // Moved, not copied: a layout's two SVGs are megabytes.
        for (side, svg) in std::mem::take(&mut d.svgs) {
            layouts.insert(format!("{}/{side}", b.name), svg);
        }
        pcbs.insert(b.name.clone(), d);
    }

    // D11: the image's symbols; a problem is a warning, never an error.
    let mut image_warning = None;
    let symbols = match std::fs::read(i.image)
        .map_err(|e| e.to_string())
        .and_then(|b| crate::image::elf_symbols(&b))
    {
        Ok(s) if s.is_empty() => {
            image_warning = Some(format!(
                "the image {} has no function symbol (the PC is shown without one)",
                file_name(i.image)
            ));
            s
        }
        Ok(s) => s,
        Err(e) => {
            image_warning = Some(format!(
                "the image {} gives no symbols: {e} (the PC is shown without one)",
                file_name(i.image)
            ));
            crate::image::Symbols::default()
        }
    };
    if let Some(w) = &image_warning {
        eprintln!("bb run: warning: inspector: {w}");
    }
    let board_json = board_json(
        &map,
        &drawings,
        &pcbs,
        &layouts,
        i,
        image_warning.as_deref(),
    )
    .to_canonical();
    Ok(Prepared {
        map,
        outputs,
        board_json,
        sheets,
        layouts,
        symbols,
        save_mb,
        have_asserts: !i.asserts.is_empty(),
    })
}

fn file_name(p: &std::path::Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// How a file next to a board's source is named in `board.json`, in the
/// layout's SVGs and in messages: never an absolute path (D11). `file` is
/// the source's path as `bb.toml` writes it, with the file's extension. A
/// relative path that stays inside the project directory is kept as
/// written. An absolute one, or one that leaves the project directory
/// (`../`), is named by its path relative to the project directory when it
/// lies inside it, else by its file name alone. Paths are compared as text
/// (`.` and `..` resolved, no symbolic link followed).
pub(crate) fn source_label(project_dir: &std::path::Path, file: &std::path::Path) -> String {
    use std::path::Component;
    let mut depth = 0usize;
    let mut inside = true;
    for c in file.components() {
        match c {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir if depth > 0 => depth -= 1,
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                inside = false;
                break;
            }
        }
    }
    if inside {
        return file.to_string_lossy().into_owned();
    }
    let lexical = |p: &std::path::Path| -> std::path::PathBuf {
        let mut out = std::path::PathBuf::new();
        for c in p.components() {
            match c {
                Component::CurDir => {}
                Component::ParentDir => {
                    out.pop();
                }
                c => out.push(c.as_os_str()),
            }
        }
        out
    };
    let (Ok(base), Ok(full)) = (
        std::path::absolute(project_dir),
        std::path::absolute(project_dir.join(file)),
    ) else {
        return file_name(file);
    };
    let (base, full) = (lexical(&base), lexical(&full));
    match full.strip_prefix(&base) {
        Ok(rel) if rel.components().next().is_some() => rel.to_string_lossy().into_owned(),
        _ => file_name(file),
    }
}

fn opt_str(v: Option<&str>) -> Json {
    v.map_or(Json::Null, Json::str)
}

fn strs<'a>(v: impl IntoIterator<Item = &'a str>) -> Json {
    Json::Arr(v.into_iter().map(Json::str).collect())
}

fn count(n: usize) -> Json {
    Json::Int(i128::try_from(n).unwrap_or(i128::MAX))
}

/// A board's `pcb` in `board.json` (Amendment 3): `null` without a layout;
/// each view's `svg` is its route, or `null` when the layout is not drawn.
/// `layers` (the copper layers in stack order, F.Cu first) is for the
/// page's layer switches.
fn pcb_json(board: &str, d: Option<&pcb::Drawing>, layouts: &BTreeMap<String, String>) -> Json {
    let Some(d) = d.filter(|d| d.present) else {
        return Json::Null;
    };
    let views = pcb::SIDES
        .iter()
        .map(|s| {
            let key = format!("{board}/{}", s.key());
            Json::obj([
                ("side", Json::str(s.key())),
                (
                    "svg",
                    if layouts.contains_key(&key) {
                        Json::str(format!("pcb/{key}.svg"))
                    } else {
                        Json::Null
                    },
                ),
            ])
        })
        .collect();
    Json::obj([
        ("file", Json::str(&d.file)),
        ("drawn", Json::Bool(d.drawn)),
        ("problems", strs(d.problems.iter().map(String::as_str))),
        ("warnings", strs(d.warnings.iter().map(String::as_str))),
        ("views", Json::Arr(views)),
        ("w_nm", Json::Int(i128::from(d.w_nm))),
        ("h_nm", Json::Int(i128::from(d.h_nm))),
        ("footprints", count(d.footprints)),
        ("pads", count(d.pads)),
        (
            "extra_footprints",
            strs(d.extra_footprints.iter().map(String::as_str)),
        ),
        ("layers", strs(d.layers.iter().map(String::as_str))),
    ])
}

/// A window as text (D11's `expect[].window`), for the page.
fn window_text(w: &bbcore::assert::Window) -> String {
    let fmt_fs = |t: Time| bbcore::assert::fmt_fs(i64::try_from(t.as_fs()).unwrap_or(i64::MAX));
    let sel = |s: &Sel| match s {
        Sel::Edge { net, level } => format!("{net} {}", if *level == 1 { "rise" } else { "fall" }),
        Sel::Log { pattern, source } => match source {
            Some(src) => format!("{src} log {:?}", pattern.literal),
            None => format!("log {:?}", pattern.literal),
        },
        Sel::Cross {
            sig,
            below,
            threshold_uv,
        } => format!(
            "V({}){} {} {}",
            sig.net,
            sig.minus
                .as_ref()
                .map(|m| format!(" - V({m})"))
                .unwrap_or_default(),
            if *below { "below" } else { "above" },
            bbcore::assert::fmt_uv(*threshold_uv)
        ),
    };
    let mut parts = Vec::new();
    match &w.after {
        Some((s, d)) if d.is_zero() => parts.push(format!("after {}", sel(s))),
        Some((s, d)) => parts.push(format!("after {} + {}", sel(s), fmt_fs(*d))),
        None => parts.push(format!("from {}", fmt_fs(w.from))),
    }
    if w.after.is_some() && !w.from.is_zero() {
        parts.push(format!("(not before {})", fmt_fs(w.from)));
    }
    match (&w.to, &w.until) {
        (Some(t), Some(u)) => parts.push(format!("to {} or until {}", fmt_fs(*t), sel(u))),
        (Some(t), None) => parts.push(format!("to {}", fmt_fs(*t))),
        (None, Some(u)) => parts.push(format!("until {}", sel(u))),
        (None, None) => parts.push("to the end".to_string()),
    }
    if let Some((n, l)) = &w.while_level {
        parts.push(format!("while {n} is {l}"));
    }
    parts.join(" ")
}

/// The static part of one assertion (D11's `expect[]`, ADR-017
/// Amendment 1): `nets` and `ref_nets` are board nets only (an analog
/// kernel net's by its deck node, a digital one's by the pins and
/// digital-only nets bound to it), and `kernel_nets` the kernel nets the
/// assertion reads, as its file names them.
fn expect_json(map: &InspectMap, s: &Spec) -> Json {
    // Board nets and kernel nets, each in first-read order, without repeats.
    fn add(v: &mut Vec<String>, x: String) {
        if !v.contains(&x) {
            v.push(x);
        }
    }
    struct Reads<'m> {
        map: &'m InspectMap,
        nets: Vec<String>,
        ref_nets: Vec<String>,
        kernel: Vec<String>,
    }
    impl Reads<'_> {
        fn net(&mut self, k: &str) {
            for b in self.map.board_nets_of(k) {
                add(&mut self.nets, b);
            }
            add(&mut self.kernel, k.to_string());
        }
        fn sig(&mut self, g: &bbcore::assert::Signal) {
            self.net(&g.net);
            if let Some(m) = &g.minus {
                for b in self.map.board_nets_of(m) {
                    add(&mut self.ref_nets, b);
                }
                add(&mut self.kernel, m.clone());
            }
        }
        fn sel(&mut self, e: &Sel) {
            match e {
                Sel::Edge { net, .. } => self.net(net),
                Sel::Cross { sig, .. } => self.sig(sig),
                Sel::Log { .. } => {}
            }
        }
    }
    let mut r = Reads {
        map,
        nets: Vec::new(),
        ref_nets: Vec::new(),
        kernel: Vec::new(),
    };
    let (lim, unit) = match &s.kind {
        Kind::Range { sig: g, lim } => {
            r.sig(g);
            (Some(*lim), "uv")
        }
        Kind::At { what, when, lim } => {
            match what {
                AtWhat::Analog(g) => r.sig(g),
                AtWhat::Digital(n) => r.net(n),
            }
            if let AtWhen::Edge { net, .. } = when {
                r.net(net);
            }
            let u = if matches!(what, AtWhat::Analog(_)) {
                "uv"
            } else {
                "count"
            };
            (Some(*lim), u)
        }
        Kind::Settle {
            sig: g,
            net,
            within,
            ..
        } => {
            r.sig(g);
            r.net(net);
            let w = i64::try_from(within.as_fs()).unwrap_or(i64::MAX);
            (
                Some(bbcore::assert::Limits {
                    min: None,
                    max: Some(w),
                }),
                "fs",
            )
        }
        Kind::EdgeTiming {
            start, end, lim, ..
        } => {
            r.sel(start);
            r.sel(end);
            (Some(*lim), "fs")
        }
        Kind::Count { net, lim, .. } => {
            r.net(net);
            (Some(*lim), "count")
        }
        Kind::Frequency { net, lim, .. } => {
            r.net(net);
            (Some(*lim), "fs")
        }
        Kind::Log { field, lim, .. } => (
            Some(*lim),
            match field.as_ref().map(|f| f.1) {
                Some(bbcore::assert::Unit::Uv) => "uv",
                Some(bbcore::assert::Unit::Fs) => "fs",
                _ => "count",
            },
        ),
        Kind::Event { lim, .. } => (Some(*lim), "count"),
    };
    let Reads {
        nets,
        ref_nets,
        kernel,
        ..
    } = r;
    let pin_id = map
        .limit_pins
        .get(&s.name)
        .map(|(b, r, n)| bb_kicad::svg::pin_id(b, r, n));
    let lim_int = |v: Option<i64>| v.map_or(Json::Null, |x| Json::Int(i128::from(x)));
    Json::obj([
        ("name", Json::str(&s.name)),
        ("kind", Json::str(s.kind.name())),
        ("nets", strs(nets.iter().map(String::as_str))),
        ("ref_nets", strs(ref_nets.iter().map(String::as_str))),
        ("kernel_nets", strs(kernel.iter().map(String::as_str))),
        ("pin_id", opt_str(pin_id.as_deref())),
        ("min", lim_int(lim.and_then(|l| l.min))),
        ("max", lim_int(lim.and_then(|l| l.max))),
        ("unit", Json::str(unit)),
        ("window", Json::str(window_text(&s.window))),
        ("msg", opt_str(s.msg.as_deref())),
    ])
}

/// `board.json` (D11, Interfaces F).
fn board_json(
    map: &InspectMap,
    drawings: &BTreeMap<String, schematic::Drawing>,
    pcbs: &BTreeMap<String, pcb::Drawing>,
    layouts: &BTreeMap<String, String>,
    i: &Inputs<'_>,
    image_warning: Option<&str>,
) -> Json {
    let target_board = i.target.split_once(':').map_or("", |x| x.0);
    let empty = schematic::Drawing::default();
    let boards: Vec<Json> = map
        .boards
        .iter()
        .map(|b| {
            let d = drawings.get(&b.name).unwrap_or(&empty);
            let mut warnings: Vec<&str> = d.warnings.iter().map(String::as_str).collect();
            if b.name == target_board {
                warnings.extend(image_warning);
            }
            Json::obj([
                ("board", Json::str(&b.name)),
                ("ground", Json::str(&b.ground)),
                ("drawn", Json::Bool(d.drawn)),
                ("problems", strs(d.problems.iter().map(String::as_str))),
                ("warnings", strs(warnings)),
                ("pcb", pcb_json(&b.name, pcbs.get(&b.name), layouts)),
                (
                    "pages",
                    Json::Arr(
                        d.pages
                            .iter()
                            .map(|p| {
                                Json::obj([
                                    ("sheet", Json::str(&p.key)),
                                    ("page", Json::str(&p.number)),
                                    ("names", Json::str(&p.names)),
                                    ("file", Json::str(&p.file)),
                                    (
                                        "svg",
                                        if d.drawn {
                                            Json::str(format!("sheet/{}/{}.svg", b.name, p.key))
                                        } else {
                                            Json::Null
                                        },
                                    ),
                                    ("w_iu", Json::Int(i128::from(p.w_iu))),
                                    ("h_iu", Json::Int(i128::from(p.h_iu))),
                                ])
                            })
                            .collect(),
                    ),
                ),
            ])
        })
        .collect();
    let nets: Vec<Json> = map
        .nets
        .iter()
        .map(|(name, n)| {
            Json::obj([
                ("net", Json::str(name)),
                ("board", Json::str(&n.board)),
                ("scope", Json::str(n.scope.as_str())),
                ("node", opt_str(n.node.as_deref())),
                ("kernel", opt_str(n.kernel.as_deref())),
                ("why", opt_str(n.why.as_deref())),
            ])
        })
        .collect();
    let mut pins: Vec<(String, Json)> = map
        .pins
        .iter()
        .map(|((b, r, n), p)| {
            let id = bb_kicad::svg::pin_id(b, r, n);
            // The page that draws the pin: its key (where the page finds
            // its sheet) and KiCad's page number (shown only).
            let (sheet, page, hidden) = drawings
                .get(b)
                .and_then(|d| {
                    let (i, h) = d.pin_pages.get(&(r.clone(), n.clone()))?;
                    let pg = d.pages.get(*i)?;
                    Some((Some(pg.key.as_str()), Some(pg.number.as_str()), *h))
                })
                .unwrap_or((None, None, false));
            let j = Json::obj([
                ("id", Json::str(&id)),
                ("board", Json::str(b)),
                ("ref", Json::str(r)),
                ("pin", Json::str(n)),
                ("name", Json::str(&p.name)),
                ("net", opt_str(p.net.as_deref())),
                ("kernel", opt_str(p.kernel.as_deref())),
                ("oe", opt_str(p.oe.as_deref())),
                ("sheet", opt_str(sheet)),
                ("page", opt_str(page)),
                ("hidden", Json::Bool(hidden)),
                ("fault", opt_str(p.fault_node.as_deref())),
            ]);
            (id, j)
        })
        .collect();
    pins.sort_by(|a, b| a.0.cmp(&b.0));
    let parts: Vec<Json> = map
        .parts
        .iter()
        .map(|p| {
            Json::obj([
                ("board", Json::str(&p.board)),
                ("ref", Json::str(&p.reference)),
                ("status", Json::str(&p.status)),
                ("why", opt_str(p.why.as_deref())),
            ])
        })
        .collect();
    let mut expect: Vec<(String, Json)> = i
        .asserts
        .iter()
        .map(|s| (s.name.clone(), expect_json(map, s)))
        .collect();
    expect.sort_by(|a, b| a.0.cmp(&b.0));
    Json::obj([
        ("schema", Json::str("bb-inspect-board/0")),
        ("boards", Json::Arr(boards)),
        ("nets", Json::Arr(nets)),
        ("pins", Json::Arr(pins.into_iter().map(|p| p.1).collect())),
        ("parts", Json::Arr(parts)),
        (
            "expect",
            Json::Arr(expect.into_iter().map(|e| e.1).collect()),
        ),
        (
            "cpu",
            Json::obj([
                ("target", Json::str(i.target)),
                ("image", Json::str(file_name(i.image))),
                ("arch", Json::str("cortex-m")),
            ]),
        ),
    ])
}

/// Where the running engines' views come from (taken from the CPU engine
/// after it started, before it moves into the scheduler).
pub struct Sources {
    pub stop: Option<bb_cpu_renode::gdb::SharedStopView>,
    pub cpu: Option<Arc<Mutex<bb_cpu_renode::CpuInspect>>>,
    pub pin_names: Vec<String>,
    pub quantum_ns: u64,
    pub gdb: Option<Arc<Mutex<bb_cpu_renode::gdb::GdbStatus>>>,
}

/// 16 bytes from `/dev/urandom`, as 32 hex characters (D10).
fn token() -> Result<String, String> {
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .map_err(|e| format!("--inspect: read /dev/urandom for the token: {e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

impl Prepared {
    /// Bind 127.0.0.1:<port>, draw the token, start the server.
    pub fn start(self, port: u16, src: Sources) -> Result<Inspector, String> {
        let token = token()?;
        let listener = TcpListener::bind(("127.0.0.1", port))
            .map_err(|e| format!("--inspect {port}: bind 127.0.0.1:{port}: {e}"))?;
        let nets = self.map.kernel_nets.clone();
        let kernel = Arc::new(Mutex::new(KernelView {
            values: vec![None; nets.len()],
            ..KernelView::default()
        }));
        let state = Arc::new(server::State {
            token: token.clone(),
            board_json: self.board_json,
            sheets: self.sheets,
            layouts: self.layouts,
            map: self.map,
            symbols: self.symbols,
            pin_names: src.pin_names,
            quantum_ns: src.quantum_ns,
            kernel: kernel.clone(),
            stop: src.stop,
            cpu: src.cpu,
            gdb: src.gdb,
            stopping: AtomicBool::new(false),
            answered: AtomicU64::new(0),
        });
        let server = server::Server::start(listener, state)?;
        Ok(Inspector {
            url: format!("http://127.0.0.1:{}/{token}/", server.port()),
            kernel,
            nets,
            have_asserts: self.have_asserts,
            server: Some(server),
        })
    }
}

/// The running inspector. Stops its server in [`Inspector::shutdown`], and
/// in `Drop` if `shutdown` was not called (D1, D10).
pub struct Inspector {
    url: String,
    kernel: Arc<Mutex<KernelView>>,
    nets: Vec<String>,
    have_asserts: bool,
    server: Option<server::Server>,
}

impl Inspector {
    /// "http://127.0.0.1:<port>/<token>/".
    pub fn url(&self) -> String {
        self.url.clone()
    }

    /// The probe to pass to `Scheduler::run`, last.
    pub fn probe(&self) -> InspectProbe {
        InspectProbe::new(self.kernel.clone(), self.nets.clone(), self.have_asserts)
    }

    /// Stop the server; the number of requests answered.
    pub fn shutdown(mut self) -> u64 {
        self.stop()
    }

    fn stop(&mut self) -> u64 {
        {
            let mut g = self.kernel.lock().unwrap_or_else(|e| e.into_inner());
            g.ended = true;
        }
        self.server.take().map_or(0, |mut s| s.shutdown())
    }
}

impl Drop for Inspector {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// D5's estimate and D1's bound: E1 cold's 58 nodes over 120 ms of
    /// 10 µs cells is 5.6 MB; E3's 2.7 s with 100 nodes 216 MB; a run past
    /// 2048 MB is refused before any engine starts, naming the count, the
    /// duration and the estimate.
    #[test]
    fn memory_estimate_and_bound() {
        let q = Time::from_us(10);
        assert_eq!(save_bytes(58, Time::from_ms(120), q), 5_568_000);
        assert_eq!(save_bytes(100, Time::from_ms(2700), q), 216_000_000);
        // A partial last cell counts.
        assert_eq!(save_bytes(1, Time::from_us(15), q), 16);
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/dial-me-spinner");
        let mut scope = crate::elab::InspectScope::default();
        for k in 0..100 {
            scope.nodes.insert(format!("N{k}"), format!("n{k}"));
        }
        let elf = dir.join("firmware/prebuilt/led_rail.elf");
        let inputs = |d: Time| Inputs {
            project_dir: &dir,
            target: "main:U10",
            scope: &scope,
            asserts: &[],
            assert_nodes: &[],
            binds: &[],
            image: &elf,
            duration: d,
            quantum: q,
        };
        // 100 nodes x 2 600 000 cells x 8 bytes = 2 080 MB.
        let e = prepare(&inputs(Time::from_secs(26))).err().unwrap();
        assert!(
            e.contains("100 node vectors") && e.contains("2080 MB"),
            "{e}"
        );
        assert!(e.contains("ADR-017 D1, D5"), "{e}");
        let p = prepare(&inputs(Time::from_secs(25))).unwrap();
        assert_eq!(p.save_mb, 2000);
        assert_eq!(p.outputs.len(), 100);
        assert_eq!(p.outputs[0].pin, "#inspect:n0");
    }

    /// `board.json`'s field set and determinism on E1's committed project
    /// (drawn, seven pages, the layout's two views (Amendment 3), the
    /// image's file name, never a path).
    #[test]
    fn board_json_of_e1() {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/dial-me-spinner");
        let scope = crate::elab::InspectScope::default();
        let elf = dir.join("firmware/prebuilt/led_rail.elf");
        let spec = crate::asserts::read_file(&dir.join("asserts/e1.toml"))
            .unwrap()
            .0;
        let i = Inputs {
            project_dir: &dir,
            target: "main:U10",
            scope: &scope,
            asserts: &spec,
            assert_nodes: &[],
            binds: &[],
            image: &elf,
            duration: Time::from_ms(1),
            quantum: Time::from_us(10),
        };
        let p = prepare(&i).unwrap();
        let again = prepare(&i).unwrap();
        assert_eq!(p.board_json, again.board_json);
        assert_eq!(p.sheets.len(), 7);
        // Routed by the page's position (ADR-017 Amendment 1), with KiCad's
        // page number a display field.
        assert_eq!(
            p.sheets.keys().collect::<Vec<_>>(),
            ["main/0", "main/1", "main/2", "main/3", "main/4", "main/5", "main/6"]
        );
        let j = Json::parse(&p.board_json).unwrap();
        let keys: Vec<&str> = j
            .as_obj()
            .unwrap()
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(
            keys,
            ["boards", "cpu", "expect", "nets", "parts", "pins", "schema"]
        );
        let b = &j.get("boards").unwrap().as_arr().unwrap()[0];
        let bkeys: Vec<&str> = b
            .as_obj()
            .unwrap()
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(
            bkeys,
            ["board", "drawn", "ground", "pages", "pcb", "problems", "warnings"]
        );
        assert_eq!(b.get("drawn").unwrap().as_bool(), Some(true));
        // Amendment 3: the layout, drawn, both views served.
        let pcb = b.get("pcb").unwrap();
        let pkeys: Vec<&str> = pcb
            .as_obj()
            .unwrap()
            .iter()
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(
            pkeys,
            [
                "drawn",
                "extra_footprints",
                "file",
                "footprints",
                "h_nm",
                "layers",
                "pads",
                "problems",
                "views",
                "w_nm",
                "warnings",
            ]
        );
        assert_eq!(pcb.get("drawn").unwrap().as_bool(), Some(true));
        assert_eq!(
            pcb.get("file").unwrap().as_str(),
            Some("kicad/main/dial-me-spinner-main.kicad_pcb")
        );
        assert_eq!(pcb.get("footprints").unwrap().as_int(), Some(209));
        assert_eq!(pcb.get("pads").unwrap().as_int(), Some(699));
        assert_eq!(
            pcb.get("extra_footprints").unwrap().as_arr().unwrap().len(),
            8
        );
        assert!(pcb.get("problems").unwrap().as_arr().unwrap().is_empty());
        let layers = pcb.get("layers").unwrap().as_arr().unwrap();
        assert_eq!(layers.first().and_then(Json::as_str), Some("F.Cu"));
        assert_eq!(layers.last().and_then(Json::as_str), Some("B.Cu"));
        assert!(pcb.get("w_nm").unwrap().as_int().unwrap() > 0);
        let views = pcb.get("views").unwrap().as_arr().unwrap();
        let sides: Vec<(&str, &str)> = views
            .iter()
            .map(|v| {
                (
                    v.get("side").unwrap().as_str().unwrap(),
                    v.get("svg").unwrap().as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            sides,
            [
                ("top", "pcb/main/top.svg"),
                ("bottom", "pcb/main/bottom.svg")
            ]
        );
        assert_eq!(
            p.layouts.keys().collect::<Vec<_>>(),
            ["main/bottom", "main/top"]
        );
        for (k, svg) in &p.layouts {
            let side = k.rsplit_once('/').unwrap().1;
            assert!(svg.starts_with("<svg ") && svg.contains(&format!("data-side=\"{side}\"")));
        }
        assert_eq!(p.layouts, again.layouts);
        let pages = b.get("pages").unwrap().as_arr().unwrap();
        assert_eq!(pages.len(), 7);
        for (k, pg) in pages.iter().enumerate() {
            let key = k.to_string();
            assert_eq!(pg.get("sheet").unwrap().as_str(), Some(key.as_str()));
            let svg = format!("sheet/main/{key}.svg");
            assert_eq!(pg.get("svg").unwrap().as_str(), Some(svg.as_str()));
            assert!(p.sheets.contains_key(&format!("main/{key}")));
        }
        let cpu = j.get("cpu").unwrap();
        assert_eq!(cpu.get("image").unwrap().as_str(), Some("led_rail.elf"));
        assert!(!p.board_json.contains(&*dir.to_string_lossy()));
        assert!(!p.board_json.contains("/root/") && !p.board_json.contains("/home/"));
        let pins = j.get("pins").unwrap().as_arr().unwrap();
        assert_eq!(pins.len(), 657);
        let ids: Vec<&str> = pins
            .iter()
            .map(|p| p.get("id").unwrap().as_str().unwrap())
            .collect();
        assert!(ids.windows(2).all(|w| w[0] < w[1]));
        let ex = j.get("expect").unwrap().as_arr().unwrap();
        assert!(!ex.is_empty());
        for e in ex {
            for k in [
                "name",
                "kind",
                "nets",
                "ref_nets",
                "kernel_nets",
                "pin_id",
                "min",
                "max",
                "unit",
                "window",
                "msg",
            ] {
                assert!(e.get(k).is_some(), "{k} in {e:?}");
            }
        }
        assert!(p.symbols.describe(0x37b4).is_some());
    }

    /// Amendment 3 (review F8): a board of the project with no
    /// `.kicad_pcb` next to its source has `pcb: null` in `board.json` and
    /// no view, and its layout routes answer 404 (no socket: the routed
    /// request through the server's own `route` and `respond`).
    #[test]
    fn board_without_a_layout() {
        let from =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/dial-me-spinner");
        let dir = std::env::temp_dir().join(format!("bb-inspect-nolayout-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // The project and its board, and nothing of KiCad's: the board is
        // a table and has no layout.
        for f in ["bb.toml", "board.bbm"] {
            std::fs::copy(from.join(f), dir.join(f)).unwrap();
        }
        let scope = crate::elab::InspectScope::default();
        let elf = from.join("firmware/prebuilt/led_rail.elf");
        let i = Inputs {
            project_dir: &dir,
            target: "main:U10",
            scope: &scope,
            asserts: &[],
            assert_nodes: &[],
            binds: &[],
            image: &elf,
            duration: Time::from_ms(1),
            quantum: Time::from_us(10),
        };
        let p = prepare(&i);
        let _ = std::fs::remove_dir_all(&dir);
        let p = p.unwrap();
        assert!(
            p.layouts.is_empty(),
            "{:?}",
            p.layouts.keys().collect::<Vec<_>>()
        );
        let j = Json::parse(&p.board_json).unwrap();
        let boards = j.get("boards").unwrap().as_arr().unwrap();
        assert_eq!(boards.len(), 1);
        let b = &boards[0];
        assert_eq!(b.get("board").unwrap().as_str(), Some("main"));
        assert!(
            matches!(b.get("pcb"), Some(Json::Null)),
            "{:?}",
            b.get("pcb")
        );
        assert!(!p.board_json.contains(&*dir.to_string_lossy()));
        const TOKEN: &str = "0123456789abcdef0123456789abcdef";
        let st = server::State {
            token: TOKEN.to_string(),
            board_json: p.board_json,
            sheets: p.sheets,
            layouts: p.layouts,
            map: p.map,
            symbols: p.symbols,
            pin_names: Vec::new(),
            quantum_ns: 10_000,
            kernel: Arc::new(Mutex::new(KernelView::default())),
            stop: None,
            cpu: None,
            gdb: None,
            stopping: AtomicBool::new(false),
            answered: AtomicU64::new(0),
        };
        for side in ["top", "bottom"] {
            let head = format!(
                "GET /{TOKEN}/pcb/main/{side}.svg HTTP/1.1\r\nHost: 127.0.0.1:8080\r\n\r\n"
            );
            let (r, head_only) = server::route(head.as_bytes(), TOKEN).unwrap();
            assert_eq!(r, server::Route::Pcb("main".into(), side.into()));
            let reply = server::respond(&st, r, head_only);
            assert!(
                reply.starts_with(b"HTTP/1.1 404 "),
                "{side}: {}",
                String::from_utf8_lossy(&reply)
            );
        }
        // The same state serves what it has (the board's JSON).
        let head = format!("GET /{TOKEN}/board.json HTTP/1.1\r\nHost: 127.0.0.1:8080\r\n\r\n");
        let (r, head_only) = server::route(head.as_bytes(), TOKEN).unwrap();
        assert!(server::respond(&st, r, head_only).starts_with(b"HTTP/1.1 200 "));
    }

    /// The server end to end on a loopback port, with no engine: every
    /// route, the token, the host check, a long-poll that returns when
    /// the run ends, and a clean shutdown with the reply count.
    #[test]
    fn server_on_loopback() {
        use std::io::Write;
        let p = Prepared {
            map: crate::inspect::snapshot::tests::small_map(),
            outputs: Vec::new(),
            board_json: "{\"schema\":\"bb-inspect-board/0\"}\n".into(),
            sheets: [("main/1".to_string(), "<svg/>".to_string())]
                .into_iter()
                .collect(),
            layouts: [("main/top".to_string(), "<svg class=\"pcb\"/>".to_string())]
                .into_iter()
                .collect(),
            symbols: crate::image::Symbols::default(),
            save_mb: 0,
            have_asserts: false,
        };
        let ins = p
            .start(
                0,
                Sources {
                    stop: None,
                    cpu: None,
                    pin_names: Vec::new(),
                    quantum_ns: 10_000,
                    gdb: None,
                },
            )
            .unwrap();
        let url = ins.url();
        let rest = url.strip_prefix("http://127.0.0.1:").unwrap();
        let (port, path) = rest.split_once('/').unwrap();
        let token = path.trim_end_matches('/').to_string();
        assert_eq!(token.len(), 32);
        assert!(token.bytes().all(|b| b.is_ascii_hexdigit()));
        let get = |path: &str, host: &str| -> String {
            let mut s = std::net::TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
            write!(s, "GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).unwrap();
            out
        };
        let h = format!("127.0.0.1:{port}");
        assert!(get(&format!("/{token}/"), &h).starts_with("HTTP/1.1 200 "));
        assert!(get(&format!("/{token}/app.js"), &h).contains("Content-Type: text/javascript"));
        assert!(get(&format!("/{token}/board.json"), &h)
            .ends_with("{\"schema\":\"bb-inspect-board/0\"}\n"));
        assert!(get(&format!("/{token}/sheet/main/1.svg"), &h).ends_with("<svg/>"));
        assert!(get(&format!("/{token}/sheet/main/2.svg"), &h).starts_with("HTTP/1.1 404 "));
        // Amendment 3: a layout's view; a side that is not drawn, a side
        // that is not a side, and the route without the token are 404.
        let top = get(&format!("/{token}/pcb/main/top.svg"), &h);
        assert!(top.contains("Content-Type: image/svg+xml; charset=utf-8\r\n"));
        assert!(top.ends_with("<svg class=\"pcb\"/>"));
        assert!(get(&format!("/{token}/pcb/main/bottom.svg"), &h).starts_with("HTTP/1.1 404 "));
        assert!(get(&format!("/{token}/pcb/main/left.svg"), &h).starts_with("HTTP/1.1 404 "));
        assert!(get("/pcb/main/top.svg", &h).starts_with("HTTP/1.1 404 "));
        assert!(get("/board.json", &h).starts_with("HTTP/1.1 404 "));
        assert!(get(&format!("/{token}/"), "evil.example").starts_with("HTTP/1.1 421 "));
        assert!(get(&format!("/{token}/"), "localhost:1").starts_with("HTTP/1.1 200 "));
        let snap = get(&format!("/{token}/snapshot.json"), &h);
        assert!(snap.contains("X-Bb-Version: 0.0.0\r\n"), "{snap}");
        let body = snap.split("\r\n\r\n").nth(1).unwrap();
        let j = Json::parse(body).unwrap();
        assert_eq!(j.get("state").unwrap().as_str(), Some("starting"));
        assert_eq!(j.get("settled").unwrap().as_bool(), Some(false));
        // A long-poll on the current version returns once the run ends.
        let t = std::thread::spawn({
            let path = format!("/{token}/snapshot.json?since=0.0.0&wait_ms=10000");
            let h = h.clone();
            let port = port.to_string();
            move || {
                let mut s = std::net::TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
                write!(s, "GET {path} HTTP/1.1\r\nHost: {h}\r\n\r\n").unwrap();
                let mut out = String::new();
                s.read_to_string(&mut out).unwrap();
                out
            }
        });
        // A connection that sends nothing: its handler waits in its read
        // until shutdown closes the socket after the grace (D10).
        let idle = std::net::TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(100));
        // The server's threads, by name (Linux keeps 15 bytes of it). No
        // other test of this binary starts a server.
        let threads = || -> Vec<String> {
            let mut v: Vec<String> = std::fs::read_dir("/proc/self/task")
                .unwrap()
                .filter_map(|e| std::fs::read_to_string(e.ok()?.path().join("comm")).ok())
                .map(|c| c.trim_end().to_string())
                .filter(|c| c.starts_with("bb-inspect"))
                .collect();
            v.sort();
            v
        };
        let before = threads();
        assert!(
            before.iter().any(|t| t == "bb-inspect-list")
                && before.iter().filter(|t| *t == "bb-inspect-http").count() >= 2,
            "the accept thread and the long-poll's and the idle connection's handlers: {before:?}"
        );
        let t0 = std::time::Instant::now();
        let n = ins.shutdown();
        let took = t0.elapsed();
        // When shutdown returns, every thread of the server has been joined
        // and the port is closed (bb prints its summary after this). A
        // joined thread can still be listed for a moment: the join returns
        // when the kernel clears the thread's tid in its exit, before the
        // exit finishes and the task leaves /proc/self/task (a CI failure
        // on 5ff1755 listed the joined accept thread). So the listing is
        // read until it is empty, for at most 200 ms. That is well under
        // the server's 1 s grace, so a shutdown that returned before
        // stopping its threads still fails here: the idle connection's
        // handler waits out the grace.
        let mut left = threads();
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(200);
        while !left.is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
            left = threads();
        }
        assert_eq!(
            left,
            Vec::<String>::new(),
            "no bb-inspect thread outlives shutdown"
        );
        assert!(std::net::TcpStream::connect(format!("127.0.0.1:{port}")).is_err());
        let polled = t.join().unwrap();
        assert!(took < std::time::Duration::from_secs(2), "{took:?}");
        assert!(polled.contains("\"state\":\"ended\""), "{polled}");
        assert_eq!(n, 14, "every request answered, the long-poll included");
        // The idle connection was closed without a reply.
        let mut rest = Vec::new();
        let mut idle = idle;
        let _ = idle.read_to_end(&mut rest);
        assert!(rest.is_empty(), "{rest:?}");
    }
}
