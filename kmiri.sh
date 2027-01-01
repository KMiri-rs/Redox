#!/usr/bin/env bash
set -euo pipefail
if [[ ${1:-} == program && ${2:-} == scheme/replies ]]; then
    log=$(realpath -e "${3:?expected the output of redoxfs/kmiri.sh replay}")
    if [[ $(grep -Fc 'test result: ok. 1 passed; 0 failed;' "$log") != 1 ]]; then
        echo 'Expected one successful RedoxFS replay' >&2
        exit 1
    fi
    REDOXFS_CQES=$(sed -n 's/^REDOXFS_CQES //p' "$log")
    [[ $REDOXFS_CQES =~ ^[0-9a-f]{168}$ ]] || {
        echo 'Expected four RedoxFS completions' >&2; exit 1;
    }
    export REDOXFS_CQES
fi
cd "$(dirname "$0")"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
machine=$PWD/kmiri.toml
target=()
if [[ ${1:-} == arm-boot || ${1:-} == arm-user || ${1:-} == arm-console ]]; then
    target=(--target aarch64-unknown-linux-gnu)
    if [[ $1 == arm-console ]]; then
        set -- program console
    else
        set -- "${1#arm-}"
    fi
fi
subject=(--bin kernel)
case "${1:-}" in
    user|program)
        # Redox reads the entry at byte 0x1a. KMiri supplies user events.
        printf 'Redox' >"$tmp/bootstrap"
        printf '\x40\x10' | dd of="$tmp/bootstrap" bs=1 seek=26 conv=notrunc status=none
        truncate -s 4096 "$tmp/bootstrap"
        machine=$tmp/machine.toml
        cat kmiri.toml >"$machine"
        if [[ $1 == program ]]; then
            export REDOX_KMIRI_CASE="${2:-console}"
            eval "$(python3 -B redox-os/scripts/kmiri-case.py --shell-env "$REDOX_KMIRI_CASE")"
            if [[ ${MANIFEST_KNOWN:-false} == true ]]; then
                if [[ ${MANIFEST_REQUIRES_ORIGINAL:-false} == true && ${REDOX_LIBC_MODE:-} != original ]]; then
                    echo "$REDOX_KMIRI_CASE requires REDOX_LIBC_MODE=original" >&2
                    exit 2
                fi
            else
                case "$REDOX_KMIRI_CASE" in
                    console|scheme/socket|scheme/ipc|scheme/live|scheme/live-disconnect|scheme/live-offsets|scheme/record|scheme/replies|scheme/offsets|scheme/disconnect|relibc/pthread/main_fork|relibc/unistd/fork) ;;
                    *) echo "Unknown Redox program: $REDOX_KMIRI_CASE" >&2; exit 2 ;;
                esac
                if [[ $REDOX_KMIRI_CASE =~ ^relibc/(unistd/fork|pthread/main_fork)$ && ${REDOX_LIBC_MODE:-} != original ]]; then
                    echo "fork requires REDOX_LIBC_MODE=original" >&2
                    exit 2
                fi
            fi
            # Keep the standalone kernel manifest independent of the parent checkout.
            programs=$(realpath ../user-programs)
            export KMIRI_PROGRAM="$programs/redox/Cargo.toml"
            test -f "$KMIRI_PROGRAM"
            ln -s "$PWD"/{src,build.rs,rmm,syscall,config.toml.example} "$tmp/"
            cp Cargo.lock "$tmp/"
            if [[ -f config.toml ]]; then cp config.toml "$tmp/"; fi
            sed "/^\[dependencies\]/a redox-console = { path = \"$programs/redox\" }\nkmiri-user = { path = \"$programs/kmiri-user\" }" Cargo.toml >"$tmp/Cargo.toml"
            sed -i "s|path = \"syscall\"|path = \"$PWD/syscall\"|" "$tmp/Cargo.toml"
            live=false
            if [[ ${MANIFEST_KNOWN:-false} == true ]]; then
                live=${MANIFEST_LIVE:-false}
            else
                case "$REDOX_KMIRI_CASE" in
                    scheme/live*) live=true ;;
                esac
            fi
            if $live; then
                export REDOX_KMIRI_LIVE=1
                if [[ -z ${MIRI:-} ]]; then
                    (cd ../kmiri && cargo build --release --bin miri)
                    export MIRI=$(realpath ../kmiri/target/release/miri)
                fi
                cp redoxfs/Cargo.lock "$tmp/Cargo.lock"
                sed -i '/^redox-console =/s@/redox"@/redox/live"@; /^redox-console =/s/{ path/{ features = ["live"], path/' "$tmp/Cargo.toml"
                sed -i 's/^total_mem_size = .*/total_mem_size = 0x10000000\nuser_stack_size = 0x800000/' "$machine"
            fi
            if [[ ${REDOX_LIBC_MODE:-} == original ]]; then
                if [[ (${MANIFEST_LIBRARY_FORK:-false} == true || $REDOX_KMIRI_CASE =~ ^relibc/(unistd/fork|pthread/main_fork)$) && -z ${MIRI:-} ]]; then
                    MIRI=$(../tool/rustc-frame/build.sh)
                    export MIRI
                fi
                python3 -B relibc/kmiri/prepare.py "$tmp" "$live"
                export RELIBC_COMMIT_HASH=$(git -C relibc rev-parse HEAD)
            fi
            export CARGO_TARGET_DIR="$PWD/target"
            target+=(--manifest-path "$tmp/Cargo.toml" --offline)
            cat >>"$machine" <<'MAP'
