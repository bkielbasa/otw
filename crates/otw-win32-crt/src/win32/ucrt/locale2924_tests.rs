//! The UCRT's locale names and the numbers they give (#2924), against
//! Windows' answers to `scripts/windows-oracle/locale2924.c` (run
//! 52638645648: Server 2025 and Server 2022, x64 and x86 gave the same
//! lines). The table is what the names give back; the numbers are
//! localeconv's decimal point and separator.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::locale::{parse, Numeric};
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const UCRT: &str = "ucrtbase.dll";
const TEXT: u64 = 0x2000;
const NONE: u8 = 0;

/// (name, what setlocale gives back or None for NULL, decimal point,
/// thousands separator or NONE), as Windows gave them.
const MEASURED: &[(&str, Option<&str>, u8, u8)] = &[
    ("English_United Kingdom.1252", Some("English_United Kingdom.1252"), b'.', b','),
    ("en_GB", Some("en_GB"), b'.', b','),
    ("en-GB", Some("en-GB"), b'.', b','),
    ("English", Some("English_United States.1252"), b'.', b','),
    ("eng", Some("English_United Kingdom.1252"), b'.', b','),
    (".1252", Some("English_United States.1252"), b'.', b','),
    (".UTF-8", Some("English_United States.utf8"), b'.', b','),
    ("en-US.UTF-8", Some("en-US.UTF-8"), b'.', b','),
    ("", Some("English_United States.1252"), b'.', b','),
    ("C", Some("C"), b'.', NONE),
    ("English_United States.1252", Some("English_United States.1252"), b'.', b','),
    ("en_US", Some("en_US"), b'.', b','),
    ("en-US", Some("en-US"), b'.', b','),
    ("English_United States", Some("English_United States.1252"), b'.', b','),
    ("English_United Kingdom", Some("English_United Kingdom.1252"), b'.', b','),
    ("English_United Kingdom.UTF-8", Some("English_United Kingdom.utf8"), b'.', b','),
    ("English_United Kingdom.utf8", Some("English_United Kingdom.utf8"), b'.', b','),
    ("English_United Kingdom.437", Some("English_United Kingdom.437"), b'.', b','),
    ("English_United Kingdom.850", Some("English_United Kingdom.850"), b'.', b','),
    ("English_United Kingdom.1250", Some("English_United Kingdom.1250"), b'.', b','),
    ("English_United Kingdom.abc", None, 0, 0),
    ("en_GB.1252", None, 0, 0),
    ("en_GB.UTF-8", Some("en_GB.UTF-8"), b'.', b','),
    ("en_GB.", Some("en_GB."), b'.', b','),
    ("en_US.1252", None, 0, 0),
    ("en_US.UTF-8", Some("en_US.UTF-8"), b'.', b','),
    ("Polish_Poland.1250", Some("Polish_Poland.1250"), b',', 0xA0),
    ("pl-PL", Some("pl-PL"), b',', 0xA0),
    ("pl_PL", Some("pl_PL"), b',', 0xA0),
    ("Polish", Some("Polish_Poland.1250"), b',', 0xA0),
    ("German_Germany.1252", Some("German_Germany.1252"), b',', b'.'),
    ("de-DE", Some("de-DE"), b',', b'.'),
    ("de_DE", Some("de_DE"), b',', b'.'),
    ("fr_FR", Some("fr_FR"), b',', 0xA0),
    ("French_France.1252", Some("French_France.1252"), b',', 0xA0),
    ("fr-FR.1252", None, 0, 0),
    ("Japanese_Japan.932", Some("Japanese_Japan.932"), b'.', b','),
    ("ja_JP", Some("ja_JP"), b'.', b','),
    ("ja-JP.932", None, 0, 0),
    ("Greek_Greece.1253", Some("Greek_Greece.1253"), b',', b'.'),
    (".ACP", Some("English_United States.1252"), b'.', b','),
    (".OCP", Some("English_United States.437"), b'.', b','),
    (".UTF8", Some("English_United States.utf8"), b'.', b','),
    ("C.UTF-8", None, 0, 0),
    ("POSIX", None, 0, 0),
    ("English_Nowhere.1252", None, 0, 0),
    ("xx-YY.1252", None, 0, 0),
    ("Klingon", None, 0, 0),
    ("en_GB.9999", None, 0, 0),
    (" en_GB", None, 0, 0),
    ("english_united kingdom.1252", Some("English_United Kingdom.1252"), b'.', b','),
    ("English_United_Kingdom.1252", None, 0, 0),
    ("en-gb", Some("en-gb"), b'.', b','),
    // (Run 52643929694: the names of two letters come back as typed, "uk"
    // is the United Kingdom; 65001 is UTF-8 after a long name alone.)
    ("en", Some("en"), b'.', b','),
    ("pl", Some("pl"), b',', 0xA0),
    ("de", Some("de"), b',', b'.'),
    ("fr", Some("fr"), b',', 0xA0),
    ("ru", Some("ru"), b',', 0xA0),
    ("cs", Some("cs"), b',', 0xA0),
    ("ja", Some("ja"), b'.', b','),
    ("el", Some("el"), b',', b'.'),
    ("uk", Some("English_United Kingdom.1252"), b'.', b','),
    ("en.UTF-8", Some("en.UTF-8"), b'.', b','),
    ("pl.UTF-8", Some("pl.UTF-8"), b',', 0xA0),
    ("en.1252", None, 0, 0),
    ("en_GB.65001", None, 0, 0),
    ("English_United Kingdom.65001", Some("English_United Kingdom.utf8"), b'.', b','),
    ("Russian_Russia.65001", Some("Russian_Russia.utf8"), b',', 0xA0),
    ("ru-RU", Some("ru-RU"), b',', 0xA0),
    ("cs-CZ", Some("cs-CZ"), b',', 0xA0),
    ("uk-UA", Some("uk-UA"), b',', 0xA0),
    ("ru_RU", Some("ru_RU"), b',', 0xA0),
    ("pl-PL.UTF-8", Some("pl-PL.UTF-8"), b',', 0xA0),
    ("Russian", Some("Russian_Russia.1251"), b',', 0xA0),
    ("Czech", Some("Czech_Czechia.1250"), b',', 0xA0),
    ("Ukrainian", Some("Ukrainian_Ukraine.1251"), b',', 0xA0),
    ("Polish_Poland.852", Some("Polish_Poland.852"), b',', 0xA0),
    ("Czech_Czech Republic.1250", None, 0, 0),
];

