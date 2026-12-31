use std::mem::{offset_of, size_of};
use syscall::{
    schemev2::{Cqe, CqeOpcode, NewFdFlags, Opcode, Sqe},
    *,
};
// Include the legacy number deliberately to check the transition between calling conventions.
#[allow(deprecated)]
fn main() {
    assert_eq!(size_of::<usize>(), 8);
    macro_rules! fields {
        ($($field:expr),* $(,)?) => {
            $(println!("{}={}", stringify!($field), $field);)*
        }
    }
    fields!(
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
        Opcode::Write as usize,
        SYS_DUP_INTO,
        SYS_FCNTL,
        F_SETFL,
        O_NONBLOCK,
        O_CREAT,
        O_EXCL,
        O_RDWR,
        ENODEV as usize,
        EACCES as usize,
        EAGAIN as usize,
        size_of::<NewFdParams>(),
        offset_of!(NewFdParams, number),
        offset_of!(NewFdParams, flags),
        NewFdFlags::POSITIONED.bits(),
        Opcode::CloseMsg as usize,
        SYS_READ,
        SYS_CALL,
        SYS_FMAP,
        SYS_FUNMAP,
        size_of::<Map>(),
        offset_of!(Map, offset),
        offset_of!(Map, size),
        offset_of!(Map, flags),
        offset_of!(Map, address),
        MapFlags::MAP_FIXED_NOREPLACE.bits(),
        MapFlags::MAP_PRIVATE.bits(),
        MapFlags::PROT_READ.bits(),
        MapFlags::PROT_WRITE.bits(),
        offset_of!(Sqe, opcode),
        offset_of!(Sqe, sqe_flags),
        offset_of!(Sqe, tag),
        offset_of!(Cqe, flags),
        offset_of!(Cqe, extra_raw),
        offset_of!(Cqe, tag),
        Opcode::OpenAt as usize,
        Opcode::Close as usize,
        Opcode::Cancel as usize,
        Opcode::Call as usize,
        CqeOpcode::RespondRegular as usize,
        CqeOpcode::RespondWithFd as usize,
    );
}
