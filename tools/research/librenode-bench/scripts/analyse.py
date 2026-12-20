#!/usr/bin/env python3
"""Summarise a librenode measurement directory (run.sh's output)."""
import json
import statistics as st
import sys
from pathlib import Path

d = Path(sys.argv[1])
rows = [l.rstrip("\n").split("\t") for l in (d / "runs.tsv").read_text().splitlines()[1:]]
by = {}
for rnd, mode, load, rc, wall in rows:
    rnd = int(rnd)
    if mode.startswith("co-"):
        order = mode[3:]
        j = json.loads((d / f"r{rnd}-{mode}" / f"{order}.json").read_text())
    else:
        j = json.loads((d / f"r{rnd}-{mode}.json").read_text())
    j["_load"] = load
    j["_wall"] = float(wall)
    by.setdefault(mode, {})[rnd] = j


def med(xs):
    xs = [x for x in xs if x is not None]
    return st.median(xs) if xs else None


def fmt(x, nd=1):
    return "-" if x is None else f"{x:.{nd}f}"


counted = lambda m: [by[m][r] for r in sorted(by[m]) if r > 0]
out = {}
print(f"rounds counted: {sorted(r for r in by['inproc-runfor'] if r > 0)}")
print()
print("mode               per-run median cell us (rounds)            median  | mean-of-cells median | p90 median | RUN_FOR | GET_TIME")
for m in ["inproc-runfor", "tcp-runfor", "inproc-held", "tcp-held", "inproc-whole", "co-ngspice-first", "co-ngspice-only"]:
    if m not in by:
        continue
    js = counted(m)
    cell = [j["cell"]["median_us"] for j in js]
    mean = [j["cell"]["mean_us"] for j in js]
    p90 = [j["cell"]["p90_us"] for j in js]
    rf = [((j.get("runfor") or j.get("renode_runfor")) or {}).get("median_us") for j in js]
    gt = [(j.get("gettime") or {}).get("median_us") for j in js]
    out[m] = dict(cell=med(cell), mean=med(mean), p90=med(p90), runfor=med(rf), gettime=med(gt), cells=cell)
    print(f"{m:18} {' '.join(fmt(c) for c in cell):42} {fmt(med(cell)):>7} | {fmt(med(mean)):>8} | {fmt(med(p90)):>8} | {fmt(med(rf))} | {fmt(med(gt))}")
    if m.startswith("co-"):
        sp = [j["ngspice"]["median_us"] for j in js]
        print(f"{'':18} ngspice part median per run: {' '.join(fmt(x) for x in sp)} -> {fmt(med(sp))}")

print()
print("paired per-round ratios (same round):")
for a, b in [("inproc-runfor", "tcp-runfor"), ("inproc-held", "tcp-held"), ("inproc-held", "inproc-runfor"), ("tcp-held", "tcp-runfor")]:
    rs = [by[a][r]["cell"]["median_us"] / by[b][r]["cell"]["median_us"] for r in sorted(by[a]) if r > 0]
    print(f"  {a} / {b}: median {med(rs):.3f}  [{min(rs):.3f}-{max(rs):.3f}]  per round {' '.join(f'{x:.3f}' for x in rs)}")
rs = [by["inproc-runfor"][r]["runfor"]["median_us"] / by["tcp-runfor"][r]["runfor"]["median_us"] for r in sorted(by["inproc-runfor"]) if r > 0]
print(f"  RUN_FOR alone inproc / tcp: median {med(rs):.3f} [{min(rs):.3f}-{max(rs):.3f}]")
rs = [by["inproc-runfor"][r]["gettime"]["median_us"] / by["tcp-runfor"][r]["gettime"]["median_us"] for r in sorted(by["inproc-runfor"]) if r > 0]
print(f"  GET_TIME alone inproc / tcp: median {med(rs):.3f} [{min(rs):.3f}-{max(rs):.3f}]")

print()
print("loop wall time (s) for the 22 000 cells, medians:")
for m in by:
    print(f"  {m:18} {fmt(med([j['loop_s'] for j in counted(m)]), 2)}")

print()
print("startup (s), medians:")
for m in ["inproc-runfor", "inproc-held"]:
    js = counted(m)
    print(f"  {m:18} init {fmt(med([j['startup_s']['init'] for j in js]),2)} session {fmt(med([j['startup_s']['session'] for j in js]),2)} ready {fmt(med([j['startup_s']['ready'] for j in js]),2)}")
for m in ["tcp-runfor", "tcp-held"]:
    js = counted(m)
    print(f"  {m:18} spawn-to-accept {fmt(med([j['startup_s']['accept'] for j in js]),2)} ready {fmt(med([j['startup_s']['ready'] for j in js]),2)}")

