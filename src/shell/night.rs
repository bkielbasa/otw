//! Night light (#551): the screen warmer in the evening. The colours are
//! changed only on their way to the screen (the desktop's scan-out,
//! `baremetal/src/desktop.rs`, with a [`Tint`]): the frame the shell
//! composes, the screenshots and screen captures made from it and what
//! programs read back from the screen stay untinted, as on Windows, where
//! night light is a change of the display's gamma ramp.
//!
//! The user turns it on and off (the quick settings' tile) and chooses a
//! strength and a schedule (Settings, Display): from sunset to sunrise
//! where the time zone's place is, or set hours. A schedule turns it on
//! when its time starts and off when it ends; between those the user's
//! own switch stays as they left it. It changes over [`RAMP`], not at
//! once.
//!
//! Kept in the user's profile beside airplane mode
//! (`HKCU\Software\OTW\QuickSettings`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::time::{Duration, Instant};

use crate::win32::clock::{self, zone::Zone};
use crate::win32::gfx::Rgb;
use crate::win32::registry;

/// How long night light takes to come on or go off.
pub const RAMP: Duration = Duration::from_secs(2);
/// The strength when the user chose none.
pub const DEFAULT_STRENGTH: u8 = 50;
/// The set hours when the user chose none: 21:00 to 7:00.
pub const DEFAULT_HOURS: (u16, u16) = (21 * 60, 7 * 60);

// ── The colours ─────────────────────────────────────────────────────────

/// What `strength` (0 to 100 %) keeps of each channel, in 256ths: red
/// whole, green to 60 % and blue to 25 % at full strength (about 1900 K,
/// a candle's warmth), in a straight line between.
pub fn gains(strength: u8) -> (u16, u16, u16) {
    let s = u32::from(strength.min(100));
    let keep = |lost_at_full: u32| (256 - (lost_at_full * s + 50) / 100) as u16;
    (256, keep(102), keep(192))
}

/// The colour transform of one strength: a table per channel.
#[derive(Clone)]
pub struct Tint {
    pub strength: u8,
    red: [u8; 256],
    green: [u8; 256],
    blue: [u8; 256],
}

impl core::fmt::Debug for Tint {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Tint({} %)", self.strength)
    }
}

impl Tint {
    pub fn new(strength: u8) -> Self {
        let (r, g, b) = gains(strength);
        let table = |gain: u16| core::array::from_fn(|v| ((v as u32 * u32::from(gain) + 128) >> 8).min(255) as u8);
        Self { strength: strength.min(100), red: table(r), green: table(g), blue: table(b) }
    }

    /// Nothing changes (night light off).
    pub fn is_identity(&self) -> bool {
        self.strength == 0
    }

    /// A pixel 0x00RRGGBB (`bgr`: as a BGR screen has it), or as an RGB
    /// screen has it (0x00BBGGRR), warmed.
    pub fn pixel(&self, p: u32, bgr: bool) -> u32 {
        let (hi, mid, lo) = ((p >> 16) as usize & 0xFF, (p >> 8) as usize & 0xFF, p as usize & 0xFF);
        let (hi, lo) = if bgr { (self.red[hi], self.blue[lo]) } else { (self.blue[hi], self.red[lo]) };
        u32::from(hi) << 16 | u32::from(self.green[mid]) << 8 | u32::from(lo)
    }

    /// The pixels `source` as they go to the screen, into `out`: the
    /// source itself (what the desktop keeps as shown, what screenshots
    /// and programs read) is not touched.
    pub fn row(&self, source: &[u32], out: &mut [u32], bgr: bool) {
        for (target, &p) in out.iter_mut().zip(source) {
            *target = self.pixel(p, bgr);
        }
    }

    /// A colour as the screen shows it.
    pub fn rgb(&self, colour: Rgb) -> Rgb {
        self.pixel(colour, true)
    }
}

// ── When ────────────────────────────────────────────────────────────────

/// When night light turns itself on and off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Schedule {
    /// Only when the user turns it on.
    #[default]
    Off,
    /// From sunset to sunrise where the time zone's place is.
    Sun,
    /// From `on` to `off`, minutes of the day (`off` before `on`: across
    /// midnight).
    Hours { on: u16, off: u16 },
}

