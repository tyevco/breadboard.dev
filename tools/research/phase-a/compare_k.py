#!/usr/bin/env python3
"""Compare a TMAX sweep run (k > 1) with its k = 1 run (Phase A item 3).

    compare_k.py <sweep_out> [--json out.json]

For every <sweep_out>/k<k>/<case> with a matching k1/<case>:
- non-grant records: identical or not; pin_edge records by (net, level) matched in order, the count
  that differ and the largest |dt| (fs); records of other types compared as sets of lines;
- nets.csv: same rows (t_fs) or not; per column the largest |difference| and its time;
- the gate check's exit status (from <case>.check.txt is not recorded; the sweep.tsv has it).
"""
import csv, json, os, sys

def records(d):
    out = []
    p = os.path.join(d, "events.jsonl")
    for line in open(p):
        if '"type":"grant"' in line:
            continue
        out.append(line.rstrip("\n"))
    return out

def edges(lines):
    e = {}
    other = []
    for l in lines:
        r = json.loads(l)
        if r.get("type") == "pin_edge":
            e.setdefault((r["net"], r["level"]), []).append(r["t_fs"])
        else:
            other.append(l)
    return e, other

def nets(d):
    with open(os.path.join(d, "nets.csv")) as f:
        rd = csv.reader(f)
        hdr = next(rd)
        rows = [row for row in rd]
    return hdr, rows

def compare(a, b):
    r = {}
    ra, rb = records(a), records(b)
    r["nongrant_identical"] = ra == rb
    ea, oa = edges(ra)
    eb, ob = edges(rb)
    nd, mx, missing = 0, 0, 0
    for k in sorted(set(ea) | set(eb)):
        xa, xb = ea.get(k, []), eb.get(k, [])
        if len(xa) != len(xb):
            missing += abs(len(xa) - len(xb))
        for ta, tb in zip(xa, xb):
            if ta != tb:
                nd += 1
                mx = max(mx, abs(ta - tb))
    r["pin_edges"] = sum(len(v) for v in ea.values())
    r["pin_edges_differ"] = nd
    r["pin_edges_count_mismatch"] = missing
    r["pin_edge_max_dt_ns"] = mx / 1e6
    sa, sb = set(oa), set(ob)
    r["other_records_only_k1"] = len(sa - sb)
    r["other_records_only_k"] = len(sb - sa)
    r["other_types_differing"] = sorted({json.loads(x).get("type") for x in (sa ^ sb)})
    ha, rowa = nets(a)
    hb, rowb = nets(b)
    r["nets_same_rows"] = ha == hb and len(rowa) == len(rowb) and all(x[0] == y[0] for x, y in zip(rowa, rowb))
    cols = {}
    if ha == hb:
        for j, name in enumerate(ha[1:], 1):
            m, tm = 0.0, None
            for x, y in zip(rowa, rowb):
                try:
                    dv = abs(float(x[j]) - float(y[j]))
                except ValueError:
                    continue
                if dv > m:
                    m, tm = dv, int(x[0])
            cols[name] = {"max_abs": m, "at_ms": None if tm is None else tm / 1e12}
    r["nets_cols"] = cols
    r["nets_max_abs"] = max((c["max_abs"] for c in cols.values()), default=None)
    return r

def main():
    out = sys.argv[1]
    jp = sys.argv[sys.argv.index("--json") + 1] if "--json" in sys.argv else None
    res = {}
    base = os.path.join(out, "k1")
    for kd in sorted(os.listdir(out), key=lambda s: (len(s), s)):
        if not kd.startswith("k") or kd == "k1" or not os.path.isdir(os.path.join(out, kd)):
            continue
        for root, dirs, files in os.walk(os.path.join(out, kd)):
            if "events.jsonl" in files:
                case = os.path.relpath(root, os.path.join(out, kd))
                a = os.path.join(base, case)
                if os.path.exists(os.path.join(a, "events.jsonl")):
                    res[f"{kd}/{case}"] = compare(a, root)
    for k, v in res.items():
        worst = sorted(v["nets_cols"].items(), key=lambda kv: -kv[1]["max_abs"])[:3]
        print(f"{k}: nongrant {'==' if v['nongrant_identical'] else '!='}; pin_edges {v['pin_edges']} "
              f"differ {v['pin_edges_differ']} (count mismatch {v['pin_edges_count_mismatch']}, max dt {v['pin_edge_max_dt_ns']:.3f} ns); "
              f"other records -{v['other_records_only_k1']}/+{v['other_records_only_k']} {v['other_types_differing']}; "
              f"nets rows {'same' if v['nets_same_rows'] else 'DIFFER'}; worst cols "
              + ", ".join(f"{n}={c['max_abs']*1e3:.3f} mV@{c['at_ms']}ms" for n, c in worst))
    if jp:
        json.dump(res, open(jp, "w"), indent=1, sort_keys=True)

main()
