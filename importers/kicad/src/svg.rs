//! One deterministic SVG per schematic page (ADR-017 D9).
//!
//! Every number is an integer `Iu` written as an exact decimal millimetre
//! ([`crate::geom::fmt_mm`]); attribute order is fixed; text is
//! XML-escaped; there are no dates, paths, tool strings or generator
//! comments, so the same files give the same bytes. Styling is by class
//! and presentation attribute only, never a `style` attribute or element
//! (the inspector page's CSP forbids inline style; its stylesheet styles
//! the classes, and a presentation attribute yields to it).
//!
//! Each pin of the caller's parts has exactly one `<g class="pin">` on the
//! page that draws it, with a stable id ([`pin_id`]) and its board net in
//! `data-net`. A visible pin also gets an empty value slot, `<text
//! class="pv">`, which the page fills; the SVG itself never changes with a
//! run. Labels and power symbols carry no net attribute.
//!
//! Text is drawn in a generic sans-serif face at the file's text height;
//! widths are approximate (KiCad's stroke font is not reproduced).

use std::collections::BTreeSet;
use std::fmt::Write as _;

use crate::check::is_part;
use crate::geom::{fmt_mm, Iu, Pt};
use crate::sheet::{
    Dash, Field, Fill, HAlign, Label, LabelKind, Note, Page, Pin, Power, Shape, SheetBox, Sym,
    VAlign,
};

/// What to put on the drawing: the board's parts with their pins' board
/// nets (from `board.bbm`).
pub struct Annot<'a> {
    pub board: &'a str,
    pub parts: &'a crate::check::Parts,
}

pub struct SvgOpts {
    /// Write the empty value slots (`<text class="pv">`).
    pub value_slots: bool,
}

/// The value slot's text height (ADR-017 D9): 1.0 mm.
const SLOT_SIZE: Iu = 10_000;

/// The gap between a pin line and the near edge of its number, its outer
/// name or its value slot: KiCad's pin text offset and margin, 4 + 4 mil.
const PIN_TEXT_GAP: Iu = 2_032;
/// KiCad's default line and wire width, 6 mil.
const LINE: Iu = 1_524;
/// KiCad's no-connect cross, 48 mil across.
const NO_CONNECT_HALF: Iu = 6_096;

// KiCad's default schematic colours, as presentation attributes.
const C_BODY: &str = "#840000";
const C_BODY_FILL: &str = "#ffffc2";
const C_WIRE: &str = "#008400";
const C_FIELD: &str = "#006464";
const C_PIN_NAME: &str = "#006464";
const C_PIN_NUM: &str = "#a90000";
const C_NOTE: &str = "#000084";
const C_LABEL: &str = "#000000";
const C_NO_CONNECT: &str = "#0000c8";
const C_SHEET: &str = "#840084";

/// The pin element's id: `p-<board>-<ref>-<pin>`, each component escaped
/// (`[A-Za-z0-9.]` kept, every other byte as `_XX`, D9).
pub fn pin_id(board: &str, reference: &str, pin: &str) -> String {
    let mut s = String::from("p");
    for c in [board, reference, pin] {
        s.push('-');
        for b in c.bytes() {
            if b.is_ascii_alphanumeric() || b == b'.' {
                s.push(b as char);
            } else {
                let _ = write!(s, "_{b:02X}");
            }
        }
    }
    s
}

/// One page as a complete SVG document (deterministic bytes).
pub fn render_page(page: &crate::sheet::Page, annot: &Annot<'_>, opts: &SvgOpts) -> String {
    let mut w = W {
        s: String::with_capacity(64 * 1024),
    };
    let (pw, ph) = page.paper;
    w.raw(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {pw} {ph}\" width=\"{pw}mm\" \
         height=\"{ph}mm\" class=\"sheet\" data-board=\"{}\" data-page=\"{}\" data-names=\"{}\" \
         data-file=\"{}\" font-family=\"sans-serif\" stroke-linecap=\"round\" \
         stroke-linejoin=\"round\">\n",
        esc(annot.board),
        esc(&page.number),
        esc(&page.names),
        esc(&page.file),
        pw = fmt_mm(pw),
        ph = fmt_mm(ph),
    ));
    frame(&mut w, page);
    graphics(&mut w, page);
    notes(&mut w, &page.notes);
    wires(&mut w, page);
    no_connects(&mut w, &page.no_connects);
    labels(&mut w, &page.labels);
    symbols(&mut w, page, annot, opts);
    sheets(&mut w, &page.sheets);
    w.raw("</svg>\n");
    w.s
}

// ---------------------------------------------------------------------------
// Writing.

struct W {
    s: String,
}

impl W {
    fn raw(&mut self, t: &str) {
        self.s.push_str(t);
    }
}

/// XML-escaped text: `&`, `<`, `>`, `"` and `'`; a control character
/// that XML 1.0 forbids becomes U+FFFD.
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

