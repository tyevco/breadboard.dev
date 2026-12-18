#!/usr/bin/env bash
# ADR-003 Amendment 13 (O0b, held step 1), gate HG7: the held drive's cost-table rows and their gate
# form. Each row is a one-cell reference run with --renode-drive run-for (A) against --renode-drive
# held (B), with ADR-003's measurement protocol (scripts/perf_ab.sh: interleaved, N runs of each,
# medians of the simulation time, startup separate, user+sys CPU, the grant count and the load
# average recorded) and HG7's opt-in variants of it: one uncounted warm-up of each case and the
# alternating order (PERF_AB_WARMUP=1, PERF_AB_ORDER=alternate unless the caller sets them). Every
# Renode is fresh (a held run never leases, decision 13; the caller unsets BB_RENODE_POOL so the A
# runs do not lease either). Every B must equal A in nets.csv, nets.vcd and the whole events.jsonl,
# grant records included (every grant of a one-cell run is one cell in both drives), every B run
# must print the held drive's summary line and no A run may.
#
# Reported beside the rows (the inversion HG7 names): a named row at bb's defaults (B) against its
# held one-cell run (A), e.g. the polling firmware, whose busy CPU gives lookahead no promise, so its
# held one-cell run can be faster than bb's defaults. Those comparisons are equivalences (outputs
# equal except grant records) and report only.
#
# Run it through make cost-table-held (every row, report only) or make held-perf (the gate: B at
# least 2.0x less simulation than A on the spike and 1.5x on E1 ok-cold, medians), both in
# MEASURE_TARGETS (the host lock), on an otherwise idle host.
#
#   scripts/held_perf.sh <bb> <out_root> <n> <gates> <defaults> -- <row>...
#     <gates>     "name=min_speedup ..." (space or comma separated), or - for none
#     <defaults>  row names also measured at bb's defaults against their held one-cell run, or -
#     <row>       "name;<bb run args>;<one-cell flags>", e.g.
#                 "spike;--netlist examples/spike/board.cir ... --for 500ms;--max-quantum 10us"
set -euo pipefail
[[ $# -ge 6 ]] || { echo "usage: $0 <bb> <out_root> <n> <gates> <defaults> -- <row>..." >&2; exit 2; }
bb=$1 root=$2 n=$3 gates=$4 defaults=$5
shift 5
[[ ${1:-} == -- ]] && shift
[[ $# -gt 0 ]] || { echo "held-perf: no row given" >&2; exit 2; }
here=$(cd "$(dirname "$0")" && pwd)
export PERF_AB_WARMUP=${PERF_AB_WARMUP:-1} PERF_AB_ORDER=${PERF_AB_ORDER:-alternate}
unset BB_RENODE_POOL
rm -rf "$root"
mkdir -p "$root"
summary=$root/summary.tsv
printf 'row\tA\tB\tN\tA_sim_s\tB_sim_s\tgain_sim\tA_total_s\tB_total_s\tgain_total\tA_cpu_s\tB_cpu_s\tA_grants\tB_grants\tload\n' \
  > "$summary"
status=0
fail() { echo "held-perf: FAIL: $*"; status=1; }

declare -A min=()
if [[ $gates != - ]]; then
  for g in ${gates//,/ }; do min[${g%%=*}]=${g#*=}; done
fi
declare -A want_defaults=()
if [[ $defaults != - ]]; then
  for d in ${defaults//,/ }; do want_defaults[$d]=1; done
fi

# The medians of one perf_ab.sh directory, appended to the summary.
row() { # <name> <A label> <B label> <dir>
  local f=$4/results.tsv
  med() { awk -F'\t' -v c="$1" -v col="$2" 'NR > 1 && $2 == c { print $col }' "$f" | sort -g |
          awk '{ a[NR] = $1 } END { if (NR % 2) print a[(NR + 1) / 2]; else print (a[NR / 2] + a[NR / 2 + 1]) / 2 }'; }
  local as bs at bt ac bc ag bg ld
  as=$(med A 6) bs=$(med B 6) at=$(med A 4) bt=$(med B 4) ac=$(med A 7) bc=$(med B 7)
  ag=$(med A 3) bg=$(med B 3) ld=$(awk -F'\t' 'NR > 1 { print $8 }' "$f" | sort -g |
    awk '{ a[NR] = $1 } END { if (NR % 2) print a[(NR + 1) / 2]; else print (a[NR / 2] + a[NR / 2 + 1]) / 2 }')
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$1" "$2" "$3" "$n" "$as" "$bs" \
    "$(awk -v a="$as" -v b="$bs" 'BEGIN { printf "%.2f", a / b }')" "$at" "$bt" \
    "$(awk -v a="$at" -v b="$bt" 'BEGIN { printf "%.2f", a / b }')" "$ac" "$bc" "$ag" "$bg" "$ld" >> "$summary"
}

# Every run of a case in the drive it was asked for: the held summary in each B log and in no A log
# (a run that silently fell back to run-for would make the row meaningless).
drives() { # <dir> <case with the held drive: A or B>
  local d=$1 held=$2 other log
  other=$([[ $held == B ]] && echo A || echo B)
  for log in "$d/$held"-*.log; do
    [[ -e $log ]] || continue
    grep -q ': held drive: mode=held ' "$log" || fail "$(basename "$d") $(basename "$log" .log): no held drive summary"
  done
  for log in "$d/$other"-*.log; do
    [[ -e $log ]] || continue
    ! grep -q ': held drive: ' "$log" || fail "$(basename "$d") $(basename "$log" .log): ran held"
  done
}

for r in "$@"; do
  IFS=';' read -r name args flags <<< "$r"
  [[ -n $name && -n $args && -n $flags ]] || { echo "held-perf: bad row '$r'" >&2; exit 2; }
  d=$root/$name
  echo "held-perf: $name: --renode-drive run-for (A) against held (B), one cell: $flags"
  # shellcheck disable=SC2086
  if ! bash "$here/perf_ab.sh" "$bb" "$d" "$n" "$flags --renode-drive run-for" "$flags --renode-drive held" \
      - "${min[$name]:--}" - -- $args; then
    fail "$name: perf_ab.sh (outputs or the speed-up, above)"
  fi
  if [[ -f $d/results.tsv ]]; then
    row "$name" run-for held "$d"
    drives "$d" B
    for b in "$d"/B-*/; do
      [[ $b == */B-0/ ]] && continue
      cmp -s "$d/A-1/events.jsonl" "$b/events.jsonl" \
        || fail "$name: $(basename "$b") events.jsonl differs from A-1 (grant records included)"
    done
  fi
  if [[ -n ${want_defaults[$name]:-} ]]; then
    echo "held-perf: $name: bb's defaults (B) against the held one-cell run (A), reported only"
    # shellcheck disable=SC2086
    if ! bash "$here/perf_ab.sh" "$bb" "$d-defaults" "$n" "$flags --renode-drive held" "" - - - -- $args; then
      fail "$name: perf_ab.sh at bb's defaults (outputs, above)"
    fi
    if [[ -f $d-defaults/results.tsv ]]; then
      row "$name" held defaults "$d-defaults"
      drives "$d-defaults" A
    fi
  fi
done

echo "held-perf: medians (sim = the run after engine startup, end of run included; gain = A / B)"
column -t -s $'\t' "$summary" | sed 's/^/held-perf: /'
tab=$'\t'
for g in "${!min[@]}"; do
  grep -q "^$g${tab}run-for${tab}held${tab}" "$summary" || fail "$g: a gated row was not measured"
done
if [[ $status == 0 ]]; then
  echo "held-perf: PASS (every held run equal to its run-for run, events.jsonl included$([[ $gates == - ]] \
    || echo "; gates: $gates"))"
else
  echo "held-perf: FAIL"
fi
exit $status
