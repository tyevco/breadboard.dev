#!/usr/bin/env bash
# Phase A item 3: the forced-point share, measured by sweeping ngspice's TMAX over k lattice cells
# (BB_NGSPICE_TMAX_CELLS, a measurement-only knob of profile.patch) and judging each run with the
# board's own gate check. k = 1 runs with the knob UNSET (bb as committed).
#
#   tmax_sweep.sh <wt> <bb> <out> [k ...]          (default k: 1 5 10 100)
#
# Writes <out>/k<k>/<case>/ (bb's outputs) with <case>.log (bb's stdout and stderr, BB_PROFILE=1)
# and <out>/k<k>/<case>.check.txt (the gate check's output and its exit status). Project copies are
# made by the gate scripts' own `prepare` modes, under <out>/work. Nothing is written into <wt>
# except what those prepare modes write (nothing: they copy into their WORK).
set -uo pipefail
WT=$(realpath "$1"); BB=$(realpath "$2"); OUT=$3; shift 3
KS=("$@"); [[ ${#KS[@]} -eq 0 ]] && KS=(1 5 10 100)
mkdir -p "$OUT"; OUT=$(realpath "$OUT")
PROJ=$WT/examples/dial-me-spinner
E3=$PROJ/e3
FW=$WT/engines/cpu-renode/tests/firmware/nrf52840/build
RAIL=$OUT/work/rail
VS=$OUT/work/vsense
PY=python3

if [[ ! -d $RAIL/proj-ok || ! -d $VS/proj-50ms-none ]]; then
  DMS_RAIL_WORK=$RAIL bash "$WT/scripts/dms_rail.sh" prepare "$BB" > "$OUT/prepare-rail.log" 2>&1 || { echo "prepare rail failed"; exit 5; }
  DMS_VSENSE_WORK=$VS bash "$WT/scripts/dms_vsense.sh" prepare "$BB" > "$OUT/prepare-vsense.log" 2>&1 || { echo "prepare vsense failed"; exit 5; }
fi

args_of() { # <case>
  case $1 in
    spike) echo "--netlist $WT/examples/spike/board.cir --firmware $WT/examples/spike/firmware/build/blinky.elf --target U1 --for 500ms --probe net:LED_A --probe net:PA5" ;;
    adc) echo "--netlist $WT/examples/adc/board.cir --firmware $WT/examples/adc/firmware/build/adc_board.elf --target U1 --for 300ms --probe net:ADC_IN --probe net:U1.PA4 --probe net:U1.PA5 --probe net:U1.PA6 --probe net:U1.PA7 --probe net:LED" ;;
    nrf-saadc) echo "--netlist $WT/examples/nrf-saadc/board.cir --target U1 --firmware $FW/nrf_saadc_burst.elf --for 30ms --probe net:AIN --probe net:MARK" ;;
    e1-*) local fw=${1#e1-}; fw=${fw%%-*}; local bench=${1##*-}
          echo "--project $RAIL/proj-$fw --bench $RAIL/proj-$fw/bench/$bench.toml --for 120ms" ;;
    e2/s50) echo "--project $VS/proj-50ms --bench $VS/proj-50ms/bench/vsense.toml --for 650ms --probe net:VSYS_SENSE --sample-rate 10kHz" ;;
    e2/s50-none) echo "--project $VS/proj-50ms-none --bench $VS/proj-50ms-none/bench/vsense.toml --for 650ms --probe net:VSYS_SENSE --sample-rate 10kHz" ;;
    e3-step) echo "--netlist $E3/board-step.cir --firmware $PROJ/firmware/prebuilt/homing_step.elf --target U10 --for 45ms --probe net:VSYS --probe net:HOME_N --probe net:MOT_NSLEEP --probe net:U10.P0.26 --probe net:U10.P0.05 --probe net:U10.P0.07 --probe net:U10.P0.11 --probe net:U10.P1.15 --probe net:M1.HOME_N --probe net:MOT_A_OUT1 --probe net:COILA_L --probe net:MOT_B_OUT1 --probe net:COILB_L --probe net:NB_VBAT --probe net:NB_VSYS --sample-rate 1MHz" ;;
    e3-typ) echo "--netlist $E3/board.cir --firmware $PROJ/firmware/prebuilt/homing.elf --target U10 --for 2700ms --probe net:VSYS --probe net:HOME_N --probe net:U10.P0.26 --probe net:U10.P0.05 --probe net:U10.P0.07 --probe net:U10.P0.11 --probe net:U10.P1.15 --probe net:M1.HOME_N --sample-rate 10kHz" ;;
  esac
}