fn mm(v: Iu) -> String {
    fmt_mm(v)
}

fn mid(a: Pt, b: Pt) -> Pt {
    Pt::new((a.x + b.x).div_euclid(2), (a.y + b.y).div_euclid(2))
}

/// Text placement: SVG `text-anchor` and `dominant-baseline` values.
#[derive(Clone, Copy)]
enum Anchor {
    Start,
    Middle,
    End,
}

impl Anchor {
    fn svg(self) -> &'static str {
        match self {
            Anchor::Start => "start",
            Anchor::Middle => "middle",
            Anchor::End => "end",
        }
    }
}

#[derive(Clone, Copy)]
enum Base {
    /// The text's top at the anchor (it hangs below).
    Top,
    Center,
    /// The text's bottom at the anchor (it sits above).
    Bottom,
}

impl Base {
    fn svg(self) -> &'static str {
        match self {
            Base::Top => "hanging",
            Base::Center => "central",
            Base::Bottom => "text-after-edge",
        }
    }
}

/// One text element's attributes. `vertical` draws it reading upwards
/// (KiCad's 90 degrees, SVG `rotate(-90)` about the anchor).
struct Txt<'a> {
    class: &'a str,
    at: Pt,
    size: Iu,
    anchor: Anchor,
    base: Base,
    vertical: bool,
    fill: Option<&'a str>,
    extra: &'a str,
}

impl W {
    fn text_open(&mut self, t: &Txt<'_>) {
        let _ = write!(
            self.s,
            "<text class=\"{}\" x=\"{}\" y=\"{}\" font-size=\"{}\" text-anchor=\"{}\" \
             dominant-baseline=\"{}\"",
            t.class,
            mm(t.at.x),
            mm(t.at.y),
            mm(t.size),
            t.anchor.svg(),
            t.base.svg()
        );
        if t.vertical {
            let _ = write!(
                self.s,
                " transform=\"rotate(-90 {} {})\"",
                mm(t.at.x),
                mm(t.at.y)
            );
        }
        if let Some(f) = t.fill {
            let _ = write!(self.s, " fill=\"{f}\"");
        }
        self.s.push_str(t.extra);
        self.s.push('>');
    }

    /// A text element with KiCad's markup (`~{overbar}`, `_{sub}`,
    /// `^{super}`) as tspans.
    fn text(&mut self, t: &Txt<'_>, content: &str) {
        self.text_open(t);
        markup(&mut self.s, content);
        self.s.push_str("</text>\n");
    }
}

/// KiCad's text markup as SVG: `~{..}` overline, `_{..}` and `^{..}`
/// shifted; anything else literal. Unbalanced markup is written as is.
fn markup(out: &mut String, t: &str) {
    let b = t.as_bytes();
    let mut i = 0;
    let mut plain = String::new();
    while i < b.len() {
        let kind = match (b[i], b.get(i + 1)) {
            (b'~', Some(b'{')) => Some(" text-decoration=\"overline\""),
            (b'_', Some(b'{')) => Some(" baseline-shift=\"sub\""),
            (b'^', Some(b'{')) => Some(" baseline-shift=\"super\""),
            _ => None,
        };
        if let Some(attr) = kind {
            if let Some(close) = t[i + 2..].find('}') {
                out.push_str(&esc(&plain));
                plain.clear();
                let inner = &t[i + 2..i + 2 + close];
                let _ = write!(out, "<tspan{attr}>{}</tspan>", esc(inner));
                i += 2 + close + 1;
                continue;
            }
        }
        let ch = t[i..].chars().next().expect("in range");
        plain.push(ch);
        i += ch.len_utf8();
    }
    out.push_str(&esc(&plain));
}

/// The visible length of a text with its markup removed, in characters.
fn shown_len(t: &str) -> i64 {
    let mut n = 0i64;
    let b = t.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if matches!(b[i], b'~' | b'_' | b'^') && b.get(i + 1) == Some(&b'{') {
            if let Some(close) = t[i + 2..].find('}') {
                n += t[i + 2..i + 2 + close].chars().count() as i64;
                i += 2 + close + 1;
                continue;
            }
        }
        let ch = t[i..].chars().next().expect("in range");
        n += 1;
        i += ch.len_utf8();
    }
    n
}

fn fill_attr(f: Fill) -> &'static str {
    match f {
        Fill::None => "none",
        Fill::Outline => C_BODY,
        Fill::Background => C_BODY_FILL,
    }
}

fn dash_attr(d: Dash) -> &'static str {
    match d {
        Dash::Solid => "",
        Dash::Dash => " stroke-dasharray=\"1 0.5\"",
        Dash::Dot => " stroke-dasharray=\"0.2 0.5\"",
        Dash::DashDot => " stroke-dasharray=\"1 0.5 0.2 0.5\"",
        Dash::DashDotDot => " stroke-dasharray=\"1 0.5 0.2 0.5 0.2 0.5\"",
    }
}

