#!/usr/bin/env bash
# Phase A run driver (research report section 8, Phase A items 1-3): run every board of the matrix at
# bb's defaults and as its one-cell reference, N rounds interleaved, and keep per run bb's stdout, its
# stderr (BB_PROFILE's counters, when the caller exports BB_PROFILE=1), /usr/bin/time -v and the
# committed-hash check that proves this host reproduces the goldens.
#
#   run_matrix.sh [options] <repo_root> <bb_binary> <out_dir> [N] [case[:mode] ...]
#
#   repo_root   a checkout of breadboard.dev; READ ONLY (project copies go to <out_dir>/projects;
#               the only write this script can make there is `make -C <repo_root> firmware`, and
#               only when a gate ELF is missing and neither --fw-from nor --fw-export is given)
#   bb_binary   the bb used for everything (bb open, bb flash, bb run)
#   out_dir     results: <out_dir>/<case>/<mode>/r<k>/ per run, host.txt, runs.tsv
#   N           rounds (default 1); round k runs every selected case and mode once, in table order
#   case        a case name below (both modes) or <case>:defaults / <case>:reference; default: all
#
# Options (anywhere on the command line):
#   --force        rerun cases/modes that already have results in <out_dir> (their directories
#                  are deleted first); without it the script refuses before running anything
#   --fw-from DIR  take the gate ELFs from DIR (a tree with the repository's layout) instead of
#                  <repo_root>; the committed prebuilt dial-me-spinner ELFs always come from
#                  <repo_root>
#   --fw-export    build the gate ELFs in <out_dir>/fw-tree from `git -C <repo_root> archive HEAD`
#                  of the firmware directories (the five sub-makes of the Makefile's `firmware`
#                  target), so nothing is written into <repo_root>
#   --list         print the case table (names, both commands, hash files) and exit
#   --dry-run      prepare nothing and run nothing; print the run list with the exact commands
#
# Environment: every bb run gets `env -u BB_RENODE_POOL` (every Renode fresh, like the cost table's
# fresh rows, Makefile measured-cost-table); everything else (BB_PROFILE, ...) passes through and
# host.txt records every BB_* variable. Each bb run's cwd is <out_dir>/<case>/<mode>/ (never the
# repository); bb's outputs carry no paths, so the hashes do not depend on it.
#
# Per run, in <out_dir>/<case>/<mode>/r<k>/: bb's outputs (events.jsonl, nets.csv, nets.vcd, run.json
# and deck.cir for projects), cmd.txt (the exact command, shell-quoted), stdout.txt, stderr.txt,
# time.txt (/usr/bin/time -v, or the same fields from an os.wait4 fallback when /usr/bin/time is
# missing), non-grant-records, hashcheck.txt. One line per run in <out_dir>/runs.tsv.
set -uo pipefail

usage() { sed -n '2,/^set -uo/p' "$0" | sed '$d; s/^# \{0,1\}//'; }

ORIG_ARGS=("$@")
FORCE=0 FW_FROM= FW_EXPORT=0 LIST=0 DRY=0
pos=()
while [[ $# -gt 0 ]]; do
  case $1 in
    --force) FORCE=1 ;;
    --fw-from) FW_FROM=$2; shift ;;
    --fw-export) FW_EXPORT=1 ;;
    --list) LIST=1 ;;
    --dry-run) DRY=1 ;;
    -h | --help) usage; exit 0 ;;
    --*) echo "run_matrix: unknown option $1" >&2; exit 2 ;;
    *) pos+=("$1") ;;
  esac
  shift
done

# --- the case table -------------------------------------------------------------------------------
# Every row reproduces a gate's arguments exactly; the source of each is cited. Paths: $R is the
# repository, $FW the gate firmware tree, $P the project copies (<out_dir>/projects).
# Row fields: name | defaults args | reference extra args | hash file (relative to $R, or -) |
#             defaults hash mode | reference hash mode | project to prepare (or -)
# Hash modes: all = every line of the hash file; nongrant = every line but events.jsonl (the
# non-grant records instead, as the gates compare a default run with its one-cell reference);
# - = no committed hashes.
CASES=(spike feedback feedback_poll adc nrf-feedback nrf-saadc nrf-idd-fast nrf-idd-pi e1-ok-cold
       e2-s50 e3-typ e3-step)

