#!/usr/bin/env python3
"""Build the Phase A data appendix (markdown) from the raw result files, so that no number in the
report is transcribed by hand. Run from meas/ after every measurement:

    appendix.py > phase-a-appendix.md

Inputs: run-a/prof.json (prof_agg.py), run-a/runs.tsv, run-a/edges/*.json (edges.py),
tmax/sweep-k1.tsv + tmax/sweep.tsv, tmax/compare.json (compare_k.py), tmax/k*/<case>.check.txt,
ab/ab.tsv, bench/pingpong.txt, emu/tput.tsv, run-a/host.txt.
"""
import json, os, re, statistics, glob

def med(xs):
    xs = [x for x in xs if x is not None]
    return statistics.median(xs) if xs else None

def tsv(p):
    rows = [l.rstrip("\n").split("\t") for l in open(p)]
    return [dict(zip(rows[0], r)) for r in rows[1:]]

out = []
P = out.append

# --- host ---
host = open("run-a/host.txt").read().split("\n")
P("## A0. Host and build\n")
P("```")
for l in host[:12]:
    P(l)
P("```\n")

# --- A1 profile table ---
prof = json.load(open("run-a/prof.json"))
runs = tsv("run-a/runs.tsv")
P("## A1. Where time goes (BB_PROFILE=1, medians over rounds)\n")
P("Shares are of `kernel.run.ns` (the scheduler's run wall). `CPU eng`/`ngspice eng`: the kernel's timed calls into each engine. `RUN_FOR`: Renode's RUN_FOR round trips. `EC other`: every other External Control request. `ng busy`: the ngspice solver thread's wake-to-park time. `forced`: accepted points whose step was cut or snapped to the target/lattice or limited by TMAX (cut_ramp and cut_table removed).\n")
hdr = ["case/mode", "N", "wall s (min-max)", "run s", "grants", "CPU eng", "ngspice eng", "kernel own", "out I/O", "RUN_FOR", "EC other",
       "RUN_FOR us/call", "EC us/req", "CPU sim/wall", "ng busy", "ng points", "pts/cell", "forced", "ng us/pt", "ng handoff us"]
P("| " + " | ".join(hdr) + " |")
P("|" + "---|" * len(hdr))
pc = lambda x: "" if x is None else f"{100*x:.1f}%"
for key, v in prof.items():
    d, raw = v["derived"], v["raw_median"]
    cpus = [k.split(".")[1] for k in d if k.startswith("cpu.") and k.endswith(".share.run_for")]
    c = cpus[0] if cpus else None
    sp = v["spread"].get("wall_s")
    ho = None
    ng = "ngspice.ngspice"
    if raw.get(f"{ng}.handoff.notifies.grant"):
        ho = (raw.get(f"{ng}.handoff.release_latency.ns", 0) + raw.get(f"{ng}.handoff.return_latency.ns", 0)) / raw[f"{ng}.handoff.notifies.grant"] / 1e3
    row = [key, str(len(v["rounds"])),
           f"{d['wall_s']:.2f} ({sp[0]:.2f}-{sp[1]:.2f})" if sp else f"{d.get('wall_s', 0):.2f}",
           f"{d['run_s']:.2f}", str(int(d["grants"])),
           pc(d.get(f"share.engine.{c}")), pc(d.get("share.engine.ngspice")), pc(d.get("share.kernel_own_excl_io")), pc(d.get("share.output_io")),
           pc(d.get(f"cpu.{c}.share.run_for")), pc(d.get(f"cpu.{c}.share.ec_other")),
           f"{d.get(f'cpu.{c}.run_for_us_per_call', 0):.0f}", f"{d.get(f'cpu.{c}.ec_us_per_request', 0):.0f}",
           f"{d.get(f'cpu.{c}.throughput_sim_per_wall', 0):.3f}", pc(d.get("ng.share.solver_busy")), str(int(d.get("ng.points", 0))),
           f"{d.get('ng.points_per_cell_mean', 0):.2f}", pc(d.get("ng.forced_share")), f"{d.get('ng.solver_us_per_point', 0):.1f}",
           "" if ho is None else f"{ho:.0f}"]
    P("| " + " | ".join(row) + " |")
P("")
# references against defaults
P("### A1b. One-cell reference against defaults (median wall s, whole `bb run`)\n")
P("| case | defaults | reference | ratio |")
P("|---|---|---|---|")
cases = sorted({k.split("/")[0] for k in prof})
for c in cases:
    a, b = prof.get(f"{c}/defaults"), prof.get(f"{c}/reference")
    if a and b:
        wa, wb = a["derived"]["wall_s"], b["derived"]["wall_s"]
        P(f"| {c} | {wa:.2f} | {wb:.2f} | {wb/wa:.1f}x |")