/// An arc through three points: an SVG path with an integer centre and a
/// radius rounded to `Iu` from an IEEE square root (correctly rounded, so
/// the same on every platform). Collinear points give a straight line.
fn arc_path(a: Pt, m: Pt, b: Pt) -> String {
    let (ax, ay) = (i128::from(a.x), i128::from(a.y));
    let (mx, my) = (i128::from(m.x), i128::from(m.y));
    let (bx, by) = (i128::from(b.x), i128::from(b.y));
    let d = 2 * (ax * (my - by) + mx * (by - ay) + bx * (ay - my));
    if d == 0 {
        return format!("M{} {}L{} {}", mm(a.x), mm(a.y), mm(b.x), mm(b.y));
    }
    let sa = ax * ax + ay * ay;
    let sm = mx * mx + my * my;
    let sb = bx * bx + by * by;
    let ux = sa * (my - by) + sm * (by - ay) + sb * (ay - my);
    let uy = sa * (bx - mx) + sm * (ax - bx) + sb * (mx - ax);
    let cx = div_round(ux, d);
    let cy = div_round(uy, d);
    let r2 = (ax - cx) * (ax - cx) + (ay - cy) * (ay - cy);
    let r = (r2 as f64).sqrt().round() as i64;
    // Y points down: A, M, B turning clockwise on screen is SVG's positive
    // sweep. The arc is the large one when the exact centre lies on M's
    // side of the chord.
    let cross = (mx - ax) * (by - ay) - (my - ay) * (bx - ax);
    let sweep = u8::from(cross > 0);
    let side_c = ((bx - ax) * (uy - ay * d) - (by - ay) * (ux - ax * d)).signum() * d.signum();
    let side_m = ((bx - ax) * (my - ay) - (by - ay) * (mx - ax)).signum();
    let large = u8::from(side_c * side_m > 0);
    format!(
        "M{} {}A{} {} 0 {large} {sweep} {} {}",
        mm(a.x),
        mm(a.y),
        mm(r),
        mm(r),
        mm(b.x),
        mm(b.y)
    )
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

fn shape(w: &mut W, s: &Shape, fill_text: &str) {
    match s {
        Shape::Polyline { pts, fill } => {
            let p: Vec<String> = pts
                .iter()
                .map(|p| format!("{},{}", mm(p.x), mm(p.y)))
                .collect();
            let _ = writeln!(
                w.s,
                "<polyline points=\"{}\" fill=\"{}\"/>",
                p.join(" "),
                fill_attr(*fill)
            );
        }
        Shape::Rect { a, b, fill } => {
            let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
            let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
            let _ = writeln!(
                w.s,
                "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\"/>",
                mm(x0),
                mm(y0),
                mm(x1 - x0),
                mm(y1 - y0),
                fill_attr(*fill)
            );
        }
        Shape::Circle { c, r, fill } => {
            let _ = writeln!(
                w.s,
                "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{}\"/>",
                mm(c.x),
                mm(c.y),
                mm(*r),
                fill_attr(*fill)
            );
        }
        Shape::Arc { start, mid, end } => {
            let _ = writeln!(
                w.s,
                "<path d=\"{}\" fill=\"none\"/>",
                arc_path(*start, *mid, *end)
            );
        }
        Shape::Text { at, text, size } => w.text(
            &Txt {
                class: "stext",
                at: *at,
                size: *size,
                anchor: Anchor::Middle,
                base: Base::Center,
                vertical: false,
                fill: Some(fill_text),
                extra: " stroke=\"none\"",
            },
            text,
        ),
    }
}

// ---------------------------------------------------------------------------
// The page's layers, in drawing order.

fn frame(w: &mut W, page: &Page) {
    let (pw, ph) = page.paper;
    let _ = writeln!(
        w.s,
        "<rect class=\"paper\" x=\"0\" y=\"0\" width=\"{}\" height=\"{}\" fill=\"#ffffff\" \
         stroke=\"none\"/>",
        mm(pw),
        mm(ph)
    );
    // KiCad's default drawing sheet border, 10 mm in from the paper edge.
    let m = 10 * crate::geom::IU_PER_MM;
    if pw > 2 * m && ph > 2 * m {
        let _ = writeln!(
            w.s,
            "<rect class=\"frame\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"none\" \
             stroke=\"{C_BODY}\" stroke-width=\"{}\"/>",
            mm(m),
            mm(m),
            mm(pw - 2 * m),
            mm(ph - 2 * m),
            mm(LINE)
        );
    }
}

fn graphics(w: &mut W, page: &Page) {
    if page.graphics.is_empty() {
        return;
    }
    let _ = writeln!(
        w.s,
        "<g class=\"graphics\" fill=\"none\" stroke=\"{C_NOTE}\" stroke-width=\"{}\">",
        mm(LINE)
    );
    for g in &page.graphics {
        let d = dash_attr(g.dash);
        if d.is_empty() {
            shape(w, &g.shape, C_NOTE);
        } else {
            let _ = writeln!(w.s, "<g{d}>");
            shape(w, &g.shape, C_NOTE);
            w.raw("</g>\n");
        }
    }
    w.raw("</g>\n");
}

/// KiCad's line pitch: the font's 1.68 times the stroke font's legacy
/// factor 0.9583 (`STROKE_FONT::GetInterline`), truncated like KiCad's int.
fn interline(size: Iu) -> Iu {
    (i128::from(size) * 1_609_944 / 1_000_000) as Iu
}

fn notes(w: &mut W, notes: &[Note]) {
    if notes.is_empty() {
        return;
    }
    let _ = writeln!(w.s, "<g class=\"notes\" fill=\"{C_NOTE}\" stroke=\"none\">");
    for n in notes {
        let vertical = n.angle % 180 == 90;
        let pitch = interline(n.size);
        let count = n.lines.len() as Iu;
        let (base, first) = if n.valign_top {
            (Base::Top, 0)
        } else {
            (Base::Center, -((count - 1) * pitch).div_euclid(2))
        };
        let mut extra = String::new();
        if n.bold {
            extra.push_str(" font-weight=\"bold\"");
        }
        if n.italic {
            extra.push_str(" font-style=\"italic\"");
        }
        w.text_open(&Txt {
            class: "note",
            at: n.at,
            size: n.size,
            anchor: match n.align {
                HAlign::Left => Anchor::Start,
                HAlign::Center => Anchor::Middle,
                HAlign::Right => Anchor::End,
            },
            base,
            vertical,
            fill: None,
            extra: &extra,
        });
        for (k, line) in n.lines.iter().enumerate() {
            // Lines run down the text's own frame: +y, or -x when vertical.
            let off = first + k as Iu * pitch;
            let p = if vertical {
                Pt::new(n.at.x + off, n.at.y)
            } else {
                Pt::new(n.at.x, n.at.y + off)
            };
            let _ = write!(w.s, "<tspan x=\"{}\" y=\"{}\">", mm(p.x), mm(p.y));
            markup(&mut w.s, line);
            w.raw("</tspan>");
        }
        w.raw("</text>\n");
    }
    w.raw("</g>\n");
}

fn wires(w: &mut W, page: &Page) {
    if page.wires.is_empty() {
        return;
    }
    let _ = writeln!(
        w.s,
        "<g class=\"wires\" stroke=\"{C_WIRE}\" stroke-width=\"{}\">",
        mm(LINE)
    );
    for (a, b) in &page.wires {
        let _ = writeln!(
            w.s,
            "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\"/>",
            mm(a.x),
            mm(a.y),
            mm(b.x),
            mm(b.y)
        );
    }
    w.raw("</g>\n");
}

fn no_connects(w: &mut W, ncs: &[Pt]) {
    if ncs.is_empty() {
        return;
    }
    let _ = writeln!(
        w.s,
        "<g class=\"noconnects\" stroke=\"{C_NO_CONNECT}\" stroke-width=\"{}\">",
        mm(LINE)
    );
    let h = NO_CONNECT_HALF;
    for p in ncs {
        let _ = writeln!(
            w.s,
            "<path d=\"M{} {}L{} {}M{} {}L{} {}\"/>",
            mm(p.x - h),
            mm(p.y - h),
            mm(p.x + h),
            mm(p.y + h),
            mm(p.x - h),
            mm(p.y + h),
            mm(p.x + h),
            mm(p.y - h)
        );
    }
    w.raw("</g>\n");
}

/// KiCad's label spin styles: the side of the anchor the text is on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Spin {
    Right,
    Up,
    Left,
    Bottom,
}

