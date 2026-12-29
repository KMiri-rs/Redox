#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
export MIRIFLAGS="-Zkmiri-toml=$PWD/kmiri.toml -Zmiri-permissive-provenance -Zmiri-tree-borrows -Zmiri-seed=0"
case "${1:-}" in
    boot) exec cargo miri run --bin kernel --features kmiri ;;
    memory) filter=startup::memory::; count=2 ;;
    dtb) filter=dtb::tests::; count=12 ;;
    uart) filter=devices::uart_meson::; count=4 ;;
    scheduler) filter=context::switch::tests::test_work_stealing; count=1 ;;
    *) echo "usage: $0 {memory|dtb|uart|scheduler|boot}" >&2; exit 2 ;;
esac
log=$(mktemp)
trap 'rm -f "$log"' EXIT
cargo miri test --bin kernel "$filter" -- --test-threads=1 | tee "$log"
grep -Fq "test result: ok. $count passed; 0 failed; 0 ignored;" "$log"