P("")
# EC per kind
P("### A1c. External Control round trips by kind (median n x mean us)\n")
P("| case/mode | per kind |")
P("|---|---|")
for key, v in prof.items():
    raw = v["raw_median"]
    cpus = [k.split(".")[1] for k in raw if k.startswith("renode.") and k.endswith(".run_for_calls")]
    if not cpus:
        continue
    pre = f"renode.{cpus[0]}.ec."
    kinds = []
    for k in sorted(raw):
        if k.startswith(pre) and k.endswith(".n") and k.count(".") == 4:
            kind = k[len(pre):-2]
            if kind == "all" or not raw[k]:
                continue
            kinds.append(f"{kind} {raw[k]:.0f} x {raw.get(pre + kind + '.ns', 0) / raw[k] / 1e3:.0f}")
    P(f"| {key} | {'; '.join(kinds)} |")
P("")

# --- A2 edges ---
P("## A2. Window-ending edge densities (edges.py, round-1 defaults against the one-cell reference)\n")
P("| case | grants | quiet cells | loop-capped cells (share) | awake cells (share) | watched edges in loop-capped | rho loop-capped | rho awake | gap median (cells) | S W=10ms loop_capped: grants-equiv / attempts | S W=10ms whole_run attempts |")
P("|---|---|---|---|---|---|---|---|---|---|---|")
for f in sorted(glob.glob("run-a/edges/*.json")):
    e = json.load(open(f))
    name = os.path.basename(f)[:-5]
    txt = open(f[:-5] + ".txt").read()
    def grab(pat):
        m = re.search(pat, txt)
        return m.groups() if m else None
    dflt = grab(r"defaults: (\d+) grants: quiet (\d+) grants / (\d+) cells, one_cell (\d+) grants / (\d+) cells")
    lc = grab(r"loop-capped one-cell stretches \(awake or back-off\): (\d+) \((\d+) cells, ([0-9.e-]+) of the run\); watched edges (\d+) in (\d+) cells, rho ([0-9.e-]+|None)")
    aw = grab(r"awake stretches: (\d+) \((\d+) cells, ([0-9.e-]+) of the run\); watched edges (\d+) in (\d+) cells, rho ([0-9.e-]+)")
    gap = grab(r"loop-capped one-cell stretches[^\n]*\n[^\n]*gaps between watched-edge cells inside them: n (\d+), min (\d+), median ([0-9.]+)")
    s_lc = grab(r"S W=10ms  loop_capped          windows\s+(\d+), rollbacks\s+(\d+), \+ kept\s+(\d+) = grants-equivalent\s+(\d+) \(attempts\s+(\d+)\)")
    s_wr = grab(r"S W=10ms  whole_run            windows\s+(\d+), rollbacks\s+(\d+), \+ kept\s+(\d+) = grants-equivalent\s+(\d+) \(attempts\s+(\d+)\)")
    P(f"| {name} | {dflt[0] if dflt else ''} | {dflt[2] if dflt else ''} | {lc[1]} ({100*float(lc[2]):.2f}%) | "
      f"{(aw[1] + ' (' + format(100*float(aw[2]), '.2f') + '%)') if aw else 'n/a'} | {lc[3]} | {lc[5]} | {aw[5] if aw else 'n/a'} | "
      f"{gap[2] if gap else '-'} | {s_lc[3] + ' / ' + s_lc[4] if s_lc else ''} | {s_wr[4] if s_wr else ''} |")
P("")

