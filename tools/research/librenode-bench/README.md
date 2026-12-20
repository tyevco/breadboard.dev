# librenode-bench

A research tool, not part of bb. It is the benchmark behind section 6 and section 4.5 of `docs/research/renode-1.17.1.md` (PR #3, Phase D item 12 of `docs/research/unified-engine.md`). It drives Renode 1.17.1 on the spike's blinky in two ways, one cell (10 µs) at a time:

- `inproc` loads librenode (Renode 1.17.1's DNNE native interface, `platform-lib/linux-x64/librenode.so`) into its own process and sends External Control requests through `renode_external_control_*`.
- `tcp` uses bb's own External Control client and listener (`bb_cpu_renode::ec`, `bb_cpu_renode::protocol`) against a Renode child process, as bb does.

Both load the session that bb's engine writes for the spike, without bb's reset hook. Both register PA5's GPIO event and time each cell.

The crate is outside bb's workspace: it has an empty `[workspace]` of its own, like `tools/vcd-check`. It builds against this checkout's `bb-cpu-renode`, `bb-analog-ngspice` and `bbcore`, which it reaches by relative path. It was written against e3d9d47, and a later change to those crates' public API can break it. No `make` target builds it and CI does not build it.

## Build

Renode 1.17.1's portable package must be installed. By default it is looked for at `~/.local/opt/renode-1.17.1`; set `RENODE_1171` to point elsewhere.

```
cd tools/research/librenode-bench
cargo +1.99.1 build --release
```

`build.rs` links `inproc` against librenode with an rpath to the installed directory, because DNNE finds the .NET runtime relative to `librenode.so`. It also links `-lstdc++`, because `librenode.so` uses libstdc++ but does not declare it as a dependency. `tcp` does not link librenode. It takes the Renode launcher from `BB_RENODE`, falling back to `renode` on `PATH`.

The session loads `examples/spike/firmware/build/blinky.elf` (`make firmware`) and `engines/cpu-renode/platforms/stm32f103-offline.repl` from this checkout. Set `BB_WT` to use another checkout.

## Modes

| Command | What it times |
|---|---|
| `inproc runfor` / `tcp runfor` | `RUN_FOR(10 µs)` then `GET_TIME` per cell: 2 000 uncounted cells, then 20 000 timed |
| `inproc held` / `tcp held` | `TIME_ELAPSED(0)` registered, then one `RUN_FOR` of 22 000 cells, answering every hold; a cell is the gap between holds |
| `inproc free` | One `RUN_FOR` of 22 000 cells with no hold: Renode's own work per quantum |
| `inproc coexist --order ngspice-only\|ngspice-first\|renode-first` | An RC deck through bb's `NgspiceEngine`, driven by the live PA5 edges, with signal-handler and thread dumps |
| `inproc probe --order …` | A managed null read in a child process, to see whether .NET still catches it in each initialisation order |

The benchmark modes write `--out <json>` and `--edges <file>`. Every mode takes `--emulation-mode SynchronizedIO|SynchronizedTimers`, which inserts `emulation Mode …` into the session (section 4.5 of the report).

## Scripts

- `scripts/measure.sh <outdir>` runs the measurement of section 6 under the ADR-003 protocol: one uncounted warm-up round, then `R` (default 5) interleaved rounds in alternating order, every run a fresh process. Run it under the measurement lock: `bash scripts/measure_lock.sh librenode-bench bash tools/research/librenode-bench/scripts/measure.sh <outdir>`. `scripts/analyse.py <outdir>` summarises its output.
- `scripts/modes.sh <outdir>` runs the emulation-mode check of section 4.5 (N = 1 per configuration, not under the lock), and `scripts/analyse_modes.py <outdir> data/pa5.edges` tabulates it.
- `data/pa5.edges` holds the spike's four PA5 edges, which every run must reproduce byte for byte.

## Requirements found while writing it (report section 6.5)

- Initialise ngspice before librenode, or save every signal action before `ngSpice_Init` and restore it after. Otherwise .NET's SIGSEGV handler loses its flags, and a managed fault kills the process.
- Renode's monitor changes the whole process's working directory to the Renode root, so the binaries make every path argument absolute first.
- Only one Renode runtime can live in a process, and it cannot be started a second time.
