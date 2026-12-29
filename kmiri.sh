#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
machine=$PWD/kmiri.toml
target=()
subject=(--bin kernel)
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
    topology|arm-dtb|psci)
        target=(--target aarch64-unknown-linux-gnu)
        machine=$tmp/machine.toml
        cp kmiri.toml "$machine"
        # No AP image in these parser tests. An empty range makes boot.rs reject use.
        cat >>"$machine" <<'ARM'
__aarch64_ap_trampoline_start = 0x30000
__aarch64_ap_trampoline_end = 0x30000
ARM
        if [[ $1 == topology ]]; then
            filter=device::cpu::topology::tests::; count=3
        elif [[ $1 == arm-dtb ]]; then
            filter=dtb::tests::inherits_interrupt_domain_through_nested_buses; count=1
        else
            filter=device::psci::tests::; count=1
        fi ;;
    integer) filter=common::int_like::test; count=1 ;;
    rmm-areas) subject=(-p rmm --lib); filter=test_discontiguous_memory_area; count=1 ;;
    rmm-x86) subject=(-p rmm --lib); filter=x86_64::tests::is_canonical; count=1 ;;
    rmm-riscv) subject=(-p rmm --lib); filter=riscv64::; count=3 ;;
    sigabi) subject=(-p redox_syscall --lib); filter=sigabi::tests::singlethread_mask; count=1 ;;
    memory) filter=startup::memory::; count=2 ;;
    dtb) filter=dtb::tests::; count=9 ;;
    uart) filter=devices::uart_meson::; count=1 ;;
    scheduler) filter=context::switch::tests::test_work_stealing; count=1 ;;
    *) echo "usage: $0 {integer|memory|dtb|uart|scheduler|topology|arm-dtb|psci|rmm-areas|rmm-x86|rmm-riscv|sigabi|boot|user}" >&2; exit 2 ;;
esac
export MIRIFLAGS="-Zkmiri-toml=$machine -Zmiri-permissive-provenance -Zmiri-tree-borrows -Zmiri-seed=0"
if [[ -n ${filter:-} ]]; then
    cargo miri test "${target[@]}" "${subject[@]}" "$filter" -- --test-threads=1 | tee "$tmp/out"
    grep -Fq "test result: ok. $count passed; 0 failed; 0 ignored;" "$tmp/out"
else
    cargo miri run --bin kernel --features kmiri | tee "$tmp/out"
    for marker in "Redox BSP mapping OK" "Redox buddy reuse OK" "Redox heap OK" "${markers[@]}"; do
        grep -Fxq "$marker" "$tmp/out" || { echo "Missing: $marker" >&2; exit 1; }
    done
fi
