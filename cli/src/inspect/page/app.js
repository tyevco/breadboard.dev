// The board inspector's page (ADR-017 D12). A client of three resources
// and nothing else: board.json (static), one SVG per sheet (static, with a
// stable id and an empty value slot per pin) and snapshot.json (the state
// now). Every rule lives in bb: this page maps statuses to colours and
// writes text into the slots. Text from the project goes into the DOM
// through textContent only; the SVGs come from bb and contain no script.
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
  cur: null, // {board, sheet} (a page's key in board.json) or {board, table: true}
  view: null, // the viewBox {x, y, w, h}
  full: null, // the sheet's whole viewBox
  ended: false,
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

// What one pin shows (D12): its label, value, level, status and tooltip.
function pinView(p, x) {
  const v = { text: '', uv: null, level: null, status: 'none', marks: [], why: '', tip: [] };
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

function label(slot, p, v) {
  slot.textContent = v.text;
  const glyph = v.text ? GLYPH[v.status] + v.marks.map((m) => MARK[m]).join('') : '';
  if (glyph) {
    const t = document.createElementNS(slot.namespaceURI, 'tspan');
    t.setAttribute('class', 'gl');
    t.textContent = ' ' + glyph;
    slot.appendChild(t);
  }
  slot.setAttribute('class', `pv st-${v.status}`);
  slot.dataset.id = p.id;
  slot.dataset.net = p.net || '';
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
    label(slot, p, pinView(p, x));
  }
}

function setView(v) {
  S.view = v;
  const svg = $('canvas').querySelector('svg');
  if (svg) svg.setAttribute('viewBox', `${v.x} ${v.y} ${v.w} ${v.h}`);
}

// KiCad's page number, for display only (it is free text and may be empty).
function pageLabel(pg) {
  return pg.page === '' ? '(no page number)' : pg.page;
}

// A sheet that cannot be shown: the reason in the canvas, never silence.
function sheetProblem(board, text) {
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
    S.svgs.set(pg.svg, svg);
  }
  // Another sheet was chosen while this one loaded.
  if (!S.cur || S.cur.board !== board || S.cur.sheet !== sheet) return;
  const c = $('canvas');
  c.replaceChildren(svg);
  const vb = svg.viewBox.baseVal;
  S.full = { x: vb.x, y: vb.y, w: vb.width, h: vb.height };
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
    const on = S.cur && b.dataset.board === S.cur.board && (S.cur.table ? b.dataset.table === '1' : b.dataset.sheet === S.cur.sheet);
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
    for (const w of b.warnings) box.appendChild(el('div', 'hint', w));
    tabs.appendChild(box);
  }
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

// --- Pan, zoom, tooltips, sheet links.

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
  let drag = null;
  c.addEventListener('pointerdown', (ev) => {
    if (!S.view || ev.button !== 0) return;
    drag = { x: ev.clientX, y: ev.clientY, v: { ...S.view } };
    c.setPointerCapture(ev.pointerId);
  });
  c.addEventListener('pointermove', (ev) => {
    if (drag) {
      const r = c.getBoundingClientRect();
      const k = Math.max(drag.v.w / r.width, drag.v.h / r.height);
      setView({ ...drag.v, x: drag.v.x - (ev.clientX - drag.x) * k, y: drag.v.y - (ev.clientY - drag.y) * k });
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
  const end = () => {
    drag = null;
  };
  c.addEventListener('pointerup', end);
  c.addEventListener('pointercancel', end);
  c.addEventListener('pointerleave', () => {
    $('tip').hidden = true;
  });
  c.addEventListener('click', (ev) => {
    const a = ev.target.closest && ev.target.closest('a.sheetlink');
    if (!a) return;
    ev.preventDefault();
    if (S.cur) followSheetLink(S.cur.board, a.getAttribute('data-page'));
  });
  $('fit').addEventListener('click', () => S.full && setView({ ...S.full }));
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
