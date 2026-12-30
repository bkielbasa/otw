//! #2969: the offer to install the Visual C++ runtime a program came with.

use ::std::{cell::RefCell, fs, path::PathBuf, rc::Rc};

use super::*;
use crate::kernel::pe::testing::pe;
use crate::vm::Vm;

const SIGNED32: &[u8] = include_bytes!("../crates/otw-win32-crypto/src/win32/trust/testdata/signed32.exe");
const EXPIRED32: &[u8] = include_bytes!("../crates/otw-win32-crypto/src/win32/trust/testdata/expired32.exe");
const TEST_ROOT: &str = include_str!("../crates/otw-win32-crypto/src/win32/trust/testdata/test-root.pem");
/// 2026-12-05.
const NOW: i64 = 1_796_428_800;

#[test]
fn the_runtimes_dlls_and_no_others() {
    for dll in ["MSVCP140.dll", "msvcp140_1.dll", "msvcp140_atomic_wait.dll", "msvcp140_codecvt_ids.DLL", "VCRUNTIME140.dll", "vcruntime140_1.dll", "vcruntime140_threads.dll", "concrt140.dll", "vccorlib140.dll", "vcomp140.dll", "mfc140u.dll", "mfc140.dll", "mfcm140u.dll", "mfc140chs.dll", "C:\\X\\msvcp140.dll"] {
        assert!(is_runtime_dll(dll), "{dll}");
    }
    // Debug builds, older runtimes and a program's own DLLs.
    for dll in ["msvcp140d.dll", "vcruntime140d.dll", "vcruntime140_1d.dll", "msvcp140_1d.dll", "msvcp140d_atomic_wait.dll", "mfc140ud.dll", "mfc140d.dll", "msvcp120.dll", "msvcr100.dll", "ucrtbased.dll", "Qt5Core.dll", "vcomp120.dll", "concrt140d.dll"] {
        assert!(!is_runtime_dll(dll), "{dll}");
    }
}

fn image(imports: &[&str]) -> PeImage {
    let imports: Vec<(&str, &[&str])> = imports.iter().map(|&dll| (dll, &["f"][..])).collect();
    PeImage::parse(pe(true, false, &imports, &[])).unwrap()
}

#[test]
fn every_missing_dll_must_be_the_runtimes() {
    let only = image(&["KERNEL32.dll", "MSVCP140.dll", "VCRUNTIME140.dll"]);
    assert!(only_runtime_missing(&[("app.exe", &only)]));
    // One of the program's own missing too: the setup would not help.
    let more = image(&["MSVCP140.dll", "Qt5Core.dll"]);
    assert!(!only_runtime_missing(&[("app.exe", &more)]));
    // Also when it is a DLL of the program's that lacks it.
    let program = image(&["MSVCP140.dll", "own.dll"]);
    let own = image(&["zlib1.dll"]);
    assert!(!only_runtime_missing(&[("app.exe", &program), ("own.dll", &own)]));
    let own = image(&["vcruntime140_1.dll"]);
    assert!(only_runtime_missing(&[("app.exe", &program), ("own.dll", &own)]));
    // Nothing missing.
    assert!(!only_runtime_missing(&[("app.exe", &image(&["KERNEL32.dll"]))]));
}

#[test]
fn who_is_asked() {
    let user = Token::user("Alice", Sid::new(5, &[21, 1, 2, 3, 1000]), true, "C:\\Users\\Alice", false);
    let fine = StartQuestions::default();
    assert!(may_ask(true, &user, &fine, 0));
    // SEM_NOGPFAULTERRORBOX is about crashes.
    assert!(may_ask(true, &user, &fine, 2));
    assert!(!may_ask(false, &user, &fine, 0), "no desktop");
    assert!(!may_ask(true, &user, &fine, 1), "SEM_FAILCRITICALERRORS");
    assert!(!may_ask(true, &user, &StartQuestions { unattended: true, ..fine }, 0), "a service");
    assert!(!may_ask(true, &user, &StartQuestions { asked: true, ..fine }, 0), "after the setup");
    assert!(!may_ask(true, &crate::win32::services::local_system(), &fine, 0), "LocalSystem");
}