case_def() { # <case>: sets ARGS, REF, HASH, HM_D, HM_R, PREP, SRC
  local NRF=$FW/engines/cpu-renode/tests/firmware/nrf52840/build
  local DMSFW=$R/examples/dial-me-spinner/firmware/prebuilt E3=$R/examples/dial-me-spinner/e3
  local E3PINS="--probe net:VSYS --probe net:HOME_N --probe net:U10.P0.26 --probe net:U10.P0.05 \
--probe net:U10.P0.07 --probe net:U10.P0.11 --probe net:U10.P1.15 --probe net:M1.HOME_N"
  local E3STEPPINS="--probe net:VSYS --probe net:HOME_N --probe net:MOT_NSLEEP --probe net:U10.P0.26 \
--probe net:U10.P0.05 --probe net:U10.P0.07 --probe net:U10.P0.11 --probe net:U10.P1.15 --probe net:M1.HOME_N"
  local FBBOARD="--netlist $R/examples/feedback/board.cir --target U1 --for 500ms --probe net:SENSE \
--probe net:LED_B --probe net:U1.PA5 --probe net:U1.PB0 --probe net:U1.PA6"
  PREP=- HM_D=nongrant HM_R=all
  case $1 in
    spike) # Makefile:28-32 SPIKE_ARGS; reference: the partition gate's one cell (Makefile:190-196,
           # cost-table Makefile:378: --max-quantum 10us); hashes Makefile:34 and :37
      ARGS="--netlist $R/examples/spike/board.cir --firmware $FW/examples/spike/firmware/build/blinky.elf \
--target U1 --for 500ms --probe net:LED_A --probe net:PA5"
      REF="--max-quantum 10us"
      HASH=tests/golden/spike/outputs.sha256 HM_D=all
      HASH_R=tests/golden/spike/partition.sha256
      SRC="Makefile:28-37 (SPIKE_ARGS, SPIKE_HASHES); ref Makefile:190-196,378 (PARTITION_HASHES at 10us)" ;;
    feedback) # Makefile:43-55 FEEDBACK_ARGS; ref Makefile:289-291 feedback-ref (--lookahead off)
      ARGS="--firmware $FW/examples/feedback/firmware/build/feedback.elf $FBBOARD"
      REF="--lookahead off"
      HASH=tests/golden/feedback/outputs.sha256
      SRC="Makefile:43-55 (FEEDBACK_ARGS); ref Makefile:289-291 (feedback-ref); hashes Makefile:55" ;;
    feedback_poll) # Makefile:52-53 FEEDBACK_POLL_ARGS; ref and hashes: lookahead-equiv Makefile:335-345
                   # (scripts/lookahead_equiv.sh:38-43,77-81: its `off` run gives FEEDBACK_HASHES, all)
      ARGS="--firmware $FW/examples/feedback/firmware/build/feedback_poll.elf $FBBOARD"
      REF="--lookahead off"
      HASH=tests/golden/feedback/outputs.sha256
      SRC="Makefile:52-53 (FEEDBACK_POLL_ARGS); ref Makefile:335-345 + scripts/lookahead_equiv.sh:38-43,77-81" ;;
    adc) # Makefile:64-74 ADC_ARGS; ref Makefile:627-629 adc-ref (--lookahead off --adc-push every)
      ARGS="--netlist $R/examples/adc/board.cir --firmware $FW/examples/adc/firmware/build/adc_board.elf \
--target U1 --for 300ms --probe net:ADC_IN --probe net:U1.PA4 --probe net:U1.PA5 --probe net:U1.PA6 \
--probe net:U1.PA7 --probe net:LED"
      REF="--lookahead off --adc-push every"
      HASH=tests/golden/adc/outputs.sha256
      SRC="Makefile:64-74 (ADC_ARGS, ADC_HASHES); ref Makefile:627-629 (adc-ref)" ;;
    nrf-feedback) # Makefile:542-550 NRF_FEEDBACK_ARGS; ref Makefile:585-587 nrf-feedback-ref
      ARGS="--firmware $NRF/nrf_feedback.elf --netlist $R/examples/nrf-feedback/board.cir --target U1 \
--for 500ms --probe net:SENSE --probe net:LED_B --probe net:U1.P0.13 --probe net:U1.P0.11 --probe net:U1.P0.15"
      REF="--lookahead off"
      HASH=tests/golden/nrf-feedback/outputs.sha256
      SRC="Makefile:542-550 (NRF_FEEDBACK_ARGS, NRF_FEEDBACK_HASHES); ref Makefile:585-587" ;;
    nrf-saadc) # Makefile:709-713 NRF_SAADC_ARGS (= scripts/nrf_saadc_board.sh:42,47 b-10ms);
               # ref scripts/nrf_saadc_board.sh:44 (--lookahead off --adc-push every), Makefile:503
      ARGS="--netlist $R/examples/nrf-saadc/board.cir --target U1 --firmware $NRF/nrf_saadc_burst.elf \
--for 30ms --probe net:AIN --probe net:MARK"
      REF="--lookahead off --adc-push every"
      HASH=tests/golden/nrf-saadc/outputs.sha256
      SRC="Makefile:709-713 (NRF_SAADC_ARGS); ref scripts/nrf_saadc_board.sh:42-47, Makefile:503" ;;
    nrf-idd-fast) # scripts/pi_idd.sh:70 args_of control (bench/fast.toml, 50 ms); no committed
                  # reference or hashes at fast: the reference uses pi_idd.sh's one-cell rule (:203-206)
      ARGS="--project $P/nrf-idd-duty --bench $P/nrf-idd-duty/bench/fast.toml --for 50ms"
      REF="--max-quantum 10us --lookahead off"
      HASH=- HM_D=- HM_R=-
      PREP=nrf-idd-duty
      SRC="scripts/pi_idd.sh:47-58 (prepare), :70 (control = fast bench); ref rule :203-206; no hashes" ;;
    nrf-idd-pi) # scripts/pi_idd.sh:68 args_of duty = Makefile:959 PI_IDD_DUTY_ARGS; ref :203-206
                # (--max-quantum 10us --lookahead off, Makefile:513); hashes tests/golden/pi-idd/duty
      ARGS="--project $P/nrf-idd-duty --bench $P/nrf-idd-duty/bench/pi.toml --for 50ms"
      REF="--max-quantum 10us --lookahead off"
      HASH=tests/golden/pi-idd/duty/outputs.sha256
      PREP=nrf-idd-duty
      SRC="scripts/pi_idd.sh:47-58 (prepare), :68 (duty), :203-206 (ref); Makefile:958-959,513" ;;
    e1-ok-cold) # scripts/dms_rail.sh:55-68 (prepare proj-ok), :71-74 (args_of ok-cold) = Makefile:1217
                # DMS_RAIL_ARGS; acyclic one-cell reference --max-quantum 10us (dms_rail.sh:9-10,
                # Makefile:486)
      ARGS="--project $P/e1-proj-ok --bench $P/e1-proj-ok/bench/cold.toml --for 120ms"
      REF="--max-quantum 10us"
      HASH=tests/golden/dms-rail/ok-cold/outputs.sha256
      PREP=e1-proj-ok
      SRC="scripts/dms_rail.sh:55-74 (prepare, args_of); Makefile:1217 (DMS_RAIL_ARGS), :486 (ref)" ;;
    e2-s50) # scripts/dms_vsense.sh:78-89 (args_of s50), :91-128 (prepare proj-50ms) = Makefile:1364-1365
            # DMS_VSENSE_ARGS; ref :267 (--lookahead off --adc-push every), Makefile:505
      ARGS="--project $P/e2-proj-50ms --bench $P/e2-proj-50ms/bench/vsense.toml --for 650ms \
--probe net:VSYS_SENSE --sample-rate 10kHz"
      REF="--lookahead off --adc-push every"
      HASH=tests/golden/dms-vsense/s50/outputs.sha256
      PREP=e2-proj-50ms
      SRC="scripts/dms_vsense.sh:78-128,267; Makefile:1364-1365 (DMS_VSENSE_ARGS), :505 (ref)" ;;
    e3-typ) # Makefile:1416-1420 DMS_HOME_PINS, DMS_HOME_TYP_ARGS = scripts/dms_home.sh:116; ref
            # --lookahead off (dms_home.sh:28, :385, :394)
      ARGS="--netlist $E3/board.cir --firmware $DMSFW/homing.elf --target U10 --for 2700ms $E3PINS \
--sample-rate 10kHz"
      REF="--lookahead off"
      HASH=tests/golden/dms-home/typ/outputs.sha256
      SRC="Makefile:1416-1420 (DMS_HOME_TYP_ARGS); scripts/dms_home.sh:116 (typ), :385/:394 (ref)" ;;
    e3-step) # Makefile:1413-1424 DMS_HOME_STEP_PINS, DMS_HOME_STEP_ARGS = scripts/dms_home.sh:113-115;
             # ref --lookahead off
      ARGS="--netlist $E3/board-step.cir --firmware $DMSFW/homing_step.elf --target U10 --for 45ms \
$E3STEPPINS --probe net:MOT_A_OUT1 --probe net:COILA_L --probe net:MOT_B_OUT1 --probe net:COILB_L \
--probe net:NB_VBAT --probe net:NB_VSYS --sample-rate 1MHz"
      REF="--lookahead off"
      HASH=tests/golden/dms-home/step/outputs.sha256
      SRC="Makefile:1413-1424 (DMS_HOME_STEP_ARGS); scripts/dms_home.sh:113-115 (step), :385/:394 (ref)" ;;
    *) return 1 ;;
  esac
  [[ $1 == spike ]] || HASH_R=$HASH
  return 0
}

