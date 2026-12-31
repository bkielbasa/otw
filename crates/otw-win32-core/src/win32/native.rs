//! Machine code for the KERNEL32 calls 64-bit programs make most: thread
//! local storage, the last error, critical sections, slim reader/writer
//! locks and WaitOnAddress. Bound in place of the import's system call,
//! they run in the program without entering the subsystem, as on Windows;
//! what they cannot finish alone (a lock another thread holds, a wake-up
//! someone waits for) goes on to the import's system call, a `jmp` at the
//! end of the code whose displacement is filled in where it is placed.
//!
//! What they share with the subsystem (sync.rs, mod.rs):
//! - the TEB (GS) holds the thread id at 0x48, the last error at 0x68 and
//!   the 64 TLS slots at 0x1480, as on Windows;
//! - a critical section holds its recursion count at +8, its owner's
//!   thread id at +12 and the number of threads the subsystem has waiting
//!   for it in the low half of LockSemaphore (+24; +16 in 32-bit ones);
//! - a slim reader/writer lock's first 32 bits hold an exclusive owner
//!   (bit 0), waiters in the subsystem (bit 1) and readers (from bit 2, 4
//!   each). Only the subsystem, under its lock, changes bit 1; code here
//!   takes the system call whenever it is set;
//! - the PEB holds the clock QueryPerformanceCounter reads (`PEB_CLOCK`),
//!   when the kernel publishes one.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub use crate::kernel::syscall::Native;
use crate::kernel::thunk::Width;

/// TEB offsets.
pub const TEB_THREAD_ID: u32 = 0x48;
pub const TEB_LAST_ERROR: u32 = 0x68;
pub const TEB_TLS_SLOTS: u32 = 0x1480;
pub const TLS_SLOTS: u32 = 64;

/// The clock in the PEB (from `PEB_CLOCK`): the time-stamp counter at
/// the kernel's start, its ticks per microsecond (0: no clock published,
/// the system call answers) and the microsecond (of the kernel's clock)
/// the counter starts from: the machine's start (`clock::boot`), the same
/// for every process, as the subsystem's own counter. (The C runtime's
/// locale lock follows, at 0xC40: `ucrt::locale_lock`.)
pub const PEB_CLOCK: u32 = 0xC00;

/// Critical section fields (see above).
pub const CS_RECURSION: u32 = 8;
pub const CS_OWNER: u32 = 12;
/// Where a critical section counts its waiters.
pub const fn cs_waiters(ptr_size: u32) -> u32 {
    if ptr_size == 8 { 24 } else { 16 }
}

/// Slim reader/writer lock bits.
pub const SRW_EXCLUSIVE: u32 = 1;
pub const SRW_WAITERS: u32 = 2;
pub const SRW_READER: u32 = 4;

const GET_LAST_ERROR: &[u8] = &[
    0x65, 0x8B, 0x04, 0x25, 0x68, 0x00, 0x00, 0x00, // mov eax, gs:[0x68]
    0xC3, // ret
];

const SET_LAST_ERROR: &[u8] = &[
    0x65, 0x89, 0x0C, 0x25, 0x68, 0x00, 0x00, 0x00, // mov gs:[0x68], ecx
    0xC3, // ret
];

const CURRENT_THREAD_ID: &[u8] = &[
    0x65, 0x8B, 0x04, 0x25, 0x48, 0x00, 0x00, 0x00, // mov eax, gs:[0x48]
    0xC3, // ret
];

const CURRENT_THREAD: &[u8] = &[
    0x48, 0xC7, 0xC0, 0xFE, 0xFF, 0xFF, 0xFF, // mov rax, -2
    0xC3, // ret
];

const CURRENT_PROCESS: &[u8] = &[
    0x48, 0xC7, 0xC0, 0xFF, 0xFF, 0xFF, 0xFF, // mov rax, -1
    0xC3, // ret
];

/// GetProcessHeap: the one heap's handle (kernel32's, 0x500001). Rust
/// programs ask before every allocation.
const PROCESS_HEAP: &[u8] = &[
    0xB8, 0x01, 0x00, 0x50, 0x00, // mov eax, 0x500001
    0xC3, // ret
];

const TLS_GET: &[u8] = &[
    0x89, 0xC9, // mov ecx, ecx
    0x83, 0xF9, 0x40, // cmp ecx, 64
    0x73, 0x16, // jae bad
    0x65, 0x48, 0x8B, 0x04, 0xCD, 0x80, 0x14, 0x00, 0x00, // mov rax, gs:[rcx*8+0x1480]
    0x65, 0xC7, 0x04, 0x25, 0x68, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // mov dword gs:[0x68], 0
    0xC3, // ret
    0x65, 0xC7, 0x04, 0x25, 0x68, 0x00, 0x00, 0x00, 0x57, 0x00, 0x00, 0x00, // bad: mov dword gs:[0x68], 87
    0x31, 0xC0, // xor eax, eax
    0xC3, // ret
];

/// FlsGetValue2(index) (Windows 11 24H2): FlsGetValue that leaves the
/// last error as it is, a bad index giving NULL.
const FLS_GET2: &[u8] = &[
    0x89, 0xC9, // mov ecx, ecx
    0x83, 0xF9, 0x40, // cmp ecx, 64
    0x73, 0x0A, // jae bad
    0x65, 0x48, 0x8B, 0x04, 0xCD, 0x80, 0x14, 0x00, 0x00, // mov rax, gs:[rcx*8+0x1480]
    0xC3, // ret
    0x31, 0xC0, // bad: xor eax, eax
    0xC3, // ret
];

const TLS_SET: &[u8] = &[
    0x89, 0xC9, // mov ecx, ecx
    0x83, 0xF9, 0x40, // cmp ecx, 64
    0x73, 0x0F, // jae bad
    0x65, 0x48, 0x89, 0x14, 0xCD, 0x80, 0x14, 0x00, 0x00, // mov gs:[rcx*8+0x1480], rdx
    0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax, 1
    0xC3, // ret
    0x65, 0xC7, 0x04, 0x25, 0x68, 0x00, 0x00, 0x00, 0x57, 0x00, 0x00, 0x00, // bad: mov dword gs:[0x68], 87
    0x31, 0xC0, // xor eax, eax
    0xC3, // ret
];

/// Take the section (owner 0 to this thread, recursion 1) or count one
/// more recursion; spin a while for another owner, then wait in the
/// subsystem.
pub(super) const ENTER_CRITICAL_SECTION: &[u8] = &[
    0x65, 0x8B, 0x14, 0x25, 0x48, 0x00, 0x00, 0x00, // mov edx, gs:[0x48]
    0x41, 0xB8, 0x00, 0x01, 0x00, 0x00, // mov r8d, 256
    0x31, 0xC0, // again: xor eax, eax
    0xF0, 0x0F, 0xB1, 0x51, 0x0C, // lock cmpxchg [rcx+12], edx
    0x74, 0x13, // je taken
    0x39, 0xD0, // cmp eax, edx
    0x74, 0x17, // je mine
    0xF3, 0x90, // spin: pause
    0x41, 0xFF, 0xC8, // dec r8d
    0x74, 0x14, // jz slow
    0x83, 0x79, 0x0C, 0x00, // cmp dword [rcx+12], 0
    0x75, 0xF3, // jne spin
    0xEB, 0xE4, // jmp again
    0xC7, 0x41, 0x08, 0x01, 0x00, 0x00, 0x00, // taken: mov dword [rcx+8], 1
    0xC3, // ret
    0xFF, 0x41, 0x08, // mine: inc dword [rcx+8]
    0xC3, // ret
    0xE9, 0x00, 0x00, 0x00, 0x00, // slow: jmp EnterCriticalSection
];

