#!/usr/bin/env bash
# ADR-003 Amendment 13 (O0b): the held Renode drive's gates, one case set each, every run checked by
# scripts/check_held_equiv.py (see there for what each drive and flag requires):
#
#   full  gate HG4 (held step 1): make held-equiv, in the nightly tier (below);
#   test  gate HG2 (held step 3): make held-equiv-test, a make test step (budget +30 s): short
#         one-cell runs of the spike (60 ms), feedback (110 ms: the PB0 rise and fall), adc (60 ms:
#         the PA4 step and the conversions that follow it; --adc-push every --verify every) and E1
#         ok-cold (40 ms: four of its edges; the committed project, its image given by --image) in
#         both drives, nets.csv, nets.vcd and the whole events.jsonl identical, each held
#         renode.log without an External Control warning or error and with its run-for twin's
#         warning and error lines (Renode's wake diagnostic allowed); feedback held with
#         --engine-order analog-first against the same twin; the spike at --renode-quantum 20us
#         --max-quantum 20us in both drives; one held run with an empty BB_CACHE_DIR that leaves
#         exactly one JIT profile; the selection: the spike's, feedback's and E1 ok-cold's one-cell
#         runs under --renode-drive auto are held (the held summary with holds = t_end / L, one
#         t = 0 hold, registrations = reconnects + 1; E1's run.json options.renode_drive "held"; a
#         board file writes no run.json, ADR-003 Amendment 14) and equal their twins, the spike's
#         default run (10 ms grants) under auto is run-for (no held summary, no auto line) and gives
#         its golden, and held is refused there; W1 and W2 (both bind #bor), 2 ms each: auto picks
#         run-for with its stderr reason and no run.json renode_drive key, and held is refused
#         before any output; and since held step 3b (ADR-003 Amendment 15) five of these runs again
#         with no --renode-drive, bb run's default: the spike's, feedback's and E1 ok-cold's one-cell
#         runs held and equal to their twins, the spike's default run run-for with its golden,
#         and W1 run-for with auto's reason;
#   ec    gate HG3 (held step 3): make ec-reconnect, a make test step (budget +20 s net): the
#         one-cell references of examples/adc (--adc-push every) and examples/feedback with the
#         Renode engine replacing its External Control connection every EC_MESSAGES (default
#         2000) messages: adc and feedback held at K = 1000 and K = 100, and both run-for (the
#         RUN_FOR reconnect path, with the GPIO inputs and the ADC host port's timed inputs), each
#         against every line of its committed hashes (the whole events.jsonl included), at least
#         one reconnect and, held, registrations = reconnects + 1, one t = 0 hold, and the engine's
#         reconnect count equal to the summary's.
#
# The full set, make held-equiv: every committed one-cell reference that may run held (one cell, no
# --gdb, no #bor, no fault) runs with --renode-drive held, and scripts/check_held_equiv.py checks it:
#
# - against every line of its run-for-made golden, the whole events.jsonl included where the golden
#   has that line (grant records too: every grant of a one-cell run is one cell in both drives);
# - where the golden has no events.jsonl line or there is no golden (the spike's and feedback-open's
#   one-cell runs, the bench legs, the nrf-pwm, device-smoke and multi-producer references), against
#   a run-for run of the same arguments (its twin), whole files;
# - the held summary on stderr: holds = t_end / L, chunks = ceil(holds / K), registrations =
#   reconnects + 1, one t = 0 hold, no reset; a project run's run.json options.renode_drive "held"
#   (a board file writes no run.json; the summary is its record); a run without them fails the gate;
# - each held run's renode.log copy (BB_RENODE_LOG_COPY) without an External Control warning or error
#   and, on the spike, feedback, adc, nrf-feedback, E1 ok-cold and E3 step, with its twin's warning
#   and error lines (Renode's `Thread has been woken up` diagnostic allowed); the check's negative
#   controls: each wrong hold answer's line (HG1's Fault::BadHoldAck kinds), a warning only the held
#   log has and a missing log are flagged, and a held run without the log knob leaves no copy;
# - each E2 and E3 case with at least one UART log record (the UARTE's PPI path ran, rule 2);
# - --verify every on adc; feedback with --engine-order analog-first; the lookahead-inert reference
#   (no plugin) and the polling firmware against feedback's golden;
# - 10-run determinism of feedback, E1 ok-cold and E3 step (DET_RUNS, DET_JOBS at a time), one hash
#   per file and equal to the twin and the golden;
# - K = 1 and K = 10 000 (BB_RENODE_HELD_CHUNK, a test knob) on the spike and feedback; E3 step at
#   K = 100 with BB_RENODE_EC_MESSAGES=2000 (reconnects at chunk starts) against its golden;
# - E3 typ held, run by this gate (make dms-home's typ reference stays run-for, decision 13);
# - the brown-out boards (#bor among the Renode pins: every project whose nRF52840 binds
#   nordic/nrf52840-qiaa:pof, as one at pi fidelity does: W1, W2, E1 on the system, E1 at pi in
#   pi-glue and the nRF supply current references of pi-idd): every reference with
#   --renode-drive auto runs run-for (no held summary, no run.json renode_drive key, auto's stderr
#   reason) and equals its golden, and --renode-drive held is refused before any output; the
#   spike's default run (10 ms grants) under auto is run-for and equals its golden, while held is
#   refused.
#
# Every Renode is fresh (a held run never leases, decision 13; BB_RENODE_POOL is unset so the twins
# do not lease either). The full set's project copies are made by the gates' own prepare modes in
# WORK; the test and ec sets run the committed boards and projects (bb run is read-only on a
# project).
#
#   scripts/held_equiv.sh <bb> <out> [full|test|ec]   (default full)
#   HELD_EQUIV_JOBS  runs at a time (default 5 for full, 4 for test and ec), the longest first (a
#                    run-for run counts three times its cells)
#   HELD_EQUIV_ONLY  an extended regex on case names: run only those (diagnosis; the gate then
#                    reports PASS (partial))
#   DET_RUNS, DET_JOBS  the determinism runs (10, 5 at a time)
#   HELD_EQUIV_WORK  the full set's project copies (default $BB_SCRATCH/bb-held-equiv)
#   EC_MESSAGES      the ec set's reconnect interval (default 2000, BB_RENODE_EC_MESSAGES)
set -euo pipefail
[[ $# -eq 2 || $# -eq 3 ]] || { sed -n '2,79p' "$0"; exit 2; }
ROOT=$(cd "$(dirname "$0")/.." && pwd)
BB=$(realpath "$1")
OUT=$(realpath -m "$2")
SET=${3:-full}
case $SET in
  full) LABEL=held-equiv ;;
  test) LABEL=held-equiv-test ;;
  ec) LABEL=ec-reconnect ;;
  *) echo "held_equiv.sh: unknown case set '$SET' (full, test or ec)" >&2; exit 2 ;;
