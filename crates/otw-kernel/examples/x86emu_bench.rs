//! How fast the x86 interpreter runs loops typical of real code (#1340):
//! instructions per second, through a flat memory (the interpreter
//! alone) and through the aarch64 kernel's `x86guest::Guest` (its page
//! cache, generation checks and x86-ordered loads and stores).
//!
//! `cargo run --release -p otw-kernel --no-default-features --features std
//! --example x86emu_bench [-- NAME [SECONDS [flat|guest [FILE]]]]`;
//! with a name, only that loop runs, for as long as asked (with a FILE, on
//! an ARM64 Mac, sampled by its own profiler into it).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use otw_kernel::x86emu::{reg, Cpu, Exit, Fault, Access, Memory, Mode};
use otw_kernel::x86guest::{Guest, Pages, Readers, PAGE};

const BASE: u64 = 0x10000;
const SIZE: usize = 0x40000;
const CODE: u64 = BASE;
const SRC: u64 = BASE + 0x10000;
const DST: u64 = BASE + 0x20000;
const STACK: u64 = BASE + 0x3F000;

/// The interpreter alone: one flat buffer, nothing but bounds checked.
struct Flat(Vec<u8>);

impl Flat {
    fn at(&self, address: u64, len: usize, access: Access) -> Result<usize, Fault> {
        let offset = address.wrapping_sub(BASE) as usize;
        if offset < SIZE && offset + len <= SIZE {
            Ok(offset)
        } else {
            Err(Fault { address, access })
        }
    }
}

impl Memory for Flat {
    fn read(&mut self, address: u64, buf: &mut [u8]) -> Result<(), Fault> {
        let at = self.at(address, buf.len(), Access::Read)?;
        buf.copy_from_slice(&self.0[at..at + buf.len()]);
        Ok(())
    }

    fn write(&mut self, address: u64, data: &[u8]) -> Result<(), Fault> {
        let at = self.at(address, data.len(), Access::Write)?;
        self.0[at..at + data.len()].copy_from_slice(data);
        Ok(())
    }

    fn fetch(&mut self, address: u64, buf: &mut [u8]) -> Result<usize, Fault> {
        let at = self.at(address, 1, Access::Execute)?;
        let n = buf.len().min(SIZE - at);
        buf[..n].copy_from_slice(&self.0[at..at + n]);
        Ok(n)
    }

    fn fetch_window(&mut self, address: u64, buf: &mut [u8; 16]) -> Result<usize, Fault> {
        let at = self.at(address, 1, Access::Execute)?;
        if at + 16 <= SIZE {
            *buf = self.0[at..at + 16].try_into().unwrap();
            return Ok(15);
        }
        self.fetch(address, &mut buf[..15])
    }
}

/// The kernel's view: pages of one frame-aligned buffer.
struct Space {
    frames: Vec<u8>,
    generation: AtomicU64,
    split: AtomicBool,
    readers: Readers,
}

impl Pages for Space {
    fn user_page(&self, page: u64, _write: bool, _execute: bool) -> Option<usize> {
        let offset = page.wrapping_sub(BASE) as usize;
        (offset < SIZE).then(|| self.frames.as_ptr() as usize + offset)
    }

    fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    fn split_lock(&self) -> &AtomicBool {
        &self.split
    }

    fn readers(&self) -> &Readers {
        &self.readers
    }
}

struct Bench {
    name: &'static str,
    long: bool,
    code: &'static [u8],
    setup: fn(&mut Cpu),
}

