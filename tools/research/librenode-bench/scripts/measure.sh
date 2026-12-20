#!/usr/bin/env bash
# The librenode stage's measurement: Renode 1.17.1 in process (librenode)
# against the same Renode over External Control (TCP), on the spike, with
# the ADR-003 protocol: one uncounted warm-up round, R interleaved rounds in
# alternating order, every run a fresh process (a fresh Renode), the
# 1-minute load before each run recorded, medians over rounds.
#
#   bash scripts/measure_lock.sh librenode-bench \
#     bash tools/research/librenode-bench/scripts/measure.sh <outdir>
#
# Needs data/pa5.edges (the spike's four PA5 edges) and the RC CSV's sha256
# below, both from the measurement in docs/research/renode-1.17.1.md.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
out=${1:?outdir}
R=${R:-5}
T=${CARGO_TARGET_DIR:-$here/target}/release
mkdir -p "$out"
export DOTNET_TieredPGO=0                      # bb's renode_command sets it for its Renode child
export BB_RENODE=${RENODE_1171:-$HOME/.local/opt/renode-1.17.1}/renode
unset BB_RENODE_POOL
EDGES_REF=$here/data/pa5.edges
CSV_REF_SHA=baa168fe4a2b8493d8749848d8f00e74cabf36baa8a8008b1231f55cbdfc7ffc

others() {
  pgrep -a -f '(^|/| )(make|cargo|bb|renode|Renode|dotnet|inproc|tcp)( |$)' | grep -v "^$$ " || true
}

run_one() {
  local round=$1 mode=$2 tag="r$1-$2"
  local o
  o=$(others)
  if [[ -n $o ]]; then
    echo "other processes before $tag:" >&2
    echo "$o" >&2
    exit 1
  fi
  local load
  load=$(cut -d' ' -f1-3 /proc/loadavg)
  local t0 t1 rc=0
  t0=$(date +%s.%N)
  case $mode in
    inproc-runfor) "$T/inproc" runfor --out "$out/$tag.json" --edges "$out/$tag.edges" >"$out/$tag.log" 2>&1 || rc=$? ;;
    inproc-held)   "$T/inproc" held   --out "$out/$tag.json" --edges "$out/$tag.edges" >"$out/$tag.log" 2>&1 || rc=$? ;;
    inproc-whole)  "$T/inproc" free   --out "$out/$tag.json" --edges "$out/$tag.edges" >"$out/$tag.log" 2>&1 || rc=$? ;;
    tcp-runfor)    "$T/tcp" runfor --out "$out/$tag.json" --edges "$out/$tag.edges" >"$out/$tag.log" 2>&1 || rc=$? ;;
    tcp-held)      "$T/tcp" held   --out "$out/$tag.json" --edges "$out/$tag.edges" >"$out/$tag.log" 2>&1 || rc=$? ;;
    co-ngspice-first)
      "$T/inproc" coexist --order ngspice-first --cells 22000 --dir "$out/$tag" >"$out/$tag.log" 2>&1 || rc=$? ;;
    co-ngspice-only)
      "$T/inproc" coexist --order ngspice-only --cells 22000 --dir "$out/$tag" --edges-in "$EDGES_REF" >"$out/$tag.log" 2>&1 || rc=$? ;;
  esac
  t1=$(date +%s.%N)
  printf '%s\t%s\t%s\t%s\t%s\n' "$round" "$mode" "$load" "$rc" "$(echo "$t1 - $t0" | bc)" >>"$out/runs.tsv"
  echo "$(date -u +%H:%M:%S) $tag rc=$rc load=$load wall=$(echo "$t1 - $t0" | bc)"
  # Guards: the PA5 edges equal the reference run's; the RC's CSV equal.
  case $mode in
    co-*)
      local csv
      csv=$(ls "$out/$tag"/*.csv)
      [[ $(sha256sum <"$csv" | cut -d' ' -f1) == "$CSV_REF_SHA" ]] || { echo "CSV differs: $csv" >&2; exit 1; }
      if [[ $mode == co-ngspice-first ]]; then cmp "$out/$tag/ngspice-first.edges" "$EDGES_REF"; fi ;;
    *) cmp "$out/$tag.edges" "$EDGES_REF" ;;
  esac
  [[ $rc == 0 ]] || { echo "$tag failed (rc $rc)" >&2; exit 1; }
}

modes=(${MODES:-inproc-runfor inproc-held tcp-runfor tcp-held co-ngspice-first co-ngspice-only})
echo "start $(date -u +%Y-%m-%dT%H:%M:%SZ) load $(cat /proc/loadavg)" | tee "$out/session.log"
printf 'round\tmode\tload1 load5 load15\trc\twall_s\n' >"$out/runs.tsv"
# Round 0: the uncounted warm-up.
for m in "${modes[@]}"; do run_one 0 "$m"; done
for ((r = 1; r <= R; r++)); do
  if ((r % 2 == 1)); then order=("${modes[@]}"); else order=($(printf '%s\n' "${modes[@]}" | tac)); fi
  for m in "${order[@]}"; do run_one "$r" "$m"; done
done
echo "end $(date -u +%Y-%m-%dT%H:%M:%SZ) load $(cat /proc/loadavg)" | tee -a "$out/session.log"