fn spin(angle: i32) -> Spin {
    match angle {
        90 => Spin::Up,
        180 => Spin::Left,
        270 => Spin::Bottom,
        _ => Spin::Right,
    }
}

/// KiCad's `RotatePoint` for the label outline (Y down).
fn rot_spin(p: Pt, s: Spin) -> Pt {
    match s {
        Spin::Left => p,
        Spin::Up => Pt::new(-p.y, p.x),
        Spin::Right => Pt::new(-p.x, -p.y),
        Spin::Bottom => Pt::new(p.y, -p.x),
    }
}

fn labels(w: &mut W, labels: &[Label]) {
    if labels.is_empty() {
        return;
    }
    w.raw("<g class=\"labels\">\n");
    for l in labels {
        match l.kind {
            LabelKind::Local => local_label(w, l),
            LabelKind::Global => global_label(w, l),
        }
    }
    w.raw("</g>\n");
}

/// A local label: the text over its wire (`SCH_LABEL_BASE::
/// GetSchematicTextOffset`: KiCad's text offset ratio 0.15 and the pen).
fn local_label(w: &mut W, l: &Label) {
    let dist = l.size * 15 / 100 + l.size / 8;
    let s = spin(l.angle);
    let (at, anchor, vertical) = match s {
        Spin::Right => (Pt::new(l.at.x, l.at.y - dist), Anchor::Start, false),
        Spin::Left => (Pt::new(l.at.x, l.at.y - dist), Anchor::End, false),
        Spin::Up => (Pt::new(l.at.x - dist, l.at.y), Anchor::Start, true),
        Spin::Bottom => (Pt::new(l.at.x - dist, l.at.y), Anchor::End, true),
    };
    w.raw("<g class=\"label local\">");
    w.text(
        &Txt {
            class: "ltext",
            at,
            size: l.size,
            anchor,
            base: Base::Bottom,
            vertical,
            fill: Some(C_LABEL),
            extra: "",
        },
        &l.text,
    );
    w.raw("</g>\n");
}