esac
WORK=${HELD_EQUIV_WORK:-${BB_SCRATCH:-$HOME/.cache}/bb-held-equiv}
if [[ $SET == full ]]; then JOBS=${HELD_EQUIV_JOBS:-5}; else JOBS=${HELD_EQUIV_JOBS:-4}; fi
ONLY=${HELD_EQUIV_ONLY:-}
DET_RUNS=${DET_RUNS:-10}
DET_JOBS=${DET_JOBS:-5}
EC_MESSAGES=${EC_MESSAGES:-2000}
PY=${PYTHON:-python3}
unset BB_RENODE_POOL BB_RENODE_HELD_CHUNK BB_RENODE_EC_MESSAGES BB_RENODE_LOG_COPY
cd "$ROOT"
rm -rf "$OUT"
mkdir -p "$OUT"

# --- The project copies, by each gate's own prepare mode (bb run is read-only on a project). -------
prep() { # <name> <command...>
  local name=$1
  shift
  if ! "$@" > "$OUT/prepare-$name.log" 2>&1; then
    echo "$LABEL: FAIL: preparing $name:"; tail -8 "$OUT/prepare-$name.log"; exit 1
  fi
}
if [[ $SET == full ]]; then
  mkdir -p "$WORK"
  echo "$LABEL: preparing the project copies in $WORK"
  prep dms-rail env DMS_RAIL_WORK="$WORK/dms-rail" bash scripts/dms_rail.sh prepare "$BB"
  prep dms-vsense env DMS_VSENSE_WORK="$WORK/dms-vsense" bash scripts/dms_vsense.sh prepare "$BB"
  prep dms-e1-system env DMS_E1_SYSTEM_WORK="$WORK/dms-e1-system" bash scripts/dms_e1_system.sh prepare "$BB"
  prep pi-glue env PI_GLUE_WORK="$WORK/pi-glue" bash scripts/pi_glue.sh prepare "$BB"
  prep pi-idd env PI_IDD_WORK="$WORK/pi-idd" bash scripts/pi_idd.sh prepare "$BB"
  prep bench env BENCH_WORK="$WORK/bench" bash scripts/bench_gate.sh prepare "$BB"
  prep adc-kicad env ADC_KICAD_WORK="$WORK/adc-kicad" bash scripts/adc_kicad.sh --prepare "$BB"
  prep dms-w1 env DMS_W1_WORK="$WORK/dms-w1" bash scripts/dms_w1.sh prepare "$BB"
  prep dms-w2 env DMS_W2_WORK="$WORK/dms-w2" bash scripts/dms_w2.sh prepare "$BB"
fi

# --- The cases. ------------------------------------------------------------------------------------
# The reference arguments are those of the gates that commit each golden (Makefile, scripts/*.sh); a
# drift shows as a difference from the golden. One line per run:
#   name|drive|weight|gold|twin|flags|env|args
# weight: lattice cells, to start the longest runs first. Drives, gold, twin, flags and env as in
# scripts/check_held_equiv.py.
SPIKE="--netlist examples/spike/board.cir --firmware examples/spike/firmware/build/blinky.elf --target U1 \
  --for 500ms --probe net:LED_A --probe net:PA5"
