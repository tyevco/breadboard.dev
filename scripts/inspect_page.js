// The board inspector's page check in headless Chromium (ADR-017 G5).
//
//   node scripts/inspect_page.js <url> <dir> <tag> [--screens <dir>] [--dsf <n>]
//
// Called from GDB's `shell` while GDB holds the CPU (scripts/inspect_test.py
// test). It loads the page bb serves at <url>, waits until the page shows a
// settled snapshot, and checks it against the snapshot and board.json it
// fetches itself from the same server:
//
// - the page's `gen` is the snapshot's;
// - every pin of board.json is drawn exactly once on its board's sheets
//   (one `g.pin`), every visible pin has exactly one value slot and a
//   hidden one none, and each slot's data-uv, data-level and data-status
//   equal what the snapshot gives that pin (its net's value or level, the
//   kernel's level for a CPU pin, an open fault's own node; the status by
//   the order out, in, none of the net's and the pin's own);
// - every slot shows a value or states why it has none, and every pin on
//   an analog net in the scope has a value;
// - on every page, no two non-empty slots overlap;
// - each status's computed colour equals the legend's swatch;
// - the layout (ADR-017 Amendment 3), on every board that has one drawn,
//   from the front and the back, in status and in voltage mode: every pad
//   of a part pin shows the same text, value, level, status, marks and
//   reason as that pin's label on its sheet; every pad and every other
//   copper item (track, via, zone, copper graphic) carries the paint class
//   the snapshot gives it (status: its net's, or its pin's merged with its
//   net's; voltage: the bin of its value on the 13-step ramp whose top is
//   the board's highest value rounded up to 0.5 V, grey without a value)
//   and the legend's colour for it (copper with no status a neutral tone:
//   the front's, the back's or the inner layers', by its layer, or for a
//   via or a pad on more than one copper layer by the nearest of them
//   shown, never the status colours, and the status legend shows the three
//   tones in place of the sheets' grey); the legend's ticks; no value text
//   when the canvas shows more than 20 mm across (measured here from the
//   SVG's box and screen matrix, and the page's own width hook equal to
//   it), values at 20 mm or less and with the values switch; the back view
//   mirrored (every pad's screen matrix reflects), the front not, and every
//   value text and reference upright and unmirrored on both; values only on
//   the nearest copper layer shown (F.Cu from the front, B.Cu from the
//   back, by the drawing order and the page's own mark), every value as
//   drawn within its pad's width along its line, and no two values
//   overlapping; the layer switches (the inner layers start off; the
//   facing layer switched off hides its group alone while every via and
//   every pad on more than one layer stays, in the tone of the nearest of
//   its layers shown and with its value on the nearest layer; an inner
//   layer switched on shows its group alone); a hover highlights exactly
//   the pad's net and fills the side panel, and a click holds it (then the
//   layout is left, with the net held, for the first sheet); the
//   detail screenshots of U2 and D101 taken on the board that has them;
// - the digital-only hatch, on a second page fed board.json and
//   snapshot.json with two analog nets made digital-only (one at 0, one at
//   1; E1's runs have no digital-only net): their pads and copper in
//   voltage mode take the hatch of their level, painted with the page's
//   pattern, and the legend shows both hatches;
// - no console error, no page error, no request to another origin.
//
// The sheets are checked on the page as it opens and the layout on a second
// page of the same browser context, at the same time: two copies of the page
// on the same halted snapshot, which share no state (the page keeps none in
// storage). The layout's page takes the path of one page that checks the
// sheets and then the layout: it shows the last sheet, enters the layout from
// there and, after the click that holds a net, leaves the layout with the net
// held for the first sheet (leaving clears the selection), waiting until that
// sheet shows and has settled and the tasks queued on the way have run, so
// that an error on the way, synchronous or not, is a problem. The pages' reads
// run beside the sheets, and so do the checks made on them at once; each
// layout view's checks of its pads, its copper items and the legend, made here
// in node, wait for the sheets (a pad is compared with its pin's label on its
// sheet), in their place in the layout's order. The problems and screenshots
// are listed in the order of the one page's check: the sheets', the layout's,
// the hatch's, the mode's, then the leaving's. The hatch and mode pages open
// after the layout's page has closed (the server's MAX_HANDLERS). No step
// waits a fixed time: a wheel resolves once the page's wheel handler (a
// blocking one, it prevents the default) has run, and the pointer's leaving is
// waited for by its effect (no highlight, no tooltip).
//
// It writes <dir>/<tag>.page.json ({ok, problems: [...], counts, pcb, hatch}) and,
// with --screens, PNGs at deviceScaleFactor --dsf (default 2): the page as
// it opens, then every sheet with a pin on a net that an expectation reads
// (`<tag>-<board>-<page>.png`), then each layout whole from the front and
// the back in both modes (`<tag>-pcb-<board>-<side>-<mode>.png`) and a
// detail of the LED rail's load switch U2 and of D101 from the front in
// both modes (`<tag>-pcb-<board>-top-<mode>-<ref>.png`), and each side in
// status mode with its facing copper layer switched off
// (`<tag>-pcb-<board>-<side>-status-FCu-off.png`, `-BCu-off`). `pcb` is, per
// board, side and mode, every net's pads and copper with their paint
// classes, and the scale's top, for the gate's own checks. It exits 0 even
// when a check fails (GDB's `shell` cannot stop a batch session); the gate
// reads the JSON.
'use strict';

const fs = require('fs');
const path = require('path');
const { chromium } = require('playwright');

const args = process.argv.slice(2);
const opt = (name, dflt) => {
  const i = args.indexOf(name);
  if (i < 0) return dflt;
  const v = args[i + 1];
  args.splice(i, 2);
  return v;
};
const screens = opt('--screens', null);
const dsf = Number(opt('--dsf', '2'));
const [url, outDir, tag] = args;

const problems = [];
const bad = (m) => problems.push(m);
// The values hit-tested by coverCheck, and those under a pad of their own pin.
const hits = { hit: 0, samePin: 0 };

// page.evaluate(fn) for a large result (thousands of objects): the result
// crosses as one JSON string, parsed here, faster than through Playwright's
// own serializer. The same reads in the same single evaluate, and the same
// values: what JSON cannot write (NaN, an infinity, -0 and undefined)
// crosses as a tagged object and is put back in place.
async function evalJson(page, fn) {
  const enc = (k, v) => {
    if (v === undefined) return { '\u0000bb': 'undefined' };
    if (typeof v === 'number' && (!Number.isFinite(v) || Object.is(v, -0))) return { '\u0000bb': Object.is(v, -0) ? '-0' : String(v) };
    return v;
  };
  const s = await page.evaluate(`JSON.stringify((${fn.toString()})(), ${enc.toString()})`);
  const back = { undefined, NaN, Infinity, '-Infinity': -Infinity, '-0': -0 };
  const dec = (v) => {
    if (v === null || typeof v !== 'object') return v;
    const keys = Object.keys(v);
    if (!Array.isArray(v) && keys.length === 1 && keys[0] === '\u0000bb') return back[v['\u0000bb']];
    for (const k of keys) v[k] = dec(v[k]);
    return v;
  };
  return dec(JSON.parse(s));
}

function rank(s) {
  return s === 'out' ? 2 : s === 'in' ? 1 : 0;
}

// The layout's voltage scale (Amendment 3): the board's highest analog
// value now, rounded up to 0.5 V (at least 0.5 V), and a value's bin.
function scaleTop(board, nets, snap) {
  let hi = 0;
  for (const v of snap.nets) {
    const n = nets.get(v.net);
    if (n && n.board === board && n.scope === 'analog' && v.uv !== null && v.uv > hi) hi = v.uv;
  }
  return Math.max(1, Math.ceil(hi / 500000)) * 500000;
}

function bin(uv, top) {
  return uv <= 0 ? 0 : Math.min(12, Math.floor((uv * 13) / top));
}

// The paint class of a value {uv, level, status} in a mode.
function paintOf(e, mode, top) {
  if (mode === 'status') return `st-${e.status}`;
  if (e.uv !== null) return `vb-${bin(e.uv, top)}`;
  if (e.level !== null) return `vd-${e.level}`;
  return 'vn';
}

// What the snapshot gives a net's copper: its value, level and status.
function netExpected(name, nets, snap) {
  const e = { uv: null, level: null, status: 'none' };
  const n = name ? nets.get(name) : null;
  if (!n) return e;
  const v = (snap.nets || []).find((x) => x.net === n.net);
  if (n.scope === 'ground') e.uv = 0;
  else if (n.scope === 'analog' && v && v.uv !== null) e.uv = v.uv;
  else if (n.scope === 'digital_only' && v && v.level !== null) e.level = v.level;
  const st = (snap.status || []).find((x) => x.net === n.net);
  if (st) e.status = st.status;
  return e;
}

// Show a board's sheet `pg` (board.json's pages[] entry) by its tab, and wait
// until the page shows it, labelled from the snapshot of `gen`, and has
// settled. A page is chosen by its key (pages[].sheet); the drawing it shows
// carries KiCad's page number.
async function showSheetTab(page, board, pg, gen) {
  await page.click(`button.tab[data-board="${board}"][data-sheet="${pg.sheet}"]`);
  await page.waitForFunction(
    ([pgn, g]) => {
      const s = document.querySelector('#canvas svg');
      return s && s.dataset.page === pgn && document.body.dataset.gen === g && document.body.dataset.settled === '1';
    },
    [pg.page, String(gen)],
    { timeout: 15000 },
  );
}