check_of() { # <case> <dir> <kdir>
  local c=$1 d=$2 kd=$3
  case $c in
    spike) (cd "$d" && sha256sum -c "$WT/tests/golden/spike/outputs.sha256"); local a=$?
           $PY "$WT/scripts/check_spike.py" "$d"; local b=$?
           $PY "$WT/scripts/golden.py" check "$d/nets.csv" "$WT/tests/golden/spike/led_a.csv"; local g=$?
           echo "spike: hashes rc $a, check_spike rc $b, golden led_a rc $g"; return $(( b || g )) ;;
    adc) $PY "$WT/scripts/check_adc.py" "$d" --require-no-stops ;;
    nrf-saadc) $PY "$WT/scripts/check_nrf_saadc.py" "$d" ;;
    e1-ok-*) $PY "$WT/scripts/check_dms_rail.py" "$d" --project "$RAIL/proj-ok" --json "$d/checks.json" ;;
    e1-wrong-*) $PY "$WT/scripts/check_dms_rail.py" "$d" --project "$RAIL/proj-wrong" --json "$d/checks.json" --expect-fail LSW-3 ;;
    e2/s50-none) return 0 ;;
    e2/s50) [[ -d $kd/e2/s50-none ]] || { echo "no s50-none yet"; return 1; }
            $PY "$WT/scripts/check_dms_vsense.py" "$kd/e2" --suite "$PROJ/suite/results.json" --json "$kd/e2/checks.json" --cases s50,s50-none ;;
    e3-step) $PY "$WT/scripts/check_dms_home.py" "$d" --step --board "$E3/board-step.cir" ;;
    e3-typ) $PY "$WT/scripts/check_dms_home.py" "$d" --corner typ ;;
  esac
}

CASES=(spike adc nrf-saadc e1-ok-cold e1-ok-nominal e1-wrong-cold e1-wrong-nominal e2/s50-none e2/s50 e3-step e3-typ)
[[ -n ${TMAX_CASES:-} ]] && read -ra CASES <<< "$TMAX_CASES"
: > "$OUT/sweep.tsv.tmp"
for k in "${KS[@]}"; do
  kd=$OUT/k$k
  for c in "${CASES[@]}"; do
    d=$kd/$c
    rm -rf "$d"; mkdir -p "$(dirname "$d")"
    # shellcheck disable=SC2046
    # env stops reading options at its first NAME=VALUE: every -u comes first.
    kv=(); [[ $k == 1 ]] || kv=(BB_NGSPICE_TMAX_CELLS=$k)
    t0=$(date +%s.%N)
    env -u BB_NGSPICE_TMAX_CELLS -u BB_NGSPICE_RELEASE_CELLS -u BB_RENODE_POOL BB_PROFILE=1 "${kv[@]}" "$BB" run $(args_of "$c") --out "$d" > "$d.log" 2>&1
    rc=$?
    t1=$(date +%s.%N)
    wall=$(awk -v a="$t0" -v b="$t1" 'BEGIN{printf "%.3f", b-a}')
    if [[ $rc == 0 ]]; then
      grep -v '"type":"grant"' "$d/events.jsonl" > "$d/non-grant-records"
      check_of "$c" "$d" "$kd" > "$d.check.txt" 2>&1; crc=$?
    else crc=NA; echo "bb run failed rc $rc" > "$d.check.txt"; fi
    pts=$(sed -n 's/^bb profile: ngspice\.ngspice\.points\.total //p' "$d.log")
    ngns=$(sed -n 's/^bb profile: engine\.ngspice\.total\.ns //p' "$d.log")
    runns=$(sed -n 's/^bb profile: kernel\.run\.ns //p' "$d.log")
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$k" "$c" "$rc" "$crc" "$wall" "${pts:-}" "${ngns:-}" "${runns:-}" | tee -a "$OUT/sweep.tsv.tmp"
  done
done
{ printf 'k\tcase\trc\tcheck_rc\twall_s\tng_points\tng_engine_ns\tkernel_run_ns\n'; cat "$OUT/sweep.tsv.tmp"; } > "$OUT/sweep.tsv"
rm -f "$OUT/sweep.tsv.tmp"