/// Count a recursion down; at zero give the section up and, when the
/// subsystem has threads waiting for it, have it wake one.
pub(super) const LEAVE_CRITICAL_SECTION: &[u8] = &[
    0x65, 0x8B, 0x14, 0x25, 0x48, 0x00, 0x00, 0x00, // mov edx, gs:[0x48]
    0x39, 0x51, 0x0C, // cmp [rcx+12], edx
    0x75, 0x10, // jne done
    0xFF, 0x49, 0x08, // dec dword [rcx+8]
    0x75, 0x0B, // jnz done
    0x31, 0xC0, // xor eax, eax
    0x87, 0x41, 0x0C, // xchg [rcx+12], eax
    0x83, 0x79, 0x18, 0x00, // cmp dword [rcx+24], 0
    0x75, 0x01, // jne slow
    0xC3, // done: ret
    0xE9, 0x00, 0x00, 0x00, 0x00, // slow: jmp LeaveCriticalSection
];

const TRY_ENTER_CRITICAL_SECTION: &[u8] = &[
    0x65, 0x8B, 0x14, 0x25, 0x48, 0x00, 0x00, 0x00, // mov edx, gs:[0x48]
    0x31, 0xC0, // xor eax, eax
    0xF0, 0x0F, 0xB1, 0x51, 0x0C, // lock cmpxchg [rcx+12], edx
    0x74, 0x07, // je taken
    0x39, 0xD0, // cmp eax, edx
    0x74, 0x10, // je mine
    0x31, 0xC0, // xor eax, eax
    0xC3, // ret
    0xC7, 0x41, 0x08, 0x01, 0x00, 0x00, 0x00, // taken: mov dword [rcx+8], 1
    0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax, 1
    0xC3, // ret
    0xFF, 0x41, 0x08, // mine: inc dword [rcx+8]
    0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax, 1
    0xC3, // ret
];

const SRW_ACQUIRE_EXCLUSIVE: &[u8] = &[
    0x41, 0xB8, 0x00, 0x01, 0x00, 0x00, // mov r8d, 256
    0xBA, 0x01, 0x00, 0x00, 0x00, // mov edx, 1
    0x31, 0xC0, // again: xor eax, eax
    0xF0, 0x0F, 0xB1, 0x11, // lock cmpxchg [rcx], edx
    0x74, 0x0E, // je done
    0xF3, 0x90, // spin: pause
    0x41, 0xFF, 0xC8, // dec r8d
    0x74, 0x08, // jz slow
    0x83, 0x39, 0x00, // cmp dword [rcx], 0
    0x75, 0xF4, // jne spin
    0xEB, 0xEA, // jmp again
    0xC3, // done: ret
    0xE9, 0x00, 0x00, 0x00, 0x00, // slow: jmp AcquireSRWLockExclusive
];

const SRW_ACQUIRE_SHARED: &[u8] = &[
    0x41, 0xB8, 0x00, 0x01, 0x00, 0x00, // mov r8d, 256
    0x8B, 0x01, // again: mov eax, [rcx]
    0xA9, 0x03, 0x00, 0x00, 0x00, // test eax, 3
    0x75, 0x0A, // jnz spin
    0x8D, 0x50, 0x04, // lea edx, [rax+4]
    0xF0, 0x0F, 0xB1, 0x11, // lock cmpxchg [rcx], edx
    0x75, 0xEE, // jne again
    0xC3, // ret
    0xF3, 0x90, // spin: pause
    0x41, 0xFF, 0xC8, // dec r8d
    0x75, 0xE6, // jnz again
    0xE9, 0x00, 0x00, 0x00, 0x00, // jmp AcquireSRWLockShared
];

const SRW_RELEASE_EXCLUSIVE: &[u8] = &[
    0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax, 1
    0x31, 0xD2, // xor edx, edx
    0xF0, 0x0F, 0xB1, 0x11, // lock cmpxchg [rcx], edx
    0x75, 0x01, // jne slow
    0xC3, // ret
    0xE9, 0x00, 0x00, 0x00, 0x00, // slow: jmp ReleaseSRWLockExclusive
];

const SRW_RELEASE_SHARED: &[u8] = &[
    0x8B, 0x01, // again: mov eax, [rcx]
    0xA9, 0x02, 0x00, 0x00, 0x00, // test eax, 2
    0x75, 0x0A, // jnz slow
    0x8D, 0x50, 0xFC, // lea edx, [rax-4]
    0xF0, 0x0F, 0xB1, 0x11, // lock cmpxchg [rcx], edx
    0x75, 0xEE, // jne again
    0xC3, // ret
    0xE9, 0x00, 0x00, 0x00, 0x00, // slow: jmp ReleaseSRWLockShared
];

const SRW_TRY_EXCLUSIVE: &[u8] = &[
    0xBA, 0x01, 0x00, 0x00, 0x00, // mov edx, 1
    0x31, 0xC0, // xor eax, eax
    0xF0, 0x0F, 0xB1, 0x11, // lock cmpxchg [rcx], edx
    0x0F, 0x94, 0xC0, // sete al
    0x0F, 0xB6, 0xC0, // movzx eax, al
    0xC3, // ret
];

const SRW_TRY_SHARED: &[u8] = &[
    0x8B, 0x01, // again: mov eax, [rcx]
    0xA9, 0x03, 0x00, 0x00, 0x00, // test eax, 3
    0x75, 0x0F, // jnz no
    0x8D, 0x50, 0x04, // lea edx, [rax+4]
    0xF0, 0x0F, 0xB1, 0x11, // lock cmpxchg [rcx], edx
    0x75, 0xEE, // jne again
    0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax, 1
    0xC3, // ret
    0x31, 0xC0, // no: xor eax, eax
    0xC3, // ret
];

/// WaitOnAddress(address, compare, size, timeout): a value that already
/// differs returns TRUE at once; else the subsystem waits.
const WAIT_ON_ADDRESS: &[u8] = &[
    0x49, 0x83, 0xF8, 0x04, // cmp r8, 4
    0x74, 0x24, // je four
    0x49, 0x83, 0xF8, 0x08, // cmp r8, 8
    0x74, 0x26, // je eight
    0x49, 0x83, 0xF8, 0x01, // cmp r8, 1
    0x74, 0x10, // je one
    0x49, 0x83, 0xF8, 0x02, // cmp r8, 2
    0x75, 0x2A, // jne slow
    0x66, 0x8B, 0x01, // mov ax, [rcx]
    0x66, 0x3B, 0x02, // cmp ax, [rdx]
    0x75, 0x1C, // jne differs
    0xEB, 0x20, // jmp slow
    0x8A, 0x01, // one: mov al, [rcx]
    0x3A, 0x02, // cmp al, [rdx]
    0x75, 0x14, // jne differs
    0xEB, 0x18, // jmp slow
    0x8B, 0x01, // four: mov eax, [rcx]
    0x3B, 0x02, // cmp eax, [rdx]
    0x75, 0x0C, // jne differs
    0xEB, 0x10, // jmp slow
    0x48, 0x8B, 0x01, // eight: mov rax, [rcx]
    0x48, 0x3B, 0x02, // cmp rax, [rdx]
    0x75, 0x02, // jne differs
    0xEB, 0x06, // jmp slow
    0xB8, 0x01, 0x00, 0x00, 0x00, // differs: mov eax, 1
    0xC3, // ret
    0xE9, 0x00, 0x00, 0x00, 0x00, // slow: jmp WaitOnAddress
];

