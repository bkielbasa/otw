//! "Set the time automatically": the clock set from a time server over
//! SNTP (RFC 4330), at start-up and then every hour, as Windows Time does.
//! Whether it is on and which server it asks are kept where Windows Time
//! keeps them (`HKLM\SYSTEM\CurrentControlSet\Services\W32Time\Parameters`:
//! `Type` NTP or NoSync, `NtpServer`).
//!
//! The packets and the schedule are plain functions; `sync` asks a server
//! over UDP (the kernel's task calls `step`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::registry;

pub const PARAMETERS: &str = r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services\W32Time\Parameters";
pub const DEFAULT_SERVER: &str = "time.windows.com";
/// Asked when the chosen server does not answer.
pub const FALLBACK_SERVER: &str = "pool.ntp.org";
/// Seconds from 1900 (NTP's era) to 1970.
const NTP_UNIX: i64 = 2_208_988_800;
/// How often the clock is set while it works, and how soon it is tried
/// again when it did not.
pub const INTERVAL_SECS: i64 = 3600;
pub const RETRY_SECS: i64 = 60;

/// An NTP timestamp (seconds since 1900, 32.32 fixed point) of Unix
/// microseconds.
pub fn timestamp(unix_us: i64) -> u64 {
    let secs = unix_us.div_euclid(1_000_000) + NTP_UNIX;
    let micros = unix_us.rem_euclid(1_000_000) as u64;
    (((secs as u64) & 0xFFFF_FFFF) << 32) | ((micros << 32) / 1_000_000)
}

/// Unix microseconds of an NTP timestamp (era 0, until 2036; later ones
/// wrap into era 1).
pub fn unix_us(timestamp: u64) -> i64 {
    let mut secs = (timestamp >> 32) as i64;
    // Era 1 starts in 2036: small seconds are after it.
    if secs < 0x8000_0000 {
        secs += 1 << 32;
    }
    let micros = ((timestamp & 0xFFFF_FFFF) * 1_000_000) >> 32;
    (secs - NTP_UNIX) * 1_000_000 + micros as i64
}

/// A client's request, sent at `sent_us`: version 4, mode 3 (client),
/// its transmit time set (the server sends it back as the originate time).
pub fn request(sent_us: i64) -> [u8; 48] {
    let mut packet = [0u8; 48];
    packet[0] = 4 << 3 | 3;
    packet[40..48].copy_from_slice(&timestamp(sent_us).to_be_bytes());
    packet
}

/// Why an answer was not taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    Short,
    NotAServer,
    /// Stratum 0: the server says not to ask it (a "kiss of death").
    Kissed(String),
    /// Its own clock is not set (leap indicator 3).
    Unsynchronised,
    /// It answers another request.
    NotOurs,
}

impl core::fmt::Display for Refused {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Short => write!(f, "the answer was too short"),
            Self::NotAServer => write!(f, "the answer was not a time server's"),
            Self::Kissed(code) => write!(f, "the server refused ({code})"),
            Self::Unsynchronised => write!(f, "the server's own clock is not set"),
            Self::NotOurs => write!(f, "the answer was to another request"),
        }
    }
}

/// How far the clock is off (microseconds to add to it), from a server's
/// `answer` to the request sent at `sent_us` and received at
/// `received_us` (both by the clock being set).
pub fn offset(answer: &[u8], sent_us: i64, received_us: i64) -> Result<i64, Refused> {
    if answer.len() < 48 {
        return Err(Refused::Short);
    }
    let (leap, version, mode) = (answer[0] >> 6, (answer[0] >> 3) & 7, answer[0] & 7);
    if !(mode == 4 || mode == 5) || !(1..=4).contains(&version) {
        return Err(Refused::NotAServer);
    }
    let stamp = |at: usize| u64::from_be_bytes(answer[at..at + 8].try_into().unwrap());
    if answer[1] == 0 {
        return Err(Refused::Kissed(String::from_utf8_lossy(&answer[12..16]).trim_end_matches('\0').to_string()));
    }
    if leap == 3 {
        return Err(Refused::Unsynchronised);
    }
    if stamp(24) != timestamp(sent_us) {
        return Err(Refused::NotOurs);
    }
    let (receive, transmit) = (stamp(32), stamp(40));
    if receive == 0 || transmit == 0 {
        return Err(Refused::NotAServer);
    }
    let (t2, t3) = (unix_us(receive), unix_us(transmit));
    Ok(((t2 - sent_us) + (t3 - received_us)) / 2)
}

// ── The settings ─────────────────────────────────────────────────────────

/// Whether the clock is set from the network (on until turned off).
pub fn enabled() -> bool {
    registry::query(PARAMETERS, "Type").is_none_or(|(_, data)| !String::from_utf8_lossy(&data).eq_ignore_ascii_case("NoSync"))
}