print()
print("CPU over the loop (s, medians; inproc: the whole process; tcp: client and Renode):")
for m in ["inproc-runfor", "inproc-held", "tcp-runfor", "tcp-held"]:
    js = counted(m)
    if m.startswith("inproc"):
        u = med([j["rusage_after_loop"]["utime_s"] - j["rusage_before_loop"]["utime_s"] for j in js])
        s = med([j["rusage_after_loop"]["stime_s"] - j["rusage_before_loop"]["stime_s"] for j in js])
        cs = med([j["rusage_after_loop"]["nvcsw"] - j["rusage_before_loop"]["nvcsw"] for j in js])
        print(f"  {m:18} user {fmt(u,2)} sys {fmt(s,2)} vol.switches {cs}")
    else:
        u = med([j["rusage_after_loop"]["utime_s"] - j["rusage_before_loop"]["utime_s"] for j in js])
        s = med([j["rusage_after_loop"]["stime_s"] - j["rusage_before_loop"]["stime_s"] for j in js])
        ru = med([j["renode_cpu_after_loop"]["utime_s"] - j["renode_cpu_before_loop"]["utime_s"] for j in js])
        rs_ = med([j["renode_cpu_after_loop"]["stime_s"] - j["renode_cpu_before_loop"]["stime_s"] for j in js])
        cs = med([j["rusage_after_loop"]["nvcsw"] - j["rusage_before_loop"]["nvcsw"] for j in js])
        print(f"  {m:18} client user {fmt(u,2)} sys {fmt(s,2)} vol.switches {cs}; Renode user {fmt(ru,2)} sys {fmt(rs_,2)}")
for m in ["co-ngspice-first", "co-ngspice-only"]:
    js = counted(m)
    u = med([j["rusage_after_loop"]["utime_s"] - j["rusage_before_loop"]["utime_s"] for j in js])
    s = med([j["rusage_after_loop"]["stime_s"] - j["rusage_before_loop"]["stime_s"] for j in js])
    print(f"  {m:18} user {fmt(u,2)} sys {fmt(s,2)} (from cell 2000 on)")

print()
print("memory and threads (medians):")
for m in ["inproc-runfor", "inproc-held", "co-ngspice-first", "co-ngspice-only"]:
    js = counted(m)
    print(f"  {m:18} VmHWM {med([j['status']['vmhwm_kb'] for j in js])} kB, threads {med([j['status']['threads'] for j in js])}")
for m in ["tcp-runfor", "tcp-held"]:
    js = counted(m)
    print(f"  {m:18} Renode VmHWM {med([j['renode_status']['vmhwm_kb'] for j in js])} kB threads {med([j['renode_status']['threads'] for j in js])}; client VmHWM {med([j['client_status']['vmhwm_kb'] for j in js])} kB")

print()
print("runtime and GC counts:")
for m in ["inproc-runfor", "inproc-held", "tcp-runfor", "tcp-held"]:
    js = counted(m)
    print(f"  {m:18} " + " | ".join(str(j.get("runtime_after")) for j in js))

print()
print("loads before each counted run (1-min):")
for m in by:
    print(f"  {m:18} " + " ".join(by[m][r]["_load"].split()[0] for r in sorted(by[m]) if r > 0))

print()
print("checks:")
bad = []
for m in by:
    for r, j in by[m].items():
        if j.get("errors"):
            bad.append((m, r, j["errors"]))
        if not m.startswith("co-") and j.get("end_time_ns") != j.get("end_time_expected_ns"):
            bad.append((m, r, "end time"))
        if m.endswith("held") and j.get("holds") != 22001:
            bad.append((m, r, f"holds {j.get('holds')}"))
        if m.startswith("inproc") and (j.get("handler_foreign_tid_calls") or j.get("bad")):
            bad.append((m, r, "handler thread or bad request"))
        if m.startswith("tcp") and "renode-1.17.1" not in j.get("renode_exe", ""):
            bad.append((m, r, "renode exe " + j.get("renode_exe", "")))
        if m.startswith("inproc") and not any("renode-1.17.1/libcoreclr" in x for x in j.get("maps", [])):
            bad.append((m, r, "maps"))
print("  problems:", bad if bad else "none")
edges = {m: {r: json.dumps([[e[0], e[1]] for e in by[m][r]["edges"]]) for r in by[m]} for m in by if m != "co-ngspice-only"}
allv = {v for m in edges for v in edges[m].values()}
print("  distinct PA5 edge lists across all runs:", len(allv), next(iter(allv)))
deliv = {m: sorted({json.dumps([e[2] for e in by[m][r]["edges"]]) for r in by[m]}) for m in by if m != "co-ngspice-only" and not m.startswith("co-")}
print("  delivered cells per mode:", deliv)
json.dump(out, open(d / "summary.json", "w"), indent=1)
