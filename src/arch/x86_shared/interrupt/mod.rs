//! Interrupt instructions

pub mod exception;
pub mod ipi;
pub mod irq;
pub mod trace;

pub use super::idt::{available_irqs_iter, is_reserved, set_reserved};

/// Clear interrupts
#[inline(always)]
pub unsafe fn disable() {
    unsafe {
        #[cfg(all(miri, feature = "kmiri", not(test)))]
        kern_miri_irq_disable();
        #[cfg(not(all(miri, feature = "kmiri", not(test))))]
        core::arch::asm!("cli", options(nomem, nostack));
    }
}

/// Set interrupts and halt
/// This will atomically wait for the next interrupt
/// Performing enable followed by halt is not guaranteed to be atomic, use this instead!
#[inline(always)]
pub unsafe fn enable_and_halt() {
    unsafe {
        #[cfg(all(miri, feature = "kmiri", not(test)))]
        kern_miri_wait_for_interrupt(true);
        #[cfg(not(all(miri, feature = "kmiri", not(test))))]
        core::arch::asm!("sti; hlt", options(nomem, nostack));
    }
}

/// Set interrupts and nop
/// This will enable interrupts and allow the IF flag to be processed
/// Simply enabling interrupts does not guarantee that they will trigger, use this instead!
#[inline(always)]
pub unsafe fn enable_and_nop() {
    unsafe {
        #[cfg(all(miri, feature = "kmiri", not(test)))]
        kern_miri_irq_enable();
        #[cfg(not(all(miri, feature = "kmiri", not(test))))]
        core::arch::asm!("sti; nop", options(nomem, nostack));
    }
}

/// Halt instruction
#[inline(always)]
pub unsafe fn halt() {
    unsafe {
        #[cfg(all(miri, feature = "kmiri", not(test)))]
        kern_miri_wait_for_interrupt(false);
        #[cfg(not(all(miri, feature = "kmiri", not(test))))]
        core::arch::asm!("hlt", options(nomem, nostack));
    }
}

#[cfg(all(miri, feature = "kmiri", not(test)))]
unsafe extern "Rust" {
    fn kern_miri_irq_disable();
    fn kern_miri_irq_enable();
    fn kern_miri_wait_for_interrupt(enable: bool);
}