/// Whether minute `minute` of the day is within `on` to `off` (from `on`,
/// up to but not at `off`; across midnight when `off` comes first; never
/// when they are the same).
pub fn within(minute: u16, on: u16, off: u16) -> bool {
    if on <= off {
        on <= minute && minute < off
    } else {
        minute >= on || minute < off
    }
}

/// The sun on a day at a place: rises and sets, or stays up or down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sun {
    /// Sunrise and sunset, minutes after midnight UTC of the day (may be
    /// below 0 or past 1440 far from Greenwich).
    Rises { rise: f64, set: f64 },
    /// It does not set (midsummer near a pole).
    Up,
    /// It does not rise (midwinter there).
    Down,
}

/// Sunrise and sunset on `day` (days since 1970) at latitude `lat` and
/// longitude `lon` (degrees, north and east positive): NOAA's
/// approximation (the equation of time and the declination from the day
/// of the year, the sun's centre 0.833 degrees below the horizon for
/// refraction and its disc), good to a few minutes.
pub fn sun(day: i64, lat: f64, lon: f64) -> Sun {
    let (year, _, _) = clock::civil_from_days(day);
    let day_of_year = (day - clock::days_from_civil(year, 1, 1)) as f64;
    let days_in_year = if clock::is_leap(year) { 366.0 } else { 365.0 };
    let pi = core::f64::consts::PI;
    let gamma = 2.0 * pi / days_in_year * day_of_year;
    let eqtime = 229.18 * (0.000075 + 0.001868 * gamma.cos() - 0.032077 * gamma.sin() - 0.014615 * (2.0 * gamma).cos() - 0.040849 * (2.0 * gamma).sin());
    let decl = 0.006918 - 0.399912 * gamma.cos() + 0.070257 * gamma.sin() - 0.006758 * (2.0 * gamma).cos() + 0.000907 * (2.0 * gamma).sin()
        - 0.002697 * (3.0 * gamma).cos()
        + 0.00148 * (3.0 * gamma).sin();
    let lat = lat.to_radians();
    let cos_ha = (90.833f64.to_radians().cos()) / (lat.cos() * decl.cos()) - lat.tan() * decl.tan();
    if cos_ha < -1.0 {
        return Sun::Up;
    }
    if cos_ha > 1.0 {
        return Sun::Down;
    }
    let ha = cos_ha.acos().to_degrees();
    Sun::Rises { rise: 720.0 - 4.0 * (lon + ha) - eqtime, set: 720.0 - 4.0 * (lon - ha) - eqtime }
}

/// Where a time zone's principal place is (degrees north and east): the
/// tz database's, for the zones Windows has; none for UTC and the
/// "UTC-11" kind.
pub fn place(zone: &Zone) -> Option<(f64, f64)> {
    let name = clock::zone::iana_name(zone)?;
    clock::zone_places::COORDINATES.iter().find(|(n, _, _)| *n == name).map(|&(_, lat, lon)| (f64::from(lat) / 60.0, f64::from(lon) / 60.0))
}

/// Sunset and sunrise as local minutes of the day for the local day
/// `day` (days since 1970), the zone `bias` (minutes to add to local
/// time for UTC) at `place`. None where the sun does not rise or set.
pub fn local_sun(day: i64, place: (f64, f64), bias: i32) -> Sun {
    match sun(day, place.0, place.1) {
        Sun::Rises { rise, set } => {
            let local = |m: f64| (m - f64::from(bias)).rem_euclid(1440.0);
            Sun::Rises { rise: local(rise), set: local(set) }
        }
        other => other,
    }
}

/// Whether the schedule wants night light on at `utc_us` in `zone`
/// (None: no schedule, or none that can be followed: a zone without a
/// place has no sunset).
pub fn scheduled(schedule: Schedule, zone: &Zone, utc_us: i64) -> Option<bool> {
    let local_us = clock::zone::to_local_us(zone, utc_us);
    let minute = (local_us.div_euclid(60_000_000).rem_euclid(1440)) as u16;
    match schedule {
        Schedule::Off => None,
        Schedule::Hours { on, off } => Some(within(minute, on, off)),
        Schedule::Sun => {
            let day = local_us.div_euclid(86_400_000_000);
            let bias = clock::zone::bias_at(zone, utc_us.div_euclid(1_000_000));
            Some(match local_sun(day, place(zone)?, bias) {
                Sun::Rises { rise, set } => within(minute, set.round() as u16 % 1440, rise.round() as u16 % 1440),
                Sun::Up => false,
                Sun::Down => true,
            })
        }
    }
}

