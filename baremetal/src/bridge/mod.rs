//! The test bridge (#1787): with `\EFI\OTW\BRIDGE.TXT` holding a secret
//! on the partition the kernel came from, a developer on the same local
//! network reads the log, the counters, the processes and the screen,
//! sends keys and the mouse, starts programs as the logged-on user and
//! fetches the files that user may read (`scripts/otw-remote.py`).
//! Without the file nothing listens. `docs/test-bridge.md` says what it
//! is for and what it risks.
//!
//! The protocol is pure code (`proto`, `keys`, `encode`, tested on the
//! host: `tests/baremetal_bridge.rs`); here is the glue: a task that
//! listens (connections only from the card's own subnet, dropped by the
//! card's filter before the stack takes them), takes one request a
//! connection, one connection at a time, within time limits, and carries
//! the request out where the kernel keeps what it asks for.

pub mod encode;
pub mod keys;
pub mod proto;

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use otw_vm::platform::{NetError, Network, SocketId};
use otw_vm::win32::security::sha256::{Hmac, Sha256};

use crate::log;
use crate::sync::SpinLock;
use crate::usb::class::InputEvent;
use crate::{apic, sched};

use proto::{Parsed, Request, Route, Verdict};

/// The log kept for `/log`, while the bridge is on.
const LOG_SIZE: usize = 256 * 1024;
/// The most `/log` sends at once.
const LOG_ANSWER: usize = 128 * 1024;
/// The biggest file `/get` sends.
const MAX_FILE: u64 = 16 << 20;
/// How long a connection has to send its request, and the answer to go.
const REQUEST_US: u64 = 10_000_000;
const ANSWER_US: u64 = 120_000_000;

static ON: AtomicBool = AtomicBool::new(false);
static SECRET: SpinLock<Option<[u8; 32]>> = SpinLock::uncounted(None);
static LOG: SpinLock<encode::Ring<LOG_SIZE>> = SpinLock::uncounted(encode::Ring::new());
/// Log bytes not kept (the ring was being read).
static LOG_LOST: AtomicU64 = AtomicU64::new(0);
/// Command lines `/run` asked for, for the desktop (which has the shell).
static RUNS: SpinLock<VecDeque<String>> = SpinLock::new(VecDeque::new());
/// The card's address and prefix length (`ip << 8 | prefix`; 0: none):
/// what the card's filter lets through, read there without the stack.
static SUBNET: AtomicU64 = AtomicU64::new(0);
static SERVED: AtomicU64 = AtomicU64::new(0);
static REFUSED: AtomicU64 = AtomicU64::new(0);

/// What `BRIDGE.TXT` held (None: there is none): a valid secret switches
/// the bridge on for this boot. Before ExitBootServices.
pub fn found(text: Option<&[u8]>) {
    let Some(text) = text else { return };
    match proto::parse_secret(text) {
        Some(secret) => {
            *SECRET.lock() = Some(secret);
            ON.store(true, Ordering::Release);
            log!("OTW kernel: test bridge: \\EFI\\OTW\\BRIDGE.TXT is there: this computer can be controlled from the local network (port {})", proto::PORT);
        }
        None => log!("OTW kernel: test bridge: \\EFI\\OTW\\BRIDGE.TXT holds no valid secret (64 hex digits): the bridge stays off"),
    }
}

/// Whether the bridge is on this boot.
pub fn on() -> bool {
    ON.load(Ordering::Acquire)
}

/// The log wrote `bytes` (under the log's turn).
pub fn logged(bytes: &[u8]) {
    if !on() {
        return;
    }
    match LOG.try_lock() {
        Some(mut ring) => ring.push(bytes),
        None => {
            LOG_LOST.fetch_add(bytes.len() as u64, Ordering::Relaxed);
        }
    }
}

/// Settings' About page's line, while it is on.
pub fn about() -> Option<String> {
    on().then(|| {
        format!(
            "On (\\EFI\\OTW\\BRIDGE.TXT): this computer can be controlled from the local network, port {}; {} requests served, {} refused",
            proto::PORT,
            SERVED.load(Ordering::Relaxed),
            REFUSED.load(Ordering::Relaxed)
        )
    })
}

