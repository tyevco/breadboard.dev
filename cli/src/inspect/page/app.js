// The board inspector's page (ADR-017 D12). A client of bb's resources and
// nothing else: board.json (static), one SVG per sheet (static, with a
// stable id and an empty value slot per pin), two SVGs per layout
// (Amendment 3: the front and the back, a pad per pin with its slot) and
// snapshot.json (the state now). Every rule lives in bb: this page maps
// statuses and values to colours and writes text into the slots. Text from
// the project goes into the DOM through textContent only; the SVGs come
// from bb and contain no script.
'use strict';

const GLYPH = { in: '\u2713', out: '\u2717', none: '' };
const MARK = { failed_earlier: '!', settling: '~' };

const S = {
  board: null, // board.json
  snap: null, // the latest snapshot.json
  version: null, // its X-Bb-Version
  pins: new Map(), // id -> board.json pin
  nets: new Map(), // net -> board.json net
  expect: new Map(), // name -> board.json expect
  svgs: new Map(), // route -> parsed <svg>
  fullOf: new WeakMap(), // parsed <svg> -> its own whole viewBox, as served
  // {board, sheet} (a page's key in board.json), {board, table: true} or
  // {board, layout: true, side}
  cur: null,
  view: null, // the viewBox {x, y, w, h}
  full: null, // the shown drawing's whole viewBox (from S.fullOf, never the current one)
  ended: false,
  // The layout (Amendment 3).
  side: 'top', // the view: 'top' (the front) or 'bottom' (the back, mirrored)
  mode: 'status', // the colours: 'status' or 'voltage'
  values: false, // the values switch (values show by themselves at 20 mm or less)
  layerOff: new Set(), // `${board}/${layer}` switched off; the inner layers start off
  layerSeen: new Set(), // boards whose layer switches were set up
  lay: new WeakMap(), // layout <svg> -> its index (pads, copper by net)
  top: 500000, // the voltage scale's top, uV
  hl: null, // the highlighted net
  sel: null, // the selection the side panel shows: {net, pin, what}
  pinned: false, // a click holds the selection
  dragged: false, // the last press panned (its click selects nothing)
};