/// QueryPerformanceCounter(&count): microseconds since the clock's origin
/// (the machine's start), from the time-stamp counter and the clock in the
/// PEB.
const QUERY_PERFORMANCE_COUNTER: &[u8] = &[
    0x65, 0x4C, 0x8B, 0x04, 0x25, 0x60, 0x00, 0x00, 0x00, // mov r8, gs:[0x60] (the PEB)
    0x4D, 0x8B, 0x88, 0x08, 0x0C, 0x00, 0x00, // mov r9, [r8+0xC08] (ticks per microsecond)
    0x4D, 0x85, 0xC9, // test r9, r9
    0x74, 0x25, // jz slow
    0x0F, 0x31, // rdtsc
    0x48, 0xC1, 0xE2, 0x20, // shl rdx, 32
    0x48, 0x09, 0xD0, // or rax, rdx
    0x49, 0x2B, 0x80, 0x00, 0x0C, 0x00, 0x00, // sub rax, [r8+0xC00] (counter at the start)
    0x31, 0xD2, // xor edx, edx
    0x49, 0xF7, 0xF1, // div r9
    0x49, 0x2B, 0x80, 0x10, 0x0C, 0x00, 0x00, // sub rax, [r8+0xC10] (the origin)
    0x48, 0x89, 0x01, // mov [rcx], rax
    0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax, 1
    0xC3, // ret
    0xE9, 0x00, 0x00, 0x00, 0x00, // slow: jmp QueryPerformanceCounter
];

/// QueryPerformanceFrequency(&frequency): microseconds.
const QUERY_PERFORMANCE_FREQUENCY: &[u8] = &[
    0x48, 0xC7, 0x01, 0x40, 0x42, 0x0F, 0x00, // mov qword [rcx], 1000000
    0xB8, 0x01, 0x00, 0x00, 0x00, // mov eax, 1
    0xC3, // ret
];

/// BaseThreadInitThunk(initial thread, routine, parameter): where every
/// thread of Windows starts (from RtlUserThreadStart). It calls the
/// routine with its parameter and ends the thread with what it returns:
/// its system call (`nt6::win10::thread_returned`) is ExitThread with the
/// code first. Code, as on Windows, so that a program can hook it
/// (Firefox's DLL blocklist does).
const BASE_THREAD_INIT_THUNK: &[u8] = &[
    0x48, 0x83, 0xEC, 0x28, // sub rsp, 0x28
    0x49, 0x8B, 0xC8, // mov rcx, r8
    0x48, 0x8B, 0xC2, // mov rax, rdx
    0xFF, 0xD0, // call rax
    0x8B, 0xC8, // mov ecx, eax
    0xE9, 0x00, 0x00, 0x00, 0x00, // jmp BaseThreadInitThunk: ExitThread
];

/// BaseThreadInitThunk for a 32-bit process: `__fastcall`, as Windows'
/// (the initial-thread flag in ECX, the routine in EDX, its parameter on
/// the stack), starting with the hot-patchable prologue of Windows'
/// functions (`mov edi, edi; push ebp; mov ebp, esp`: the five bytes a
/// detour replaces; 32-bit Firefox's DLL blocklist hooks it too). It
/// calls the routine and goes on to its system call with the result as
/// the one argument (`nt6::win10::thread_returned`: ExitThread).
const BASE_THREAD_INIT_THUNK_X86: &[u8] = &[
    0x8B, 0xFF, // mov edi, edi
    0x55, // push ebp
    0x8B, 0xEC, // mov ebp, esp
    0xFF, 0x75, 0x08, // push dword [ebp + 8] (the parameter)
    0xFF, 0xD2, // call edx
    0x50, // push eax (the exit code: the system call's argument)
    0x50, // push eax (where a call's return address would be)
    0xE9, 0x00, 0x00, 0x00, 0x00, // jmp BaseThreadInitThunk: ExitThread
];

/// Windows 9x's CommonUnimpStub (KERNEL32 ordinal 17), which the stubs of
/// the functions Windows 9x lacks jump to with CL = their code (the low four
/// bits: how many arguments to pop; the high four: what to return,
/// `misc::common_unimp_stub`). The arguments come off here; the code goes
/// on, as a stdcall argument, to the system call that chooses the value.
const COMMON_UNIMP_STUB_X86: &[u8] = &[
    0x0F, 0xB6, 0xC9, // movzx ecx, cl
    0x5A, // pop edx (the return address)
    0x89, 0xC8, // mov eax, ecx
    0x83, 0xE1, 0x0F, // and ecx, 0Fh
    0x8D, 0x24, 0x8C, // lea esp, [esp + ecx*4] (the arguments)
    0x50, // push eax (the code: the system call's argument)
    0x52, // push edx (returning to the caller)
    0xE9, 0x00, 0x00, 0x00, 0x00, // jmp #17's system call
];

/// BaseThreadInitThunk for an ARM64 process, as Windows on ARM's: the
/// initial-thread flag in X0, the routine in X1, its parameter in X2 (the
/// routine's X0). A frame record first (as Windows' prologue: a stack
/// walk finds the caller), then it calls the routine and goes on to its
/// system call with the result in X0 (`nt6::win10::thread_returned`:
/// ExitThread). Its first four instructions are plain register and stack
/// moves, the 16 bytes an ARM64 detour (`ldr x16, #8; br x16; .quad`)
/// replaces and relocates. The system call is reached through a literal
/// (`ldr x16`; `b` reaches only 128 MiB): its last 8 bytes, the thunk's
/// address (`placed_arm64`).
const BASE_THREAD_INIT_THUNK_ARM64: &[u8] = &[
    0xFD, 0x7B, 0xBF, 0xA9, // stp x29, x30, [sp, #-16]!
    0xFD, 0x03, 0x00, 0x91, // mov x29, sp
    0xE8, 0x03, 0x01, 0xAA, // mov x8, x1 (the routine)
    0xE0, 0x03, 0x02, 0xAA, // mov x0, x2 (its parameter)
    0x00, 0x01, 0x3F, 0xD6, // blr x8
    0x70, 0x00, 0x00, 0x58, // ldr x16, #12 (the literal below)
    0x00, 0x02, 0x1F, 0xD6, // br x16: BaseThreadInitThunk: ExitThread(x0)
    0x00, 0x00, 0x20, 0xD4, // brk #0 (not reached)
    0, 0, 0, 0, 0, 0, 0, 0, // .quad the system call's thunk
];

/// ARM64 code of KERNEL32's own, by name: BaseThreadInitThunk, the one
/// function ARM64 processes run as OTW's machine code (#140).
pub fn arm64_native(dll: &str, name: &str) -> Option<Native> {
    (is_kernel_dll(dll) && name == "BaseThreadInitThunk").then_some(Native { code: BASE_THREAD_INIT_THUNK_ARM64, slow: true })
}

/// `native`'s ARM64 code with its slow path's literal (the last 8 bytes,
/// 8-byte aligned in the code) set to `thunk`'s address.
pub fn placed_arm64(native: Native, thunk: u64) -> Vec<u8> {
    let mut code = native.code.to_vec();
    if native.slow {
        let len = code.len();
        code[len - 8..].copy_from_slice(&thunk.to_le_bytes());
    }
    code
}