/// The next command line `/run` asked for (the desktop runs it).
pub fn take_run() -> Option<String> {
    RUNS.lock().pop_front()
}

/// Start listening, if the bridge is on (once the desktop is up).
pub fn start(boot_unix_time: u64) {
    let Some(secret) = *SECRET.lock() else { return };
    sched::spawn(move || serve(secret, boot_unix_time));
}

/// A nonce of this boot: different at every start (the processor's
/// random numbers where it has them, the clock and the time since start
/// otherwise), so a request recorded at an earlier boot is refused.
fn boot_nonce(boot_unix_time: u64) -> [u8; 8] {
    let mut hash = Sha256::new();
    hash.update(&boot_unix_time.to_le_bytes());
    hash.update(&apic::now_us().to_le_bytes());
    hash.update(&crate::ms_since_start().to_le_bytes());
    #[cfg(target_arch = "x86_64")]
    {
        if core::arch::x86_64::__cpuid(1).ecx & (1 << 30) != 0 {
            for _ in 0..4 {
                let mut value = 0u64;
                // SAFETY: RDRAND is there (CPUID said so).
                if unsafe { core::arch::x86_64::_rdrand64_step(&mut value) } == 1 {
                    hash.update(&value.to_le_bytes());
                }
            }
        }
        // SAFETY: the time stamp counter is always there on x86-64.
        hash.update(&unsafe { core::arch::x86_64::_rdtsc() }.to_le_bytes());
    }
    let digest = hash.finish();
    let mut nonce = [0u8; 8];
    nonce.copy_from_slice(&digest[..8]);
    nonce
}

/// Whether `peer` is on the card's own subnet.
fn in_subnet(peer: SocketAddr) -> bool {
    let SocketAddr::V4(peer) = peer else { return false };
    let kept = SUBNET.load(Ordering::Acquire);
    if kept == 0 {
        return false;
    }
    let (own, prefix) = ((kept >> 8) as u32, (kept & 0xFF) as u32);
    let mask = if prefix == 0 { 0 } else { u32::MAX << (32 - prefix.min(32)) };
    // (A prefix of 0 would be the whole internet: never.)
    prefix >= 8 && u32::from(*peer.ip()) & mask == own & mask
}

/// Keep the card's address for the filter.
fn note_subnet(net: &crate::net::Net) {
    let kept = net.cards().iter().find_map(|c| c.address).map_or(0, |(ip, prefix)| (u64::from(u32::from(ip)) << 8) | u64::from(prefix));
    SUBNET.store(kept, Ordering::Release);
}

fn serve(secret: [u8; 32], boot_unix_time: u64) {
    let key = Hmac::new(&secret);
    let mut guard = proto::Guard::new(boot_nonce(boot_unix_time));
    let net = crate::net::Net;
    while !crate::net::available() {
        sched::sleep_us(1_000_000);
    }
    let listener = loop {
        match net.tcp_listen(SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, proto::PORT))) {
            Ok(id) => break id,
            Err(e) => {
                log!("OTW kernel: test bridge: cannot listen on port {}: {e:?}; trying again", proto::PORT);
                sched::sleep_us(5_000_000);
            }
        }
    };
    note_subnet(&net);
    // Connections from elsewhere are dropped by the card's filter, before
    // the stack takes them.
    net.tcp_filter(listener, Some(Arc::new(in_subnet)));
    log!("OTW kernel: test bridge: listening on port {} for this computer's own subnet", proto::PORT);
    let mut noted_at = apic::now_us();
    loop {
        if apic::now_us() - noted_at > 1_000_000 {
            note_subnet(&net);
            noted_at = apic::now_us();
        }
        match net.tcp_accept(listener) {
            Ok((socket, peer)) if in_subnet(peer) => connection(&net, socket, peer, &key, &mut guard),
            Ok((socket, peer)) => {
                REFUSED.fetch_add(1, Ordering::Relaxed);
                log!("OTW kernel: test bridge: refused {peer}: not on this computer's subnet");
                net.abort(socket);
            }
            Err(_) => sched::sleep_us(20_000),
        }
    }
}

