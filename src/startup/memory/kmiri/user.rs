//! Bootstrap return and faultable user copies.
use crate::{
    arch::interrupt::InterruptStack,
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
    #[cfg(kmiri_program)]
    fn kern_miri_user_end(ctx: usize);
    #[cfg(kmiri_program)]
    fn kern_miri_user_thread(parent: usize, child: usize);
    #[cfg(kmiri_program)]
    fn kern_miri_user_fork(parent: usize, child: usize);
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
        #[cfg(kmiri_program)]
        let client = redox_console::paired()
            && if redox_console::library_fork() {
                position.pc != 0x1040
            } else {
                position.pc == redox_console::CLIENT_PC
            };
        #[cfg(not(kmiri_program))]
        let client = false;
        if !client {
            assert_eq!(position.pc, 0x1040);
        }
        println!("Redox bootstrap OK");
        loop {
            kern_miri_user_step(id, &mut position, &mut entry);
            (*stack).set_instr_pointer(position.pc);
            (*stack).set_stack_pointer(position.sp);
            match entry.kind {
                0 => {
                    let nr = entry.words[0];
                    // Bootstrap service request, not a Redox syscall number.
                    #[cfg(kmiri_program)]
                    if redox_console::threaded() && (0xfffa..=0xfffc).contains(&nr) {
                        let result = match nr {
                            0xfffc => start_thread(id, &position, &mut token),
                            0xfffb => wait_child(entry.words[1], entry.words[2], &mut token),
                            0xfffa => {
                                let mut children = CHILDREN.lock();
                                let (_, _, status) = children.iter_mut()
                                    .find(|(pid, _, _)| *pid == id).expect("unknown child exit");
                                *status = Some((entry.words[1] & 255) << 8);
                                drop(children);
                                println!("Redox child {id} exited status={}", entry.words[1]);
                                kern_miri_user_end(id);
                                crate::syscall::process::exit_this_context(None, &mut token);
                            }
                            _ => unreachable!(),
                        };
                        position.values[0] = syscall::Error::mux(result);
                        continue;
                    }
                    #[cfg(kmiri_program)]
                    if nr == 0xfffd && redox_console::library_fork() && (!client || redox_console::threaded()) {
                        position.values[0] = syscall::Error::mux(fork_task(id, &position, &mut token));
                        continue;
                    }
                    position.values[0] = crate::arch::dispatch_user_call(stack, entry.words);
                    #[cfg(kmiri_program)]
                    if nr == 0xfffe
                        && redox_console::paired()
                        && !redox_console::library_fork()
                        && !client
                    {
                        assert_eq!(position.values[0], (-38isize) as usize);
                        for index in 0..redox_console::client_count() {
                            start_client(index + 1 == redox_console::client_count(), &mut token);
                        }
                    }
                    if nr == 0xffff {
                        assert_eq!(position.values[0], (-38isize) as usize);
                        println!("Redox user syscalls OK");
                        #[cfg(kmiri_program)]
                        if redox_console::threaded() { kern_miri_user_end(id); }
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
    if redox_console::paired() && !redox_console::library_fork() {
        kmiri_user::executable(redox_console::client, redox_console::CLIENT_PC);
    }
    kmiri_user::start(redox_console::main);
}

// A successful wait consumes one child. Context memory is released by
// observe_exit once the scheduler has switched off the departing stack.
#[cfg(kmiri_program)]
static CHILDREN: spin::Mutex<alloc::vec::Vec<(usize, usize, Option<usize>)>> =
    spin::Mutex::new(alloc::vec::Vec::new());

#[cfg(kmiri_program)]
fn process_id(token: &mut CleanLockToken) -> usize {
    let current = context::current();
    let task = current.read(token.token());
    if task.pid == 0 { task.debug_id as usize } else { task.pid }
}

#[cfg(kmiri_program)]
fn wait_child(pid: usize, flags: usize, token: &mut CleanLockToken) -> syscall::Result<usize> {
    let owner = process_id(token);
    loop {
        {
            let mut children = CHILDREN.lock();
            let i = children.iter().position(|&(p, parent, _)| p == pid && parent == owner)
                .ok_or(syscall::Error::new(syscall::ECHILD))?;
            if let Some(status) = children[i].2 {
                children.swap_remove(i);
                println!("Redox waitpid reaped {pid}");
                return Ok(pid | (status << 32));
            }
            if flags != 0 {
                return Ok(0);
            }
        }
        context::switch(token);
    }
}

#[cfg(kmiri_program)]
fn start_thread(id: usize, pos: &Position, token: &mut CleanLockToken) -> syscall::Result<usize> {
    extern "C" fn resume_worker() {}
    let owner = process_id(token);
    let (space, files, uid, gid) = {
        let current = context::current();
        let task = current.read(token.token());
        (task.addr_space()?.clone(), task.files.clone(), task.euid, task.egid)
    };
    let worker = context::spawn(true, None, resume_worker, token)?;
    let (tid, empty) = {
        let mut guard = worker.write(token.token());
        let (task, mut inner) = guard.token_split();
        let old = task.set_addr_space(Some((space, inner.token())));
        task.files = files;
        task.euid = uid;
        task.egid = gid;
        task.pid = owner;
        let regs = task.regs_mut().unwrap();
        regs.set_instr_pointer(pos.pc);
        regs.set_stack_pointer(pos.sp);
        task.status = context::Status::Runnable;
        (task.debug_id as usize, old)
    };
    drop(empty);
    unsafe { kern_miri_user_thread(id, tid) };
    context::wakeup_context(&worker, None, &mut token.downgrade());
    println!("Redox worker {tid} in process {owner}");
    Ok(tid)
}

// Bootstrap process service. The child resumes at the
// caller's post-call label with a zero result, not at a registered program.
#[cfg(kmiri_program)]
fn fork_task(parent_id: usize, pos: &Position, token: &mut CleanLockToken) -> syscall::Result<usize> {
    extern "C" fn resume_child() {}

    let (space, files, uid, gid) = {
        let current = context::current();
        let mut guard = current.read(token.token());
        let (parent, mut inner) = guard.token_split();
        let files = parent.files.read(inner.token()).try_clone()?;
        (
            parent.addr_space()?.clone(),
            files,
            parent.euid,
            parent.egid,
        )
    };
    let copy = space.try_clone(token)?;
    let child = context::spawn(true, None, resume_child, token)?;
    let (pid, empty) = {
        let mut guard = child.write(token.token());
        let (task, mut inner) = guard.token_split();
        let old = task.set_addr_space(Some((copy, inner.token())));
        *task.files.write(inner.token()) = files;
        task.euid = uid;
        task.egid = gid;
        task.pid = task.debug_id as usize;
        let regs = task.regs_mut().unwrap();
        regs.set_instr_pointer(pos.pc);
        regs.set_stack_pointer(pos.sp);
        task.status = context::Status::Runnable;
        (task.pid, old)
    };
    drop(empty);
    if redox_console::threaded() {
        let owner = process_id(token);
        CHILDREN.lock().push((pid, owner, None));
    }
    unsafe { kern_miri_user_fork(parent_id, pid) };
    context::wakeup_context(&child, None, &mut token.downgrade());
    println!("Redox fork child runnable pid={pid}");
    Ok(pid)
}

#[cfg(kmiri_program)]
fn start_client(last: bool, token: &mut CleanLockToken) {
    use crate::scheme::FileHandle;
    extern "C" fn client_init() {
        let mut token = unsafe { CleanLockToken::new() };
        // Only the initial server owns the scheme creation capability.
        crate::syscall::process::map_bootstrap_pages(1, &mut token);
        crate::syscall::usercopy::UserSliceWo::new(0x1000, 1)
            .unwrap()
            .copy_from_slice(&[0])
            .unwrap();
        let current = context::current();
        let mut guard = current.write(token.token());
        let regs = guard.regs_mut().unwrap();
        regs.init();
        regs.set_instr_pointer(redox_console::CLIENT_PC);
    }

    // Pipe endpoints inherit shared descriptions in separate file tables.
    let root = FileHandle::from(2);
    let mut capabilities = alloc::vec::Vec::new();
    let (file, inherited) = {
        let current = context::current();
        let mut guard = current.read(token.token());
        let (server, mut inner) = guard.token_split();
        if redox_console::pipe_case() {
            let files = server.files.read(inner.token()).try_clone().unwrap();
            (None, Some(files))
        } else {
            // The libc client obtains its own binary file table via proc.
            // Only these roots cross the boundary, never the scheme manager.
            if redox_console::ORIGINAL_LIBC {
                for scheme in [syscall::GlobalSchemes::Proc, syscall::GlobalSchemes::Debug] {
                    let id = FileHandle::from(syscall::UPPER_FDTBL_TAG | scheme as usize);
                    capabilities.push((id, server.get_file(id, &mut inner.token()).unwrap()));
                }
            }
            let file = if last {
                server.remove_file(root, &mut inner.token())
            } else {
                server.get_file(root, &mut inner.token())
            };
            (Some(file.unwrap()), None)
        }
    };
    let client = context::spawn(true, None, client_init, token).unwrap();
    {
        let mut guard = client.write(token.token());
        let (task, mut inner) = guard.token_split();
        if let Some(files) = inherited {
            *task.files.write(inner.token()) = files;
        } else {
            task.files.write(inner.token()).resize(0, 64).unwrap();
            if !capabilities.is_empty() {
                task.files
                    .write(inner.token())
                    .resize(syscall::UPPER_FDTBL_TAG, 64)
                    .unwrap();
                for (id, cap) in capabilities {
                    task.insert_file(id, cap, &mut inner.token()).unwrap();
                }
            }
            task.insert_file(root, file.unwrap(), &mut inner.token())
                .unwrap();
        }
        #[cfg(kmiri_service)]
        if redox_console::client_count() == 2 {
            task.euid = if last { 1001 } else { 1000 };
            task.egid = task.euid;
        }
        task.status = context::Status::Runnable;
    }
    context::wakeup_context(&client, None, &mut token.downgrade());
    if redox_console::pipe_case() {
        println!("Redox pipe child runnable");
    } else {
        println!("Redox scheme client runnable");
    }
}

#[cfg(kmiri_program)]
pub(crate) fn observe_exit(token: &mut CleanLockToken) {
    use core::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    static BASELINE: AtomicUsize = AtomicUsize::new(0);
    if redox_console::threaded() {
        let tasks: alloc::vec::Vec<_> = context::contexts(token.downgrade()).iter()
            .filter(|t| !context::is_current(&t.0)).cloned().collect();
        let deadline = tasks.iter().filter_map(|t| t.0.read(token.token()).wake).min();
        drop(tasks);
        if let Some(deadline) = deadline {
            super::schedule::wait_until(deadline);
            return;
        }
        assert!(CHILDREN.lock().is_empty());
    }
    let tasks = 1 + redox_console::client_count();
    for remaining in (1..=tasks).rev() {
        let task = {
            let contexts = context::contexts(token.downgrade());
            assert_eq!(contexts.len(), remaining + 1);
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
    }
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

// User-flow locals are private to the interpreter. Never allocate them from
// the kernel heap. Buffers visible to Redox still have to use user mappings.
#[cfg(kmiri_program)]
unsafe extern "Rust" {
    pub(crate) fn kern_miri_u_active() -> bool;
    pub(crate) fn kern_miri_u_alloc(size: usize, align: usize) -> *mut u8;
    pub(crate) fn kern_miri_u_dealloc(ptr: *mut u8, size: usize, align: usize);
}

#[cfg(kmiri_program)]
pub(crate) use {
    kern_miri_u_active as active, kern_miri_u_alloc as alloc, kern_miri_u_dealloc as dealloc,
};