/// The server asked (the first of `NtpServer`, without its flags).
pub fn server() -> String {
    registry::query(PARAMETERS, "NtpServer")
        .map(|(_, data)| String::from_utf8_lossy(&data).into_owned())
        .and_then(|list| list.split([' ', ';']).next().map(|s| s.split(',').next().unwrap_or("").trim().to_string()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_SERVER.to_string())
}

pub fn set_enabled(on: bool) {
    registry::set(PARAMETERS, "Type", 1, if on { b"NTP" } else { b"NoSync" });
    if registry::query(PARAMETERS, "NtpServer").is_none() {
        registry::set(PARAMETERS, "NtpServer", 1, format!("{DEFAULT_SERVER},0x9").as_bytes());
    }
    registry::flush();
    if on {
        request_now();
    }
}

// ── When ─────────────────────────────────────────────────────────────────

/// What the last attempt did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// When (Unix seconds, by the clock after it) and from which server
    /// the clock was last set, and by how much it moved (microseconds).
    pub last: Option<(i64, String, i64)>,
    /// Why the last attempt failed, if it did.
    pub error: Option<String>,
}

/// When to ask next: at once at start-up and when asked, every
/// `INTERVAL_SECS` while it works, after `RETRY_SECS` when it did not.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Schedule {
    /// Kernel time (seconds since start) of the next attempt.
    pub next: u64,
    pub status: Status,
}

impl Schedule {
    pub fn due(&self, uptime: u64, asked: bool) -> bool {
        asked || uptime >= self.next
    }

    /// An attempt at `uptime` ended: `result` is the server and offset,
    /// or why not; `now_secs` the clock after it.
    pub fn done(&mut self, uptime: u64, now_secs: i64, result: Result<(String, i64), String>) {
        match result {
            Ok((server, offset)) => {
                self.status = Status { last: Some((now_secs, server, offset)), error: None };
                self.next = uptime + INTERVAL_SECS as u64;
            }
            Err(why) => {
                self.status.error = Some(why);
                self.next = uptime + RETRY_SECS as u64;
            }
        }
    }
}

static SCHEDULE: std::sync::Mutex<Option<Schedule>> = std::sync::Mutex::new(None);
static ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Set the clock at the next step ("Sync now").
pub fn request_now() {
    ASKED.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// What the last attempts did.
pub fn status() -> Status {
    SCHEDULE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref().map(|s| s.status.clone()).unwrap_or_default()
}

/// Ask `server` once: the offset of the clock (microseconds).
pub fn ask(server: &str) -> Result<i64, String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    socket.connect((server, 123u16)).map_err(|e| format!("{server}: {e}"))?;
    socket.set_read_timeout(Some(std::time::Duration::from_secs(3))).map_err(|e| e.to_string())?;
    let sent = super::now_us();
    socket.send(&request(sent)).map_err(|e| e.to_string())?;
    let mut answer = [0u8; 128];
    // A stray datagram is skipped; the right one comes within the timeout.
    for _ in 0..4 {
        let n = socket.recv(&mut answer).map_err(|_| format!("{server} did not answer"))?;
        match offset(&answer[..n], sent, super::now_us()) {
            Err(Refused::NotOurs) => continue,
            other => return other.map_err(|e| format!("{server}: {e}")),
        }
    }
    Err(format!("{server} did not answer"))
}

/// Set the clock from the network now: the server chosen, else the
/// fallback. The server and how far the clock moved, or why not.
pub fn sync() -> Result<(String, i64), String> {
    let chosen = server();
    let mut tried = Vec::new();
    for name in [chosen.as_str(), FALLBACK_SERVER] {
        if tried.contains(&name) {
            continue;
        }
        tried.push(name);
        match ask(name) {
            Ok(offset) => {
                if offset.abs() > 100_000 {
                    super::set_now_us(super::now_us() + offset);
                }
                return Ok((name.to_string(), offset));
            }
            Err(why) if name == FALLBACK_SERVER || chosen == FALLBACK_SERVER => return Err(why),
            Err(_) => {}
        }
    }
    Err("no time server answered".into())
}