// Resolves once the page's tasks queued so far have run (a frame, then a timer
// queued after theirs), so that an error they raise has reached the page's
// listeners: for a page about to close.
const tasksRun = (page) => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => setTimeout(r, 0))));

// A check ended by an error, as a problem.
const failed = (e) => `page check: ${e && e.stack ? e.stack.split('\n')[0] : e}`;

// Wait until the page shows a board's layout from `side` in `mode`,
// labelled from the snapshot of `gen`.
async function showLayout(page, board, side, mode, gen) {
  if ((await page.evaluate(() => document.body.dataset.view)) !== 'layout') {
    await page.click(`button.tab[data-board="${board}"][data-layout="1"]`);
  }
  await page.click(`#side-${side}`);
  await page.click(`#mode-${mode}`);
  await page.waitForFunction(
    ([sd, md, g]) => {
      const b = document.body.dataset;
      const s = document.querySelector('#canvas svg.pcb');
      return b.view === 'layout' && b.pcbSide === sd && b.pcbMode === md && b.settled === '1' && s && s.dataset.side === sd && s.getAttribute('data-labelled') === `${g} ${md}`;
    },
    [side, mode, String(gen)],
    { timeout: 30000 },
  );
  await page.click('#fit');
}

// The width the canvas shows of the layout, in mm, measured here: the SVG's
// box on the screen over its screen matrix's scale (px per mm), whatever
// the view box's own aspect. The page's hook (data-view-w) must agree.
async function viewWidth(page) {
  return page.evaluate(() => {
    const svg = document.querySelector('#canvas svg.pcb');
    const m = svg && svg.getScreenCTM();
    if (!m || !m.a) return { w: NaN, hook: NaN };
    return { w: svg.getBoundingClientRect().width / Math.abs(m.a), hook: Number(document.getElementById('canvas').dataset.viewW) };
  });
}

// The layout's width on the canvas in mm (measured, and the page's hook);
// the nearest copper layer shown (the last drawn whose group is displayed:
// the renderer's drawing order) and the group the page marks for values
// (pv-layer); whether the filled value slots on that layer are displayed
// (true: all, false: none, else how many; null: there are none), a slot
// being on it when its pad is in its group or its pad's span (data-span)
// holds it; and how many filled slots of any other layer are displayed
// (none may be: a far value never stands over a near pad). Displayed is
// measured up the tree (a hidden group hides its children). And each
// displayed value whose centre is on the canvas is hit-tested there: the
// item under the pointer must be its own pad (its text or its copper), so
// that no via, track or other pad stands over a value shown (`hit`
// values tested, `covered` not their pad's, `coverEx` the first few;
// `samePin` under another pad of the same footprint and number, which
// shows the same value and is no fault).
async function valuesShown(page) {
  const { w, hook } = await viewWidth(page);
  const r = await page.evaluate(() => {
    const svg = document.querySelector('#canvas svg.pcb');
    const vis = (x) => {
      for (let e = x; e && e !== svg.parentNode; e = e.parentNode) if (getComputedStyle(e).display === 'none') return false;
      return true;
    };
    const cu = [...svg.querySelectorAll('g.layer')].filter((g) => (g.getAttribute('data-layer') || '').endsWith('.Cu') && vis(g));
    const near = cu.length ? cu[cu.length - 1].getAttribute('data-layer') : null;
    const pvl = svg.querySelector('g.layer.pv-layer');
    const out = { near, pvLayer: pvl ? pvl.getAttribute('data-layer') : null, n: 0, shown: 0, far: 0, spanShown: 0, hit: 0, covered: 0, coverEx: [], samePin: 0 };
    const cv = document.getElementById('canvas').getBoundingClientRect();
    for (const t of svg.querySelectorAll('g.pad text.pv')) {
      if (!t.textContent) continue;
      const g = t.closest('g.pad');
      const sp = g.getAttribute('data-span');
      const onNear = sp ? sp.split(' ').includes(near) : t.closest('g.layer').getAttribute('data-layer') === near;
      const v = vis(t);
      if (v) {
        const r = t.getBoundingClientRect();
        const [x, y] = [(r.left + r.right) / 2, (r.top + r.bottom) / 2];
        if (x > cv.left && x < cv.right && y > cv.top && y < cv.bottom) {
          out.hit += 1;
          const e = document.elementFromPoint(x, y);
          const h = e && e.closest('g.pad');
          // Another pad of the same footprint and number (a mounting hole's
          // ring of stitching pads under its large pad) is the same pin
          // with the same value: counted, not a fault.
          if (h && h !== g && h.dataset.ref === g.dataset.ref && h.dataset.pad === g.dataset.pad) out.samePin += 1;
          else if (h !== g) {
            out.covered += 1;
            if (out.coverEx.length < 5) out.coverEx.push(`${g.id} under ${e ? `${e.tagName.toLowerCase()}.${e.getAttribute('class') || ''}${h ? ` of ${h.id}` : ''}` : 'nothing'}`);
          }
        }
      }
      if (onNear) {
        out.n += 1;
        if (v) {
          out.shown += 1;
          if (sp) out.spanShown += 1;
        }
      } else if (v) out.far += 1;
    }
    return out;
  });
  const shown = r.n === 0 ? null : r.shown === r.n ? true : r.shown === 0 ? false : `${r.shown} of ${r.n}`;
  return { w, hook, shown, far: r.far, near: r.near, pvLayer: r.pvLayer, spanShown: r.spanShown, hit: r.hit, covered: r.covered, coverEx: r.coverEx, samePin: r.samePin };
}

// No value shown stands under another item (valuesShown's hit test). `bad`
// takes a problem (the layout's, in its task's order).
function coverCheck(v, where, bad) {
  hits.hit += v.hit;
  hits.samePin += v.samePin;
  if (v.covered) bad(`${where}: ${v.covered} of ${v.hit} values shown are under another item: ${v.coverEx.join('; ')}`);
}

// The display of the layout's groups and of the items that span layers:
// {groups: {layer: displayed}, span: [{id, span, shown, tone}], cu: [...]}.
// `tone` is the computed paint of a spanning item's copper (a via's fill,
// a pad's copper's) and `cls` its classes.
async function layerState(page) {
  return evalJson(page, () => {
    const svg = document.querySelector('#canvas svg.pcb');
    const vis = (x) => {
      for (let e = x; e && e !== svg.parentNode; e = e.parentNode) if (getComputedStyle(e).display === 'none') return false;
      return true;
    };
    const groups = {};
    for (const g of svg.querySelectorAll('g.layer')) groups[g.getAttribute('data-layer')] = vis(g);
    const span = [];
    for (const e of svg.querySelectorAll('[data-span]')) {
      const cu = e.matches('g.pad') ? e.querySelector('.cu') : e.querySelector('.via');
      span.push({
        id: e.id || `via ${span.length}`,
        via: !e.matches('g.pad'),
        span: e.getAttribute('data-span').split(' '),
        shown: vis(e),
        cls: cu ? (cu.getAttribute('class') || '').split(' ') : [],
        tone: cu ? getComputedStyle(cu).fill : null,
      });
    }
    const switches = {};
    for (const i of document.querySelectorAll('#layers input[data-layer]')) switches[i.dataset.layer] = i.checked;
    return { groups, span, switches };
  });
}

