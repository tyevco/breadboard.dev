#!/usr/bin/env bash
# Round 2 lead: the spike's PA5 edges and the cell each is delivered in,
# with and without Renode's SynchronizedTimers emulation mode, on both
# drives (runfor, held) and both transports (in process, TCP) on 1.17.1,
# and over TCP on 1.17.0. Correctness runs (N = 1, plus repeats of the
# held SynchronizedTimers cases); no measurement lock. Every run is a fresh
# process with a fresh Renode, one at a time; a run refuses to start while
# another Renode, bb, cargo, make or bench process runs.
#
#   bash tools/research/librenode-bench/scripts/modes.sh <outdir>
#   python3 -I tools/research/librenode-bench/scripts/analyse_modes.py <outdir> \
#     tools/research/librenode-bench/data/pa5.edges
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
out=${1:?outdir}
T=${CARGO_TARGET_DIR:-$here/target}/release
R170=${RENODE_1170:-$HOME/.local/opt/renode-1.17.0}/renode
R171=${RENODE_1171:-$HOME/.local/opt/renode-1.17.1}/renode
mkdir -p "$out"
export DOTNET_TieredPGO=0
unset BB_RENODE_POOL

others() {
  pgrep -a -f '(^|/| )(make|cargo|bb|renode|Renode|dotnet|inproc|tcp)( |$)' | grep -v "^$$ " || true
}

# tag version transport drive emode(default|SynchronizedIO|SynchronizedTimers)
run_one() {
  local tag=$1 ver=$2 tr=$3 drive=$4 em=$5
  local o
  o=$(others)
  if [[ -n $o ]]; then
    echo "other processes before $tag:" >&2
    echo "$o" >&2
    exit 1
  fi
  local load args=() rc=0 t0 t1
  load=$(cut -d' ' -f1-3 /proc/loadavg)
  [[ $em != default ]] && args=(--emulation-mode "$em")
  case $ver in 1.17.0) export BB_RENODE=$R170 ;; 1.17.1) export BB_RENODE=$R171 ;; esac
  t0=$(date +%s.%N)
  timeout 600 "$T/$tr" "$drive" "${args[@]}" --out "$out/$tag.json" --edges "$out/$tag.edges" \
    >"$out/$tag.log" 2>&1 || rc=$?
  t1=$(date +%s.%N)
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$tag" "$ver" "$tr" "$drive" "$em" "$load" "$rc" \
    "$(echo "$t1 - $t0" | bc)" >>"$out/runs.tsv"
  echo "$(date -u +%H:%M:%S) $tag rc=$rc load=$load wall=$(echo "$t1 - $t0" | bc)"
}

echo "start $(date -u +%Y-%m-%dT%H:%M:%SZ) load $(cat /proc/loadavg)" | tee "$out/session.log"
printf 'tag\tversion\ttransport\tdrive\temode\tload1 load5 load15\trc\twall_s\n' >"$out/runs.tsv"
# 1.17.1, in process (inproc links 1.17.1's librenode only).
run_one 171-inproc-runfor-default 1.17.1 inproc runfor default
run_one 171-inproc-runfor-timers  1.17.1 inproc runfor SynchronizedTimers
run_one 171-inproc-held-default   1.17.1 inproc held   default
run_one 171-inproc-held-timers    1.17.1 inproc held   SynchronizedTimers
run_one 171-inproc-held-io        1.17.1 inproc held   SynchronizedIO
# 1.17.1, TCP.
run_one 171-tcp-runfor-default    1.17.1 tcp runfor default
run_one 171-tcp-runfor-timers     1.17.1 tcp runfor SynchronizedTimers
run_one 171-tcp-held-default      1.17.1 tcp held   default
run_one 171-tcp-held-timers       1.17.1 tcp held   SynchronizedTimers
run_one 171-tcp-held-io           1.17.1 tcp held   SynchronizedIO
# 1.17.0, TCP (the mode exists there too).
run_one 170-tcp-runfor-default    1.17.0 tcp runfor default
run_one 170-tcp-runfor-timers     1.17.0 tcp runfor SynchronizedTimers
run_one 170-tcp-held-default      1.17.0 tcp held   default
run_one 170-tcp-held-timers       1.17.0 tcp held   SynchronizedTimers
# Repeats of the held SynchronizedTimers cases (the delivery cell must not
# depend on thread timing).
run_one 171-inproc-held-timers-r2 1.17.1 inproc held SynchronizedTimers
run_one 171-tcp-held-timers-r2    1.17.1 tcp held    SynchronizedTimers
run_one 170-tcp-held-timers-r2    1.17.0 tcp held    SynchronizedTimers
run_one 171-inproc-held-timers-r3 1.17.1 inproc held SynchronizedTimers
run_one 171-tcp-held-timers-r3    1.17.1 tcp held    SynchronizedTimers
echo "end $(date -u +%Y-%m-%dT%H:%M:%SZ) load $(cat /proc/loadavg)" | tee -a "$out/session.log"
