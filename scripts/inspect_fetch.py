#!/usr/bin/env python3
"""The board inspector's fetch at a GDB stop (ADR-017 G4, G5).

    inspect_fetch.py <url> <dir> <tag> [--wait-s 5] [--svgs]

Called from GDB's `shell` while GDB holds the CPU, so the run is halted for
as long as this takes. It long-polls `snapshot.json` until the snapshot is
settled and carries a PC (at most --wait-s seconds), reads it twice more
(the two reads must be byte-identical: nothing moves during a halt), and
saves, under <dir>:

- <tag>.snapshot.json, the settled body as served;
- <tag>.board.json;
- with --svgs, <tag>.sheet-<board>-<sheet>.svg for every drawn page (its
  key, board.json's pages[].sheet), and <tag>.pcb-<board>-<side>.svg for
  every view of every drawn layout (ADR-017 Amendment 3);
- <tag>.fetch.json, what happened: {"ok", "why", "polls", "version",
  "reads_equal"}. The gate (scripts/inspect_test.py) reads it; this script
  always exits 0, because GDB's `shell` cannot stop a batch session.

Only the standard library; every request goes to the URL bb printed, with
no proxy.
"""
import json
import sys
import time
import urllib.request
from pathlib import Path


# The loopback listener bb printed, never through $http_proxy (urllib would
# send http://127.0.0.1 to a proxy unless no_proxy lists it).
LOOPBACK = urllib.request.build_opener(urllib.request.ProxyHandler({}))


def get(url, timeout=15):
    with LOOPBACK.open(url, timeout=timeout) as r:
        return r.read(), r.headers.get("X-Bb-Version")


def main():
    args = sys.argv[1:]
    svgs = "--svgs" in args
    args = [a for a in args if a != "--svgs"]
    wait_s = 5.0
    if "--wait-s" in args:
        i = args.index("--wait-s")
        wait_s = float(args[i + 1])
        del args[i : i + 2]
    url, out, tag = args
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    res = {"ok": False, "why": None, "polls": 0, "version": None, "reads_equal": None}
    try:
        deadline = time.monotonic() + wait_s
        version = None
        body = None
        while True:
            q = "snapshot.json"
            left = int(max(0.0, deadline - time.monotonic()) * 1000)
            if version is not None:
                q += f"?since={version}&wait_ms={min(left, 1000)}"
            body, version = get(url + q)
            res["polls"] += 1
            s = json.loads(body)
            halt = s["cpu"]["halt"]
            if s["settled"] and halt is not None and halt["pc"] is not None:
                break
            if time.monotonic() >= deadline:
                res["why"] = (
                    f"not settled with a PC within {wait_s} s: state {s['state']}, settled "
                    f"{s['settled']}, halt {json.dumps(halt)}"
                )
                break
        res["version"] = version
        # Two more reads during the halt: the same bytes and version.
        again = [get(url + "snapshot.json") for _ in range(2)]
        res["reads_equal"] = all(b == body and v == version for b, v in again)
        (out / f"{tag}.snapshot.json").write_bytes(body)
        board, _ = get(url + "board.json")
        (out / f"{tag}.board.json").write_bytes(board)
        if svgs:
            for b in json.loads(board)["boards"]:
                for p in b["pages"]:
                    if p["svg"]:
                        svg, _ = get(url + p["svg"])
                        (out / f"{tag}.sheet-{b['board']}-{p['sheet']}.svg").write_bytes(svg)
                for v in (b.get("pcb") or {}).get("views", []):
                    if v["svg"]:
                        svg, _ = get(url + v["svg"])
                        (out / f"{tag}.pcb-{b['board']}-{v['side']}.svg").write_bytes(svg)
        res["ok"] = res["why"] is None
    except Exception as e:  # noqa: BLE001 (any failure is reported to the gate)
        res["why"] = f"{type(e).__name__}: {e}"
    (out / f"{tag}.fetch.json").write_text(json.dumps(res, sort_keys=True) + "\n")
    print(f"inspect_fetch: {tag}: {'ok' if res['ok'] else 'FAIL: ' + str(res['why'])}", flush=True)


if __name__ == "__main__":
    main()