#[test]
fn the_names_windows_takes_are_taken_and_the_others_refused() {
    for &(name, given, decimal, thousands) in MEASURED {
        match (parse(name), given) {
            (None, None) => {}
            (Some((text, _, numeric)), Some(expected)) => {
                assert_eq!(text, expected, "setlocale({name:?})");
                let want = Numeric { decimal, thousands: thousands.into(), grouping: if thousands == NONE { 0 } else { 3 } };
                if name != "C" {
                    assert_eq!(numeric, want, "the numbers of {name:?}");
                }
            }
            (found, given) => panic!("setlocale({name:?}) gave {:?}, Windows {given:?}", found.map(|f| f.0)),
        }
    }
}

#[test]
fn c_has_a_point_and_no_separator() {
    assert_eq!(parse("C").map(|f| f.2), Some(Numeric::C));
    assert_eq!(Numeric::C, Numeric { decimal: b'.', thousands: 0, grouping: 0 });
}

/// The process's memory, with the thread that calls.
struct Threads {
    memory: Sparse,
    thread: u32,
}

impl GuestMemory for Threads {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.1
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
}

struct Program {
    ctx: ApiContext,
    m: Threads,
}

fn programs() -> [Program; 2] {
    [x86(), x64()].map(|(ctx, memory)| Program { ctx, m: Threads { memory, thread: 1 } })
}

impl Program {
    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let wide = self.m.ptr_size() == 8;
        let outcome = self.ctx.call(&mut self.m, UCRT, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), wide), 0);
        let outcome = outcome.unwrap_or_else(|| panic!("{UCRT} {name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    /// setlocale(LC_ALL, name): what it gives back, None for NULL.
    fn choose(&mut self, name: &str) -> Option<String> {
        self.m.write_bytes_at(TEXT, &[name.as_bytes(), &[0]].concat()).unwrap();
        let given = self.call("setlocale", &[0, TEXT]);
        (given != 0).then(|| String::from_utf8_lossy(&super::cstr(&mut self.m, given)).into_owned())
    }

    /// localeconv()'s decimal point and thousands separator, as bytes.
    fn numbers(&mut self) -> (Vec<u8>, Vec<u8>) {
        let conv = self.call("localeconv", &[]);
        let size = u64::from(self.m.ptr_size());
        let mut text = |index: u64| {
            let at = self.m.read_bytes_at(conv + index * size, size as usize).unwrap();
            let pointer = at.iter().rev().fold(0u64, |value, &b| value << 8 | u64::from(b));
            super::cstr(&mut self.m, pointer)
        };
        (text(0), text(1))
    }
}

#[test]
fn localeconv_gives_the_numbers_of_the_locale_chosen() {
    for mut p in programs() {
        assert_eq!(p.choose("pl-PL").as_deref(), Some("pl-PL"));
        assert_eq!(p.numbers(), (b",".to_vec(), vec![0xA0]), "pl-PL");
        assert_eq!(p.choose("en_GB").as_deref(), Some("en_GB"));
        assert_eq!(p.numbers(), (b".".to_vec(), b",".to_vec()), "en_GB");
        assert_eq!(p.choose("de-DE").as_deref(), Some("de-DE"));
        assert_eq!(p.numbers(), (b",".to_vec(), b".".to_vec()), "de-DE");
        // A refused name changes nothing.
        assert_eq!(p.choose("en_GB.1252"), None);
        assert_eq!(p.numbers(), (b",".to_vec(), b".".to_vec()), "after a refused name");
        assert_eq!(p.choose("C").as_deref(), Some("C"));
        assert_eq!(p.numbers(), (b".".to_vec(), Vec::new()), "C");
    }
}