/// The code for a KERNEL32 (or NTDLL, or API set) function, by name.
pub fn kernel_native(name: &str) -> Option<Native> {
    let (code, slow) = match name {
        "GetLastError" | "RtlGetLastWin32Error" => (GET_LAST_ERROR, false),
        "SetLastError" | "RtlSetLastWin32Error" => (SET_LAST_ERROR, false),
        "GetCurrentThreadId" => (CURRENT_THREAD_ID, false),
        "GetCurrentThread" => (CURRENT_THREAD, false),
        "GetCurrentProcess" => (CURRENT_PROCESS, false),
        "GetProcessHeap" => (PROCESS_HEAP, false),
        "TlsGetValue" | "FlsGetValue" => (TLS_GET, false),
        "FlsGetValue2" => (FLS_GET2, false),
        "TlsSetValue" | "FlsSetValue" => (TLS_SET, false),
        "EnterCriticalSection" | "RtlEnterCriticalSection" => (ENTER_CRITICAL_SECTION, true),
        "LeaveCriticalSection" | "RtlLeaveCriticalSection" => (LEAVE_CRITICAL_SECTION, true),
        "TryEnterCriticalSection" | "RtlTryEnterCriticalSection" => (TRY_ENTER_CRITICAL_SECTION, false),
        "AcquireSRWLockExclusive" | "RtlAcquireSRWLockExclusive" => (SRW_ACQUIRE_EXCLUSIVE, true),
        "AcquireSRWLockShared" | "RtlAcquireSRWLockShared" => (SRW_ACQUIRE_SHARED, true),
        "ReleaseSRWLockExclusive" | "RtlReleaseSRWLockExclusive" => (SRW_RELEASE_EXCLUSIVE, true),
        "ReleaseSRWLockShared" | "RtlReleaseSRWLockShared" => (SRW_RELEASE_SHARED, true),
        "TryAcquireSRWLockExclusive" | "RtlTryAcquireSRWLockExclusive" => (SRW_TRY_EXCLUSIVE, false),
        "TryAcquireSRWLockShared" | "RtlTryAcquireSRWLockShared" => (SRW_TRY_SHARED, false),
        "WaitOnAddress" => (WAIT_ON_ADDRESS, true),
        "QueryPerformanceCounter" | "RtlQueryPerformanceCounter" => (QUERY_PERFORMANCE_COUNTER, true),
        "QueryPerformanceFrequency" | "RtlQueryPerformanceFrequency" => (QUERY_PERFORMANCE_FREQUENCY, false),
        "BaseThreadInitThunk" => (BASE_THREAD_INIT_THUNK, true),
        _ => return None,
    };
    Some(Native { code, slow })
}

/// CharNextW(p): past the character at `p`, or `p` at the end.
const CHAR_NEXT_W: &[u8] = &[
    0x8B, 0x44, 0x24, 0x04, // mov eax, [esp + 4]
    0x66, 0x83, 0x38, 0x00, // cmp word [eax], 0
    0x74, 0x03, // je done
    0x83, 0xC0, 0x02, // add eax, 2
    0xC2, 0x04, 0x00, // done: ret 4
];

/// CharPrevW(start, p): the character before `p`, never before `start`.
const CHAR_PREV_W: &[u8] = &[
    0x8B, 0x44, 0x24, 0x08, // mov eax, [esp + 8]
    0x3B, 0x44, 0x24, 0x04, // cmp eax, [esp + 4]
    0x76, 0x03, // jbe done
    0x83, 0xE8, 0x02, // sub eax, 2
    0xC2, 0x08, 0x00, // done: ret 8
];

/// The code for a function of a 32-bit process: string walkers that
/// installers (NSIS) call hundreds of thousands of times, each a system
/// call otherwise.
pub fn x86_native(dll: &str, name: &str) -> Option<Native> {
    if is_kernel_dll(dll) && name == "BaseThreadInitThunk" {
        return Some(Native { code: BASE_THREAD_INIT_THUNK_X86, slow: true });
    }
    if dll.eq_ignore_ascii_case("kernel32.dll") && name == "#17" {
        return Some(Native { code: COMMON_UNIMP_STUB_X86, slow: true });
    }
    if !dll.eq_ignore_ascii_case("user32.dll") {
        return None;
    }
    let code = match name {
        "CharNextW" => CHAR_NEXT_W,
        "CharPrevW" => CHAR_PREV_W,
        _ => return None,
    };
    Some(Native { code, slow: false })
}

/// Whether a DLL's functions may run as this code.
pub fn is_kernel_dll(dll: &str) -> bool {
    let dll = dll.to_ascii_lowercase();
    matches!(dll.as_str(), "kernel32.dll" | "kernelbase.dll" | "ntdll.dll") || dll.starts_with("api-ms-win-core-")
}

pub use crate::kernel::syscall::placed;

/// The address of the machine code for `dll!name` in this process (a C
/// library leaf or one of the functions here), written on first use: the
/// one copy every import and GetProcAddress has (`sysaddr::of`, #2530).
/// It begins with the prologue a detour copies, as a thunk does
/// (`kernel::thunk`). `thunk` gives the thunk whose system call its slow
/// path goes on to.
pub fn address(
    ctx: &crate::win32::ApiContext,
    memory: &mut dyn crate::win32::GuestMemory,
    dll: &str,
    name: &str,
    thunk: impl FnOnce() -> Option<u32>,
) -> Option<u32> {
    use crate::kernel::syscall::SystemCalls;
    if memory.ptr_size() != 8 {
        if let Some(at) = crate::win32::jobs::native_address(ctx, memory, dll, name)
            .or_else(|| crate::win32::dlls::registry::crt().msvcrt_native_address(ctx, memory, dll, name))
        {
            return Some(at);
        }
        // The Universal C Runtime's functions with a floating-point
        // result: the code that puts it on the x87 stack (#153).
        if crate::win32::is_ucrt(crate::win32::api_set_host(dll).unwrap_or(dll)) {
            let native = crate::win32::dlls::registry::crt().ucrt_native_x86(name)?;
            return place(ctx, memory, dll, name, native, thunk);
        }
        // A leaf's own code: DirectWrite's FLOAT getters put the result
        // on the x87 stack (#207).
        if let Some(native) = crate::win32::dlls::registry::native32(dll, name) {
            return place(ctx, memory, dll, name, native?, thunk);
        }
        // MSVCRT's and NTDLL's maths functions the same way, MSVCRT's
        // C++ classes' member functions (`this` from ECX, #2327),
        // KERNEL32's and USER32's own code. (BaseThreadInitThunk: one
        // copy, where the threads start and GetProcAddress points; a hook
        // placed there sees every thread.)
        let native = ctx.native_x86(dll, &crate::win32::ImportName::ByName(name.into()))?;
        return place(ctx, memory, dll, name, native, thunk);
    }
    if memory.is_arm64() || ctx.shared.borrow().arm64 {
        // KERNEL32's ARM64 code (BaseThreadInitThunk), the one copy as
        // above; the rest are system calls.
        let native = arm64_native(dll, name)?;
        return place(ctx, memory, dll, name, native, thunk);
    }
    let native = ctx.native_x64(dll, &crate::win32::ImportName::ByName(name.into()))?;
    place(ctx, memory, dll, name, native, thunk)
}

/// `native` written out in the process's page of such code after its
/// prologue, once for `dll!name`, its slow path jumping to the system call
/// of the thunk `thunk` gives. Its address: the prologue's.
pub(crate) fn place(
    ctx: &crate::win32::ApiContext,
    memory: &mut dyn crate::win32::GuestMemory,
    dll: &str,
    name: &str,
    native: Native,
    thunk: impl FnOnce() -> Option<u32>,
) -> Option<u32> {
    let key = format!("{}!{name}", dll.to_ascii_lowercase());
    if let Some(&at) = ctx.shared.borrow().native_thunks.get(&key) {
        return Some(at);
    }
    let width = crate::win32::sysaddr::width(ctx, memory);
    let thunk = if native.slow { width.call_of(u64::from(thunk()?)) } else { 0 };
    let mut bytes = width.prologue().to_vec();
    let size = (bytes.len() + native.code.len()) as u32;
    let (page, used) = match ctx.shared.borrow().native_page {
        Some((page, used)) if used + size <= 0x1000 => (page, used),
        _ => (memory.map_region(crate::kernel::memory::POOL_BASE, 0x1000)?, 0),
    };
    let start = page + used;
    let at = u64::from(start) + bytes.len() as u64;
    bytes.extend(if width == Width::Arm64 { placed_arm64(native, thunk) } else { placed(native, at, thunk) });
    memory.write_bytes(start, &bytes)?;
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.native_page = Some((page, (used + size + 15) & !15));
        shared.native_thunks.insert(key, start);
        // (A fault cannot happen in the prologue, but a walk may start there.)
        shared.nt.native_leaves.push((u64::from(start), at));
    }
    placed_at(ctx, native, at);
    Some(start)
}

