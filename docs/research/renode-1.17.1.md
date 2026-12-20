# Unified engine research, Phase D item 12: Renode 1.17.1 measured

These measurements were taken on 2026-12-19 and 2026-12-20 at commit e3d9d47, in the worktree `~/src/bb-r1171` (branch `p2/r1171`). They answer item 12 of section 8 of [the research report](unified-engine.md): `make test` against Renode 1.17.1 with the pin overridden, as a measurement only, and whether librenode can coexist with libngspice in a Rust host. Renode stays pinned at 1.17.0: no committed file, no `scripts/setup.sh` pin and no `~/.local/bin/renode` link was changed to select 1.17.1 (section 2.2). The report measures and makes no decisions.

Every number comes from a raw file named beside it, or from the command given. `$R` stands for the measurement directory `/tmp/claude-0/s/915500767492/scratchpad/r1171` on the measurement host. Nothing under `$R` is committed (section 9). Where a figure was read from source rather than run, the text says so; "inference" marks a conclusion no run has tested.

## 1. Summary

1. **bb as committed does not run on 1.17.1.** Of the 37 `make test` steps, 15 fail on 1.17.1 and all 37 pass on 1.17.0 in the same worktree right after (section 4). Four causes account for every failure:

   | Cause | What changed in 1.17.1 | What fails in bb |
   |---|---|---|
   | 1. The reconnect | The private `ExternalControlSocket.RestartConnection` that bb calls by reflection is gone | Every reconnect: the pool's pre-warm, `ec-reconnect`'s `run-for` legs and its feedback held legs, and every run past 100 000 External Control messages |
   | 2. Deferred GPIO events | A pin change is sent at the next synced state, through `ExecuteInNearestSyncedState`, not from the pin hook | Every held run that reaches an MCU output edge, at the first one; on `run-for`, bb's verify after the brown-out's reset and after a PPI-driven pin change |
   | 3. The boot WFE | The NVIC's SEVONPEND bank fix: a WFE that slept on 1.17.0 now falls through | 18 committed golden directories of the Zephyr nRF52840 boards in `make test` (E2, E3 step, E1 on the system, W1, W2, pi-glue); 13 more of their goldens were not run (section 4.4) |
   | 4. The server-mode listener | 1.17.1 keeps the listening socket open after `Accept` | One engine test that uses server mode (`console.rs`); bb's runs use client mode |

   Causes 1, 2 and 4 are bb's protocol with Renode. Cause 3 is a Renode bug fix that changes results. With the reconnect avoided and the held drive replaced by `run-for`, the spike, feedback, adc (and its KiCad project), nrf-feedback, nrf-saadc, E1 at `fast` (all four cases), the bench and pi-idd give their committed hashes on 1.17.1.

   Cause 2's held half depends on a Renode setting: in Renode's `SynchronizedTimers` emulation mode, 1.17.1 sends a GPIO event from the pin hook as 1.17.0 does, and in the librenode benchmark (the spike, no bb) the held drive then gets every edge in the same cell as `run-for`, over both transports (section 4.5). bb was not run in that mode, and the mode changes more than GPIO events.

2. **Per-cell cost, `run-for` drive** (whole one-cell references, N = 10 per version, section 5.2). 1.17.1 costs 0.98x to 1.19x what 1.17.0 costs per lattice cell. The difference is resolved only on the spike (440 → 512 µs, +16 %) and feedback (458 → 498 µs, +9 %), where 1.17.1 was slower in 9 of 10 paired rounds. On E3 step and the polling firmware the medians are within 3 % (1.00x and 0.98x; 1.17.1 slower in 3 and 6 of 10 rounds), which is not a resolved difference.

3. **Per-cell cost, held drive.** On 1.17.1 no held run gets past its first MCU output edge (cause 2). It does run over the edge-free first 49 ms of four boards (N = 5 per version, one session), where the ratio of medians is 0.77x to 1.03x per cell (section 5.3). Paired by round, only the polling firmware's 0.77x holds in all 5 rounds (the spike 4 of 5 rounds cheaper on 1.17.1, feedback and nrf-feedback 2 of 5), so by section 5.2's rule only that difference is resolved. In the same windows `run-for`'s medians are also lower on 1.17.1 (0.75x to 0.94x; in all 5 rounds only on the polling firmware). Over whole runs `run-for` costs more on the spike and feedback (1.16x and 1.09x, resolved), and on nrf-feedback (1.11x) and the polling firmware (0.98x) the difference is not resolved. On all four boards `run-for`'s window ratio is below its whole-run ratio, so the held windows likely favour 1.17.1 too (inference, from differences that are mostly not resolved).

4. **librenode in process** (Renode 1.17.1, the spike, N = 10, section 6). librenode ships in the portable package. Driving Renode through it from a Rust host instead of over External Control's loopback socket:

   | Per lattice cell, µs, median of runs' medians | In process | External Control (TCP) | Paired ratio, median [range] | Mean, in process / TCP (paired ratio of means) |
   |---|---|---|---|---|
   | `run-for` step (RUN_FOR 10 µs + GET_TIME) | 111.1 | 277.0 | 0.385 [0.27-0.53] | 186.0 / 464.9 (0.353 [0.23-0.61]) |
   | RUN_FOR alone | 109.6 | 210.5 | 0.500 [0.34-0.69] | 184.1 / 388.4 (0.424 [0.26-0.72]) |
   | Held drive, one hold per cell | 8.4 | 85.1 | 0.102 [0.07-0.19] | 11.8 / 91.3 (0.128 [0.09-0.27]) |

   bb's per-cell figures (section 5) are means (simulation time / cells), so the mean column is the one that compares with them. One RUN_FOR of 22 000 cells with no hold costs 11.2 µs per cell in process (N = 5; the whole loop, its 2 000 warm-up cells included, against 14.4 µs for the held run's whole loop): about Renode's own work per 10 µs quantum. The firmware's PA5 edges are identical in every mode and run. These are bare transport figures: bb's own spike cell on 1.17.1 costs 512 µs on `run-for` and about 177 µs held (edge-free window) over External Control (sections 5.2, 5.3), of which the benchmark covers 388 and 91.3 µs (means; section 7).

5. **libngspice in the same process** (section 6.5). It works in every order tried: an RC deck driven by the live PA5 edges gives a byte-identical CSV with ngspice initialised first and with ngspice alone (the 24 timed runs), and with librenode initialised first (two untimed runs). The order matters for faults: with librenode first, a managed null read that .NET should catch killed the process in the one probe run made (`*** stack smashing detected ***`); with ngspice first, or with every signal action saved before `ngSpice_Init` and restored after, it was caught (one probe run each). In process the host's peak memory is about 563 000 kB (`run-for`), where over External Control the Renode process alone peaked at about 593 000 kB and the client at about 3 000 kB in the same benchmark. The `dms-home-rss` budget, 403 627 kB, is bb's own VmHWM on E3 typ and counts no Renode today.

Section 7 sets these against section 8 of the research report, without deciding.

## 2. Setup

### 2.1 Host

A 4-vCPU Intel Xeon VM at 2.30 GHz (`/proc/cpuinfo`), 15 GiB, Linux 6.18.44-fc-v3140: a Firecracker microVM under KVM (`dmesg`: `Hypervisor detected: KVM`; the kernel command line has `--firecracker-init`). It is not the 24-CPU WSL2 baseline host of AGENTS.md's gate budgets. Phase A describes its host as a 4-vCPU Xeon VM at 2.1 GHz with 16 GB under Firecracker, the same kind of VM; the clock differs (2.30 against 2.1 GHz), and whether it is the same machine is not established. On the spike's one-cell reference on 1.17.0, Phase A recorded 754 µs per cell (37.70 s for 50 000 cells, bb at 5942ce8 with its profile patch, which costs 2-6 %; [phase-a-appendix.md](phase-a-appendix.md) A1, [phase-a-results.md](phase-a-results.md) section 2) and this host 440 µs (section 5.2): the two hosts, or builds, are about 1.7x apart, so Phase A's timings do not carry over. This host's run-to-run spread is large (section 5.2).

### 2.2 The versions, and how 1.17.1 was selected without moving the pin

| | 1.17.0 (pinned) | 1.17.1 |
|---|---|---|
| Install | `~/.local/opt/renode-1.17.0`, the target of `~/.local/bin/renode` | `~/.local/opt/renode-1.17.1`, extracted beside it |
| `renode --version` (`$R/prepare/version-*.txt`) | build `1.17.0+20260907gitf1dd1b4af`, .NET 8.0.12 | build `1.17.1+20261123gite91f8232b`, .NET 10.0.15 |
| Sources (`$R/src`) | renode `f1dd1b4` with Infrastructure `cd4b002` (the build's commits); the tag v1.17.0 is `ab721d8` with Infrastructure `066a7f1`; tlib `167decf` in both | renode v1.17.1 = `e91f823`, Infrastructure `137582f`, tlib `c04522a` |
| `Renode.runtimeconfig.json` | net8.0 | net10.0, adds `"System.GC.Server": true` |
| Size (`du -h`; files: `$R/prepare/files-diff.txt`) | 184M, 1 899 files | 204M, 2 070 files |

- **The 1.17.0 binary is not built from its tag.** Its build string names `f1dd1b4`, two commits before the tag, and its `Infrastructure.dll` embeds `1.0.0+cd4b002…` (`strings`). `cd4b002` and the tag's `066a7f1` differ only in `MappedMemory.cs` and `MemoryTests.cs` (`$R/prepare/infra-1.17.0-build-vs-tag.diff`), so the comparisons below use the tag's tree for everything else. That the release was built from `f1dd1b4` rests on those two strings only.
- **The 1.17.1 tarball** is `renode-1.17.1.linux-portable.tar.gz`, sha256 `ac94177678f0ad8f…`, 72 753 449 bytes. Its listing (`$R/prepare/tar-list-1.17.1.txt`, 2 204 entries) has one top directory, no absolute path, no `..` and one symlink that stays inside the tree. GitHub's published digest could not be read (`api.github.com` answered 403), so the hash is not checked against it.
- **How 1.17.1 was selected.** Only by environment or by argument, per command:
  - bb's own lookup takes `$BB_RENODE` when it is set (a set value that is not a file finds no Renode, with no fallback), else `renode` on `PATH`, else `~/.local/bin/renode` (`engines/cpu-renode/src/lib.rs:1914-1928`). `bb run --renode <path>` overrides all of them (`cli/src/main.rs:669`).
  - The Python model tests take `$RENODE` before `PATH` (`examples/adc/renode_adc_test.py:151`; the other model tests import its client).
  - `PATH` alone would not have worked: `Makefile:10` puts `~/.local/bin`, and so 1.17.0, first again.
- **Which Renode ran was checked, not assumed.** A sampler logged `/proc/<pid>/exe` of every Renode process:
  - in the gate loops, 289 processes were 1.17.1 in the 1.17.1 loop and 183 were 1.17.0 in the control (`$R/gates/r117{1,0}/renode-procs.txt`);
  - in the timing sessions, 276 + 84 processes; each run's `renode: started fresh (pid N)` line matched its sampled binary, every A run 1.17.0 and every B run 1.17.1 (`$R/timing/session-renode-procs.txt`, `session2-renode-procs.txt`).
- **Caches.** bb keys its plugin assembly and its JIT profiles on the canonical launcher (`engines/cpu-renode/src/lib.rs`, `plugin_cache_path` and the JIT profile key). No 1.17.0 cache file changed (`$R/gates/cache-{before,after,final}.sha256`); 1.17.1 got its own `renode-plugins/bb_plugins-305ecccbb0b79108.dll` and six `renode-jit/*.prof` files.
- **`run.json` misreports the version.** It records `versions.renode` and `platforms[].renode` as `"1.17.0"` on 1.17.1 runs too: the value is the constant `RENODE_VERSION` (`cli/src/platforms.rs:36`), not the launcher used. E1's `run.json` files of the two versions are byte-identical.

### 2.3 The worktree

`~/src/bb-r1171` on `p2/r1171`, made with `WORKTREE_BASE=origin/main make worktree TRACK=r1171` at e3d9d47 (the local `main` ref was 28 commits behind, at 5942ce8, without `docs/research/`). Its upstream was unset. `local.mk` sets `CARGO_TARGET_DIR=~/.cache/bb-target-wt-r1171` and `BB_SCRATCH=~/.cache/bb-wt-r1171`; there is no `DMS_REPO`, so the gates that need the dial-me-spinner checkout were not run. `make doctor`, `make build` (30.7 s, cold) and `make firmware` (2.9 s) passed (`$R/prepare/*.log`). The measurements changed no file in the worktree. Its only commits are this report's (ed47c21, the first verification round's fixes b6ae08b, the second round's 210a63f and the final check's), with the status line in unified-engine.md.