/// A global label: KiCad's flag outline (`SCH_GLOBALLABEL::
/// CreateGraphicShape`) around a text of estimated width, which the text
/// is fitted to (`textLength`).
fn global_label(w: &mut W, l: &Label) {
    let size = l.size;
    let margin = size * 375 / 1000;
    let half = size / 2 + margin;
    let pen = size / 8;
    let tw = (shown_len(&l.text) * size * 6 / 10).max(size / 2);
    let x = tw + 2 * margin + pen + 3;
    let y = half + pen + 3;
    let mut pts = [
        Pt::new(0, 0),
        Pt::new(0, -y),
        Pt::new(-x, -y),
        Pt::new(-x, 0),
        Pt::new(-x, y),
        Pt::new(0, y),
    ];
    let shape = l.shape.as_deref().unwrap_or("passive");
    let mut x_off = 0;
    let mut horiz = margin;
    match shape {
        "input" => {
            x_off = -half;
            pts[0].x += half;
            horiz += size * 3 / 4;
        }
        "output" => pts[3].x -= half,
        "bidirectional" | "tri_state" => {
            x_off = -half;
            pts[0].x += half;
            pts[3].x -= half;
            horiz += size * 3 / 4;
        }
        _ => {}
    }
    let s = spin(l.angle);
    let poly: Vec<String> = pts
        .iter()
        .map(|p| {
            let q = l.at + rot_spin(Pt::new(p.x + x_off, p.y), s);
            format!("{},{}", mm(q.x), mm(q.y))
        })
        .collect();
    let vert = size * 715 / 10_000;
    let (off, anchor, vertical) = match s {
        Spin::Left => (Pt::new(-horiz, vert), Anchor::End, false),
        Spin::Up => (Pt::new(vert, -horiz), Anchor::Start, true),
        Spin::Right => (Pt::new(horiz, vert), Anchor::Start, false),
        Spin::Bottom => (Pt::new(vert, horiz), Anchor::End, true),
    };
    let _ = write!(
        w.s,
        "<g class=\"label global\"><polygon points=\"{}\" fill=\"none\" stroke=\"{C_BODY}\" \
         stroke-width=\"{}\"/>",
        poly.join(" "),
        mm(LINE)
    );
    let extra = format!(
        " textLength=\"{}\" lengthAdjust=\"spacingAndGlyphs\"",
        mm(tw)
    );
    w.text(
        &Txt {
            class: "gtext",
            at: l.at + off,
            size,
            anchor,
            base: Base::Center,
            vertical,
            fill: Some(C_LABEL),
            extra: &extra,
        },
        &l.text,
    );
    w.raw("</g>\n");
}

fn symbols(w: &mut W, page: &Page, annot: &Annot<'_>, opts: &SvgOpts) {
    if page.symbols.is_empty() {
        return;
    }
    w.raw("<g class=\"symbols\">\n");
    // A pin drawn by two units of one part (a common pin of unit 0) gets
    // its element once, from the first unit in file order.
    let mut done: BTreeSet<(String, String)> = BTreeSet::new();
    for sym in &page.symbols {
        symbol(w, sym, annot, opts, &mut done);
    }
    w.raw("</g>\n");
}

/// KiCad's unit suffix for a multi-unit reference: A, B, ..., Z, AA, ...
fn unit_suffix(unit: u32) -> String {
    let mut n = unit;
    let mut s = Vec::new();
    while n > 0 {
        let r = (n - 1) % 26;
        s.push(b'A' + r as u8);
        n = (n - 1) / 26;
    }
    s.reverse();
    String::from_utf8(s).expect("ascii")
}