/// `native` is at `at` in the program's memory (past its prologue, put
/// there by `place`): code that calls the program back
/// has its function table registered (`ucrt::native_x64_unwind`), as
/// `RtlAddFunctionTable` would, so that exceptions and stack walks go
/// through its frame to its caller. The rest of it, and all the other code,
/// makes no frame: a fault there (strlen of NULL) unwinds as from a leaf,
/// its return address at the stack pointer, to the caller's handlers
/// (#262). That is how Windows unwinds code with no RUNTIME_FUNCTION.
pub fn placed_at(ctx: &crate::win32::ApiContext, native: Native, at: u64) {
    let mut shared = ctx.shared.borrow_mut();
    let nt = &mut shared.nt;
    if let Some(table) = crate::win32::dlls::registry::crt().native_x64_unwind(native.code) {
        nt.function_tables.add_once(at, at + u64::from(table), 1);
    }
    let range = (at, at + native.code.len() as u64);
    if !makes_frame(native.code) && !nt.native_leaves.contains(&range) {
        nt.native_leaves.push(range);
    }
}

/// Whether `code` (of this module) calls with a frame of its own and no
/// unwind data: BaseThreadInitThunk, where a thread's stack begins, so that
/// a walk ends there, as one ends at the start of the stack.
fn makes_frame(code: &[u8]) -> bool {
    [BASE_THREAD_INIT_THUNK, BASE_THREAD_INIT_THUNK_X86, BASE_THREAD_INIT_THUNK_ARM64].contains(&code)
}

/// Whether `pc` is in OTW's machine code that makes no frame
/// (`placed_at`): an exception there unwinds as from a leaf.
pub fn is_leaf(ctx: &crate::win32::ApiContext, pc: u64) -> bool {
    ctx.shared.borrow().nt.native_leaves.iter().any(|&(start, end)| (start..end).contains(&pc))
}

/// Where the process's threads start (`SystemCalls::thread_start`):
/// BaseThreadInitThunk's code, for x64 programs and for 32-bit ones told
/// an NT 6 or later Windows (where KERNEL32 has the function; a program
/// told Windows 95 starts its threads as Windows 95 does), and for ARM64
/// ones (ARM64 code of its own, #140).
pub fn thread_start(ctx: &crate::win32::ApiContext, memory: &mut dyn crate::win32::GuestMemory) -> Option<u32> {
    if memory.ptr_size() != 8 && crate::win32::unicode::os_version(ctx).major < 6 {
        return None;
    }
    let (dll, name) = ("KERNEL32.dll", "BaseThreadInitThunk");
    address(ctx, memory, dll, name, || crate::win32::kernel32::dynamic_thunk(ctx, dll, name))
}

#[cfg(all(test, feature = "emulator"))]
mod tests {
    use super::*;
    use unicorn_engine::{unicorn_const::{Arch, Mode}, Prot, RegisterX86 as Reg, Unicorn};

    const CODE: u64 = 0x10000;
    const THUNK: u64 = 0x18000;
    const DATA: u64 = 0x20000;
    const TEB: u64 = 0x30000;
    const STACK: u64 = 0x40000;
    const RETURN: u64 = 0x18800;

    /// How a call went: its result, or the system call it went on to.
    #[derive(Debug, PartialEq)]
    enum Ran {
        Returned(u64),
        SystemCall,
    }

    /// A CPU, and where the next call's code goes (each call's code at a
    /// new place: the emulator keeps what it translated).
    struct Cpu(Unicorn<'static, ()>, u64);

    impl Cpu {
        fn new(thread: u32) -> Self {
            let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
            for (base, size) in [(CODE, 0x10000), (DATA, 0x1000), (TEB, 0x3000), (STACK, 0x1000)] {
                uc.mem_map(base, size, Prot::ALL).unwrap();
            }
            uc.mem_write(THUNK, &[0xF4]).unwrap();
            uc.mem_write(RETURN, &[0xF4]).unwrap();
            uc.reg_write(Reg::GS_BASE, TEB).unwrap();
            uc.mem_write(TEB + TEB_THREAD_ID as u64, &(thread as u64).to_le_bytes()).unwrap();
            Cpu(uc, CODE)
        }

        fn call(&mut self, name: &str, args: [u64; 4]) -> Ran {
            let native = kernel_native(name).unwrap_or_else(|| {
                use crate::win32::ucrt::{native_x64, native_x64_slow};
                Native { code: native_x64(name).unwrap(), slow: native_x64_slow(name) }
            });
            let at = self.1;
            let code = placed(native, at, THUNK);
            self.1 += (code.len() as u64 + 15) & !15;
            assert!(self.1 < THUNK);
            self.0.mem_write(at, &code).unwrap();
            self.0.mem_write(STACK + 0x800, &RETURN.to_le_bytes()).unwrap();
            for (reg, value) in [(Reg::RSP, STACK + 0x800), (Reg::RCX, args[0]), (Reg::RDX, args[1]), (Reg::R8, args[2]), (Reg::R9, args[3])] {
                self.0.reg_write(reg, value).unwrap();
            }
            // Runs until the `hlt` at the return address or the thunk.
            let _ = self.0.emu_start(at, 0, 0, 10_000);
            let rip = self.0.reg_read(Reg::RIP).unwrap();
            if rip == THUNK + 1 || rip == THUNK {
                assert_eq!(self.0.reg_read(Reg::RSP).unwrap(), STACK + 0x800, "the system call sees the caller's stack");
                return Ran::SystemCall;
            }
            assert!(rip == RETURN || rip == RETURN + 1, "{name} stopped at {rip:#x}");
            Ran::Returned(self.0.reg_read(Reg::RAX).unwrap())
        }

        fn u32_at(&self, va: u64) -> u32 {
            let mut bytes = [0u8; 4];
            self.0.mem_read(va, &mut bytes).unwrap();
            u32::from_le_bytes(bytes)
        }

        fn set_u32(&mut self, va: u64, value: u32) {
            self.0.mem_write(va, &value.to_le_bytes()).unwrap();
        }
    }

    /// Runs a 32-bit function's code with `args` on the stack: its result
    /// and the stack pointer after it returned.
    fn call_x86(name: &str, args: &[u32], data: &[u8]) -> (u32, u64) {
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_32).unwrap();
        for (base, size) in [(CODE, 0x10000), (DATA, 0x1000), (STACK, 0x1000)] {
            uc.mem_map(base, size, Prot::ALL).unwrap();
        }
        let native = x86_native("USER32.dll", name).unwrap();
        uc.mem_write(CODE, &placed(native, CODE, THUNK)).unwrap();
        uc.mem_write(RETURN, &[0xF4]).unwrap();
        uc.mem_write(DATA, data).unwrap();
        let sp = STACK + 0x800;
        let mut frame = (RETURN as u32).to_le_bytes().to_vec();
        frame.extend(args.iter().flat_map(|a| a.to_le_bytes()));
        uc.mem_write(sp, &frame).unwrap();
        uc.reg_write(Reg::ESP, sp).unwrap();
        let _ = uc.emu_start(CODE, 0, 0, 10_000);
        let eip = uc.reg_read(Reg::EIP).unwrap();
        assert!(eip == RETURN || eip == RETURN + 1, "{name} stopped at {eip:#x}");
        (uc.reg_read(Reg::EAX).unwrap() as u32, uc.reg_read(Reg::ESP).unwrap())
    }

