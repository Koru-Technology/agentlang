#!/bin/bash
# Bootstrap the self-hosted compiler to a fixpoint.
#   stage1: the Rust interpreter runs the Agentlang compiler on its own source -> Rust -> binary
#   stage2: stage1 compiles the same source; its generated Rust must equal stage1's
# Usage: selfhost/bootstrap.sh [OUT_DIR]   (default: target/selfhost)
set -euo pipefail
repo="$(cd "$(dirname "$0")/.." && pwd)"
out="${1:-$repo/target/selfhost}"
mkdir -p "$out"
out="$(cd "$out" && pwd)"
cd "$repo"
cargo build --release --quiet
echo "stage1: interpreter compiles the compiler"
./target/release/agentlang run selfhost -- build selfhost "$out/stage1" "$repo/runtime" > /dev/null
echo "stage2: stage1 compiles the compiler"
"$out/stage1/target/release/agentlang" build selfhost "$out/stage2" "$repo/runtime" > /dev/null
if cmp -s "$out/stage1/src/main.rs" "$out/stage2/src/main.rs"; then
    echo "fixpoint: stage1 and stage2 generate identical Rust"
    echo "compiler: $out/stage2/target/release/agentlang"
else
    echo "NO FIXPOINT: stage1 and stage2 differ" >&2
    diff "$out/stage1/src/main.rs" "$out/stage2/src/main.rs" | head -20 >&2
    exit 1
fi
