#!/usr/bin/env bash
# edges.py on run-a's round-1 pairs (defaults r1 against the one-cell reference r1). Run from meas/.
set -u
A=${1:-run-a} O=${2:-run-a/edges}
mkdir -p $O
rc=0
run() { local n=$1; shift; python3 edges.py "$@" --json $O/$n.json > $O/$n.txt 2> $O/$n.err || { echo "edges $n failed"; rc=1; }; }
for c in spike feedback feedback_poll adc nrf-feedback nrf-saadc nrf-idd-pi e1-ok-cold e2-s50 e3-step e3-typ; do
  run $c $A/$c/defaults/r1 $A/$c/reference/r1
done
run nrf-idd-fast $A/nrf-idd-fast/defaults/r1 $A/nrf-idd-fast/reference/r1 --run-state-from $A/nrf-idd-pi/defaults/r1
exit $rc
