//! Choosing which of a manifest's installers to download.
//!
//! Installers are put in three groups by what OTW can run:
//!
//! 1. programs that run on their own: `nullsoft`, `inno`, `exe`, `burn`,
//!    `portable`, and `zip` archives holding one of those;
//! 2. Windows Installer packages (`msi`, `wix`), which msiexec installs
//!    (OTW's own Windows Installer);
//! 3. packaged apps (`msix`, `appx`, `msstore`, `pwa`, `font`, and zips of
//!    them), which need the Windows app deployment stack. These are only
//!    chosen when asked for.
//!
//! The group decides first, then the architecture (the requested one, then
//! one that runs on it: x86 on x64, x86 then x64 on ARM64, then neutral),
//! then the type within the group, then a matching or missing locale. The
//! manifest order breaks ties.
//!
//! OTW on ARM64 runs ARM64 programs and, under its x86 interpreter, 32-bit
//! x86 (#1323) and x64 (#1338) ones. Windows Installer packages stay
//! choosable: OTW's msiexec is its own, built in.

use crate::manifest::{Arch, Installer};

pub const fn native_arch() -> Arch {
    if cfg!(target_arch = "aarch64") {
        Arch::Arm64
    } else {
        Arch::X64
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Preferences {
    pub arch: Arch,
    /// Accept packaged-app installers too.
    pub allow_packaged: bool,
    /// Preferred installer locale, e.g. "en-US".
    pub locale: Option<String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Preferences {
            arch: native_arch(),
            allow_packaged: false,
            locale: Some("en-US".into()),
        }
    }
}

/// The preferences of OTW on x64, whichever machine the tests run on: what
/// tests of x64 packages ask for (on ARM64 an ARM64 build would be chosen
/// first).
#[cfg(test)]
pub fn x64_prefs() -> Preferences {
    Preferences {
        arch: Arch::X64,
        ..Default::default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Support {
    Packaged = 0,
    NeedsMsiexec = 1,
    Runs = 2,
}

/// What OTW can do with an installer type, and how much a type is preferred
/// within its group (higher is better).
pub fn support(installer: &Installer) -> (Support, u8) {
    let base = |t: &str| -> (Support, u8) {
        match t {
            "nullsoft" | "inno" => (Support::Runs, 5),
            "exe" | "burn" => (Support::Runs, 4),
            "portable" => (Support::Runs, 3),
            "wix" | "msi" => (Support::NeedsMsiexec, 2),
            "" => (Support::Runs, 1),
            _ => (Support::Packaged, 0),
        }
    };
    if installer.installer_type == "zip" {
        // An archive is one step more work than the same thing unpacked.
        let (s, rank) = base(installer.nested_installer_type.as_deref().unwrap_or(""));
        (s, rank.saturating_sub(3))
    } else {
        base(&installer.installer_type)
    }
}

/// How well an installer's architecture suits `wanted`; None if it cannot run.
///
/// OTW on ARM64 runs ARM64 programs and, under its interpreter, 32-bit x86
/// (#1323) and x64 (#1338) ones: for `Arm64` an ARM64 installer first, then
/// an x86 one (the interpreter's first and most tried kind of program),
/// then an x64 one, then a neutral one.
pub fn arch_rank(installer: Option<&Arch>, wanted: &Arch) -> Option<u8> {
    let Some(have) = installer else {
        return Some(1);
    };
    if have == wanted {
        return Some(4);
    }
    match (wanted, have) {
        (_, Arch::Neutral) => Some(1),
        (Arch::X64 | Arch::Arm64, Arch::X86) => Some(3),
        (Arch::Arm64, Arch::X64) => Some(2),
        _ => None,
    }
}

/// The machine field of a PE program's file header (its first bytes are
/// enough: the headers sit at the start); None for a file that is no PE
/// program.
pub fn pe_machine(head: &[u8]) -> Option<u16> {
    if head.get(..2)? != b"MZ" {
        return None;
    }
    let pe = u32::from_le_bytes(head.get(0x3C..0x40)?.try_into().ok()?) as usize;
    if head.get(pe..pe.checked_add(4)?)? != b"PE\0\0" {
        return None;
    }
    Some(u16::from_le_bytes(head.get(pe + 4..pe + 6)?.try_into().ok()?))
}

/// The architecture of a PE machine value; None for one OTW knows no name of.
pub fn machine_arch(machine: u16) -> Option<Arch> {
    match machine {
        0x014C => Some(Arch::X86),
        0x8664 => Some(Arch::X64),
        0xAA64 => Some(Arch::Arm64),
        0x01C0 | 0x01C4 => Some(Arch::Arm),
        _ => None,
    }
}

/// Whether OTW running on `on` runs a program made for `made_for`: on x64
/// x64 and x86 ones, on ARM64 ARM64, x86 and x64 ones (its interpreter,
/// #1323, #1338), else the same one.
pub fn runs_on(made_for: &Arch, on: &Arch) -> bool {
    made_for == on
        || (matches!(on, Arch::X64 | Arch::Arm64) && *made_for == Arch::X86)
        || (*on == Arch::Arm64 && *made_for == Arch::X64)
}

/// Refuses the program in `path` (an installer just downloaded) when its
/// own PE header says it is made for a processor OTW on `on` cannot run,
/// before it is started: an "arm64" NSIS or Inno installer is often an x86
/// program. A file that is no PE program (an msi, a zip) passes.
pub fn check_program(path: &std::path::Path, on: &Arch) -> crate::error::Result<()> {
    use std::io::Read;
    let mut head = Vec::new();
    std::fs::File::open(path)?.take(64 * 1024).read_to_end(&mut head)?;
    let Some(made_for) = pe_machine(&head).and_then(machine_arch) else {
        return Ok(());
    };
    if runs_on(&made_for, on) {
        return Ok(());
    }
    let program = path
        .file_name()
        .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
    Err(crate::error::Error::OtherProcessor {
        program,
        made_for: made_for.to_string(),
        on: on.to_string(),
    })
}

#[derive(Debug, Clone)]
pub struct Choice<'a> {
    pub installer: &'a Installer,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum NoChoice {
    /// The manifest lists no installers at all.
    NoInstallers,
    /// No installer runs on the requested architecture.
    NoArch { available: Vec<String> },
    /// Only packaged-app installers would fit.
    OnlyPackaged { available: Vec<String> },
}

impl std::fmt::Display for NoChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NoChoice::NoInstallers => write!(f, "the manifest lists no installers"),
            NoChoice::NoArch { available } => write!(
                f,
                "no installer for this architecture (available: {})",
                available.join(", ")
            ),
            NoChoice::OnlyPackaged { available } => write!(
                f,
                "only packaged-app installers ({}), which OTW cannot install; pass --any-type to download one anyway",
                available.join(", ")
            ),
        }
    }
}