    #[test]
    fn wide_characters_are_walked_in_32_bit_code() {
        let text: Vec<u8> = "ab".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        let at = DATA as u32;
        let sp = STACK + 0x800;
        // stdcall: the arguments are popped.
        assert_eq!(call_x86("CharNextW", &[at], &text), (at + 2, sp + 8));
        assert_eq!(call_x86("CharNextW", &[at + 4], &text), (at + 4, sp + 8), "the end stays");
        assert_eq!(call_x86("CharPrevW", &[at, at + 4], &text), (at + 2, sp + 12));
        assert_eq!(call_x86("CharPrevW", &[at, at], &text), (at, sp + 12), "never before the start");
        assert!(x86_native("KERNEL32.dll", "CharNextW").is_none());
        assert!(x86_native("user32.dll", "CharNextA").is_none());
    }

    #[test]
    fn last_error_and_thread_id_live_in_the_teb() {
        let mut cpu = Cpu::new(7);
        assert!(matches!(cpu.call("SetLastError", [5, 0, 0, 0]), Ran::Returned(_)));
        assert_eq!(cpu.u32_at(TEB + 0x68), 5);
        assert_eq!(cpu.call("GetLastError", [0; 4]), Ran::Returned(5));
        assert_eq!(cpu.call("GetCurrentThreadId", [0; 4]), Ran::Returned(7));
        assert_eq!(cpu.call("GetCurrentThread", [0; 4]), Ran::Returned(u64::MAX - 1));
        assert_eq!(cpu.call("GetCurrentProcess", [0; 4]), Ran::Returned(u64::MAX));
    }

    #[test]
    fn tls_slots_hold_64_bit_values() {
        let mut cpu = Cpu::new(1);
        let value = 0x1234_5678_9ABC_DEF0;
        assert_eq!(cpu.call("TlsSetValue", [3, value, 0, 0]), Ran::Returned(1));
        cpu.set_u32(TEB + 0x68, 99);
        assert_eq!(cpu.call("TlsGetValue", [3, 0, 0, 0]), Ran::Returned(value));
        assert_eq!(cpu.u32_at(TEB + 0x68), 0, "a successful TlsGetValue clears the last error");
        // Upper bits of the DWORD index are ignored.
        assert_eq!(cpu.call("FlsGetValue", [0xFFFF_FFFF_0000_0003, 0, 0, 0]), Ran::Returned(value));
        assert_eq!(cpu.call("TlsGetValue", [64, 0, 0, 0]), Ran::Returned(0));
        assert_eq!(cpu.u32_at(TEB + 0x68), 87);
        assert_eq!(cpu.call("TlsSetValue", [100, 1, 0, 0]), Ran::Returned(0));
    }

    #[test]
    fn fls_get_value2_leaves_the_last_error_alone() {
        let mut cpu = Cpu::new(1);
        let value = 0x0102_0304_0506_0708;
        assert_eq!(cpu.call("FlsSetValue", [5, value, 0, 0]), Ran::Returned(1));
        cpu.set_u32(TEB + 0x68, 99);
        assert_eq!(cpu.call("FlsGetValue2", [0xFFFF_FFFF_0000_0005, 0, 0, 0]), Ran::Returned(value));
        assert_eq!(cpu.u32_at(TEB + 0x68), 99, "a value found: the last error stays");
        assert_eq!(cpu.call("FlsGetValue2", [64, 0, 0, 0]), Ran::Returned(0));
        assert_eq!(cpu.u32_at(TEB + 0x68), 99, "a bad index: NULL, the last error still stays");
    }

    #[test]
    fn critical_sections_are_taken_and_given_back_in_the_program() {
        let mut cpu = Cpu::new(4);
        let cs = DATA;
        assert!(matches!(cpu.call("EnterCriticalSection", [cs, 0, 0, 0]), Ran::Returned(_)));
        assert_eq!((cpu.u32_at(cs + 8), cpu.u32_at(cs + 12)), (1, 4));
        assert!(matches!(cpu.call("EnterCriticalSection", [cs, 0, 0, 0]), Ran::Returned(_)));
        assert_eq!(cpu.u32_at(cs + 8), 2);
        assert_eq!(cpu.call("TryEnterCriticalSection", [cs, 0, 0, 0]), Ran::Returned(1));
        assert_eq!(cpu.u32_at(cs + 8), 3);
        for _ in 0..3 {
            assert!(matches!(cpu.call("LeaveCriticalSection", [cs, 0, 0, 0]), Ran::Returned(_)));
        }
        assert_eq!((cpu.u32_at(cs + 8), cpu.u32_at(cs + 12)), (0, 0));
        // Another thread's: Try fails, Enter spins and then waits in the
        // subsystem, Leave leaves it alone.
        cpu.set_u32(cs + 12, 9);
        cpu.set_u32(cs + 8, 1);
        assert_eq!(cpu.call("TryEnterCriticalSection", [cs, 0, 0, 0]), Ran::Returned(0));
        assert_eq!(cpu.call("EnterCriticalSection", [cs, 0, 0, 0]), Ran::SystemCall);
        assert!(matches!(cpu.call("LeaveCriticalSection", [cs, 0, 0, 0]), Ran::Returned(_)));
        assert_eq!((cpu.u32_at(cs + 8), cpu.u32_at(cs + 12)), (1, 9));
        // Giving it back with a thread waiting asks the subsystem to wake it.
        cpu.set_u32(cs + 12, 4);
        cpu.set_u32(cs + 24, 1);
        assert_eq!(cpu.call("LeaveCriticalSection", [cs, 0, 0, 0]), Ran::SystemCall);
        assert_eq!((cpu.u32_at(cs + 8), cpu.u32_at(cs + 12)), (0, 0));
    }

    #[test]
    fn the_c_runtimes_locale_lock_is_taken_and_given_back_in_the_program() {
        let mut cpu = Cpu::new(4);
        let peb = TEB + 0x2000;
        cpu.0.mem_write(TEB + 0x60, &peb.to_le_bytes()).unwrap();
        let lock = peb + 0xC40;
        for count in 1..=2 {
            assert!(matches!(cpu.call("_lock_locales", [0; 4]), Ran::Returned(_)));
            assert_eq!((cpu.u32_at(lock + 8), cpu.u32_at(lock + 12)), (count, 4));
        }
        for (count, owner) in [(1, 4), (0, 0)] {
            assert!(matches!(cpu.call("_unlock_locales", [0; 4]), Ran::Returned(_)));
            assert_eq!((cpu.u32_at(lock + 8), cpu.u32_at(lock + 12)), (count, owner));
        }
        // Another thread's: waited for in the subsystem, and left alone.
        cpu.set_u32(lock + 12, 9);
        cpu.set_u32(lock + 8, 1);
        assert_eq!(cpu.call("_lock_locales", [0; 4]), Ran::SystemCall);
        assert!(matches!(cpu.call("_unlock_locales", [0; 4]), Ran::Returned(_)));
        assert_eq!((cpu.u32_at(lock + 8), cpu.u32_at(lock + 12)), (1, 9));
        // Given back with a thread waiting: the subsystem wakes it.
        cpu.set_u32(lock + 12, 4);
        cpu.set_u32(lock + 24, 1);
        assert_eq!(cpu.call("_unlock_locales", [0; 4]), Ran::SystemCall);
        assert_eq!((cpu.u32_at(lock + 8), cpu.u32_at(lock + 12)), (0, 0));
    }

