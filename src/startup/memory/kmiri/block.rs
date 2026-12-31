//! Minimal virtio-mmio v2 block queue for the KMiri board. Only one chain is
//! outstanding, so the interrupt must correspond to its head descriptor.
use super::*;
use core::sync::atomic::{fence, AtomicUsize, Ordering::SeqCst};

unsafe extern "Rust" {
    fn kern_miri_dma_map(addr: usize, ptr: *mut u8, len: usize, direction: usize);
    fn kern_miri_dma_unmap(addr: usize, len: usize);
    fn kern_miri_irq_line_set_masked(line: u32, masked: bool);
    fn kern_miri_irq_line_ack(line: u32);
    fn kern_miri_register_irq_entry(handler: fn(u32, u32));
}

static REG: AtomicUsize = AtomicUsize::new(0);
static DONE: AtomicUsize = AtomicUsize::new(0);
const LINE: u32 = 16;
const AVAIL: usize = 0x100;
const USED: usize = 0x200;
const HEADER: usize = 0x300;
const STATUS: usize = 0x310;
const DATA: usize = 0x400;

fn interrupt(kind: u32, line: u32) {
    assert_eq!((kind, line), (2, LINE));
    unsafe {
        let reg = REG.load(SeqCst) as *mut u8;
        assert_eq!(reg.add(0x60).cast::<u32>().read_volatile(), 1);
        reg.add(0x64).cast::<u32>().write_volatile(1);
        kern_miri_irq_line_ack(line);
    }
    DONE.fetch_add(1, SeqCst);
}

// The caller owns the one mapped device until reset. Descriptors, rings,
// status and data occupy disjoint aligned regions in a single buddy frame.
pub(super) unsafe fn run(reg: usize) -> ! {
    unsafe {
        irq_disable();
        REG.store(reg, SeqCst);
        let read = |off: usize| ((reg + off) as *const u32).read_volatile();
        let write = |off: usize, val| ((reg + off) as *mut u32).write_volatile(val);
        assert_eq!((read(0), read(4), read(8)), (0x74726976, 2, 2));
        assert_eq!(read(0x100), 8);
        let before = crate::memory::used_frames();
        let frame = crate::memory::allocate_frame(true).unwrap();
        let base = frame.base().data();
        let ptr = CurrentRmmArch::phys_to_virt(frame.base()).data() as *mut u8;
        kern_miri_dma_map(base, ptr, PAGE_SIZE, 2);
        kern_miri_register_irq_entry(interrupt);
        kern_miri_irq_line_set_masked(LINE, false);

        let setup = || {
            write(0x70, 0);
            write(0x70, 3);
            write(0x14, 1);
            assert_eq!(read(0x10) & 1, 1);
            write(0x24, 1);
            write(0x20, 1); // VIRTIO_F_VERSION_1
            write(0x70, 11);
            assert_eq!(read(0x70), 11);
            write(0x30, 0);
            assert!(read(0x34) >= 4);
            write(0x38, 4);
            for (off, offset) in [(0x80, 0), (0x90, AVAIL), (0xa0, USED)] {
                write(off, (base + offset) as u32);
                write(off + 4, 0);
            }
            write(0x44, 1);
            write(0x70, 15);
        };
        let status = ptr.add(STATUS);
        let data = ptr.add(DATA);
        let used = ptr.add(USED + 2).cast::<u16>();
        let avail = ptr.add(AVAIL + 2).cast::<u16>();
        let submit = |out: bool, sector: u64| {
            ptr.add(HEADER).cast::<u32>().write_volatile(out as u32);
            ptr.add(HEADER + 8).cast::<u64>().write_volatile(sector);
            status.write_volatile(0xff);
            for (i, (offset, len, flags)) in [
                (HEADER, 16u32, 1u16),
                (DATA, 512, if out { 1 } else { 3 }),
                (STATUS, 1, 2),
            ]
            .into_iter()
            .enumerate()
            {
                let desc = ptr.add(i * 16);
                desc.cast::<u64>().write_volatile((base + offset) as u64);
                desc.add(8).cast::<u32>().write_volatile(len);
                desc.add(12).cast::<u16>().write_volatile(flags);
                desc.add(14).cast::<u16>().write_volatile((i + 1) as u16);
            }
            let idx = avail.read_volatile();
            assert_eq!(idx, used.read_volatile());
            // Every available ring slot is zero (head descriptor 0).
            fence(SeqCst);
            avail.write_volatile(idx + 1);
            fence(SeqCst);
            write(0x50, 0);
            assert_eq!(used.read_volatile(), idx);
            assert_eq!(status.read_volatile(), 0xff);
        };
        let complete = |out, sector, expected| {
            let n = DONE.load(SeqCst);
            submit(out, sector);
            wait_for_interrupt(true);
            irq_disable();
            assert_eq!(DONE.load(SeqCst), n + 1);
            assert_eq!(read(0x60), 0);
            assert_eq!(used.read_volatile(), avail.read_volatile());
            assert_eq!(status.read_volatile(), expected);
        };
        setup();
        data.write_bytes(0xaa, 512);
        submit(true, 1);
        write(0x70, 0); // cancel the delayed write before completion
        assert_eq!(read(0x70), 0);
        avail.write_volatile(0);
        setup();
        complete(false, 1, 0);
        for i in 0..512 {
            assert_eq!(data.add(i).read_volatile(), ((512 + i) % 251) as u8);
            data.add(i).write_volatile(i as u8 ^ 0x5a);
        }
        println!("Redox block cancellation OK");
        complete(true, 3, 0);
        data.write_bytes(0, 512);
        complete(false, 3, 0);
        for i in 0..512 {
            assert_eq!(data.add(i).read_volatile(), i as u8 ^ 0x5a);
        }
        complete(false, 8, 1);
        assert_eq!(data.read_volatile(), 0x5a);
        assert_eq!(DONE.load(SeqCst), 4);
        println!("Redox block IRQ and IOERR OK");
        kern_miri_irq_line_set_masked(LINE, true);
        write(0x70, 0);
        kern_miri_dma_unmap(base, PAGE_SIZE);
        crate::memory::deallocate_frame(frame);
        assert_eq!(crate::memory::used_frames(), before);
        println!("Redox block DMA released");
        kern_miri_power_off(0)
    }
}