### 2.4 Protocol

Every timed step ran under `scripts/measure_lock.sh`, with these owners: `r1171-make-test-1.17.1`, `r1171-make-test-1.17.0-control`, `r1171-timing-feasibility`, `r1171-timing-1.17.0-vs-1.17.1`, `r1171-timing-1.17.0-vs-1.17.1-repeat`, `librenode-bench` and `librenode-bench-2`. The lock keeps no log (it writes only `<lock>.owner`, emptied on release), so these names, and that the gate loops and the feasibility runs held it, are the stages' own accounts; the session scripts' headers name it (`$R/timing/bin/measure.sh:2`, `$R/librenode/run.sh:8`). The timings (sections 5 and 6) follow the ADR-003 protocol: one uncounted warm-up, interleaved rounds in alternating order, every run a fresh Renode, medians, the 1-minute load before each run recorded. Before every comparison the scripts checked that no other process ran: in the timing sessions no Renode, `bb run`, `cargo` or `make` process (`measure.sh`'s `idle`; 32 checks), in the librenode sessions also no `dotnet` or benchmark process (`run.sh`'s `others`; before each of the 78 runs). None was found. The gate loops (section 4) are N = 1 and are not measurements.

## 3. What 1.17.1 changes for bb, checked against the gates

The source survey diffed both trees for everything bb uses (`$R/survey-a/*.diff`; the diffs compare the checked-out trees; every renode, Infrastructure and tlib clone is a single shallow commit except renode-1.17.0's top level, which holds 30 commits, reaching back past `f1dd1b4`; DNNE, in the 1.17.1 clone and outside the survey's diffs, is not shallow: 185 commits). Paths are relative to each Renode tree: `EC` is `src/Renode/Network/ExternalControl`, `EM` is `src/Infrastructure/src/Emulator`. The last column is what the runs of section 4 showed. The survey's predictions (the fourth column and the paragraph below the table) are the survey stage's own account; no file under `$R` records them.