/// Whether OTW on `on` runs an installer of this architecture, and the
/// program it installs, under its interpreter: an x86 or x64 one on ARM64
/// (#1323, #1338). The processor itself runs every other one that runs.
pub fn interpreted(installer: Option<&Arch>, on: &Arch) -> bool {
    *on == Arch::Arm64 && matches!(installer, Some(Arch::X86 | Arch::X64))
}

/// Ranks every installer that can be used; best first. One the processor
/// runs itself comes before any that needs the interpreter, whatever its
/// type: an ARM64 msi before an x64 setup program on ARM64, since the
/// program installed is interpreted, and many times slower, ever after.
pub fn rank<'a>(installers: &'a [Installer], prefs: &Preferences) -> Vec<&'a Installer> {
    let mut scored: Vec<(usize, (bool, Support, u8, u8, u8), &Installer)> = installers
        .iter()
        .enumerate()
        .filter_map(|(i, inst)| {
            let arch = arch_rank(inst.architecture.as_ref(), &prefs.arch)?;
            let (group, type_rank) = support(inst);
            if group == Support::Packaged && !prefs.allow_packaged {
                return None;
            }
            let direct = !interpreted(inst.architecture.as_ref(), &prefs.arch);
            let locale = match (&inst.locale, &prefs.locale) {
                (Some(have), Some(want)) if have.eq_ignore_ascii_case(want) => 2,
                (None, _) => 1,
                _ => 0,
            };
            Some((i, (direct, group, arch, type_rank, locale), inst))
        })
        .collect();
    scored.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    scored.into_iter().map(|(_, _, inst)| inst).collect()
}