const $ = (id) => document.getElementById(id);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function el(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

// --- Formatting (integers in, text out).

function sig(x, d) {
  const p = Math.floor(Math.log10(x));
  return x.toFixed(Math.max(0, d - 1 - p));
}

// A voltage in at most 6 characters: three significant digits and the unit.
function fmtV(uv) {
  if (uv === 0) return '0V';
  const neg = uv < 0;
  const a = Math.abs(uv);
  for (const d of [3, 2, 1]) {
    let s;
    if (a >= 999500) s = sig(a / 1e6, d) + 'V';
    else if (a >= 999.5) s = sig(a / 1e3, d) + 'mV';
    else s = sig(a, d) + '\u00b5V';
    s = (neg ? '-' : '') + s;
    if (s.length <= 6) return s;
  }
  return neg ? '-V' : 'V';
}

// The exact value, six decimals of a volt.
function exactV(uv) {
  const a = Math.abs(uv);
  return (uv < 0 ? '-' : '') + Math.floor(a / 1e6) + '.' + String(a % 1e6).padStart(6, '0') + ' V';
}

// fs as ms, exact, trailing zeros trimmed.
function fmtT(fs) {
  if (fs === null || fs === undefined) return 'unknown';
  const ms = Math.floor(fs / 1e12);
  let frac = String(fs % 1e12).padStart(12, '0').replace(/0+$/, '');
  return frac ? `${ms}.${frac} ms` : `${ms} ms`;
}

// A short duration (the lag).
function fmtDur(fs) {
  if (fs >= 1e12) return fmtT(fs);
  if (fs >= 1e9) return `${fs / 1e9} \u00b5s`;
  if (fs >= 1e6) return `${fs / 1e6} ns`;
  return `${fs} fs`;
}

function hex(n) {
  return '0x' + n.toString(16).padStart(8, '0');
}

function level(l) {
  return l === 1 ? 'H' : 'L';
}

// --- The snapshot's indexes.

function idx() {
  const s = S.snap;
  const by = (arr, key) => new Map((arr || []).map((x) => [x[key], x]));
  const pend = new Map();
  for (const p of (s.cpu && s.cpu.pending) || []) {
    if (!p.kernel) continue;
    if (!pend.has(p.kernel)) pend.set(p.kernel, []);
    pend.get(p.kernel).push(p);
  }
  for (const l of pend.values()) l.sort((a, b) => a.t_fs - b.t_fs);
  return {
    nets: by(s.nets, 'net'),
    kernel: by(s.kernel_nets, 'kernel'),
    pinValues: by(s.pin_values, 'id'),
    status: by(s.status, 'net'),
    pinStatus: by(s.pin_status, 'id'),
    expect: by(s.expect, 'name'),
    pend,
  };
}

function merge(a, b) {
  const rank = { out: 2, in: 1, none: 0 };
  const st = !a ? (b ? b.status : 'none') : !b ? a.status : rank[a.status] >= rank[b.status] ? a.status : b.status;
  const marks = new Set([...((a && a.marks) || []), ...((b && b.marks) || [])]);
  return { status: st, marks: [...marks].sort() };
}

function emptyView() {
  return { text: '', uv: null, level: null, status: 'none', marks: [], why: '', tip: [] };
}

// A board net's value (D12), into v: a voltage, a level on a digital-only
// net, or the reason it has none; and the tooltip's net line.
function netValue(net, x, v) {
  v.tip.push(`net ${net.net} (${net.scope.replace('_', ' ')})`);
  const nv = x.nets.get(net.net);
  if (net.scope === 'ground') {
    v.uv = 0;
    v.text = '0V';
  } else if (net.scope === 'analog' && nv && nv.uv !== null) {
    v.uv = nv.uv;
    v.text = fmtV(nv.uv);
  } else if (net.scope === 'digital_only' && nv && nv.level !== null) {
    v.level = nv.level;
    v.text = level(nv.level);
  } else {
    v.why = net.why || net.scope.replace('_', ' ');
  }
}

// What one pin shows (D12): its label, value, level, status and tooltip.
// A sheet's pin and the layout's pad of that pin both show this.
function pinView(p, x) {
  const v = emptyView();
  v.tip.push(`${p.board}:${p.ref} pin ${p.pin}${p.name ? ' (' + p.name + ')' : ''}`);
  const net = p.net ? S.nets.get(p.net) : null;
  let st = null;
  if (p.fault) {
    const pv = x.pinValues.get(p.id);
    v.why = (pv && pv.why) || 'bench fault: open';
    v.tip.push(`${v.why}: on its own node ${p.fault}, off ${p.net || 'its net'}`);
    if (pv && pv.uv !== null) {
      v.uv = pv.uv;
      v.text = fmtV(pv.uv);
    }
  } else if (net) {
    netValue(net, x, v);
    st = x.status.get(net.net) || null;
  } else {
    v.why = 'no net';
  }
  if (v.uv !== null) v.tip.push(`value ${exactV(v.uv)} at ${fmtT(S.snap.kernel.t_fs)}`);
  if (p.kernel) {
    const kv = x.kernel.get(p.kernel);
    if (kv && kv.level !== null) {
      v.level = kv.level;
      v.tip.push(`${p.kernel}: ${level(kv.level)} (the kernel's level)`);
    }
    if (p.oe) {
      const ov = x.kernel.get(p.oe);
      if (ov && ov.level === 0) {
        v.text = 'Hi-Z';
        v.tip.push('output disabled (PIN_CNF.DIR input): high impedance');
      }
    }
    const pend = x.pend.get(p.kernel);
    if (pend && pend.length) {
      const now = v.level === null ? '?' : level(v.level);
      v.text = `${now}>${level(pend[pend.length - 1].level)}`;
      for (const e of pend) v.tip.push(`pending: ${p.kernel} to ${e.level} at ${fmtT(e.t_fs)}`);
    }
  }
  const m = merge(p.fault ? null : st, x.pinStatus.get(p.id) || null);
  v.status = m.status;
  v.marks = m.marks;
  for (const e of S.board.expect) {
    const on = e.pin_id === p.id || (!e.pin_id && !p.fault && p.net && e.nets.includes(p.net));
    if (!on) continue;
    const es = x.expect.get(e.name);
    v.tip.push(`${e.name} (${e.kind}): ${es ? stateText(e, es) : 'no state'}`);
  }
  if (p.net) {
    const hidden = S.board.pins.filter((h) => h.hidden && h.board === p.board && h.ref === p.ref && h.net === p.net && h.id !== p.id);
    for (const h of hidden) v.tip.push(`hidden pin ${h.pin}${h.name ? ' (' + h.name + ')' : ''} on the same net`);
  }
  if (!v.text && v.why) v.tip.push(`no value: ${v.why}`);
  return v;
}

// What a net's copper shows on the layout (Amendment 3): the net's value
// and status, with the expectations on the net in its tooltip. `name` is
// a copper item's data-net: empty when it has no board net.
function netView(name, x) {
  const v = emptyView();
  const net = name ? S.nets.get(name) : null;
  if (!net) {
    v.why = 'no net';
    v.tip.push(name ? `${name}: not a net of board.bbm` : 'copper on no board net');
    return v;
  }
  netValue(net, x, v);
  if (v.uv !== null) v.tip.push(`value ${exactV(v.uv)} at ${fmtT(S.snap.kernel.t_fs)}`);
  const m = merge(x.status.get(net.net) || null, null);
  v.status = m.status;
  v.marks = m.marks;
  for (const e of S.board.expect) {
    if (e.pin_id || !e.nets.includes(net.net)) continue;
    const es = x.expect.get(e.name);
    v.tip.push(`${e.name} (${e.kind}): ${es ? stateText(e, es) : 'no state'}`);
  }
  if (!v.text && v.why) v.tip.push(`no value: ${v.why}`);
  return v;
}

function limitText(e) {
  const f = (n) => (e.unit === 'uv' ? exactV(n) : e.unit === 'fs' ? fmtT(n) : String(n));
  if (e.min !== null && e.max !== null) return `${f(e.min)} to ${f(e.max)}`;
  if (e.min !== null) return `at least ${f(e.min)}`;
  if (e.max !== null) return `at most ${f(e.max)}`;
  return '';
}

function stateText(e, s) {
  // A settle instance past its deadline is judged against its band (a
  // voltage), not against its `within` time.
  const lim =
    e.kind === 'settle' && s.band
      ? `band ${limitText({ unit: 'uv', min: s.band.min_uv, max: s.band.max_uv })}`
      : limitText(e);
  switch (s.state) {
    case 'in':
    case 'out': {
      let t = `${s.state === 'in' ? 'in' : 'OUT'}`;
      if (s.value_uv !== null) t += `, ${exactV(s.value_uv)}`;
      if (lim) t += ` (${lim})`;
      if (s.failed_so_far) t += ', failed earlier';
      return t;
    }
    case 'settling':
      return `settling until ${fmtT(s.deadline_fs)}`;
    case 'instants':
      return s.last ? `last instance ${s.last.held ? 'held' : 'FAILED'} at ${fmtT(s.last.t_fs)}` : 'no instance yet';
    case 'records':
      return 'counts records (shown in the run summary)';
    case 'decided':
      return `decided: ${s.verdict}`;
    default:
      return `${s.state.replace('_', ' ')}${s.why ? ': ' + s.why : ''}`;
  }
}

// --- The sheet.

function slotOf(g) {
  return g.querySelector('text.pv');
}

// Fill a value slot: its text and glyph, its status class, and the test
// hooks of D12 (`id` is the pin's id, empty for a pad that is no pin's).
function label(slot, id, net, v) {
  slot.textContent = v.text;
  const glyph = v.text ? GLYPH[v.status] + v.marks.map((m) => MARK[m]).join('') : '';
  if (glyph) {
    const t = document.createElementNS(slot.namespaceURI, 'tspan');
    t.setAttribute('class', 'gl');
    t.textContent = ' ' + glyph;
    slot.appendChild(t);
  }
  slot.setAttribute('class', `pv st-${v.status}`);
  slot.dataset.id = id;
  slot.dataset.net = net || '';
  slot.dataset.uv = v.uv === null ? '' : String(v.uv);
  slot.dataset.level = v.level === null ? '' : String(v.level);
  slot.dataset.status = v.status;
  slot.dataset.marks = v.marks.join(' ');
  slot.dataset.why = v.text ? '' : v.why;
}

function labelSheet() {
  const svg = $('canvas').querySelector('svg');
  if (!svg || !S.snap) return;
  const x = idx();
  for (const g of svg.querySelectorAll('g.pin')) {
    const slot = slotOf(g);
    const p = S.pins.get(g.id);
    if (!slot || !p) continue;
    label(slot, p.id, p.net, pinView(p, x));
  }
}

// The width the canvas shows of a view, in the drawing's units: the SVG
// fits the view box into its own box keeping the aspect (the default
// preserveAspectRatio, meet), so a box wider than the view's aspect shows
// more than v.w across.
function visibleW(v, box) {
  const r = box.getBoundingClientRect();
  return r.width > 0 && r.height > 0 ? Math.max(v.w, (v.h * r.width) / r.height) : v.w;
}

function setView(v) {
  S.view = v;
  const c = $('canvas');
  const svg = c.querySelector('svg');
  if (svg) svg.setAttribute('viewBox', `${v.x} ${v.y} ${v.w} ${v.h}`);
  const w = visibleW(v, svg || c);
  // A test hook: the width the canvas shows, in the drawing's units (mm).
  c.dataset.viewW = w.toFixed(3);
  // On the layout, the values show when the canvas shows at most 20 mm
  // across, or with the values switch (Amendment 3).
  if (svg && svg.classList.contains('pcb')) svg.classList.toggle('pv-on', S.values || w <= 20);
}

// A served SVG's own view box, read once when it is parsed: setView
// rewrites the attribute of the element it shows, which is the cached one.
function boxOf(svg) {
  const vb = svg.viewBox.baseVal;
  return { x: vb.x, y: vb.y, w: vb.width, h: vb.height };
}

// KiCad's page number, for display only (it is free text and may be empty).
function pageLabel(pg) {
  return pg.page === '' ? '(no page number)' : pg.page;
}

// Leave the layout: its tools, side panel, legend and body hooks go, and
// so does the selection.
function leaveLayout(view) {
  layoutChrome(false);
  document.body.dataset.view = view;
  S.sel = null;
  S.pinned = false;
  S.hl = null;
}

// A sheet that cannot be shown: the reason in the canvas, never silence.
function sheetProblem(board, text) {
  leaveLayout('problem');
  S.view = null;
  S.full = null;
  const p = el('p', 'hint sheet-problem', text);
  $('canvas').replaceChildren(p);
  $('sheet-title').textContent = `${board}: ${text}`;
  markTabs();
}

// Show the page whose key (board.json's pages[].sheet) is `sheet`.
async function showSheet(board, sheet) {
  $('sheet-note').hidden = true;
  leaveLayout('sheet');
  const b = S.board.boards.find((x) => x.board === board);
  const pg = b && b.pages.find((x) => x.sheet === sheet);
  if (!pg || !pg.svg) {
    sheetProblem(board, `no drawn sheet ${sheet} on this board`);
    return;
  }
  S.cur = { board, sheet };
  const what = `sheet ${pageLabel(pg)} ${pg.names} (${pg.file})`;
  let svg = S.svgs.get(pg.svg);
  if (!svg) {
    let r;
    try {
      r = await fetch(pg.svg, { cache: 'no-store' });
    } catch (e) {
      sheetProblem(board, `${what} could not be loaded: the inspector is gone`);
      return;
    }
    if (!r.ok) {
      sheetProblem(board, `${what} could not be loaded: the inspector answered ${r.status}`);
      return;
    }
    const doc = new DOMParser().parseFromString(await r.text(), 'image/svg+xml');
    if (doc.querySelector('parsererror')) {
      sheetProblem(board, `${what} could not be loaded: its SVG does not parse`);
      return;
    }
    svg = document.importNode(doc.documentElement, true);
    svg.removeAttribute('width');
    svg.removeAttribute('height');
    S.fullOf.set(svg, boxOf(svg));
    S.svgs.set(pg.svg, svg);
  }
  // Another sheet was chosen while this one loaded.
  if (!S.cur || S.cur.board !== board || S.cur.sheet !== sheet) return;
  const c = $('canvas');
  c.replaceChildren(svg);
  S.full = { ...S.fullOf.get(svg) };
  setView({ ...S.full });
  $('sheet-title').textContent = `${board}: ${what}`;
  markTabs();
  labelSheet();
}

// A sheet link in a drawing names KiCad's page number of the sheet it
// opens; it is followed when exactly one page of the board carries it.
function followSheetLink(board, number) {
  const b = S.board.boards.find((x) => x.board === board);
  const hits = b ? b.pages.filter((x) => x.page === number && number !== '') : [];
  if (hits.length === 1) {
    showSheet(board, hits[0].sheet);
    return;
  }
  let why;
  if (!number) why = 'the link names no page number';
  else if (hits.length) why = `${hits.length} sheets carry page number ${number}`;
  else why = `no sheet carries page number ${number}`;
  $('sheet-note').textContent = `This sheet link cannot be followed: ${why}. Choose the sheet on the left.`;
  $('sheet-note').hidden = false;
}

function showTable(board) {
  leaveLayout('table');
  S.cur = { board, table: true };
  const b = S.board.boards.find((x) => x.board === board);
  $('sheet-title').textContent = `${board}: a table (the schematic is not drawn)`;
  const wrap = el('div', 'table-wrap');
  if (b && b.problems.length) {
    const ul = el('ul', 'problems');
    for (const pr of b.problems) ul.appendChild(el('li', '', pr));
    wrap.appendChild(el('p', 'hint', 'The drawing is not shown, because its check against board.bbm found:'));
    wrap.appendChild(ul);
  }
  const t = el('table', 'pins');
  const head = el('tr');
  for (const h of ['Part', 'Status', 'Pin', 'Name', 'Net', 'Value']) head.appendChild(el('th', '', h));
  t.appendChild(head);
  const parts = new Map(S.board.parts.filter((p) => p.board === board).map((p) => [p.ref, p]));
  for (const p of S.board.pins.filter((q) => q.board === board)) {
    const tr = el('tr');
    const part = parts.get(p.ref);
    tr.appendChild(el('td', '', p.ref));
    tr.appendChild(el('td', '', part ? part.status.replace('_', ' ') : ''));
    tr.appendChild(el('td', '', p.pin));
    tr.appendChild(el('td', '', p.name));
    tr.appendChild(el('td', '', p.net || ''));
    const td = el('td', 'val');
    td.dataset.pin = p.id;
    tr.appendChild(td);
    t.appendChild(tr);
  }
  wrap.appendChild(t);
  $('canvas').replaceChildren(wrap);
  markTabs();
  labelTable();
}

function labelTable() {
  if (!S.snap) return;
  const x = idx();
  for (const td of $('canvas').querySelectorAll('td.val')) {
    const p = S.pins.get(td.dataset.pin);
    if (!p) continue;
    const v = pinView(p, x);
    const span = el('span', `pv st-${v.status}`, v.text);
    if (v.text) span.textContent += ' ' + GLYPH[v.status] + v.marks.map((m) => MARK[m]).join('');
    span.dataset.id = p.id;
    span.dataset.net = p.net || '';
    span.dataset.uv = v.uv === null ? '' : String(v.uv);
    span.dataset.level = v.level === null ? '' : String(v.level);
    span.dataset.status = v.status;
    span.dataset.marks = v.marks.join(' ');
    span.dataset.why = v.text ? '' : v.why;
    span.title = v.tip.join('\n');
    td.replaceChildren(span);
  }
}

function markTabs() {
  for (const b of $('tabs').querySelectorAll('button')) {
    let same = b.dataset.sheet === (S.cur && S.cur.sheet);
    if (S.cur && S.cur.table) same = b.dataset.table === '1';
    else if (S.cur && S.cur.layout) same = b.dataset.layout === '1';
    const on = S.cur && b.dataset.board === S.cur.board && same;
    b.classList.toggle('on', !!on);
  }
}

function buildTabs() {
  const tabs = $('tabs');
  tabs.replaceChildren();
  for (const b of S.board.boards) {
    const box = el('div', 'board');
    box.appendChild(el('div', 'board-name', `${b.board} (ground ${b.ground})`));
    if (b.drawn) {
      for (const pg of b.pages) {
        const btn = el('button', 'tab', `${pageLabel(pg)}: ${pg.names}`);
        btn.type = 'button';
        btn.dataset.board = b.board;
        btn.dataset.sheet = pg.sheet;
        btn.dataset.page = pg.page;
        btn.addEventListener('click', () => showSheet(b.board, pg.sheet));
        box.appendChild(btn);
      }
    } else {
      const btn = el('button', 'tab', 'parts and pins (table)');
      btn.type = 'button';
      btn.dataset.board = b.board;
      btn.dataset.table = '1';
      btn.addEventListener('click', () => showTable(b.board));
      box.appendChild(btn);
    }
    // Amendment 3: the layout, after the sheets.
    if (b.pcb) {
      const btn = el('button', 'tab', b.pcb.drawn ? 'layout' : 'layout (not drawn)');
      btn.type = 'button';
      btn.title = b.pcb.file;
      btn.dataset.board = b.board;
      btn.dataset.layout = '1';
      btn.addEventListener('click', () => showLayout(b.board));
      box.appendChild(btn);
    } else {
      box.appendChild(el('div', 'hint', "no layout: no .kicad_pcb next to the board's KiCad source"));
    }
    for (const w of b.warnings) box.appendChild(el('div', 'hint', w));
    if (b.pcb) for (const w of b.pcb.warnings) box.appendChild(el('div', 'hint', `layout: ${w}`));
    tabs.appendChild(box);
  }
}

// --- The layout (ADR-017 Amendment 3): the board from the front or the
// back, its pads labelled like the pins on the sheets, its copper coloured
// by its net's status or voltage.

function layoutOf(board) {
  const b = S.board.boards.find((x) => x.board === board);
  return b ? b.pcb : null;
}

// The hatch patterns of a digital-only level (light 0, dark 1), made
// through the DOM: the CSP allows no inline style, and the stylesheet
// paints with them by class.
function addHatch(svg) {
  if (svg.querySelector('pattern#bb-hatch-0')) return;
  // The SVG's own namespace (no URL is written into the page's assets).
  const ns = svg.namespaceURI;
  const defs = document.createElementNS(ns, 'defs');
  for (const [k, bg, ink] of [
    [0, '#eef1f4', '#8c959f'],
    [1, '#6e7781', '#24292f'],
  ]) {
    const p = document.createElementNS(ns, 'pattern');
    p.setAttribute('id', `bb-hatch-${k}`);
    p.setAttribute('patternUnits', 'userSpaceOnUse');
    p.setAttribute('width', '0.5');
    p.setAttribute('height', '0.5');
    p.setAttribute('patternTransform', 'rotate(45)');
    const back = document.createElementNS(ns, 'rect');
    back.setAttribute('width', '0.5');
    back.setAttribute('height', '0.5');
    back.setAttribute('fill', bg);
    const line = document.createElementNS(ns, 'rect');
    line.setAttribute('width', '0.2');
    line.setAttribute('height', '0.5');
    line.setAttribute('fill', ink);
    p.append(back, line);
    defs.appendChild(p);
  }
  svg.insertBefore(defs, svg.firstChild);
}

// The layout SVG's index, built once: its pads and its other copper
// (zones, tracks, vias and copper graphics) by net, with each painted
// element's own classes.
function indexLayout(svg) {
  const lay = { pads: [], copper: new Map(), base: new Map() };
  for (const g of svg.querySelectorAll('g.pad')) {
    const cu = [...g.querySelectorAll('.cu')];
    for (const e of cu) lay.base.set(e, e.getAttribute('class') || '');
    const slot = g.querySelector('text.pv');
    lay.pads.push({
      g,
      cu,
      slot,
      size: slot ? Number(slot.getAttribute('font-size')) : 0,
      chord: chordOf(cu[0], slot),
      net: g.getAttribute('data-net') || '',
      pin: g.getAttribute('data-pin') || '',
    });
  }
  for (const e of svg.querySelectorAll('.zone, .trk, .via, .cug')) {
    lay.base.set(e, e.getAttribute('class') || '');
    const n = e.getAttribute('data-net') || '';
    if (!lay.copper.has(n)) lay.copper.set(n, []);
    lay.copper.get(n).push(e);
  }
  return lay;
}

// A pad's width along its value's line: the chord through the copper's
// centre (where the slot is) along the slot's x axis, which the renderer
// turns upright, from the copper's own size. The slot's transform rotates
// and mirrors only, so its axis needs no trigonometry. 0 without copper.
function chordOf(cu, slot) {
  if (!cu || !slot) return 0;
  if (cu.tagName.toLowerCase() === 'circle') return 2 * cu.r.baseVal.value;
  const t = slot.transform.baseVal.consolidate();
  const ux = Math.abs(t ? t.matrix.a : 1);
  const uy = Math.abs(t ? t.matrix.b : 0);
  const k = Math.hypot(ux, uy) || 1;
  const hw = cu.width.baseVal.value / 2;
  const hh = cu.height.baseVal.value / 2;
  return 2 * Math.min(ux > 1e-9 ? (hw * k) / ux : Infinity, uy > 1e-9 ? (hh * k) / uy : Infinity);
}

// A value text fits its pad: the renderer's size (half the pad's smaller
// side), made smaller where the text with its glyph would be wider than
// the pad (a monospace advance of 0.602 em, with a margin), so that the
// values of neighbouring pads never run into each other.
const ADVANCE_EM = 0.65;
function fitSlot(p) {
  const n = p.slot.textContent.length;
  const fit = n && p.chord ? (0.95 * p.chord) / (ADVANCE_EM * n) : p.size;
  p.slot.setAttribute('font-size', String(Math.min(p.size, fit)));
}

// The voltage scale's top: the highest analog value on the board now,
// rounded up to 0.5 V (at least 0.5 V).
function scaleTop(board, x) {
  let hi = 0;
  for (const n of S.board.nets) {
    if (n.board !== board || n.scope !== 'analog') continue;
    const v = x.nets.get(n.net);
    if (v && v.uv !== null && v.uv > hi) hi = v.uv;
  }
  return Math.max(1, Math.ceil(hi / 500000)) * 500000;
}

// One of the ramp's 13 bins: 0 V and below in the lightest, the top in the
// darkest.
function bin(uv, top) {
  if (uv <= 0) return 0;
  return Math.min(12, Math.floor((uv * 13) / top));
}

// A view's paint class in the current mode.
function paintOf(v, top) {
  if (S.mode === 'status') return `st-${v.status}`;
  if (v.uv !== null) return `vb-${bin(v.uv, top)}`;
  if (v.level !== null) return `vd-${v.level}`;
  return 'vn';
}

function fmtScale(uv) {
  return `${uv / 1e6} V`;
}

// The body hooks, the toolbar's switches and the legend of the layout.
function layoutChrome(on) {
  const body = document.body;
  $('pcb-tools').hidden = !on;
  $('pcb-box').hidden = !on;
  const volt = on && S.mode === 'voltage';
  $('legend').hidden = volt;
  $('legend-v').hidden = !volt;
  if (on) {
    body.dataset.view = 'layout';
    body.dataset.pcbMode = S.mode;
    body.dataset.pcbSide = S.side;
  } else {
    delete body.dataset.pcbMode;
    delete body.dataset.pcbSide;
  }
  const pressed = [
    ['side-top', S.side === 'top'],
    ['side-bottom', S.side === 'bottom'],
    ['mode-status', S.mode === 'status'],
    ['mode-voltage', S.mode === 'voltage'],
  ];
  for (const [id, p] of pressed) $(id).setAttribute('aria-pressed', p ? 'true' : 'false');
  $('values').checked = S.values;
  $('fit').title = on ? 'Fit the board to the window' : 'Fit the sheet to the window';
}

// The layer switches: the board's copper layers in stack order, then Fab
// and the references. The inner layers start off.
function buildLayers(board, pcb, svg) {
  const box = $('layers');
  box.replaceChildren();
  let names = pcb.layers || [];
  if (!names.length) {
    // A copper layer is drawn in two groups (its items, then its pads).
    names = [...new Set([...svg.querySelectorAll('g.layer')].map((g) => g.getAttribute('data-layer') || '').filter((n) => n.endsWith('.Cu')))];
  }
  if (!S.layerSeen.has(board)) {
    S.layerSeen.add(board);
    for (const n of names) if (n !== 'F.Cu' && n !== 'B.Cu') S.layerOff.add(`${board}/${n}`);
  }
  const sw = (key, text, title) => {
    const l = el('label', 'chk');
    l.title = title;
    const i = el('input');
    i.type = 'checkbox';
    i.checked = !S.layerOff.has(`${board}/${key}`);
    i.dataset.layer = key;
    i.addEventListener('change', () => {
      if (i.checked) S.layerOff.delete(`${board}/${key}`);
      else S.layerOff.add(`${board}/${key}`);
      applyLayers(board);
    });
    l.append(i, document.createTextNode(' ' + text));
    box.appendChild(l);
  };
  for (const n of names) sw(n, n, `The copper layer ${n}`);
  sw('Fab', 'Fab', 'The fabrication layers (part outlines)');
  sw('refs', 'refs', 'The references');
}

// The layer switches hide a layer's groups (a copper layer has two: its
// items, then its pads). The values show on one copper layer, the nearest
// one shown (drawn last: F.Cu from the front, B.Cu from the back, unless it
// is switched off), so that a value of the far side never stands over a
// near pad (class pv-layer, on that layer's pads group). A via or a pad on
// more than one copper layer is drawn once, outside the copper layers'
// groups, in a group "through" (a via between its facing layer's items and
// pads, a pad after all the copper layers), with its layers in data-span:
// it stays while any of them is shown (else class off), takes the tone of
// the nearest of them shown (data-on), and shows its value when that is
// the nearest copper layer shown of all (class pv-near).
function applyLayers(board) {
  const svg = $('canvas').querySelector('svg.pcb');
  if (!svg) return;
  let near = null;
  const shown = []; // the copper layers shown, in drawing order
  for (const g of svg.querySelectorAll('g.layer')) {
    const n = g.getAttribute('data-layer') || '';
    const key = n.endsWith('.Fab') ? 'Fab' : n;
    const off = S.layerOff.has(`${board}/${key}`);
    g.classList.toggle('off', off);
    g.classList.remove('pv-layer');
    if (n.endsWith('.Cu') && !off) {
      near = g;
      shown.push(n);
    }
  }
  if (near) near.classList.add('pv-layer');
  const nearName = near ? near.getAttribute('data-layer') : '';
  for (const e of svg.querySelectorAll('[data-span]')) {
    const span = e.getAttribute('data-span').split(' ');
    let on = '';
    for (const n of shown) if (span.includes(n)) on = n;
    e.classList.toggle('off', !on);
    if (on) e.setAttribute('data-on', on);
    else e.removeAttribute('data-on');
    e.classList.toggle('pv-near', on !== '' && on === nearName);
  }
}

// A layout that is not drawn: its reasons in place of the drawing, and
// none of the layout's tools (there is nothing to switch). The tab stays
// marked (S.cur keeps the layout).
function layoutProblem(board, pcb) {
  layoutChrome(false);
  document.body.dataset.view = 'problem';
  $('layers').replaceChildren();
  S.view = null;
  S.full = null;
  const wrap = el('div', 'table-wrap pcb-problem');
  wrap.appendChild(el('p', 'hint', `The layout ${pcb.file} is not drawn, because:`));
  const ul = el('ul', 'problems');
  for (const pr of pcb.problems) ul.appendChild(el('li', '', pr));
  wrap.appendChild(ul);
  if (pcb.warnings.length) {
    wrap.appendChild(el('p', 'hint', 'Warnings:'));
    const w = el('ul', 'problems');
    for (const x of pcb.warnings) w.appendChild(el('li', '', x));
    wrap.appendChild(w);
  }
  $('canvas').replaceChildren(wrap);
  $('sheet-title').textContent = `${board}: the layout is not drawn`;
  markTabs();
}

// Show a board's layout from the current side (or `side`). Switching the
// side keeps the same part of the board in view (the back is mirrored).
async function showLayout(board, side) {
  $('sheet-note').hidden = true;
  $('tip').hidden = true;
  const pcb = layoutOf(board);
  if (!pcb) {
    sheetProblem(board, 'this board has no layout');
    return;
  }
  if (!(S.cur && S.cur.layout && S.cur.board === board)) {
    S.sel = null;
    S.pinned = false;
    S.hl = null;
  }
  if (side) S.side = side;
  S.cur = { board, layout: true, side: S.side };
  if (!pcb.drawn) {
    layoutProblem(board, pcb);
    return;
  }
  layoutChrome(true);
  const want = S.side;
  const view = pcb.views.find((v) => v.side === want);
  const what = `layout, ${want === 'top' ? 'front' : 'back (mirrored)'} (${pcb.file})`;
  if (!view || !view.svg) {
    sheetProblem(board, `no ${want} view of the layout`);
    return;
  }
  let svg = S.svgs.get(view.svg);
  if (!svg) {
    let r;
    try {
      r = await fetch(view.svg, { cache: 'no-store' });
    } catch (e) {
      sheetProblem(board, `${what} could not be loaded: the inspector is gone`);
      return;
    }
    if (!r.ok) {
      sheetProblem(board, `${what} could not be loaded: the inspector answered ${r.status}`);
      return;
    }
    const doc = new DOMParser().parseFromString(await r.text(), 'image/svg+xml');
    if (doc.querySelector('parsererror')) {
      sheetProblem(board, `${what} could not be loaded: its SVG does not parse`);
      return;
    }
    svg = document.importNode(doc.documentElement, true);
    svg.removeAttribute('width');
    svg.removeAttribute('height');
    S.fullOf.set(svg, boxOf(svg));
    addHatch(svg);
    S.svgs.set(view.svg, svg);
    S.lay.set(svg, indexLayout(svg));
  }
  // Another view was chosen while this one loaded.
  if (!S.cur || !S.cur.layout || S.cur.board !== board || S.side !== want) return;
  // The view to keep: the drawing on the canvas now, when it is this
  // board's layout, with its side as the drawing itself says (the side
  // asked last may still be loading) and its own whole box.
  const shown = $('canvas').querySelector('svg.pcb');
  const prev =
    shown && shown.getAttribute('data-board') === board && S.view && S.full
      ? { side: shown.getAttribute('data-side'), v: { ...S.view }, full: { ...S.full } }
      : null;
  $('canvas').replaceChildren(svg);
  buildLayers(board, pcb, svg);
  applyLayers(board);
  S.full = { ...S.fullOf.get(svg) };
  if (prev && prev.side !== want) {
    // The back mirrors the front about the box's vertical centre line.
    const mid2 = 2 * prev.full.x + prev.full.w;
    setView({ x: mid2 - prev.v.x - prev.v.w, y: prev.v.y, w: prev.v.w, h: prev.v.h });
  } else if (prev) setView(prev.v);
  else setView({ ...S.full });
  $('sheet-title').textContent = `${board}: ${what}`;
  markTabs();
  setHl(S.hl);
  labelLayout();
}

// Colour the layout and fill its value slots from the snapshot.
function labelLayout() {
  const svg = $('canvas').querySelector('svg.pcb');
  const lay = svg && S.lay.get(svg);
  if (!lay || !S.snap || !S.cur || !S.cur.layout) return;
  const x = idx();
  const top = scaleTop(S.cur.board, x);
  S.top = top;
  $('tick-mid').textContent = fmtScale(top / 2);
  $('tick-top').textContent = fmtScale(top);
  const paint = (e, c) => e.setAttribute('class', `${lay.base.get(e)} ${c}`);
  for (const p of lay.pads) {
    const pin = p.pin ? S.pins.get(p.pin) : null;
    const v = pin ? pinView(pin, x) : netView(p.net, x);
    const c = paintOf(v, top);
    for (const e of p.cu) paint(e, c);
    if (p.slot) {
      label(p.slot, pin ? pin.id : '', pin ? pin.net : p.net, v);
      fitSlot(p);
    }
  }
  for (const [net, els] of lay.copper) {
    const c = paintOf(netView(net, x), top) + (S.hl && net === S.hl ? ' hl' : '');
    for (const e of els) paint(e, c);
  }
  // A test hook: labelled from this snapshot, in this mode.
  svg.setAttribute('data-labelled', `${S.snap.kernel.gen} ${S.mode}`);
  showSel();
}

// Highlight a net's copper (class hl); the rest fades.
function setHl(net) {
  S.hl = net || null;
  const svg = $('canvas').querySelector('svg.pcb');
  const lay = svg && S.lay.get(svg);
  if (!lay) return;
  for (const e of [...svg.querySelectorAll('.hl')]) e.classList.remove('hl');
  svg.classList.toggle('hl-on', !!S.hl);
  if (!S.hl) return;
  for (const e of lay.copper.get(S.hl) || []) e.classList.add('hl');
  for (const p of lay.pads) if (p.net === S.hl) p.g.classList.add('hl');
}

// What a pointer is on: a pad (its pin, if any) or another copper item.
function selOf(target) {
  if (!target || !target.closest) return null;
  const g = target.closest('svg.pcb g.pad');
  if (g) {
    return {
      net: g.getAttribute('data-net') || '',
      pin: g.getAttribute('data-pin') || '',
      what: `pad ${g.getAttribute('data-ref')} ${g.getAttribute('data-pad')}`,
    };
  }
  const c = target.closest('svg.pcb .trk, svg.pcb .zone, svg.pcb .via, svg.pcb .cug');
  if (!c) return null;
  const is = (k) => c.classList.contains(k);
  const kind = is('trk') ? 'track' : is('via') ? 'via' : is('cug') ? 'copper shape' : 'zone';
  // A via names its span (its own group's data-span), other copper its
  // layer's group.
  const sp = c.closest('[data-span]');
  const layer = c.closest('g.layer');
  let where = layer ? ` on ${layer.getAttribute('data-layer')}` : '';
  if (sp) {
    const span = sp.getAttribute('data-span').split(' ');
    where = span.length > 1 ? ` from ${span[0]} to ${span[span.length - 1]}` : ` on ${span[0]}`;
  }
  return { net: c.getAttribute('data-net') || '', pin: '', what: `${kind}${where}` };
}

function selKey(s) {
  return s ? `${s.what}|${s.net}|${s.pin}` : '';
}

function select(s) {
  S.sel = s;
  setHl(s ? s.net : null);
  showSel();
}

// The side panel's lines for the selection: a pad of a part pin shows its
// pin's tooltip (D12), other copper its net's.
function showSel() {
  const ul = $('pcb-info');
  ul.replaceChildren();
  const s = S.sel;
  if (!s || !S.snap) {
    ul.appendChild(el('li', 'hint', 'nothing selected'));
    return;
  }
  const x = idx();
  const p = s.pin ? S.pins.get(s.pin) : null;
  const v = p ? pinView(p, x) : netView(s.net, x);
  const lines = [...(s.what ? [s.what] : []), ...v.tip];
  if (S.mode === 'voltage') {
    if (v.uv !== null) {
      const neg = v.uv < 0 ? '; negative: shown as 0 V' : '';
      lines.push(`colour: step ${bin(v.uv, S.top) + 1} of 13 on the scale from 0 V to ${fmtScale(S.top)}${neg}`);
    } else if (v.level !== null) lines.push(`colour: the hatch of digital ${v.level}`);
    else lines.push('colour: grey, no value');
  }
  for (const l of lines) ul.appendChild(el('li', '', l));
}

function setSide(side) {
  if (S.side === side) return;
  S.side = side;
  if (S.cur && S.cur.layout) showLayout(S.cur.board);
  else layoutChrome(false);
}

function setMode(mode) {
  if (S.mode === mode) return;
  S.mode = mode;
  // A layout that is not drawn has no tools to show. One that is still
  // loading takes the mode's chrome now (its tools are already shown) and
  // is painted in the new mode when it arrives (labelLayout finds no
  // drawing until then).
  if (S.cur && S.cur.layout && (layoutOf(S.cur.board) || {}).drawn) {
    layoutChrome(true);
    labelLayout();
  }
}

// The net list's "layout" link: the layout, with the net held selected.
async function gotoLayout(board, net) {
  if (!(S.cur && S.cur.layout && S.cur.board === board)) await showLayout(board);
  if (!(S.cur && S.cur.layout && S.cur.board === board)) return;
  S.pinned = true;
  select({ net, pin: '', what: '' });
}

// --- The side panel and the header.

function renderHeader() {
  const s = S.snap;
  const body = document.body;
  body.dataset.state = S.ended ? 'ended' : s.state;
  body.dataset.settled = s.settled ? '1' : '0';
  body.dataset.gen = String(s.kernel.gen);
  const state = S.ended ? 'ended' : s.state;
  const badge = $('badge');
  badge.textContent = state;
  badge.className = `badge b-${state}`;
  const cpu = s.cpu;
  const h = cpu.halt;
  let line = `CPU ${cpu.target} `;
  if (state === 'ended') line += 'stopped: the run ended';
  else if (h && state === 'waiting') line += `held at reset (${fmtT(h.t_fs)}), waiting for a debugger`;
  else if (h && state === 'halted') {
    line += `halted at ${h.asleep ? 'its wake (asleep in WFI)' : fmtT(h.t_fs)}: ${h.reason}`;
    if (h.kind) line += ` (${h.kind}${h.addr !== null ? ' ' + hex(h.addr) : ''})`;
    if (h.pc !== null) line += `, PC ${hex(h.pc)}${h.symbol ? ' ' + h.symbol : ''}`;
  } else line += state;
  $('cpu-line').textContent = line;
  let circ = `Circuit at ${fmtT(s.kernel.t_fs)}, the last exchange of every engine`;
  if (s.lag_fs !== null) circ += s.lag_fs === 0 ? ', at the same instant as the CPU' : `, ${fmtDur(s.lag_fs)} before the CPU`;
  $('circuit-line').textContent = circ;
  const note = $('note');
  let n = '';
  if (h && h.asleep === true && state === 'halted') n = 'The CPU sleeps in WFI after a step: the board runs until the CPU wakes.';
  else if (!s.settled && (state === 'halted' || state === 'waiting')) n = 'Updating: the halt and the circuit are not yet read together.';
  else if (state === 'running' || state === 'stepping') n = 'The CPU is running; the values follow the run.';
  note.textContent = n;
  note.hidden = !n;
  const banner = $('banner');
  if (cpu.debug_mark) {
    banner.textContent = `debug run: GDB: ${cpu.debug_mark}; results from here on can differ from a run without GDB`;
    banner.hidden = false;
  } else banner.hidden = true;
}

function renderPending() {
  const ul = $('pending');
  ul.replaceChildren();
  const list = (S.snap.cpu && S.snap.cpu.pending) || [];
  if (!list.length) ul.appendChild(el('li', 'hint', 'none'));
  for (const p of [...list].sort((a, b) => a.t_fs - b.t_fs)) ul.appendChild(el('li', '', `${p.pin} to ${p.level} at ${fmtT(p.t_fs)}`));
}

function renderExpect() {
  const ul = $('expect');
  ul.replaceChildren();
  const x = idx();
  const applying = (s) => s && ['in', 'out', 'settling'].includes(s.state);
  const list = [...S.board.expect].sort((a, b) => {
    const d = Number(applying(x.expect.get(b.name))) - Number(applying(x.expect.get(a.name)));
    return d || (a.name < b.name ? -1 : a.name > b.name ? 1 : 0);
  });
  if (!list.length) ul.appendChild(el('li', 'hint', 'none: pass --assert files (and a bench with [[assert]]) to colour the board'));
  for (const e of list) {
    const s = x.expect.get(e.name);
    const li = el('li', `exp st-${s ? (s.state === 'in' || s.state === 'out' ? s.state : 'none') : 'none'}`);
    li.appendChild(el('div', 'exp-name', `${e.name} (${e.kind})`));
    li.appendChild(el('div', 'exp-state', s ? stateText(e, s) : 'no state yet'));
    const lim = limitText(e);
    li.appendChild(el('div', 'hint', `${e.nets.join(', ')}${e.ref_nets.length ? ' against ' + e.ref_nets.join(', ') : ''}${lim ? '; ' + lim : ''}; ${e.window}`));
    ul.appendChild(li);
  }
}

// The sheets that draw a pin of `net`: [board, key, page label].
function sheetsOf(net) {
  const seen = new Set();
  const out = [];
  for (const p of S.board.pins) {
    if (p.net !== net || p.sheet === null) continue;
    const k = `${p.board}/${p.sheet}`;
    if (!seen.has(k)) {
      seen.add(k);
      out.push([p.board, p.sheet, p.page === '' ? '(no page number)' : p.page]);
    }
  }
  return out;
}

function renderNets() {
  const ul = $('nets');
  ul.replaceChildren();
  const q = $('search').value.trim().toLowerCase();
  if (!q) {
    ul.appendChild(el('li', 'hint', `${S.board.nets.length} nets; type part of a name`));
    return;
  }
  const x = idx();
  const hits = S.board.nets.filter((n) => n.net.toLowerCase().includes(q));
  for (const n of hits.slice(0, 200)) {
    const li = el('li', 'net');
    const v = x.nets.get(n.net);
    let val = n.scope === 'ground' ? '0V' : '';
    if (v && v.uv !== null) val = fmtV(v.uv);
    else if (v && v.level !== null) val = level(v.level);
    const st = x.status.get(n.net);
    const span = el('span', `pv st-${st ? st.status : 'none'}`, val || n.scope.replace('_', ' '));
    li.appendChild(el('span', 'net-name', n.net));
    li.appendChild(span);
    for (const [b, key, label] of sheetsOf(n.net)) {
      const btn = el('button', 'goto', `${b} ${label}`);
      btn.type = 'button';
      btn.title = 'Open the sheet';
      btn.addEventListener('click', () => showSheet(b, key));
      li.appendChild(btn);
    }
    const pcb = layoutOf(n.board);
    if (pcb && pcb.drawn) {
      const btn = el('button', 'goto', 'layout');
      btn.type = 'button';
      btn.title = 'Show the net on the layout';
      btn.dataset.net = n.net;
      btn.addEventListener('click', () => gotoLayout(n.board, n.net));
      li.appendChild(btn);
    }
    ul.appendChild(li);
  }
  if (hits.length > 200) ul.appendChild(el('li', 'hint', `and ${hits.length - 200} more`));
  if (!hits.length) ul.appendChild(el('li', 'hint', 'no net matches'));
}

function renderProblems() {
  const all = [...(S.snap.problems || [])];
  const ul = $('problems');
  ul.replaceChildren();
  for (const p of all) ul.appendChild(el('li', '', p));
  $('problems-box').hidden = !all.length;
}

function render() {
  renderHeader();
  renderPending();
  renderExpect();
  renderNets();
  renderProblems();
  if (S.cur && S.cur.table) labelTable();
  else if (S.cur && S.cur.layout) labelLayout();
  else labelSheet();
}

function runEnded(why) {
  S.ended = true;
  document.body.dataset.state = 'ended';
  document.body.dataset.settled = '0';
  const badge = $('badge');
  badge.textContent = 'ended';
  badge.className = 'badge b-ended';
  $('cpu-line').textContent = `Run ended${why ? ': ' + why : ''}. The last snapshot stays on the page.`;
}

// --- Updates: a long-poll while the CPU waits or is halted, at most every
// 250 ms while it runs, a 503 retried after 250 ms.

async function poll() {
  for (;;) {
    const held = S.snap && (S.snap.state === 'halted' || S.snap.state === 'waiting');
    let url = 'snapshot.json';
    if (held && S.version) url += `?since=${encodeURIComponent(S.version)}&wait_ms=10000`;
    let r;
    try {
      r = await fetch(url, { cache: 'no-store' });
    } catch (e) {
      runEnded('the inspector is gone');
      return;
    }
    if (r.status === 503) {
      await sleep(250);
      continue;
    }
    if (!r.ok) {
      runEnded(`the inspector answered ${r.status}`);
      return;
    }
    S.version = r.headers.get('X-Bb-Version');
    S.snap = await r.json();
    render();
    if (S.snap.state === 'ended') {
      runEnded('');
      return;
    }
    // A long-poll needs the version; without it, poll at the running pace.
    if (!(S.snap.state === 'halted' || S.snap.state === 'waiting') || !S.version) await sleep(250);
  }
}

// --- Pan, zoom, tooltips, sheet links, the layout's selection.

// Zoom by f about the sheet point (ux, uy), in the sheet's own units (the
// view's centre by default). The point stays where it is on the screen: the
// viewBox is scaled about it, and with the SVG's uniform fit the margins do
// not move.
function zoom(f, ux, uy) {
  const v = S.view;
  if (!v) return;
  const w = Math.min(Math.max(v.w * f, S.full.w / 200), S.full.w * 4);
  const k = w / v.w;
  const x0 = ux === undefined ? v.x + v.w / 2 : ux;
  const y0 = uy === undefined ? v.y + v.h / 2 : uy;
  setView({ x: x0 - (x0 - v.x) * k, y: y0 - (y0 - v.y) * k, w, h: v.h * k });
}

function wire() {
  const c = $('canvas');
  c.addEventListener(
    'wheel',
    (ev) => {
      if (!S.view) return;
      ev.preventDefault();
      // The pointer's sheet point, through the SVG's own screen transform (the
      // canvas fraction is not it when the sheet's aspect leaves margins).
      const svg = c.querySelector('svg');
      const m = svg && svg.getScreenCTM();
      if (!m) return;
      const p = new DOMPoint(ev.clientX, ev.clientY).matrixTransform(m.inverse());
      zoom(ev.deltaY > 0 ? 1.2 : 1 / 1.2, p.x, p.y);
    },
    { passive: false },
  );
  // A press pans once it has moved 3 px; only then is the pointer captured,
  // so a click without a move reaches what it is on (a sheet link, the
  // layout's copper). A press ends wherever its button is released (the
  // window's listeners: before the capture, the release can be outside the
  // canvas), and a move with the button up drops a press whose release
  // was not seen, so no hover ever pans.
  let drag = null;
  c.addEventListener('pointerdown', (ev) => {
    if (!S.view || ev.button !== 0) return;
    drag = { x: ev.clientX, y: ev.clientY, v: { ...S.view }, id: ev.pointerId, moved: false };
    S.dragged = false;
  });
  c.addEventListener('pointermove', (ev) => {
    if (drag && (ev.buttons & 1) === 0) drag = null;
    if (drag) {
      if (!drag.moved && Math.abs(ev.clientX - drag.x) + Math.abs(ev.clientY - drag.y) > 3) {
        drag.moved = true;
        try {
          c.setPointerCapture(drag.id);
        } catch (e) {
          // The pointer is gone; the pan still follows its moves.
        }
      }
      if (drag.moved) {
        const r = c.getBoundingClientRect();
        const k = Math.max(drag.v.w / r.width, drag.v.h / r.height);
        setView({ ...drag.v, x: drag.v.x - (ev.clientX - drag.x) * k, y: drag.v.y - (ev.clientY - drag.y) * k });
        return;
      }
    }
    if (S.cur && S.cur.layout) {
      $('tip').hidden = true;
      if (S.pinned || !S.snap) return;
      const s = selOf(ev.target);
      if (selKey(s) !== selKey(S.sel)) select(s);
      return;
    }
    const g = ev.target.closest && ev.target.closest('g.pin');
    const tip = $('tip');
    const p = g && S.pins.get(g.id);
    if (!p || !S.snap) {
      tip.hidden = true;
      return;
    }
    tip.textContent = pinView(p, idx()).tip.join('\n');
    tip.hidden = false;
    tip.style.left = `${Math.min(ev.clientX + 14, window.innerWidth - 360)}px`;
    tip.style.top = `${Math.min(ev.clientY + 14, window.innerHeight - 160)}px`;
  });
  // Once per press: the click that follows a pan selects nothing.
  const end = (ev) => {
    if (!drag || ev.pointerId !== drag.id) return;
    S.dragged = drag.moved;
    drag = null;
  };
  window.addEventListener('pointerup', end);
  window.addEventListener('pointercancel', end);
  c.addEventListener('lostpointercapture', end);
  c.addEventListener('pointerleave', () => {
    $('tip').hidden = true;
    if (S.cur && S.cur.layout && !S.pinned && S.sel) select(null);
  });
  c.addEventListener('click', (ev) => {
    if (S.dragged) {
      S.dragged = false;
      return;
    }
    if (S.cur && S.cur.layout) {
      // A click holds the selection of what it is on; on the bare board,
      // it clears it.
      const s = selOf(ev.target);
      S.pinned = !!s;
      select(s);
      return;
    }
    const a = ev.target.closest && ev.target.closest('a.sheetlink');
    if (!a) return;
    ev.preventDefault();
    if (S.cur) followSheetLink(S.cur.board, a.getAttribute('data-page'));
  });
  $('side-top').addEventListener('click', () => setSide('top'));
  $('side-bottom').addEventListener('click', () => setSide('bottom'));
  $('mode-status').addEventListener('click', () => setMode('status'));
  $('mode-voltage').addEventListener('click', () => setMode('voltage'));
  $('values').addEventListener('change', () => {
    S.values = $('values').checked;
    if (S.view) setView(S.view);
  });
  $('fit').addEventListener('click', () => S.full && setView({ ...S.full }));
  // The canvas's size decides how much of the view it shows (the 20 mm rule).
  window.addEventListener('resize', () => S.view && setView(S.view));
  $('zoom-in').addEventListener('click', () => zoom(1 / 1.5));
  $('zoom-out').addEventListener('click', () => zoom(1.5));
  $('search').addEventListener('input', () => S.snap && renderNets());
}

async function main() {
  wire();
  let r;
  try {
    r = await fetch('board.json', { cache: 'no-store' });
  } catch (e) {
    runEnded('the inspector is gone');
    return;
  }
  if (!r.ok) {
    runEnded(`board.json: ${r.status}`);
    return;
  }
  S.board = await r.json();
  for (const p of S.board.pins) S.pins.set(p.id, p);
  for (const n of S.board.nets) S.nets.set(n.net, n);
  for (const e of S.board.expect) S.expect.set(e.name, e);
  buildTabs();
  const target = S.board.cpu.target.split(':')[0];
  const first = S.board.boards.find((b) => b.board === target) || S.board.boards[0];
  if (first && first.drawn && first.pages.length) await showSheet(first.board, first.pages[0].sheet);
  else if (first) showTable(first.board);
  await poll();
}

main();