FB_BOARD="--netlist examples/feedback/board.cir --target U1 --for 500ms --probe net:SENSE --probe net:LED_B \
  --probe net:U1.PA5 --probe net:U1.PB0 --probe net:U1.PA6"
FB="--firmware examples/feedback/firmware/build/feedback.elf $FB_BOARD"
FB_POLL="--firmware examples/feedback/firmware/build/feedback_poll.elf $FB_BOARD"
FB_OPEN="--netlist examples/feedback-open/board.cir --firmware examples/feedback/firmware/build/feedback.elf \
  --target U1 --for 500ms --probe net:SENSE --probe net:U1.PB0 --probe net:U1.PA6"
ADC_PROBES="--probe net:ADC_IN --probe net:U1.PA4 --probe net:U1.PA5 --probe net:U1.PA6 --probe net:U1.PA7"
ADC="--netlist examples/adc/board.cir --firmware examples/adc/firmware/build/adc_board.elf --target U1 \
  --for 300ms $ADC_PROBES --probe net:LED"
ADC_OPEN="--netlist examples/adc/board-open.cir --firmware examples/adc/firmware/build/adc_board.elf --target U1 \
  --for 300ms $ADC_PROBES"
NRF_FW=engines/cpu-renode/tests/firmware/nrf52840/build
NRF_FB="--firmware $NRF_FW/nrf_feedback.elf --netlist examples/nrf-feedback/board.cir --target U1 --for 500ms \
  --probe net:SENSE --probe net:LED_B --probe net:U1.P0.13 --probe net:U1.P0.11 --probe net:U1.P0.15"
NRF_SAADC="--netlist examples/nrf-saadc/board.cir --target U1 --firmware $NRF_FW/nrf_saadc_burst.elf --for 30ms \
  --probe net:AIN --probe net:MARK"
NRF_PWM="--netlist examples/nrf-pwm/board.cir --firmware $NRF_FW/nrf_pwm_step.elf --target U1 --for 120ms \
  --renode-pool off --probe net:A1 --probe net:A2 --probe net:U1.P0.26 --probe net:U1.P0.05"
DEVICE_SMOKE="--netlist tests/device-smoke/board.cir --firmware examples/feedback/firmware/build/feedback.elf \
  --target U1 --for 200ms --renode-pool off --probe net:HOME_N --probe net:LED_B --probe net:SENSE"
MULTI_PRODUCER="--netlist tests/multi-producer/board.cir --firmware examples/dial-me-spinner/firmware/prebuilt/homing.elf \
  --target U1 --for 100ms --renode-pool off --sample-rate 100kHz --probe net:VSYS_SENSE --probe net:HOME_N \
  --probe net:U1.P0.26 --probe net:U1.P1.15 --probe net:M1.HOME_N"
E3=examples/dial-me-spinner/e3
FWD=examples/dial-me-spinner/firmware/prebuilt
E3_PINS="--probe net:VSYS --probe net:HOME_N --probe net:U10.P0.26 --probe net:U10.P0.05 --probe net:U10.P0.07 \
  --probe net:U10.P0.11 --probe net:U10.P1.15 --probe net:M1.HOME_N"
E3_STEP="--netlist $E3/board-step.cir --firmware $FWD/homing_step.elf --target U10 --for 45ms --probe net:VSYS \
  --probe net:HOME_N --probe net:MOT_NSLEEP --probe net:U10.P0.26 --probe net:U10.P0.05 --probe net:U10.P0.07 \
  --probe net:U10.P0.11 --probe net:U10.P1.15 --probe net:M1.HOME_N --probe net:MOT_A_OUT1 --probe net:COILA_L \
  --probe net:MOT_B_OUT1 --probe net:COILB_L --probe net:NB_VBAT --probe net:NB_VSYS --sample-rate 1MHz"
