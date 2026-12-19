#!/usr/bin/env python3
"""Aggregate BB_PROFILE stderr blocks of a run_matrix.sh out_dir (Phase A item 1).

    prof_agg.py <out_dir> [--json all.json] [--md summary.md]

For every <case>/<mode>/r<k>/ it parses stderr.txt ('bb profile: <key> <value>'), time.txt and
stdout.txt, takes the per-key median over rounds, and derives the shares Phase A asks for:

- of kernel.run (the scheduler's run wall): each engine's call time (engine.<n>.total.ns), the
  kernel's own time without output I/O (kernel.own_excl_io.ns), and output I/O (probes + emit);
- the CPU engine (renode.<cpu>): RUN_FOR wall (ec.run_for.ns), the other External Control
  requests (ec.all.ns - ec.run_for.ns), its throughput (simulated ns per RUN_FOR wall ns);
- ngspice: the solver thread's busy time (solver.busy.ns), the kernel side's wait (kernel.wait.ns),
  accepted points, points per cell, the forced share (forced.n minus cut_ramp/cut_table, whose
  points sit on input corners and stay at any TMAX), rejected points.

Medians of a ratio are taken over the per-round ratios. Rounds whose rc != 0 are dropped (reported).
"""
import json, os, re, statistics, sys

def num(v):
    try:
        return int(v)
    except ValueError:
        try:
            return float(v)
        except ValueError:
            return v

def parse_run(d):
    prof = {}
    p = os.path.join(d, "stderr.txt")
    if os.path.exists(p):
        for line in open(p, errors="replace"):
            if not line.startswith("bb profile: "):
                continue
            parts = line[len("bb profile: "):].rstrip("\n").split(" ", 1)
            if len(parts) != 2 or parts[0] in ("begin", "end"):
                continue
            prof[parts[0]] = num(parts[1])
    t = {}
    p = os.path.join(d, "time.txt")
    if os.path.exists(p):
        for line in open(p):
            if ":" in line:
                k, v = line.rsplit(":", 1)
                t[k.strip()] = v.strip()
    so = open(os.path.join(d, "stdout.txt")).read() if os.path.exists(os.path.join(d, "stdout.txt")) else ""
    m = re.search(r"simulated (\S+) .* in (\d+) grants", so)
    return prof, t, so

def g(p, k, default=0):
    v = p.get(k, default)
    return v if isinstance(v, (int, float)) else default

def derive(p, t):
    r = {}
    run = g(p, "kernel.run.ns")
    if not run:
        return r
    r["wall_s"] = float(t.get("Elapsed (wall clock) seconds", "nan"))
    r["startup_s"] = (g(p, "bb.startup_renode.ns") + g(p, "bb.startup_ngspice.ns")) / 1e9
    r["run_s"] = run / 1e9
    r["grants"] = g(p, "kernel.grants")
    engines = sorted({k.split(".")[1] for k in p if k.startswith("engine.") and k.endswith(".total.ns")})
    cpus = sorted({k.split(".")[1] for k in p if k.startswith("renode.") and k.endswith(".run_for_calls")})
    for e in engines:
        r[f"share.engine.{e}"] = g(p, f"engine.{e}.total.ns") / run
    r["share.kernel_own_excl_io"] = g(p, "kernel.own_excl_io.ns") / run
    r["share.output_io"] = (g(p, "kernel.exchange.probes.ns") + g(p, "kernel.exchange.emit.ns")) / run
    r["share.query"] = g(p, "kernel.query.ns") / run
    for c in cpus:
        rf = g(p, f"renode.{c}.ec.run_for.ns")
        sim = sum(g(p, f"renode.{c}.run_for.{cl}.sim_ns") for cl in ("c1", "c2_10", "c11p"))
        r[f"cpu.{c}.share.run_for"] = rf / run
        r[f"cpu.{c}.share.ec_other"] = (g(p, f"renode.{c}.ec.all.ns") - rf) / run
        r[f"cpu.{c}.ec_requests_per_grant"] = g(p, f"renode.{c}.ec.all.n") / max(1, r["grants"])
        r[f"cpu.{c}.ec_us_per_request"] = g(p, f"renode.{c}.ec.all.ns") / max(1, g(p, f"renode.{c}.ec.all.n")) / 1e3
        r[f"cpu.{c}.throughput_sim_per_wall"] = sim / rf if rf else float("nan")
        r[f"cpu.{c}.run_for_us_per_call"] = rf / max(1, g(p, f"renode.{c}.ec.run_for.n")) / 1e3
        r[f"cpu.{c}.share.advance_other"] = g(p, f"renode.{c}.advance.other.ns") / run
        polls = sum(v for k, v in p.items() if k.startswith(f"renode.{c}.poll.") and k.endswith(".ns") and isinstance(v, int))
        r[f"cpu.{c}.share.polls"] = polls / run
    n = "ngspice.ngspice"
    if f"{n}.points.total" in p:
        pts = g(p, f"{n}.points.total")
        r["ng.points"] = pts
        r["ng.share.solver_busy"] = g(p, f"{n}.solver.busy.ns") / run
        r["ng.share.kernel_wait"] = g(p, f"{n}.kernel.wait.ns") / run
        r["ng.solver_us_per_point"] = g(p, f"{n}.solver.busy.ns") / max(1, pts) / 1e3
        forced = g(p, f"{n}.forced.n") - g(p, f"{n}.forced.cut_ramp") - g(p, f"{n}.forced.cut_table")
        r["ng.forced_share"] = forced / max(1, pts)
        r["ng.points_per_cell_mean"] = g(p, f"{n}.per_cell.sum") / max(1, g(p, f"{n}.per_cell.n"))
        r["ng.per_cell_p50"] = g(p, f"{n}.per_cell.p50")
        r["ng.per_cell_p99"] = g(p, f"{n}.per_cell.p99")
        r["ng.rejected"] = g(p, f"{n}.rejected.nonconv") + g(p, f"{n}.rejected.trunc")
        r["ng.removable_r10_share"] = g(p, f"{n}.quiet.removable_r10") / max(1, pts)
        r["ng.removable_r100_share"] = g(p, f"{n}.quiet.removable_r100") / max(1, pts)
        r["ng.handoffs"] = g(p, f"{n}.handoff.notifies.grant")
        r["ng.handoff_us"] = (g(p, f"{n}.handoff.release_latency.ns") + g(p, f"{n}.handoff.return_latency.ns")) / max(1, g(p, f"{n}.handoff.notifies.grant")) / 1e3
    r["kernel_us_per_grant_excl_io"] = g(p, "kernel.own_excl_io.ns") / max(1, r["grants"]) / 1e3
    r["profile_overhead_share"] = sum(g(p, k) for k in p if k.endswith("instant_reads_approx")) * g(p, "profile.instant_ns") / run
    return r

