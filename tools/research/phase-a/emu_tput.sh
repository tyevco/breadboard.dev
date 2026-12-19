#!/usr/bin/env bash
# Phase A item 4 (the part that needs no other emulator): Renode's own throughput on the spike board,
# with the WFI firmware (blinky.elf) and the busy-delay firmware (busyloop.elf), at --renode-quantum
# 10us (bb's lattice), 100us and 1ms, --max-quantum 10ms, interleaved, N rounds. Measurement only:
# a quantum other than 10us changes results. BB_PROFILE=counts gives RUN_FOR wall and simulated ns.
#   emu_tput.sh <wt> <bb> <out> [N]
set -u
WT=$(realpath "$1"); BB=$(realpath "$2"); OUT=$3; N=${4:-3}
mkdir -p "$OUT"; OUT=$(realpath "$OUT")
FWD=$WT/examples/spike/firmware/build
printf 'round\tfw\tquantum\trc\trun_for_n\trun_for_ns\tsim_ns\tsim_s_bb\n' > "$OUT/tput.tsv"
for r in $(seq 1 "$N"); do
  for fw in blinky busyloop; do
    for q in 10us 100us 1ms; do
      d=$OUT/$fw/$q/r$r; rm -rf "$d"; mkdir -p "$(dirname "$d")"
      env -u BB_RENODE_POOL -u BB_NGSPICE_TMAX_CELLS BB_PROFILE=counts "$BB" run --netlist "$WT/examples/spike/board.cir" \
        --firmware "$FWD/$fw.elf" --target U1 --for 500ms --probe net:LED_A --probe net:PA5 --sample-rate 1kHz \
        --renode-quantum "$q" --max-quantum 10ms --out "$d" > "$d.log" 2>&1; rc=$?
      g() { sed -n "s/^bb profile: renode\.U1\.$1 //p" "$d.log"; }
      s=0; for c in c1 c2_10 c11p; do v=$(g run_for.$c.sim_ns); s=$(( s + ${v:-0} )); done
      printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$r" "$fw" "$q" "$rc" "$(g ec.run_for.n)" "$(g ec.run_for.ns)" "$s" \
        "$(sed -n 's/.*, \([0-9.]*\) s simulation).*/\1/p' "$d.log")" | tee -a "$OUT/tput.tsv"
    done
  done
done