// ── The user's choices ──────────────────────────────────────────────────

/// Night light as the user left it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub on: bool,
    /// 0 to 100 %.
    pub strength: u8,
    pub schedule: Schedule,
}

impl Default for Settings {
    fn default() -> Self {
        Self { on: false, strength: DEFAULT_STRENGTH, schedule: Schedule::Off }
    }
}

fn dword(key: &str, name: &str) -> Option<u32> {
    let (_, data) = registry::query(key, name)?;
    Some(u32::from_le_bytes(data.get(..4)?.try_into().ok()?))
}

const REG_DWORD: u32 = 4;

impl Settings {
    /// As kept under `key` (the quick settings' key of the user):
    /// `NightLight`, `NightLightStrength`, `NightLightSchedule` (0 none,
    /// 1 sunset to sunrise, 2 set hours) and `NightLightHours` (the
    /// minute it turns on in the low word, off in the high one).
    pub fn load(key: &str) -> Self {
        let mut settings = Self::default();
        settings.on = dword(key, "NightLight").unwrap_or(0) != 0;
        settings.strength = dword(key, "NightLightStrength").map_or(DEFAULT_STRENGTH, |s| s.min(100) as u8);
        let hours = dword(key, "NightLightHours").map_or(DEFAULT_HOURS, |h| ((h & 0xFFFF) as u16 % 1440, (h >> 16) as u16 % 1440));
        settings.schedule = match dword(key, "NightLightSchedule") {
            Some(1) => Schedule::Sun,
            Some(2) => Schedule::Hours { on: hours.0, off: hours.1 },
            _ => Schedule::Off,
        };
        settings
    }

    pub fn save(&self, key: &str) {
        let set = |name: &str, value: u32| registry::set(key, name, REG_DWORD, &value.to_le_bytes());
        set("NightLight", u32::from(self.on));
        set("NightLightStrength", u32::from(self.strength));
        let (kind, hours) = match self.schedule {
            Schedule::Off => (0, None),
            Schedule::Sun => (1, None),
            Schedule::Hours { on, off } => (2, Some((on, off))),
        };
        set("NightLightSchedule", kind);
        if let Some((on, off)) = hours {
            set("NightLightHours", u32::from(on) | u32::from(off) << 16);
        }
        registry::flush();
    }
}

// ── On the screen ───────────────────────────────────────────────────────

/// Night light as it is shown: the user's settings, what the schedule
/// said last, and the strength on its way from one level to another.
#[derive(Clone, Debug, Default)]
pub struct State {
    pub settings: Settings,
    /// What the schedule wanted when last asked (a change of it turns
    /// night light on or off).
    pub scheduled: Option<bool>,
    /// (from, to, since): the strength changing.
    ramp: Option<(u8, u8, Instant)>,
    /// The strength shown when nothing changes.
    level: u8,
}

impl State {
    pub fn new(settings: Settings) -> Self {
        let level = if settings.on { settings.strength } else { 0 };
        Self { settings, scheduled: None, ramp: None, level }
    }

    /// The strength wanted now.
    pub fn target(&self) -> u8 {
        if self.settings.on {
            self.settings.strength
        } else {
            0
        }
    }

    /// The strength on the screen at `now`.
    pub fn strength(&self, now: Instant) -> u8 {
        match self.ramp {
            Some((from, to, since)) => {
                let gone = now.saturating_duration_since(since);
                if gone >= RAMP {
                    return to;
                }
                let t = gone.as_millis() as i32 * 1000 / RAMP.as_millis() as i32;
                (i32::from(from) + (i32::from(to) - i32::from(from)) * t / 1000) as u8
            }
            None => self.level,
        }
    }

    /// Whether the strength is still changing at `now`.
    pub fn changing(&self, now: Instant) -> bool {
        self.ramp.is_some_and(|(_, _, since)| now.saturating_duration_since(since) < RAMP)
    }