e3_board() { # <board> <for>
  echo "--netlist $E3/$1 --firmware $FWD/homing.elf --target U10 --for $2 $E3_PINS --sample-rate 10kHz"
}
rail() { # <ok|wrong> <bench>
  echo "--project $WORK/dms-rail/proj-$1 --bench $WORK/dms-rail/proj-$1/bench/$2.toml --for 120ms"
}
vsense() { # <project> <bench> <for>
  local p=$WORK/dms-vsense/proj-$1
  echo "--project $p --bench $p/bench/$2.toml --for $3 --probe net:VSYS_SENSE --sample-rate 10kHz"
}
w1() { # <case> <bench> [assertion file]
  local p=$WORK/dms-w1/dms/w1-$1
  echo "--project $p --bench $p/bench/$2.toml --for 20ms${3:+ --assert $WORK/dms-w1/dms/asserts/$3}"
}
w2() { # <case> <bench> <for> <assertion file>
  local p=$WORK/dms-w2/dms/w2-$1
  echo "--project $p --bench $p/bench/$2.toml --for $3 --assert $WORK/dms-w2/dms/asserts/$4"
}
bench() { # <bench> <for>
  local p=$WORK/bench/p
  echo "--project $p --bench $p/bench/$1.toml --for $2 --sample-rate 10kHz"
}
G=tests/golden
CELL="--max-quantum 10us"
OFF="--lookahead off"
cases() {
  # The spike: its golden (partition.sha256) has no events.jsonl line, so a run-for twin.
  echo "spike|held|50000|$G/spike/partition.sha256|spike-runfor|logset|-|$SPIKE $CELL"
  echo "spike-runfor|run-for|50000|$G/spike/partition.sha256|-|-|-|$SPIKE $CELL"
  echo "spike-k1|held|50000|$G/spike/partition.sha256|spike-runfor|-|BB_RENODE_HELD_CHUNK=1|$SPIKE $CELL"
  echo "spike-k10000|held|50000|$G/spike/partition.sha256|spike-runfor|-|BB_RENODE_HELD_CHUNK=10000|$SPIKE $CELL"
  # Not one-cell (10 ms grants): auto is run-for and gives the default run's golden; held is refused.
  echo "spike-default-auto|auto|50|$G/spike/outputs.sha256|-|noautoline|-|$SPIKE"
  echo "spike-default-held|refuse|0|-|-|expect=lattice cell|-|$SPIKE"
  # examples/feedback's reference, its K sweep, analog-first, the lookahead-inert reference (no
  # plugin: lookahead off by default) and the polling firmware, all against its golden.
  echo "feedback|held|50000|$G/feedback/outputs.sha256|feedback-runfor|logset|-|$FB $OFF"
  echo "feedback-runfor|run-for|50000|$G/feedback/outputs.sha256|-|-|-|$FB $OFF"
  echo "feedback-k1|held|50000|$G/feedback/outputs.sha256|-|-|BB_RENODE_HELD_CHUNK=1|$FB $OFF"
  echo "feedback-k10000|held|50000|$G/feedback/outputs.sha256|-|-|BB_RENODE_HELD_CHUNK=10000|$FB $OFF"
  echo "feedback-analog-first|held|50000|$G/feedback/outputs.sha256|-|-|-|$FB $OFF --engine-order analog-first"
  echo "feedback-noplugin|held|50000|$G/feedback/outputs.sha256|-|-|-|$FB --lookahead-plugin never"
  echo "feedback-poll|held|50000|$G/feedback/outputs.sha256|-|-|-|$FB_POLL $OFF"
  echo "feedback-open|held|50000|$G/feedback-open/partition.sha256|feedback-open-runfor|-|-|$FB_OPEN $CELL"
  echo "feedback-open-runfor|run-for|50000|$G/feedback-open/partition.sha256|-|-|-|$FB_OPEN $CELL"
  # The ADC boards (every-lattice-point references).
  echo "adc|held|30000|$G/adc/outputs.sha256|adc-runfor|logset|-|$ADC $OFF --adc-push every"
  echo "adc-runfor|run-for|30000|$G/adc/outputs.sha256|-|-|-|$ADC $OFF --adc-push every"
  echo "adc-verify-every|held|30000|$G/adc/outputs.sha256|-|-|-|$ADC $OFF --adc-push every --verify every"
  echo "adc-open|held|30000|$G/adc-open/outputs.sha256|-|-|-|$ADC_OPEN $CELL --adc-push every"
  echo "adc-kicad|held|30000|$G/adc-kicad/outputs.sha256|-|-|-|--project $WORK/adc-kicad/net --for 300ms $OFF --adc-push every"
  # The nRF52840 boards.
  echo "nrf-feedback|held|50000|$G/nrf-feedback/outputs.sha256|nrf-feedback-runfor|logset|-|$NRF_FB $OFF"
  echo "nrf-feedback-runfor|run-for|50000|$G/nrf-feedback/outputs.sha256|-|-|-|$NRF_FB $OFF"
  echo "nrf-saadc|held|3000|$G/nrf-saadc/outputs.sha256|-|-|-|$NRF_SAADC $OFF --adc-push every"
  echo "nrf-pwm|held|12000|-|nrf-pwm-runfor|-|-|$NRF_PWM $OFF"
  echo "nrf-pwm-runfor|run-for|12000|-|-|-|-|$NRF_PWM $OFF"
  echo "device-smoke|held|20000|-|device-smoke-runfor|-|-|$DEVICE_SMOKE $OFF"
  echo "device-smoke-runfor|run-for|20000|-|-|-|-|$DEVICE_SMOKE $OFF"
  echo "multi-producer|held|10000|-|multi-producer-runfor|-|-|$MULTI_PRODUCER $OFF"
  echo "multi-producer-runfor|run-for|10000|-|-|-|-|$MULTI_PRODUCER $OFF"
  # The log knob's control: a held run without BB_RENODE_LOG_COPY leaves no copy (that the log check
  # fails a missing copy is its self-test's control).
  echo "spike-nolog|held|2000|-|-|nolog|-|${SPIKE/--for 500ms/--for 20ms} $CELL"
  # E1 (acyclic: --max-quantum 10us).
  local c fw b
  for c in ok-nominal ok-cold wrong-nominal wrong-cold; do
    fw=${c%%-*} b=${c#*-}
    if [[ $c == ok-cold ]]; then
      echo "e1-$c|held|12000|$G/dms-rail/$c/outputs.sha256|e1-$c-runfor|logset|-|$(rail "$fw" "$b") $CELL"
      echo "e1-$c-runfor|run-for|12000|$G/dms-rail/$c/outputs.sha256|-|-|-|$(rail "$fw" "$b") $CELL"
    else
      echo "e1-$c|held|12000|$G/dms-rail/$c/outputs.sha256|-|-|-|$(rail "$fw" "$b") $CELL"
    fi
  done
  # The brown-out boards (ADR-003 Amendment 13, "Fences and rules"): every project whose nRF52840
  # binds nordic/nrf52840-qiaa:pof, which an nRF52840 at pi fidelity does, has the `bor` observe
  # port among its Renode pins (U1.#bor, main:U10.#bor), so the static rule keeps it on run-for:
  # E1 on the system, E1 at pi (pi-glue), the nRF supply current (pi-idd), W1 and W2 (below). auto
  # is run-for with its reason and gives the golden; held is refused before any output.
  for c in ok-cold ok-nominal; do
    local p=$WORK/dms-e1-system/dms/e1-system-ok
    echo "e1-system-$c-auto|auto|12000|$G/dms-e1-system/$c/outputs.sha256|-|autoline|-|--project $p --bench $p/bench/${c#ok-}.toml --for 120ms $CELL"
  done
  echo "e1-system-ok-cold-held|refuse|0|-|-|expect=#bor|-|--project $WORK/dms-e1-system/dms/e1-system-ok --bench $WORK/dms-e1-system/dms/e1-system-ok/bench/cold.toml --for 120ms $CELL"
  local pg=$WORK/pi-glue PGP="--probe net:+3V3 --probe net:LED_PWR_EN $CELL $OFF"
  echo "pi-glue-ok-cold-auto|auto|12000|$G/pi-glue/ok-cold/outputs.sha256|-|autoline|-|--project $pg/proj-ok --bench $pg/proj-ok/bench/cold-pi.toml --for 120ms $PGP"
  echo "pi-glue-wrong-cold-auto|auto|12000|$G/pi-glue/wrong-cold/outputs.sha256|-|autoline|-|--project $pg/proj-wrong --bench $pg/proj-wrong/bench/cold-pi.toml --for 120ms $PGP"
  echo "pi-glue-ioh-cold-auto|auto|3200|$G/pi-glue/ioh-cold/outputs.sha256|-|autoline|-|--project $pg/proj-ok --bench $pg/proj-ok/bench/cold-pi-ioh.toml --for 32ms $PGP"
  echo "pi-glue-ok-cold-held|refuse|0|-|-|expect=#bor|-|--project $pg/proj-ok --bench $pg/proj-ok/bench/cold-pi.toml --for 120ms $PGP"
  local pi=$WORK/pi-idd
  echo "pi-idd-duty-auto|auto|5000|$G/pi-idd/duty/outputs.sha256|-|autoline|-|--project $pi/proj-duty --bench $pi/proj-duty/bench/pi.toml --for 50ms $CELL $OFF"
  echo "pi-idd-radio-auto|auto|5000|$G/pi-idd/radio/outputs.sha256|-|autoline|-|--project $pi/proj-duty --bench $pi/proj-duty/bench/pi-radio.toml --for 50ms $CELL $OFF"
  echo "pi-idd-feedback-auto|auto|50000|$G/pi-idd/feedback/outputs.sha256|-|autoline|-|--project $pi/proj-feedback --bench $pi/proj-feedback/bench/pi.toml --for 500ms $CELL $OFF"
  echo "pi-idd-duty-held|refuse|0|-|-|expect=#bor|-|--project $pi/proj-duty --bench $pi/proj-duty/bench/pi.toml --for 50ms $CELL $OFF"
  # The bench legs (their goldens have no events.jsonl line: run-for twins), as bench-update makes them.
  local leg bn for
  for leg in stimulus:stimulus:300ms trigger:trigger:70ms set:digital-set:100ms dpwl:digital-pwl:100ms \
             dplay:digital-playback:100ms psmall:playback-small:300ms ppwl:playback-pwl:300ms; do
    IFS=: read -r c bn for <<< "$leg"
    echo "bench-$c|held|$(( ${for%ms} * 100 ))|$G/bench/$c.sha256|bench-$c-runfor|-|-|$(bench "$bn" "$for") $OFF $CELL"
    echo "bench-$c-runfor|run-for|$(( ${for%ms} * 100 ))|$G/bench/$c.sha256|-|-|-|$(bench "$bn" "$for") $OFF $CELL"
  done
  # E2 (every-lattice-point references; UART records required).
  local v
  for v in s1:1s:vsense:2100ms s1-none:1s-none:vsense:2100ms s50:50ms:vsense:650ms s50-none:50ms-none:vsense:650ms \
           c5:c5:vsense:1100ms c5-none:c5-none:vsense:1100ms sag:1s:sag:4300ms rec:1s:sag-recover:2300ms; do
    IFS=: read -r c p bn for <<< "$v"
    echo "e2-$c|held|$(( ${for%ms} * 100 ))|$G/dms-vsense/$c/outputs.sha256|-|uart|-|$(vsense "$p" "$bn" "$for") $OFF --adc-push every"
  done
  # E3: step (with its twin and the log set), typ (run here; make dms-home's typ reference stays
  # run-for), worst, park, the project route, and step at K = 100 reconnecting every 2000 messages.
  echo "e3-step|held|4500|$G/dms-home/step/outputs.sha256|e3-step-runfor|logset,uart|-|$E3_STEP $OFF"
  echo "e3-step-runfor|run-for|4500|$G/dms-home/step/outputs.sha256|-|-|-|$E3_STEP $OFF"
  echo "e3-step-ec|held|4500|$G/dms-home/step/outputs.sha256|-|uart,reconnect|BB_RENODE_HELD_CHUNK=100 BB_RENODE_EC_MESSAGES=2000|$E3_STEP $OFF"
  echo "e3-typ|held|270000|$G/dms-home/typ/outputs.sha256|-|uart|-|$(e3_board board.cir 2700ms) $OFF"
  echo "e3-worst|held|280000|$G/dms-home/worst/outputs.sha256|-|uart|-|$(e3_board board-ts75.cir 2800ms) $OFF"
  echo "e3-park|held|320000|$G/dms-home/park/outputs.sha256|-|uart|-|$(e3_board board-park.cir 3200ms) $OFF"
  echo "e3-project-step|held|4500|$G/dms-home/project-step/outputs.sha256|-|uart|-|--project $E3/step --bench $E3/step/bench.toml --for 45ms --sample-rate 1MHz $OFF"
  echo "e3-project-typ|held|270000|$G/dms-home/project-typ/outputs.sha256|-|uart|-|--project $E3/home --bench $E3/home/bench.toml --for 2700ms --sample-rate 10kHz $OFF"
  # W1 and W2, the brown-out boards the rule was written for.
  local w
  for w in rule:w1-stress:w1.toml blank4:w1-stress:w1.toml off:w1-stress:w1.toml margin:w1-margin:w1-margin.toml \
           margin-off:w1-margin:w1-margin.toml cosim:w1-cosim: cosim-budget:w1-cosim-budget: collapse:w1-collapse:; do
    IFS=: read -r c bn a <<< "$w"
    echo "w1-$c-auto|auto|2000|$G/dms-w1/$c/outputs.sha256|-|autoline|-|$(w1 "$c" "$bn" "$a") $CELL $OFF"
  done
  echo "w1-rule-held|refuse|0|-|-|expect=#bor|-|$(w1 rule w1-stress w1.toml) $CELL $OFF"
  for w in old:w2-old:20ms:w2-old.toml rule:w2-rule:20ms:w2-rule.toml old-200:w2-old:200ms:w2-old.toml \
           rule-200:w2-rule:200ms:w2-rule.toml; do
    IFS=: read -r c bn for a <<< "$w"
    echo "w2-$c-auto|auto|$(( ${for%ms} * 100 ))|$G/dms-w2/$c/outputs.sha256|-|autoline|-|$(w2 "$c" "$bn" "$for" "$a") $CELL $OFF"
  done
  echo "w2-old-held|refuse|0|-|-|expect=#bor|-|$(w2 old w2-old 20ms w2-old.toml) $CELL $OFF"
  echo "w2-rule-200-held|refuse|0|-|-|expect=#bor|-|$(w2 rule-200 w2-rule 200ms w2-rule.toml) $CELL $OFF"
}
# 10-run determinism (run after the cases, DET_JOBS at a time): byte-identical among themselves and,
# through the golden and the twin, equal to the run-for run.
det_cases() {
  local i
  for i in $(seq 1 "$DET_RUNS"); do
    echo "det-feedback-$i|held|50000|$G/feedback/outputs.sha256|feedback-runfor|det=feedback|-|$FB $OFF"
    echo "det-e1-ok-cold-$i|held|12000|$G/dms-rail/ok-cold/outputs.sha256|e1-ok-cold-runfor|det=e1-ok-cold|-|$(rail ok cold) $CELL"
    echo "det-e3-step-$i|held|4500|$G/dms-home/step/outputs.sha256|e3-step-runfor|det=e3-step,uart|-|$E3_STEP $OFF"
  done
}

# The test set (HG2, make held-equiv-test, in make test): short one-cell runs, each against a run-for
# twin of the same arguments (no golden is made at these lengths), the selection and the refusals.
# The lengths: the spike's first PA5 edge is at 50 ms; feedback's PB0 rises at 50.95 ms and falls at
# 101.45 ms; adc's PA4 rises at 49.98 ms and the conversions after it change the code bits; E1's
# first four edges are by 35.23 ms.
test_cases() {
  local s60=${SPIKE/--for 500ms/--for 60ms} fb=${FB/--for 500ms/--for 110ms}
  local adc="${ADC/--for 300ms/--for 60ms} $OFF --adc-push every --verify every"
  local d=examples/dial-me-spinner
  local e1="--project $d --bench $d/bench/cold.toml --image main:U10=$FWD/led_rail.elf --for 40ms $CELL"
  local w1="--project $d/w1 --bench $d/w1/bench/w1-stress.toml --image main:U10=$FWD/w1_rule.elf --for 2ms $CELL $OFF"
  local w2="--project $d/w2 --bench $d/w2/bench/w2-old.toml --image main:U10=$FWD/w2_old_rule.elf --for 2ms $CELL $OFF"
  echo "spike|held|6000|-|spike-runfor|logset|-|$s60 $CELL"
  echo "spike-runfor|run-for|6000|-|-|-|-|$s60 $CELL"
  echo "spike-20us|held|3000|-|spike-20us-runfor|logset|-|$s60 --renode-quantum 20us --max-quantum 20us"
  echo "spike-20us-runfor|run-for|3000|-|-|-|-|$s60 --renode-quantum 20us --max-quantum 20us"
  echo "spike-jit|held|2000|-|-|jit|-|${SPIKE/--for 500ms/--for 20ms} $CELL"
  echo "feedback|held|11000|-|feedback-runfor|logset|-|$fb $OFF"
  echo "feedback-runfor|run-for|11000|-|-|-|-|$fb $OFF"
  echo "feedback-analog-first|held|11000|-|feedback-runfor|-|-|$fb $OFF --engine-order analog-first"
  echo "adc|held|12000|-|adc-runfor|logset|-|$adc"
  echo "adc-runfor|run-for|12000|-|-|-|-|$adc"
  echo "e1-ok-cold|held|8000|-|e1-ok-cold-runfor|logset|-|$e1"
  echo "e1-ok-cold-runfor|run-for|8000|-|-|-|-|$e1"
  # The selection: one-cell runs under auto are held; the spike's default run is not one-cell.
  echo "spike-auto|auto-held|6000|-|spike-runfor|-|-|$s60 $CELL"
  echo "feedback-auto|auto-held|11000|-|feedback-runfor|-|-|$fb $OFF"
  echo "e1-ok-cold-auto|auto-held|8000|-|e1-ok-cold-runfor|-|-|$e1"
  echo "spike-default-auto|auto|50|$G/spike/outputs.sha256|-|noautoline|-|$SPIKE"
  echo "spike-default-held|refuse|0|-|-|expect=lattice cell|-|$SPIKE"
  # W1 and W2 bind #bor: auto picks run-for and says why; held is refused before any output.
  echo "w1-auto|auto|200|-|-|autoline|-|$w1"
  echo "w1-held|refuse|0|-|-|expect=#bor|-|$w1"
  echo "w2-auto|auto|200|-|-|autoline|-|$w2"
  echo "w2-held|refuse|0|-|-|expect=#bor|-|$w2"
  # Five of these runs again with no --renode-drive at all: bb run's default, auto since held step 3b
  # (ADR-003 Amendment 15). One run per outcome of the default and the three one-cell boards; W1
  # stands for the brown-out outcome (W2 has no run here).
  echo "spike-nodrive|default-held|6000|-|spike-runfor|-|-|$s60 $CELL"
  echo "feedback-nodrive|default-held|11000|-|feedback-runfor|-|-|$fb $OFF"
  echo "e1-ok-cold-nodrive|default-held|8000|-|e1-ok-cold-runfor|-|-|$e1"
  echo "spike-default-nodrive|default|50|$G/spike/outputs.sha256|-|noautoline|-|$SPIKE"
  echo "w1-nodrive|default|200|-|-|autoline|-|$w1"
}

# The ec set (HG3, make ec-reconnect, in make test): the adc and feedback one-cell references with a
# reconnect every EC_MESSAGES messages, against their committed hashes (every line), in both drives.
# The run-for legs keep ADR-004 Amendment 8's gate on the RUN_FOR drive for both boards: a run whose
# grants are longer than one cell (lookahead on, the gain gates' one-cell sides, --gdb, a brown-out
# board) still reconnects between RUN_FORs, and the ADC board's host port takes timed inputs across
# that reconnect (ADR-003 Amendment 15, after the review).
ec_cases() {
  local e="BB_RENODE_EC_MESSAGES=$EC_MESSAGES" k
  for k in 1000 100; do
    echo "adc-k$k|held|30000|$G/adc/outputs.sha256|-|reconnect|$e BB_RENODE_HELD_CHUNK=$k|$ADC $OFF --adc-push every"
    echo "feedback-k$k|held|50000|$G/feedback/outputs.sha256|-|reconnect|$e BB_RENODE_HELD_CHUNK=$k|$FB $OFF"
  done
  echo "adc-runfor|run-for|30000|$G/adc/outputs.sha256|-|reconnect|$e|$ADC $OFF --adc-push every"
  echo "feedback-runfor|run-for|50000|$G/feedback/outputs.sha256|-|reconnect|$e|$FB $OFF"
}

select_cases() { # keep the lines whose name matches HELD_EQUIV_ONLY (all without it)
  if [[ -n $ONLY ]]; then awk -F'|' -v re="$ONLY" '$1 ~ re'; else cat; fi
}

# The manifest for check_held_equiv.py (tab-separated; the arguments' whitespace collapsed), and the
# job lines, longest first.
manifest() { # <case lines on stdin>
  while IFS='|' read -r name drive _weight gold twin flags env args; do
    # shellcheck disable=SC2086
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$name" "$drive" "$gold" "$twin" "${flags:--}" "$env" "$(echo $args)"
  done >> "$OUT/cases.tsv"
}
case $SET in
  full) main=$(cases | select_cases) det=$(det_cases | select_cases) ;;
  test) main=$(test_cases | select_cases) det= ;;
  ec) main=$(ec_cases | select_cases) det= ;;
