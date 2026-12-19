#!/usr/bin/env python3
"""edges.py on a hand-made run pair whose answers were worked out by hand (README: "Tests").

    test_edges.py [work_dir]      (default: ./scratch-matrix/tiny next to this file)

L = 10 us, 1 ms = 100 cells. Board: U1 (CPU), M1 (a device).
  outputs: PA5 -> OUT (analog glue: watched); PA7 no net (probe-only); PA6 -> DIG, `*bb digital`,
           no reader (probe-only); PA8 -> DEV, `*bb digital`, read by M1.IN (watched, device);
           PA5#oe edges in the records (watched, engine-internal)
  inputs:  PB0 <- SENSE (analog threshold, records on U1.PB0); PB1 <- HN driven by M1.HOME_N
           (records on M1.HOME_N); PA0 adc_in
Defaults grants (cells): (0,1] engine:ngspice, (1,2] (2,3] loop_quantum, (3,40] engine:U1,
  (40,41]..(44,45] loop_quantum, (45,60] stop:ngspice, (60,61] loop_quantum, (61,62] engine:U1
  (a one-cell quiet grant), (62,100] t_end: 13 grants; one-cell 9 grants / 9 cells in the stretches
  [0,3) [40,45) [60,61); quiet 4 grants / 91 cells.
Watched edges: PA5 in cells 1, 40, 43; PA8 in cell 40; PA5#oe in cell 60 (5 edges, cells
  {1, 40, 43, 60}). Probe-only edges: PA7 cell 50, PA6 cell 2. Inputs: U1.PB0 cell 44 (ngspice),
  M1.HOME_N cell 30 (device). A second run whose plan line has no feedback loop: all acyclic.
bb's quiet sets line: {U1} 3 (1 with an early stop), {devices} 1 (0 with an early stop). Attribution:
  the two engine:U1 grants -> {U1}; stop:ngspice (a producer) -> {U1} (both sets lack ngspice, only
  {U1} has a producer); {U1} is then full, so the t_end grant -> {devices}: {U1} 3 grants / 37 + 15 +
  1 = 53 cells, {devices} 1 grant / 38 cells.

"runstate": the same grants and edges plus U1.#run (1 out of reset): fall 1L+2, rise 40L+3, fall
  43L+5, rise 60L+1, fall 60L+9 (5 more watched edges, in cells 1, 40, 43, 60, 60). Awake cells 0, 1,
  40-43, 60 (7, all one-cell); asleep one-cell cells 2 and 44 (each after its stretch's last awake
  cell); awake stretches [0,2) [40,44) [60,61); 10 watched edges in 4 distinct cells inside them:
  rho 10/7, gaps {3}. #run high (L+2) + (3L+2) + 8 fs = 0.04 of the run. S at W = 200 us over the awake
  cells: 4 windows, 4 rollbacks, + 13 - 7 = 6 grants kept = 10; hold: 3 windows + 6 = 9.

"backoff": plan U1 -> ngspice (one candidate), quiet sets {U1} 2 (2 with an early stop), bb's Query
  count 9. Grants: (0,1] (1,2] (2,3] loop_quantum, (3,40] engine:U1, (40,41]..(56,57] loop_quantum
  (17), (57,90] engine:U1, (90,91]..(99,100] loop_quantum (10, the last ends at t_end). Back-off
  replay (skip = min(2^misses, 64)): failed Queries at cells 0 | 40, 43, 48 | 90, 93, 98 (7), the two
  quiet grants are Queries: 9. Cells after each stretch's last failed Query: 2 + 8 + 1 = 11, up to
  it 30 - 11 = 19. #run: fall 1L+5, rise 40L+1, fall 44L+9, rise 46L+3, fall 50L+7, rise 90L+2:
  awake cells 0, 1, 40-44, 46-50, 90-99 (22); asleep one-cell cells 2, 45 and 51-56 (8: 45 between
  awake cells, 7 after the last awake cell, inside the bound); every failed-Query cell awake.
"""

import json
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
L = 10_000_000_000

