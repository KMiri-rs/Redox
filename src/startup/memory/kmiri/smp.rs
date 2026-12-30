//! Two-CPU boot, scheduler wakeup and TLB acknowledgement.
use crate::{
    context::{self, context::Kstack, Status},
    cpu_set::LogicalCpuId,
    ipi::{IpiKind, IpiTarget},
    memory::{RmmA, RmmArch, TableKind},
    percpu::PercpuBlock,
    sync::CleanLockToken,
};
use alloc::boxed::Box;
use core::sync::atomic::{AtomicUsize, Ordering::SeqCst};

pub(super) const AP: LogicalCpuId = LogicalCpuId::new(1);
static STEP: AtomicUsize = AtomicUsize::new(0);
static RECEIVED: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];

unsafe extern "Rust" {
    fn kern_miri_current_cpu() -> usize;
    fn kern_miri_start_cpu(cpu: usize, entry: fn(usize), arg: usize, end: usize, size: usize);
    fn kern_miri_ipi_send(cpu: usize);
    fn kern_miri_register_irq_entry(handler: fn(u32, u32));
    fn kern_miri_cpu_stop() -> !;
}

pub(crate) fn id() -> LogicalCpuId {
    LogicalCpuId::new(unsafe { kern_miri_current_cpu() }.try_into().unwrap())
}

pub fn ipi(kind: IpiKind, target: IpiTarget) {
    for cpu in 0..crate::cpu_count() {
        let cpu = LogicalCpuId::new(cpu);
        if match target {
            IpiTarget::Other => cpu != id(),
            IpiTarget::Current => cpu == id(),
            IpiTarget::All => true,
        } {
            ipi_single(kind, crate::percpu::get_percpu_block(cpu).unwrap());
        }
    }
}

pub fn ipi_single(kind: IpiKind, target: &PercpuBlock) {
    assert!(matches!(kind, IpiKind::Wakeup | IpiKind::Tlb));
    unsafe { kern_miri_ipi_send(target.cpu_id.get() as usize) }
}

fn interrupt(kind: u32, line: u32) {
    assert_eq!((kind, line), (1, 0));
    let mut token = unsafe { CleanLockToken::new() };
    // KMiri coalesces IPIs. Drain both native sources on each delivery.
    PercpuBlock::current().maybe_handle_tlb_shootdown();
    context::switch::drain_ipi_context_wakeups(&mut token);
    RECEIVED[id().get() as usize].fetch_add(1, SeqCst);
}

fn wait(count: usize) {
    while RECEIVED[id().get() as usize].load(SeqCst) < count {
        unsafe {
            super::wait_for_interrupt(true);
            super::irq_disable();
        }
    }
}

fn ap_start(arg: usize) {
    assert_eq!(id(), AP);
    unsafe {
        RmmA::set_table(TableKind::User, context::empty_cr3());
        let stack = *Box::from_raw(arg as *mut Kstack);
        super::schedule::enter_idle(stack, None);
    }
}

fn report(step: usize) {
    assert_eq!(STEP.swap(step, SeqCst), step - 1);
    unsafe { kern_miri_ipi_send(0) };
}

extern "C" fn worker() {
    assert_eq!(crate::cpu_id(), AP);
    assert_ne!(RmmA::table(TableKind::User), unsafe {
        context::empty_cr3()
    });
    report(2);
    wait(2);
    assert!(!PercpuBlock::current().wants_tlb_shootdown.load(SeqCst));
    let mut token = unsafe { CleanLockToken::new() };
    assert!(context::current()
        .write(token.token())
        .block("SMP worker done"));
    context::switch(&mut token);
    panic!("finished worker resumed")
}

pub(super) fn run(token: &mut CleanLockToken) -> ! {
    if id() == AP {
        assert!(crate::publish_cpu(AP));
        report(1);
        wait(1);
        context::switch(token);
        assert_eq!(RmmA::table(TableKind::User), unsafe {
            context::empty_cr3()
        });
        report(3);
        unsafe { kern_miri_cpu_stop() }
    }
    let boot = Kstack::new(None).unwrap();
    let stack = Box::new(Kstack::new(None).unwrap());
    unsafe {
        kern_miri_register_irq_entry(interrupt);
        kern_miri_start_cpu(
            1,
            ap_start,
            Box::into_raw(stack) as usize,
            boot.initial_top() as usize,
            boot.len(),
        );
    }
    wait(1);
    assert_eq!(crate::cpu_count(), 2);
    assert_eq!(STEP.load(SeqCst), 1);
    println!("Redox SMP handshake OK");
    let task = context::spawn(true, None, worker, token).unwrap();
    let space = {
        let mut task = task.write(token.token());
        task.cpu_id = Some(AP);
        task.status = Status::Runnable;
        task.sched_affinity.atomic_clear(LogicalCpuId::BSP);
        println!("Redox CPU 0 -> 1 task {}", task.debug_id);
        task.addr_space().unwrap().clone()
    };
    context::wakeup_context(&task, Some(AP), &mut token.downgrade());
    wait(2);
    assert_eq!(STEP.load(SeqCst), 2);
    assert_eq!(RmmA::table(TableKind::User), unsafe {
        context::empty_cr3()
    });
    println!("Redox remote wake OK");
    let before = space.tlb_ack.load(SeqCst);
    crate::percpu::shootdown_tlb_ipi(Some(AP));
    wait(3);
    assert_eq!(STEP.load(SeqCst), 3);
    assert_eq!(space.tlb_ack.load(SeqCst), before + 1);
    println!("Redox TLB ack OK");
    unsafe { super::kern_miri_power_off(0) }
}