# --- A3 TMAX ---
P("## A3. The forced-point share: TMAX = k x L (BB_NGSPICE_TMAX_CELLS, measurement only)\n")
# sweep-k1.tsv is the first invocation, whose k > 1 runs failed in the driver (env argument order, exit 127)
# and were rerun as sweep.tsv: keep only its k = 1 rows.
sw = [r for r in tsv("tmax/sweep-k1.tsv") if r["k"] == "1"] + (tsv("tmax/sweep.tsv") if os.path.exists("tmax/sweep.tsv") else [])
base = {r["case"]: r for r in sw if r["k"] == "1"}
cmpj = json.load(open("tmax/compare.json")) if os.path.exists("tmax/compare.json") else {}
P("| k | case | bb rc | gate check | ng points | x k=1 | ngspice engine s | x k=1 | kernel run s | non-grant records == k=1 | pin_edges differing (max dt ns) | largest nets.csv |diff| |")
P("|---|---|---|---|---|---|---|---|---|---|---|---|")
for r in sw:
    b = base.get(r["case"])
    pts = int(r["ng_points"]) if r["ng_points"] else None
    bp = int(b["ng_points"]) if b and b["ng_points"] else None
    ng = int(r["ng_engine_ns"]) / 1e9 if r["ng_engine_ns"] else None
    bng = int(b["ng_engine_ns"]) / 1e9 if b and b["ng_engine_ns"] else None
    c = cmpj.get(f"k{r['k']}/{r['case']}")
    if c:
        worst = max(c["nets_cols"].items(), key=lambda kv: kv[1]["max_abs"]) if c["nets_cols"] else None
        cs = (("yes" if c["nongrant_identical"] else "no"),
              f"{c['pin_edges_differ']}/{c['pin_edges']} ({c['pin_edge_max_dt_ns']:.1f})" + (f" count -{c['pin_edges_count_mismatch']}" if c["pin_edges_count_mismatch"] else ""),
              f"{worst[0]} {worst[1]['max_abs']*1e3:.2f} mV @ {worst[1]['at_ms']} ms" if worst else "")
    else:
        cs = ("", "", "")
    chk = {"0": "PASS", "NA": "n/a"}.get(r["check_rc"], f"FAIL ({r['check_rc']})")
    P(f"| {r['k']} | {r['case']} | {r['rc']} | {chk} | {pts if pts is not None else ''} | {'' if not (pts and bp) else format(pts/bp, '.3f')} | "
      f"{'' if ng is None else format(ng, '.2f')} | {'' if not (ng and bng) else format(ng/bng, '.2f')} | {int(r['kernel_run_ns'])/1e9 if r['kernel_run_ns'] else 0:.2f} | {cs[0]} | {cs[1]} | {cs[2]} |")
P("")
P("### A3b. Gate-check output per run (last lines)\n")
for f in sorted(glob.glob("tmax/k*/*.check.txt") + glob.glob("tmax/k*/*/*.check.txt"), key=lambda s: (int(re.search(r"/k(\d+)/", s).group(1)), s)):
    lines = [l for l in open(f).read().splitlines() if l.strip()]
    keep = [l for l in lines if re.search(r"FAIL|PASS|fail|worst|max|error|rc ", l)][-6:]
    P(f"- `{f}`: " + " / ".join(x.strip()[:220] for x in keep))
P("")

# --- A4 ---
P("## A4. Profiler cost, host calibration, Renode throughput\n")
if os.path.exists("ab/ab.tsv"):
    ab = tsv("ab/ab.tsv")
    P("### Profiler A/B (bb's `s simulation`, N rounds interleaved; non-grant record hash per mode)\n")
    P("| case | off | counts | full | full/off | hashes equal across modes |")
    P("|---|---|---|---|---|---|")
    for c in sorted({r["case"] for r in ab}):
        s = {m: [float(r["sim_s"]) for r in ab if r["case"] == c and r["mode"] == m and r["sim_s"]] for m in ("off", "counts", "full")}
        h = {r["nongrant_sha"] for r in ab if r["case"] == c}
        mo, mc, mf = med(s["off"]), med(s["counts"]), med(s["full"])
        P(f"| {c} | {mo} {s['off']} | {mc} {s['counts']} | {mf} {s['full']} | {'' if not (mo and mf) else format(mf/mo, '.3f')} | {len(h) == 1} ({', '.join(sorted(h))}) |")
    P("")
if os.path.exists("bench/pingpong.txt"):
    P("### Host handoff calibration (bench/pingpong.c, 3 runs of 20 000 round trips)\n")
    P("```\n" + open("bench/pingpong.txt").read().strip() + "\n```\n")
if os.path.exists("emu/tput.tsv"):
    t = tsv("emu/tput.tsv")
    P("### Renode throughput on the spike board by Renode quantum (`--max-quantum 10ms`, 500 ms simulated, medians)\n")
    P("| firmware | quantum | RUN_FOR calls | RUN_FOR wall s | simulated s | sim/wall | us wall per quantum |")
    P("|---|---|---|---|---|---|---|")
    for fw in ("blinky", "busyloop"):
        for q in ("10us", "100us", "1ms"):
            rs = [r for r in t if r["fw"] == fw and r["quantum"] == q and r["rc"] == "0" and r["run_for_ns"]]
            if not rs:
                P(f"| {fw} | {q} | failed | | | | |")
                continue
            wall = med([int(r["run_for_ns"]) / 1e9 for r in rs])
            sim = med([int(r["sim_ns"]) / 1e9 for r in rs])
            qs = {"10us": 10e-6, "100us": 100e-6, "1ms": 1e-3}[q]
            P(f"| {fw} | {q} | {rs[0]['run_for_n']} | {wall:.3f} | {sim:.3f} | {sim/wall:.3f} | {wall/(sim/qs)*1e6:.1f} |")
    P("")
print("\n".join(out))