/// Receive one request, check it, carry it out, answer, close.
fn connection(net: &crate::net::Net, socket: SocketId, peer: SocketAddr, key: &Hmac, guard: &mut proto::Guard) {
    let started = apic::now_us();
    let mut buffer: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    let request = loop {
        match proto::parse(&buffer) {
            Parsed::More => {}
            Parsed::Done(request) => break request,
            Parsed::Bad(status, why) => {
                REFUSED.fetch_add(1, Ordering::Relaxed);
                log!("OTW kernel: test bridge: refused a request from {peer}: {why}");
                answer(net, socket, status, why.as_bytes(), None);
                return;
            }
        }
        if apic::now_us() - started > REQUEST_US {
            net.abort(socket);
            return;
        }
        match net.recv(socket, &mut chunk, false) {
            Ok((0, _)) => {
                net.close(socket);
                return;
            }
            Ok((n, _)) => buffer.extend_from_slice(&chunk[..n]),
            Err(NetError::WouldBlock) => sched::sleep_us(5_000),
            Err(_) => {
                net.abort(socket);
                return;
            }
        }
    };
    let verdict = guard.check(key, &request);
    let (status, body) = match verdict {
        Verdict::BadMac => {
            REFUSED.fetch_add(1, Ordering::Relaxed);
            log!("OTW kernel: test bridge: refused {} {} from {peer}: not signed with this computer's secret", request.method, request.path);
            // (Slowly: guessing gains nothing.)
            sched::sleep_us(200_000);
            answer(net, socket, 401, b"not signed with this computer's secret", None);
            return;
        }
        Verdict::OtherBoot | Verdict::Replayed => {
            REFUSED.fetch_add(1, Ordering::Relaxed);
            log!("OTW kernel: test bridge: refused {} {} from {peer}: {}", request.method, request.path, if verdict == Verdict::Replayed { "seen before (its counter is not new)" } else { "made for another start of this computer" });
            (409, Vec::from(&b"stale: ask /hello for this boot and the counter"[..]))
        }
        Verdict::Hello => (200, guard.hello(otw_vm::update::VERSION).into_bytes()),
        Verdict::Fresh => {
            SERVED.fetch_add(1, Ordering::Relaxed);
            carry_out(&request)
        }
    };
    let mac = proto::response_mac(key, status, &request, &body);
    answer(net, socket, status, &body, Some(&mac));
}

/// Send the answer whole (within the time it has), then close.
fn answer(net: &crate::net::Net, socket: SocketId, status: u16, body: &[u8], mac: Option<&[u8; 32]>) {
    let head = proto::response_head(status, body.len(), mac);
    let deadline = apic::now_us() + ANSWER_US;
    if send_all(net, socket, head.as_bytes(), deadline) && send_all(net, socket, body, deadline) {
        net.close(socket);
    } else {
        net.abort(socket);
    }
}

fn send_all(net: &crate::net::Net, socket: SocketId, mut data: &[u8], deadline: u64) -> bool {
    let mut stalled_since = apic::now_us();
    while !data.is_empty() {
        match net.send(socket, &data[..data.len().min(16 * 1024)], None) {
            Ok(n) if n > 0 => {
                data = &data[n..];
                stalled_since = apic::now_us();
            }
            Ok(_) | Err(NetError::WouldBlock) => {
                let now = apic::now_us();
                if now > deadline || now - stalled_since > 15_000_000 {
                    return false;
                }
                sched::sleep_us(2_000);
            }
            Err(_) => return false,
        }
    }
    true
}

fn text(status: u16, text: impl Into<String>) -> (u16, Vec<u8>) {
    (status, text.into().into_bytes())
}

