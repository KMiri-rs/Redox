pub use crate::arch::x86_shared::*;

pub mod alternative;

#[macro_use]
pub mod macros;

/// Constants like memory locations
pub mod consts;

/// Interrupt instructions
#[macro_use]
pub mod interrupt;

/// Miscellaneous processor features
pub mod misc;

pub(super) mod cache_info;

// TODO: Maybe support rewriting relocations (using LD's --emit-relocs) when working with entire
// functions?
#[cfg(all(miri, feature = "kmiri", not(test)))]
pub(crate) use crate::startup::memory::kmiri::user::copy as arch_copy_to_user;
#[cfg(not(all(miri, feature = "kmiri", not(test))))]
#[unsafe(naked)]
pub unsafe extern "C" fn arch_copy_to_user(dst: usize, src: usize, len: usize) -> u8 {
    // TODO: spectre_v1

    core::arch::naked_asm!(
        ".global __usercopy_start
        __usercopy_start:",
        alternative!(
            feature: "smap",
            then: ["
            xor eax, eax
            mov rcx, rdx
            stac
            rep movsb
            clac
            ret
        "],
            default: ["
            xor eax, eax
            mov rcx, rdx
            rep movsb
            ret
        "]
        ),
        ".global __usercopy_end
        __usercopy_end:"
    );
}
pub(crate) use arch_copy_to_user as arch_copy_from_user;

pub use alternative::kfx_size;

#[cfg(all(miri, feature = "kmiri", not(test)))]
pub(crate) unsafe fn dispatch_user_call(
    stack: *mut interrupt::InterruptStack,
    words: [usize; 7],
) -> usize {
    unsafe {
        let [nr, a, b, c, d, e, f] = words;
        let regs = &mut (*stack).scratch;
        (
            regs.rax, regs.rdi, regs.rsi, regs.rdx, regs.r10, regs.r8, regs.r9,
        ) = (nr, a, b, c, d, e, f);
        interrupt::syscall::__inner_syscall_instruction(stack);
        (*stack).scratch.rax
    }
}