BOARD = """* tiny hand-made board for test_edges.py
*bb part U1 package=st/stm32f103c8
*bb part M1 package=dms/detent-mechanism
*bb pin U1.PA5 net=OUT model=digital_out
*bb pin U1.PA7 model=digital_out
*bb pin U1.PA6 net=DIG model=digital_out
*bb digital DIG
*bb pin U1.PA8 net=DEV model=digital_out
*bb digital DEV
*bb pin M1.IN net=dev model=digital_in
*bb pin M1.HOME_N net=HN model=digital_out
*bb digital HN
*bb pin U1.PB1 net=HN model=digital_in
*bb pin U1.PB0 net=SENSE model=digital_in
*bb pin U1.PA0 net=AIN model=adc_in
R1 OUT SENSE 1k
C1 SENSE 0 1u
"""

DEFAULT_GRANTS = [(0, 1, "engine:ngspice"), (1, 2, "loop_quantum"), (2, 3, "loop_quantum"),
                  (3, 40, "engine:U1")] + [(k, k + 1, "loop_quantum") for k in range(40, 45)] + [
                  (45, 60, "stop:ngspice"), (60, 61, "loop_quantum"), (61, 62, "engine:U1"),
                  (62, 100, "t_end")]

EDGES = [  # (cell, offset fs, net, driver, level)
    (1, 1, "U1.PA5", "U1.PA5", 1),
    (2, 1, "U1.PA6", "U1.PA6", 1),
    (30, 9, "M1.HOME_N", "devices.M1.HOME_N", 0),
    (40, 5, "U1.PA8", "U1.PA8", 1),
    (40, 7, "U1.PA5", "U1.PA5", 0),
    (43, 1, "U1.PA5", "U1.PA5", 1),
    (44, 123, "U1.PB0", "ngspice.U1.PB0", 1),
    (50, 3, "U1.PA7", "U1.PA7", 1),
    (60, 1, "U1.PA5#oe", "U1.PA5#oe", 0),
]


RUN_EDGES = [(1, 2, "U1.#run", "U1.#run", 0), (40, 3, "U1.#run", "U1.#run", 1), (43, 5, "U1.#run", "U1.#run", 0),
             (60, 1, "U1.#run", "U1.#run", 1), (60, 9, "U1.#run", "U1.#run", 0)]

BACKOFF_GRANTS = [(k, k + 1, "loop_quantum") for k in range(3)] + [(3, 40, "engine:U1")] + [
    (k, k + 1, "loop_quantum") for k in range(40, 57)] + [(57, 90, "engine:U1")] + [
    (k, k + 1, "loop_quantum") for k in range(90, 100)]
BACKOFF_EDGES = [(1, 5, "U1.#run", "U1.#run", 0), (40, 1, "U1.#run", "U1.#run", 1), (44, 9, "U1.#run", "U1.#run", 0),
                 (46, 3, "U1.#run", "U1.#run", 1), (50, 7, "U1.#run", "U1.#run", 0), (90, 2, "U1.#run", "U1.#run", 1)]


def write_run(d, grants, plan, quiet, edges=None, quiet_sets=None, queries=9):
    os.makedirs(d, exist_ok=True)
    recs = [(g0 * L, 0, {"type": "grant", "t_fs": g0 * L, "until_fs": g1 * L, "limited_by": lim})
            for g0, g1, lim in grants]
    recs += [(c * L + o, 1, {"type": "pin_edge", "t_fs": c * L + o, "net": n, "driver": dr, "level": lv})
             for c, o, n, dr, lv in (EDGES if edges is None else edges)]
    recs.sort(key=lambda r: (r[0], r[1]))
    with open(os.path.join(d, "events.jsonl"), "w") as f:
        for _, _, r in recs:
            f.write(json.dumps(r, separators=(",", ":")) + "\n")
    with open(os.path.join(d, "stdout.txt"), "w") as f:
        f.write(f"bb run: simulated 1ms in {len(grants)} grants (max quantum 10ms, renode quantum 10us, "
                f"plan {plan}, lookahead on)\n")
        if quiet is not None:
            f.write(f"bb run: lookahead: {queries} grants with a Query, {quiet} quiet grants, 0 promises broken\n")
        if quiet_sets:
            f.write(f"bb run: lookahead: quiet sets: {quiet_sets}\n")
    with open(os.path.join(d, "cmd.txt"), "w") as f:
        f.write(f"bb run --netlist {os.path.join(os.path.dirname(d), 'board.cir')} --target U1 --for 1ms "
                f"--out {d}\n")