    #[test]
    fn slim_locks_count_readers_and_take_writers() {
        let mut cpu = Cpu::new(1);
        let lock = DATA + 0x100;
        assert!(matches!(cpu.call("AcquireSRWLockShared", [lock, 0, 0, 0]), Ran::Returned(_)));
        assert!(matches!(cpu.call("AcquireSRWLockShared", [lock, 0, 0, 0]), Ran::Returned(_)));
        assert_eq!(cpu.u32_at(lock), 8);
        assert_eq!(cpu.call("TryAcquireSRWLockExclusive", [lock, 0, 0, 0]), Ran::Returned(0));
        assert_eq!(cpu.call("AcquireSRWLockExclusive", [lock, 0, 0, 0]), Ran::SystemCall);
        assert_eq!(cpu.call("TryAcquireSRWLockShared", [lock, 0, 0, 0]), Ran::Returned(1));
        for _ in 0..3 {
            assert!(matches!(cpu.call("ReleaseSRWLockShared", [lock, 0, 0, 0]), Ran::Returned(_)));
        }
        assert_eq!(cpu.u32_at(lock), 0);
        assert_eq!(cpu.call("TryAcquireSRWLockExclusive", [lock, 0, 0, 0]), Ran::Returned(1));
        assert_eq!(cpu.u32_at(lock), 1);
        assert_eq!(cpu.call("AcquireSRWLockShared", [lock, 0, 0, 0]), Ran::SystemCall);
        assert_eq!(cpu.call("TryAcquireSRWLockShared", [lock, 0, 0, 0]), Ran::Returned(0));
        assert!(matches!(cpu.call("ReleaseSRWLockExclusive", [lock, 0, 0, 0]), Ran::Returned(_)));
        assert_eq!(cpu.u32_at(lock), 0);
        // With waiters in the subsystem, every change goes there.
        cpu.set_u32(lock, SRW_EXCLUSIVE | SRW_WAITERS);
        assert_eq!(cpu.call("ReleaseSRWLockExclusive", [lock, 0, 0, 0]), Ran::SystemCall);
        cpu.set_u32(lock, SRW_READER | SRW_WAITERS);
        assert_eq!(cpu.call("ReleaseSRWLockShared", [lock, 0, 0, 0]), Ran::SystemCall);
        assert_eq!(cpu.call("AcquireSRWLockShared", [lock, 0, 0, 0]), Ran::SystemCall);
        assert_eq!(cpu.u32_at(lock), SRW_READER | SRW_WAITERS);
    }

    #[test]
    fn wait_on_address_returns_when_the_value_differs() {
        let mut cpu = Cpu::new(1);
        let (address, compare) = (DATA + 0x200, DATA + 0x300);
        for size in [1u64, 2, 4, 8] {
            cpu.0.mem_write(address, &[0u8; 8]).unwrap();
            cpu.0.mem_write(compare, &[0u8; 8]).unwrap();
            assert_eq!(cpu.call("WaitOnAddress", [address, compare, size, u32::MAX as u64]), Ran::SystemCall, "size {size}");
            cpu.0.mem_write(address + size - 1, &[1]).unwrap();
            assert_eq!(cpu.call("WaitOnAddress", [address, compare, size, u32::MAX as u64]), Ran::Returned(1), "size {size}");
        }
        assert_eq!(cpu.call("WaitOnAddress", [address, compare, 3, 0]), Ran::SystemCall);
    }

    #[test]
    fn the_performance_counter_reads_the_clock_in_the_peb() {
        let mut cpu = Cpu::new(1);
        let peb = TEB + 0x2000;
        cpu.0.mem_write(TEB + 0x60, &peb.to_le_bytes()).unwrap();
        let out = DATA + 0x400;
        // No clock published: the subsystem answers.
        assert_eq!(cpu.call("QueryPerformanceCounter", [out, 0, 0, 0]), Ran::SystemCall);
        // A counter at 1 tick per microsecond since 0, the origin at 0: the
        // counter itself, which only grows.
        let clock = peb + PEB_CLOCK as u64;
        cpu.0.mem_write(clock, &0u64.to_le_bytes()).unwrap();
        cpu.0.mem_write(clock + 8, &1u64.to_le_bytes()).unwrap();
        assert_eq!(cpu.call("QueryPerformanceCounter", [out, 0, 0, 0]), Ran::Returned(1));
        let read = |cpu: &Cpu| {
            let mut bytes = [0u8; 8];
            cpu.0.mem_read(out, &mut bytes).unwrap();
            u64::from_le_bytes(bytes)
        };
        let first = read(&cpu);
        assert!(first > 0);
        cpu.call("QueryPerformanceCounter", [out, 0, 0, 0]);
        assert!(read(&cpu) >= first);
        // A later origin counts from there.
        cpu.0.mem_write(clock + 16, &first.to_le_bytes()).unwrap();
        cpu.call("QueryPerformanceCounter", [out, 0, 0, 0]);
        assert!(read(&cpu) < first);
        assert_eq!(cpu.call("QueryPerformanceFrequency", [out, 0, 0, 0]), Ran::Returned(1));
        assert_eq!(read(&cpu), 1_000_000);
    }

    #[test]
    fn slow_paths_jump_to_the_thunk() {
        let native = kernel_native("EnterCriticalSection").unwrap();
        let code = placed(native, 0x1000, 0x800);
        let end = 0x1000 + code.len() as i64;
        let displacement = i32::from_le_bytes(code[code.len() - 4..].try_into().unwrap()) as i64;
        assert_eq!(end + displacement, 0x800);
        assert_eq!(code[code.len() - 5], 0xE9);
        assert!(kernel_native("strlen").is_none());
        assert!(is_kernel_dll("api-ms-win-core-synch-l1-2-0.dll") && is_kernel_dll("KERNEL32.dll") && !is_kernel_dll("user32.dll"));
    }

    #[test]
    fn a_thread_starts_through_base_thread_init_thunk() {
        // The routine (at DATA): eax = parameter + 1, with the stack
        // aligned for a call (rsp % 16 == 8 on entry) kept in r9.
        let routine: &[u8] = &[
            0x8D, 0x41, 0x01, // lea eax, [rcx + 1]
            0x49, 0x89, 0xE1, // mov r9, rsp
            0xC3, // ret
        ];
        let mut cpu = Cpu::new(1);
        cpu.0.mem_write(DATA, routine).unwrap();
        let code = placed(kernel_native("BaseThreadInitThunk").unwrap(), CODE, THUNK);
        cpu.0.mem_write(CODE, &code).unwrap();
        // Entered as a call would: the return address on the stack, which
        // was 16-byte aligned before the call.
        let sp = STACK + 0x7F8;
        cpu.0.mem_write(sp, &RETURN.to_le_bytes()).unwrap();
        for (reg, value) in [(Reg::RSP, sp), (Reg::RCX, 0), (Reg::RDX, DATA), (Reg::R8, 41)] {
            cpu.0.reg_write(reg, value).unwrap();
        }
        let _ = cpu.0.emu_start(CODE, 0, 0, 10_000);
        let rip = cpu.0.reg_read(Reg::RIP).unwrap();
        assert!(rip == THUNK || rip == THUNK + 1, "stopped at {rip:#x}");
        // The routine's result goes to the system call (ExitThread).
        assert_eq!(cpu.0.reg_read(Reg::RCX).unwrap(), 42);
        assert_eq!(cpu.0.reg_read(Reg::R9).unwrap() % 16, 8, "the routine is called with the stack aligned");
    }

