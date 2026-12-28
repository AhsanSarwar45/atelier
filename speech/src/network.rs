//! Takes the network away from this process and from the ffmpeg processes it starts.
use std::io::{Error, Result};

use libc::{sock_filter, sock_fprog, BPF_ABS, BPF_JEQ, BPF_JGE, BPF_JMP, BPF_K, BPF_LD, BPF_RET, BPF_W};

const X86_64: u32 = 0xC000_003E;
/// Calls of the x32 interface have this bit set.
const X32: u32 = 0x4000_0000;

/// Every later request for a socket fails with "permission denied". Call it before starting threads.
pub fn refuse() -> Result<()> {
    let load = |offset: u32| sock_filter { code: (BPF_LD | BPF_W | BPF_ABS) as u16, jt: 0, jf: 0, k: offset };
    let jump = |test: u32, value: u32, jt: u8, jf: u8| sock_filter { code: (BPF_JMP | test | BPF_K) as u16, jt, jf, k: value };
    let answer = |value: u32| sock_filter { code: (BPF_RET | BPF_K) as u16, jt: 0, jf: 0, k: value };
    // In seccomp_data the number of the call is at 0 and the architecture at 4.
    let mut rules = [
        load(4),
        jump(BPF_JEQ, X86_64, 0, 5),
        load(0),
        jump(BPF_JGE, X32, 3, 0),
        jump(BPF_JEQ, libc::SYS_socket as u32, 2, 0),
        // io_uring opens sockets without the socket call.
        jump(BPF_JEQ, libc::SYS_io_uring_setup as u32, 1, 0),
        answer(libc::SECCOMP_RET_ALLOW),
        answer(libc::SECCOMP_RET_ERRNO | libc::EACCES as u32),
    ];
    let program = sock_fprog { len: rules.len() as u16, filter: rules.as_mut_ptr() };
    // SAFETY: `program` and `rules` outlive both calls, and the kernel copies them.
    unsafe {
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
            || libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &program) != 0
        {
            return Err(Error::last_os_error());
        }
    }
    Ok(())
}