    /// New settings (the tile, Settings): the screen goes to their
    /// strength over [`RAMP`] (`at_once`: no ramp).
    pub fn change(&mut self, settings: Settings, now: Instant, at_once: bool) {
        let from = self.strength(now);
        self.settings = settings;
        let to = self.target();
        self.level = to;
        self.ramp = (!at_once && from != to).then_some((from, to, now));
    }

    /// The schedule asked at `utc_us` in `zone`: when what it wants
    /// changed since last asked (its time started or ended), night light
    /// follows it. Returns whether the settings changed (to be kept).
    pub fn follow_schedule(&mut self, zone: &Zone, utc_us: i64, now: Instant, at_once: bool) -> bool {
        let wanted = scheduled(self.settings.schedule, zone, utc_us);
        let before = core::mem::replace(&mut self.scheduled, wanted);
        match wanted {
            Some(on) if before != Some(on) && self.settings.on != on => {
                self.change(Settings { on, ..self.settings }, now, at_once);
                true
            }
            _ => false,
        }
    }
}

// ── The shell's side ─────────────────────────────────────────────────────

/// How often the shell asks the schedule.
const SCHEDULE_POLL: Duration = Duration::from_secs(10);

impl super::Shell {
    /// The user's night light, as they left it (at log-on, and at the
    /// start): shown at once, without a ramp.
    pub(super) fn load_night(&mut self) {
        self.night = State::new(Settings::load(&self.quick_key()));
        self.night_checked = None;
    }

    /// New night light settings (the tile, Settings): shown over
    /// [`RAMP`] and kept as the user's.
    pub(super) fn set_night(&mut self, settings: Settings) {
        // Reduce motion (#553): at once.
        self.night.change(settings, crate::shell::now(), !crate::win32::access::animation());
        settings.save(&self.quick_key());
    }

    /// Night light's settings as they are now.
    pub fn night_settings(&self) -> Settings {
        self.night.settings
    }

    /// The strength the screen shows at `now` (0: off): the desktop warms
    /// what it sends to the screen by it ([`Tint`]), and nothing else.
    pub fn night_strength(&self, now: Instant) -> u8 {
        self.night.strength(now)
    }

    /// Today's sunset and sunrise where the time zone is, in words, for
    /// the Display page (or why there are none).
    pub(super) fn sun_words(&self) -> String {
        let zone = clock::zone::current();
        let Some(at) = place(&zone) else {
            return "Your time zone has no place to take sunset from: choose set hours.".into();
        };
        let utc_us = clock::now_us();
        let local_us = clock::zone::to_local_us(&zone, utc_us);
        let bias = clock::zone::bias_at(&zone, utc_us.div_euclid(1_000_000));
        let city = zone.display.split(") ").nth(1).and_then(|c| c.split(',').next()).unwrap_or("your time zone").to_string();
        let time = |m: f64| {
            let m = m.round() as i64 % 1440;
            format!("{:02}:{:02}", m / 60, m % 60)
        };
        match local_sun(local_us.div_euclid(86_400_000_000), at, bias) {
            Sun::Rises { rise, set } => format!("Today in {city}: sunset {}, sunrise {}.", time(set), time(rise)),
            Sun::Up => format!("Today in {city} the sun does not set."),
            Sun::Down => format!("Today in {city} the sun does not rise."),
        }
    }

