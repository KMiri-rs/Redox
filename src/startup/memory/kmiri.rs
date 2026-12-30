//! Redox boot probe using KMiri v1 boot information.
use super::*;
use core::sync::atomic::{AtomicPtr, Ordering};
use rmm::{FrameAllocator, FrameCount};

static TX: AtomicPtr<u8> = AtomicPtr::new(core::ptr::null_mut());

unsafe extern "Rust" {
    fn kern_miri_power_off(code: u32) -> !;
}

pub(crate) fn console(bytes: &[u8]) {
    let tx = TX.load(Ordering::Acquire);
    if !tx.is_null() {
        for byte in bytes {
            unsafe { tx.write_volatile(*byte) };
        }
    }
}

#[cfg(not(kmiri_service))]
pub(crate) fn fail(info: &core::panic::PanicInfo<'_>) -> ! {
    println!("Redox panic: {info}");
    unsafe { kern_miri_power_off(2) }
}

#[unsafe(no_mangle)]
fn miri_start(argc: isize, argv: *const *const u8) -> isize {
    // KMiri owns the immutable boot table and memory descriptors for this run.
    unsafe {
        let table = (*argv.offset(argc + 1)).cast::<usize>();
        assert_eq!(table.read(), 1);
        assert!(table.add(1).read() >= 14 * size_of::<usize>());
        TX.store(table.add(12).cast::<*mut u8>().read(), Ordering::Release);
        let cpus = table.add(2).read();
        assert!((1..=2).contains(&cpus));
        let count = table.add(5).read();
        assert!((1..512).contains(&count));
        let map = slice::from_raw_parts(table.add(4).cast::<*const [usize; 3]>().read(), count);
        let mut entries = [BootloaderMemoryEntry {
            base: 0,
            size: 0,
            kind: Null,
        }; 512];
        for (entry, &[base, size, kind]) in entries.iter_mut().zip(map) {
            base.checked_add(size).expect("invalid memory range");
            *entry = BootloaderMemoryEntry {
                base: base as u64,
                size: size as u64,
                kind: match kind {
                    1 => BootloaderMemoryKind::Free,
                    2 => BootloaderMemoryKind::Reserved,
                    _ => panic!("unknown KMiri memory kind"),
                },
            };
        }
        // Default KMiri image with the default CPU-local region.
        let args = KernelArgs {
            kernel_base: 0,
            kernel_size: 0x100_0000,
            stack_base: 0,
            stack_size: 0,
            env_base: 0,
            env_size: 0,
            hwdesc_base: 0,
            hwdesc_size: 0,
            areas_base: entries.as_ptr() as u64,
            areas_size: size_of_val(&entries[..count]) as u64,
            bootstrap_base: table.add(10).read() as u64,
            bootstrap_size: table.add(11).read() as u64,
        };
        CurrentRmmArch::set_table(
            TableKind::Kernel,
            PhysicalAddress::new(table.add(13).read()),
        );
        let mut alloc = init(&args, Some(0x100000), None);
        let frame = alloc.allocate(FrameCount::new(1)).expect("no free frame");
        assert!(frame.data() >= args.kernel_size as usize);
        assert_eq!(frame.data() % PAGE_SIZE, 0);
        let ptr = CurrentRmmArch::phys_to_virt(frame).data() as *mut usize;
        assert_eq!(ptr.read_volatile(), 0);
        ptr.write_volatile(0x524544);
        assert_eq!(ptr.read_volatile(), 0x524544);
        println!("Redox BSP frame OK {:#x}", frame.data());
        let mut mapper = PageMapper::<CurrentRmmArch, _>::current(TableKind::Kernel, &mut alloc);
        let alias = VirtualAddress::new(0xffff_c000_0000_0000);
        assert!(mapper.translate(alias).is_none());
        mapper
            .map_phys(alias, frame, PageFlags::new().write(true), 0)
            .unwrap()
            .flush();
        let (phys, flags) = mapper.translate(alias).unwrap();
        assert_eq!(phys, frame);
        assert!(flags.has_write());
        let mapped = alias.data() as *mut usize;
        assert_eq!(mapped.read_volatile(), 0x524544);
        mapped.write_volatile(0x4f58);
        assert_eq!(ptr.read_volatile(), 0x4f58);
        let (old, _, _, flush) = mapper.unmap_phys(alias).unwrap();
        flush.flush();
        assert_eq!(old, frame);
        assert!(mapper.translate(alias).is_none());
        println!("Redox BSP mapping OK");
        use crate::{cpu_set::LogicalCpuId, percpu::PercpuBlock};
        for cpu in 0..cpus {
            let id = LogicalCpuId::new(cpu as u32);
            let block = alloc
                .allocate(FrameCount::new(
                    size_of::<PercpuBlock>().div_ceil(PAGE_SIZE),
                ))
                .unwrap();
            let local = CurrentRmmArch::phys_to_virt(block).data() as *mut PercpuBlock;
            local.write(PercpuBlock::init(id));
            crate::percpu::init_tlb_shootdown(id, local);
        }
        crate::numa::init(&mut alloc);
        let regions = crate::memory::init_mm(&mut alloc);
        crate::numa::init_mem(regions.as_ref());
        let used = crate::memory::used_frames();
        let first = crate::memory::allocate_frame(true).unwrap();
        let addr = CurrentRmmArch::phys_to_virt(first.base()).data() as *mut usize;
        addr.write_volatile(0x524544);
        assert_eq!(crate::memory::used_frames(), used + 1);
        crate::memory::deallocate_frame(first);
        assert_eq!(crate::memory::used_frames(), used);
        let second = crate::memory::allocate_frame(true).unwrap();
        assert_eq!(first.base(), second.base());
        assert_eq!(
            (CurrentRmmArch::phys_to_virt(second.base()).data() as *mut usize).read_volatile(),
            0
        );
        crate::memory::deallocate_frame(second);
        println!("Redox buddy reuse OK");
        crate::allocator::init();
        let mut data = alloc::vec![0u64; 1024];
        data[1023] = 123;
        assert_eq!(data[1023], 123);
        drop(data);
        println!("Redox heap OK");
        if table.add(9).read() == 5
            && slice::from_raw_parts(table.add(8).cast::<*const u8>().read(), 5) == b"block"
        {
            assert_eq!(table.add(7).read(), 1);
            let [base, size, line] = table.add(6).cast::<*const [usize; 3]>().read().read();
            assert_eq!(line, 16);
            assert!(size >= 0x104);
            let reg = crate::memory::map_device_memory(PhysicalAddress::new(base), size);
            block::run(reg.data());
        }
        #[cfg(kmiri_program)]
        user::register();
        schedule::run(&args)
    }
}

