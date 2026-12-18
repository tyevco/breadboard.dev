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
// - no console error, no page error, no request to another origin.
//
// It writes <dir>/<tag>.page.json ({ok, problems: [...], counts}) and, with
// --screens, PNGs at deviceScaleFactor --dsf (default 2): the page as it
// opens, then every sheet with a pin on a net that an expectation reads
// (`<tag>-<board>-<page>.png`). It exits 0 even when a check fails (GDB's
// `shell` cannot stop a batch session); the gate reads the JSON.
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
  const counts = { pins: 0, slots: 0, filled: 0, why: 0, pages: 0, overlaps: 0, screens: [] };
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
    await ctx.close();
  } catch (e) {
    bad(`page check: ${e && e.stack ? e.stack.split('\n')[0] : e}`);
  } finally {
    await browser.close();
  }
  const res = { ok: problems.length === 0, problems, counts };
  fs.writeFileSync(path.join(outDir, `${tag}.page.json`), JSON.stringify(res, null, 1) + '\n');
  console.log(`inspect_page: ${tag}: ${res.ok ? 'ok' : 'FAIL'} (${counts.slots} slots, ${counts.filled} values, ${counts.why} reasons, ${counts.pages} pages, ${counts.screens.length} screenshots)`);
  for (const p of problems.slice(0, 10)) console.log(`inspect_page:   ${p}`);
})();