[[memory_map]]
base = 0
len = 0x7000000
kind = "usable"
[[memory_map]]
base = 0x7000000
len = 0x1000000
kind = "reserved"
MAP
            if $live; then
                sed -i 's/^len = 0x1000000$/len = 0x9000000/' "$machine"
            fi
        else
            if [[ ${target[1]:-} == aarch64-unknown-linux-gnu ]]; then
                # The ARM bootstrap also publishes the device tree capability.
                sed 's/^hex = "0a00000000000000"/hex = "0b00000000000000"/' kmiri-user.toml >>"$machine"
            else
                cat kmiri-user.toml >>"$machine"
            fi
        fi
        printf '\n[initrd]\nfile = "bootstrap"\n' >>"$machine"
        markers=("Redox bootstrap OK" "Redox console OK" "Redox user syscalls OK")
        if [[ $1 == program ]]; then
            markers=("Redox bootstrap OK" "Redox user syscalls OK" "Redox program exit OK")
        fi
        ;;
    block)
        machine=$tmp/machine.toml
        sed '1i cmdline = "block"' kmiri.toml >"$machine"
        cat >>"$machine" <<'BLOCK'
[[virtio_blk]]
base_addr = 0xfeb00000
irq = 16
capacity_sectors = 8
delay = 100000
BLOCK
        markers=("Redox block cancellation OK" "Redox block IRQ and IOERR OK" "Redox block DMA released") ;;
    smp)
        machine=$tmp/machine.toml
        cp kmiri.toml "$machine"
        printf '\n[smp]\nnum_cpus = 2\nseed = 0\n' >>"$machine"
        markers=("Redox SMP handshake OK" "Redox remote wake OK" "Redox TLB ack OK") ;;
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
    *) echo "usage: $0 {integer|memory|dtb|uart|scheduler|topology|arm-dtb|psci|rmm-areas|rmm-x86|rmm-riscv|sigabi|smp|block|arm-boot|arm-user|arm-console|boot|user|program}" >&2; exit 2 ;;
esac
if [[ ${target[1]:-} == aarch64-unknown-linux-gnu && -z ${filter:-} ]]; then
    if [[ $machine == "$PWD/kmiri.toml" ]]; then
        machine=$tmp/machine.toml
        cp kmiri.toml "$machine"
    fi
    sed -i '/^\[layout\]$/a __aarch64_ap_trampoline_start = 0x30000\n__aarch64_ap_trampoline_end = 0x30000' "$machine"
fi
export MIRIFLAGS="-Zkmiri-toml=$machine -Zmiri-permissive-provenance -Zmiri-tree-borrows -Zmiri-seed=0"
if [[ -n ${filter:-} ]]; then
    cargo miri test "${target[@]}" "${subject[@]}" "$filter" -- --test-threads=1 | tee "$tmp/out"
    grep -Fq "test result: ok. $count passed; 0 failed; 0 ignored;" "$tmp/out"
else
    cargo miri run "${target[@]}" --bin kernel --features kmiri | tee "$tmp/out"
    if [[ $1 == program ]]; then
        if [[ $REDOX_KMIRI_CASE == console || $REDOX_KMIRI_CASE == relibc/unistd/write || $REDOX_KMIRI_CASE == relibc/unistd/pipe ]]; then
            [[ $(grep -Fxc "Hello World!" "$tmp/out") == 2 ]]
        fi
        clients=0
        if [[ ${MANIFEST_KNOWN:-false} == true ]]; then
            clients=${MANIFEST_SCHEME_CLIENTS:-0}
        else
            case "$REDOX_KMIRI_CASE" in
                scheme/ipc|scheme/live|scheme/live-disconnect|scheme/record|scheme/replies|scheme/disconnect) clients=1 ;;
                scheme/offsets|scheme/live-offsets) clients=2 ;;
            esac
        fi
        if [[ $REDOX_KMIRI_CASE == scheme/record ]]; then
            [[ $(grep -Exc 'SQE [0-9a-f]{138}' "$tmp/out") == 14 ]]
        fi
        expected=$((2 * (clients + 1)))
        if [[ $REDOX_KMIRI_CASE == relibc/pthread/main_fork ]]; then
            expected=4
            [[ $(grep -c '^Redox worker ' "$tmp/out") == 2 ]]
            [[ $(grep -c '^Redox child .* exited status=7$' "$tmp/out") == 2 ]]
            [[ $(grep -c '^Redox waitpid reaped ' "$tmp/out") == 2 ]]
        fi
        if [[ $REDOX_KMIRI_CASE == relibc/pthread/thread_fork ]]; then
            expected=10
            [[ $(grep -c '^Redox worker ' "$tmp/out") == 8 ]]
            [[ $(grep -c '^Redox child .* exited status=0$' "$tmp/out") == 24 ]]
            [[ $(grep -c '^Redox waitpid reaped ' "$tmp/out") == 24 ]]
        fi
        if [[ $REDOX_KMIRI_CASE =~ ^relibc/unistd/(fork|pipe)$ ]]; then
            expected=4
            if [[ ${REDOX_LIBC_MODE:-} == original ]]; then
                [[ $(grep -Ec '^Redox fork child runnable pid=[1-9][0-9]*$' "$tmp/out") == 2 ]]
            else
                [[ $(grep -Fxc 'Redox pipe child runnable' "$tmp/out") == 2 ]]
            fi
        fi
        [[ $(grep -Fxc "Redox scheme client runnable" "$tmp/out" || true) == "$((2 * clients))" ]]
        [[ $(grep -Fxc "Redox user syscalls OK" "$tmp/out") == "$expected" ]]
    fi
    for marker in "Redox BSP mapping OK" "Redox buddy reuse OK" "Redox heap OK" "${markers[@]}"; do
        grep -Fxq "$marker" "$tmp/out" || { echo "Missing: $marker" >&2; exit 1; }
    done
fi