def check(name, got, want, fails):
    ok = got == want
    print(f"test_edges: {'ok  ' if ok else 'FAIL'} {name}: {got!r}" + ("" if ok else f" (want {want!r})"))
    if not ok:
        fails.append(name)


def run(work, sub, *extra, ref="reference", tag="", expect_fail=False):
    out = os.path.join(work, sub + tag + ".json")
    p = subprocess.run([sys.executable, os.path.join(HERE, "edges.py"), os.path.join(work, sub, "defaults"),
                        ref if ref == "-" else os.path.join(work, sub, ref), "--json", out, *extra],
                       capture_output=True, text=True)
    sys.stdout.write(p.stdout)
    if expect_fail:
        return p
    if p.returncode:
        sys.stderr.write(p.stderr)
        sys.exit(f"test_edges: edges.py failed ({p.returncode})")
    with open(out) as f:
        return json.load(f)


def main():
    work = sys.argv[1] if len(sys.argv) > 1 else os.path.join(HERE, "scratch-matrix", "tiny")
    fails = []
    ref_grants = [(k, k + 1, "loop_quantum") for k in range(100)]
    sets2 = "{U1} 3 (1 with an early stop), {devices} 1 (0 with an early stop)"
    for sub, plan, quiet, grants, edges, qs, nq in (
            ("cyclic", "U1 -> ngspice -> devices, feedback loop", 4, DEFAULT_GRANTS, EDGES, sets2, 9),
            ("acyclic", "U1 -> ngspice -> devices", None, DEFAULT_GRANTS, EDGES, None, 9),
            ("runstate", "U1 -> ngspice -> devices, feedback loop", 4, DEFAULT_GRANTS, EDGES + RUN_EDGES, sets2, 9),
            ("backoff", "U1 -> ngspice, feedback loop", 2, BACKOFF_GRANTS, BACKOFF_EDGES,
             "{U1} 2 (2 with an early stop)", 9)):
        os.makedirs(os.path.join(work, sub), exist_ok=True)
        with open(os.path.join(work, sub, "board.cir"), "w") as f:
            f.write(BOARD)
        write_run(os.path.join(work, sub, "defaults"), grants, plan, quiet, edges, qs, nq)
        write_run(os.path.join(work, sub, "reference"), ref_grants, plan, None, edges)

    r = run(work, "cyclic", "--windows", "1ms,200us")
    cls = {o["net"]: o["class"] for o in r["bindings"]["outputs"]}
    check("output classes", cls, {"U1.PA5": "watched", "U1.PA7": "probe_only", "U1.PA6": "probe_only",
                                  "U1.PA8": "watched", "U1.PA5#oe": "watched"}, fails)
    check("input record nets", {i["net"]: i["record_nets"] for i in r["bindings"]["inputs"]},
          {"U1.PB1": ["M1.HOME_N"], "U1.PB0": ["U1.PB0"], "U1.PA0": []}, fails)
    w = r["reference"]["watched_edges"]
    check("watched edges", (w["total"], w["cells_with_edge"], w["by_net"]),
          (5, 4, {"U1.PA5": 3, "U1.PA5#oe": 1, "U1.PA8": 1}), fails)
    check("probe-only edges", r["reference"]["probe_only_edges"], 2, fails)
    ic = r["reference"]["input_crossings"]
    check("input crossings", (ic["total"], ic["by_driver"]),
          (2, {"devices.M1.HOME_N": 1, "ngspice.U1.PB0": 1}), fails)
    c = r["defaults"]["classes"]
    check("classes", {k: (v["grants"], v["cells"]) for k, v in c.items()},
          {"quiet": (4, 91), "one_cell": (9, 9), "acyclic": (0, 0)}, fails)
    check("quiet matches bb's summary", c["quiet"].get("matches_stdout"), True, fails)
    o = r["loop_capped_stretches"]
    check("stretches", (o["count"], o["cells"], o["length_cells"]["min"], o["length_cells"]["median"],
                        o["length_cells"]["max"]), (3, 9, 1, 3, 5), fails)
    check("edges in stretches", (o["watched_edges"], o["cells_with_watched_edge"], o["watched_edges_sharing_a_cell"],
                                 o["input_crossings"]), (5, 4, 1, 1), fails)
    check("rho", (o["rho_edges_per_cell"], o["rho_edge_cells_per_cell"]), (0.555556, 0.444444), fails)
    check("gaps inside stretches", (o["gaps_between_watched_edges"]["count"], o["gaps_between_watched_edges"]["max"]),
          (1, 3), fails)
    check("leading / trailing", (o["leading_cells_before_first_edge"]["max"],
                                 o["leading_cells_before_first_edge"]["count"],
                                 o["trailing_cells_after_last_edge"]["max"],
                                 o["edge_free_stretches"]["count"]), (1, 3, 1, 0), fails)
    g = r["watched_edge_gaps_whole_run"]["cells"]
    check("gaps whole run", (g["count"], g["min"], g["median"], g["max"]), (3, 3, 17, 39), fails)

    def s(W, scope, inputs, variant=None):
        for x in r["algorithm_s"]:
            if x["W"] == W and x["scope"] == scope and x.get("variant") == variant and \
                    (variant or x["end_at_input_crossings"] == inputs):
                return x
        raise KeyError((W, scope, inputs, variant))

    S = lambda x: (x["windows"], x["rollbacks"], x.get("windows_ended_by_input"))  # noqa: E731
    q = r["defaults"]["classes"]["quiet"]
    check("quiet sets attributed", [(x["set"], x["grants_attributed"], x["cells_attributed"], x["cpu_in_q"])
                                    for x in q["by_set"]], [("{U1}", 3, 53, True), ("{devices}", 1, 38, False)], fails)
    check("quiet sets unattributed", q["unattributed"]["grants"], 0, fails)
    check("no run state", (r["run_state"], r["awake_stretches"], r["asleep_one_cell_cells"]), (None, None, None), fails)
    check("replay not applicable (devices in the plan)", r["query_backoff"]["applicable"], False, fails)
    check("S 1ms whole run", S(s("1ms", "whole_run", False)), (5, 4, 0), fails)
    check("S 1ms whole run edges inside", s("1ms", "whole_run", False)["watched_edges_inside_windows"], 5, fails)
    check("S 1ms whole run +inputs", S(s("1ms", "whole_run", True)), (7, 4, 2), fails)
    check("S 200us whole run", S(s("200us", "whole_run", False)), (7, 4, 0), fails)
    check("S 200us whole run +inputs", S(s("200us", "whole_run", True)), (9, 4, 2), fails)
    x = s("200us", "loop_capped", False)
    check("S 200us loop-capped", (S(x), x["grants_equivalent"], x["attempts"], x["defaults_grants"]),
          ((6, 4, 0), 10, 14, 13), fails)
    check("S 200us loop-capped +inputs", S(s("200us", "loop_capped", True)), (6, 4, 1), fails)
    h = s("200us", "loop_capped", None, "hold (section 5.2 as written)")
    check("S 200us hold", (h["windows"], h["rollbacks"], h["grants_equivalent"]), (3, 4, 7), fails)
    check("no awake scope without #run", any(x["scope"] == "awake" for x in r["algorithm_s"]), False, fails)
    check("pin_edge records equal", r["pin_edges_equal"], True, fails)

    r = run(work, "acyclic")
    c = r["defaults"]["classes"]
    check("acyclic classes", {k: (v["grants"], v["cells"]) for k, v in c.items()},
          {"quiet": (0, 0), "one_cell": (0, 0), "acyclic": (13, 100)}, fails)
    check("acyclic stretches", r["loop_capped_stretches"]["count"], 0, fails)
    check("acyclic S 1ms whole run", S(s("1ms", "whole_run", False)), (5, 4, 0), fails)

    # The '-' reference: the defaults run's own edges (equal to the reference's here).
    r = run(work, "cyclic", "--windows", "1ms,200us", ref="-", tag="-noref")
    check("'-' reference: watched edges and stretches",
          (r["reference"]["watched_edges"]["total"], r["loop_capped_stretches"]["watched_edges"],
           r["pin_edges_equal"], r["reference"]["grants"]), (5, 5, None, None), fails)
    check("'-' reference without hashcheck.txt warns", any("hashcheck" in w for w in r["warnings"]), True, fails)

    # The awake split from #run.
    r = run(work, "runstate", "--windows", "1ms,200us")
    rs = r["run_state"]
    check("run state", (rs["edges"], rs["wakes"], rs["initial_level"], rs["fraction_high"], rs["awake_cells"]),
          (5, 2, 1, 0.04, 7), fails)
    check("cells by class and #run", r["cells_by_class_and_run_state"],
          {"one_cell": {"cells": 9, "awake": 7, "asleep": 2}, "quiet {U1}": {"cells": 53, "awake": 0, "asleep": 53},
           "quiet {devices}": {"cells": 38, "awake": 0, "asleep": 38}}, fails)
    o = r["awake_stretches"]
    check("awake stretches", (o["count"], o["cells"], o["length_cells"]["min"], o["length_cells"]["median"],
                              o["length_cells"]["max"]), (3, 7, 1, 2, 4), fails)
    check("awake edges and rho", (o["watched_edges"], o["cells_with_watched_edge"], o["rho_edges_per_cell"],
                                  o["rho_edge_cells_per_cell"], o["input_crossings"]), (10, 4, 1.428571, 0.571429, 0),
          fails)
    check("awake gaps", (o["gaps_between_watched_edges"]["count"], o["gaps_between_watched_edges"]["max"],
                         o["leading_cells_before_first_edge"]["max"], o["trailing_cells_after_last_edge"]["max"]),
          (1, 3, 1, 0), fails)
    check("loop-capped rho with #run edges", (r["loop_capped_stretches"]["watched_edges"],
                                              r["loop_capped_stretches"]["rho_edges_per_cell"]), (10, 1.111111), fails)
    a_ = r["asleep_one_cell_cells"]
    check("asleep one-cell cells", (a_["cells"], a_["before_first_awake_cell"], a_["between_awake_cells"],
                                    a_["after_last_awake_cell"], a_["per_wake"], a_["share_of_one_cell_cells"]),
          (2, 0, 0, 2, 1.0, 0.222222), fails)
    x = s("200us", "awake", False)
    check("S 200us awake", (S(x), x["watched_edges_inside_windows"], x["other_grants_kept"], x["grants_equivalent"],
                            x["attempts"]), ((4, 4, 0), 10, 6, 10, 14), fails)
    h = s("200us", "awake", None, "hold (section 5.2 as written)")
    check("S 200us awake hold", (h["windows"], h["rollbacks"], h["grants_equivalent"]), (3, 4, 9), fails)

    # --run-state-from: borrowed when the grant records are identical, refused otherwise.
    r = run(work, "cyclic", "--run-state-from", os.path.join(work, "runstate", "defaults"), tag="-borrow")
    check("borrowed run state", (r["run_state"]["awake_cells"], r["run_state"]["source"].startswith("borrowed"),
                                 r["asleep_one_cell_cells"]["cells"]), (7, True, 2), fails)
    p = run(work, "cyclic", "--run-state-from", os.path.join(work, "backoff", "defaults"), tag="-refuse",
            expect_fail=True)
    check("--run-state-from with other grants refused", (p.returncode != 0, "differ" in p.stderr), (True, True), fails)

    # The Query back-off replay (one candidate).
    r = run(work, "backoff")
    qb = r["query_backoff"]
    check("replay", (qb["applicable"], qb["queries_reconstructed"], qb["matches_bb"], qb["failed_queries"],
                     qb["quiet_grants_inside_a_replayed_skip"]), (True, 9, True, 7, 0), fails)
    check("replay bound", (qb["cells_after_last_failed_query"], qb["cells_up_to_last_failed_query"],
                           qb["failed_query_cells_awake"], qb["backoff_tails_after_last_failed_query"]),
          (11, 19, 7, True), fails)
    a_ = r["asleep_one_cell_cells"]
    check("backoff asleep cells", (a_["cells"], a_["between_awake_cells"], a_["after_last_awake_cell"],
                                   r["run_state"]["awake_cells"], r["awake_stretches"]["count"]), (8, 1, 7, 22, 4), fails)

    print(f"test_edges: {'PASS' if not fails else 'FAIL: ' + ', '.join(fails)}")
    sys.exit(1 if fails else 0)


if __name__ == "__main__":
    main()
