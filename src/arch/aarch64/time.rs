use crate::sync::CleanLockToken;
#[cfg(not(all(miri, feature = "kmiri", not(test))))]
use crate::time::NANOS_PER_SEC;
#[cfg(all(miri, feature = "kmiri", not(test)))]
pub fn monotonic_absolute(_token: &mut CleanLockToken) -> u128 {
    crate::startup::memory::kmiri::time_now()
}

#[cfg(all(miri, feature = "kmiri", not(test)))]
pub fn monotonic_resolution() -> u128 {
    1
}

#[cfg(not(all(miri, feature = "kmiri", not(test))))]
pub fn monotonic_absolute(_token: &mut CleanLockToken) -> u128 {
    //TODO: aarch64 generic timer counter
    let ticks: usize;
    unsafe { core::arch::asm!("mrs {}, cntpct_el0", out(reg) ticks) };
    let freq: usize;
    unsafe { core::arch::asm!("mrs {}, cntfrq_el0", out(reg) freq) };

    ticks as u128 * NANOS_PER_SEC / freq as u128
}

#[cfg(not(all(miri, feature = "kmiri", not(test))))]
pub fn monotonic_resolution() -> u128 {
    let freq: usize;
    unsafe { core::arch::asm!("mrs {}, cntfrq_el0", out(reg) freq) };

    NANOS_PER_SEC / freq as u128
}
