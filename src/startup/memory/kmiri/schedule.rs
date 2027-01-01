//! Exercise the Redox run queue with a kernel task and the BSP idle context.
use crate::{
    context::{self, context::Kstack, Status},
    sync::CleanLockToken,
};
use alloc::boxed::Box;
use core::sync::atomic::{AtomicUsize, Ordering::SeqCst};

struct Boot {
    stack: Kstack,
    bootstrap: Option<crate::startup::Bootstrap>,
}

static TICKS: AtomicUsize = AtomicUsize::new(0);
static STEP: AtomicUsize = AtomicUsize::new(0);
static IDLE: [AtomicUsize; 2] = [const { AtomicUsize::new(usize::MAX) }; 2];

unsafe extern "Rust" {
    fn kern_miri_context_create(entry: fn(usize), arg: usize, end: usize, size: usize) -> usize;
    fn kern_miri_context_switch(id: usize);
    fn kern_miri_irq_is_enabled() -> bool;
    fn kern_miri_timer_set(deadline: u64);
    fn kern_miri_register_irq_entry(handler: fn(u32, u32));
}

pub(crate) fn idle() -> usize {
    IDLE[super::smp::id().get() as usize].load(SeqCst)
}

pub(super) unsafe fn run(args: &super::KernelArgs) -> ! {
    unsafe {
        super::irq_disable();
        let stack = Kstack::new(None).unwrap();
        let bootstrap = (args.bootstrap_size != 0).then(|| {
            assert!(args
                .bootstrap_size
                .is_multiple_of(crate::memory::PAGE_SIZE as u64));
            args.bootstrap()
        });
        enter_idle(stack, bootstrap)
    }
}

pub(super) unsafe fn enter_idle(stack: Kstack, bootstrap: Option<crate::startup::Bootstrap>) -> ! {
    unsafe {
        let end = stack.initial_top() as usize;
        let size = stack.len();
        let arg = Box::into_raw(Box::new(Boot { stack, bootstrap })) as usize;
        let id = kern_miri_context_create(main, arg, end, size);
        IDLE[super::smp::id().get() as usize].store(id, SeqCst);
        kern_miri_context_switch(id);
        panic!("boot context resumed")
    }
}

fn main(arg: usize) {
    // Transfer ownership of the active stack to the BSP idle context.
    let Boot { stack, bootstrap } = *unsafe { Box::from_raw(arg as *mut Boot) };
    if let Some(bootstrap) = bootstrap {
        #[cfg(kmiri_program)]
        if redox_console::threaded() {
            unsafe { kern_miri_register_irq_entry(timer) };
        }
        crate::startup::kmain(bootstrap, stack);
    }
    let mut token = unsafe { CleanLockToken::new() };
    context::init(&mut token, stack);
    assert!(context::try_current().is_some());
    if crate::percpu::get_percpu_block(super::smp::AP).is_some() {
        super::smp::run(&mut token);
    }
    println!("Redox kmain context OK");
    // The scheduler queues only userspace-capable contexts. The worker stays
    // in its kernel entry while testing blocking and timer wakeups.
    let task = context::spawn(true, None, worker, &mut token).unwrap();
    task.write(token.token()).status = Status::Runnable;
    context::wakeup_context(&task, None, &mut token.downgrade());
    context::switch(&mut token);
    assert_eq!(STEP.load(SeqCst), 1);
    assert!(context::unblock_context(&task, &mut token.downgrade()));
    context::switch(&mut token);
    assert_eq!(STEP.load(SeqCst), 2);
    println!("Redox scheduler resume OK");
    // The worker put itself on the Redox timer queue before yielding.
    let deadline = task.read(token.token()).wake.unwrap();
    unsafe {
        kern_miri_register_irq_entry(timer);
        kern_miri_timer_set(deadline.try_into().unwrap());
        super::wait_for_interrupt(false);
        assert_eq!(TICKS.load(SeqCst), 0);
        assert_eq!(STEP.load(SeqCst), 2);
        super::wait_for_interrupt(true);
        super::irq_disable();
        assert_eq!(TICKS.load(SeqCst), 1);
        assert!(super::time_now() >= deadline);
    }
    context::switch(&mut token);
    assert_eq!(STEP.load(SeqCst), 3);
    println!("Redox timer wake OK");
    unsafe { super::kern_miri_power_off(0) }
}

extern "C" fn worker() {
    let mut token = unsafe { CleanLockToken::new() };
    for step in 1..=3 {
        assert_eq!(STEP.swap(step, SeqCst), step - 1);
        let now = crate::time::monotonic(&mut token);
        {
            let current = context::current();
            let mut guard = current.write(token.token());
            assert!(guard.wake.is_none());
            assert!(guard.block("KMiri test"));
            if step == 2 {
                guard.wake = Some(now + 100_000_000);
            }
        }
        context::switch(&mut token);
    }
    panic!("worker resumed without wakeup")
}

pub(crate) unsafe fn create(sp: usize, size: usize) -> usize {
    unsafe { kern_miri_context_create(start, sp, sp, size) }
}

fn start(sp: usize) {
    unsafe {
        let entry = (sp as *const extern "C" fn()).read();
        context::switch_finish_hook();
        entry();
        if context::current()
            .read(CleanLockToken::new().token())
            .userspace
        {
            super::user::enter()
        }
        panic!("kernel thread returned")
    }
}

pub(crate) unsafe fn resume(id: usize) {
    unsafe {
        kern_miri_context_switch(id);
        context::switch_finish_hook();
    }
}

/// The idle loop calls this with interrupts masked after the scheduler
/// has queued each blocked context with its absolute monotonic deadline.
#[cfg(kmiri_program)]
pub(super) fn wait_until(deadline: u128) {
    unsafe {
        kern_miri_timer_set(deadline.try_into().unwrap());
        super::wait_for_interrupt(true);
        super::irq_disable();
    }
}

fn timer(kind: u32, _: u32) {
    assert_eq!(kind, 0);
    unsafe {
        assert!(!kern_miri_irq_is_enabled());
        kern_miri_timer_set(u64::MAX);
        TICKS.fetch_add(1, SeqCst);
        context::switch::tick(&mut CleanLockToken::new());
    }
}

pub fn current_stack_ptr() -> *mut u8 {
    // Kstack::drop only compares addresses. A local is in the active KMiri stack.
    let marker = 0u8;
    core::ptr::without_provenance_mut((&raw const marker).addr())
}
