//! Privileged paging operations and boot allocation notifications.
use core::sync::atomic::{AtomicUsize, Ordering};

static ROOTS: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

unsafe extern "Rust" {
    fn kern_miri_current_cpu() -> usize;
    fn kern_miri_set_root_page_table(paddr: usize);
    fn kern_miri_tlb_flush_addr(vaddr: usize);
    fn kern_miri_tlb_flush_all(global: bool);
    fn kern_miri_alloc_pages(base: usize, count: usize);
    fn kern_miri_pool_born(ptr: *mut u8, size: usize, align: usize);
}

pub(crate) fn root() -> usize {
    ROOTS[unsafe { kern_miri_current_cpu() }].load(Ordering::Acquire)
}

pub(crate) unsafe fn install(root: usize) {
    // Interrupts masked. Switching without PCIDs flushes non-global entries.
    unsafe {
        kern_miri_set_root_page_table(root);
        ROOTS[kern_miri_current_cpu()].store(root, Ordering::Release);
        flush_all();
    }
}

pub(crate) fn flush_all() {
    unsafe { kern_miri_tlb_flush_all(false) }
}

pub(crate) fn flush(addr: usize) {
    unsafe { kern_miri_tlb_flush_addr(addr) }
}

pub(crate) unsafe fn boot_pages<A: crate::Arch>(base: crate::PhysicalAddress, count: usize) {
    unsafe {
        kern_miri_alloc_pages(base.data(), count);
        kern_miri_pool_born(
            A::phys_to_virt(base).data() as *mut u8,
            count * A::PAGE_SIZE,
            A::PAGE_SIZE,
        );
    }
}