const BENCHES: &[Bench] = &[
    // l: mov al, [esi]; mov [edi], al; inc esi; inc edi; dec ecx; jnz l; hlt
    Bench {
        name: "memcpy8",
        long: false,
        code: &[0x8A, 0x06, 0x88, 0x07, 0x46, 0x47, 0x49, 0x75, 0xF7, 0xF4],
        setup: |cpu| {
            cpu.gpr[reg::ESI] = SRC;
            cpu.gpr[reg::EDI] = DST;
            cpu.gpr[reg::ECX] = 4096;
        },
    },
    // l: mov eax, [esi]; add esi, 4; test eax, eax; jnz l; hlt
    Bench {
        name: "strlen32",
        long: false,
        code: &[0x8B, 0x06, 0x83, 0xC6, 0x04, 0x85, 0xC0, 0x75, 0xF7, 0xF4],
        setup: |cpu| cpu.gpr[reg::ESI] = SRC,
    },
    // l: add eax, [ebx+ecx*4-4]; dec ecx; jnz l; hlt
    Bench {
        name: "sum-sib",
        long: false,
        code: &[0x03, 0x44, 0x8B, 0xFC, 0x49, 0x75, 0xF9, 0xF4],
        setup: |cpu| {
            cpu.gpr[reg::EBX] = SRC;
            cpu.gpr[reg::ECX] = 4096;
        },
    },
    // l: push ecx; push 5; call f; add esp, 8; dec ecx; jnz l; hlt
    // f: push ebp; mov ebp, esp; mov eax, [ebp+8]; add eax, [ebp+12];
    //    pop ebp; ret
    Bench {
        name: "calls",
        long: false,
        code: &[
            0x51, 0x6A, 0x05, 0xE8, 0x07, 0, 0, 0, 0x83, 0xC4, 0x08, 0x49, 0x75, 0xF2, 0xF4, 0x55, 0x89, 0xE5, 0x8B, 0x45, 0x08, 0x03, 0x45,
            0x0C, 0x5D, 0xC3,
        ],
        setup: |cpu| {
            cpu.gpr[reg::ESP] = STACK;
            cpu.gpr[reg::ECX] = 1024;
        },
    },
    // l: movdqu xmm0, [esi]; paddd xmm0, xmm1; movdqu [edi], xmm0;
    //    add esi, 16; add edi, 16; dec ecx; jnz l; hlt
    Bench {
        name: "sse",
        long: false,
        code: &[
            0xF3, 0x0F, 0x6F, 0x06, 0x66, 0x0F, 0xFE, 0xC1, 0xF3, 0x0F, 0x7F, 0x07, 0x83, 0xC6, 0x10, 0x83, 0xC7, 0x10, 0x49, 0x75, 0xEB, 0xF4,
        ],
        setup: |cpu| {
            cpu.gpr[reg::ESI] = SRC;
            cpu.gpr[reg::EDI] = DST;
            cpu.gpr[reg::ECX] = 1024;
        },
    },
    // l: mov al, [rsi]; mov [rdi], al; inc rsi; inc rdi; dec ecx; jnz l; hlt
    Bench {
        name: "memcpy8-x64",
        long: true,
        code: &[0x8A, 0x06, 0x88, 0x07, 0x48, 0xFF, 0xC6, 0x48, 0xFF, 0xC7, 0xFF, 0xC9, 0x75, 0xF2, 0xF4],
        setup: |cpu| {
            cpu.gpr[reg::ESI] = SRC;
            cpu.gpr[reg::EDI] = DST;
            cpu.gpr[reg::ECX] = 4096;
        },
    },
];

/// The memory every loop starts from: its code, nonzero source words
/// with a zero at 16 KiB (the strlen's end).
fn image(code: &[u8]) -> Vec<u8> {
    let mut m = vec![0u8; SIZE];
    m[..code.len()].copy_from_slice(code);
    let src = (SRC - BASE) as usize;
    for (i, b) in m[src..src + 0x4000].iter_mut().enumerate() {
        *b = (i as u8) | 1;
    }
    m[src + 0x4000..src + 0x4004].fill(0);
    m
}

/// Runs the loop to its `hlt` again and again for `seconds`: the
/// instructions per second.
fn run(bench: &Bench, seconds: f64, mut once: impl FnMut(&mut Cpu) -> Exit) -> f64 {
    let mut cpu = Cpu::new();
    if bench.long {
        cpu.mode = Mode::Long64;
    }
    let started = Instant::now();
    let until = started + Duration::from_secs_f64(seconds);
    let mut retired = 0;
    while Instant::now() < until {
        cpu.rip = CODE;
        (bench.setup)(&mut cpu);
        cpu.retired = 0;
        loop {
            match once(&mut cpu) {
                Exit::Limit => continue,
                Exit::Halt => break,
                exit => panic!("{}: {exit:?} at {:#x}", bench.name, cpu.rip),
            }
        }
        retired += cpu.retired;
    }
    retired as f64 / started.elapsed().as_secs_f64()
}

fn flat(bench: &Bench, seconds: f64) -> f64 {
    let mut memory = Flat(image(bench.code));
    run(bench, seconds, |cpu| cpu.run(&mut memory, 200_000))
}

