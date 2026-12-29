//! What programs are told of the network (#577) and its cost (#574), in
//! the headless runner: `NETSTAT.EXE` and `NETSTAT32.EXE`
//! (scripts/guests/netstat.c, built by scripts/build-netstat-guest.sh)
//! ask the Network List Manager (connectivity, cost, the networks and
//! their connections), IP Helper's connectivity hint, SENSAPI and WinINet,
//! and every answer must agree; then they count the cable as metered
//! while listening, and NLM's cost sink and the hint's callback must be
//! told, on the process's network thread.
//!
//! The runner has no internet check: a network with an address (the
//! host's) counts as reaching the internet; without one, nothing is
//! connected and nothing costs anything known.

#[path = "common/test_dir.rs"]
mod test_dir;
#[path = "common/limited.rs"]
mod limited;

use limited::Limited;

const NETSTAT_EXE: &[u8] = include_bytes!("../binaries/guests/NETSTAT.EXE");
const NETSTAT32_EXE: &[u8] = include_bytes!("../binaries/guests/NETSTAT32.EXE");

/// One run of `exe` with `args`, on a drive C: of its own ("metered" and
/// "flip" write the cable's cost to the drive's registry).
fn run(exe: &str, bytes: &[u8], args: &str) {
    let drive = test_dir::TestDir::new(&format!("netstat-{}-{}", exe.replace('.', "-"), args.replace(' ', "-")));
    std::fs::create_dir_all(drive.join("OTW")).unwrap();
    std::fs::write(drive.join("OTW").join(exe), bytes).unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
        .arg("--run")
        .arg(drive.join("OTW").join(exe))
        .arg("--args")
        .arg(args)
        .env("OTW_DRIVE_C", &*drive)
        .env("OTW_HOST_CLIPBOARD", "0")
        .env("OTW_TRACE_NET", "1")
        .env_remove("OTW_IDLE_EXIT")
        .env_remove("OTW_INPUT")
        .output_in_time();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let context = format!("{exe} {args}\nstdout:\n{stdout}\nstderr:\n{stderr}");
    let online = stdout.contains("nlm: connectivity=0x40 internet=1 connected=1");
    let offline = stdout.contains("nlm: connectivity=0x0 internet=0 connected=0");
    assert!(online || offline, "{context}");
    let metered = args == "metered";
    let (cost, hint_cost) = match (online, metered) {
        (false, _) => (0, 0),
        (true, false) => (1, 1),
        (true, true) => (2, 2),
    };
    assert!(stdout.contains(&format!("cost: {cost}\n")), "{context}");
    let level = if online { 3 } else { 1 };
    assert!(stdout.contains(&format!("hint: level={level} cost={hint_cost} over=0 roaming=0")), "{context}");
    assert!(stdout.contains(&format!("alive: {0} flags={0}", u8::from(online))), "{context}");
    assert!(stdout.contains(&format!("wininet: {} flags={}", u8::from(online), if online { 2 } else { 32 })), "{context}");
    if online {
        assert!(stdout.contains(&format!("network: Network connections=1 cost={cost}")), "{context}");
    }
    if args.contains("flip") {
        assert!(stdout.contains("listening") && stdout.contains("done"), "{context}");
        if online {
            // Told once each, after the switch.
            assert_eq!(stdout.matches("event: cost=2\n").count(), 1, "{context}");
            assert_eq!(stdout.matches("event: hint level=3 cost=2 over=0 roaming=0").count(), 1, "{context}");
            assert!(!stdout.contains("event: connectivity"), "the connectivity did not change\n{context}");
            assert!(!stdout.contains("wrong context"), "{context}");
        }
    }
    assert!(stdout.contains("guest exited with status 0x00000000"), "{context}");
}

/// The six runs side by side, each on its own drive: one after another
/// the two "flip" runs were 15 of the test's 15.4 s (#937). A "flip" run
/// switches as soon as it listens and listens until it has been told of
/// the change both ways and 1.5 s more have passed (6 s at most), not for
/// a fixed 7.5 s.
#[test]
fn programs_read_connectivity_and_cost_and_hear_of_a_change() {
    let failed: Vec<String> = std::thread::scope(|scope| {
        let mut runs = Vec::new();
        for (exe, bytes) in [("NETSTAT.EXE", NETSTAT_EXE), ("NETSTAT32.EXE", NETSTAT32_EXE)] {
            for args in ["", "metered", "6 flip"] {
                runs.push((format!("{exe} {args}"), scope.spawn(move || run(exe, bytes, args))));
            }
        }
        runs.into_iter().filter_map(|(name, run)| run.join().is_err().then_some(name)).collect()
    });
    assert!(failed.is_empty(), "failed (each printed why above): {failed:?}");
}