// G5, the layer switches (Amendment 3), in status mode with the values on:
// the inner layers start off and the other switches on; switching the
// facing copper layer off (F.Cu from the front, B.Cu from the back) hides
// that layer's group alone, and every via and every pad on more than one
// copper layer stays drawn while a layer of its span is shown, in the tone
// of the nearest of them, with its value when that is the nearest copper
// layer shown; switching an inner layer on shows that layer's groups
// alone; with the facing layer off and that inner layer on, the inner layer
// is the nearest shown: every item that spans it is drawn in the inner
// tone, the values are those of that layer (the pads that span it) and no
// other. Every switch is put back. `shot`, with --screens, takes a
// screenshot with the facing layer off; `bad` takes a problem.
async function layerSwitches(page, b, side, where, legend, shot, bad) {
  const cuNames = b.pcb.layers;
  const facing = side === 'top' ? 'F.Cu' : 'B.Cu';
  const other = side === 'top' ? 'B.Cu' : 'F.Cu';
  const s0 = await layerState(page);
  for (const n of [...cuNames, 'Fab', 'refs']) {
    const want = !(n.endsWith('.Cu') && n !== 'F.Cu' && n !== 'B.Cu');
    if (s0.switches[n] !== want) bad(`${where}: the ${n} switch starts ${s0.switches[n] ? 'on' : 'off'}`);
  }
  if (!s0.span.length || !s0.span.some((x) => x.via)) bad(`${where}: no via or pad spans copper layers`);
  // The nearest of an item's layers shown, by the drawing order of the groups.
  const order = Object.keys(s0.groups).filter((n) => n.endsWith('.Cu'));
  const tone = (n) => (n === 'F.Cu' ? legend.front : n === 'B.Cu' ? legend.back : legend.inner);
  // Returns the layers whose tone was checked on at least one item.
  const spanCheck = (st, label) => {
    const shownCu = order.filter((n) => st.groups[n]);
    let wrong = 0;
    const toned = new Set();
    for (const x of st.span) {
      let on = '';
      for (const n of shownCu) if (x.span.includes(n)) on = n;
      const tag = `${label}: ${x.id} on ${x.span.join(' ')}`;
      if (x.shown !== (on !== '')) {
        if (wrong++ < 5) bad(`${where}: ${tag}: ${x.shown ? 'shown' : 'hidden'} with ${shownCu.join(', ')} shown`);
      } else if (on && x.cls.includes('st-none')) {
        toned.add(on);
        if (x.tone !== tone(on) && wrong++ < 5) bad(`${where}: ${tag}: drawn in ${x.tone}, not ${on}'s copper tone ${tone(on)}`);
      }
    }
    if (wrong > 5) bad(`${where}: ${label}: and ${wrong - 5} more`);
    return toned;
  };
  spanCheck(s0, 'default switches');
  const sw = (n) => page.click(`#layers input[data-layer="${n}"]`);
  // The facing layer off (a screenshot of the whole board so, then the
  // values on).
  await sw(facing);
  if (shot) await shot(`${facing.replace('.', '')}-off`);
  await page.click('#values');
  const s1 = await layerState(page);
  for (const [n, d] of Object.entries(s0.groups)) {
    const want = n === facing ? false : d;
    if (s1.groups[n] !== want) bad(`${where}: ${facing} off: the group ${n} is ${s1.groups[n] ? 'shown' : 'hidden'}`);
  }
  spanCheck(s1, `${facing} off`);
  const vias = s1.span.filter((x) => x.via);
  const pads = s1.span.filter((x) => !x.via);
  if (vias.some((x) => !x.shown) || pads.some((x) => x.span.includes(other) && !x.shown)) {
    bad(`${where}: ${facing} off: ${vias.filter((x) => x.shown).length} of ${vias.length} vias and ${pads.filter((x) => x.shown).length} of ${pads.length} pads on more than one layer shown`);
  }
  const v = await valuesShown(page);
  if (v.near !== other || v.pvLayer !== other) bad(`${where}: ${facing} off: the nearest copper layer shown is ${v.near}, the values' ${v.pvLayer} (want ${other})`);
  if (v.shown !== true || v.far) bad(`${where}: ${facing} off: the values of ${v.near} shown: ${v.shown}, ${v.far} of a farther layer`);
  if (pads.some((x) => x.span.includes(other)) && !v.spanShown) bad(`${where}: ${facing} off: no value of a pad on more than one layer shown`);
  coverCheck(v, `${where}: ${facing} off`, bad);
  await sw(facing);
  // An inner layer on: its group alone appears.
  const inner = cuNames.find((n) => n !== 'F.Cu' && n !== 'B.Cu');
  if (inner) {
    await sw(inner);
    const s2 = await layerState(page);
    for (const [n, d] of Object.entries(s0.groups)) {
      const want = n === inner ? true : d;
      if (s2.groups[n] !== want) bad(`${where}: ${inner} on: the group ${n} is ${s2.groups[n] ? 'shown' : 'hidden'}`);
    }
    spanCheck(s2, `${inner} on`);
    const v2 = await valuesShown(page);
    if (v2.near !== facing || v2.pvLayer !== facing || v2.far) bad(`${where}: ${inner} on: the values' layer ${v2.pvLayer}, nearest ${v2.near}, ${v2.far} of a farther layer`);
    coverCheck(v2, `${where}: ${inner} on`, bad);
    // The facing layer off as well: the inner layer is the nearest shown.
    await sw(facing);
    const s4 = await layerState(page);
    const label4 = `${facing} off, ${inner} on`;
    for (const [n, d] of Object.entries(s0.groups)) {
      const want = n === facing ? false : n === inner ? true : d;
      if (s4.groups[n] !== want) bad(`${where}: ${label4}: the group ${n} is ${s4.groups[n] ? 'shown' : 'hidden'}`);
    }
    const toned = spanCheck(s4, label4);
    const across = s4.span.filter((x) => x.span.includes(inner));
    if (across.some((x) => !x.shown)) bad(`${where}: ${label4}: ${across.filter((x) => !x.shown).length} of ${across.length} items on ${inner} hidden`);
    if (across.length && !toned.has(inner)) bad(`${where}: ${label4}: no item drawn in ${inner}'s tone was checked`);
    const v4 = await valuesShown(page);
    if (v4.near !== inner || v4.pvLayer !== inner) bad(`${where}: ${label4}: the nearest copper layer shown is ${v4.near}, the values' ${v4.pvLayer} (want ${inner})`);
    if (v4.shown !== true || v4.far) bad(`${where}: ${label4}: the values of ${v4.near} shown: ${v4.shown}, ${v4.far} of a farther layer`);
    if (across.some((x) => !x.via) && !v4.spanShown) bad(`${where}: ${label4}: no value of a pad on ${inner} shown`);
    coverCheck(v4, `${where}: ${label4}`, bad);
    await sw(facing);
    await sw(inner);
  }
  await page.click('#values');
  const s3 = await layerState(page);
  if (JSON.stringify(s3) !== JSON.stringify(s0)) bad(`${where}: the layer switches are not as they were`);
}

// Pan the pads of `ref` to the canvas's centre with a drag, then zoom there
// with the wheel until the view is at most `mm` across; the pointer then
// leaves the canvas, and the check waits until the highlight it left has gone
// (no highlight in the picture). A wheel resolves once the page's handler has
// zoomed, so the width read after it is the new one.
async function zoomTo(page, ref, mm) {
  await page.click('#fit');
  const box = await page.evaluate((r) => {
    let l = Infinity;
    let t = Infinity;
    let rt = -Infinity;
    let b = -Infinity;
    for (const g of document.querySelectorAll(`#canvas svg.pcb g.pad[data-ref="${r}"]`)) {
      const c = g.getBoundingClientRect();
      l = Math.min(l, c.left);
      t = Math.min(t, c.top);
      rt = Math.max(rt, c.right);
      b = Math.max(b, c.bottom);
    }
    const cv = document.getElementById('canvas').getBoundingClientRect();
    return l < rt ? { x: (l + rt) / 2, y: (t + b) / 2, cv: [cv.left, cv.top, cv.width, cv.height] } : null;
  }, ref);
  if (!box) return false;
  const mid = [box.cv[0] + box.cv[2] / 2, box.cv[1] + box.cv[3] / 2];
  // A press that does not move is a click, which would select the pad.
  if (Math.abs(box.x - mid[0]) + Math.abs(box.y - mid[1]) > 8) {
    await page.mouse.move(box.x, box.y);
    await page.mouse.down();
    await page.mouse.move(mid[0], mid[1], { steps: 8 });
    await page.mouse.up();
  }
  await page.mouse.move(mid[0], mid[1]);
  for (let i = 0; i < 60; i += 1) {
    const { w } = await viewWidth(page);
    if (w <= mm) break;
    await page.mouse.wheel(0, -100);
  }
  await page.mouse.move(5, 5);
  await page.waitForFunction(() => !document.querySelector('#canvas svg.pcb.hl-on, #canvas svg.pcb .hl'), null, { timeout: 15000 });
  return true;
}

