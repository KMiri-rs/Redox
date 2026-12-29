#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
machine=$PWD/kmiri.toml
case "${1:-}" in
    user)
        # Redox reads the entry at byte 0x1a. KMiri supplies user events.
        printf 'Redox' >"$tmp/bootstrap"
        printf '\x40\x10' | dd of="$tmp/bootstrap" bs=1 seek=26 conv=notrunc status=none
        truncate -s 4096 "$tmp/bootstrap"
        machine=$tmp/machine.toml
        cat kmiri.toml kmiri-user.toml >"$machine"
        printf '\n[initrd]\nfile = "bootstrap"\n' >>"$machine"
        markers=("Redox bootstrap OK" "Redox console OK" "Redox user syscalls OK")
        ;;
    boot) markers=("Redox scheduler resume OK" "Redox timer wake OK") ;;
    memory) filter=startup::memory::; count=2 ;;
    dtb) filter=dtb::tests::; count=12 ;;
    uart) filter=devices::uart_meson::; count=4 ;;
    scheduler) filter=context::switch::tests::test_work_stealing; count=1 ;;
    *) echo "usage: $0 {memory|dtb|uart|scheduler|boot|user}" >&2; exit 2 ;;
esac
export MIRIFLAGS="-Zkmiri-toml=$machine -Zmiri-permissive-provenance -Zmiri-tree-borrows -Zmiri-seed=0"
if [[ -n ${filter:-} ]]; then
    cargo miri test --bin kernel "$filter" -- --test-threads=1 | tee "$tmp/out"
    grep -Fq "test result: ok. $count passed; 0 failed; 0 ignored;" "$tmp/out"
else
    cargo miri run --bin kernel --features kmiri | tee "$tmp/out"
    for marker in "Redox BSP mapping OK" "Redox buddy reuse OK" "Redox heap OK" "${markers[@]}"; do
        grep -Fxq "$marker" "$tmp/out" || { echo "Missing: $marker" >&2; exit 1; }
    done
fi