/// Carry out a signed, fresh request: its status and answer.
fn carry_out(request: &Request) -> (u16, Vec<u8>) {
    let Some(route) = proto::route(&request.method, &request.path) else {
        return text(404, "no such request");
    };
    let body = core::str::from_utf8(&request.body).ok();
    match route {
        Route::Hello { .. } => text(400, "hello is asked with boot - and counter 0"),
        Route::Log { since } => {
            let (start, bytes, next) = LOG.lock().since(since, LOG_ANSWER);
            (200, encode::log_answer(start, &bytes, next))
        }
        Route::Stats => (200, stats().into_bytes()),
        Route::Shot => match crate::desktop::bridge::screen() {
            Some((width, height, pixels)) => (200, encode::shot(width, height, &pixels)),
            None => text(503, "nothing on the screen yet"),
        },
        Route::Key => match body.map(keys::key_names) {
            Some(Ok(groups)) => {
                type_groups(&groups);
                text(200, format!("{} keys pressed", groups.len()))
            }
            Some(Err(why)) => text(400, why),
            None => text(400, "the keys are not UTF-8"),
        },
        Route::Type => match body.map(keys::text_keys) {
            Some(Ok(groups)) => {
                type_groups(&groups);
                text(200, format!("{} characters typed", groups.len()))
            }
            Some(Err(why)) => text(400, why),
            None => text(400, "the text is not UTF-8"),
        },
        Route::Move => match proto::two_numbers(&request.body, 10_000) {
            Some((dx, dy)) => {
                pointer(InputEvent::Relative { dx, dy, wheel: 0, pan: 0, buttons: 0 });
                text(200, "moved")
            }
            None => text(400, "send: dx dy"),
        },
        Route::MoveTo => match (proto::two_numbers(&request.body, 100_000), crate::desktop::bridge::screen_size()) {
            (Some((x, y)), Some((width, height))) if x >= 0 && y >= 0 && (x as usize) < width && (y as usize) < height => {
                // A tablet's coordinates, 0..=0x7FFF across the screen.
                let scale = |v: i32, size: usize| ((v as u64 * 0x7FFF).div_ceil(size.max(2) as u64 - 1)).min(0x7FFF) as u16;
                pointer(InputEvent::Absolute { x: scale(x, width), y: scale(y, height), wheel: 0, pan: 0, buttons: 0 });
                text(200, "moved")
            }
            (Some(_), Some((width, height))) => text(400, format!("the screen is {width}x{height}")),
            _ => text(400, "send: x y"),
        },
        Route::Click => match proto::click(&request.body) {
            Some((button, clicks)) => {
                for _ in 0..clicks {
                    pointer(InputEvent::Relative { dx: 0, dy: 0, wheel: 0, pan: 0, buttons: button });
                    sched::sleep_us(30_000);
                    pointer(InputEvent::Relative { dx: 0, dy: 0, wheel: 0, pan: 0, buttons: 0 });
                    sched::sleep_us(60_000);
                }
                text(200, "clicked")
            }
            None => text(400, "send: left, right or middle, and double"),
        },
        Route::Run => run(body),
        Route::Get => get(body),
    }
}

/// Keys into the queue a USB keyboard's go to, a key at a time (as typed:
/// the desktop takes them in turn).
fn type_groups(groups: &[Vec<u8>]) {
    for group in groups {
        let mut events: Vec<InputEvent> = group.iter().map(|&code| InputEvent::Scan(code)).collect();
        crate::usb::push(&mut events);
        sched::sleep_us(8_000);
    }
}

fn pointer(event: InputEvent) {
    crate::usb::push(&mut alloc::vec![event]);
}

/// Ask the desktop to run a command line as the logged-on user types it
/// into Run: unelevated; a program that needs an administrator asks at
/// the machine (UAC), as it does for the user.
fn run(body: Option<&str>) -> (u16, Vec<u8>) {
    let Some(line) = body.map(str::trim).filter(|l| !l.is_empty() && l.len() <= 2048) else {
        return text(400, "send the command line (at most 2048 bytes)");
    };
    if otw_vm::win32::security::store::session().is_none() {
        return text(403, "nobody is logged on");
    }
    let mut runs = RUNS.lock();
    if runs.len() >= 8 {
        return text(503, "the desktop has not taken the programs asked for before");
    }
    runs.push_back(String::from(line));
    log!("OTW kernel: test bridge: asked to run {line}");
    text(200, "asked the desktop to run it as the logged-on user (as Run does); how it went is in the log")
}

