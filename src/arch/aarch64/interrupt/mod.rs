//! Interrupt instructions

#[cfg(not(all(miri, feature = "kmiri", not(test))))]
use core::arch::asm;

#[macro_use]
pub mod handler;

pub mod exception;
pub mod irq;
pub mod syscall;
pub mod trace;

pub use self::handler::InterruptStack;

/// Clear interrupts
#[inline(always)]
pub unsafe fn disable() {
    unsafe {
        #[cfg(all(miri, feature = "kmiri", not(test)))]
        crate::startup::memory::kmiri::irq_disable();
        #[cfg(not(all(miri, feature = "kmiri", not(test))))]
        asm!("msr daifset, #2");
    }
}

/// Set interrupts and halt
/// This will atomically wait for the next interrupt
/// Performing enable followed by halt is not guaranteed to be atomic, use this instead!
#[inline(always)]
pub unsafe fn enable_and_halt() {
    unsafe {
        #[cfg(all(miri, feature = "kmiri", not(test)))]
        crate::startup::memory::kmiri::wait_for_interrupt(true);
        #[cfg(not(all(miri, feature = "kmiri", not(test))))]
        asm!("wfi", "msr daifclr, #2", "nop");
    }
}

/// Set interrupts and nop
/// This will enable interrupts and allow the IF flag to be processed
/// Simply enabling interrupts does not gurantee that they will trigger, use this instead!
#[inline(always)]
pub unsafe fn enable_and_nop() {
    unsafe {
        #[cfg(all(miri, feature = "kmiri", not(test)))]
        crate::startup::memory::kmiri::irq_enable();
        #[cfg(not(all(miri, feature = "kmiri", not(test))))]
        asm!("msr daifclr, #2", "nop");
    }
}

/// Halt instruction
#[inline(always)]
pub unsafe fn halt() {
    unsafe {
        #[cfg(all(miri, feature = "kmiri", not(test)))]
        crate::startup::memory::kmiri::wait_for_interrupt(false);
        #[cfg(not(all(miri, feature = "kmiri", not(test))))]
        asm!("wfi");
    }
}
