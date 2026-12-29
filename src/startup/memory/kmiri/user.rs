//! x86-64 bootstrap return and faultable user copies.
use crate::{
    arch::interrupt::{syscall::__inner_syscall_instruction, InterruptStack},
    context,
    memory::{self, ArchIntCtx, GenericPfFlags, VirtualAddress},
    sync::CleanLockToken,
};

#[repr(C)]
#[derive(Default)]
struct Position {
    pc: usize,
    sp: usize,
    tls: usize,
    values: [usize; 4],
}

#[repr(C)]
#[derive(Default)]
struct Entry {
    kind: usize,
    words: [usize; 7],
}

unsafe extern "Rust" {
    fn kern_miri_user_step(ctx: usize, pos: *mut Position, why: *mut Entry);
    fn kern_miri_copy(dst: *mut u8, src: *const u8, len: usize, fault: *mut usize) -> usize;
}

// Stand in for the faulting rep movsb and its exception fixup.
struct CopyFault(bool);
impl ArchIntCtx for CopyFault {
    fn ip(&self) -> usize {
        crate::kernel_executable_offsets::__usercopy_start()
    }
    fn recover_and_efault(&mut self) {
        self.0 = true;
    }
}

pub(crate) unsafe extern "C" fn copy(dst: usize, src: usize, len: usize) -> u8 {
    let mut done = 0;
    while done < len {
        let mut fault = [0usize; 2];
        done += unsafe {
            kern_miri_copy(
                (dst + done) as *mut u8,
                (src + done) as *const u8,
                len - done,
                fault.as_mut_ptr(),
            )
        };
        if done == len {
            break;
        }
        assert_ne!(fault[1] & 1, 0);
        let mut flags = GenericPfFlags::empty();
        flags.set(GenericPfFlags::PRESENT, fault[1] & 2 != 0);
        flags.set(GenericPfFlags::INVOLVED_WRITE, fault[1] & 4 != 0);
        let mut stack = CopyFault(false);
        assert!(
            memory::page_fault_handler(&mut stack, flags, VirtualAddress::new(fault[0])).is_ok()
        );
        if stack.0 {
            return 1;
        }
    }
    0
}

pub(super) fn enter() -> ! {
    let mut token = unsafe { CleanLockToken::new() };
    let (id, stack) = {
        let current = context::current();
        let mut task = current.write(token.token());
        let id = task.debug_id;
        let stack = task.regs_mut().expect("missing bootstrap registers") as *mut InterruptStack;
        (id as usize, stack)
    };
    let mut position = Position::default();
    let mut entry = Entry::default();
    unsafe {
        position.pc = (*stack).instr_pointer();
        position.sp = (*stack).stack_pointer();
        assert_eq!(position.pc, 0x1040);
        println!("Redox bootstrap OK");
        loop {
            kern_miri_user_step(id, &mut position, &mut entry);
            (*stack).set_instr_pointer(position.pc);
            (*stack).set_stack_pointer(position.sp);
            match entry.kind {
                0 => {
                    let [nr, a, b, c, d, e, f] = entry.words;
                    let regs = &mut (*stack).scratch;
                    (
                        regs.rax, regs.rdi, regs.rsi, regs.rdx, regs.r10, regs.r8, regs.r9,
                    ) = (nr, a, b, c, d, e, f);
                    __inner_syscall_instruction(stack);
                    position.values[0] = (*stack).scratch.rax;
                    if nr == 0xffff {
                        assert_eq!(position.values[0], (-38isize) as usize);
                        println!("Redox user syscalls OK");
                        #[cfg(kmiri_program)]
                        crate::syscall::process::exit_this_context(None, &mut token);
                        #[cfg(not(kmiri_program))]
                        super::kern_miri_power_off(0)
                    }
                }
                1 => {
                    let mut flags = GenericPfFlags::USER_NOT_SUPERVISOR;
                    flags.set(GenericPfFlags::INVOLVED_WRITE, entry.words[1] != 0);
                    flags.set(GenericPfFlags::PRESENT, entry.words[2] != 0);
                    assert!(memory::page_fault_handler(
                        &mut *stack,
                        flags,
                        VirtualAddress::new(entry.words[0])
                    )
                    .is_ok());
                }
                kind => panic!("unsupported user event {kind}"),
            }
        }
    }
}

#[cfg(kmiri_program)]
pub(super) fn register() {
    kmiri_user::start(redox_console::main);
}

#[cfg(kmiri_program)]
pub(crate) fn observe_exit(token: &mut CleanLockToken) {
    use core::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    static BASELINE: AtomicUsize = AtomicUsize::new(0);
    let task = {
        let contexts = context::contexts(token.downgrade());
        assert_eq!(contexts.len(), 2);
        contexts
            .iter()
            .find(|task| !context::is_current(&task.0))
            .unwrap()
            .clone()
    };
    {
        let child = task.0.read(token.token());
        assert!(matches!(child.status, context::Status::Dead { excp: None }));
        assert!(!child.running);
        assert!(child.queue_key.is_none());
        assert!(child.wake.is_none());
        println!("Redox task {} exited normally", child.debug_id);
        assert!(child.addr_space().is_err());
    }
    assert!(context::contexts_mut(token.downgrade()).remove(&task));
    let weak = alloc::sync::Arc::downgrade(&task.0);
    drop(task);
    assert!(weak.upgrade().is_none());
    assert_eq!(context::contexts(token.downgrade()).len(), 1);
    let queues = &crate::percpu::PercpuBlock::current().switch_internals;
    assert!(queues.local_wakeup_list.borrow().is_empty());
    assert!(queues
        .ipi_context_wakeup_list
        .lock(token.token())
        .is_empty());
    assert_eq!(context::get_contexts_stats(token)[1], 0);
    let used = memory::used_frames();
    println!("Redox frames after exit: {used}");
    assert_ne!(used, 0);
    let baseline = BASELINE.swap(used, SeqCst);
    if baseline == 0 {
        let next = context::spawn(true, None, crate::startup::userspace_init, token).unwrap();
        next.write(token.token()).status = context::Status::Runnable;
        context::wakeup_context(&next, None, &mut token.downgrade());
        return;
    }
    assert_eq!(used, baseline);
    println!("Redox program exit OK");
    unsafe { super::kern_miri_power_off(0) }
}