/// A file the logged-on user may read, whole, up to 16 MiB.
fn get(body: Option<&str>) -> (u16, Vec<u8>) {
    use otw_vm::win32::security::{access, Decision, FileOp};
    let Some(path) = body.map(str::trim).filter(|p| !p.is_empty() && p.len() <= 1024) else {
        return text(400, "send the file's path (C:\\...)");
    };
    let Some(token) = otw_vm::win32::security::store::session() else {
        return text(403, "nobody is logged on");
    };
    let path = String::from(path);
    let readable = match access::file(&token, FileOp::Read, &path, &|_| false) {
        Decision::Allow => path.clone(),
        Decision::Redirect(store) => store,
        Decision::Deny => {
            log!("OTW kernel: test bridge: refused to send {path}: {} may not read it", token.user.name);
            return text(403, format!("{} may not read it", token.user.name));
        }
    };
    let Some(host) = otw_vm::win32::crt::host_path(readable.as_bytes()) else {
        return text(404, "no such file");
    };
    match otw_vm::platform::fs::metadata(&host) {
        Ok(meta) if meta.is_dir() => return text(400, "a folder"),
        Ok(meta) if meta.len() > MAX_FILE => return text(413, format!("{} bytes: at most {MAX_FILE}", meta.len())),
        Ok(_) => {}
        Err(_) => return text(404, "no such file"),
    }
    match otw_vm::platform::fs::read(&host) {
        Ok(bytes) if bytes.len() as u64 <= MAX_FILE => {
            log!("OTW kernel: test bridge: sent {path} ({} bytes)", bytes.len());
            (200, bytes)
        }
        Ok(_) => text(413, "too big"),
        Err(_) => text(404, "it cannot be read"),
    }
}

/// `/stats`: the kernel, the time, the processors, memory, the network
/// and display counters of the About page, the bridge's own, the
/// processes.
fn stats() -> String {
    use core::fmt::Write;
    let mut out = String::new();
    let now = apic::now_us();
    let _ = writeln!(out, "kernel: {}", otw_vm::update::VERSION);
    let _ = writeln!(out, "uptime: {}", encode::uptime(now));
    let cpus = apic::cpu_count();
    let (all, each) = crate::load::cpu_times(cpus);
    let s = |us: u64| format!("{}.{:03}", us / 1_000_000, us / 1000 % 1000);
    let _ = writeln!(out, "cpus: {cpus}; seconds idle {}, kernel {}, user {}", s(all.idle), s(all.kernel), s(all.user));
    for (i, cpu) in each.iter().enumerate() {
        let _ = writeln!(out, "  cpu {i}: idle {}, kernel {}, user {}", s(cpu.idle), s(cpu.kernel), s(cpu.user));
    }
    let (total, free) = crate::memory();
    let _ = writeln!(out, "kernel memory: {} KiB, {} KiB free", total / 1024, free / 1024);
    let _ = writeln!(out, "input bytes lost: {}", crate::latency::DROPPED.load(Ordering::Relaxed));
    let _ = writeln!(
        out,
        "test bridge: {} served, {} refused, {} log bytes not kept, log at {}",
        SERVED.load(Ordering::Relaxed),
        REFUSED.load(Ordering::Relaxed),
        LOG_LOST.load(Ordering::Relaxed),
        LOG.lock().written()
    );
    let _ = writeln!(out, "\n[network]\n{}", crate::net::summary().unwrap_or_else(|| String::from("no network card this kernel drives")));
    let _ = writeln!(out, "\n[display]\n{}", crate::desktop::bridge::display());
    let _ = write!(out, "\n[processes]\n{}", encode::process_table(&crate::runner::process_rows()));
    out
}
