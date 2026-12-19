//! The cross-check of a drawing against the board's parts (ADR-017 D9).
//!
//! The caller gives the parts (`board.bbm` in `bb`; in this crate's own
//! tests, a netlist): per reference the component's names path and its
//! pin numbers with their nets. The drawing is shown only when all four
//! checks hold; otherwise the board is shown as a table. Labels on a
//! misplaced drawing would mislead, so there is no "drawn with warnings"
//! state for these checks:
//!
//! 1. every non-power symbol's reference is a component, each unit is
//!    drawn once, and every drawn component has at least one unit on the
//!    page whose names path is its sheet;
//! 2. every component is drawn;
//! 3. every drawn pin is a pin of its component, and every pin of a drawn
//!    component is drawn (hidden pins included);
//! 4. a pin whose net has two or more nodes touches another item: a wire
//!    end, a label, a no-connect or a pin of another symbol.
//!
//! Nothing here computes connectivity (ADR-007 D1): check 4 only asks that
//! a connection point meets something, which turns a wrong transform or a
//! stale schematic into a loud problem.

use std::collections::{BTreeMap, BTreeSet};

use crate::geom::{fmt_mm, Pt};
use crate::sheet::{Page, Power, Schematic, Sym};

/// One component as `board.bbm` (or, in `bb-kicad`'s own tests, a
/// netlist) gives it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PartPins {
    /// The names path of its sheet ("/LED ring/").
    pub sheet: String,
    /// Every pin number of the component -> its net (`None`: unconnected).
    pub pins: BTreeMap<String, Option<String>>,
}

/// By reference.
pub type Parts = BTreeMap<String, PartPins>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CrossCheck {
    pub components: usize,
    /// Pins of `Parts` (connected or not).
    pub pins: usize,
    pub pins_drawn: usize,
    /// Checks 1-4 of ADR-017 D9, one line each, in a stable order.
    pub problems: Vec<String>,
}

impl CrossCheck {
    /// No problem: the board is drawn, otherwise shown as a table.
    pub fn drawable(&self) -> bool {
        self.problems.is_empty()
    }
}

/// Whether a symbol stands for a component: not a power symbol and not a
/// `#` reference (KiCad leaves both out of the netlist).
pub(crate) fn is_part(s: &Sym) -> bool {
    s.power == Power::None && !s.reference.starts_with('#')
}

fn page_label(p: &Page) -> String {
    format!("page {} ({})", p.number, p.names)
}

fn pt(p: Pt) -> String {
    format!("({}, {}) mm", fmt_mm(p.x), fmt_mm(p.y))
}

pub fn cross_check(s: &Schematic, parts: &Parts) -> CrossCheck {
    let mut c1 = Vec::new();
    let mut c4 = Vec::new();
    // Reference -> names paths it is drawn on; (reference, unit) -> count;
    // reference -> drawn pin numbers.
    let mut drawn_on: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut units: BTreeMap<(&str, u32), usize> = BTreeMap::new();
    let mut drawn_pins: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    // Net -> number of nodes, from the parts.
    let mut nodes: BTreeMap<&str, usize> = BTreeMap::new();
    for p in parts.values() {
        for n in p.pins.values().flatten() {
            *nodes.entry(n.as_str()).or_default() += 1;
        }
    }
    for page in &s.pages {
        for sym in page.symbols.iter().filter(|s| is_part(s)) {
            let r = sym.reference.as_str();
            if !parts.contains_key(r) {
                c1.push(format!(
                    "check 1: {}: symbol {r} ({}) is not a component of the board",
                    page_label(page),
                    sym.lib_id
                ));
                continue;
            }
            drawn_on.entry(r).or_default().insert(page.names.as_str());
            *units.entry((r, sym.unit)).or_default() += 1;
            let set = drawn_pins.entry(r).or_default();
            for pin in &sym.pins {
                set.insert(pin.number.as_str());
            }
        }
        c4.extend(dangling(page, parts, &nodes));
    }
    for ((r, u), n) in &units {
        if *n > 1 {
            c1.push(format!("check 1: {r} unit {u} is drawn {n} times"));
        }
    }
    let mut c2 = Vec::new();
    let mut c3 = Vec::new();
    let mut pins = 0;
    let mut pins_drawn = 0;
    for (r, part) in parts {
        pins += part.pins.len();
        let Some(on) = drawn_on.get(r.as_str()) else {
            c2.push(format!("check 2: {r} (sheet {}) is not drawn", part.sheet));
            continue;
        };
        if !on.contains(part.sheet.as_str()) {
            let list: Vec<&str> = on.iter().copied().collect();
            c1.push(format!(
                "check 1: {r} belongs to sheet {} but no unit of it is drawn there (drawn on {})",
                part.sheet,
                list.join(", ")
            ));
        }
        let d = &drawn_pins[r.as_str()];
        for n in part.pins.keys() {
            if d.contains(n.as_str()) {
                pins_drawn += 1;
            } else {
                c3.push(format!("check 3: {r} pin {n} is not drawn"));
            }
        }
        for n in d {
            if !part.pins.contains_key(*n) {
                c3.push(format!(
                    "check 3: {r} pin {n} is drawn but is not a pin of the component"
                ));
            }
        }
    }
    let mut problems = c1;
    problems.extend(c2);
    problems.extend(c3);
    problems.extend(c4);
    CrossCheck {
        components: parts.len(),
        pins,
        pins_drawn,
        problems,
    }
}

/// Check 4 on one page: every connected component pin meets another item.
fn dangling(page: &Page, parts: &Parts, nodes: &BTreeMap<&str, usize>) -> Vec<String> {
    // Point -> items there; a pin item remembers its symbol's index, so a
    // pin stacked on another pin of the same symbol does not count.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Item {
        Wire,
        Label,
        NoConnect,
        Pin(usize),
    }
    let mut at: BTreeMap<Pt, Vec<Item>> = BTreeMap::new();
    for (a, b) in &page.wires {
        at.entry(*a).or_default().push(Item::Wire);
        at.entry(*b).or_default().push(Item::Wire);
    }
    for l in &page.labels {
        at.entry(l.at).or_default().push(Item::Label);
    }
    for n in &page.no_connects {
        at.entry(*n).or_default().push(Item::NoConnect);
    }
    for (i, sym) in page.symbols.iter().enumerate() {
        for p in &sym.pins {
            at.entry(p.at).or_default().push(Item::Pin(i));
        }
    }
    let mut out = Vec::new();
    for (i, sym) in page.symbols.iter().enumerate() {
        if !is_part(sym) {
            continue;
        }
        let Some(part) = parts.get(&sym.reference) else {
            continue;
        };
        for p in &sym.pins {
            let Some(Some(net)) = part.pins.get(&p.number) else {
                continue;
            };
            let n = nodes.get(net.as_str()).copied().unwrap_or(0);
            if n < 2 {
                continue;
            }
            let touches = at
                .get(&p.at)
                .is_some_and(|v| v.iter().any(|it| *it != Item::Pin(i)));
            if !touches {
                out.push(format!(
                    "check 4: {}: {} pin {} (net {net}, {n} nodes) at {} touches nothing",
                    page_label(page),
                    sym.reference,
                    p.number,
                    pt(p.at)
                ));
            }
        }
    }
    out
}
