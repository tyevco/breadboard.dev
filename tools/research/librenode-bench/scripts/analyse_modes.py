"""Tabulate the round-2 lead runs: mode, Renode binary, PA5 edges with the
cell each was delivered in, holds, errors, per-cell medians (N = 1).

    python3 -I analyse.py <runs dir> <reference edges file>
"""
import json
import pathlib
import sys

runs = pathlib.Path(sys.argv[1])
ref = pathlib.Path(sys.argv[2]).read_bytes()
rows = [l.split("\t") for l in (runs / "runs.tsv").read_text().splitlines()[1:]]
print("tag | exe | mode_after | edges (t_ns,level,cell) | holds | errors/bad | "
      "foreign | end_ns | edges==ref | cell median us | runfor median us")
for r in rows:
    tag = r[0]
    d = json.loads((runs / f"{tag}.json").read_text())
    exe = d.get("renode_exe") or "(in process: librenode 1.17.1)"
    exe = exe.split("/.local/opt/")[-1]
    edges = [tuple(e) for e in d["edges"]]
    same = (runs / f"{tag}.edges").read_bytes() == ref
    print(" | ".join(str(x) for x in [
        tag, exe, d.get("emulation_mode_after"), edges, d.get("holds"),
        (d.get("errors") or []) + (d.get("bad") or []),
        d.get("handler_foreign_tid_calls", "-"), d.get("end_time_ns"), same,
        (d.get("cell") or {}).get("median_us"),
        (d.get("runfor") or {}).get("median_us"),
    ]))
