#!/bin/bash
# Check the self-hosted compiler against the Rust implementation.
#   check: diagnostics, inferred effects and elaborated source must be byte-identical
#          (Rust `__check` vs selfhost `check`) on every project here
#   run:   programs compiled by the selfhost compiler must behave exactly like `agentlang run`
#          (stdout, stderr, exit code)
# Usage: selfhost/compare.sh [COMPILER]   (default: target/selfhost/stage2, built by bootstrap.sh)
set -uo pipefail
repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo"
self="${1:-$repo/target/selfhost/stage2/target/release/agentlang}"
rust="$repo/target/release/agentlang"
work="$repo/target/selfhost/compare"
rm -rf "$work"; mkdir -p "$work"
fail=0; pass=0
projects=$(find examples bench selfhost -name agentlang.toml -not -path '*/target/*' -not -path 'selfhost/testdata/run/*' | sed 's|/agentlang.toml$||' | sort)
for d in $projects; do
    n=$(echo "$d" | tr '/' '_')
    "$rust" __check "$d" > "$work/$n.rust" 2>&1
    "$self" check "$d" > "$work/$n.self" 2>&1
    if cmp -s "$work/$n.rust" "$work/$n.self"; then pass=$((pass+1)); else fail=$((fail+1)); echo "check DIFF $d"; fi
done
echo "check: $pass identical, $fail different"
export CARGO_TARGET_DIR="$work/target"
rpass=0; rfail=0
for d in selfhost/testdata/run/*; do
    n=$(basename "$d"); w="$work/run/$n"; mkdir -p "$w"
    (cd "$w" && "$rust" run "$repo/$d" -- a1 "b 2" > interp.out 2> interp.err; echo "exit $?" >> interp.out)
    if ! "$self" build "$d" "$work/build/$n" "$repo/runtime" > "$w/build.log" 2>&1; then
        rfail=$((rfail+1)); echo "run BUILD FAILED $d"; continue
    fi
    (cd "$w" && "$CARGO_TARGET_DIR/release/$n" a1 "b 2" > native.out 2> native.err; echo "exit $?" >> native.out)
    if cmp -s "$w/interp.out" "$w/native.out" && cmp -s "$w/interp.err" "$w/native.err"; then rpass=$((rpass+1)); else rfail=$((rfail+1)); echo "run DIFF $d"; fi
done
echo "run: $rpass identical, $rfail different"
[ $fail -eq 0 ] && [ $rfail -eq 0 ]