// G5, the digital-only hatch (Amendment 3, voltage mode). E1's bench puts
// every bound net in its analog scope, so no net of these runs is
// digital-only (ADR-014 D4). A second page is fed board.json and
// snapshot.json with two of the board's analog nets made digital-only,
// the first two by name that have pads and tracks on the layout, the first
// at level 0 and the second at 1 (Playwright's routes; the run and its
// outputs are untouched). From the front in voltage mode, every pad and
// copper item of those nets must take the hatch of its level (a CPU pin's
// pad the kernel's level, as on its sheet), paint with the pattern
// bb-hatch-<level> that the page adds to the SVG, at least one item of
// each level must be drawn, and the legend must show both hatches.
async function hatchCheck(ctx, url, b, board, snap, gen) {
  const where = `${b.board} layout top voltage, digital-only nets`;
  const view = b.pcb.views.find((v) => v.side === 'top');
  const text = await (await fetch(url + view.svg)).text();
  const unesc = (x) => x.replace(/&quot;/g, '"').replace(/&#39;/g, "'").replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&amp;/g, '&');
  const count = (re) => {
    const m = new Map();
    for (const x of text.matchAll(re)) m.set(unesc(x[1]), (m.get(unesc(x[1])) || 0) + 1);
    return m;
  };
  const padNets = count(/<g class="pad" [^>]*data-net="([^"]+)"/g);
  const trkNets = count(/<path class="trk" data-net="([^"]+)"/g);
  const chosen = board.nets
    .filter((n) => n.board === b.board && n.scope === 'analog' && padNets.get(n.net) && trkNets.get(n.net))
    .map((n) => n.net)
    .sort()
    .slice(0, 2);
  if (chosen.length < 2) return bad(`${where}: fewer than two analog nets with pads and tracks: ${chosen.join(', ')}`);
  const level = new Map(chosen.map((n, i) => [n, i]));
  const board2 = JSON.parse(JSON.stringify(board));
  for (const n of board2.nets) if (level.has(n.net)) n.scope = 'digital_only';
  const snap2 = JSON.parse(JSON.stringify(snap));
  for (const [n, l] of level) {
    let e = snap2.nets.find((x) => x.net === n);
    if (!e) {
      e = { net: n };
      snap2.nets.push(e);
    }
    e.uv = null;
    e.level = l;
  }
  const page = await ctx.newPage();
  page.on('console', (m) => {
    if (m.type() === 'error') bad(`${where}: console error: ${m.text()}`);
  });
  page.on('pageerror', (e) => bad(`${where}: page error: ${e}`));
  // The server's answer with its body edited (its own status and headers,
  // the length aside).
  const feed = (edit) => async (route) => {
    try {
      const r = await route.fetch();
      const headers = r.headers();
      delete headers['content-length'];
      const body = r.status() === 200 ? JSON.stringify(edit(JSON.parse(await r.text()))) : await r.body();
      await route.fulfill({ status: r.status(), headers, body });
    } catch (e) {
      // The page closed while a long-poll was held.
    }
  };
  await page.route((u) => u.pathname.endsWith('/board.json'), feed(() => board2));
  // Every snapshot the page polls, with the two nets' values replaced.
  await page.route(
    (u) => u.pathname.endsWith('/snapshot.json'),
    feed((j) => {
      for (const [n, l] of level) {
        let e = j.nets.find((x) => x.net === n);
        if (!e) {
          e = { net: n };
          j.nets.push(e);
        }
        e.uv = null;
        e.level = l;
      }
      return j;
    }),
  );
  try {
    await page.goto(url);
    await page.waitForSelector('body[data-settled="1"]', { timeout: 15000 });
    await showLayout(page, b.board, 'top', 'voltage', gen);
    const got = await page.evaluate((names) => {
      const svg = document.querySelector('#canvas svg.pcb');
      const out = { patterns: [0, 1].map((k) => !!svg.querySelector(`pattern#bb-hatch-${k}`)), pads: [], copper: [] };
      for (const g of svg.querySelectorAll('g.pad')) {
        if (!names.includes(g.getAttribute('data-net'))) continue;
        const cu = g.querySelector('.cu');
        if (!cu) continue;
        out.pads.push({ id: g.id, pin: g.getAttribute('data-pin') || '', net: g.getAttribute('data-net'), cls: (cu.getAttribute('class') || '').split(' '), paint: getComputedStyle(cu).fill });
      }
      for (const e of svg.querySelectorAll('.zone, .trk, .via, .cug')) {
        if (!names.includes(e.getAttribute('data-net'))) continue;
        const cug = e.classList.contains('cug');
        const filled = cug ? e.getAttribute('fill') !== 'none' && e.tagName.toLowerCase() !== 'line' : !e.classList.contains('trk');
        out.copper.push({ net: e.getAttribute('data-net'), cls: (e.getAttribute('class') || '').split(' '), paint: getComputedStyle(e)[filled ? 'fill' : 'stroke'] });
      }
      const sw = (k) => {
        const e = document.querySelector(`#legend-v .sw.vd-${k}`);
        return !!e && !document.getElementById('legend-v').hidden && getComputedStyle(e.closest('.item')).display !== 'none' && getComputedStyle(e).backgroundImage.includes('gradient');
      };
      out.legend = [sw(0), sw(1)];
      return out;
    }, chosen);
    if (!got.patterns.every(Boolean)) bad(`${where}: the hatch patterns in the SVG: ${got.patterns}`);
    if (!got.legend.every(Boolean)) bad(`${where}: the legend's hatches shown: ${got.legend}`);
    const nets2 = new Map(board2.nets.map((n) => [n.net, n]));
    const pins2 = new Map(board2.pins.map((p) => [p.id, p]));
    const top = scaleTop(b.board, nets2, snap2);
    const seen = [0, 0];
    let wrong = 0;
    const one = (what, cls, paint, e) => {
      const want = paintOf(e, 'voltage', top);
      const ok = want.startsWith('vd-') && cls.includes(want) && paint.includes(`bb-hatch-${want.slice(3)}`);
      if (ok) seen[Number(want.slice(3))] += 1;
      else if (wrong++ < 5) bad(`${where}: ${what}: ${cls.join(' ')} in ${paint}, want ${want} with its hatch`);
    };
    for (const pd of got.pads) {
      const p = pd.pin ? pins2.get(pd.pin) : null;
      one(`pad ${pd.id}`, pd.cls, pd.paint, p ? expected(p, nets2, snap2) : netExpected(pd.net, nets2, snap2));
    }
    for (const c of got.copper) one(`a ${c.cls[0]} of ${c.net}`, c.cls, c.paint, netExpected(c.net, nets2, snap2));
    if (wrong > 5) bad(`${where}: and ${wrong - 5} more`);
    if (!seen[0] || !seen[1]) bad(`${where}: ${seen[0]} items in the hatch of 0 and ${seen[1]} in the hatch of 1 (${chosen.join(', ')})`);
    return { nets: chosen, hatched: seen[0] + seen[1], pads: got.pads.length, copper: got.copper.length };
  } finally {
    await page.close();
  }
}

// A mode chosen while the layout loads (Amendment 3, G5): entered from a
// sheet with its drawing's request held by the route until the press, the
// Voltage button is pressed while the layout's tools are shown and no
// layout is on the canvas yet. When the drawing arrives it is painted in
// voltage mode, and the page's chrome says so too: the mode hook, the
// pressed button and the voltage legend. Returns true when the race was
// run.
async function modeRace(ctx, url, b, gen) {
  const where = `${b.board} layout: a mode chosen while it loads`;
  const view = b.pcb.views.find((v) => v.side === 'top');
  const page = await ctx.newPage();
  page.on('console', (m) => {
    if (m.type() === 'error') bad(`${where}: console error: ${m.text()}`);
  });
  page.on('pageerror', (e) => bad(`${where}: page error: ${e}`));
  // The route holds the drawing's request until Voltage has been pressed:
  // `requested` resolves when the request is held, `release` lets it go.
  let held = 0;
  let onRequest;
  const requested = new Promise((r) => (onRequest = r));
  let release;
  const released = new Promise((r) => (release = r));
  await page.route(
    (u) => u.pathname.endsWith(`/${view.svg}`),
    async (route) => {
      held += 1;
      onRequest();
      await released;
      try {
        await route.continue();
      } catch (e) {
        // The page closed first.
      }
    },
  );
  try {
    await page.goto(url);
    await page.waitForSelector('body[data-settled="1"]', { timeout: 15000 });
    if ((await page.evaluate(() => document.body.dataset.view)) === 'layout') {
      bad(`${where}: the page starts on a layout`);
      return false;
    }
    await page.click(`button.tab[data-board="${b.board}"][data-layout="1"]`);
    await page.waitForFunction(() => !document.getElementById('pcb-tools').hidden, null, { timeout: 5000 });
    // The drawing's request is held (without one in 15 s, the check goes on
    // and fails: no drawing comes, or no request was held).
    let timer;
    await Promise.race([requested, new Promise((r) => (timer = setTimeout(r, 15000)))]);
    clearTimeout(timer);
    const loading = await page.evaluate(() => !document.querySelector('#canvas svg.pcb'));
    await page.click('#mode-voltage');
    // The click has resolved, so its handler has run while the drawing was
    // held: let the drawing come.
    release();
    await page.waitForFunction(
      (g) => {
        const s = document.querySelector('#canvas svg.pcb');
        return document.body.dataset.settled === '1' && s && s.getAttribute('data-labelled') === `${g} voltage`;
      },
      String(gen),
      { timeout: 30000 },
    );
    const got = await page.evaluate(() => ({
      mode: document.body.dataset.pcbMode,
      status: document.getElementById('mode-status').getAttribute('aria-pressed'),
      voltage: document.getElementById('mode-voltage').getAttribute('aria-pressed'),
      legendS: !document.getElementById('legend').hidden,
      legendV: !document.getElementById('legend-v').hidden,
    }));
    if (!loading || held !== 1) {
      bad(`${where}: the race was not run (a layout on the canvas: ${!loading}, ${held} requests held)`);
      return false;
    }
    if (got.mode !== 'voltage' || got.status !== 'false' || got.voltage !== 'true' || got.legendS || !got.legendV) {
      bad(`${where}: painted in voltage mode, but the chrome shows ${JSON.stringify(got)}`);
    }
    return true;
  } finally {
    release();
    await page.close();
  }
}