# The gate ELFs (relative to the firmware tree) each case needs.
elfs_of() {
  local N=engines/cpu-renode/tests/firmware/nrf52840/build
  case $1 in
    spike) echo examples/spike/firmware/build/blinky.elf ;;
    feedback) echo examples/feedback/firmware/build/feedback.elf ;;
    feedback_poll) echo examples/feedback/firmware/build/feedback_poll.elf ;;
    adc) echo examples/adc/firmware/build/adc_board.elf ;;
    nrf-feedback) echo $N/nrf_feedback.elf ;;
    nrf-saadc) echo $N/nrf_saadc_burst.elf ;;
    nrf-idd-fast | nrf-idd-pi) echo $N/nrf_duty.elf ;;
  esac
}
FW_DIRS=(examples/spike/firmware examples/feedback/firmware engines/cpu-renode/tests/firmware
         examples/adc/firmware engines/cpu-renode/tests/firmware/nrf52840)   # Makefile:116-121

# --- arguments ------------------------------------------------------------------------------------
if [[ $LIST == 1 ]]; then
  # --list only prints: it never selects, builds or runs anything, whatever else is given.
  R='<repo_root>' FW='<fw_tree>' P='<out_dir>/projects'
  if [[ ${#pos[@]} -ge 3 ]]; then
    R=$(realpath "${pos[0]}") P=$(realpath -m "${pos[2]}")/projects FW=$R
    [[ -n $FW_FROM ]] && FW=$(realpath "$FW_FROM")
    [[ $FW_EXPORT == 1 ]] && FW=$(realpath -m "${pos[2]}")/fw-tree
  fi
  for c in "${CASES[@]}"; do
    case_def "$c"
    printf '%s\n  defaults:  bb run %s\n  reference: bb run %s %s\n  hashes: %s (%s) / %s (%s)\n  source: %s\n' \
      "$c" "$ARGS" "$ARGS" "$REF" "$HASH" "$HM_D" "$HASH_R" "$HM_R" "$SRC"
  done
  exit 0
fi
[[ ${#pos[@]} -ge 3 ]] || { usage >&2; exit 2; }
R=$(realpath "${pos[0]}") BB=$(realpath "${pos[1]}") OUT=$(realpath -m "${pos[2]}")
NROUNDS=1
sel=("${pos[@]:3}")
if [[ ${#sel[@]} -gt 0 && ${sel[0]} =~ ^[0-9]+$ ]]; then NROUNDS=${sel[0]}; sel=("${sel[@]:1}"); fi
[[ -d $R/.git || -f $R/.git ]] || { echo "run_matrix: $R is not a git checkout" >&2; exit 2; }
[[ -x $BB ]] || { echo "run_matrix: $BB is not executable" >&2; exit 2; }
(( NROUNDS >= 1 )) || { echo "run_matrix: N must be >= 1" >&2; exit 2; }
case $OUT/ in "$R"/*) echo "run_matrix: <out_dir> must not be inside <repo_root>" >&2; exit 2 ;; esac
P=$OUT/projects
FW=$R
[[ -n $FW_FROM ]] && FW=$(realpath "$FW_FROM")
[[ $FW_EXPORT == 1 ]] && FW=$OUT/fw-tree

# Selected (case, mode) pairs, in table order whatever the command line's order.
declare -A want=()
if [[ ${#sel[@]} -eq 0 ]]; then for c in "${CASES[@]}"; do want[$c:defaults]=1 want[$c:reference]=1; done; fi
for s in "${sel[@]}"; do
  c=${s%%:*} m=${s#*:}
  [[ $s == *:* ]] || m=both
  case_def "$c" || { echo "run_matrix: unknown case $c (run_matrix.sh --list)" >&2; exit 2; }
  case $m in
    both) want[$c:defaults]=1 want[$c:reference]=1 ;;
    defaults | reference) want[$c:$m]=1 ;;
    *) echo "run_matrix: unknown mode $m in $s (defaults or reference)" >&2; exit 2 ;;
  esac
done
PAIRS=()
for c in "${CASES[@]}"; do for m in defaults reference; do [[ -n ${want[$c:$m]:-} ]] && PAIRS+=("$c:$m"); done; done

# Refuse before doing anything if a selected case/mode already has results.
if [[ $DRY == 0 ]]; then
  have=()
  for pm in "${PAIRS[@]}"; do
    d=$OUT/${pm%%:*}/${pm#*:}
    [[ -d $d ]] && [[ -n $(ls -A "$d" 2>/dev/null) ]] && have+=("$pm")
  done
  if [[ ${#have[@]} -gt 0 ]]; then
    if [[ $FORCE == 0 ]]; then
      echo "run_matrix: $OUT already has results for: ${have[*]} (--force to rerun them)" >&2; exit 3
    fi
    for pm in "${have[@]}"; do rm -rf "${OUT:?}/${pm%%:*}/${pm#*:}"; done
  fi
fi

# --- firmware -------------------------------------------------------------------------------------
need_elfs() { local pm; for pm in "${PAIRS[@]}"; do elfs_of "${pm%%:*}"; done | sort -u; }
missing_elfs() { local e; for e in $(need_elfs); do [[ -f $FW/$e ]] || echo "$e"; done; }
if [[ $DRY == 0 ]]; then
  mkdir -p "$OUT"
  if [[ $FW_EXPORT == 1 ]]; then
    if [[ -n $(missing_elfs) ]]; then
      echo "run_matrix: building the gate firmware in $FW (git archive HEAD of $R)"
      rm -rf "$FW" && mkdir -p "$FW"
      git -C "$R" archive HEAD "${FW_DIRS[@]}" | tar -x -C "$FW" || { echo "run_matrix: git archive failed" >&2; exit 4; }
      for d in "${FW_DIRS[@]}"; do
        make -C "$FW/$d" > "$OUT/fw-build.log" 2>&1 || { echo "run_matrix: firmware build failed ($OUT/fw-build.log)" >&2; exit 4; }
      done
    fi
  elif [[ -n $(missing_elfs) ]]; then
    if [[ $FW == "$R" ]]; then
      echo "run_matrix: gate firmware missing ($(missing_elfs | tr '\n' ' ')): make -C $R firmware"
      make -C "$R" firmware > "$OUT/fw-build.log" 2>&1 || { echo "run_matrix: make firmware failed ($OUT/fw-build.log)" >&2; exit 4; }
    fi
  fi
  m=$(missing_elfs)
  [[ -z $m ]] || { echo "run_matrix: missing gate firmware in $FW: $m" >&2; exit 4; }
fi

# --- timing ---------------------------------------------------------------------------------------
# /usr/bin/time -v when installed; otherwise the same fields from os.wait4 (wall from a monotonic
# clock; ru_maxrss of wait4 is the larger of the child's peak and its reaped descendants' peaks, as
# GNU time reports it).
TIMEV_PY='
import os, sys, time, shlex
out = sys.argv[1]; cmd = sys.argv[2:]
t0 = time.monotonic()
pid = os.fork()
if pid == 0:
    try:
        os.execvp(cmd[0], cmd)
    finally:
        os._exit(127)
_, status, ru = os.wait4(pid, 0)
wall = time.monotonic() - t0
code = os.waitstatus_to_exitcode(status)
m, s = divmod(wall, 60)
with open(out, "w") as f:
    f.write("\tCommand being timed: \"%s\"\n" % " ".join(shlex.quote(c) for c in cmd))
    f.write("\tUser time (seconds): %.2f\n" % ru.ru_utime)
    f.write("\tSystem time (seconds): %.2f\n" % ru.ru_stime)
    f.write("\tElapsed (wall clock) time (h:mm:ss or m:ss): %d:%05.2f\n" % (m, s))
    f.write("\tElapsed (wall clock) seconds: %.3f\n" % wall)
    f.write("\tMaximum resident set size (kbytes): %d\n" % ru.ru_maxrss)
    f.write("\tExit status: %d\n" % (code if code >= 0 else 128 - code))
    f.write("\t(timing: os.wait4 fallback, /usr/bin/time not installed)\n")
sys.exit(code if code >= 0 else 128 - code)
'
if [[ -x /usr/bin/time ]]; then TIMER="/usr/bin/time -v"; else TIMER="python3 os.wait4 fallback"; fi
timed() { # <time.txt> <cmd...>
  local t=$1; shift
  if [[ -x /usr/bin/time ]]; then /usr/bin/time -v -o "$t" "$@"; else python3 -c "$TIMEV_PY" "$t" "$@"; fi
}

# --- projects -------------------------------------------------------------------------------------
prepare() { # <name>: one project copy, exactly as its gate script makes it
  local d=$P/$1 src
  rm -rf "$d"
  case $1 in
    e1-proj-ok | e2-proj-50ms) # scripts/dms_rail.sh:55-68, scripts/dms_vsense.sh:91-101,124-127
      local elf=led_rail.elf
      [[ $1 == e2-proj-50ms ]] && elf=vsense_50ms.elf
      src=$R/examples/dial-me-spinner
      mkdir -p "$d/kicad/main" "$d/firmware/prebuilt"
      cp "$src/bb.toml" "$src/board.bbm" "$src/bb.lock" "$d/"
      cp "$src/kicad/main/dial-me-spinner-main.net" "$d/kicad/main/"
      cp -r "$src/bench" "$d/bench"
      cp "$src/firmware/prebuilt/$elf" "$d/firmware/prebuilt/"
      "$BB" open --check "$d" > "$d.prepare.log" 2>&1 \
        && "$BB" flash --project "$d" --target U10 "$d/firmware/prebuilt/$elf" >> "$d.prepare.log" 2>&1 ;;
    nrf-idd-duty) # scripts/pi_idd.sh:47-58 (fw = duty)
      src=$R/examples/nrf-idd
      mkdir -p "$d"
      cp -r "$src/." "$d/"
      rm -rf "$d/.bb"
      cp "$FW/engines/cpu-renode/tests/firmware/nrf52840/build/nrf_duty.elf" "$d/"
      "$BB" open --check "$d" > "$d.prepare.log" 2>&1 \
        && "$BB" flash --project "$d" --target U1 "$d/nrf_duty.elf" >> "$d.prepare.log" 2>&1 ;;
  esac || { echo "run_matrix: preparing $d failed:"; tail -5 "$d.prepare.log"; exit 5; }
}

# --- host record ----------------------------------------------------------------------------------
host_header() {
  {
    echo "=== run_matrix invocation $(date -u +%Y-%m-%dT%H:%M:%SZ)"
    echo "argv: $0 ${ORIG_ARGS[*]}"
    echo "uname -a: $(uname -a)"
    echo "nproc: $(nproc)"
    echo "cpu: $(grep -m1 'model name' /proc/cpuinfo | sed 's/.*: //')"
    echo "mem: $(grep -m1 MemTotal /proc/meminfo | sed 's/  */ /g')"
    echo "repo: $R"
    echo "git rev: $(git -C "$R" rev-parse HEAD) ($(git --no-optional-locks -C "$R" status --porcelain | wc -l) changed or untracked paths)"
    echo "bb: $BB sha256 $(sha256sum "$BB" | cut -d' ' -f1)"
    echo "renode: $(readlink -f "$(command -v renode 2>/dev/null || echo none)")"
    echo "ngspice lib: $(ls -l /usr/lib/x86_64-linux-gnu/libngspice.so.0 2>/dev/null | sed 's/.* -> //')"
    echo "firmware tree: $FW"
    local e; for e in $(need_elfs); do echo "  $(sha256sum "$FW/$e" | cut -d' ' -f1)  $e"; done
    echo "timer: $TIMER"
    echo "rounds: $NROUNDS; runs: ${PAIRS[*]}"
    echo "BB_* environment (BB_RENODE_POOL is unset for every bb run):"
    env | grep '^BB_' | sort | sed 's/^/  /' || true
    echo "load before each run (1, 5, 15 min; /proc/loadavg):"
  } >> "$OUT/host.txt"
}

# --- run ------------------------------------------------------------------------------------------
check_hashes() { # <dir> <hash file rel> <mode> -> PASS / FAIL / none
  local d=$1 hf=$2 hm=$3 lines
  [[ $hf == - || $hm == - ]] && { echo none; return; }
  if [[ $hm == nongrant ]]; then lines=$(grep -v ' events.jsonl$' "$R/$hf")
  else lines=$(cat "$R/$hf"); fi
  if (cd "$d" && sha256sum -c <<< "$lines") > "$d/hashcheck.txt" 2>&1; then echo PASS
  else echo FAIL; fi
}

field() { sed -n "$1" "$2" | head -1; }

total=$(( NROUNDS * ${#PAIRS[@]} ))
if [[ $DRY == 1 ]]; then
  i=0
  for k in $(seq 1 "$NROUNDS"); do
    for pm in "${PAIRS[@]}"; do
      i=$((i + 1)); c=${pm%%:*} mo=${pm#*:}
      case_def "$c"; extra=; [[ $mo == reference ]] && extra=" $REF"
      echo "[$i/$total] r$k $c $mo: bb run $ARGS$extra --out $OUT/$c/$mo/r$k"
    done
  done
  exit 0
fi

declare -A prepared=()
for pm in "${PAIRS[@]}"; do
  case_def "${pm%%:*}"
  if [[ $PREP != - && -z ${prepared[$PREP]:-} ]]; then prepare "$PREP"; prepared[$PREP]=1; fi
done
host_header
TSV=$OUT/runs.tsv
[[ -f $TSV ]] || printf 'round\tcase\tmode\trc\twall_s\tuser_s\tsys_s\tmax_rss_kb\tgrants\tbb_startup_s\tbb_sim_s\tbb_total_s\tbb_peak_rss_kb\thash\tload1\tdir\n' > "$TSV"

i=0 nfail=0 nhashfail=0
for k in $(seq 1 "$NROUNDS"); do
  for pm in "${PAIRS[@]}"; do
    i=$((i + 1)); c=${pm%%:*} mo=${pm#*:}
    case_def "$c"
    extra=() hf=$HASH hm=$HM_D
    if [[ $mo == reference ]]; then read -ra extra <<< "$REF"; hf=$HASH_R hm=$HM_R; fi
    read -ra args <<< "$ARGS"
    d=$OUT/$c/$mo/r$k
    mkdir -p "$d"
    cmd=(env -u BB_RENODE_POOL "$BB" run "${args[@]}" "${extra[@]}" --out "$d")
    printf '%q ' "${cmd[@]}" | sed 's/ $/\n/' > "$d/cmd.txt"
    load=$(cut -d' ' -f1-3 /proc/loadavg)
    echo "r$k $c $mo: $load" >> "$OUT/host.txt"
    (cd "$OUT/$c/$mo" && timed "$d/time.txt" "${cmd[@]}" > "$d/stdout.txt" 2> "$d/stderr.txt")
    rc=$?
    wall=$(field 's/.*Elapsed (wall clock) seconds: //p' "$d/time.txt")
    if [[ -z $wall ]]; then # GNU time: h:mm:ss or m:ss
      wall=$(field 's/.*Elapsed (wall clock) time (h:mm:ss or m:ss): //p' "$d/time.txt" \
        | awk -F: '{ s = 0; for (j = 1; j <= NF; j++) s = s * 60 + $j; printf "%.2f", s }')
    fi
    usr=$(field 's/.*User time (seconds): //p' "$d/time.txt")
    sys=$(field 's/.*System time (seconds): //p' "$d/time.txt")
    rss=$(field 's/.*Maximum resident set size (kbytes): //p' "$d/time.txt")
    grants=$(field 's/^bb run: simulated .* in \([0-9]*\) grants.*/\1/p' "$d/stdout.txt")
    startup=$(field 's/.*(\([0-9.]*\) s engine startup.*/\1/p' "$d/stdout.txt")
    sim=$(field 's/.*, \([0-9.]*\) s simulation).*/\1/p' "$d/stdout.txt")
    btot=$(field 's/.*wall time \([0-9.]*\) s total.*/\1/p' "$d/stdout.txt")
    bpeak=$(field 's/^bb run: peak RSS \([0-9]*\) kB.*/\1/p' "$d/stdout.txt")
    if [[ $rc == 0 && -f $d/events.jsonl ]]; then
      grep -v '"type":"grant"' "$d/events.jsonl" > "$d/non-grant-records"
      h=$(check_hashes "$d" "$hf" "$hm")
    else
      h=RUNFAIL; nfail=$((nfail + 1))
    fi
    [[ $h == FAIL ]] && nhashfail=$((nhashfail + 1))
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$k" "$c" "$mo" "$rc" \
      "${wall:-}" "${usr:-}" "${sys:-}" "${rss:-}" "${grants:-}" "${startup:-}" "${sim:-}" "${btot:-}" \
      "${bpeak:-}" "$h" "${load%% *}" "${d#"$OUT"/}" >> "$TSV"
    echo "run_matrix: [$i/$total] r$k $c $mo: rc $rc, wall ${wall:-?} s, max RSS ${rss:-?} kB," \
         "${grants:-?} grants, sim ${sim:-?} s, hashes $h ($hm${hf:+ $hf}), load ${load%% *}"
    [[ $rc == 0 ]] || tail -5 "$d/stdout.txt" "$d/stderr.txt" | sed 's/^/run_matrix:   /'
  done
done
echo "run_matrix: $total runs, $nfail failed, $nhashfail hash mismatches; $TSV"
[[ $nfail == 0 && $nhashfail == 0 ]]