fn symbol(
    w: &mut W,
    sym: &Sym,
    annot: &Annot<'_>,
    opts: &SvgOpts,
    done: &mut BTreeSet<(String, String)>,
) {
    let part = is_part(sym)
        .then(|| annot.parts.get(&sym.reference))
        .flatten();
    if sym.power != Power::None {
        w.raw("<g class=\"power\">\n");
    } else {
        let _ = writeln!(
            w.s,
            "<g class=\"sym\" data-ref=\"{}\" data-unit=\"{}\">",
            esc(&sym.reference),
            sym.unit
        );
    }
    if !sym.shapes.is_empty() {
        let _ = writeln!(
            w.s,
            "<g class=\"body\" fill=\"none\" stroke=\"{C_BODY}\" stroke-width=\"{}\">",
            mm(LINE)
        );
        for s in &sym.shapes {
            shape(w, s, C_BODY);
        }
        w.raw("</g>\n");
    }
    for p in &sym.pins {
        let net = part.and_then(|pp| pp.pins.get(&p.number));
        match net {
            Some(net) => {
                let key = (sym.reference.clone(), p.number.clone());
                let first = done.insert(key);
                pin(w, sym, p, Some((annot.board, net.as_deref(), first)), opts);
            }
            None => pin(w, sym, p, None, opts),
        }
    }
    for f in &sym.fields {
        if f.hidden || !(f.name == "Reference" || f.name == "Value") {
            continue;
        }
        field(w, sym, f);
    }
    w.raw("</g>\n");
}

fn field(w: &mut W, sym: &Sym, f: &Field) {
    let mut text = f.text.clone();
    if f.name == "Reference" && sym.unit_count > 1 {
        text.push_str(&unit_suffix(sym.unit));
    }
    if text.is_empty() {
        return;
    }
    let class = if f.name == "Reference" {
        "field ref"
    } else {
        "field value"
    };
    w.text(
        &Txt {
            class,
            at: f.at,
            size: f.size,
            anchor: match f.align {
                HAlign::Left => Anchor::Start,
                HAlign::Center => Anchor::Middle,
                HAlign::Right => Anchor::End,
            },
            base: match f.valign {
                VAlign::Top => Base::Top,
                VAlign::Center => Base::Center,
                VAlign::Bottom => Base::Bottom,
            },
            vertical: f.vertical,
            fill: Some(C_FIELD),
            extra: "",
        },
        &text,
    );
}

/// Where a pin's number goes (KiCad 10's `PIN_LAYOUT_CACHE`): over a
/// horizontal pin and left of a vertical one, or the other side when the
/// name is drawn outside the body. The value slot takes the side opposite
/// the number.
fn number_side(p: &Pin) -> i64 {
    let name_outside = p.name_offset == 0 && p.show_name && !p.name.is_empty();
    if name_outside {
        1
    } else {
        -1
    }
}

/// One pin. `addr` is `Some((board, net, first))` for a pin of the parts:
/// the first gets the addressable element, a repeat a `pin-dup` one.
fn pin(w: &mut W, sym: &Sym, p: &Pin, addr: Option<(&str, Option<&str>, bool)>, opts: &SvgOpts) {
    let horizontal = p.dir.y == 0;
    match addr {
        Some((board, net, first)) => {
            if first {
                let _ = write!(
                    w.s,
                    "<g class=\"pin\" id=\"{}\"",
                    pin_id(board, &sym.reference, &p.number)
                );
            } else {
                w.raw("<g class=\"pin-dup\"");
            }
            let _ = write!(
                w.s,
                " data-board=\"{}\" data-ref=\"{}\" data-pin=\"{}\" data-name=\"{}\" \
                 data-net=\"{}\"",
                esc(board),
                esc(&sym.reference),
                esc(&p.number),
                esc(&p.name),
                esc(net.unwrap_or(""))
            );
            if p.hidden {
                w.raw(" data-hidden=\"1\"/>\n");
                return;
            }
            w.raw(">\n");
        }
        None => {
            if p.hidden {
                return;
            }
            w.raw(if sym.power == Power::None {
                "<g class=\"pin-x\">\n"
            } else {
                "<g class=\"ppin\">\n"
            });
        }
    }
    if p.at != p.root {
        let _ = writeln!(
            w.s,
            "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{C_BODY}\" \
             stroke-width=\"{}\"/>",
            mm(p.at.x),
            mm(p.at.y),
            mm(p.root.x),
            mm(p.root.y),
            mm(LINE)
        );
    }
    let m = mid(p.at, p.root);
    // Offsets across the pin: +1 is below a horizontal pin, right of a
    // vertical one.
    let across = |side: i64, gap: Iu| -> Pt {
        if horizontal {
            Pt::new(m.x, m.y + side * gap)
        } else {
            Pt::new(m.x + side * gap, m.y)
        }
    };
    let base_for = |side: i64| if side > 0 { Base::Top } else { Base::Bottom };
    let nside = number_side(p);
    let is_power = sym.power != Power::None;
    if p.show_name && !p.name.is_empty() && !is_power {
        if p.name_offset > 0 {
            // Inside the body, from the body end along the pin.
            let at = Pt::new(
                p.root.x + p.dir.x * p.name_offset,
                p.root.y + p.dir.y * p.name_offset,
            );
            let outward = if horizontal { p.dir.x > 0 } else { p.dir.y < 0 };
            w.text(
                &Txt {
                    class: "pname",
                    at,
                    size: p.name_size,
                    anchor: if outward { Anchor::Start } else { Anchor::End },
                    base: Base::Center,
                    vertical: !horizontal,
                    fill: Some(C_PIN_NAME),
                    extra: "",
                },
                &p.name,
            );
        } else {
            w.text(
                &Txt {
                    class: "pname",
                    at: across(-nside, PIN_TEXT_GAP),
                    size: p.name_size,
                    anchor: Anchor::Middle,
                    base: base_for(-nside),
                    vertical: !horizontal,
                    fill: Some(C_PIN_NAME),
                    extra: "",
                },
                &p.name,
            );
        }
    }
    if p.show_number && !p.number.is_empty() && !is_power {
        w.text(
            &Txt {
                class: "pnum",
                at: across(nside, PIN_TEXT_GAP),
                size: p.number_size,
                anchor: Anchor::Middle,
                base: base_for(nside),
                vertical: !horizontal,
                fill: Some(C_PIN_NUM),
                extra: "",
            },
            &p.number,
        );
    }
    if opts.value_slots && matches!(addr, Some((_, _, true))) {
        let side = -nside;
        w.text_open(&Txt {
            class: "pv",
            at: across(side, PIN_TEXT_GAP),
            size: SLOT_SIZE,
            anchor: Anchor::Middle,
            base: base_for(side),
            vertical: !horizontal,
            fill: None,
            extra: "",
        });
        w.raw("</text>\n");
    }
    w.raw("</g>\n");
}