/// One step of the kernel's task (every second or so; `uptime` in
/// seconds): set the clock when it is due and turned on.
pub fn step(uptime: u64) {
    let asked = ASKED.swap(false, std::sync::atomic::Ordering::SeqCst);
    let due = SCHEDULE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert_with(Schedule::default).due(uptime, asked);
    if !due || !(enabled() || asked) {
        return;
    }
    let result = sync();
    match &result {
        Ok((server, offset)) => eprintln!("OTW: the clock was set from {server} ({:+} ms)", offset / 1000),
        Err(why) => eprintln!("OTW: the clock was not set from the network: {why}"),
    }
    let now = super::now_secs();
    SCHEDULE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert_with(Schedule::default).done(uptime, now, result);
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// A server's answer: it received at `t2` and sent at `t3`.
    fn answer(request: &[u8; 48], t2: i64, t3: i64) -> [u8; 48] {
        let mut a = [0u8; 48];
        a[0] = 4 << 3 | 4;
        a[1] = 2;
        a[24..32].copy_from_slice(&request[40..48]);
        a[32..40].copy_from_slice(&timestamp(t2).to_be_bytes());
        a[40..48].copy_from_slice(&timestamp(t3).to_be_bytes());
        a
    }

    #[test]
    fn timestamps_count_from_1900() {
        assert_eq!(timestamp(0) >> 32, 2_208_988_800);
        for us in [0i64, 1_764_000_000_123_456, 2_085_978_496_000_000 - 1] {
            assert!((unix_us(timestamp(us)) - us).abs() <= 1, "{us}");
        }
        // After 2036 the seconds wrap into the next era.
        let late = 2_200_000_000_000_000i64;
        assert!((unix_us(timestamp(late)) - late).abs() <= 1);
    }

    #[test]
    fn the_request_is_a_version_4_client() {
        let r = request(1_000_000);
        assert_eq!(r[0], 0x23);
        assert_eq!(&r[1..40], &[0u8; 39]);
        assert_eq!(u64::from_be_bytes(r[40..48].try_into().unwrap()), timestamp(1_000_000));
    }

    #[test]
    fn the_offset_splits_the_round_trip() {
        // The clock is 10 s slow; the packet takes 20 ms each way, the
        // server 5 ms.
        let sent = 1_700_000_000_000_000i64;
        let r = request(sent);
        let t2 = sent + 10_000_000 + 20_000;
        let t3 = t2 + 5_000;
        let received = sent + 45_000;
        let off = offset(&answer(&r, t2, t3), sent, received).unwrap();
        assert!((off - 10_000_000).abs() <= 2, "{off}");
        // A fast clock gives a negative offset.
        let off = offset(&answer(&r, sent - 3_000_000, sent - 3_000_000), sent, sent).unwrap();
        assert!((off + 3_000_000).abs() <= 2);
    }

    #[test]
    fn answers_that_are_not_to_be_trusted_are_refused() {
        let sent = 1_700_000_000_000_000i64;
        let r = request(sent);
        let good = answer(&r, sent, sent);
        assert_eq!(offset(&good[..40], sent, sent), Err(Refused::Short));
        let mut client = good;
        client[0] = 4 << 3 | 3;
        assert_eq!(offset(&client, sent, sent), Err(Refused::NotAServer));
        let mut kiss = good;
        kiss[1] = 0;
        kiss[12..16].copy_from_slice(b"RATE");
        assert_eq!(offset(&kiss, sent, sent), Err(Refused::Kissed("RATE".into())));
        let mut unset = good;
        unset[0] |= 3 << 6;
        assert_eq!(offset(&unset, sent, sent), Err(Refused::Unsynchronised));
        assert_eq!(offset(&answer(&request(sent + 1), sent, sent), sent, sent), Err(Refused::NotOurs));
        let mut empty = good;
        empty[40..48].fill(0);
        assert_eq!(offset(&empty, sent, sent), Err(Refused::NotAServer));
    }

    #[test]
    fn the_schedule_asks_at_start_hourly_and_again_soon_after_a_failure() {
        let mut s = Schedule::default();
        assert!(s.due(0, false), "at start-up");
        s.done(5, 1000, Ok(("time.windows.com".into(), 1500)));
        assert!(!s.due(100, false));
        assert!(s.due(100, true), "Sync now");
        assert!(s.due(5 + INTERVAL_SECS as u64, false));
        s.done(4000, 2000, Err("time.windows.com did not answer".into()));
        assert_eq!(s.next, 4000 + RETRY_SECS as u64);
        // The last success is still said, with the failure.
        assert_eq!(s.status.last.as_ref().unwrap().1, "time.windows.com");
        assert!(s.status.error.is_some());
    }

    #[test]
    fn the_setting_is_windows_times() {
        let root = std::env::temp_dir().join(format!("otw-sntp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.clone()));
        assert!(enabled(), "on until turned off");
        assert_eq!(server(), DEFAULT_SERVER);
        set_enabled(false);
        assert!(!enabled());
        assert_eq!(registry::query(PARAMETERS, "Type").unwrap().1, b"NoSync");
        registry::set(PARAMETERS, "NtpServer", 1, b"pool.ntp.org,0x9 time.example");
        assert_eq!(server(), "pool.ntp.org");
        set_enabled(true);
        assert!(enabled());
        ASKED.store(false, std::sync::atomic::Ordering::SeqCst);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