def med(xs):
    xs = [x for x in xs if isinstance(x, (int, float)) and x == x]
    return statistics.median(xs) if xs else None

def main():
    out = sys.argv[1]
    a = sys.argv[2:]
    jpath = a[a.index("--json") + 1] if "--json" in a else None
    mdpath = a[a.index("--md") + 1] if "--md" in a else None
    res = {}
    for case in sorted(os.listdir(out)):
        cd = os.path.join(out, case)
        if not os.path.isdir(cd) or case in ("projects", "fw-tree"):
            continue
        for mode in ("defaults", "reference"):
            md = os.path.join(cd, mode)
            if not os.path.isdir(md):
                continue
            rounds, dropped = [], []
            for rk in sorted(os.listdir(md)):
                d = os.path.join(md, rk)
                if not os.path.isdir(d):
                    continue
                p, t, so = parse_run(d)
                if t.get("Exit status", "0") not in ("0",) or "kernel.run.ns" not in p:
                    dropped.append(rk)
                    continue
                rounds.append((rk, p, derive(p, t)))
            if not rounds:
                continue
            keys = sorted(set().union(*[set(x[1]) for x in rounds]))
            raw = {k: med([x[1].get(k) for x in rounds]) for k in keys}
            dkeys = sorted(set().union(*[set(x[2]) for x in rounds]))
            dv = {k: med([x[2].get(k) for x in rounds]) for k in dkeys}
            spread = {k: (min(x[2][k] for x in rounds if k in x[2]), max(x[2][k] for x in rounds if k in x[2]))
                      for k in ("wall_s", "run_s") if all(k in x[2] for x in rounds)}
            res[f"{case}/{mode}"] = {"rounds": [x[0] for x in rounds], "dropped": dropped,
                                     "derived": dv, "spread": spread, "raw_median": raw}
    if jpath:
        json.dump(res, open(jpath, "w"), indent=1, sort_keys=True)
    lines = []
    hdr = ["case/mode", "N", "wall s", "run s", "grants", "CPU eng", "ngspice eng", "other eng", "kernel own", "out I/O",
           "RUN_FOR", "EC other", "EC req/grant", "us/EC req", "CPU sim/wall", "ng busy", "ng pts", "pts/cell", "forced", "ng us/pt"]
    lines.append("| " + " | ".join(hdr) + " |")
    lines.append("|" + "---|" * len(hdr))
    pc = lambda x: "" if x is None else f"{100*x:.1f}%"
    f = lambda x, n=2: "" if x is None else (f"{x:.{n}f}" if isinstance(x, float) else str(x))
    for key, v in res.items():
        d = v["derived"]
        cpu = [k.split(".")[1] for k in d if k.startswith("cpu.") and k.endswith(".share.run_for")]
        c = cpu[0] if cpu else None
        eng = {k.split(".", 2)[2]: x for k, x in d.items() if k.startswith("share.engine.")}
        cpu_e = eng.get(c) if c else None
        ng_e = eng.get("ngspice")
        other = sum(x for k, x in eng.items() if k not in (c, "ngspice")) if eng else None
        row = [key, str(len(v["rounds"])), f(d.get("wall_s")), f(d.get("run_s")), f(d.get("grants"), 0),
               pc(cpu_e), pc(ng_e), pc(other), pc(d.get("share.kernel_own_excl_io")), pc(d.get("share.output_io")),
               pc(d.get(f"cpu.{c}.share.run_for") if c else None), pc(d.get(f"cpu.{c}.share.ec_other") if c else None),
               f(d.get(f"cpu.{c}.ec_requests_per_grant") if c else None, 1), f(d.get(f"cpu.{c}.ec_us_per_request") if c else None, 1),
               f(d.get(f"cpu.{c}.throughput_sim_per_wall") if c else None, 3),
               pc(d.get("ng.share.solver_busy")), f(d.get("ng.points"), 0), f(d.get("ng.points_per_cell_mean"), 2),
               pc(d.get("ng.forced_share")), f(d.get("ng.solver_us_per_point"), 1)]
        lines.append("| " + " | ".join(row) + " |")
    s = "\n".join(lines) + "\n"
    if mdpath:
        open(mdpath, "w").write(s)
    print(s)

main()
