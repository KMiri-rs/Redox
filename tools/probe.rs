use std::mem::{offset_of, size_of};
use syscall::{
    schemev2::{Cqe, Opcode, Sqe},
    *,
};
// Include the legacy number deliberately to check the transition between calling conventions.
#[allow(deprecated)]
fn main() {
    assert_eq!(size_of::<usize>(), 8);
    println!(
        "{:?}",
        [
            SYS_OPENAT_INTO,
            SYS_OPENAT_INTO2,
            SYS_WRITE,
            SYS_CLOSE,
            SYS_CLOCK_GETTIME,
            O_FCNTL_MASK,
            UPPER_FDTBL_TAG,
            EFAULT as usize,
            EBADF as usize,
            ENOSYS as usize,
            GlobalSchemes::Debug as usize,
            size_of::<KernelSchemeInfo>(),
            offset_of!(KernelSchemeInfo, fd),
            size_of::<TimeSpec>(),
            offset_of!(TimeSpec, tv_nsec),
            size_of::<Sqe>(),
            offset_of!(Sqe, args),
            offset_of!(Sqe, caller),
            size_of::<Cqe>(),
            offset_of!(Cqe, result),
            Opcode::Read as usize,
            Opcode::Write as usize
        ]
    );
}
