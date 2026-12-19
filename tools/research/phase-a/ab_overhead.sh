#!/usr/bin/env bash
# The profiler's own cost: the same run with BB_PROFILE unset, =counts and =full, interleaved,
# N rounds; bb's own "s simulation" figure per run. Run from meas/ after run-a (uses its copies).
#   ab_overhead.sh <wt> <bb> <out> [N]
set -u
WT=$(realpath "$1"); BB=$(realpath "$2"); OUT=$3; N=${4:-3}
mkdir -p "$OUT"; OUT=$(realpath "$OUT")
P=$(realpath run-a/projects)
E3=$WT/examples/dial-me-spinner/e3
args_of() {
  case $1 in
    feedback_poll) echo "--firmware $WT/examples/feedback/firmware/build/feedback_poll.elf --netlist $WT/examples/feedback/board.cir --target U1 --for 500ms --probe net:SENSE --probe net:LED_B --probe net:U1.PA5 --probe net:U1.PB0 --probe net:U1.PA6" ;;
    e1-ok-cold) echo "--project $P/e1-proj-ok --bench $P/e1-proj-ok/bench/cold.toml --for 120ms" ;;
    e3-step) echo "--netlist $E3/board-step.cir --firmware $WT/examples/dial-me-spinner/firmware/prebuilt/homing_step.elf --target U10 --for 45ms --probe net:VSYS --probe net:HOME_N --probe net:MOT_NSLEEP --probe net:U10.P0.26 --probe net:U10.P0.05 --probe net:U10.P0.07 --probe net:U10.P0.11 --probe net:U10.P1.15 --probe net:M1.HOME_N --probe net:MOT_A_OUT1 --probe net:COILA_L --probe net:MOT_B_OUT1 --probe net:COILB_L --probe net:NB_VBAT --probe net:NB_VSYS --sample-rate 1MHz" ;;
  esac
}
printf 'round\tcase\tmode\trc\tsim_s\ttotal_s\tnongrant_sha\n' > "$OUT/ab.tsv"
for r in $(seq 1 "$N"); do
  for c in feedback_poll e1-ok-cold e3-step; do
    for m in off counts full; do
      d=$OUT/$c/$m/r$r; rm -rf "$d"; mkdir -p "$(dirname "$d")"
      # env stops reading options at its first NAME=VALUE: every -u comes first.
      pv=(); [[ $m == off ]] || pv=(BB_PROFILE=$m)
      # shellcheck disable=SC2046
      env -u BB_PROFILE -u BB_RENODE_POOL -u BB_NGSPICE_TMAX_CELLS "${pv[@]}" "$BB" run $(args_of $c) --out "$d" > "$d.log" 2>&1; rc=$?
      sim=$(sed -n 's/.*, \([0-9.]*\) s simulation).*/\1/p' "$d.log"); tot=$(sed -n 's/.*wall time \([0-9.]*\) s total.*/\1/p' "$d.log")
      sha=$(grep -v '"type":"grant"' "$d/events.jsonl" 2>/dev/null | sha256sum | cut -c1-12)
      printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$r" "$c" "$m" "$rc" "$sim" "$tot" "$sha" | tee -a "$OUT/ab.tsv"
    done
  done
done