    #[test]
    fn a_32_bit_thread_starts_through_base_thread_init_thunk() {
        // __fastcall (ECX: initial thread, EDX: routine, the parameter on
        // the stack); the routine is stdcall: eax = parameter + 1, ret 4.
        let routine: &[u8] = &[
            0x8B, 0x44, 0x24, 0x04, // mov eax, [esp + 4]
            0x40, // inc eax
            0xC2, 0x04, 0x00, // ret 4
        ];
        let mut cpu = Unicorn::new(Arch::X86, Mode::MODE_32).unwrap();
        cpu.mem_map(0, 0x50000, Prot::ALL).unwrap();
        cpu.mem_write(DATA, routine).unwrap();
        let native = x86_native("KERNEL32.dll", "BaseThreadInitThunk").unwrap();
        assert!(native.slow);
        cpu.mem_write(CODE, &placed(native, CODE, THUNK)).unwrap();
        let sp = STACK + 0x7F8;
        cpu.mem_write(sp, &(RETURN as u32).to_le_bytes()).unwrap();
        cpu.mem_write(sp + 4, &41u32.to_le_bytes()).unwrap();
        for (reg, value) in [(Reg::ESP, sp), (Reg::ECX, 0), (Reg::EDX, DATA)] {
            cpu.reg_write(reg, value).unwrap();
        }
        let _ = cpu.emu_start(CODE, THUNK, 0, 10_000);
        assert_eq!(cpu.reg_read(Reg::EIP).unwrap(), THUNK);
        // The system call (ExitThread) sees the result as its argument,
        // after a return address's slot, as a stdcall call would.
        let esp = cpu.reg_read(Reg::ESP).unwrap();
        let mut arg = [0u8; 4];
        cpu.mem_read(esp + 4, &mut arg).unwrap();
        assert_eq!(u32::from_le_bytes(arg), 42);
        assert!(x86_native("USER32.dll", "BaseThreadInitThunk").is_none());
    }

    #[test]
    fn common_unimp_stub_pops_the_stubs_arguments_and_passes_its_code_on() {
        // Windows 9x's ADVAPI32 (IE5's setup installs it) has stubs
        // `xor eax, eax; mov cl, code; jmp [KERNEL32 #17]` (#388): code
        // 0x13 pops three arguments and returns 1.
        let mut cpu = Unicorn::new(Arch::X86, Mode::MODE_32).unwrap();
        cpu.mem_map(0, 0x50000, Prot::ALL).unwrap();
        let native = x86_native("KERNEL32.dll", "#17").unwrap();
        assert!(native.slow);
        cpu.mem_write(CODE, &placed(native, CODE, THUNK)).unwrap();
        let sp = STACK + 0x7F0;
        let mut frame = (RETURN as u32).to_le_bytes().to_vec();
        frame.extend([1u32, 2, 3, 0xAAAA].iter().flat_map(|a| a.to_le_bytes()));
        cpu.mem_write(sp, &frame).unwrap();
        for (reg, value) in [(Reg::ESP, sp), (Reg::EAX, 0), (Reg::ECX, 0x1234_5613)] {
            cpu.reg_write(reg, value).unwrap();
        }
        let _ = cpu.emu_start(CODE, THUNK, 0, 10_000);
        assert_eq!(cpu.reg_read(Reg::EIP).unwrap(), THUNK);
        // At the system call: a stdcall call of one argument, the code,
        // returning to the stub's caller with its three arguments gone.
        let esp = cpu.reg_read(Reg::ESP).unwrap();
        let mut words = [0u8; 12];
        cpu.mem_read(esp, &mut words).unwrap();
        let word = |i: usize| u32::from_le_bytes(words[i * 4..i * 4 + 4].try_into().unwrap());
        assert_eq!((word(0), word(1), word(2)), (RETURN as u32, 0x13, 0xAAAA));
        assert_eq!(esp + 8, sp + 4 + 12, "after `ret 4` the stack is the caller's, without the arguments");
        assert!(x86_native("SHELL32.dll", "#17").is_none());
        assert!(x86_native("KERNEL32.dll", "#18").is_none());
    }

    #[test]
    fn an_arm64_thread_starts_through_base_thread_init_thunk() {
        // #140: X0 = initial thread, X1 = routine, X2 = its parameter; the
        // routine (x0 + 1) returns, and the code goes on to its system
        // call (far away: through the literal) with the result in X0.
        use unicorn_engine::RegisterARM64 as A;
        const FAR_THUNK: u64 = 0x2000_0000;
        let routine: &[u8] = &[
            0x00, 0x04, 0x00, 0x91, // add x0, x0, #1
            0xC0, 0x03, 0x5F, 0xD6, // ret
        ];
        let mut cpu = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN).unwrap();
        cpu.mem_map(0, 0x50000, Prot::ALL).unwrap();
        cpu.mem_map(FAR_THUNK, 0x1000, Prot::ALL).unwrap();
        cpu.mem_write(DATA, routine).unwrap();
        let native = arm64_native("KERNEL32.dll", "BaseThreadInitThunk").unwrap();
        assert!(native.slow);
        let code = placed_arm64(native, FAR_THUNK);
        assert_eq!(code.len() % 8, 0, "the literal 8-byte aligned");
        cpu.mem_write(CODE, &code).unwrap();
        let sp = STACK + 0x800;
        for (reg, value) in [(A::SP, sp), (A::X0, 0), (A::X1, DATA), (A::X2, 41), (A::X29, 0), (A::X30, RETURN)] {
            cpu.reg_write(reg, value).unwrap();
        }
        cpu.emu_start(CODE, FAR_THUNK, 0, 10_000).unwrap();
        assert_eq!(cpu.reg_read(A::PC).unwrap(), FAR_THUNK);
        assert_eq!(cpu.reg_read(A::X0).unwrap(), 42, "ExitThread(the routine's result)");
        // A frame record: the caller's FP and LR (the thread-end thunk).
        assert_eq!(cpu.reg_read(A::SP).unwrap(), sp - 16);
        let mut record = [0u8; 16];
        cpu.mem_read(sp - 16, &mut record).unwrap();
        assert_eq!(u64::from_le_bytes(record[8..].try_into().unwrap()), RETURN);
        assert!(arm64_native("USER32.dll", "BaseThreadInitThunk").is_none());
        assert!(arm64_native("KERNEL32.dll", "TlsGetValue").is_none());
    }
}

#[cfg(all(test, feature = "std", target_arch = "x86_64", target_os = "linux"))]
mod native_tests {
    use super::*;

    /// Run a native leaf on this CPU (x64 calling convention).
    #[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
    fn run(code: &[u8]) -> u64 {
        // SAFETY: a fresh page, written then made executable, called with
        // the x64 Windows convention the code is written for.
        unsafe {
            let page = libc::mmap(core::ptr::null_mut(), 4096, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0);
            assert_ne!(page, libc::MAP_FAILED);
            core::ptr::copy_nonoverlapping(code.as_ptr(), page as *mut u8, code.len());
            assert_eq!(libc::mprotect(page, 4096, libc::PROT_READ | libc::PROT_EXEC), 0);
            let function: extern "win64" fn() -> u64 = core::mem::transmute(page);
            let result = function();
            libc::munmap(page, 4096);
            result
        }
    }

    #[test]
    #[cfg(all(feature = "std", target_arch = "x86_64", target_os = "linux"))]
    fn the_process_heap_is_kernel32s() {
        let native = kernel_native("GetProcessHeap").unwrap();
        assert!(!native.slow);
        assert_eq!(run(native.code), 0x0050_0001);
    }
}