// What the snapshot gives one pin: {uv, level, status}, by D8 and D11.
function expected(p, nets, snap) {
  const by = (arr, key) => new Map((arr || []).map((x) => [x[key], x]));
  const nv = by(snap.nets, 'net');
  const kv = by(snap.kernel_nets, 'kernel');
  const pv = by(snap.pin_values, 'id');
  const st = by(snap.status, 'net');
  const ps = by(snap.pin_status, 'id');
  const e = { uv: null, level: null, status: 'none' };
  const n = p.net ? nets.get(p.net) : null;
  if (p.fault) {
    const v = pv.get(p.id);
    if (v && v.uv !== null) e.uv = v.uv;
  } else if (n) {
    const v = nv.get(n.net);
    if (n.scope === 'ground') e.uv = 0;
    else if (n.scope === 'analog' && v && v.uv !== null) e.uv = v.uv;
    else if (n.scope === 'digital_only' && v && v.level !== null) e.level = v.level;
  }
  if (p.kernel) {
    const v = kv.get(p.kernel);
    if (v && v.level !== null) e.level = v.level;
  }
  const a = p.fault ? null : st.get(p.net);
  const b = ps.get(p.id);
  for (const x of [a, b]) if (x && rank(x.status) > rank(e.status)) e.status = x.status;
  return e;
}