pub fn choose<'a>(
    installers: &'a [Installer],
    prefs: &Preferences,
) -> Result<Choice<'a>, NoChoice> {
    if installers.is_empty() {
        return Err(NoChoice::NoInstallers);
    }
    let describe = |list: &mut dyn Iterator<Item = &Installer>| {
        let mut v: Vec<String> = list
            .map(|i| format!("{} {}", i.arch_label(), i.type_label()))
            .collect();
        v.dedup();
        v
    };
    let Some(best) = rank(installers, prefs).into_iter().next() else {
        let runnable_arch: Vec<&Installer> = installers
            .iter()
            .filter(|i| arch_rank(i.architecture.as_ref(), &prefs.arch).is_some())
            .collect();
        return Err(if runnable_arch.is_empty() {
            NoChoice::NoArch {
                available: describe(&mut installers.iter()),
            }
        } else {
            NoChoice::OnlyPackaged {
                available: describe(&mut runnable_arch.into_iter()),
            }
        });
    };

    let mut reason = Vec::new();
    match &best.architecture {
        Some(a) if *a == prefs.arch => {
            reason.push(format!("matches the requested {a} architecture"))
        }
        Some(Arch::Neutral) | None => reason.push("architecture-neutral".to_string()),
        Some(a) => reason.push(format!("{a} build; no {} build is usable", prefs.arch)),
    }
    let (group, _) = support(best);
    reason.push(match group {
        Support::Runs => format!("{} installers run directly", best.type_label()),
        Support::NeedsMsiexec => format!(
            "{} installs with msiexec; no installer that runs directly fits",
            best.type_label()
        ),
        Support::Packaged => format!(
            "{} is a packaged app (allowed by --any-type)",
            best.type_label()
        ),
    });
    let skipped = installers
        .iter()
        .filter(|i| support(i).0 == Support::Packaged && !prefs.allow_packaged)
        .count();
    if skipped > 0 {
        reason.push(format!("skipped {skipped} packaged-app installer(s)"));
    }
    Ok(Choice {
        installer: best,
        reason: reason.join("; "),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::parse_manifest;

    /// Mozilla.Firefox 160.0.1 as winget-pkgs has it (installers only):
    /// one NSIS installer per architecture, URL-encoded spaces in the name.
    const FIREFOX: &str = "PackageIdentifier: Mozilla.Firefox\nPackageVersion: 160.0.1\nInstallerType: nullsoft\nScope: machine\nInstallers:\n- Architecture: x86\n  InstallerUrl: https://download-installer.cdn.mozilla.net/pub/firefox/releases/160.0.1/win32/en-US/Firefox%20Setup%20160.0.1.exe\n  InstallerSha256: 812E92FD57E53F67A38DE114678AF4A185AA17B095E3D9BB80DDCDE1F5F5E4B4\n- Architecture: x64\n  InstallerUrl: https://download-installer.cdn.mozilla.net/pub/firefox/releases/160.0.1/win64/en-US/Firefox%20Setup%20160.0.1.exe\n  InstallerSha256: 768E29619F3463C157F20C5AB1E4D480ACFB0D84F1A39EE60EF3151FED91CEB2\n- Architecture: arm64\n  InstallerUrl: https://download-installer.cdn.mozilla.net/pub/firefox/releases/160.0.1/win64-aarch64/en-US/Firefox%20Setup%20160.0.1.exe\n  InstallerSha256: EA224E8DD160D007D7B1075A5E129127F551728915DD1800F29EDC27EC9C9145\n";

    #[test]
    fn firefox_gets_its_64_bit_installer_saved_under_its_real_name() {
        let m = parse_manifest(FIREFOX).unwrap();
        assert_eq!(Preferences::default().arch, native_arch());

        for (wanted, expected_dir) in [(Arch::X64, "/win64/en-US/"), (Arch::Arm64, "/win64-aarch64/en-US/")] {
            let chosen = rank(&m.installers, &prefs(wanted.clone()));
            let first = chosen.first().expect("an installer");
            assert_eq!(first.architecture, Some(wanted));
            assert_eq!(first.installer_type, "nullsoft");
            assert!(first.url.contains(expected_dir), "{}", first.url);
            // Saved decoded, as the shell then starts it (issue #94).
            assert_eq!(first.file_name("fallback.bin"), "Firefox Setup 160.0.1.exe");
        }
    }

    fn inst(arch: Option<Arch>, ty: &str, nested: Option<&str>, url: &str) -> Installer {
        Installer {
            architecture: arch,
            installer_type: ty.into(),
            nested_installer_type: nested.map(Into::into),
            url: url.into(),
            ..Default::default()
        }
    }

    fn prefs(arch: Arch) -> Preferences {
        Preferences {
            arch,
            ..Default::default()
        }
    }

    fn fixture(name: &str) -> crate::manifest::Manifest {
        let text = std::fs::read_to_string(format!(
            "{}/tests/fixtures/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        parse_manifest(&text).unwrap()
    }

    #[test]
    fn seven_zip_x64_picks_the_exe() {
        let m = fixture("7zip.7zip-26.06.yaml");
        let c = choose(&m.installers, &prefs(Arch::X64)).unwrap();
        assert!(c.installer.url.ends_with("7z2606-x64.exe"));
        assert!(
            c.reason.contains("matches the requested x64"),
            "{}",
            c.reason
        );
        let c = choose(&m.installers, &prefs(Arch::X86)).unwrap();
        assert!(c.installer.url.ends_with("7z2606.exe"));
    }

    #[test]
    fn notepad_plus_plus_prefers_nullsoft_over_msi_and_zip() {
        let m = fixture("notepadpp-8.9.9.1.yaml");
        let ranked = rank(&m.installers, &prefs(Arch::X64));
        let urls: Vec<&str> = ranked
            .iter()
            .map(|i| i.url.rsplit('/').next().unwrap())
            .collect();
        assert_eq!(
            urls,
            [
                "npp.8.9.9.1.Installer.x64.exe",
                "npp.8.9.9.1.portable.x64.zip",
                "npp.8.9.9.1.Installer.exe",
                "npp.8.9.9.1.portable.zip",
                "npp.8.9.9.1.Installer.x64.msi",
            ]
        );
    }

    #[test]
    fn msix_only_needs_a_flag() {
        let m = fixture("windowsterminal-1.25.yaml");
        match choose(&m.installers, &prefs(Arch::X64)) {
            Err(NoChoice::OnlyPackaged { available }) => {
                assert_eq!(available, ["x86 msix", "x64 msix"])
            }
            r => panic!("unexpected {r:?}"),
        }
        let p = Preferences {
            allow_packaged: true,
            ..prefs(Arch::X64)
        };
        let c = choose(&m.installers, &p).unwrap();
        assert_eq!(c.installer.architecture, Some(Arch::X64));
        assert!(c.reason.contains("packaged app"));
    }

    #[test]
    fn runnable_x86_beats_x64_msi() {
        let list = [
            inst(Some(Arch::X64), "msi", None, "a.msi"),
            inst(Some(Arch::X86), "inno", None, "b.exe"),
        ];
        let c = choose(&list, &prefs(Arch::X64)).unwrap();
        assert_eq!(c.installer.url, "b.exe");
        assert!(c.reason.contains("x86 build"), "{}", c.reason);
    }

    #[test]
    fn msi_is_used_when_nothing_else_fits() {
        let list = [
            inst(Some(Arch::X64), "msix", None, "a.msix"),
            inst(Some(Arch::X64), "wix", None, "b.msi"),
        ];
        let c = choose(&list, &prefs(Arch::X64)).unwrap();
        assert_eq!(c.installer.url, "b.msi");
        assert!(c.reason.contains("msiexec"));
        assert!(c.reason.contains("skipped 1 packaged-app"));
    }

    #[test]
    fn x86_request_does_not_take_x64() {
        let list = [inst(Some(Arch::X64), "exe", None, "a.exe")];
        match choose(&list, &prefs(Arch::X86)) {
            Err(NoChoice::NoArch { available }) => assert_eq!(available, ["x64 exe"]),
            r => panic!("unexpected {r:?}"),
        }
    }

    #[test]
    fn arm_builds_are_never_chosen_for_x64() {
        let list = [
            inst(Some(Arch::Arm64), "nullsoft", None, "arm.exe"),
            inst(Some(Arch::Neutral), "zip", Some("portable"), "any.zip"),
        ];
        let c = choose(&list, &prefs(Arch::X64)).unwrap();
        assert_eq!(c.installer.url, "any.zip");
        assert!(c.reason.contains("neutral"));
    }

    #[test]
    fn zip_of_msix_is_packaged() {
        let i = inst(Some(Arch::X64), "zip", Some("msix"), "a.zip");
        assert_eq!(support(&i).0, Support::Packaged);
        let i = inst(Some(Arch::X64), "zip", Some("exe"), "a.zip");
        assert_eq!(support(&i), (Support::Runs, 1));
    }

    #[test]
    fn locale_breaks_ties() {
        let mut de = inst(Some(Arch::X64), "exe", None, "de.exe");
        de.locale = Some("de-DE".into());
        let mut en = inst(Some(Arch::X64), "exe", None, "en.exe");
        en.locale = Some("en-US".into());
        let list = [de, en];
        assert_eq!(
            choose(&list, &prefs(Arch::X64)).unwrap().installer.url,
            "en.exe"
        );
    }

    #[test]
    fn manifest_order_breaks_remaining_ties() {
        let list = [
            inst(Some(Arch::X64), "exe", None, "first.exe"),
            inst(Some(Arch::X64), "exe", None, "second.exe"),
        ];
        assert_eq!(
            choose(&list, &prefs(Arch::X64)).unwrap().installer.url,
            "first.exe"
        );
    }

    #[test]
    fn empty_list() {
        assert_eq!(
            choose(&[], &prefs(Arch::X64)).unwrap_err(),
            NoChoice::NoInstallers
        );
    }

    #[test]
    fn arch_ranks() {
        assert_eq!(arch_rank(Some(&Arch::X64), &Arch::X64), Some(4));
        assert_eq!(arch_rank(Some(&Arch::X86), &Arch::X64), Some(3));
        assert_eq!(arch_rank(Some(&Arch::Neutral), &Arch::X86), Some(1));
        assert_eq!(arch_rank(None, &Arch::X86), Some(1));
        assert_eq!(arch_rank(Some(&Arch::X64), &Arch::X86), None);
        assert_eq!(arch_rank(Some(&Arch::Arm64), &Arch::X64), None);
        // OTW on ARM64 runs ARM64 programs, and x86 (#1323) and x64
        // (#1338) ones under its interpreter: x86 before x64.
        assert_eq!(arch_rank(Some(&Arch::Arm64), &Arch::Arm64), Some(4));
        assert_eq!(arch_rank(Some(&Arch::X86), &Arch::Arm64), Some(3));
        assert_eq!(arch_rank(Some(&Arch::X64), &Arch::Arm64), Some(2));
        assert_eq!(arch_rank(Some(&Arch::Neutral), &Arch::Arm64), Some(1));
        assert_eq!(arch_rank(None, &Arch::Arm64), Some(1));
        assert_eq!(arch_rank(Some(&Arch::Arm), &Arch::Arm64), None);
    }

    #[test]
    fn arm64_takes_an_x86_installer_then_an_x64_one() {
        let m = fixture("7zip.7zip-26.06.yaml");
        let list: Vec<Installer> = m
            .installers
            .iter()
            .filter(|i| i.architecture != Some(Arch::Arm64))
            .cloned()
            .collect();
        // x64 still picks its own, as before.
        let c = choose(&list, &prefs(Arch::X64)).unwrap();
        assert!(c.installer.url.ends_with("7z2606-x64.exe"));
        // ARM64 without an ARM64 build: the x86 one (#1323).
        let c = choose(&list, &prefs(Arch::Arm64)).unwrap();
        assert_eq!(c.installer.architecture, Some(Arch::X86), "{}", c.installer.url);
        // Without an x86 one either: the x64 one (#1338).
        let x64_only: Vec<Installer> = list.iter().filter(|i| i.architecture == Some(Arch::X64)).cloned().collect();
        let c = choose(&x64_only, &prefs(Arch::Arm64)).unwrap();
        assert!(c.installer.url.ends_with("7z2606-x64.exe"), "{}", c.installer.url);
        assert!(c.reason.contains("x64 build; no arm64 build is usable"), "{}", c.reason);
        // With an ARM64 build, that one.
        let c = choose(&m.installers, &prefs(Arch::Arm64)).unwrap();
        assert!(c.installer.url.ends_with("7z2606-arm64.exe"), "{}", c.installer.url);
    }

    #[test]
    fn arm64_takes_neutral_portable_zip_and_msi() {
        let list = [
            inst(Some(Arch::X64), "nullsoft", None, "x64.exe"),
            inst(Some(Arch::Arm64), "msi", None, "arm64.msi"),
        ];
        let c = choose(&list, &prefs(Arch::Arm64)).unwrap();
        assert_eq!(c.installer.url, "arm64.msi");
        assert!(c.reason.contains("msiexec"), "{}", c.reason);
        let list = [
            inst(Some(Arch::X64), "inno", None, "x64.exe"),
            inst(Some(Arch::Neutral), "zip", Some("portable"), "any.zip"),
        ];
        assert_eq!(choose(&list, &prefs(Arch::Arm64)).unwrap().installer.url, "any.zip");
        let list = [inst(Some(Arch::Arm64), "portable", None, "tool.exe")];
        assert_eq!(choose(&list, &prefs(Arch::Arm64)).unwrap().installer.url, "tool.exe");
    }

    #[test]
    fn arm64_takes_what_its_processor_runs_before_what_is_interpreted() {
        // Of two setup programs the ARM64 one; an ARM64 msi before an x86
        // or x64 setup program, though a setup program is the better type.
        for other in [Arch::X86, Arch::X64] {
            let list = [
                inst(Some(other.clone()), "nullsoft", None, "other.exe"),
                inst(Some(Arch::Arm64), "wix", None, "arm64.msi"),
            ];
            assert_eq!(choose(&list, &prefs(Arch::Arm64)).unwrap().installer.url, "arm64.msi");
            assert!(interpreted(Some(&other), &Arch::Arm64));
        }
        // On x64 the processor runs x86 itself: the type decides, as before.
        let list = [
            inst(Some(Arch::X86), "nullsoft", None, "x86.exe"),
            inst(Some(Arch::X64), "wix", None, "x64.msi"),
        ];
        assert_eq!(choose(&list, &prefs(Arch::X64)).unwrap().installer.url, "x86.exe");
        assert!(!interpreted(Some(&Arch::X86), &Arch::X64));
        assert!(!interpreted(Some(&Arch::Arm64), &Arch::Arm64));
        assert!(!interpreted(Some(&Arch::Neutral), &Arch::Arm64));
        assert!(!interpreted(None, &Arch::Arm64));
        // With nothing for the processor itself, the interpreted ones as
        // ranked: x86 before x64.
        let list = [
            inst(Some(Arch::X64), "nullsoft", None, "x64.exe"),
            inst(Some(Arch::X86), "nullsoft", None, "x86.exe"),
        ];
        assert_eq!(choose(&list, &prefs(Arch::Arm64)).unwrap().installer.url, "x86.exe");
    }

    #[test]
    fn arm64_packaged_x64_installers_stay_packaged() {
        // A Store package is a Store package first; on x64 the same.
        let m = fixture("windowsterminal-1.25.yaml");
        assert!(matches!(
            choose(&m.installers, &prefs(Arch::X64)),
            Err(NoChoice::OnlyPackaged { .. })
        ));
        match choose(&m.installers, &prefs(Arch::Arm64)) {
            // The x86 and x64 packages too: OTW on ARM64 runs those programs.
            Err(NoChoice::OnlyPackaged { available }) => {
                assert_eq!(available, ["x86 msix", "x64 msix", "arm64 msix"])
            }
            r => panic!("unexpected {r:?}"),
        }
        // Asked for packages too, an x64 one is taken.
        let list = [inst(Some(Arch::X64), "msix", None, "a.msix")];
        let p = Preferences {
            allow_packaged: true,
            ..prefs(Arch::Arm64)
        };
        assert_eq!(choose(&list, &p).unwrap().installer.url, "a.msix");
        // An ARM (32-bit) installer runs on neither.
        let list = [inst(Some(Arch::Arm), "exe", None, "arm.exe")];
        assert!(matches!(
            choose(&list, &prefs(Arch::Arm64)),
            Err(NoChoice::NoArch { .. })
        ));
    }

    /// The first bytes of a PE program for `machine`.
    fn pe_head(machine: u16) -> Vec<u8> {
        let mut head = vec![0u8; 0x200];
        head[..2].copy_from_slice(b"MZ");
        head[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        head[0x80..0x84].copy_from_slice(b"PE\0\0");
        head[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
        head
    }

    #[test]
    fn pe_machines() {
        assert_eq!(pe_machine(&pe_head(0xAA64)), Some(0xAA64));
        assert_eq!(pe_machine(&pe_head(0x14C)).and_then(machine_arch), Some(Arch::X86));
        assert_eq!(pe_machine(&pe_head(0x8664)).and_then(machine_arch), Some(Arch::X64));
        assert_eq!(pe_machine(b"MZ"), None, "cut short");
        assert_eq!(pe_machine(&pe_head(0x8664)[..0x84]), None, "cut short");
        assert_eq!(pe_machine(b"\xD0\xCF\x11\xE0 an msi"), None);
        let mut no_pe = pe_head(0x8664);
        no_pe[0x80] = b'X';
        assert_eq!(pe_machine(&no_pe), None);

        assert!(runs_on(&Arch::X86, &Arch::X64));
        assert!(runs_on(&Arch::X64, &Arch::X64));
        assert!(!runs_on(&Arch::Arm64, &Arch::X64));
        assert!(runs_on(&Arch::Arm64, &Arch::Arm64));
        assert!(runs_on(&Arch::X64, &Arch::Arm64), "the interpreter (#1338)");
        assert!(runs_on(&Arch::X86, &Arch::Arm64), "the x86 interpreter (#1323)");
        assert!(!runs_on(&Arch::Arm, &Arch::Arm64));
    }

    #[test]
    fn a_downloaded_program_for_another_processor_is_not_started() {
        let dir = std::env::temp_dir().join(format!("otw-select-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // An x64 stub runs on both (#1338).
        let stub = dir.join("Setup arm64.exe");
        std::fs::write(&stub, pe_head(0x8664)).unwrap();
        check_program(&stub, &Arch::Arm64).unwrap();
        check_program(&stub, &Arch::X64).unwrap();
        // A 32-bit ARM one on neither.
        let arm = dir.join("setup-arm.exe");
        std::fs::write(&arm, pe_head(0x1C4)).unwrap();
        let e = check_program(&arm, &Arch::Arm64).unwrap_err();
        assert!(e.to_string().contains("setup-arm.exe is made for arm processors and cannot run on this arm64 computer"), "{e}");
        // An x86 stub runs on both (#1323).
        let x86 = dir.join("setup32.exe");
        std::fs::write(&x86, pe_head(0x14C)).unwrap();
        check_program(&x86, &Arch::Arm64).unwrap();
        check_program(&x86, &Arch::X64).unwrap();

        let native = dir.join("native.exe");
        std::fs::write(&native, pe_head(0xAA64)).unwrap();
        check_program(&native, &Arch::Arm64).unwrap();
        let e = check_program(&native, &Arch::X64).unwrap_err();
        assert!(e.to_string().contains("made for arm64 processors"), "{e}");
        assert_eq!(crate::ui::format::friendly_error(&e).title, "Not made for this computer");

        // An msi (no PE program) is left to msiexec.
        let msi = dir.join("x.msi");
        std::fs::write(&msi, b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1").unwrap();
        check_program(&msi, &Arch::Arm64).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
