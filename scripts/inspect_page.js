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
//   the board's highest value rounded up to 0.5 V, the hatch of a
//   digital-only level, grey without a value) and the legend's colour for
//   it (copper with no status a neutral tone: the front's, the back's or
//   the inner layers', never the status colours, and the status legend
//   shows the three tones in place of the sheets' grey); the legend's
//   ticks; no value text when the canvas shows more than 20 mm across
//   (measured here from the SVG's box and screen matrix, and the page's own
//   width hook equal to it), values at 20 mm or less and with the values
//   switch; the back view mirrored (every pad's screen matrix reflects),
//   the front not, and every value text and reference upright and
//   unmirrored on both; values only on the nearest copper layer shown,
//   every value as drawn within its pad's width along its line, and no two
//   values overlapping; a hover highlights
//   exactly the pad's net and fills the side panel, and a click holds it;
//   the detail screenshots of U2 and D101 taken on the board that has them;
// - no console error, no page error, no request to another origin.
//
// It writes <dir>/<tag>.page.json ({ok, problems: [...], counts, pcb}) and,
// with --screens, PNGs at deviceScaleFactor --dsf (default 2): the page as
// it opens, then every sheet with a pin on a net that an expectation reads
// (`<tag>-<board>-<page>.png`), then each layout whole from the front and
// the back in both modes (`<tag>-pcb-<board>-<side>-<mode>.png`) and a
// detail of the LED rail's load switch U2 and of D101 from the front in
// both modes (`<tag>-pcb-<board>-top-<mode>-<ref>.png`). `pcb` is, per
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

// The layout's width on the canvas in mm (measured, and the page's hook),
// whether a filled value slot of the nearest copper layer shown (the last
// drawn) is displayed, and how many filled slots of the other layers are
// (none may be: a far value never stands over a near pad).
async function valuesShown(page) {
  const { w, hook } = await viewWidth(page);
  const { shown, far } = await page.evaluate(() => {
    const layers = [...document.querySelectorAll('#canvas svg.pcb g.layer')].filter(
      (g) => (g.getAttribute('data-layer') || '').endsWith('.Cu') && getComputedStyle(g).display !== 'none',
    );
    const near = layers[layers.length - 1];
    const filled = (g) => [...g.querySelectorAll('g.pad text.pv')].filter((x) => x.textContent);
    const t = near ? filled(near)[0] : null;
    let n = 0;
    for (const g of layers.slice(0, -1)) n += filled(g).filter((x) => getComputedStyle(x).display !== 'none').length;
    return { shown: t ? getComputedStyle(t).display !== 'none' : null, far: n };
  });
  return { w, hook, shown, far };
}

// Pan the pads of `ref` to the canvas's centre with a drag, then zoom there
// with the wheel until the view is at most `mm` across; the pointer then
// leaves the canvas (no highlight in the picture).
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
    await page.waitForTimeout(20);
  }
  await page.mouse.move(5, 5);
  await page.waitForTimeout(100);
  return true;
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
  const counts = { pins: 0, slots: 0, filled: 0, why: 0, pages: 0, overlaps: 0, screens: [], pads: 0, copper: 0, views: 0, fitted: 0 };
  const pcbOut = {}; // board -> side -> mode -> {nets: {net: summary}, scale_top_uv}
  try {
    const ctx = await browser.newContext({ viewport: { width: 1600, height: 1000 }, deviceScaleFactor: dsf });
    const page = await ctx.newPage();
    page.on('console', (m) => {
      if (m.type() === 'error') bad(`console error: ${m.text()}`);
    });
    page.on('pageerror', (e) => bad(`page error: ${e}`));
    page.on('request', (r) => {
      if (new URL(r.url()).origin !== origin) bad(`request to another origin: ${r.url()}`);
    });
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
    for (const b of board.boards) {
      if (!b.drawn) {
        bad(`board ${b.board} is not drawn: ${b.problems.join('; ')}`);
        continue;
      }
      for (const pg of b.pages) {
        // A page is chosen by its key (board.json's pages[].sheet); the
        // drawing it shows carries KiCad's page number.
        await page.click(`button.tab[data-board="${b.board}"][data-sheet="${pg.sheet}"]`);
        await page.waitForFunction(
          ([pgn, gen]) => {
            const s = document.querySelector('#canvas svg');
            return s && s.dataset.page === pgn && document.body.dataset.gen === gen && document.body.dataset.settled === '1';
          },
          [pg.page, String(snap.kernel.gen)],
          { timeout: 15000 },
        );
        counts.pages += 1;
        const got = await page.evaluate(() => {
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
          counts.screens.push(f);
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
            for (let i = 0; i < 10; i += 1) {
              await page.mouse.wheel(0, -100);
              await page.waitForTimeout(20);
            }
            await page.mouse.move(cv[0] + 2, cv[1] + 2); // no tooltip over the detail
            await page.waitForTimeout(100);
            const d = path.join(screens, `${tag}-${b.board}-${pg.page}-detail.png`);
            await page.screenshot({ path: d });
            counts.screens.push(d);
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
          const got = await page.evaluate(() => {
            const svg = document.querySelector('#canvas svg.pcb');
            const layerOf = (e) => {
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
            for (let i = 0; i < 60 && (await valuesShown(page)).w > 20; i += 1) {
              await page.mouse.wheel(0, -100);
              await page.waitForTimeout(20);
            }
            const v1 = await valuesShown(page);
            if (!(v1.w <= 20 && v1.shown === true)) bad(`${where}: no values shown at a view ${v1.w} mm across`);
            if (v1.far) bad(`${where}: ${v1.far} values of a farther copper layer shown`);
            if (!(Math.abs(v1.hook - v1.w) <= 0.002 * v1.w + 0.002)) bad(`${where}: the page's view width ${v1.hook} mm, the canvas shows ${v1.w} mm`);
            await page.mouse.move(5, 5);
            await page.click('#fit');
            await page.click('#values');
            const v2 = await valuesShown(page);
            if (v2.shown !== true) bad(`${where}: the values switch shows no values at a view ${v2.w} mm across`);
            if (v2.far) bad(`${where}: ${v2.far} values of a farther copper layer shown`);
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
          }
          if (screens) {
            const f = path.join(screens, `${tag}-pcb-${b.board}-${side}-${mode}.png`);
            await page.screenshot({ path: f });
            counts.screens.push(f);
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
                counts.screens.push(d);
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
    // Back to the first sheet (it clears the selection).
    const first = board.boards.find((x) => x.drawn && x.pages.length);
    if (first) await page.click(`button.tab[data-board="${first.board}"][data-sheet="${first.pages[0].sheet}"]`);
    await ctx.close();
  } catch (e) {
    bad(`page check: ${e && e.stack ? e.stack.split('\n')[0] : e}`);
  } finally {
    await browser.close();
  }
  const res = { ok: problems.length === 0, problems, counts, pcb: pcbOut };
  fs.writeFileSync(path.join(outDir, `${tag}.page.json`), JSON.stringify(res, null, 1) + '\n');
  console.log(`inspect_page: ${tag}: ${res.ok ? 'ok' : 'FAIL'} (${counts.slots} slots, ${counts.filled} values, ${counts.why} reasons, ${counts.pages} pages, ${counts.views} layout views with ${counts.pads} pads and ${counts.copper} copper items, ${counts.screens.length} screenshots)`);
  for (const p of problems.slice(0, 10)) console.log(`inspect_page:   ${p}`);
})();