(async () => {
  fs.mkdirSync(outDir, { recursive: true });
  if (screens) fs.mkdirSync(screens, { recursive: true });
  const origin = new URL(url).origin;
  const browser = await chromium.launch();
  const counts = { pins: 0, slots: 0, filled: 0, why: 0, pages: 0, overlaps: 0, screens: [], pads: 0, copper: 0, views: 0, fitted: 0, switches: 0, hatched: 0, raced: 0 };
  const pcbOut = {}; // board -> side -> mode -> {nets: {net: summary}, scale_top_uv}
  let hatchOut = null; // the digital-only hatch check: {nets, hatched, pads, copper}
  try {
    const ctx = await browser.newContext({ viewport: { width: 1600, height: 1000 }, deviceScaleFactor: dsf });
    // A page's console errors, page errors and requests to another origin, as
    // problems through `report`.
    const watch = (p, report) => {
      p.on('console', (m) => {
        if (m.type() === 'error') report(`console error: ${m.text()}`);
      });
      p.on('pageerror', (e) => report(`page error: ${e}`));
      p.on('request', (r) => {
        if (new URL(r.url()).origin !== origin) report(`request to another origin: ${r.url()}`);
      });
    };
    const page = await ctx.newPage();
    // While the sheets are checked, this page's problems are theirs.
    let mainReport = bad;
    watch(page, (m) => mainReport(m));
    await page.goto(url);
    await page.waitForSelector('body[data-settled="1"]', { timeout: 15000 });
    const snap = JSON.parse(await (await fetch(url + 'snapshot.json')).text());
    const board = JSON.parse(await (await fetch(url + 'board.json')).text());
    const gen = await page.evaluate(() => document.body.dataset.gen);
    if (gen !== String(snap.kernel.gen)) bad(`the page shows gen ${gen}, the snapshot ${snap.kernel.gen}`);
    if (!snap.settled) bad('the snapshot fetched beside the page is not settled');
    if (screens) {
      const f = path.join(screens, `${tag}-page.png`);
      await page.screenshot({ path: f });
      counts.screens.push(f);
    }

    // The legend's colours, by status.
    const legend = await page.evaluate(() => {
      const o = {};
      for (const s of ['in', 'out', 'none']) o[s] = getComputedStyle(document.querySelector(`#legend .sw.st-${s}`)).backgroundColor;
      return o;
    });

    const nets = new Map(board.nets.map((n) => [n.net, n]));
    const pins = new Map(board.pins.map((p) => [p.id, p]));
    // The nets an expectation reads: their sheets get a screenshot.
    const expNets = new Set();
    const expPins = new Set();
    for (const e of board.expect) {
      for (const n of [...e.nets, ...e.ref_nets]) expNets.add(n);
      if (e.pin_id) expPins.add(e.pin_id);
    }
    const seen = new Map(); // id -> count of g.pin
    const slotSeen = new Map(); // id -> count of slots
    const sheetLabel = new Map(); // id -> the label on its sheet, for the layout's pads
    // The sheets on this page and the layout on a second page of the same
    // context, at the same time (see the head of this file). Each task keeps
    // its problems and screenshots in its own lists, listed after both in the
    // order of a check that runs the sheets first and then the layout on the
    // same page; the layout puts off the checks that read the sheets' labels
    // (`later`) to its place in that order, and the leaving of the layout
    // (`leave`) to the end, after the hatch's and the mode's checks.
    const sheetLog = [];
    const sheetShots = [];
    const layoutLog = [];
    const layoutShots = [];
    const leaveLog = [];
    // The first and the last sheet drawn: the sheets' check ends on the last,
    // where the layout is entered from, and the layout is left for the first.
    const drawnSheets = board.boards.filter((x) => x.drawn && x.pages.length);
    const first = drawnSheets[0];
    const last = drawnSheets[drawnSheets.length - 1];
    const sheetsTask = async (bad) => {
      for (const b of board.boards) {
        if (!b.drawn) {
          bad(`board ${b.board} is not drawn: ${b.problems.join('; ')}`);
          continue;
        }
        for (const pg of b.pages) {
          await showSheetTab(page, b.board, pg, snap.kernel.gen);
          counts.pages += 1;
          const got = await evalJson(page, () => {
            const out = [];
            // Boxes in the sheet's own units (mm), whatever the zoom.
            const m = document.querySelector('#canvas svg').getScreenCTM();
            for (const g of document.querySelectorAll('#canvas svg g.pin')) {
              const slots = g.querySelectorAll('text.pv');
              const r = { id: g.id, slots: slots.length };
              if (slots.length === 1) {
                const t = slots[0];
                const c = t.getBoundingClientRect();
                const bb = { left: (c.left - m.e) / m.a, right: (c.right - m.e) / m.a, top: (c.top - m.f) / m.d, bottom: (c.bottom - m.f) / m.d };
                r.screen = [c.left, c.top, c.right, c.bottom];
                r.text = t.textContent;
                r.uv = t.dataset.uv;
                r.level = t.dataset.level;
                r.status = t.dataset.status;
                r.why = t.dataset.why;
                r.marks = t.dataset.marks;
                r.fill = getComputedStyle(t).fill;
                r.box = [bb.left, bb.top, bb.right, bb.bottom];
              }
              out.push(r);
            }
            return out;
          });
          const boxes = [];
          let relevant = false;
          for (const r of got) {
            seen.set(r.id, (seen.get(r.id) || 0) + 1);
            const p = pins.get(r.id);
            if (!p) {
              bad(`${b.board}/${pg.page}: a drawn pin ${r.id} that board.json does not list`);
              continue;
            }
            if ((p.net && expNets.has(p.net)) || expPins.has(p.id)) relevant = true;
            if (p.hidden) {
              if (r.slots !== 0) bad(`${r.id}: a hidden pin with ${r.slots} value slots`);
              continue;
            }
            if (r.slots !== 1) {
              bad(`${r.id}: ${r.slots} value slots (one expected)`);
              continue;
            }
            slotSeen.set(r.id, (slotSeen.get(r.id) || 0) + 1);
            sheetLabel.set(r.id, { text: r.text, uv: r.uv, level: r.level, status: r.status, marks: r.marks, why: r.why });
            counts.slots += 1;
            const e = expected(p, nets, snap);
            const s = (v) => (v === null ? '' : String(v));
            if (r.uv !== s(e.uv) || r.level !== s(e.level) || r.status !== e.status) {
              bad(`${r.id}: the label says uv ${r.uv} level ${r.level} status ${r.status}, the snapshot ${s(e.uv)} ${s(e.level)} ${e.status}`);
            }
            if (r.text) counts.filled += 1;
            else if (r.why) counts.why += 1;
            else bad(`${r.id}: no value and no reason`);
            const n = p.net ? nets.get(p.net) : null;
            if (n && n.scope === 'analog' && !p.fault && r.uv === '') bad(`${r.id}: on the analog net ${n.net} without a value`);
            if (r.fill !== legend[r.status]) bad(`${r.id}: colour ${r.fill} for ${r.status}, the legend ${legend[r.status]}`);
            if (r.text) boxes.push([r.id, r.box]);
          }
          // No two non-empty slots overlap (a positive area in common).
          boxes.sort((x, y) => x[1][0] - y[1][0]);
          for (let i = 0; i < boxes.length; i += 1) {
            const [ia, a] = boxes[i];
            for (let j = i + 1; j < boxes.length && boxes[j][1][0] < a[2]; j += 1) {
              const [ib, c] = boxes[j];
              const w = Math.min(a[2], c[2]) - Math.max(a[0], c[0]);
              const h = Math.min(a[3], c[3]) - Math.max(a[1], c[1]);
              if (w > 0.01 && h > 0.01) {
                counts.overlaps += 1;
                if (counts.overlaps <= 20) bad(`${b.board}/${pg.page}: the labels of ${ia} and ${ib} overlap (${w.toFixed(3)} x ${h.toFixed(3)} mm)`);
              }
            }
          }
          if (screens && relevant) {
            const f = path.join(screens, `${tag}-${b.board}-${pg.page}.png`);
            await page.screenshot({ path: f });
            sheetShots.push(f);
            // A detail where the labels are legible: the page's own wheel zoom, to a sixth of the
            // sheet, at the window with the most weight of labels (a pending CPU change 1000, out
            // 100, in 10, a mark alone 1), so the CPU's pending pin, or else a violation, is in the
            // picture when there is one.
            const weight = (r) => ((r.text || '').includes('>') ? 1000 : 0) + (r.status === 'out' ? 100 : r.status === 'in' ? 10 : (r.marks || '') !== '' ? 1 : 0);
            const hot = got.filter((r) => r.screen && r.text && weight(r) > 0);
            const pts = (hot.length ? hot : got.filter((r) => r.screen && r.text)).map((r) => [(r.screen[0] + r.screen[2]) / 2, (r.screen[1] + r.screen[3]) / 2, Math.max(1, weight(r))]);
            if (pts.length) {
              const cv = await page.evaluate(() => {
                const c = document.getElementById('canvas').getBoundingClientRect();
                return [c.left, c.top, c.width, c.height];
              });
              const [wx, wy] = [cv[2] / 6, cv[3] / 6];
              let best = pts[0];
              let most = -1;
              for (const p of pts) {
                const n = pts.filter((q) => Math.abs(q[0] - p[0]) <= wx / 2 && Math.abs(q[1] - p[1]) <= wy / 2).reduce((x, q) => x + q[2], 0);
                if (n > most) [best, most] = [p, n];
              }
              // Drag the cluster to the canvas's centre, then zoom there with the wheel.
              const mid = [cv[0] + cv[2] / 2, cv[1] + cv[3] / 2];
              await page.mouse.move(best[0], best[1]);
              await page.mouse.down();
              await page.mouse.move(mid[0], mid[1], { steps: 8 });
              await page.mouse.up();
              await page.mouse.move(mid[0], mid[1]);
              for (let i = 0; i < 10; i += 1) await page.mouse.wheel(0, -100);
              // No tooltip over the detail: the pointer moves to the canvas's
              // corner, and the check waits until the tooltip is hidden.
              await page.mouse.move(cv[0] + 2, cv[1] + 2);
              await page.waitForFunction(() => document.getElementById('tip').hidden, null, { timeout: 15000 });
              const d = path.join(screens, `${tag}-${b.board}-${pg.page}-detail.png`);
              await page.screenshot({ path: d });
              sheetShots.push(d);
              await page.click('#fit');
            }
          }
        }
      }
      for (const p of board.pins) {
        counts.pins += 1;
        const b = board.boards.find((x) => x.board === p.board);
        if (!b || !b.drawn) continue;
        const n = seen.get(p.id) || 0;
        if (n !== 1) bad(`${p.id}: drawn ${n} times (once expected)`);
        if (!p.hidden && (slotSeen.get(p.id) || 0) !== 1) bad(`${p.id}: ${slotSeen.get(p.id) || 0} value slots on its sheets`);
      }
    };
    const layoutTask = async (bad, later, leave) => {
      const page = await ctx.newPage();
      // This page's problems are the layout's, and, once it leaves the
      // layout, the leaving's.
      let report = bad;
      watch(page, (m) => report(m));
      try {
        await page.goto(url);
        await page.waitForSelector('body[data-settled="1"]', { timeout: 15000 });
        // Entered from the last sheet, where the sheets' check ends.
        if (last) await showSheetTab(page, last.board, last.pages[last.pages.length - 1], snap.kernel.gen);
        // The layout (ADR-017 Amendment 3).
        const statusLegend = await page.evaluate(() => {
          const bg = (q) => getComputedStyle(document.querySelector(q)).backgroundColor;
          const o = { in: bg('#legend .sw.st-in'), out: bg('#legend .sw.st-out'), front: bg('#legend .sw.cu-f'), back: bg('#legend .sw.cu-b'), inner: bg('#legend .sw.cu-i'), vn: bg('#legend-v .sw.vn'), ramp: [] };
          for (let k = 0; k < 13; k += 1) o.ramp.push(bg(`#legend-v .sw.vb-${k}`));
          return o;
        });
        if (new Set(statusLegend.ramp).size !== 13) bad(`the ramp's 13 swatches are not 13 colours: ${statusLegend.ramp.join(' ')}`);
        for (const c of [statusLegend.front, statusLegend.back, statusLegend.inner]) {
          if (c === statusLegend.in || c === statusLegend.out) bad(`a neutral copper tone ${c} is a status colour`);
        }
        if (new Set([statusLegend.front, statusLegend.back, statusLegend.inner]).size !== 3) bad(`the copper tones are not three colours: ${statusLegend.front} ${statusLegend.back} ${statusLegend.inner}`);
        for (const b of board.boards) {
          if (!b.pcb) continue;
          if (!b.pcb.drawn) {
            bad(`board ${b.board}: the layout is not drawn: ${b.pcb.problems.join('; ')}`);
            continue;
          }
          const top = scaleTop(b.board, nets, snap);
          pcbOut[b.board] = {};
          for (const side of ['top', 'bottom']) {
            pcbOut[b.board][side] = {};
            for (const mode of ['status', 'voltage']) {
              await showLayout(page, b.board, side, mode, snap.kernel.gen);
              counts.views += 1;
              const where = `${b.board} layout ${side} ${mode}`;
              const got = await evalJson(page, () => {
                const svg = document.querySelector('#canvas svg.pcb');
                // The copper layer whose tone an item takes: its group's, or,
                // for a via or a pad on more than one copper layer, the nearest
                // of its span's layers shown (by the groups' drawing order),
                // worked out here and not read from the page's own marks.
                const shownCu = [...svg.querySelectorAll('g.layer')]
                  .filter((g) => (g.getAttribute('data-layer') || '').endsWith('.Cu') && getComputedStyle(g).display !== 'none')
                  .map((g) => g.getAttribute('data-layer'));
                const layerOf = (e) => {
                  const sp = e.closest('[data-span]');
                  if (sp) {
                    const span = sp.getAttribute('data-span').split(' ');
                    let on = '';
                    for (const n of shownCu) if (span.includes(n)) on = n;
                    return on;
                  }
                  const g = e.closest('g.layer');
                  return g ? g.getAttribute('data-layer') : '';
                };
                const pads = [];
                for (const g of svg.querySelectorAll('g.pad')) {
                  const cu = g.querySelector('.cu');
                  const t = g.querySelector('text.pv');
                  pads.push({
                    id: g.id,
                    pin: g.getAttribute('data-pin') || '',
                    net: g.getAttribute('data-net') || '',
                    layer: layerOf(g),
                    cls: cu ? (cu.getAttribute('class') || '').split(' ') : [],
                    paint: cu ? getComputedStyle(cu).fill : null,
                    slot: t ? { text: t.textContent, id: t.dataset.id, net: t.dataset.net, uv: t.dataset.uv, level: t.dataset.level, status: t.dataset.status, marks: t.dataset.marks, why: t.dataset.why } : null,
                  });
                }
                const copper = [];
                for (const e of svg.querySelectorAll('.zone, .trk, .via, .cug')) {
                  // A track's paint is its stroke; a copper graphic's its fill
                  // where the drawing fills it (no fill="none"; a line has no
                  // area), else its stroke.
                  const cug = e.classList.contains('cug');
                  const filled = cug ? e.getAttribute('fill') !== 'none' && e.tagName.toLowerCase() !== 'line' : !e.classList.contains('trk');
                  copper.push({ net: e.getAttribute('data-net') || '', layer: layerOf(e), cls: (e.getAttribute('class') || '').split(' '), paint: getComputedStyle(e)[filled ? 'fill' : 'stroke'] });
                }
                const tick = (id) => document.getElementById(id).textContent;
                // The status legend's items as shown: on the layout the copper
                // tones take the place of the grey of no applying expectation.
                const shown = (q) => {
                  const e = document.querySelector(q);
                  return !!e && getComputedStyle(e.closest('.item')).display !== 'none';
                };
                const items = { grey: shown('#legend .sw.st-none'), front: shown('#legend .sw.cu-f'), back: shown('#legend .sw.cu-b'), inner: shown('#legend .sw.cu-i') };
                return { pads, copper, items, ticks: [tick('tick-0'), tick('tick-mid'), tick('tick-top')], legendV: !document.getElementById('legend-v').hidden, legendS: !document.getElementById('legend').hidden };
              });
              // Checked once the sheets are done: a pad of a part pin is compared
              // with its pin's label on its sheet. In this view's place among the
              // layout's problems.
              later((bad) => {
                // The colour a paint class must have, and the check of a painted item.
                const colourOk = (cls, paint, layer) => {
                  if (cls === 'st-in' || cls === 'st-out') return paint === statusLegend[cls.slice(3)];
                  if (cls === 'st-none') {
                    if (paint === statusLegend.in || paint === statusLegend.out) return false;
                    if (layer === 'F.Cu') return paint === statusLegend.front;
                    if (layer === 'B.Cu') return paint === statusLegend.back;
                    return paint === statusLegend.inner;
                  }
                  if (cls.startsWith('vb-')) return paint === statusLegend.ramp[Number(cls.slice(3))];
                  if (cls === 'vn') return paint === statusLegend.vn;
                  if (cls.startsWith('vd-')) return paint.includes(`bb-hatch-${cls.slice(3)}`);
                  return false;
                };
                const summary = {};
                const sum = (net, kind, cls) => {
                  if (!summary[net]) summary[net] = { pads: 0, copper: 0, pads_cls: [], copper_cls: [] };
                  const x = summary[net];
                  x[kind] += 1;
                  const list = kind === 'pads' ? x.pads_cls : x.copper_cls;
                  if (!list.includes(cls)) list.push(cls);
                };
                let wrong = 0;
                const miss = (m) => {
                  wrong += 1;
                  if (wrong <= 20) bad(`${where}: ${m}`);
                };
                for (const pd of got.pads) {
                  const p = pd.pin ? pins.get(pd.pin) : null;
                  if (pd.pin && !p) {
                    miss(`pad ${pd.id}: data-pin ${pd.pin} is no pin of board.json`);
                    continue;
                  }
                  const e = p ? expected(p, nets, snap) : netExpected(pd.net, nets, snap);
                  const want = paintOf(e, mode, top);
                  // An unplated hole no larger than its pad has no copper to paint.
                  if (pd.paint !== null) {
                    if (!pd.cls.includes(want)) miss(`pad ${pd.id}: paint ${pd.cls.join(' ')}, the snapshot ${want}`);
                    else if (!colourOk(want, pd.paint, pd.layer)) miss(`pad ${pd.id}: ${want} drawn in ${pd.paint}, against the legend`);
                    if (pd.net) sum(pd.net, 'pads', want);
                  }
                  if (!pd.slot) {
                    if (p) miss(`pad ${pd.id} of ${p.id} has no value slot`);
                    continue;
                  }
                  if (!p) continue;
                  const s = (v) => (v === null ? '' : String(v));
                  const lab = sheetLabel.get(p.id);
                  if (pd.slot.id !== p.id || pd.slot.net !== (p.net || '')) miss(`pad ${pd.id}: its slot names ${pd.slot.id} on ${pd.slot.net}`);
                  if (lab) {
                    for (const k of ['text', 'uv', 'level', 'status', 'marks', 'why']) {
                      if (pd.slot[k] !== lab[k]) miss(`pad ${pd.id}: ${k} ${JSON.stringify(pd.slot[k])}, the pin's label on its sheet ${JSON.stringify(lab[k])}`);
                    }
                  } else if (pd.slot.uv !== s(e.uv) || pd.slot.level !== s(e.level) || pd.slot.status !== e.status) {
                    miss(`pad ${pd.id} (a hidden pin): uv ${pd.slot.uv} level ${pd.slot.level} status ${pd.slot.status}, the snapshot ${s(e.uv)} ${s(e.level)} ${e.status}`);
                  }
                  counts.pads += 1;
                }
                for (const c of got.copper) {
                  const want = paintOf(netExpected(c.net, nets, snap), mode, top);
                  if (!c.cls.includes(want)) miss(`a ${c.cls[0]} of ${c.net || 'no net'}: paint ${c.cls.join(' ')}, the snapshot ${want}`);
                  else if (!colourOk(want, c.paint, c.layer)) miss(`a ${c.cls[0]} of ${c.net || 'no net'}: ${want} drawn in ${c.paint}, against the legend`);
                  if (c.net) sum(c.net, 'copper', want);
                  counts.copper += 1;
                }
                if (wrong > 20) bad(`${where}: and ${wrong - 20} more`);
                if (mode === 'voltage') {
                  const want = ['0 V', `${top / 2e6} V`, `${top / 1e6} V`];
                  if (got.ticks.join('|') !== want.join('|')) bad(`${where}: the ramp's ticks ${got.ticks.join(', ')}, the snapshot's scale ${want.join(', ')}`);
                }
                if (got.legendV !== (mode === 'voltage') || got.legendS !== (mode === 'status')) bad(`${where}: the legend of the other mode is shown`);
                if (mode === 'status' && (got.items.grey || !got.items.front || !got.items.back || !got.items.inner)) {
                  bad(`${where}: the legend shows ${JSON.stringify(got.items)} (the three copper tones, not the sheets' grey)`);
                }
                for (const x of Object.values(summary)) {
                  x.pads_cls.sort();
                  x.copper_cls.sort();
                }
                pcbOut[b.board][side][mode] = { nets: summary, scale_top_uv: top, pads: got.pads.length, copper: got.copper.length };
              });

              if (side === 'top' && mode === 'status') {
                // Values: none at a view wider than 20 mm, all at 20 mm or less,
                // and with the switch at any width.
                const v0 = await valuesShown(page);
                if (!(Math.abs(v0.hook - v0.w) <= 0.002 * v0.w + 0.002)) bad(`${where}: the page's view width ${v0.hook} mm, the canvas shows ${v0.w} mm`);
                if (v0.w > 20 && v0.shown !== false) bad(`${where}: values shown at a view ${v0.w} mm across`);
                await page.mouse.move(...(await page.evaluate(() => {
                  const c = document.getElementById('canvas').getBoundingClientRect();
                  return [c.left + c.width / 2, c.top + c.height / 2];
                })));
                for (let i = 0; i < 60 && (await valuesShown(page)).w > 20; i += 1) await page.mouse.wheel(0, -100);
                const v1 = await valuesShown(page);
                if (!(v1.w <= 20 && v1.shown === true)) bad(`${where}: values shown ${v1.shown} at a view ${v1.w} mm across`);
                if (v1.far) bad(`${where}: ${v1.far} values of a farther copper layer shown`);
                coverCheck(v1, `${where}: zoomed in`, bad);
                if (!v1.hit) bad(`${where}: zoomed in, no value shown on the canvas to hit-test`);
                if (v1.near !== 'F.Cu' || v1.pvLayer !== 'F.Cu') bad(`${where}: zoomed in, the nearest copper layer shown is ${v1.near} and the values' ${v1.pvLayer} (want F.Cu)`);
                if (!(Math.abs(v1.hook - v1.w) <= 0.002 * v1.w + 0.002)) bad(`${where}: the page's view width ${v1.hook} mm, the canvas shows ${v1.w} mm`);
                await page.mouse.move(5, 5);
                await page.click('#fit');
                await page.click('#values');
                const v2 = await valuesShown(page);
                if (v2.shown !== true) bad(`${where}: the values switch shows no values at a view ${v2.w} mm across`);
                if (v2.far) bad(`${where}: ${v2.far} values of a farther copper layer shown`);
                await page.click('#values');
              }
              if (mode === 'status') {
                // With the values switch, from either side: the values of the
                // nearest copper layer shown and only those, F.Cu from the
                // front and B.Cu from the back with the default switches.
                await page.click('#values');
                const vs = await valuesShown(page);
                const want = side === 'top' ? 'F.Cu' : 'B.Cu';
                if (vs.near !== want || vs.pvLayer !== want) bad(`${where}: the nearest copper layer shown is ${vs.near} and the values' ${vs.pvLayer} (want ${want})`);
                if (vs.shown !== true) bad(`${where}: the values switch shows ${vs.shown} of the values of ${vs.near}`);
                if (vs.far) bad(`${where}: ${vs.far} values of a farther copper layer shown`);
                coverCheck(vs, `${where}: the values switch`, bad);
                await page.click('#values');
              }
              // The geometry: with the values on, every value text and
              // reference upright and unmirrored; the back mirrored.
              if (mode === 'status') {
                await page.click('#values');
                const geo = await page.evaluate(() => {
                  const out = { texts: 0, bad: [], neg: 0, pos: 0 };
                  // The texts shown (a value of a farther layer is not, and
                  // is checked in the view whose nearest layer holds it).
                  for (const t of document.querySelectorAll('#canvas svg.pcb g.pad text.pv, #canvas svg.pcb text.ref')) {
                    if (!t.textContent || getComputedStyle(t).display === 'none') continue;
                    const m = t.getScreenCTM();
                    if (!m) continue;
                    out.texts += 1;
                    const k = Math.hypot(m.a, m.b);
                    if (!(Math.abs(m.b) <= 1e-6 * k && Math.abs(m.c) <= 1e-6 * k && m.a > 0 && m.d > 0) && out.bad.length < 5) {
                      const g = t.closest('g.pad');
                      out.bad.push(`${g ? g.id : 'ref ' + t.textContent}: [${m.a} ${m.b} ${m.c} ${m.d}]`);
                    }
                  }
                  for (const g of document.querySelectorAll('#canvas svg.pcb g.pad')) {
                    const m = g.getScreenCTM();
                    if (!m) continue;
                    if (m.a * m.d - m.b * m.c < 0) out.neg += 1;
                    else out.pos += 1;
                  }
                  // Every value fits its pad: its drawn length within the
                  // copper's chord along its line (measured in the copper's
                  // frame). And no two values of the layers shown overlap on
                  // the screen.
                  out.fit = 0;
                  out.unfit = [];
                  const boxes = [];
                  for (const g of document.querySelectorAll('#canvas svg.pcb g.layer:not(.off) g.pad')) {
                    const t = g.querySelector('text.pv');
                    const cu = g.querySelector('.cu');
                    if (!t || !t.textContent || !cu || getComputedStyle(t).display === 'none') continue;
                    const len = t.getComputedTextLength();
                    const m = cu.getScreenCTM().inverse().multiply(t.getScreenCTM());
                    const k = Math.hypot(m.a, m.b);
                    const [ux, uy] = [Math.abs(m.a) / k, Math.abs(m.b) / k];
                    let chord;
                    if (cu.tagName.toLowerCase() === 'circle') chord = 2 * cu.r.baseVal.value;
                    else {
                      const hw = cu.width.baseVal.value / 2;
                      const hh = cu.height.baseVal.value / 2;
                      chord = 2 * Math.min(ux > 1e-9 ? hw / ux : Infinity, uy > 1e-9 ? hh / uy : Infinity);
                    }
                    out.fit += 1;
                    if (!(len * k <= chord * 1.001) && out.unfit.length < 5) out.unfit.push(`${g.id} ${JSON.stringify(t.textContent)}: ${(len * k).toFixed(3)} mm on a pad ${chord.toFixed(3)} mm wide`);
                    const r = t.getBoundingClientRect();
                    boxes.push({ id: g.id, l: r.left, t: r.top, r: r.right, b: r.bottom });
                  }
                  boxes.sort((a, b) => a.l - b.l);
                  out.overlaps = [];
                  const eps = 0.5;
                  for (let i = 0; i < boxes.length; i += 1) {
                    for (let j = i + 1; j < boxes.length && boxes[j].l < boxes[i].r - eps; j += 1) {
                      const [a, c] = [boxes[i], boxes[j]];
                      if (c.t < a.b - eps && a.t < c.b - eps && out.overlaps.length < 5) out.overlaps.push(`${a.id} and ${c.id}`);
                    }
                  }
                  return out;
                });
                await page.click('#values');
                if (!geo.texts || geo.bad.length) bad(`${where}: ${geo.texts} texts, not upright or mirrored: ${geo.bad.join('; ')}`);
                if (!geo.fit || geo.unfit.length) bad(`${where}: ${geo.fit} values, wider than their pads: ${geo.unfit.join('; ')}`);
                if (geo.overlaps.length) bad(`${where}: values overlap: ${geo.overlaps.join('; ')}`);
                counts.fitted += geo.fit;
                if (side === 'bottom' ? geo.pos !== 0 || geo.neg === 0 : geo.neg !== 0 || geo.pos === 0) {
                  bad(`${where}: ${geo.neg} pads mirrored and ${geo.pos} not (the back is mirrored, the front not)`);
                }
                await layerSwitches(page, b, side, where, statusLegend, screens
                  ? async (what) => {
                      const f = path.join(screens, `${tag}-pcb-${b.board}-${side}-${mode}-${what}.png`);
                      await page.screenshot({ path: f });
                      layoutShots.push(f);
                    }
                  : null, bad);
                counts.switches += 1;
              }
              if (screens) {
                const f = path.join(screens, `${tag}-pcb-${b.board}-${side}-${mode}.png`);
                await page.screenshot({ path: f });
                layoutShots.push(f);
                if (side === 'top') {
                  for (const ref of ['U2', 'D101']) {
                    if (!(await zoomTo(page, ref, 10))) {
                      // A part of this board whose detail cannot be taken fails
                      // the gate (another board need not have it).
                      if (board.parts.some((p) => p.board === b.board && p.ref === ref)) bad(`${where}: no pads of ${ref} for its detail screenshot`);
                      continue;
                    }
                    const d = path.join(screens, `${tag}-pcb-${b.board}-top-${mode}-${ref}.png`);
                    await page.screenshot({ path: d });
                    layoutShots.push(d);
                  }
                  await page.click('#fit');
                }
              }
            }
          }
          // A hover highlights exactly the pad's net and fills the side panel; a
          // click holds it when the pointer leaves. Entered afresh from a sheet,
          // so nothing is held.
          if (b.drawn && b.pages.length) await page.click(`button.tab[data-board="${b.board}"][data-sheet="${b.pages[0].sheet}"]`);
          await showLayout(page, b.board, 'top', 'status', snap.kernel.gen);
          const t = await page.evaluate(() => {
            // A pad of a part pin on a net with other copper, whose centre is
            // not under another item.
            const all = [...document.querySelectorAll('#canvas svg.pcb :is(g.pad, .trk, .zone, .via, .cug)[data-net]')];
            const n = new Map();
            for (const e of all) n.set(e.getAttribute('data-net'), (n.get(e.getAttribute('data-net')) || 0) + 1);
            for (const g of document.querySelectorAll('#canvas svg.pcb g.pad[data-pin]')) {
              if (!g.getAttribute('data-net') || !g.getAttribute('data-pin') || n.get(g.getAttribute('data-net')) < 2) continue;
              const c = g.getBoundingClientRect();
              const x = (c.left + c.right) / 2;
              const y = (c.top + c.bottom) / 2;
              const hit = document.elementFromPoint(x, y);
              if (hit && hit.closest('g.pad') === g) return { x, y, net: g.getAttribute('data-net'), id: g.id, ref: g.getAttribute('data-ref') };
            }
            return null;
          });
          if (!t) bad(`${b.board} layout: no pad of a part pin is under the pointer at its centre`);
          else {
            const hl = () =>
              page.evaluate(() => {
                const els = [...document.querySelectorAll('#canvas svg.pcb .hl')];
                return { n: els.length, nets: [...new Set(els.map((e) => e.getAttribute('data-net')))], info: [...document.querySelectorAll('#pcb-info li')].map((l) => l.textContent) };
              });
            await page.mouse.move(t.x, t.y);
            const h1 = await hl();
            if (!(h1.n >= 2 && h1.nets.length === 1 && h1.nets[0] === t.net && h1.info.length > 1 && h1.info[0].startsWith(`pad ${t.ref} `))) {
              bad(`${b.board} layout: hovering ${t.id} highlights ${h1.n} items of ${h1.nets.join(', ')} (want ${t.net}), panel ${JSON.stringify(h1.info.slice(0, 2))}`);
            }
            await page.mouse.click(t.x, t.y);
            await page.mouse.move(5, 5);
            const h2 = await hl();
            if (!(h2.n === h1.n && h2.nets.join() === t.net)) bad(`${b.board} layout: a click on ${t.id} does not hold its net (${h2.n} items of ${h2.nets.join(', ')})`);
          }
        }
        // Back to the first sheet, leaving the layout with the click's
        // selection held (leaving clears it), and waiting until the sheet
        // shows and has settled and the tasks queued on the way have run, so
        // that an error on the way, synchronous or not, is a problem.
        // Reported last, as when the leaving came after the hatch's and the
        // mode's checks, an error that ends it too.
        report = leave;
        if (first) {
          try {
            await showSheetTab(page, first.board, first.pages[0], snap.kernel.gen);
            await tasksRun(page);
          } catch (e) {
            leave(failed(e));
          }
        }
      } finally {
        // Its long-poll and connections go before the hatch's and the mode's
        // pages open (the server's MAX_HANDLERS).
        await page.close();
      }
    };
    mainReport = (m) => sheetLog.push(m);
    const [rs, rl] = await Promise.allSettled([sheetsTask((m) => sheetLog.push(m)), layoutTask((m) => layoutLog.push(m), (f) => layoutLog.push(f), (m) => leaveLog.push(m))]);
    mainReport = bad;
    // A problem, or a check put off, which reports through `bad`.
    const flush = (log) => log.forEach((x) => (typeof x === 'function' ? x(bad) : bad(x)));
    flush(sheetLog);
    counts.screens.push(...sheetShots);
    // After an error in the sheets, the layout's checks are not reported (as
    // when they ran after the sheets: the error ended the check).
    if (rs.status === 'rejected') throw rs.reason;
    flush(layoutLog);
    counts.screens.push(...layoutShots);
    if (rl.status === 'rejected') throw rl.reason;
    // The digital-only hatch, on the first board whose layout is drawn.
    const hb = board.boards.find((x) => x.pcb && x.pcb.drawn);
    if (hb) {
      hatchOut = (await hatchCheck(ctx, url, hb, board, snap, snap.kernel.gen)) || null;
      if (hatchOut) counts.hatched = hatchOut.hatched;
      if (await modeRace(ctx, url, hb, snap.kernel.gen)) counts.raced += 1;
    }
    // The layout's page back on the first sheet, from the layout with a net
    // held: its problems, after the hatch's and the mode's.
    flush(leaveLog);
    // This page back on the first sheet too, from the last.
    if (first) {
      await showSheetTab(page, first.board, first.pages[0], snap.kernel.gen);
      await tasksRun(page);
    }
    await ctx.close();
  } catch (e) {
    bad(failed(e));
  } finally {
    await browser.close();
  }
  counts.hit = hits.hit;
  counts.samePin = hits.samePin;
  const res = { ok: problems.length === 0, problems, counts, pcb: pcbOut, hatch: hatchOut };
  fs.writeFileSync(path.join(outDir, `${tag}.page.json`), JSON.stringify(res, null, 1) + '\n');
  console.log(`inspect_page: ${tag}: ${res.ok ? 'ok' : 'FAIL'} (${counts.slots} slots, ${counts.filled} values, ${counts.why} reasons, ${counts.pages} pages, ${counts.views} layout views with ${counts.pads} pads and ${counts.copper} copper items, ${counts.screens.length} screenshots)`);
  for (const p of problems.slice(0, 10)) console.log(`inspect_page:   ${p}`);
})();