    /// The schedule's time started or ended: night light follows.
    /// Returns whether it changed.
    pub(super) fn poll_night(&mut self, now: Instant) -> bool {
        if self.night.settings.schedule == Schedule::Off || self.night_checked.is_some_and(|at| now.saturating_duration_since(at) < SCHEDULE_POLL) {
            return false;
        }
        self.night_checked = Some(now);
        let changed = self.night.follow_schedule(&clock::zone::current(), clock::now_us(), now, !crate::win32::access::animation());
        if changed {
            self.night.settings.save(&self.quick_key());
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn the_transform_warms_by_the_strength() {
        assert_eq!(gains(0), (256, 256, 256));
        assert_eq!(gains(100), (256, 154, 64));
        assert_eq!(gains(50), (256, 205, 160));
        assert_eq!(gains(200), gains(100), "at most full");
        let off = Tint::new(0);
        assert!(off.is_identity());
        for p in [0x000000, 0xFFFFFF, 0x123456, 0x80FF01] {
            assert_eq!(off.pixel(p, true), p, "off: as it is");
            assert_eq!(off.pixel(p, false), p);
        }
        let full = Tint::new(100);
        // White becomes warm: red whole, green and blue less, blue least.
        assert_eq!(full.rgb(0xFFFFFF), 0xFF9940);
        assert_eq!(full.rgb(0x000000), 0x000000, "black stays black");
        assert_eq!(full.rgb(0xFF0000), 0xFF0000, "red stays red");
        let half = Tint::new(50);
        let warm = |c: u32| ((c >> 16) & 0xFF, (c >> 8) & 0xFF, c & 0xFF);
        let (r, g, b) = warm(half.rgb(0xFFFFFF));
        assert!(r == 255 && g > 0x99 && g < 255 && b > 0x40 && b < g, "{r} {g} {b}");
        // Stronger is warmer, step by step.
        let blues: Vec<u32> = (0..=100).step_by(10).map(|s| Tint::new(s).rgb(0x0000FF) & 0xFF).collect();
        assert!(blues.windows(2).all(|w| w[0] > w[1]), "{blues:?}");
        // An RGB screen has blue in the high byte.
        assert_eq!(full.pixel(0xFFFFFF, false), 0x4099FF);
        assert_eq!(full.pixel(0x0000FF, false), 0x0000FF, "red (low byte there) whole");
    }

    /// #551: what goes to the screen is warmed; the pixels it was made
    /// from (the desktop's copy, which screenshots, captures and programs
    /// read) are not.
    #[test]
    fn the_scan_out_leaves_its_source_untinted() {
        let source = vec![0xFFFFFF, 0x336699, 0x000000];
        let kept = source.clone();
        let mut out = vec![0; 3];
        Tint::new(80).row(&source, &mut out, true);
        assert_eq!(source, kept);
        assert_ne!(out[0], source[0]);
        assert_eq!(out[2], 0);
        assert_eq!(out[1], Tint::new(80).rgb(0x336699));
    }

    #[test]
    fn set_hours_run_across_midnight() {
        let (on, off) = (21 * 60, 7 * 60);
        assert!(within(21 * 60, on, off), "from its start");
        assert!(within(23 * 60 + 59, on, off));
        assert!(within(0, on, off), "midnight");
        assert!(within(6 * 60 + 59, on, off));
        assert!(!within(7 * 60, on, off), "not at its end");
        assert!(!within(12 * 60, on, off));
        // The same day.
        assert!(within(14 * 60, 13 * 60, 15 * 60) && !within(15 * 60, 13 * 60, 15 * 60) && !within(12 * 60, 13 * 60, 15 * 60));
        assert!(!within(600, 600, 600), "no time at all");
    }

    fn minutes(hour: u16, minute: u16) -> f64 {
        f64::from(hour * 60 + minute)
    }

    fn near(got: f64, want: f64, what: &str) {
        assert!((got - want).abs() <= 5.0, "{what}: {got:.1}, about {want}");
    }

    /// Sunrise and sunset against published times (timeanddate.com's,
    /// to the minute) at three places and two solstices.
    #[test]
    fn sunset_and_sunrise_for_a_place() {
        let day = |y, m, d| clock::days_from_civil(y, m, d);
        // Warsaw, 52.25 N 21.0 E, UTC.
        let Sun::Rises { rise, set } = sun(day(2026, 6, 21), 52.25, 21.0) else { panic!() };
        near(rise, minutes(2, 14), "Warsaw, June, sunrise");
        near(set, minutes(19, 1), "Warsaw, June, sunset");
        let Sun::Rises { rise, set } = sun(day(2026, 12, 21), 52.25, 21.0) else { panic!() };
        near(rise, minutes(6, 44), "Warsaw, December, sunrise");
        near(set, minutes(14, 25), "Warsaw, December, sunset");
        // Los Angeles, 34.05 N 118.25 W: sunset past midnight UTC.
        let Sun::Rises { rise, set } = sun(day(2026, 6, 21), 34.05, -118.25) else { panic!() };
        near(rise, minutes(12, 42), "Los Angeles, sunrise");
        near(set, minutes(27, 8), "Los Angeles, sunset (03:08 the next day)");
        // Sydney, 33.87 S 151.2 E: sunrise the day before in UTC.
        let Sun::Rises { rise, set } = sun(day(2026, 6, 21), -33.87, 151.2) else { panic!() };
        near(rise, minutes(7, 0) - 600.0, "Sydney, sunrise");
        near(set, minutes(16, 54) - 600.0, "Sydney, sunset");
        // Midsummer and midwinter beyond the Arctic Circle (Tromsø).
        assert_eq!(sun(day(2026, 6, 21), 69.65, 18.96), Sun::Up);
        assert_eq!(sun(day(2026, 12, 21), 69.65, 18.96), Sun::Down);
    }

    #[test]
    fn a_time_zone_has_a_place_and_its_sun_in_local_time() {
        let warsaw = clock::zone::find("Central European Standard Time").unwrap();
        let (lat, lon) = place(&warsaw).expect("Warsaw's place");
        assert!((lat - 52.25).abs() < 0.1 && (lon - 21.0).abs() < 0.1, "{lat} {lon}");
        assert!(place(&clock::zone::find("UTC").unwrap()).is_none(), "UTC has no place");
        assert!(place(&clock::zone::find("Pacific Standard Time").unwrap()).is_some());
        // In local time: summer time (bias -120).
        let Sun::Rises { rise, set } = local_sun(clock::days_from_civil(2026, 6, 21), (52.25, 21.0), -120) else { panic!() };
        near(rise, minutes(4, 14), "local sunrise");
        near(set, minutes(21, 1), "local sunset");
    }

    fn utc_us(y: i64, m: i64, d: i64, hour: i64, minute: i64) -> i64 {
        (clock::days_from_civil(y, m, d) * 1440 + hour * 60 + minute) * 60_000_000
    }

    #[test]
    fn the_schedule_says_when() {
        let warsaw = clock::zone::find("Central European Standard Time").unwrap();
        // 22 December 2026: sunset about 15:25 local (14:25 UTC), sunrise
        // about 07:44 (06:44 UTC).
        let sun = Schedule::Sun;
        assert_eq!(scheduled(sun, &warsaw, utc_us(2026, 12, 22, 12, 0)), Some(false), "13:00 local");
        assert_eq!(scheduled(sun, &warsaw, utc_us(2026, 12, 22, 15, 0)), Some(true), "16:00 local");
        assert_eq!(scheduled(sun, &warsaw, utc_us(2026, 12, 22, 23, 30)), Some(true), "after midnight local");
        assert_eq!(scheduled(sun, &warsaw, utc_us(2026, 12, 23, 6, 0)), Some(true), "07:00 local, before sunrise");
        assert_eq!(scheduled(sun, &warsaw, utc_us(2026, 12, 23, 7, 0)), Some(false), "08:00 local");
        // Set hours, 21:00 to 7:00 local.
        let hours = Schedule::Hours { on: 21 * 60, off: 7 * 60 };
        assert_eq!(scheduled(hours, &warsaw, utc_us(2026, 12, 22, 19, 59)), Some(false), "20:59 local");
        assert_eq!(scheduled(hours, &warsaw, utc_us(2026, 12, 22, 20, 0)), Some(true), "21:00 local");
        assert_eq!(scheduled(hours, &warsaw, utc_us(2026, 12, 23, 5, 59)), Some(true), "06:59 local");
        assert_eq!(scheduled(hours, &warsaw, utc_us(2026, 12, 23, 6, 0)), Some(false), "07:00 local");
        assert_eq!(scheduled(Schedule::Off, &warsaw, 0), None);
        assert_eq!(scheduled(sun, &clock::zone::find("UTC").unwrap(), 0), None, "no place: no sunset");
    }

    #[test]
    fn it_changes_smoothly_and_follows_the_schedule_between_the_users_switches() {
        let start = crate::shell::now();
        let mut state = State::new(Settings::default());
        assert_eq!(state.strength(start), 0);
        state.change(Settings { on: true, ..Settings::default() }, start, false);
        assert_eq!(state.strength(start), 0, "not at once");
        let half = state.strength(start + RAMP / 2);
        assert!(half > 15 && half < 35, "{half}");
        assert!(state.changing(start + RAMP / 2));
        assert_eq!(state.strength(start + RAMP), DEFAULT_STRENGTH);
        assert!(!state.changing(start + RAMP));
        // At once (reduce motion).
        state.change(Settings { on: false, ..state.settings }, start + RAMP, true);
        assert_eq!(state.strength(start + RAMP), 0);
        // The schedule: on when its time starts, off when it ends; the
        // user's switch between stays.
        let zone = clock::zone::utc();
        state.settings.schedule = Schedule::Hours { on: 21 * 60, off: 7 * 60 };
        let now = start + RAMP * 2;
        assert!(!state.follow_schedule(&zone, utc_us(2026, 12, 22, 20, 0), now, false), "off, and wanted off");
        assert!(state.follow_schedule(&zone, utc_us(2026, 12, 22, 21, 0), now, false), "its start: on");
        assert!(state.settings.on);
        state.change(Settings { on: false, ..state.settings }, now, false);
        assert!(!state.follow_schedule(&zone, utc_us(2026, 12, 22, 23, 0), now, false), "turned off by hand: stays off");
        assert!(!state.settings.on);
        assert!(!state.follow_schedule(&zone, utc_us(2026, 12, 23, 7, 0), now, false), "its end: off already");
        state.change(Settings { on: true, ..state.settings }, now, false);
        assert!(!state.follow_schedule(&zone, utc_us(2026, 12, 23, 8, 0), now, false), "turned on by hand in the day: stays");
        assert!(state.settings.on);
        assert!(!state.follow_schedule(&zone, utc_us(2026, 12, 23, 21, 0), now, false), "the next start: on already");
        assert!(state.follow_schedule(&zone, utc_us(2026, 12, 24, 7, 0), now, false), "its end: off");
        assert!(!state.settings.on);
        // The next start: over the ramp, or with reduce motion on (#553)
        // at once.
        let later = now + RAMP * 2;
        let mut ramped = state.clone();
        assert!(ramped.follow_schedule(&zone, utc_us(2026, 12, 24, 21, 0), later, false));
        assert!(ramped.changing(later) && ramped.strength(later) == 0);
        assert!(state.follow_schedule(&zone, utc_us(2026, 12, 24, 21, 0), later, true));
        assert!(!state.changing(later));
        assert_eq!(state.strength(later), state.settings.strength);
    }

    #[test]
    fn the_settings_are_kept_in_the_users_profile() {
        let key = "HKEY_USERS\\S-1-5-21-551-551-551-1001\\Software\\OTW\\QuickSettings";
        let hours = Settings { on: true, strength: 70, schedule: Schedule::Hours { on: 22 * 60 + 30, off: 6 * 60 } };
        let sun = Settings { schedule: Schedule::Sun, ..hours };
        // A drive C: of its own: Settings::save flushes to the drive's
        // registry, which outlives the run on a kept OTW_DRIVE_C (#2685).
        let saved = {
            let drive = crate::win32::crt::TestDir::drive("night-settings");
            assert_eq!(Settings::load(key), Settings::default());
            sun.save(key);
            assert_eq!(Settings::load(key), sun);
            hours.save(key);
            assert_eq!(Settings::load(key), hours);
            std::fs::read(drive.join("WINDOWS/REGISTRY.REG")).expect("flushed to the drive's registry")
        };
        // Reloaded from the drive's registry file in a fresh session.
        {
            let reloaded = crate::win32::crt::TestDir::drive("night-settings-reloaded");
            std::fs::create_dir_all(reloaded.join("WINDOWS")).unwrap();
            std::fs::write(reloaded.join("WINDOWS/REGISTRY.REG"), &saved).unwrap();
            assert_eq!(Settings::load(key), hours);
            sun.save(key);
            assert_eq!(Settings::load(key), sun);
        }
        // Another drive starts clean.
        {
            let _fresh = crate::win32::crt::TestDir::drive("night-settings-fresh");
            assert_eq!(Settings::load(key), Settings::default());
        }
    }
}