/// A drive C: of this test's own, removed after it.
struct Drive(PathBuf);

impl Drop for Drive {
    fn drop(&mut self) {
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn drive(tag: &str, files: &[(&str, &[u8])]) -> Drive {
    let root = std::env::temp_dir().join(format!("otw-vcredist-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    for (path, bytes) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.clone()));
    Drive(root)
}

#[test]
fn the_setup_is_looked_for_beside_the_program() {
    let _c = drive(
        "where",
        &[
            ("App/App.exe", b"MZ"),
            ("App/VC_redist.x64.exe", b"MZ"),
            ("App/VC_redist.x86.exe", b"MZ"),
            ("App/setup.exe", b"MZ"),
            ("App/vc_redist.x64.msi", b"MZ"),
            ("App/Redist/vcredist_x64.exe", b"MZ"),
            ("App/VCRedist/vc_redist.exe", b"MZ"),
            ("App/_CommonRedist/vcredist/2022/VC_redist.x64.exe", b"MZ"),
            ("App/prerequisites/vcredist_x64.exe", b"MZ"),
            ("App/other/vc_redist.x64.exe", b"MZ"),
        ],
    );
    let found = candidates("C:\\App\\App.exe", Arch::X64);
    assert_eq!(
        found,
        [
            "C:\\App\\VC_redist.x64.exe",
            "C:\\App\\Redist\\vcredist_x64.exe",
            "C:\\App\\VCRedist\\vc_redist.exe",
            "C:\\App\\_CommonRedist\\vcredist\\2022\\VC_redist.x64.exe",
            "C:\\App\\prerequisites\\vcredist_x64.exe",
        ]
    );
    assert_eq!(candidates("C:\\App\\App.exe", Arch::X86), ["C:\\App\\VC_redist.x86.exe", "C:\\App\\VCRedist\\vc_redist.exe"]);
    assert!(candidates("C:\\Nowhere\\App.exe", Arch::X64).is_empty());
}

#[test]
fn a_signature_must_check_out_and_be_the_signers() {
    let roots = crate::win32::inet::tls::pem_certificates(TEST_ROOT);
    let signed = |file: &[u8], signer: &str, root: &str| signed_by(file, &roots, signer, root, NOW);
    let by = pkcs7::Certificate::parse(&authenticode::verify_file(SIGNED32, &authenticode::anchors(&roots), NOW).unwrap().signer).map(|c| pkcs7::simple_display(c.subject)).unwrap();
    assert!(signed(SIGNED32, &by, ""));
    assert!(!signed(SIGNED32, "Microsoft Corporation", ""), "another signer");
    assert!(!signed(SIGNED32, &by, "Microsoft Root"), "another root");
    let mut changed = SIGNED32.to_vec();
    changed[0x400] ^= 1;
    assert!(!signed(&changed, &by, ""), "changed after signing");
    assert!(!signed(EXPIRED32, &by, ""));
    assert!(!signed(b"MZ", &by, ""), "not signed");
    // The name proves nothing: OTW's roots do not know the test's.
    assert!(!genuine(SIGNED32, Arch::X86));
}

#[test]
fn the_version_resource_says_what_it_sets_up() {
    let strings = |product: &str, version: &str| vec![(String::from("ProductName"), String::from(product)), (String::from("ProductVersion"), String::from(version))];
    let x64 = strings("Microsoft Visual C++ 2015-2022 Redistributable (x64) - 14.42.34433", "14.42.34433.0");
    assert!(sets_up(&x64, Arch::X64));
    assert!(!sets_up(&x64, Arch::X86));
    assert!(sets_up(&strings("Microsoft Visual C++ v14 Redistributable (Arm64) - 14.50.1", "14.50.1.0"), Arch::Arm64));
    // Visual C++ 2013's installs no msvcp140.
    assert!(!sets_up(&strings("Microsoft Visual C++ 2013 Redistributable (x64) - 12.0.40664", "12.0.40664.0"), Arch::X64));
    assert!(!sets_up(&strings("Some Tool (x64)", "14.0"), Arch::X64));
    assert!(!sets_up(&[], Arch::X64));
}

#[derive(Default)]
struct Scripted {
    /// Reads of the setup that find it genuine.
    genuine: u32,
    install: bool,
    consent: bool,
    code: Option<u32>,
    log: Vec<String>,
}

impl Host for Scripted {
    fn genuine(&mut self, path: &str) -> Option<Vec<u8>> {
        if self.genuine == 0 || path.ends_with("fake.exe") {
            return None;
        }
        self.genuine -= 1;
        Some(vec![1])
    }
    fn ask(&mut self, title: &str, text: &str, setup: &str) -> bool {
        assert_eq!(title, "KeePassXC cannot start");
        assert!(text.contains("KeePassXC needs the Microsoft Visual C++ runtime (x64)"), "{text}");
        self.log.push(format!("ask {setup}"));
        self.install
    }
    fn elevate(&mut self, path: &str) -> Option<Token> {
        self.log.push(format!("elevate {path}"));
        self.consent.then(Token::legacy)
    }
    fn run(&mut self, path: &str, file: Vec<u8>, _: Token) -> Option<u32> {
        assert_eq!(file, [1]);
        self.log.push(format!("run {path}"));
        self.code
    }
    fn restart(&mut self) {
        self.log.push("restart".into());
    }
    fn tell(&mut self, _: &str, text: &str) {
        self.log.push(format!("tell {text}"));
    }
    fn without_setup(&mut self) {
        self.log.push("without".into());
    }
}

fn offered(mut host: Scripted) -> Vec<String> {
    let setups = [String::from("fake.exe"), String::from("redist.exe")];
    offer(&mut host, "KeePassXC", Arch::X64, &setups);
    host.log
}

fn agreeing(code: Option<u32>) -> Scripted {
    Scripted { genuine: 2, install: true, consent: true, code, ..Scripted::default() }
}

#[test]
fn installing_starts_the_program_again() {
    for code in [0, 3010, 1638] {
        assert_eq!(offered(agreeing(Some(code))), ["ask redist.exe", "elevate redist.exe", "run redist.exe", "restart"]);
    }
}

#[test]
fn a_cancelled_or_failed_setup_says_so_and_starts_nothing() {
    let last = |log: Vec<String>| {
        assert!(!log.contains(&"restart".into()), "{log:?}");
        log.last().unwrap().clone()
    };
    assert!(last(offered(agreeing(Some(1602)))).contains("was cancelled"));
    assert!(last(offered(agreeing(Some(1603)))).contains("failed (code 1603)"));
    assert!(last(offered(agreeing(None))).contains("could not be run"));
    let refused = offered(Scripted { genuine: 2, install: true, ..Scripted::default() });
    assert_eq!(refused.len(), 3);
    assert!(last(refused).contains("was cancelled"));
    // Changed between the question and the run: not run.
    let changed = offered(Scripted { genuine: 1, install: true, consent: true, ..Scripted::default() });
    assert!(last(changed).contains("has changed"));
}

#[test]
fn not_now_does_nothing_more_and_an_untrusted_file_is_no_setup() {
    assert_eq!(offered(Scripted { genuine: 2, ..Scripted::default() }), ["ask redist.exe"]);
    assert_eq!(offered(Scripted::default()), ["without"]);
}

/// A program as KeePassXC is, on a drive: its failed start notes that the
/// runtime is all it lacks.
#[test]
fn a_failed_start_notes_that_only_the_runtime_is_missing() {
    let program = |dll: &str| pe(true, false, &[("KERNEL32.dll", &["Sleep"]), (dll, &["f"])], &[]);
    for (tag, dll, noted) in [("runtime", "MSVCP140.dll", true), ("own", "Qt5Core.dll", false)] {
        let bytes = program(dll);
        let _c = drive(tag, &[("App/App.exe", &bytes)]);
        let shared = Rc::new(RefCell::new(SharedState::default()));
        assert!(Vm::from_drive(b"C:\\App\\App.exe", b"App.exe", shared.clone()).is_err());
        assert_eq!(shared.borrow().start.missing_runtime, noted.then_some(IMAGE_FILE_MACHINE_AMD64), "{dll}");
    }
}