unsafe extern "Rust" {
    fn kern_miri_alloc_pages(base: usize, count: usize);
    fn kern_miri_dealloc_pages(base: usize, count: usize);
    pub(crate) fn kern_miri_pool_born(ptr: *mut u8, size: usize, align: usize);
    pub(crate) fn kern_miri_object_born(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    pub(crate) fn kern_miri_object_died(ptr: *mut u8, size: usize, align: usize) -> *mut u8;
    fn kern_miri_pool_died(ptr: *mut u8, size: usize);
}

// Keep higher orders contiguous. KMiri permits returning a subrange when
// allocate_frames gives the unused tail back to the buddy lists.
pub(crate) unsafe fn frames(base: PhysicalAddress, order: u32, allocated: bool) {
    unsafe {
        let count = 1usize << order;
        let ptr = CurrentRmmArch::phys_to_virt(base).data() as *mut u8;
        if allocated {
            kern_miri_alloc_pages(base.data(), count);
            kern_miri_pool_born(ptr, count * PAGE_SIZE, PAGE_SIZE);
        } else {
            kern_miri_pool_died(ptr, count * PAGE_SIZE);
            kern_miri_dealloc_pages(base.data(), count);
        }
    }
}

mod block;
pub(crate) mod schedule;
pub(crate) mod smp;
pub(crate) mod user;

unsafe extern "Rust" {
    pub(crate) fn kern_miri_irq_disable();
    pub(crate) fn kern_miri_irq_enable();
    pub(crate) fn kern_miri_wait_for_interrupt(enable: bool);
    fn kern_miri_time_now() -> u64;
}

pub(crate) fn time_now() -> u128 {
    unsafe { kern_miri_time_now().into() }
}

pub(crate) use self::{
    kern_miri_irq_disable as irq_disable, kern_miri_irq_enable as irq_enable,
    kern_miri_object_born as object_born, kern_miri_object_died as object_died,
    kern_miri_pool_born as pool_born, kern_miri_wait_for_interrupt as wait_for_interrupt,
};
