# Phase A measurement scripts

There are two scripts for the research report's Phase A (section 8): the run driver and the edge-density analysis. A third file, `test_edges.py`, is the hand-made test of the analysis. Paths in this file are relative to this directory. Citations are `file:line` in the breadboard.dev checkout at 5942ce8.

The previous versions of the three files are in `prev-fix-matrix/`. This version fixes one review finding: edges.py called every loop-capped one-cell cell "an awake CPU" and every quiet cell "a promise". Both are wrong. A one-cell stretch also holds the Query back-off tail, where the CPU already sleeps. And a quiet grant with `Q = {devices}` does not promise anything for the CPU. See "Grant and cell classes" and the results at the end. run_matrix.sh needed no change.

## run_matrix.sh

```
run_matrix.sh [options] <repo_root> <bb_binary> <out_dir> [N] [case[:mode] ...]
```

The script runs every selected case twice:

- in mode `defaults` (bb's defaults);
- in mode `reference` (the case's one-cell reference, exactly as its gate defines it).

It runs N rounds, interleaved round-robin. Round k runs every selected (case, mode) once, in table order, defaults before reference. The order is deterministic and does not depend on the order of the command line.

It uses `<bb_binary>` for everything (`bb open --check`, `bb flash`, `bb run`). Every `bb run` gets `env -u BB_RENODE_POOL`, so every Renode is fresh. Its working directory is `<out_dir>/<case>/<mode>/`.

Options (anywhere on the command line):

| Option | Meaning |
| --- | --- |
| `--force` | Rerun selected cases/modes that already have results; their directories are deleted first. Without it the script refuses with exit code 3 before running anything. |
| `--fw-from DIR` | Take the gate ELFs from DIR (a tree with the repository's layout, such as an earlier `<out_dir>/fw-tree`). |
| `--fw-export` | Build the gate ELFs in `<out_dir>/fw-tree`, from `git -C <repo_root> archive HEAD` of the five firmware directories of the Makefile's `firmware` target (Makefile:116-121). This writes nothing into the checkout. |
| `--list` | Print the case table (both commands, hash files, sources) and exit. With the three positional arguments it prints real paths. It never builds or runs anything. |
| `--dry-run` | Print the run list with the exact commands; prepare and run nothing. |

**What it writes into `<repo_root>`.** Without `--fw-from` or `--fw-export`, when a gate ELF is missing it runs `make -C <repo_root> firmware`, as the task asked. That is the only write it can make into `<repo_root>`. Use `--fw-export` to leave the checkout untouched. The prebuilt dial-me-spinner ELFs always come from `<repo_root>`.

**Project copies.** Project cases run on copies in `<out_dir>/projects/`, made exactly as their gate scripts make them. The prepare log is at `<out_dir>/projects/<name>.prepare.log`.

| Copy | Made as in |
| --- | --- |
| `e1-proj-ok` | scripts/dms_rail.sh:55-68 |
| `e2-proj-50ms` | scripts/dms_vsense.sh:91-128 |
| `nrf-idd-duty` | scripts/pi_idd.sh:47-58 |

Each copy is `bb open --check`ed, then the image is recorded with `bb flash`.

### Cases

`run_matrix.sh --list` prints the exact arguments and the `file:line` source of each.

| Case | Reference flag | Committed hashes (defaults / reference) |
| --- | --- | --- |
| spike | `--max-quantum 10us` | spike/outputs.sha256 all / spike/partition.sha256 all |
| feedback | `--lookahead off` | feedback/outputs.sha256 nongrant / all |
| feedback_poll | `--lookahead off` | feedback/outputs.sha256 nongrant / all |
| adc | `--lookahead off --adc-push every` | adc/outputs.sha256 nongrant / all |
| nrf-feedback | `--lookahead off` | nrf-feedback/outputs.sha256 nongrant / all |
| nrf-saadc | `--lookahead off --adc-push every` | nrf-saadc/outputs.sha256 nongrant / all |
| nrf-idd-fast | `--max-quantum 10us --lookahead off` | none (no committed hashes; the fast bench is pi_idd's negative control) |
| nrf-idd-pi | `--max-quantum 10us --lookahead off` | pi-idd/duty/outputs.sha256 nongrant / all |
| e1-ok-cold | `--max-quantum 10us` | dms-rail/ok-cold/outputs.sha256 nongrant / all |
| e2-s50 | `--lookahead off --adc-push every` | dms-vsense/s50/outputs.sha256 nongrant / all |
| e3-typ | `--lookahead off` | dms-home/typ/outputs.sha256 nongrant / all |
| e3-step | `--lookahead off` | dms-home/step/outputs.sha256 nongrant / all |

Hash modes:

- `all`: every line of the hash file (`nets.csv`, `events.jsonl`, `nets.vcd`, and `non-grant-records` where listed) through `sha256sum -c`.
- `nongrant`: every line except `events.jsonl`, because grant records differ by design between partitions (AGENTS.md "Calling a run equivalent").

### Outputs

**`<out_dir>/<case>/<mode>/r<k>/`** holds bb's own outputs (`events.jsonl`, `nets.csv`, `nets.vcd`, and `run.json`/`deck.cir` for projects) and these files:

| File | Contents |
| --- | --- |
| `cmd.txt` | The exact command, shell-quoted. `edges.py` reads its bindings from it. |
| `stdout.txt` | bb's summary lines: grants, plan, lookahead, quiet grants and the `quiet sets` line, wall time, peak RSS. bb writes all of these to stdout (cli/src/main.rs:2089-2114). ADR-014 says the quiet-sets line goes to stderr (docs/adr/014-multi-producer-quiet-grants.md:503-505), but the code writes it to stdout. |
| `stderr.txt` | bb's notes and warnings, plus whatever a `BB_PROFILE=1` build writes. The installed `bb` writes nothing for `BB_PROFILE`. |
| `time.txt` | `/usr/bin/time -v` output. This host has no `/usr/bin/time`, so a python3 `os.wait4` fallback writes the same field names (Elapsed (wall clock) time, User/System time, Maximum resident set size), plus `Elapsed (wall clock) seconds:` and `Exit status:`. |
| `non-grant-records` | `grep -v '"type":"grant"' events.jsonl`. |
| `hashcheck.txt` | `sha256sum -c` output. |

**`<out_dir>/runs.tsv`** has one row per run:

| Column | Meaning |
| --- | --- |
| round | k |
| case, mode | as selected |
| rc | bb's exit status |
| wall_s | wall time of the whole `bb run` (`time.txt`) |
| user_s, sys_s | CPU seconds of bb and its children |
| max_rss_kb | `ru_maxrss` from wait4: the largest single process among bb and its reaped children, which is in practice Renode (about 380-630 MB). It is not bb's own RSS. |
| grants | from `bb run: simulated ... in N grants` |
| bb_startup_s, bb_sim_s, bb_total_s | from `bb run: wall time X s total (Y s engine startup, Z s simulation)` |
| bb_peak_rss_kb | from `bb run: peak RSS N kB (bb's VmHWM)` |
| hash | PASS, FAIL, none (no hash file) or RUNFAIL (non-zero rc or no `events.jsonl`) |
| load1 | 1-minute load average just before the run |
| dir | the run directory, relative to `<out_dir>` |

**`<out_dir>/host.txt`** gets one block per invocation:

- the date, argv, `uname -a`, nproc, CPU model and MemTotal;
- the repository path, `git rev-parse HEAD` and the count of changed or untracked paths (`git --no-optional-locks status`, so no index lock is taken);
- bb's sha256, the Renode and libngspice paths;
- the firmware tree and the sha256 of every ELF used;
- the timer, the round count and the run list, and every `BB_*` variable;
- then one line per run, appended just before it starts: `r<k> <case> <mode>: <1, 5, 15 min load>`.

**`<out_dir>/fw-build.log`** is the firmware build log (with `--fw-export`).

The progress line per run is printed as `run_matrix: [i/total] r<k> <case> <mode>: rc, wall, max RSS, grants, sim, hashes, load`. Exit codes:

| Code | Meaning |
| --- | --- |
| 0 | every run had rc 0 and no hash FAIL |
| 1 | a run failed or a hash mismatched |
| 2 | usage error |
| 3 | results already exist (no `--force`) |
| 4 | firmware build failed |
| 5 | project preparation failed |

## edges.py

```
edges.py <run_dir_defaults> <run_dir_reference | -> [--json out.json] [--netlist F | --project D --bench B]
         [--cpu NAME] [--watched a,b] [--probe-only a,b] [--windows 1ms,10ms] [--lattice 10us]
         [--run-state-from DIR] [--max-stretches 20]
```

It uses the standard library only (Python 3.11 or later, for `tomllib`). It reads:

- both runs' `events.jsonl`;
- bb's summary lines from `stdout.txt` plus `stderr.txt` (run_matrix), or from `<run_dir>.log` (the gate scripts' layout);
- the bindings, from the board file or the project and bench named in `cmd.txt`, or from `--netlist`, `--project` and `--bench`.

The CPU is `--target` from `cmd.txt`, else `run.json`'s `targets[].instance` with the `board:` prefix stripped, else `--cpu`. The report goes to stdout (`edges: ...` lines), and `--json` writes everything below.

**`-` instead of a reference.** Then the watched edges and the input crossings come from the defaults run's own `pin_edge` records. The gates require those records to equal the one-cell reference's (AGENTS.md: the non-grant records byte-identical). edges.py checks run_matrix's `hashcheck.txt` in the defaults directory. If every line is `OK` and one of them is `events.jsonl` (hash mode `all`) or `non-grant-records` (mode `nongrant`), the edges are the committed reference's. Otherwise it warns. This makes E2 s50 and E3 typ analysable without their one-cell references, which take minutes.

**`--run-state-from DIR`** borrows `<cpu>.#run` from another run. Use it when the defaults run has no `#run` records, for example nrf-idd at the fast bench, which has no `pin_edge` records at all. edges.py refuses unless DIR's grant records equal the defaults run's, record for record. The nrf-idd fast and pi defaults runs have byte-identical grant records (1 774 each).

### How it decides

**Lattice.** L comes from bb's summary (`renode quantum 10us`). Cell m is `(mL, (m+1)L]`. An edge at `t` lies in cell `ceil(t/L) - 1` (spec/event-stream.md:80: `t_fs` is in `(previous boundary, g]`).

**Watched outputs.** A CPU `digital_out` is watched if another engine consumes it:

- its net is in the analog scope, so it gets glue. In a board file that means every `net=` net except a `*bb digital` one (ADR-014 D4). In a project it means the bench's `[analog] nets`, or every bound net when the bench has none (cli/src/elab.rs:956-964).
- a device `digital_in` is on the same circuit net. That is a direct route (cli/src/devices.rs:39-64); net names compare case-insensitively, as there.
- a bench `[[action]]` has `after.edge` on the output (bbbench/src/engine.rs:61-64).
- it is an engine-internal `#` output that appears in the records: `#oe`, `#smp`, `#run`, `#hfxo`, `#nvmc`, `#saadc` or `#pof*`. The engine reports these only when the analog side binds them.

Otherwise the output is probe-only: either it has no `net=` (only its kernel net `<cpu>.<pin>` exists), or it is on a digital-only net nobody reads. A CPU-driven `pin_edge` net with no binding is `unclassified`. Use `--watched` or `--probe-only` to override any of these.

How devices are recognised:

- In a board file, a non-CPU part with `*bb pin` lines is a device.
- In a project, a `[[device]]`'s pin direction is inferred from the one-driver rule. On a net a CPU `digital_out` drives, the device reads. On a net a CPU `digital_in` reads, the device drives.

**CPU inputs** are the `pin_edge` records not driven by the CPU, on one of two nets:

- the CPU input's kernel net `<cpu>.<pin>`. These are the analog threshold crossings, with driver `ngspice.<cpu>.<pin>`, and bench playback or `set` into the pin (cli/src/elab.rs:2357-2358).
- the device kernel net `<dev>.<pin>` that a direct route feeds into a CPU input (driver `devices.<dev>.<pin>`).

ADC pushes are not records:

- At `--adc-push every` they are one per lattice point.
- At `change` they are estimated only when the `adc_in` net is probed at the lattice rate. On the nRF52840 (key: whole microvolts, cli/src/board.rs:1243-1249) the estimate equals the lattice points where the probed value changed. On the STM32 (key: the 12-bit code, cli/src/board.rs:1272-1279) it is an upper bound.

**Grant and cell classes** follow bbcore/src/scheduler.rs. If the plan has no feedback loop (bb's plan line lacks `feedback loop`), every grant is `acyclic`. In a cyclic plan:

- `quiet` is a grant longer than one cell, a `stop:*` grant (a quiet grant stopped early), or a one-cell grant limited by `engine:<X>` where X is a promising engine. Promising engines are the CPU, `devices` and `bench`. Their `t_safe` is `Time::MAX` (engines/cpu-renode/src/lib.rs:3529-3537, bbdev/src/engine.rs:341-343, bbbench/src/engine.rs:326-328), so `engine:<X>` for them can only be X's promise. ngspice keeps the default `quiet_until = now` (bbcore/src/engine.rs:218), and its finite `t_safe` (engines/analog-ngspice/src/lib.rs:2633-2645) is the only source of `engine:ngspice`.
- `one_cell` is everything else: `loop_quantum`, `engine:ngspice`, and one-cell `sample`, `max_quantum` or `t_end`. This is a **loop-capped** cell. It is NOT necessarily an awake CPU. It can also be:
  - the Query back-off tail: the CPU fell asleep, but the kernel skips its Queries for `min(2^misses, 64)` loop-capped grants after each miss (bbcore/src/scheduler.rs:139, 893-915);
  - a cell where another candidate (a device) could not promise (E3 typ: the 160 one-cell grants are around M1's 54 samples, docs/adr/014-multi-producer-quiet-grants.md:419-423).

The quiet count is checked against bb's `N quiet grants` line. It matched on every run tested.

**Quiet sets.** A quiet grant's quiet set Q is not in its record. bb prints the sets it used, with counts: `quiet sets: {U10} 2 (2 with an early stop), {devices} 271 (0 with an early stop)` (cli/src/main.rs:1960-1981, 2114). Note that "with an early stop" counts the grants that had a producer P (`p.stop.is_some()`, cli/src/main.rs:1976; scheduler.rs:700). It does not count the grants that actually stopped early; those are the `stop:<P>` records. edges.py attributes each quiet grant to a set:

- `engine:<X>`, with X a promising engine: X's promise bounded G, so X is in Q.
- `stop:<X>`: X is the producer, so X is not in Q, and the set has a producer.
- Then unit propagation on the counts. A set with no capacity left drops out of every grant's candidates. When the totals agree, a set whose remaining capacity equals the number of unassigned grants that can still be in it takes all of them.
- What remains is reported as `unattributed`. No run tested had any.

Each set is labelled by whether it holds the CPU:

- **CPU in Q**: the CPU promised quiet outputs (asleep, or idle until its promise).
- **CPU not in Q** (E3 typ's `{devices}`, 271 grants, 269 837 of its 270 000 cells): the CPU runs unpromised through the grant, awake or asleep. These cells are no promise of the CPU's.

**Run state (`#run`).** This applies where `<cpu>.#run` is in the defaults run's records (nrf-idd at pi, the only matrix case that binds it), or is borrowed with `--run-state-from`. Cell m is **awake** if `#run` is 1 at some instant of `(mL, (m+1)L]`: the level carried in from edges at `t <= mL` is 1, or an edge in the cell sets it to 1. The level before the first record is that record's complement, because a trace's levels alternate (bbcore/src/scheduler.rs:1689 `check_trace`); `#run` is 1 out of reset (engines/cpu-renode/platforms/bb_nrf52_state.cs:30-33, :126). Each loop-capped cell is then either awake or **asleep**, and an asleep cell is counted by its place in its loop-capped stretch:

- before the stretch's first awake cell;
- between awake cells (a sleep the Query did not see);
- after the last awake cell (the back-off tail).

edges.py also cross-tabulates every cell's class (quiet by set, one-cell, acyclic) against awake/asleep.

**Stretches.** There are two kinds:

- **Loop-capped stretches** are maximal runs of consecutive one-cell grants. They hold awake cells and the back-off tail. They are reported on every board, labelled "awake or back-off".
- **Awake stretches** are maximal runs of consecutive loop-capped cells that are awake. They are reported only where `#run` is known.

On each kind, edges.py computes rho, the run lengths between watched edges, the leading and trailing cells, and the edge-free stretches. The watched edges come from the reference run (or the defaults run with `-`) and are placed on the defaults run's cells. That is valid because the `pin_edge` records are identical (`pin_edges_equal`).

**Query back-off replay** (`query_backoff`). This applies only when the plan is a feedback loop of exactly the CPU and ngspice with lookahead on. Then the CPU is the only lookahead candidate: ngspice cannot be one, because its `Q = {ngspice}` needs Renode to stop early and Renode cannot (bbcore/src/engine.rs:257-259, bbcore/src/scheduler.rs:800-811). edges.py replays the back-off from the grant records:

- A grant is a Query opportunity when the loop cap binds, `floor_L(g) > now + L` (scheduler.rs:597-600). From the records, that is every quiet grant (a quiet grant needs a Query) and every one-cell `loop_quantum` grant not ending at t_end. A cap that ties with t_end is labelled `loop_quantum` by rank (scheduler.rs:1665-1680) but asks nothing.
- At an opportunity with skip > 0, the skip counts down. Otherwise the CPU is queried: a quiet grant is a useful promise (misses = 0); a one-cell grant is a miss (misses += 1, skip = min(2^misses, 64)).
- The replayed Query count must equal bb's `N grants with a Query`. Otherwise the replay is not used. One thing the records cannot show is a `loop_quantum` grant whose non-loop bound is an ngspice breakpoint in `(now + L, now + 2L)`; such a grant asks nothing, and the count check catches it.

A failed Query at the start of cell m means the CPU's promise ended before `(m+1)L` (scheduler.rs:900-903). So the CPU is awake in cell m, or wakes in it. This is an inference; on nrf-idd it holds for 205 of 205 failed Queries. Hence a stretch's back-off tail lies after its last failed Query, which gives two bounds:

- back-off cells ≤ `cells_after_last_failed_query`;
- awake cells ≥ `failed_queries`.

These are the only awake/back-off figures for boards without `#run`. The replay matched bb's count on all seven single-CPU loops tested.

**Algorithm S** (report section 5.2) is simulated on cells, for each `--windows` W and three scopes:

- A window from T0 ends at the earliest of: T0 + W; `ceil_L` of the first watched edge in it, which ends at cell m + 1 and counts as a rollback; or, in the `+inputs` variant, `ceil_L` of the first CPU input crossing in it (no rollback). If an edge and an input fall in the same cell, the edge wins.
- The next window starts where this one ended.
- Scope `loop_capped` tiles the loop-capped stretches (this was `awake_only` before). It keeps the other grants (quiet, acyclic) as they are. On a board with a back-off tail, it gives S credit for cells that a cheaper back-off fix would remove.
- Scope `awake` (only where `#run` is known) tiles only the awake stretches. It keeps every other grant as it is, including the asleep one-cell grants, which are a back-off question, not S's.
- Scope `whole_run` tiles `[0, end)`.
- The `hold` rows are section 5.2 as written, for `loop_capped` and `awake`: fixed windows of W per stretch, with every distinct watched-edge cell inside a stretch counted as a hold/rollback.

### Output fields (JSON; the stdout report prints the same numbers)

**Top level**

| Field | Meaning |
| --- | --- |
| `defaults_dir`, `reference_dir` | absolute run directories (`reference_dir` null with `-`) |
| `edges_source` | `kind` (reference run, or defaults run), `dir`, and with `-` the `hashcheck`: `lines`, `all_ok`, `pin_edge_records_checked` |
| `lattice_fs` | L in fs |
| `t_end_fs` | end of the run |
| `cells` | `ceil(t_end / L)` |
| `plan.cyclic`, `plan.source` | whether the plan has a feedback loop, and where that came from |
| `plan.line`, `plan.engines` | bb's plan text, and the engines in it |
| `plan.quiet_sets` | bb's `quiet sets` line as printed |
| `plan.promisers` | engine names whose `engine:` grants are promises |
| `cpu` | CPU engine name(s) |
| `bindings.*` | as before: `kind`, `path`, `bench`, `analog_nets`, `digital_only`, `bench_triggers`, `outputs[]`, `inputs[]` |
| `watched_nets`, `probe_only_nets`, `unclassified_nets` | kernel net names |
| `pin_edges_equal` | the two runs' `pin_edge` records are identical as a multiset (null with `-`) |
| `warnings` | off-lattice grants, a quiet-count mismatch, a quiet-sets count mismatch, an unchecked `-` reference, a replay that does not match bb |

`bindings.outputs[]` and `bindings.inputs[]` keep the fields `net`, `bound_net`, `model`, `binding`, `class`, `consumers`, `reason`, `edges_reference`, and `net`, `bound_net`, `model`, `in_analog_scope`, `record_nets`, `via`, `crossings_reference`.

**`reference`**: `grants`, `limited_by` (null with `-`), `watched_edges` (`total`, `at_t0`, `by_net`, `rising`, `falling`, `cells_with_edge`, `per_cell`, `times_fs`), `probe_only_edges`, `input_crossings` (`total`, `by_net`, `by_driver`, `cells_with_crossing`, `per_cell`, `times_fs`), `adc_pushes[]` and `other_records`. These are unchanged, except that `cpu_run_state` moved to `run_state`.

**`defaults`**

| Field | Meaning |
| --- | --- |
| `grants`, `summary`, `limited_by` | grant count, the summary file read, and a count per `limited_by` value |
| `classes.<quiet\|one_cell\|acyclic>` | `grants` and `cells` of each class; `one_cell.label` says "loop-capped ... awake CPU or back-off" |
| `classes.quiet.stdout_quiet_grants`, `.matches_stdout` | bb's quiet count, and whether it matches |
| `classes.quiet.by_set[]` | one per bb quiet set: `set`, `members`, `bb_grants`, `bb_with_producer`, `cpu_in_q`, `label`, `grants_attributed`, `cells_attributed`, `stop_records`, `limited_by` |
| `classes.quiet.unattributed` | `grants`, `cells`, `candidate_sets`, `limited_by` of the quiet grants not attributable to one set |
| `adc_pushes[]` | as in `reference` |

**`run_state`** (null without `#run`): `cpu`, `source` (the defaults run's records, or `borrowed`), `dir`, `edges`, `wakes` (rising edges), `initial_level`, `fraction_high` (share of the run with `#run` = 1), `awake_cells`, `awake_share`.

**`cells_by_class_and_run_state`** (null without `#run`): for each cell class (`quiet {<set>}`, `one_cell`, `acyclic`), its `cells`, `awake` and `asleep`.

**`loop_capped_stretches`** and **`awake_stretches`** (the latter null without `#run`):

| Field | Meaning |
| --- | --- |
| `label` | what the stretches are |
| `count`, `cells` | number of stretches and their total cells |
| `share_of_run` | stretch cells ÷ run cells |
| `length_cells`, `length_hist` | stretch lengths |
| `watched_edges` | watched edges inside the stretches |
| `cells_with_watched_edge` | distinct cells among them |
| `watched_edges_sharing_a_cell` | watched edges minus distinct edge cells |
| `rho_edges_per_cell` | ρ = watched edges ÷ stretch cells |
| `rho_edge_cells_per_cell` | distinct edge cells ÷ stretch cells |
| `input_crossings` | input crossings inside the stretches |
| `gaps_between_watched_edges`, `gaps_hist` | the run-length distribution: cells between consecutive distinct watched-edge cells inside one stretch |
| `leading_cells_before_first_edge` | from a stretch's start to its first edge cell (censored) |
| `trailing_cells_after_last_edge` | from a stretch's last edge cell to its end (censored) |
| `edge_free_stretches` | lengths of stretches with no watched edge |
| `first_stretches[]` | the first `--max-stretches` (20): `from_fs`, `to_fs`, `cells`, `watched_edges`, `input_crossings` |

On a board with `#run`, the report's quantity "the run-length distribution, in cells, between watched CPU edges while the CPU is awake" (research report section 8, Phase A item 2) is `awake_stretches.gaps_between_watched_edges`, and its ρ is `awake_stretches.rho_edges_per_cell`. On a board without `#run`, `loop_capped_stretches` is an upper bound on the awake cells, and `query_backoff` brackets them.

**`asleep_one_cell_cells`** (null without `#run`): `label`, `cells`, `share_of_run`, `share_of_one_cell_cells`, `before_first_awake_cell`, `between_awake_cells`, `after_last_awake_cell`, `after_last_awake_cell_per_stretch` (a distribution), and `per_wake`.

**`query_backoff`**: `applicable` (with `why` when not). When applicable: `queries_reconstructed`, `bb_grants_with_a_query`, `matches_bb`, `quiet_grants_inside_a_replayed_skip` (must be 0), `failed_queries`. When the replay matches: `cells_after_last_failed_query` (= `backoff_cells_at_most`) with its per-stretch distribution, `cells_up_to_last_failed_query`, `awake_cells_at_least` (= `failed_queries`) and `note`. With `#run`, also `failed_query_cells_awake` and `backoff_tails_after_last_failed_query` (both checks of the inference).

A distribution has `count`, `min`, `median`, `p90` (nearest rank), `max` and `mean`. Histogram bins are 0, 1, 2-3, 4-7 and so on, in cells.

**`watched_edge_gaps_whole_run`**: `cells` (a distribution) and `hist`. These are gaps between consecutive distinct watched-edge cells over the whole run.

**`algorithm_s[]`**, one row per W × scope × input variant, plus one `hold` row per W and per scope `loop_capped` / `awake`:

| Field | Meaning |
| --- | --- |
| `W`, `W_cells` | window length, and in cells |
| `scope` | `loop_capped`, `awake` (only with `#run`) or `whole_run` |
| `end_at_input_crossings` | the `+inputs` variant |
| `variant` | `hold` rows only |
| `windows` | the windows S runs |
| `rollbacks` | windows ended by a watched edge |
| `watched_edges_inside_windows` | the edges in those windows' last cells |
| `windows_ended_by_input` | windows ended by an input crossing |
| `windows_ended_at_W_or_span_end` | the remaining windows |
| `other_grants_kept` | the defaults run's grants outside the tiled cells, kept as they are: for `loop_capped` the non-one-cell grants; for `awake` every grant but the awake one-cell grants (so the asleep one-cell grants are included) |
| `grants_equivalent` | `windows + other_grants_kept` |
| `attempts` | `grants_equivalent + rollbacks`: each rolled-back window is run once past the edge and again to `ceil_L(t_e)` |
| `defaults_grants` | the defaults run's grant count |
| `defaults_over_s` | `defaults_grants ÷ grants_equivalent` |

## Tests

**`python3 test_edges.py [work_dir]`** writes four tiny hand-made run pairs (100 cells each) and checks edges.py against answers worked out by hand. The docstring has the boards, grants and edges. It checks:

- the output classes of a glue output, a no-net output, a digital-only unread output, an output read by a device (net names in a different case) and an `#oe` output;
- the input record nets for an analog crossing and a device route;
- the grant classes, including a one-cell `engine:U1` quiet grant;
- the quiet-set attribution with two sets (`{U1}`, `{devices}`), by evidence and by count;
- the loop-capped stretches, ρ and gaps;
- Algorithm S at W = 1 ms and 200 µs, all scopes, with and without inputs, and the hold variant;
- an acyclic copy;
- the `-` reference (same edges, and a warning without `hashcheck.txt`);
- the `#run` split: awake cells, the class × run-state table, the awake stretches, their ρ and gaps, the asleep cells (between and after awake cells), and S and hold over the awake scope;
- `--run-state-from`, both borrowing and refusing a run whose grants differ;
- the Query back-off replay: Query count, failed Queries, the bound, and the inference checks.

All 46 checks pass (`scratch-fix-matrix/tiny/`).

## Retest of this version

The checkout was untouched: `git status --porcelain` was identical before and after (`scratch-fix-matrix/status-{before,after}.txt`).

**run_matrix.sh** ran unchanged, with `--fw-from test-out/fw-tree`, into `scratch-fix-matrix/mx`. The command was `run_matrix.sh --fw-from test-out/fw-tree /home/user/breadboard.dev ~/.local/bin/bb scratch-fix-matrix/mx 1 e3-typ:defaults spike:defaults nrf-idd-pi nrf-idd-fast:defaults`. All 5 runs had rc 0, and every hash check passed (the fast bench has no hashes):

| Run | Grants | Wall (s) |
| --- | --- | --- |
| spike defaults | 50 | 3.2 |
| nrf-idd-fast defaults | 1 774 | 4.3 |
| nrf-idd-pi defaults | 1 774 | 5.4 |
| nrf-idd-pi reference | 5 000 | 9.2 |
| e3-typ defaults | 433 | 13.2 |

These wall times come from one functional run each, not a measurement.

**edges.py** ran on every pair: the earlier runs in `scratch-matrix/extra-out*` and `test-out/`, and the new ones in `scratch-fix-matrix/mx`. The script is `scratch-fix-matrix/run_edges_all.sh`, and the reports (`.txt`, `.json`) are in `scratch-fix-matrix/edges-json/`.

Checks:

- The output is deterministic: two runs gave byte-identical JSON.
- The loop-capped statistics, the reference edges, the class counts, and the `loop_capped` and `whole_run` S rows equal the previous version's (`awake_only` → `loop_capped`) on all ten earlier pairs.
- nrf-idd-pi reproduces the review's recount: 1 295 awake cells (25.9 %), and 428 asleep one-cell cells (8.4 per wake, every one after its stretch's last awake cell). ρ is 103/1 295 = 0.0795, not 0.0598.

| Run | Quiet cells by Q (CPU in Q?) | Loop-capped cells (stretches) | ρ loop-capped | Awake cells | Asleep one-cell | ρ awake | Query replay: Queries (bb) / failed / back-off ≤ |
| --- | --- | --- | --- | --- | --- | --- | --- |
| spike (acyclic) | - | 0 | - | - | - | - | n/a |
| feedback | {U1} 49 942 (yes) | 58 (20) | 0.328 | - | - | - | 78 (78) / 19 / 39 |
| nrf-feedback | {U1} 49 940 (yes) | 60 (20) | 0.317 | - | - | - | 80 (80) / 20 / 40 |
| feedback_poll | - | 50 000 (1) | 0.00038 | - | - | - | 774 (774) / 774 / 12 |
| adc | {U1} 29 092 (yes) | 908 (301) | 0.0187 | - | - | - | 603 (603) / 302 / 604 |
| nrf-saadc | {U1} 2 837 (yes) | 163 (46) | 0.276 | - | - | - | 97 (97) / 51 / 102 |
| nrf-idd-fast | {U1} 3 277 (yes) | 1 723 (52) | 0 | 1 295 (borrowed) | 428 | 0 | 256 (256) / 205 / 804 |
| nrf-idd-pi | {U1} 3 277 (yes) | 1 723 (52) | 0.0598 | 1 295 | 428 | 0.0795 | 256 (256) / 205 / 804 |
| e1-ok-cold | {U10} 11 943 (yes) | 57 (6) | 0.140 | - | - | - | 27 (27) / 13 / 28 |
| e3-step | {U10} 1 670 (yes) | 2 830 (864) | 0.614 | - | - | - | n/a (devices in the plan) |
| e3-typ (`-`) | {U10} 3 (yes); {devices} 269 837 (no) | 160 (55) | 0.475 | - | - | - | n/a (devices in the plan) |

What this changes:

- **adc and feedback.** Their loop-capped stretches are mostly 3 cells: 1 failed Query and 2 skipped ones. So up to two thirds of their one-cell cells can be back-off (adc: at most 604 of 908; at least 302 awake), and the `loop_capped` S rows overstate what S can gain there.
- **E3 typ.** 269 837 of its 270 000 cells are quiet with `Q = {devices}`, where the CPU makes no promise. Its 160 loop-capped cells are around M1's samples, not an awake CPU.
- **Boards without `#run`.** The awake cells can only be bracketed. Binding `#run` (the `supply_load` view, ADR-009 D4) on more boards would give the exact split.