fn guest(bench: &Bench, seconds: f64) -> f64 {
    let mut frames = vec![0u8; SIZE + PAGE as usize];
    let aligned = (PAGE as usize - frames.as_ptr() as usize % PAGE as usize) % PAGE as usize;
    frames.drain(..aligned);
    frames.truncate(SIZE);
    frames.copy_from_slice(&image(bench.code));
    let space = Space { frames, generation: AtomicU64::new(1), split: AtomicBool::new(false), readers: Readers::new() };
    // A Guest per run of 200000 instructions at most, as the kernel makes.
    run(bench, seconds, |cpu| cpu.run(&mut Guest::new(&space, bench.long, 0), 200_000))
}

/// A sampling profiler for one loop on an ARM64 Mac: SIGPROF every
/// 100 µs of CPU time notes the interrupted PC and LR; `profile` writes
/// them (as offsets in the image, for `atos -i`) to `FILE`.
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod profile {
    use std::sync::atomic::{AtomicUsize, Ordering};

    const MAX: usize = 1 << 20;
    static SAMPLES: [[AtomicUsize; 2]; MAX] = [const { [AtomicUsize::new(0), AtomicUsize::new(0)] }; MAX];
    static COUNT: AtomicUsize = AtomicUsize::new(0);

    extern "C" {
        fn _dyld_get_image_vmaddr_slide(image: u32) -> isize;
    }

    extern "C" fn on_prof(_: libc::c_int, _: *mut libc::siginfo_t, context: *mut libc::c_void) {
        // ucontext_t's uc_mcontext (at 48) points at the thread state:
        // PC at 272 and LR at 256 (xnu's arm64 _structs.h).
        // SAFETY: the kernel's context of the interrupted thread.
        let (pc, lr) = unsafe {
            let mcontext = *(context.cast::<u8>().add(48) as *const *const u8);
            (*(mcontext.add(272) as *const usize), *(mcontext.add(256) as *const usize))
        };
        let i = COUNT.fetch_add(1, Ordering::Relaxed);
        if i < MAX {
            SAMPLES[i][0].store(pc, Ordering::Relaxed);
            SAMPLES[i][1].store(lr, Ordering::Relaxed);
        }
    }

    pub fn start() {
        // SAFETY: a handler that only stores to atomics; a CPU-time timer.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = on_prof as *const () as usize;
            action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
            libc::sigaction(libc::SIGPROF, &action, std::ptr::null_mut());
            let every = libc::timeval { tv_sec: 0, tv_usec: 100 };
            let timer = libc::itimerval { it_interval: every, it_value: every };
            libc::setitimer(libc::ITIMER_PROF, &timer, std::ptr::null_mut());
        }
    }

    pub fn write(file: &str) {
        // SAFETY: as above; the timer stopped.
        let slide = unsafe {
            let off = libc::itimerval { it_interval: libc::timeval { tv_sec: 0, tv_usec: 0 }, it_value: libc::timeval { tv_sec: 0, tv_usec: 0 } };
            libc::setitimer(libc::ITIMER_PROF, &off, std::ptr::null_mut());
            _dyld_get_image_vmaddr_slide(0)
        };
        let n = COUNT.load(Ordering::Relaxed).min(MAX);
        let mut out = format!("load {:#x}\n", 0x1_0000_0000usize.wrapping_add(slide as usize));
        for s in &SAMPLES[..n] {
            out += &format!("{:#x} {:#x}\n", s[0].load(Ordering::Relaxed), s[1].load(Ordering::Relaxed));
        }
        std::fs::write(file, out).unwrap();
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(name) = args.first() {
        let bench = BENCHES.iter().find(|b| b.name == name).expect("a loop's name");
        let seconds = args.get(1).map_or(10.0, |s| s.parse().unwrap());
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        if args.len() > 3 {
            profile::start();
        }
        let ips = match args.get(2).map(String::as_str) {
            Some("flat") => flat(bench, seconds),
            _ => guest(bench, seconds),
        };
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        if let Some(file) = args.get(3) {
            profile::write(file);
        }
        println!("{name}: {:.1} M/s", ips / 1e6);
        return;
    }
    println!("{:<12} {:>10} {:>10}", "M/s", "flat", "guest");
    let mut sums = [0.0; 2];
    for bench in BENCHES {
        let r = [flat(bench, 1.0), guest(bench, 1.0)].map(|ips| ips / 1e6);
        sums[0] += r[0];
        sums[1] += r[1];
        println!("{:<12} {:>10.1} {:>10.1}", bench.name, r[0], r[1]);
    }
    let n = BENCHES.len() as f64;
    println!("{:<12} {:>10.1} {:>10.1}", "mean", sums[0] / n, sums[1] / n);
}
