//! Day and month names, AM/PM markers and date/time pictures per language
//! (#2604), shared by `GetLocaleInfo` (and `GetDateFormat` / `GetTimeFormat`
//! / `GetCalendarInfoEx` through it) and the C runtimes' `_Gettnames`,
//! `_Getdays`, `_Getmonths`, `locinfo->lc_time_curr`, `strftime` and
//! `wcsftime`.
//!
//! Measured on Windows Server 2025 by `scripts/windows-oracle/loc2390.c`
//! (GitHub Actions run 52408449204, `scripts/windows-oracle/notes/loc2390.md`,
//! section `names`; kept in `testdata/loc2390-windows.txt`).

/// A language's calendar names and date/time formats, in `_Gettnames` order
/// (weekdays starting on Sunday).
pub struct TimeNames {
    pub short_days: [&'static str; 7],
    pub days: [&'static str; 7],
    pub short_months: [&'static str; 12],
    pub months: [&'static str; 12],
    pub am_pm: [&'static str; 2],
    /// Short date (`LOCALE_SSHORTDATE`), long date (`LOCALE_SLONGDATE`) and
    /// time (`LOCALE_STIMEFORMAT`).
    pub formats: [&'static str; 3],
}

/// The "C" locale's names and formats.
pub const C: TimeNames = TimeNames {
    short_days: ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"],
    days: ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"],
    short_months: ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"],
    months: [
        "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November",
        "December",
    ],
    am_pm: ["AM", "PM"],
    formats: ["MM/dd/yy", "dddd, MMMM dd, yyyy", "HH:mm:ss"],
};

/// English (United States), and the fallback for languages not measured yet.
pub const ENGLISH: TimeNames = TimeNames {
    formats: ["M/d/yyyy", "dddd, MMMM d, yyyy", "h:mm:ss tt"],
    ..C
};

/// Polish (`0x0415`), measured on Windows Server 2025 (run 52408449204).
pub const POLISH: TimeNames = TimeNames {
    short_days: ["niedz.", "pon.", "wt.", "\u{015b}r.", "czw.", "pt.", "sob."],
    days: ["niedziela", "poniedzia\u{0142}ek", "wtorek", "\u{015b}roda", "czwartek", "pi\u{0105}tek", "sobota"],
    short_months: ["sty", "lut", "mar", "kwi", "maj", "cze", "lip", "sie", "wrz", "pa\u{017a}", "lis", "gru"],
    months: [
        "stycze\u{0144}",
        "luty",
        "marzec",
        "kwiecie\u{0144}",
        "maj",
        "czerwiec",
        "lipiec",
        "sierpie\u{0144}",
        "wrzesie\u{0144}",
        "pa\u{017a}dziernik",
        "listopad",
        "grudzie\u{0144}",
    ],
    am_pm: ["AM", "PM"],
    formats: ["d.MM.yyyy", "dddd, d MMMM yyyy", "HH:mm:ss"],
};

/// German (`0x0407`), measured on Windows Server 2025 (run 52408449204).
pub const GERMAN: TimeNames = TimeNames {
    short_days: ["So", "Mo", "Di", "Mi", "Do", "Fr", "Sa"],
    days: ["Sonntag", "Montag", "Dienstag", "Mittwoch", "Donnerstag", "Freitag", "Samstag"],
    short_months: ["Jan", "Feb", "Mrz", "Apr", "Mai", "Jun", "Jul", "Aug", "Sep", "Okt", "Nov", "Dez"],
    months: [
        "Januar", "Februar", "M\u{00e4}rz", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober",
        "November", "Dezember",
    ],
    am_pm: ["", ""],
    formats: ["dd.MM.yyyy", "dddd, d. MMMM yyyy", "HH:mm:ss"],
};

/// Japanese (`0x0411`), measured on Windows Server 2025 (run 52408449204).
pub const JAPANESE: TimeNames = TimeNames {
    short_days: ["\u{65e5}", "\u{6708}", "\u{706b}", "\u{6c34}", "\u{6728}", "\u{91d1}", "\u{571f}"],
    days: [
        "\u{65e5}\u{66dc}\u{65e5}",
        "\u{6708}\u{66dc}\u{65e5}",
        "\u{706b}\u{66dc}\u{65e5}",
        "\u{6c34}\u{66dc}\u{65e5}",
        "\u{6728}\u{66dc}\u{65e5}",
        "\u{91d1}\u{66dc}\u{65e5}",
        "\u{571f}\u{66dc}\u{65e5}",
    ],
    short_months: ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12"],
    months: [
        "1\u{6708}", "2\u{6708}", "3\u{6708}", "4\u{6708}", "5\u{6708}", "6\u{6708}", "7\u{6708}", "8\u{6708}",
        "9\u{6708}", "10\u{6708}", "11\u{6708}", "12\u{6708}",
    ],
    am_pm: ["\u{5348}\u{524d}", "\u{5348}\u{5f8c}"],
    formats: ["yyyy/MM/dd", "yyyy'\u{5e74}'M'\u{6708}'d'\u{65e5}'", "H:mm:ss"],
};

impl TimeNames {
    /// All 43 strings in `_Gettnames` / `lc_time_curr` index order.
    pub fn as_array(&self) -> [&'static str; 43] {
        let mut out = [""; 43];
        out[..7].copy_from_slice(&self.short_days);
        out[7..14].copy_from_slice(&self.days);
        out[14..26].copy_from_slice(&self.short_months);
        out[26..38].copy_from_slice(&self.months);
        out[38..40].copy_from_slice(&self.am_pm);
        out[40..43].copy_from_slice(&self.formats);
        out
    }
}

/// The names for `langid` (`None`: the "C" locale).
pub fn of_language(langid: Option<u32>) -> &'static TimeNames {
    match langid.map(|id| id & 0x3FF) {
        None => &C,
        Some(0x07) => &GERMAN,
        Some(0x11) => &JAPANESE,
        Some(0x15) => &POLISH,
        Some(_) => &ENGLISH,
    }
}

/// Primary language ID for a two-letter ISO 639 code (for custom-LCID
/// locales in `GetLocaleInfoEx`).
pub fn iso_langid(iso: &str) -> Option<u32> {
    Some(match iso {
        "de" => 0x0407,
        "en" => 0x0409,
        "ja" => 0x0411,
        "pl" => 0x0415,
        _ => return None,
    })
}

/// The `GetLocaleInfo` text of `lctype` (without flags) for `langid`.
/// `LOCALE_SDAYNAME1..7` and `LOCALE_SABBREVDAYNAME1..7` start on Monday.
pub fn locale_value(langid: u32, lctype: u32) -> Option<&'static str> {
    let names = of_language(Some(langid));
    Some(match lctype {
        0x1F => names.formats[0],
        0x20 => names.formats[1],
        0x28..=0x29 => names.am_pm[(lctype - 0x28) as usize],
        0x2A..=0x30 => names.days[((lctype - 0x2A + 1) % 7) as usize],
        0x31..=0x37 => names.short_days[((lctype - 0x31 + 1) % 7) as usize],
        0x38..=0x43 => names.months[(lctype - 0x38) as usize],
        0x44..=0x4F => names.short_months[(lctype - 0x44) as usize],
        0x1003 => names.formats[2],
        _ => return None,
    })
}