| # | Change (read from source) | Evidence | Survey's prediction | Runs |
|---|---|---|---|---|
| 1 | `RestartConnection` removed. 1.17.1 has a private `StartConnection`; in client mode a closed connection disposes the client (`Disconnect(allowReconnection: !isClient)`) | 1.17.0 `EC/ExternalControlSocket.cs:162`; 1.17.1 `:170, :216-255, :349`; bb `engines/cpu-renode/src/ec.rs:51-56` | Every reconnect breaks | Confirmed: `'NoneType' object has no attribute 'Invoke'` (`$R/gates/r1171/make-test.log`) |
| 2 | Receive-thread stack leak fixed (the `stackalloc` moved out of the loop) | 1.17.0 `ExternalControlSocket.cs:268-272`; 1.17.1 `:321-323` | bb's reconnect becomes unnecessary | Not run: no run went past 524 000 messages on one connection |
| 3 | GPIO events queued with `MasterTimeSource.ExecuteInNearestSyncedState`, except in `SynchronizedTimers` mode, which bb does not set (the default is `SynchronizedIO`; section 4.5). The timestamp is still taken at the hook | 1.17.0 `EC/GPIOPort.cs:76, 93-103` (sent from the hook); 1.17.1 `:81, 236-256`; `EM/Main/Core/Emulation.cs:855, 884-888` | Held drive breaks: the hold re-queues itself in the previous sync phase (`EC/TimeElapsedCallbackCommand.cs:111, 127`), so at the next lattice point it runs before the events queued during the cell (`EM/Main/Time/TimeSourceBase.cs:104-116, 774-806, 1054-1058`: due tasks run by time, then id); `run-for` keeps its stamps | Confirmed for held. On `run-for` the outputs are unchanged, but bb's verify fails after a reset or a PPI pin change (section 4.3) |
| 4 | GPIO inputs set while CPUs run are deferred to the next synced state | 1.17.1 `EC/GPIOPort.cs:127-162` | Neutral: bb sets inputs while paused or nested in a hold | No failure attributed to it |
| 5 | GPIO event payload 20 → 13 bytes | 1.17.1 `GPIOPort.cs:310-317`; bb `protocol.rs:670-679` | Neutral | Every `run-for` run parsed its events |
| 6 | Hold mechanics: the first non-request message is still the response, mismatches are still only logged | 1.17.1 `CommunicationHandler.cs:51-83`, `RequestStack.cs:110-149` | Neutral | Held windows complete and equal 1.17.0 (section 5.3); `held_bad_hold_answers_show_in_renode_log` fails, by cause 2 first |
| 7 | Time framework `InnerExecute` rewritten | `$R/survey-a/time.diff` (731 lines) | Equivalent where no handle blocks | `run-for` outputs identical to 1.17.0 on spike, feedback, feedback-poll, nrf-feedback, adc and E1 ok-cold (section 5.2) |
| 8 | NVIC SEVONPEND bank fix | 1.17.0 `EM/Cores/Arm-M/NVIC.cs:2246` reads `currentSevOnPending.Get(IsInterruptTargetNonSecure(i))`; 1.17.1 `:2327` reads `.Get(!IsInterruptTargetNonSecure(i))` | Changes results only if a WFE runs; "that loop probably never sleeps" | **Wrong prediction**: the boot WFE sleeps on 1.17.0, and this is cause 3 (section 4.4) |
| 9 | `FilterCcrDiv0Write` default true → false; the Zephyr images set DIV_0_TRP | 1.17.0 `NVIC.cs:979`; 1.17.1 `:1006` | Changes results only on a divide by zero | No run faulted |
| 10 | `STM32_GPIOPort` (the STM32F072's GPIO model) gains an output latch: an input reaches the pin only in Input or AlternateFunction mode, an ODR/BSRR write drives it only in Output mode, and analog mode reads 0. A repl IRQ source connected in several entries now keeps every connection (only `-> none` clears the earlier ones), where on 1.17.0 the last entry replaced the earlier ones | 1.17.1 `EM/Peripherals/Peripherals/GPIOPort/STM32_GPIOPort.cs:111-124, 144-176, 234-244`; `src/Renode/PlatformDescription/Syntax/Entry.cs:115-150` (`$R/survey-a/repl-entry.diff`) | Probably neutral | adc, adc-open and adc-kicad give their committed hashes |
| 11 | `BaseCPU` halting rework; GDB stub changes (`HaltedByDebugger`, register numbers of msp, psp, basepri, control) | 1.17.1 `EM/Peripherals/Peripherals/CPU/BaseCPU.cs:252-300, 347, 461-490`; `EM/Main/Utilities/GDB/GdbStub.cs:62, 257, 307-319, 374` (`HaltedByDebugger`); the register numbers in `EM/Cores/Arm-M/CortexM.cs:251-256` (msp 26 → 107, psp 27 → 108, basepri 29 → 19, control 31 → 18; primask and faultmask unchanged) | May change the GDB gates and W2 | `gdb-test` passes; `make gdb` not run |
| 12 | Plugin API: the Renode identifiers the plugins use exist in 1.17.1 | A coarse word list, `$R/survey-a/plugin-ext.txt` against `idents-*.txt`: 209 of its 528 entries are not in `idents-1.17.1.txt`, bb's own names and comment words among them (`AIN0`, `BbNrf52Ppi`, `Amendment`). The evidence is the runs | Neutral | The plugin assembly compiles on 1.17.1 (`bb_plugins-305ecccbb0b79108.dll`, section 2.2); `make plugin-scope` passes; `lookahead.rs`'s 11 tests (the plugin's reflection on `NVIC.pendingIRQs`, `delayedActions` and the WFI hook) pass |
| 13 | .NET 10.0.15 with server GC | `Renode.runtimeconfig.json` | Speed only | Section 5 |
| 14 | librenode gains an in-process External Control transport (`renode_external_control_open`, `_request`, `_respond`, `_close`); librenode itself already ships in 1.17.0 without them | 1.17.1 `tools/NativeInterface/csharp/InProcessExternalControl.cs`, `NativeExports.ExternalControl.cs` (neither in 1.17.0's tree) | The survey said it is not shipped | **Wrong**: it ships, `platform-lib/linux-x64/librenode.so`, as librenode did in 1.17.0 without these exports (section 6.1) |
| — | The server-mode listener stays open after `Accept` | 1.17.0 `ExternalControlSocket.cs:244-262`; 1.17.1 `:216-232, :280-312` | Not predicted | Cause 4 (`console.rs:176`) |

Row 10, read further: on 1.17.1, stock `stm32f0.repl`'s GPIO pins with an alternate-function timer line keep their EXTI line too (`platforms/cpus/stm32f0.repl:58, 219-229`), and bb's overlay's restated alternate-function wiring (`stm32f072-bb.repl:104-110`) adds the bb timers beside the unregistered stock ones instead of replacing them (inference from source; only adc, adc-open, adc-kicad and adc-model were run).

The survey's other predictions, against the runs: `run-for` results unchanged on the STM32 boards and on E1 (holds); W2 unchanged except the verify (only partly: the brown-out's reset records land where they did, section 4.3, but both W2 cases differ from their goldens by cause 3: their boot UART records move 8.75 µs, and rule-200's `nets.csv`, `nets.vcd` and `vcc` assertion value change, section 4.4); no committed firmware executes a WFE (false: all 13 prebuilt Zephyr images have the boot WFE path, and the traces of three of them show it executed on both versions; it sleeps only on 1.17.0, section 4.4); .NET 10 plays the JIT profiles back (not verified: only the gather was seen, by the six files written and `jit_profile.rs` passing).

## 4. The gates on 1.17.1, against the 1.17.0 control

### 4.1 How they were run

`make test` stops at its first failing step (the recipe runs under `set -e`), which on 1.17.1 is step 2. So the 37 steps of `TEST_STEPS` ran in their order inside one `bb pool run --slots 5`, each through `scripts/step_time.sh`, carrying on after a failure (`$R/gates/bin/run_steps.sh`). The same loop then ran on 1.17.0 as the control. `cargo-test` stops at its first failing test binary, so its command also ran once with `--no-fail-fast` on 1.17.1 (`$R/gates/cargo-nff/cargo-test.log`).

| Loop | Start, end (UTC) | Wall | 1-minute load before | Raw |
|---|---|---|---|---|
| 1.17.1 | 2026-12-19 22:05:07, 22:14:16 | 548.8 s | 0.76 | `$R/gates/r1171/` |
| 1.17.0 control | 2026-12-19 22:16:21, 22:26:07 | 585.6 s | 0.77 | `$R/gates/r1170/` |

The wall times do not compare: on 1.17.1 every pool slot kept failing its pre-warm and respawning with back-off for the whole loop (cause 1), so every run started Renode fresh; the first runs compiled 1.17.1's plugin assembly and gathered its JIT profiles; and the 15 failing steps did different amounts of work: some stopped at their first failed run (`cargo-test` 29.2 s against 165.6 s, `device-smoke` 3.5 s against 15.3 s), others ran every case and failed only their checks (`dms-w1-test`, `dms-vsense-test`, `held-equiv-test`).

### 4.2 Per step

From `$R/gates/step-table.txt` (N = 1 each; times include the confounders above).

| Step | 1.17.1 | 1.17.0 | Cause on 1.17.1 |
|---|---|---|---|
| measure-lock-test | pass 0.8 s | pass 1.2 s | |
| cargo-test | **fail** 29.2 s | pass 165.6 s | 1 (it stops at `cli/tests/pool.rs`); with `--no-fail-fast`, 1, 2 and 4 (below) |
| spike | pass 8.1 s | pass 0.7 s | |
| determinism | pass 12.9 s | pass 2.5 s | |
| golden | pass 0.1 s | pass 0.1 s | |
| feedback | pass 8.7 s | pass 1.0 s | |
| feedback-order | pass 7.3 s | pass 1.7 s | |
| nrf-feedback | **fail** 5.3 s | pass 12.0 s | 2 (its reference runs held under `auto`) |
| adc | pass 4.9 s | pass 1.5 s | |
| adc-order | pass 8.2 s | pass 2.6 s | |
| adc-model | pass 47.6 s | pass 43.2 s | |
| nrf-saadc-model | **fail** 25.3 s | pass 15.6 s | 2 (held reference) |
| nrf-power-model | pass 17.1 s | pass 12.5 s | |
| nrf-pwm-model | **fail** 30.1 s | pass 53.9 s | 2 (held: `U1.P0.26 trace entry at 85072us is not after 85080us`) |
| device-smoke | **fail** 3.5 s | pass 15.3 s | 2 (held reference) |
| multi-producer | **fail** 14.1 s | pass 14.1 s | 2 (held reference) |
| adc-kicad | **fail** 7.6 s | pass 24.1 s | 2, then 1 (held reference; on `run-for` its reference reconnects) |
| dms-rail-test | pass 9.9 s | pass 4.1 s | |
| dms-vsense-test | **fail** 19.2 s | pass 15.0 s | 3 (goldens) |
| dms-home-test | **fail** 27.9 s | pass 16.1 s | 3 (goldens) |
| bench-test | pass 22.5 s | pass 6.3 s | |
| assert-test | pass 19.9 s | pass 6.1 s | |
| ec-reconnect | **fail** 43.6 s | pass 49.9 s | 2 (the two adc held legs); 1 (the two feedback held legs, which reconnect every 2 000 messages, before feedback's first edge at 50 ms, and both `run-for` legs) (`$R/gates/r1171/out/ec-reconnect/*.log`) |
| held-equiv-test | **fail** 35.6 s | pass 23.4 s | 2 (12 of the 13 held, `auto`-held and default-held runs: every one that reaches its first output edge; the adc one, with `--verify every`, fails in its verify, `PA5: Renode reports true at 1030000 ns but events say Low`; `spike-jit`, 20 ms, passes; the `run-for` controls pass) (`$R/gates/r1171/out/held-equiv-test/check.txt`) |
| packages | pass 9.7 s | pass 10.2 s | |
| pi-static-test | pass 1.4 s | pass 1.5 s | |
| pi-glue-test | **fail** 5.9 s | pass 3.5 s | 3 (goldens) |
| pi-idd-test | pass 13.3 s | pass 6.2 s | |
| gdb-test | pass 54.2 s | pass 49.0 s | |
| vscode-templates | pass 0.0 s | pass 0.0 s | |
| dms-system | pass 0.9 s | pass 0.6 s | |
| dms-e1-system-test | **fail** 6.9 s | pass 2.9 s | 3 (goldens) |
| dms-w1-test | **fail** 12.0 s | pass 2.2 s | 3 (goldens) |
| dms-w2-test | **fail** 9.4 s | pass 5.4 s | 2 (verify after the brown-out), 3 (goldens) |
| registry-test | pass 6.3 s | pass 4.9 s | |
| limits-test | pass 11.9 s | pass 2.7 s | |
| docs-sync | pass 0.1 s | pass 0.1 s | |

**`cargo-test` with `--no-fail-fast` on 1.17.1:** 45 test binaries (and 7 doc-test runs with no tests); 7 binaries fail, with 18 failing tests, 444 passing and 8 ignored (`grep '^test result'` over the log). Wall 5 min 14.9 s; the pool reported `0 leases … 101 busy, 2 no match`.

| Binary | Failing tests | Cause |
|---|---|---|
| `engines/cpu-renode/tests/held.rs` | 6 of 7: `held_equals_run_for_at_every_k`, `held_inputs_equal_run_for`, `held_nrf_ppi_equals_run_for`, `held_reset_fence`, `held_bad_hold_answers_show_in_renode_log`; `held_runtime_refusals` | 2; the last by 1 (`held.rs:1057`) |
| `engines/cpu-renode/tests/ec_exposure.rs` | `foreign_clients_are_refused_fresh_and_pooled` (reconnects every 8 messages, uses a pool) | 1 |
| `engines/cpu-renode/tests/pool.rs` | all 5, at pre-warm | 1 |
| `cli/tests/pool.rs` | `pool_start_status_stop_and_pooled_run` | 1 |
| `engines/cpu-renode/tests/blinky.rs` | `reconnecting_external_control_changes_nothing` | 1 |
| `engines/cpu-renode/tests/nrf52840.rs` | `nrf_bor_failed_reset_is_discarded` (1); `nrf_bor_hold_and_release` (verify after the reset) and `nrf_ppi_hop_is_deterministic_and_equivalent` (a `run-for` test whose end-of-run verify fails) (2) | 1, 2 |
| `engines/cpu-renode/tests/console.rs` | `external_control_relisten_and_clear` | 4 |

`lookahead.rs` (11 tests), `held_drop.rs`, `jit_profile.rs`, `orphans.rs` and every unit test pass on 1.17.1.

**Targeted gates outside `make test`** (`$R/gates/t1171/timing.tsv`, `t1170/timing.tsv`; the 1-minute load before was 0.33 on 1.17.1 and 8.08 on 1.17.0, the tail of the `x1171` rerun below, which ended at 22:53:09, 7 s before the control started, `$R/gates/{x1171,t1170}/meta.txt`):

| Gate | 1.17.1 | 1.17.0 |
|---|---|---|
| `make lookahead-inert` | fail, 8.7 s | pass, 11.7 s |
| `make lookahead-equiv` | fail, 57.7 s | pass, 45.2 s |
| `make adc-equiv` | fail, 10.0 s | pass, 18.4 s |
| `make plugin-scope` | pass, 4.4 s | pass, 4.3 s |
| `make gdb-test` | pass, 61.2 s (with E1's `--gdb` run giving all four `dms-rail/ok-cold` hashes) | pass in the control loop |

Each of the three failures is only its one-cell runs, which `auto` drives held.

**Separating the causes.** A throwaway wrapper (`$R/gates/bin/bb-runfor`, passed as `make BB=…`; not product code) adds `--renode-drive run-for` to any `bb run` that names no drive. With it, on 1.17.1 (`$R/gates/w1171/timing.tsv`), `nrf-feedback`, `nrf-saadc-model`, `nrf-pwm-model`, `device-smoke`, `multi-producer`, `lookahead-inert` and `lookahead-equiv` pass; `adc-kicad` and `adc-equiv` then fail on the reconnect. With `BB_RENODE_EC_MESSAGES=399999` in the environment as well (a documented knob; the stage's own account, not recorded in `x1171/meta.txt`), they pass too (`$R/gates/x1171/timing.tsv`). In that rerun no run was driven held: no `Renode drive held` line and no held summary in its log.

### 4.3 Causes 1, 2 and 4: the protocol

- **Cause 1, the reconnect.** bb's `RECONNECT_PY` looks the method up by name (`engines/cpu-renode/src/ec.rs:51-56`). On 1.17.1 the lookup returns `None`, and the Monitor reports `'NoneType' object has no attribute 'Invoke'` (`$R/gates/r1171/make-test.log`, from line 3 on: every pool slot's pre-warm). A fresh run then waits for a connection that never comes and fails with `External Control reconnect: Renode (pid …) did not connect to 127.0.0.1:… in time` (`$R/timing/feas/feas.log`, adc on `run-for`).
- **Cause 2, held.** Every held run that reaches an MCU output edge fails at the first one with `edge at X reported outside the grant` (`engines/cpu-renode/src/lib.rs:5121-5126`); with `--verify every`, bb's verify catches it first, at the end of the edge's own cell, before the late event arrives (adc in `held-equiv-test`: `PA5: Renode reports true at 1030000 ns but events say Low`; the edge is at 1 024 500 ns). A held run that ends before its first edge (`held-equiv-test`'s 20 ms `spike-jit`) passes. The event arrives in the cell after the one in which the `run-for` drive delivers it (`$R/timing/feas/feas.log`):

  | Board | First output edge (stamp) | Reported in bb's grant |
  |---|---|---|
  | spike, feedback | PA5 at 50 000 000 ns | [50 010 000, 50 020 000] ns |
  | nrf-feedback | P0.13 at 49 988 000 ns | [49 990 000, 50 000 000] ns |
  | adc | PA5 at 1 024 500 ns | [1 030 000, 1 040 000] ns |
  | E1 ok-cold | P1.04 at 130 000 ns | [140 000, 150 000] ns |
  | E3 step | P1.15 at 800 000 ns | [810 000, 820 000] ns |

  The librenode benchmark shows the same thing without bb's checks (section 6.3): on `run-for` the spike's four PA5 edges arrive in cells 5000, 10000, 15000 and 20000, held in cells 5001, 10001, 15001 and 20001, over both transports.
- **Cause 2, `run-for`.** A pin change made inside a sync phase, or while Renode is paused (the brown-out's `Machine.Reset` at a grant end, a PPI-driven pin), now arrives during the next `RUN_FOR` with its old stamp. bb's verify then disagrees: W2 old gives `verify: P1.02: Renode reports false at 5160000 ns but events say High`. With `--verify final`, W2 old runs 200 ms on both versions (`$R/gates/exp-w2/`): `nets.csv` (20 002 lines) and `nets.vcd` (36 059 lines) are identical between the versions and equal to `tests/golden/dms-w2/old-200/outputs.sha256`'s hashes, and so are the reset records (enter at 5 160 000 000 000 fs, exit at 5 330 000 000 000 fs). Only its two UART log records differ (cause 3). So on W2 old, apart from the verify, the deferred events land where they did. The PPI case was not compared with 1.17.0: `nrf_ppi_hop_is_deterministic_and_equivalent` (one-cell `run-for`, 20 ms, a PPI toggle of P0.14 at each (k + 1) ms, `engines/cpu-renode/tests/nrf52840.rs:327-341`) got every earlier edge inside its grant (the test's per-grant check, `:188-194`, did not fire) and fails only its end-of-run verify, `P0.14: Renode reports false at 20000000 ns but events say High` (`$R/gates/cargo-nff/cargo-test.log`): the toggle at 20 ms, the run's last sync point, had not reached bb when the run ended (inference).
- **Cause 4, server mode.** 1.17.0 closes the listening socket after `Accept`; 1.17.1 keeps it open until `Disconnect` (source rows above). bb's runs use client mode (`CreateExternalControlClient`), so only `console.rs:176` sees it.

### 4.4 Cause 3: the boot WFE, a change of results

Every Zephyr image here runs `arch_cpu_atomic_idle`, a WFE, from `z_nrf_clock_control_lf_on` during boot (`led_rail.elf`: the `wfe` at 0x352e in `arch_cpu_atomic_idle` at 0x351e, called from 0x11d0; `arm-none-eabi-objdump`). `z_arm_cpu_idle_init` sets SEVONPEND (0x10 to 0xE000ED10). On 1.17.0 that WFE sleeps to the next 10 µs sync point; on 1.17.1 it falls through, so the boot runs ahead until the first RTC-timed sleep.

A Renode-only boot trace, stepped 10 µs at a time with no bb in the loop, shows it (`$R/gates/exp-wfe/<version>/trace.txt`; executed instructions at each point):

| `led_rail.elf` | 90 µs | 100 µs | 110 µs | 200 µs |
|---|---|---|---|---|
| 1.17.0 | 5 760 | 5 957 (PC 0x3530, after the `wfe`) | 6 597 | 9 268 (in `arch_cpu_idle`'s `wfi`) |
| 1.17.1 | 5 760 | 6 400 | 7 040 | 9 268 |
| 1.17.0 and 1.17.1, SEVONPEND cleared (`led_rail_nosev.elf`: `movs r2,#16` → `#0` at 0xb62) | 5 760 | 5 957 | 5 957 | 5 957 (asleep) |

The negative control sleeps identically on both versions and does not wake within 200 µs, so the difference between the versions follows SEVONPEND alone. `NRF_CLOCK.cs` is identical in both trees, and tlib's `HELPER(wfe)` differs only in line numbers. The interrupt whose pending transition sets the event register on 1.17.1 was not identified.

The shift per image is 1.17.0's sleep:

| Image | Instructions | At 64 MIPS | Raw |
|---|---|---|---|
| `led_rail.elf` | 443 | 6.92 µs | `exp-wfe/1.17.*/trace.txt` (100 µs point) |
| `vsense.elf` | 223 | 3.48 µs | `exp-wfe/1.17.*-vsense/trace.txt` (120 µs point) |
| `homing_step.elf` | 65 | 1.02 µs | `exp-wfe/1.17.*-homing_step/trace.txt` (130 µs point) |
| `w2_old_rule.elf` | | 8.75 µs | inferred from its log records |

1.17.0's sleep starts at 5 760 + 197 instructions = 93.078 µs, which is the first `U10.#run` fall at 93 078 125 000 fs in pi-glue ok-cold on 1.17.0.

What it changes (`$R/gates/r1171/make-test.log`; checked by run):

- **18 committed golden directories differ on 1.17.1:**
  - `tests/golden/dms-vsense/{s50,c5}` (`nets.csv`, `nets.vcd`, non-grant records) and `{s50-none,c5-none}` (non-grant records only; E2's records move 3.5 µs);
  - `tests/golden/dms-home/{step,project-step}`;
  - `tests/golden/dms-e1-system/{ok-cold,ok-nominal}`;
  - `tests/golden/dms-w1/{rule,blank4,off,margin,margin-off}`;
  - `tests/golden/dms-w2/{rule-200,old-200}` (old-200, with `--verify final`, only in its two UART log records);
  - `tests/golden/pi-glue/{ok-cold,wrong-cold,ioh-cold}`.

  These are 18 of the 35 golden directories of the Zephyr nRF52840 boards (58 `.sha256` files under `tests/golden` in all, `git ls-files`), and a lower bound: E1 at `fast` keeps its four, and the 13 others, outside `make test`, were not run on 1.17.1 (`dms-home/{typ,worst,park,project-typ}`, `dms-vsense/{s1,s1-none,sag,rec}`, `dms-w1/{cosim,cosim-budget,collapse}`, `dms-w2/{old,rule}`). All 13 prebuilt Zephyr images have the boot WFE path (`arch_cpu_atomic_idle` with one `wfe`, and `z_nrf_clock_control_lf_on`; `arm-none-eabi-nm`, `objdump`), though E1 at `fast` shows that an image with it can keep its goldens.
- **E3 step** differs in 4 non-grant records (`$R/timing/runs/full-e3-step-run-for/`): two UART lines 1 µs earlier (735 125 000 000 → 734 125 000 000 fs and 800 625 000 000 → 799 625 000 000 fs), and U10.P1.15's rise with M1's nSLEEP log from 800 625 000 000 to 800 000 000 001 fs: the 1 µs shift moves the nSLEEP write's slice onto the 800 µs lattice point. `nets.csv` first differs at 802 µs, by at most 108.2 mV on MOT_A_OUT1, COILA_L, MOT_B_OUT1 and COILB_L; VSYS by at most 0.52 mV.
- **pi-glue and E1 on the system** (all five cases): of the non-grant records only two move, both before 0.145 ms: U10's first `#run` fall (93.078 → 144.8125 µs) and the `U10.P0.06#oe` rise (130 → 120 µs, each + 1 fs). `nets.csv` first differs at 100 µs, by at most 61 µV (+3V3; every other net by at most 60 µV on LED_PWR_EN and 9 µV elsewhere).
- **W1** (20 ms runs, all five cases of `dms-w1-test`): the boot-time records move by 2.5-10 µs (`U10.P1.04#oe` 140 → 130 µs; `#pofen` and `#pofthr0-3` 150.5 → 148.0 µs, or 146.875 µs with the blanking off; the boot UART line 2.5 or 3.5 µs earlier); where a case has `#pofwarn` crossings they move by up to 40.6 ns (`blank4`: the fall 5.18 ns earlier; `off`: the rise 16.2 ns later, the fall 40.6 ns earlier); the assertion values change slightly (for example `pof-dip` in `rule` and `blank4` 3 252 854 095 170 → 3 252 856 203 935 fs, `flash-vcc` 3 111 314 → 3 111 315 µV, `margin` 2 962 615 → 2 962 639 µV); `nets.csv` first differs at 3.13-3.24 ms, by at most 59 µV (`margin`). Every assertion's outcome is unchanged.
- **W2 rule** (200 ms): the boot UART record 8.75 µs earlier (207 875 000 000 → 199 125 000 000 fs), the `U10.P0.06#oe` rise 140 → 130 µs, and the `vcc` assertion's minimum 3 227 598 → 3 227 585 µV, with the same outcome; `nets.csv` and `nets.vcd` differ. W2 old: section 4.3.
- These figures compare the `make test` loops' outputs (`$R/gates/r117{0,1}/out/{pi-glue-test,dms-e1-system-test,dms-w1-test,dms-w2-test}/`): the non-grant records by `diff`, `nets.csv` row by row.
- **Unchanged on 1.17.1** (checked by run): the spike (outputs and `led_a`), feedback, adc, adc-open, adc-kicad, nrf-feedback, nrf-saadc, E1 at `fast` (`dms-rail`, all four cases: their outputs are RTC-timed), the bench's seven cases, pi-idd, and the internal equalities of device-smoke, multi-producer and nrf-pwm.

### 4.5 A lead: `SynchronizedTimers`

Renode has two emulation modes, `SynchronizedIO` (the default; bb's sessions set none) and `SynchronizedTimers` (1.17.1 `EM/Main/Core/Emulation.cs:855, 884-888`; 1.17.0 `:749, 776-780`). In 1.17.1 the mode decides when a GPIO event is sent (read): in `SynchronizedTimers`, `QueueEvent` sends it at once from the pin hook, as 1.17.0 does in either mode; otherwise it queues it to the nearest synced state (1.17.1 `EC/GPIOPort.cs:236-256`; 1.17.0 `:76, 93-103`). The stamp is taken before the mode test, so only the cell in which the client receives the event depends on the mode. Renode documents it (1.17.1 `CHANGELOG.rst:181`; `tools/external_control_client/include/renode_api.h:466-472`: "In the SynchronizedTimers emulation mode, the callback runs during the change instead, even while the emulation is paused").

**Run: the librenode benchmark only, no bb.** A copy of the benchmark crate with one option, `--emulation-mode`, which puts `emulation Mode <m>` before `logLevel 2` in the session (before the machine runs and, over TCP, before `CreateExternalControlClient`); each run reads the mode back through the monitor after its loop (`$R/round2/lead/bench-emulation-mode.diff`). 19 runs of section 6.2's spike session, 22 000 cells each, every one a fresh process with a fresh Renode, one at a time after a check that no make, cargo, bb, Renode, dotnet or benchmark process ran, on 2026-12-20 between 01:58:44 and 02:00:54 UTC, 1-minute load 0.42-0.99, not under the measurement lock (`$R/round2/lead/run.sh`, `runs/runs.tsv`, `runs/analysis.txt`). Cells in which the four PA5 edges reached the client:

| Version, transport, drive | Default | `SynchronizedIO` set | `SynchronizedTimers` |
|---|---|---|---|
| 1.17.1 in process, `runfor` | 5000, 10000, 15000, 20000 | | 5000, 10000, 15000, 20000 |
| 1.17.1 in process, held | **5001, 10001, 15001, 20001** | **5001, …** | 5000, … (3 of 3 runs) |
| 1.17.1 TCP, `runfor` | 5000, … | | 5000, … |
| 1.17.1 TCP, held | **5001, …** | **5001, …** | 5000, … (3 of 3 runs) |
| 1.17.0 TCP, `runfor` | 5000, … | | 5000, … |
| 1.17.0 TCP, held | 5000, … | | 5000, … (2 of 2 runs) |

- Every run read back the mode it was given (`SynchronizedIO` where none was set), ended at `GET_TIME` 220 000 000 ns with no error, and, held, took 22 001 holds. Every run's edge file is byte-identical to the reference, `$R/librenode/feas/inproc-runfor.edges` (`cmp`).
- So in this mode the held drive on 1.17.1 gets each edge in the cell where `run-for` gets it, over both transports. On 1.17.0 the mode changes nothing here.
- In process with `SynchronizedTimers`, the 4 GPIO events reach the host's handler on a thread other than the one that called RUN_FOR (4 such calls in each of the 4 in-process runs with the mode; 0 in the 3 without). In process the handler runs on the thread that sends the request (`tools/NativeInterface/csharp/InProcessExternalControl.cs:124-186`, read); which thread that is was not checked. Section 6.1's "0 calls on another thread" holds for the default mode.
- Cost was not measured: N = 1 per configuration (2-3 for the held `SynchronizedTimers` ones), not under the lock, and repeats of one configuration spread as widely as the modes differ (held in process with the mode: 8.3, 14.9 and 12.4 µs median per cell, `runs/analysis.txt`).

**What else the mode changes** (read; `grep` for the mode over both trees finds code that reads it only in `Emulation.cs`, `Machine.cs`, `TranslationCPU.cs` and, in 1.17.1 only, `EC/GPIOPort.cs`):
- `Machine.HandleTimeDomainEvent`, in both versions, calls an input's handler at once on the calling thread instead of at a synced state at the event's time (1.17.1 `EM/Main/Core/Machine.cs:209-340`; 1.17.0 `:210-341`). Its callers are GPIOConnector, Button, the UART backends and terminals, LogicGate, the UART, LIN and CAN hubs, Switch, BasicNetwork, WirelessMedium, MCAN and, in 1.17.1 only, External Control's endpoint (`EC/ExternalControlEndpoint.cs:94`), besides NetworkInterfaceTester and `TimeSourceTests` (`grep`). bb's `.repl` files and session use none of them; one engine test connects a PTY terminal (`engines/cpu-renode/tests/lookahead.rs:431-437`).
- `TranslationCPU.OnGPIO` also interrupts the CPU's sleeper (1.17.1 `EM/Peripherals/Peripherals/CPU/TranslationCPU.cs:403-415`). The sleeper waits only with `AdvanceImmediately` off, and bb's session sets it on, so this likely changes nothing in bb (inference).
- The event recorder and player work only in `SynchronizedIO`: `RecordTo` and `PlayFrom` refuse in the other mode, and `CheckRecorderPlayer` (which nothing in either tree calls, `grep`) refuses, in the other mode, a recorder or player already attached (1.17.1 `EM/Main/Core/Machine.cs:366-373, 592-606, 678-685`; 1.17.0 `:362-369, 573-587, 659-666`). The `Mode` setter (1.17.1 `Emulation.cs:652-670`; 1.17.0 `:580-598`) refuses a mode change while the mode is not `SynchronizedIO` and a recorder or player is active.
- `SetInput`, the path of bb's inputs, does not read the mode (1.17.1 `EC/GPIOPort.cs:127-162`), so row 4's input deferral stays.

**Open** (none of these was run):
- bb on 1.17.1 in this mode. bb sets no mode; setting it needs a session line (the engine tests' `RenodeConfig::extra_monitor`) or a product change. The held-against-`run-for` gates (`held-equiv-test`, `make held-equiv`, the five `held.rs` tests that fail by cause 2, `ec-reconnect`'s held legs) and the lookahead gates would have to pass, and every golden would need checking on both versions, since on 1.17.0 the mode still switches `HandleTimeDomainEvent`. Causes 1 and 3 do not depend on it (NVIC and tlib do not read the mode).
- The `run-for` half of cause 2 (the brown-out's reset, the PPI test's verify): by the source comment and `renode_api.h`, the mode sends an event made while paused at once, which would restore 1.17.0's order (inference; the spike changes PA5 only from firmware inside a CPU slice).
- The reason for the deferral (`EC/GPIOPort.cs:252-253`: an event sent at once "would be a request nested in the call that changed the state, such as a guest access that keeps the peripheral locked or a request from the client") was not exercised in this mode: no PPI or GPIOTE pin change during a bb request, no brown-out, no UARTE ENDTX-to-STOPTX channel, no pin change nested in a hold answer.
- Inputs from the host world (a button, a terminal, a connector) would apply at once on the caller's thread, a determinism risk for any board or test that feeds one.
- Whether a pooled Renode's reset between leases resets the mode was not checked (`EmulationManager.Clear` makes a new `Emulation`, 1.17.1 `EM/Main/Core/EmulationManager.cs:98-101`, read).
- Whether later Renode versions keep this behaviour.

## 5. Per-cell cost on both versions and both drives

### 5.1 Method

- One release `bb` built at e3d9d47 (`~/.cache/bb-target-wt-r1171/release/bb`, sha256 `7dc5e3c80949b867…`) for both versions, the version chosen by `bb run --renode`: A = `~/.local/opt/renode-1.17.0/renode`, B = `~/.local/opt/renode-1.17.1/renode`.
- Every Renode fresh: `--renode-pool off`, `BB_RENODE_POOL` and `BB_RENODE` unset.
- Each comparison is `scripts/perf_ab.sh` with `PERF_AB_WARMUP=1` and `PERF_AB_ORDER=alternate`, N = 5 per session: one uncounted warm-up per version, interleaved rounds in alternating order, medians of bb's simulation time, startup separate, the load before each run recorded.
- The boards and flags are the Makefile's `HELD_ROW_*` one-cell rows (`Makefile:796-802`): spike, feedback, nrf-feedback, adc, E1 ok-cold, E3 step and the polling firmware.
- adc ran with `BB_RENODE_EC_MESSAGES=399999` on both versions, so neither reconnects (on 1.17.1 the default fails at the first reconnect, cause 1). Its figures therefore leave out the reconnects 1.17.0 normally makes.
- Session 1 (2026-12-19 23:11:44 to 2026-12-20 00:00:55 UTC) ran 23 comparisons; session 2 (00:02:44 to 00:38:37) repeated the seven whole references (`$R/timing/runs/`, `runs2/`; summaries `analysis.txt`, `analysis2.txt`, `pooled.txt`).
- No file under `~/.cache/bb` changed during the stage, so no JIT profile was gathered and no plugin compiled inside a timed run.

### 5.2 Whole one-cell references, `run-for` drive

Medians over N = 10 per version (two sessions of 5; `$R/timing/pooled.txt`). µs per cell = median simulation time / cells.

| Board (cells) | 1.17.0 µs/cell | 1.17.1 µs/cell | 1.17.1 / 1.17.0 | Paired per-round ratio, median [range] | Rounds 1.17.1 slower | Outputs |
|---|---|---|---|---|---|---|
| spike (50 000) | 440 | 512 | 1.163 | 1.186 [0.88-1.32] | 9/10 | identical, equal to `tests/golden/spike/partition.sha256` |
| feedback (50 000) | 458 | 498 | 1.088 | 1.089 [0.99-1.24] | 9/10 | identical, equal to golden |
| feedback-poll (50 000) | 757 | 740 | 0.978 | 1.034 [0.78-1.20] | 6/10 | identical (no golden) |
| nrf-feedback (50 000) | 504 | 561 | 1.113 | 1.038 [0.83-1.47] | 6/10 | identical, equal to golden |
| adc (30 000) | 905 | 992 | 1.097 | 1.076 [0.95-1.37] | 8/10 | identical, equal to golden |
| E1 ok-cold (12 000) | 954 | 1 137 | 1.192 | 1.172 [0.94-1.41] | 7/10 | identical, equal to `dms-rail/ok-cold` |
| E3 step (4 500) | 3 691 | 3 674 | 0.995 | 0.979 [0.87-1.08] | 3/10 | **differ** (section 4.4); 1.17.0 equals its golden |

"Identical" covers `nets.csv`, `nets.vcd`, the whole `events.jsonl` and the non-grant records; the goldens are checked with `events.jsonl` where they have it. Every run took exactly t_end / 10 µs grants.

- **Session to session.** The ratio of medians was, session 1 / session 2: spike 1.145 / 1.234, feedback 1.064 / 1.127, feedback-poll 1.029 / 0.814, nrf-feedback 0.943 / 1.075, adc 1.063 / 1.200, E1 1.064 / 1.165, E3 step 0.954 / 0.985.
- **Spread.** Simulation time over 10 runs: spike 18.84-30.34 s on 1.17.0 and 20.69-31.86 s on 1.17.1; nrf-feedback 19.13-34.89 s on 1.17.0; E1 ok-cold 9.54-16.11 s on 1.17.0; feedback-poll 31.05-46.66 s on 1.17.0. Across the boards and versions, single runs fall from 5-24 % below to 10-41 % above their median (half the range is 7-31 % of the median; recomputed from `pooled.txt`). Only differences that at least 9 of the 10 paired rounds agree on (spike and feedback) are treated as resolved; E1 +19 % (7 of 10), nrf-feedback +11 % (6 of 10) and adc +10 % (8 of 10) are not.
- **Load.** The 1-minute load before each counted run was 0.72-1.64, the previous run's own tail (before the uncounted warm-ups 0.36-1.44).
- **Startup** (median, s, 1.17.0 / 1.17.1): spike 1.67 / 1.65, feedback 2.09 / 1.92, feedback-poll 1.90 / 1.83, nrf-feedback 1.80 / 2.05, adc 1.75 / 2.01, E1 1.80 / 2.00, E3 step 1.78 / 1.90. No consistent difference.
- **CPU** (user + sys of bb and its children, median, s, 1.17.0 / 1.17.1): spike 21.80 / 21.79, feedback 21.82 / 22.21, feedback-poll 38.77 / 38.88, nrf-feedback 23.80 / 25.05, adc 26.80 / 30.08, E1 12.23 / 15.69, E3 step 18.51 / 18.69.

### 5.3 The held drive, over edge-free windows

The held drive fails on 1.17.1 at the first output edge (section 4.3), so it was compared only over windows that end before it: 0-10 ms and 0-49 ms on spike, feedback, nrf-feedback and the polling firmware. adc, E1 and E3 step have their first edge after 102, 13 and 80 cells and no usable window. Over these windows the runs of both versions are identical, `events.jsonl` included, but they hold no non-grant record at all, so the comparison covers only the analog columns and the grant records. Every held run's log has `held drive: mode=held k=1000 holds=<cells> … reconnects=0`, and no `run-for` log has it. The window runs used a scratch copy of `perf_ab.sh` (`$R/timing/bin/perf_ab_win.sh`) that differs by one `|| true`: in an edge-free window the non-grant extract is empty, and under `set -e` the committed script exits before recording the run.

0-49 ms (4 900 cells), session 1, N = 5 per version (`$R/timing/analysis.txt`), µs per cell:

| Board | Held 1.17.0 → 1.17.1 | Ratio | Rounds cheaper on 1.17.1 | `run-for` 1.17.0 → 1.17.1 | Ratio | Rounds cheaper on 1.17.1 |
|---|---|---|---|---|---|---|
| spike | 200.0 → 179.6 | 0.90 | 4/5 | 673.5 → 634.7 | 0.94 | 3/5 |
| feedback | 171.4 → 167.3 | 0.98 | 2/5 | 632.7 → 475.5 | 0.75 | 4/5 |
| nrf-feedback | 183.7 → 189.8 | 1.03 | 2/5 | 669.4 → 526.5 | 0.79 | 3/5 |
| feedback-poll | 573.5 → 438.8 | 0.77 | 5/5 | 1 032.7 → 863.3 | 0.84 | 5/5 |

The ratios are of medians; the rounds are paired per round (`$R/timing/runs/win49ms-*.perf.log`, `$R/round2/fix/pairs.py`). By section 5.2's rule only the polling firmware's window differences are resolved.

The 1-minute load before each window run was 1.13-1.87. The slope between the 10 ms and 49 ms windows, (sim49 − sim10) / 3 900 cells, gives held µs per cell of 197 → 177 (spike), 146 → 138 (feedback), 167 → 156 (nrf-feedback) and 521 → 415 (feedback-poll) (`analysis.txt`, "window slopes"). bb reports simulation time to 0.01 s, which is about 2.6 µs per cell in this slope.

**Early against steady state.** In the same windows `run-for`'s median cost is lower on 1.17.1, in all 5 paired rounds only on the polling firmware, while over whole runs it is higher on the spike and feedback (resolved, section 5.2) and not resolvably different on nrf-feedback and the polling firmware. From session 1's medians, `run-for`'s cost per cell after the first 49 ms, (whole − window) / 45 100 cells, is 462 → 544 µs on the spike, 461 → 512 µs on feedback, 617 → 594 µs on nrf-feedback and 720 → 762 µs on the polling firmware (differences of medians from different comparisons, so noisy). On all four boards `run-for`'s window ratio (0.75-0.94) is below its whole-run ratio (0.98-1.16, `pooled.txt`), so the held windows likely favour 1.17.1 (inference, from differences that are mostly not resolved). Why 1.17.1 is cheaper early is not established. .NET 10 with server GC fits 1.17.1's higher CPU at equal or lower wall time in the spike, feedback and nrf-feedback windows (in the polling firmware's windows its CPU is lower too), but no `DOTNET_gcServer=0` or JIT-profile A/B was run.

**For context only, held on 1.17.0 over whole runs** (`$R/timing/feas/*-held-1.17.0.log`, N = 1, not the protocol): spike 169, feedback 144, nrf-feedback 173, adc 485, E1 ok-cold 499 and E3 step 3 447 µs per cell, each equal to its `run-for` run in all four files (`$R/timing/feas/feas.log`).

## 6. librenode in process, and libngspice beside it

### 6.1 What ships

The 1.17.1 portable package ships librenode in `platform-lib/linux-x64/` (`ls -la`): `librenode.so` (85 064 bytes, stripped), `librenode.h`, `dnne.h`, and `RenodeNativeInterface.dll` with its `.runtimeconfig.json` (net10.0, `System.GC.Server` true). It is a DNNE-generated C ABI over Renode's managed code (`tools/NativeInterface/csharp/NativeInterface.csproj`). Its `renode_*` exports (`nm -D --defined-only`) include `renode_init`, `renode_exec_command`, `renode_exec_command_ex`, the logging handlers and `renode_external_control_open`, `_request`, `_respond` and `_close`. 1.17.0's package ships a `librenode.so` too (76 936 bytes), with none of the `renode_external_control_*` exports (`nm`: 0).

From the binaries and the DNNE source (read, `$R/surveyB/librenode-elf.txt`):
- `librenode.so` has no SONAME and does not list libstdc++ as NEEDED although it imports libstdc++ symbols, so a host links `-lrenode -lstdc++`.
- DNNE looks for the runtime two levels above `librenode.so`'s directory (the install root, which must hold `libcoreclr.so` and `Renode.dll`), then falls back to .NET's default search, and aborts if no runtime loads (DNNE `src/platform/platform.c:388-402, 454-468, 525-574, 612-621`). This host has no other .NET (no `dotnet` on `PATH`, no `/usr/share/dotnet` or `/usr/lib/dotnet`), so the library is used where it is installed, through an rpath.
- One Renode runtime per process; no re-initialisation (`tools/external_control_client/include/renode_api.h:158-159`).
- In process, Renode calls the host's External Control handler, for the hold and for GPIO events, on the thread that called RUN_FOR (`InProcessExternalControl.cs:184`; measured below: 0 calls on another thread in every run). That holds in the default emulation mode; in `SynchronizedTimers` the GPIO events came from another thread (section 4.5).

### 6.2 The benchmark

A Rust crate outside the repository (`$R/librenode/bench`, its own empty `[workspace]` and target directory; built with `cargo +1.99.1 build --release --offline`, because the default toolchain here is 1.97 and bb's crates need 1.99). Two binaries:

- **`inproc`** links librenode (`-L<P> -Wl,--no-as-needed -lrenode -lstdc++ -Wl,--as-needed -Wl,-rpath,<P>`, P = `~/.local/opt/renode-1.17.1/platform-lib/linux-x64`; `readelf -d` shows NEEDED `librenode.so` and `libstdc++.so.6` and the RUNPATH) and drives Renode through `renode_init(NULL,-1,-1)`, `renode_exec_command_ex` and `renode_external_control_*`.
- **`tcp`** uses bb's own crates: `ec::EcListener`, `protocol::Client::accept_reverse`, `run_for`, `get_time`, `register_time_elapsed`, `send_run_for`, `next_held`, `ack_hold`, and `renode_command`, with the launcher from `BB_RENODE`.

Both load the session bb's engine writes for the spike on the `run-for` drive (`mach create "bb"`, `stm32f103-offline.repl`, `blinky.elf`, `SetSeed 0`, `SetGlobalQuantum "0.000010000"`, serial execution, `AdvanceImmediately`, `logLevel 2`, and over TCP `emulation CreateExternalControlClient`), checked against a kept bb work directory from the timing stage (`$R/timing/kept/bb-renode-2095-0/session.resc`; its `platform.repl` is byte-identical to `stm32f103-offline.repl`). That directory is a held run's: it has one line more, bb's reset hook (`python "exec(open('…/reset_hook.py')…"`), a `MachineReset` handler that only logs resets, which bb writes only on the held drive (`engines/cpu-renode/src/lib.rs:1427-1437, 2756-2769`; the kept `reset_hook.py`). The benchmark's session is `$R/librenode/bench/src/lib.rs:36-53`. Both register PA5's GPIO event and set `DOTNET_TieredPGO=0`; neither uses a JIT profile.

Modes, each run a fresh process with a fresh Renode, 2 000 uncounted cells then 20 000 timed cells of 10 µs:
- `runfor`: per cell, `RUN_FOR(10 000 ns)` then `GET_TIME`, which must equal (k + 1) · 10 µs.
- `held`: `TIME_ELAPSED(0)` registered while paused, then one RUN_FOR of 22 000 cells; each hold is answered; per-cell time is the gap between holds. 1.17.1 holds at 0, L, …, nL, n + 1 holds, over both transports.
- `free` ("inproc-whole", in process only): one RUN_FOR of 22 000 cells with no hold.
- `coexist` (section 6.5).

The driver `$R/librenode/run.sh` ran under the lock: one uncounted warm-up round, then R = 5 rounds alternating order, in two sessions: `librenode-bench` (`$R/librenode/runs/m1`, 2026-12-20 00:55:00 to 00:58:55 UTC, six modes) and `librenode-bench-2` (`runs/m2`, 01:00:08 to 01:04:05, adding `inproc-whole`). Its guards: every run's PA5 edge file byte-identical to the reference (`cmp`), every co-simulation CSV's sha256 equal to the reference. `$R/librenode/analyse.py` reports `problems: none` for all 78 runs (36 in `m1`, 42 in `m2`: 13 warm-ups and 65 counted, `runs.tsv`): no error; in the 54 runs outside the co-simulation, every final `GET_TIME` 220 000 000 ns; in the 30 `inproc` runs, no handler call off the caller's thread and no unexpected request from Renode; every held run 22 001 holds with hold k at k · 10 000 ns (`analyse.py:121-135`). The 12 `co-ngspice-first` runs' JSON files, read directly, also end at 220 000 000 ns with no error, no handler call off the caller's thread and no unexpected request. The 1-minute load before each counted run was 0.78-1.16.

### 6.3 Results

Pooled over both sessions, N = 10 rounds (recomputed from the run files `$R/librenode/runs/m{1,2}/r{1..5}-*.json`; per-session tables in `runs/m1.analysis.txt` and `runs/m2.analysis.txt`). Per run, the median and the mean over its 20 000 timed cells; then the median over runs, the range over runs in brackets. µs per cell.

| Mode | Median | Mean | Loop wall / 22 000 cells |
|---|---|---|---|
| in process, `runfor` (RUN_FOR + GET_TIME) | **111.1** [102.4-134.7] | 186.0 [119.0-268.7] | 191 |
| TCP, `runfor` (RUN_FOR + GET_TIME) | **277.0** [244.4-405.6] | 464.9 [422.3-633.9] | 471 |
| in process, `held` | **8.4** [7.4-14.0] | 11.8 [9.7-21.3] | 14.4 |
| TCP, `held` | **85.1** [72.1-101.0] | 91.3 [79.4-110.0] | 96 |
| in process, one RUN_FOR, no hold (N = 5; one figure per run: whole loop / 22 000, warm-up included) | 11.2 [9.5-13.9] | 11.2 | 11.2 |

The two parts of the `runfor` step, median of runs' medians: RUN_FOR 109.6 µs in process against 210.5 µs over TCP; GET_TIME 1.2 µs against 64.4 µs.

Paired by round (median of the 10 rounds, range in brackets):

| In process / TCP | Ratio of medians | Ratio of means |
|---|---|---|
| `runfor` step | 0.385 [0.269-0.530] | 0.353 [0.226-0.611] |
| RUN_FOR alone | 0.500 [0.343-0.692] | 0.424 [0.261-0.717] |
| GET_TIME alone | 0.018 [0.014-0.022] | 0.020 [0.016-0.027] |
| `held` | 0.102 [0.073-0.194] | 0.128 [0.088-0.269] |

- **The hold's own cost** is not resolved. The no-hold mode records only its whole loop (22 000 cells, the 2 000 warm-up cells that the other modes leave uncounted included; `$R/librenode/bench/src/bin/inproc.rs:349-358`), so it compares like for like only with the held run's whole loop: in each of session 2's 5 rounds the held run was slower, by 1.3, 1.9, 2.4, 4.8 and 4.8 µs per cell (median +2.4 µs; held / no-hold 1.20 [1.12-1.50]; `$R/round2/fix/holdcost.py`). That span also holds each mode's warm-up, which only the held run records apart (its first 2 000 cells took 38-42 µs each, with the registration and the RUN_FOR's end), so the hold's steady-state cost lies between about 0 and 2.6 µs per cell (medians). The first version's +0.02 µs set the held run's mean over its 20 000 timed cells against the no-hold run's mean over all 22 000. Over TCP, the held run's whole loop costs 77-95 µs per cell more than the in-process no-hold loop (median +87 µs, session 2), which takes Renode's own work as equal in and out of process (not measured).
- **In-process RUN_FOR has two clusters.** In session 2's round 1, for example, 3 017 RUN_FORs took 10-15 µs, 3 811 took 15-20 µs and 9 369 took 100-150 µs; 0.3-1.3 % of the cells of a run take over 1 ms (session 2, which records histograms). In session 2 no TCP `runfor` cell took under 100 µs. Voluntary context switches over the loop (session medians, per-run range in brackets): in-process `runfor` 38 845 and 41 117 [25 564-47 629], about 1.8 per cell; in-process `held` 145 and 158 [93-1 949]; the TCP client 44 000 (`runfor`) and 22 000 (`held`). Why in-process RUN_FOR splits in two is not established.
- **Startup** (medians of each session; no JIT profile on either side): in process, `renode_init` 0.92-1.29 s and ready at 1.93-2.32 s; over TCP, spawn to accept 2.12-2.22 s, ready at 2.13-2.23 s.
- **CPU over the 22 000-cell loop** (session medians): in-process `runfor`, whole process, user 2.6-2.8 s and sys 1.8-1.9 s; TCP `runfor`, Renode user 3.6-4.7 s and sys 3.8-4.1 s, the client sys 0.84-0.86 s; in-process `held` user 0.51-0.53 s, sys 0.06-0.07 s; TCP `held`, Renode user 2.33-2.34 s and sys 1.0-1.1 s, the client sys 0.31-0.34 s.
- **Memory** (VmHWM, median [range] over the runs): the in-process host 563 234 kB [472 688-606 032] in `runfor` and 431 654 kB [415 396-473 824] in `held`; over TCP, Renode 592 856 kB [553 680-657 272] in `runfor` and 496 830 kB [448 436-514 548] in `held`, the client about 3 000 kB.
- **Edges.** One (time, level) list across every in-process and TCP run, in every mode and session: `[[50000000,1],[100000000,0],[150000000,1],[200000000,0]]` (ns). It matches the `pin_edge` records of bb's own 1.17.1 spike run under the +1 fs rule (`$R/timing/runs/full-spike-run-for/B-0/events.jsonl`). Delivered in cells 5000, 10000, 15000, 20000 on `runfor` and 5001, 10001, 15001, 20001 on `held`, over both transports (cause 2, section 4.3).

### 6.4 Against Phase A

Phase A measured a one-cell RUN_FOR at about 625 µs on the sleeping-CPU boards (spike, feedback, nrf-feedback, adc): the RUN_FOR request alone, timed inside bb runs on 1.17.0 on Phase A's host, where bb's whole spike cell took 754 µs ([phase-a-results.md](phase-a-results.md) section 3). On this host bb's whole spike cell took 440 µs on 1.17.0 and 512 µs on 1.17.1 (section 5.2), less than Phase A's RUN_FOR alone. The in-process RUN_FOR here, 110 µs median and 184 µs mean, is 0.18 and 0.29 of Phase A's figure, and the bare TCP RUN_FOR, 210 and 388 µs, is 0.34 and 0.62, but these ratios carry the difference of about 1.7x between the hosts or builds (section 2.1). The comparable figures are this host's own: the bare TCP RUN_FOR, 210 µs median and 388 µs mean, against the in-process one, 110 and 184 µs. Section 6.5 shows that alternating with ngspice alone raises the in-process RUN_FOR from 110 to 143 µs median. Phase A's Renode throughput, 13.3 µs per 10 µs quantum on the WFI spike, was measured on Phase A's host and compares with the no-hold figure above, 11.2 µs on 1.17.1, only indicatively.

### 6.5 With libngspice in the same process

`inproc coexist` runs an RC deck (`R1 PA5 OUT 1k`, `C1 OUT 0 100n`) through bb's `NgspiceEngine` (lattice 10 µs, PA5 glue with the STM32 pin model) for 22 000 cells, driven by the live PA5 edges, in three orders: `ngspice-only` (the edges read from a file), `ngspice-first` and `renode-first`. At cell 11 000 it forces a .NET GC from the Renode monitor (`python "exec(open(gc.py).read())"`). It dumps the signal handlers (sigaction, resolved with `dladdr`) at each stage, and the thread names. Raw: `$R/librenode/coexist/`, `coexist2/`, and the `co-*` runs of `runs/m1`, `runs/m2`.

- **Results.** The CSV (22 001 rows, OUT and PA5 every 10 µs) has sha256 `baa168fe4a2b8493…` in all three orders (Renode first only in the two untimed runs, `coexist/` and `coexist2/`) and in all 24 `co-*` runs of the two timed sessions (12 co-simulations, ngspice first, and 12 ngspice-only runs). 22 151 solver points in every order. The in-process runs applied exactly the PA5 edges the `ngspice-only` run read from the file. The forced GC printed `forced gc …` and changed nothing.
- **Threads.** ngspice alone: 2 (the main thread and ngspice's background thread). With Renode: 26-28 (.NET server GC × 4, background GC × 3-4, thread-pool gate × 1 and workers × 2-3, finalizer, tiered compilation, signal handler, synchronization manager, debugger, debug pipe, event pipe, timer, "Renode" × 2, "Shell thread", "Logging thread" × 3, and the host's two).
- **Signal handlers** (`coexist2/*.json`, `sigactions`):

  | Stage | SIGSEGV | SIGILL |
  |---|---|---|
  | start | Rust std's handler (`inproc+0xb15f0`) [SIGINFO\|ONSTACK] | SIG_DFL |
  | after `ngSpice_Init` | the same handler, [RESTART] only | SIG_DFL [RESTART] |
  | ngspice first, after `renode_init` | `libcoreclr.so+0x616c50` [SIGINFO\|ONSTACK\|RESTART] | `libcoreclr.so+0x616950` [SIGINFO\|RESTART] |
  | Renode first, after `ngSpice_Init` | `libcoreclr.so+0x616c50` [RESTART] only | SIG_DFL [RESTART] |

  This matches what was read in `libngspice.so.0.0.9`: `ngSpice_Init` saves the SIGSEGV handler with `signal()` and restores it with `signal()` (gated on the `nosighandling` variable), which drops the flags (`$R/surveyB/ngspice-init-sigsegv.txt`).
- **Fault probe.** In a separate process for each order (`inproc probe --order …`), managed code reads address 0 (`Marshal.ReadInt32(IntPtr.Zero)`) and prints the exception it catches (`$R/librenode/probe/*.out`):

  | Order | Result |
  |---|---|
  | Renode only | `caught System.AccessViolationException` (the monitor command returned 0) |
  | ngspice first | `caught System.AccessViolationException` (the monitor command returned 0) |
  | Renode first | the process aborts: the output ends at `*** stack smashing detected ***: terminated` (`probe/renode-first.out`, one run; its exit status was not recorded) |
  | Renode first, 61 signal actions saved before `ngSpice_Init` and restored after | `caught System.AccessViolationException` (the monitor command returned 0) |

  No run's process exit status was recorded (`$R/librenode/bench/src/bin/inproc.rs:731-774`: the printed code is `renode_exec_command_ex`'s).

- **Cost.** The co-simulation (`co-ngspice-first`, `run-for` drive, both engines in one process) against each engine alone, pooled N = 10, µs per cell, median of runs' medians [range]:

  | Run | Per cell | Mean | Renode part | ngspice part |
  |---|---|---|---|---|
  | both in one process | 197.0 [152.3-279.7] | 335.2 | 142.6 [110.3-209.6] | 49.8 [37.1-62.2] |
  | ngspice alone | 31.6 [28.7-42.5] | 33.6 | | 31.5 |
  | Renode alone (`runfor`, 6.3) | 111.1 | 186.0 | | |

  Both engines are slower in one process than alone; the cause is not established. Per round, the co-simulation's cell exceeds the two engines' cells alone by about 46 µs by medians (11-138) and about 109 µs by means (25-233); the Renode part's mean is 276.7 µs against RUN_FOR's 184.1 µs alone, and the ngspice part's 56.6 µs against 33.6 µs (`$R/round2/fix/cosim.py`, from the run files; the `runfor` cell alone also holds GET_TIME, 1.2-1.6 µs). The co-simulation host's VmHWM was 519 896-606 744 kB (ngspice alone 11 664-11 840 kB).

**What a bb host would have to handle,** from these runs and the sources:
- **Initialisation order.** For a managed fault to be caught: ngspice before librenode, or signal actions saved and restored around `ngSpice_Init`.
- **Working directory.** Renode's Monitor sets the whole process's current directory to the Renode root (`src/Infrastructure/src/Emulator/Extensions/UserInterface/Monitor.cs:69, 513-520`). The first smoke run's relative outputs landed under the 1.17.1 install (moved to `$R/librenode/smoke/from-renode-root`; nothing else in the install changed, by `find -newer`); the benchmark makes every path absolute before `renode_init`.
- **Logs.** Renode's log lines go to the host's stdout unless a logging handler is installed.
- **Signals.** After `renode_init`, CoreCLR handles SIGSEGV, SIGBUS, SIGILL, SIGFPE, SIGTRAP, SIGABRT, SIGTERM and SIGRTMIN, and System.Native SIGINT, SIGQUIT and SIGCONT, in the host (`coexist2/ngspice-first.json`). How bb would then behave on Ctrl-C or SIGTERM was not tested.
- **Memory.** Renode's heap counts in the host's VmHWM (563 234 kB in process against the Renode process's 592 856 kB over TCP, `runfor`, section 6.3). `make dms-home-rss` holds bb's own VmHWM on E3 typ at 403 627 kB, which counts no Renode today.
- **The pool.** One runtime per process, so ADR-004's warm pool has no in-process equivalent (read from `renode_api.h`, not run): an in-process bb run would pay Renode's start each time (ready at 1.93-2.32 s here, without a JIT profile), where a pooled start takes 0.05-0.39 s ([unified-engine.md](unified-engine.md) section 2.4), unless a host process outlived its run (inference).
- **Temporary files.** One in-process run left a `/tmp/renode-<pid>` directory (moved to `$R/librenode/runs/leftover-renode-31780`). It is one of the 42 in-process runs of the two timed sessions, or of 56 counting the smoke (4), feasibility (2), coexistence (4) and fault-probe (4) runs, counted from their files. By its time, 01:03:55 in session 2, it was most likely that session's last co-simulation run, `r5-co-ngspice-first` (inference: no file records the run's pid).

**Pre-existing in bb today.** The `ngspice-only` dump shows that `ngSpice_Init` strips Rust std's SIGSEGV stack-overflow handler of SA_SIGINFO and SA_ONSTACK; its SIGBUS handler keeps them (`coexist2/ngspice-only.json`; the `ngSpice_Init` excerpt calls `signal()` with SIGSEGV, 0xb, and no other signal, `surveyB/ngspice-init-sigsegv.txt`). bb initialises ngspice the same way (`engines/analog-ngspice/src/lib.rs:1454-1486`), so its stack-overflow diagnostics are probably degraded (inference; not tested in bb).

## 7. What this means for section 8 of the research report

These are measurements set against the report's open options and decision point C. They decide nothing.

**Item 12 itself.** `make test` on 1.17.1: 22 of 37 steps pass, 15 fail; all 37 pass on 1.17.0 (section 4). Seven of the 22 passing steps start no Renode (`measure-lock-test`; `golden`, which re-reads the spike step's outputs; `packages`; `pi-static-test`; `vscode-templates`; `dms-system`, which only elaborates; and `docs-sync`; read from their recipes). The failures are bb's protocol with Renode (the reconnect, the held drive's timing of GPIO events, bb's verify after a deferred event, one server-mode test) and one Renode fix that changes at least 18 golden directories of the Zephyr nRF52840 boards. librenode coexists with libngspice in a Rust host, with identical results in every order run; a managed fault is caught as .NET expects only if ngspice is initialised first or the signal actions are restored around `ngSpice_Init` (one probe run per order; section 6.5).

**O0c (Renode 1.17.1, with or without the in-process transport).** The report listed it as "not analysed in depth", with performance unmeasured. Against its entries:

| O0c's entry in section 6 | Measured here |
|---|---|
| "Removes: perhaps the reconnect machinery" | 1.17.1 removes what bb's reconnect calls, so bb must change either way. The stack-leak fix that would make the reconnect unnecessary was read, not run past 524 000 messages |
| "and the IPC share of the fixed cost" | In process, RUN_FOR is 0.50x by medians and 0.42x by means, and GET_TIME 0.018x, of the TCP figures on 1.17.1 (section 6.3) |
| "Not the RUN_FOR thread churn (inference)" | Consistent: an in-process RUN_FOR per cell still costs 110 µs median (184 µs mean) with about 1.8 voluntary switches per cell (session medians), against about 11.2 µs of Renode's own work per quantum |
| "Correctness: results may change" | At least 18 golden directories change, all on the Zephyr nRF52840 boards (the boot WFE); 13 more of those boards' goldens were not run (section 4.4); the STM32 boards, nrf-feedback, nrf-saadc, E1 at `fast`, the bench and pi-idd keep theirs on `run-for` |
| "Performance: unmeasured" | Over TCP, `run-for`: 0.98x to 1.19x of 1.17.0 per cell (resolved +16 % and +9 % on spike and feedback). Held: not measurable over whole runs; 0.77x to 1.03x over the edge-free windows by medians, resolved only on feedback-poll (0.77x, 5 of 5 rounds) |
| "Risk: .NET 10 in the same process as Rust and libngspice: signal handlers, … the runtime's threads" | Identical results in every order run; with librenode initialised first, a managed fault aborts the process unless the signal actions are restored (one probe run); 26-28 threads; the host's VmHWM about 563 000 kB, against the Renode process's 593 000 kB over TCP |
| "The pool's process isolation (ADR-004) would need replacing" | Not run; one runtime per process (read from `renode_api.h`) |

**O0b (adopted; ADR-003 Amendments 13-15).** The held drive relies on 1.17.0 sending a GPIO event from the pin hook, before the next hold. On 1.17.1, as bb is today, every held bb run fails at its first output edge, and `ec-reconnect`'s adc held legs (its feedback held legs fail on the reconnect first) and `held-equiv-test` fail with it. No bb run was made in process; there the benchmark's held runs show the same one-cell-late delivery (section 6.3), which bb's check would reject (inference). AGENTS.md's Renode-upgrade rule lists those gates, with the held engine tests in `cargo-test` (6 of `held.rs`'s 7 fail here; `held_drop.rs`'s one test passes) and `make held-equiv` (not run, section 8); this run shows which of the others fail and why. In the benchmark, Renode's `SynchronizedTimers` mode restores 1.17.0's delivery cell for the held drive on 1.17.1, in process and over TCP (section 4.5); no bb run was made in that mode, and the mode also changes how Renode applies inputs from other time domains. Over TCP on 1.17.1, a held cell costs 85.1 µs median in the benchmark (no bb kernel, no ngspice); bb's own held spike cell over External Control costs about 177 µs on 1.17.1 (section 5.3).

**Decision point C.** It reads: "If in-process handoff is about 10-45 µs and throughput matches Renode, O3a dominates O1 on speed." Item 11 (an own-emulator prototype) was not run, so this report measures only Renode's side of that comparison:

- **`run-for` drive, one RUN_FOR per cell, in process:** 111 µs median and 186 µs mean per cell (the step, RUN_FOR + GET_TIME) on the sleeping spike, 2.5x to 4x above the 45 µs end of the band.
- **Held drive, in process:** 8.4 µs median and 11.8 µs mean per cell, at or below the band: the median under its 10 µs end, the mean inside it. The hold's own cost in process is not resolved (between about 0 and 2.6 µs per cell, section 6.3), so most, but not shown to be all, of the in-process held cell is Renode's per-quantum work rather than the transport. The report's summary item 5 and its section 7 attribute the 10-45 µs band to an own, non-Renode emulator; its section 5.4 estimated 1-10 µs per in-process hold.
- **The limits of that held figure:**
  - one board, the sleeping STM32 spike, with no MCU inputs. Phase A measured Renode's own cost at 18.9 µs per quantum on busy code (1.17.0, on Phase A's host);
  - no bb boundary work. In process, the hold is a call on Renode's RUN_FOR thread; boundary work would run there, or pay a thread handoff (23-29 µs on Phase A's host, [phase-a-results.md](phase-a-results.md) section 2; not measured here);
  - 1.17.1 delivers an output edge in the held drive one cell after `run-for` does in its default emulation mode (section 4.3; `SynchronizedTimers`, section 4.5), so bb's held drive cannot use it as it stands;
  - ngspice alone costs 31.6 µs per cell (median; 33.6 µs mean) even on the RC deck, and in one process the `run-for` co-simulation adds, per round, about 46 µs per cell by medians (11-138) and about 109 µs by means (25-233) over the two engines alone (section 6.5). A held co-simulation was not built; the two engines alone (the in-process held cell and ngspice) give a floor of about 40 µs per cell by medians (8.4 + 31.6) and 45 µs by means (11.8 + 33.6), and on `run-for` the interaction added about 46 µs per cell by medians and 109 µs by means (per round 11-138 and 25-233 µs) (inference).
- **Against bb's own cell.** bb's one-cell spike cell on 1.17.1 over External Control costs 512 µs on `run-for` (section 5.2) and about 177 µs held (the 10-49 ms window slope, section 5.3), against the benchmark's bare 388 µs (RUN_FOR, mean) and 91.3 µs (held, mean) on the same host and version. So about 120 µs and 86 µs of each bb spike cell lie outside what the benchmark replaces (ngspice, the kernel, bb's own work per cell). If that part stayed as it is (inference), the in-process figures (184 and 11.8 µs, means) would take a spike cell to about 310 µs on `run-for` and about 97 µs held: about 0.6x and 0.55x of bb's cell today, not the benchmark's 0.42x and 0.13x (paired ratios of means); section 6.5's co-simulation, where the in-process RUN_FOR's mean rose from 184 to about 277 µs with ngspice alternating, suggests less. The same absolute saving is a smaller share of E1 ok-cold's cell (1 137 µs on `run-for` on 1.17.1, 499 µs held on 1.17.0) and of E3 step's (3 674 and 3 447 µs).
- **Throughput.** Renode 1.17.1's own work is about 11.2 µs per 10 µs quantum on the WFI spike (the no-hold loop, its warm-up included; section 6.3). The "throughput matches Renode" half of the condition needs item 11's emulator, which was not run.

**Against the research report's reading of 1.17.1.** Section 3.2 lists the reflection on `RestartConnection` among what pins Renode to 1.17.0. It cites the GPIO deferral from its `renode-1.17.1` source tarball (from builds.renode.io; its heading also names the nightly `1.17.1+20261217git65fca56da`). The release tag (`e91f823`) has both: the method is gone and the deferral is there (`EC/GPIOPort.cs:127-162, 236-256`). Section 3.2 describes the deferral as removing the mid-slice GPIO hold; the runs add that it breaks bb's held drive as built and changes when bb's `run-for` verify sees a reset's or a PPI's pin change.

## 8. Caveats and what was not run

- **The host is not the baseline host** (section 2.1), and its run-to-run spread is large: single runs fall from 24 % below to 41 % above their median (section 5.2). Only the spike's and feedback's whole-run `run-for` differences, and the polling firmware's window differences, are resolved.
- **The gate loops are N = 1** and confounded (section 4.1). Their times are not measurements.
- **adc's timing excludes reconnects** on both versions (section 5.1).
- **The held windows** cover only the first 49 ms, before any output edge, and hold no non-grant record (section 5.3).
- **The librenode benchmark** is one board with no MCU inputs, no bb kernel and, outside the co-simulation, no ngspice. It runs on 1.17.1 only: 1.17.0's librenode has no External Control exports, so there is no in-process comparison on 1.17.0. Its figures are bare transport costs, not bb's cell (section 7).
- **The `SynchronizedTimers` runs** (section 4.5) are that benchmark, N = 1 per configuration (3 runs for each held `SynchronizedTimers` configuration on 1.17.1, 2 on 1.17.0) and not under the measurement lock: they show delivery cells, not costs.
- **Corrections between the stages**, applied above:
  - the source survey said librenode is not in the portable package; it is (section 6.1);
  - the gate stage reported "7 of 37 test binaries" and "174 pass" for `cargo-test`; the log has 45 test binaries, 7 failing, 444 tests passing (section 4.2);
  - the source survey predicted that the boot WFE "probably never sleeps" and that no committed firmware executes a WFE; on 1.17.0 it sleeps (section 4.4);
  - the verification of the first version of this report corrected, from the raw files: the cause of `ec-reconnect`'s feedback held legs (the reconnect, not the held drive); `held-equiv-test`'s 20 ms `spike-jit` held run, which passes; the W1 differences (section 4.4); the librenode run count (78, not 84) and the lowest load (0.78); the fault probe's evidence (one run, no exit status); SIGBUS, which `ngSpice_Init` leaves alone; and the spread and resolution rule of section 5.2;
  - the second verification round corrected, each re-checked against the raw files or the sources:
    - the hold's own cost in process: +0.02 µs set a timed-cell mean against a whole-loop mean; like for like it is not resolved, between about 0 and 2.6 µs per cell, and over TCP +87 µs (77-95), not +82 (72-91) (section 6.3), with section 7's reading of the held cell;
    - W2: not unchanged except the verify; both cases differ from their goldens by cause 3, rule-200 in `nets.csv` too (sections 3, 4.4);
    - the coexistence: identical results in every order; the order decides only whether a managed fault is caught (sections 1, 6.5, 7 and the unified-engine.md status line);
    - the held windows: paired by round, only the polling firmware's differences are resolved, and the whole-run comparison resolves only the spike and feedback (sections 1, 5.3, 7);
    - Phase A: its 625 µs is the RUN_FOR request alone, its spike cell was 754 µs against 440 µs here, and its host's handoff and throughput figures are not this host's (sections 2.1, 6.4, 7);
    - the 18 changed goldens are a lower bound (13 more not run); the benchmark's figures are set against bb's own cell; the summary gives means beside medians;
    - smaller wording and figures: E3 step and the polling firmware ("no difference"), the failing steps' work, the PPI test's verify, the switch, CPU, load, thread and run counts (42 in-process timed runs, 56 in all, not about 45), the fault probe's return code, the bench's session, DNNE's runtime search, section 3's rows 3, 10, 11 and 14, and the research report's 1.17.1 source;
  - the final check corrected, each re-checked against the raw files or the sources (`$R/round2/apply/recheck.txt`): the source clones (DNNE is not shallow, section 3); `HandleTimeDomainEvent`'s lines and callers, the emulation mode's 1.17.0 lines and where the recorder and player are refused (section 4.5); the repeats of the `SynchronizedTimers` runs (sections 4.5 and 8); which runs `analyse.py` checks for the end time and the handler thread (section 6.2); the held engine tests, 6 of 8 failing (section 7); and decision point C's co-simulation range, which joined a median and a mean (section 7).
- **Not run, and why:**
  - `make held-equiv`, `make gdb` (the full gate), `make inspect-api`, `make inspect-test`, `make stop-view-test`, `make ec-long`, `make pool-equiv`, the full `make dms-home` and `make dms-vsense`, and `make docs-plots-check`: outside item 12's `make test`, and most would fail by causes 1-3 before measuring anything new. The inspector's pending CPU edges (source survey: a breakpoint stop no longer sees the halted cell's edges) were therefore not checked.
  - The gates that need `DMS_REPO` (`dms-crosscheck`, `dms-suite-check`, `pi-spike`, the cross-check of `dms-e1-system`): there is no dial-me-spinner checkout on this host.
  - `make fw-rebuild` and `dms-wfw-test`: not in `make test`.
  - Any bb change to run on 1.17.1 (a reconnect replacement, held delivery, verify tolerance): this item is a measurement only.
  - bb on 1.17.1 with Renode's `SynchronizedTimers` mode (section 4.5): only the benchmark ran in it, so whether it avoids cause 2 in bb without changing results is not known.
  - Any timing at bb's defaults (multi-cell grants, lookahead) on either version: the per-cell figures of section 5 are one-cell references only, and Renode's own work per quantum was measured only in process on 1.17.1 (section 6.3), so how 1.17.1 changes default runs, such as E3 typ, is not measured.
  - An in-process `bb run`, a held co-simulation, and boards other than the spike in process.
  - A `DOTNET_gcServer=0` or JIT-profile A/B on 1.17.1, and whether .NET 10 plays the JIT profiles back.
  - Not identified: the interrupt that sets the event register before the boot WFE on 1.17.1; the `signal()` sites for SIGCHLD and SIGILL in libngspice.

## 9. Files

**Committed** with this report: this file, and one status line under item 12 of [unified-engine.md](unified-engine.md) section 8.

**Not committed.** Kept on the measurement host under `$R` = `/tmp/claude-0/s/915500767492/scratchpad/r1171`, a scratch directory that a reboot or a cleanup can clear. Every table above carries its numbers; the files are the raw data behind them:

- `dl/`: the 1.17.1 tarball. `src/`: the source clones of both versions (renode, Infrastructure, tlib; DNNE at `f3ad8ba` in the 1.17.1 clone).
- `prepare/`: `--version` outputs, the tarball listing, the file and size diffs of the installs, the source diff stats, the worktree, build and firmware logs.
- `survey-a/`: the source diffs (`ec.diff`, `time.diff`, `emulation.diff`, `nvic.diff`, `tlib.diff`, `gdb.diff`, `translationcpu.diff`, `machine.diff`, `models.diff`, `repl-entry.diff`) and the plugin identifier lists. `surveyB/`: the librenode ELF listing, the export lists, libngspice's disassembly and its `ngSpice_Init` excerpt.
- `gates/`: `r1171/` and `r1170/` (the step loops: `make-test.log`, `test-timing.tsv`, `meta.txt`, `renode-procs.txt`, `out/`), `cargo-nff/`, `t1171/`, `t1170/`, `w1171/`, `x1171/`, `exp-wfe/`, `exp-w2/`, `step-table.txt`, the cache hashes, and `bin/` (the loop runner and the `run-for` wrapper).
- `timing/`: `feas/`, `winfeas/`, `runs/`, `runs2/`, `analysis.txt`, `analysis2.txt`, `pooled.txt`, the session logs and Renode process samples, `bin/` (`measure.sh`, `rows.sh`, `perf_ab_win.sh`, `analyse.py`), and `kept/` (the work directories bb kept from the failed feasibility runs).
- `librenode/`: the crate `bench/`, `run.sh`, `analyse.py`, `runs/m1`, `runs/m2` with their analyses, `feas/`, `smoke/`, `coexist/`, `coexist2/`, `probe/`.
- `round2/`: the second verification round's scripts (`numbers/`, `skeptic/`, `src-doc-check/`, `fix/`) and the `SynchronizedTimers` lead (`lead/`: the benchmark's copy with its target directory, `bench-emulation-mode.diff`, `run.sh`, `analyse.py`, `runs/`); `apply/recheck.txt`, the final check's findings re-checked.

The measurements changed no repository file. The Renode pin, `scripts/setup.sh` and `~/.local/bin/renode` are unchanged.