fn sheets(w: &mut W, sheets: &[SheetBox]) {
    if sheets.is_empty() {
        return;
    }
    w.raw("<g class=\"sheets\">\n");
    for b in sheets {
        let _ = writeln!(
            w.s,
            "<a class=\"sheetlink\" href=\"#page-{}\" data-page=\"{}\">",
            esc(&b.page),
            esc(&b.page)
        );
        let _ = writeln!(
            w.s,
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"#ffffff\" \
             fill-opacity=\"0\" stroke=\"{C_SHEET}\" stroke-width=\"{}\"/>",
            mm(b.at.x),
            mm(b.at.y),
            mm(b.size.x),
            mm(b.size.y),
            mm(LINE)
        );
        w.text(
            &Txt {
                class: "sheetname",
                at: Pt::new(b.at.x, b.at.y - PIN_TEXT_GAP),
                size: 25_400,
                anchor: Anchor::Start,
                base: Base::Bottom,
                vertical: false,
                fill: Some(C_FIELD),
                extra: " font-weight=\"bold\"",
            },
            &b.name,
        );
        w.text(
            &Txt {
                class: "sheetfile",
                at: Pt::new(b.at.x, b.at.y + b.size.y + PIN_TEXT_GAP),
                size: 12_700,
                anchor: Anchor::Start,
                base: Base::Top,
                vertical: false,
                fill: Some(C_FIELD),
                extra: "",
            },
            &format!("File: {}", b.file),
        );
        w.raw("</a>\n");
    }
    w.raw("</g>\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_escaped_and_never_collide() {
        assert_eq!(pin_id("main", "U40", "8"), "p-main-U40-8");
        assert_eq!(pin_id("main", "U10", "P0.06"), "p-main-U10-P0.06");
        // The pair that collided under the first draft's rule.
        let a = pin_id("a-b", "c", "1");
        let b = pin_id("a", "b-c", "1");
        assert_eq!(a, "p-a_2Db-c-1");
        assert_eq!(b, "p-a-b_2Dc-1");
        assert_ne!(a, b);
        assert_eq!(pin_id("m", "R_1", "~"), "p-m-R_5F1-_7E");
        assert_eq!(pin_id("m", "Ω", "1"), "p-m-_CE_A9-1");
        // Inside a component only [A-Za-z0-9._] appear, and `_` only as an
        // escape, so `-` separates exactly three components.
        assert_eq!(pin_id("x-y", "z", "w").matches('-').count(), 3);
    }

    #[test]
    fn text_is_escaped_and_markup_kept() {
        assert_eq!(esc("a<b>&\"c'"), "a&lt;b&gt;&amp;&quot;c&#39;");
        assert_eq!(esc("x\u{1}y"), "x\u{fffd}y");
        let mut s = String::new();
        markup(&mut s, "~{CS}");
        assert_eq!(s, "<tspan text-decoration=\"overline\">CS</tspan>");
        let mut s = String::new();
        markup(&mut s, "~{HOLD}/~{RESET}/IO_{3}");
        assert_eq!(
            s,
            "<tspan text-decoration=\"overline\">HOLD</tspan>/<tspan \
             text-decoration=\"overline\">RESET</tspan>/IO<tspan baseline-shift=\"sub\">3</tspan>"
        );
        let mut s = String::new();
        markup(&mut s, "a~{b & <c>");
        assert_eq!(s, "a~{b &amp; &lt;c&gt;");
        assert_eq!(shown_len("~{HOLD}/IO_{3}"), 8);
        assert_eq!(shown_len("VSYS"), 4);
    }

    #[test]
    fn arcs() {
        // A quarter circle of radius 1 mm about the origin, both ways.
        let a = Pt::new(10_000, 0);
        let m = Pt::new(7_071, 7_071);
        let b = Pt::new(0, 10_000);
        assert_eq!(arc_path(a, m, b), "M1 0A1 1 0 0 1 0 1");
        assert_eq!(arc_path(b, m, a), "M0 1A1 1 0 0 0 1 0");
        // Three quarters: the mid point on the far side.
        let far = Pt::new(-7_071, -7_071);
        assert_eq!(arc_path(a, far, b), "M1 0A1 1 0 1 0 0 1");
        // Collinear points draw a line.
        assert_eq!(
            arc_path(Pt::new(0, 0), Pt::new(1, 1), Pt::new(2, 2)),
            "M0 0L0.0002 0.0002"
        );
        assert_eq!(div_round(5, 2), 3);
        assert_eq!(div_round(-5, 2), -3);
        assert_eq!(div_round(5, -2), -3);
        assert_eq!(div_round(4, 3), 1);
    }

    /// A pin of the common unit (0) is drawn by both units of a part on
    /// one page: the first unit in file order gets its element, the other
    /// a `pin-dup` without an id or a slot.
    #[test]
    fn a_common_pin_gets_one_element() {
        let unit = |u: u32, x: &str| {
            format!(
                "(symbol (lib_id \"x:Dual\") (at {x} 20 0) (unit {u}) (uuid \"q{u}\")
                   (property \"Reference\" \"Q1\" (at 0 0 0))
                   (instances (project \"p\" (path \"/r\" (reference \"Q1\") (unit {u})))))"
            )
        };
        let text = format!(
            "(kicad_sch (version 20250114) (uuid \"r\") (paper \"A4\")
               (lib_symbols (symbol \"x:Dual\"
                 (symbol \"Dual_0_1\" (pin power_in line (at 0 5.08 270) (length 2.54) (name \"V+\") (number \"8\")))
                 (symbol \"Dual_1_1\" (pin input line (at -5.08 0 0) (length 2.54) (name \"A\") (number \"1\")))
                 (symbol \"Dual_2_1\" (pin input line (at -5.08 0 0) (length 2.54) (name \"B\") (number \"2\")))))
               {} {})",
            unit(1, "20"),
            unit(2, "40")
        );
        let mut files = std::collections::BTreeMap::new();
        files.insert("r.kicad_sch".to_string(), text);
        let s = crate::sheet::read_schematic_texts(&files, "r.kicad_sch").unwrap();
        let mut parts = crate::check::Parts::new();
        let mut pins = std::collections::BTreeMap::new();
        for (n, net) in [("1", "N1"), ("2", "N2"), ("8", "VCC")] {
            pins.insert(n.to_string(), Some(net.to_string()));
        }
        parts.insert(
            "Q1".into(),
            crate::check::PartPins {
                sheet: "/".into(),
                pins,
            },
        );
        let c = crate::check::cross_check(&s, &parts);
        assert_eq!((c.pins, c.pins_drawn), (3, 3));
        let svg = render_page(
            &s.pages[0],
            &Annot {
                board: "b",
                parts: &parts,
            },
            &SvgOpts { value_slots: true },
        );
        assert_eq!(svg.matches("id=\"p-b-Q1-8\"").count(), 1);
        assert_eq!(svg.matches("<g class=\"pin\"").count(), 3);
        assert_eq!(svg.matches("<g class=\"pin-dup\"").count(), 1);
        assert_eq!(svg.matches("class=\"pv\"").count(), 3);
        // The references carry the unit letter.
        assert!(svg.contains(">Q1A</text>") && svg.contains(">Q1B</text>"));
    }

    #[test]
    fn suffixes_and_interline() {
        assert_eq!(unit_suffix(1), "A");
        assert_eq!(unit_suffix(2), "B");
        assert_eq!(unit_suffix(26), "Z");
        assert_eq!(unit_suffix(27), "AA");
        assert_eq!(interline(12_700), 20_446);
    }
}