esac
[[ -n $main$det ]] || { echo "$LABEL: FAIL: HELD_EQUIV_ONLY='$ONLY' selects no case"; exit 1; }
: > "$OUT/cases.tsv"
[[ -z $main ]] || manifest <<< "$main"
[[ -z $det ]] || manifest <<< "$det"

# One run: its outputs, its log, its exit status and (unless nolog) its renode.log copy; with jit,
# an empty BB_CACHE_DIR of its own (and no knob that turns the profile off).
run_one() { # <one case line>
  local name drive weight gold twin flags env args d
  IFS='|' read -r name drive weight gold twin flags env args <<< "$1"
  d=$OUT/$name
  local drive_flag
  case $drive in
    run-for) drive_flag="--renode-drive run-for" ;;
    auto | auto-held) drive_flag="--renode-drive auto" ;;
    held | refuse) drive_flag="--renode-drive held" ;;
    default | default-held) drive_flag= ;;
  esac
  local -a envs=()
  if [[ $flags == *jit* ]]; then
    mkdir -p "$d.cache"
    envs+=(-u BB_RENODE_JIT_PROFILE -u BB_RENODE_STOCK_RUNTIME "BB_CACHE_DIR=$d.cache")
  fi
  if [[ $env != - ]]; then
    local -a more
    read -ra more <<< "$env"
    envs+=("${more[@]}")
  fi
  [[ $flags == *nolog* ]] || envs+=("BB_RENODE_LOG_COPY=$d.logs")
  local t0 rc=0
  t0=$(date +%s)
  # shellcheck disable=SC2086
  env "${envs[@]}" "$BB" run $args $drive_flag --out "$d" > "$d.log" 2>&1 || rc=$?
  echo "$rc" > "$d.rc"
  echo "$LABEL: ran $name ($drive) in $(( $(date +%s) - t0 )) s: exit $rc"
}
export -f run_one
export OUT BB LABEL
run_all() { # <jobs> <case lines on stdin>: a run-for run counts three times its cells
  awk -F'|' -v OFS='|' '$2 == "run-for" || $2 == "auto" || $2 == "default" { $3 *= 3 } { print }' \
    | sort -t'|' -k3,3nr | tr '\n' '\0' | xargs -0 -r -n 1 -P "$1" bash -c 'run_one "$1"' _
}
t0=$(date +%s)
echo "$LABEL: $(grep -c . <<< "$main") runs, $JOBS at a time, the longest first"
[[ -z $main ]] || run_all "$JOBS" <<< "$main"
if [[ -n $det ]]; then
  echo "$LABEL: determinism: $(grep -c . <<< "$det") runs, $DET_JOBS at a time"
  run_all "$DET_JOBS" <<< "$det"
fi
echo "$LABEL: every run done in $(( $(date +%s) - t0 )) s"

status=0
"$PY" scripts/check_held_equiv.py "$ROOT" "$OUT" "$LABEL" | tee "$OUT/check.txt" || status=1
if [[ -n $ONLY ]]; then
  if [[ $status == 0 ]]; then echo "$LABEL: PASS (partial: HELD_EQUIV_ONLY='$ONLY')"
  else echo "$LABEL: FAIL (partial: HELD_EQUIV_ONLY='$ONLY')"; fi
fi
exit $status
