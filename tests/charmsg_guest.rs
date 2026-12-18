//! What a message loop gets for a typed or posted character (#691), in the
//! headless runner: `CHARMSG.EXE` and `CHARMSG32.EXE`
//! (scripts/guests/charmsg.c, built by scripts/build-charmsg-guest.sh)
//! take "’éż" typed four times, with GetMessageA, GetMessageW, GetMessageA
//! and PeekMessageW in turn, into an ANSI window and then a Unicode one,
//! and write what the loop got in the MSG and what the window procedure
//! got; then a character posted with PostMessageA fetched by GetMessageW
//! and one posted with PostMessageW fetched by PeekMessageA. As Windows
//! (code page 1252): the A functions give ’ as 0x92 and ż, which the code
//! page lacks, as its best fit 'z' (WideCharToMultiByte's, #707); the W
//! functions UTF-16; a procedure gets its own form whatever the loop had.

#[path = "common/test_dir.rs"]
mod test_dir;

const CHARMSG_EXE: &[u8] = include_bytes!("../binaries/guests/CHARMSG.EXE");
const CHARMSG32_EXE: &[u8] = include_bytes!("../binaries/guests/CHARMSG32.EXE");

#[test]
#[ignore = "runs a guest program in the headless runner: `make test-real`"]
fn a_message_loop_gets_typed_characters_in_its_functions_form() {
    for (exe, bytes) in [("CHARMSG.EXE", CHARMSG_EXE), ("CHARMSG32.EXE", CHARMSG32_EXE)] {
        let drive = test_dir::TestDir::new(&format!("charmsg-{exe}"));
        std::fs::create_dir_all(drive.join("OTW")).unwrap();
        std::fs::write(drive.join("OTW").join(exe), bytes).unwrap();
        // ’ é ż, four times.
        let script = format!("f CHARA 20; t 1; {}t 5", "k 0 #8217; k 0 #233; k 0 #380; w 2; ".repeat(4));
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_otw-vm"))
            .arg("--run")
            .arg(drive.join("OTW").join(exe))
            .env("OTW_DRIVE_C", &drive)
            .env("OTW_HOST_CLIPBOARD", "0")
            .env("OTW_INPUT", &script)
            .env_remove("OTW_IDLE_EXIT")
            .output()
            .expect("otw-vm runs");
        let _ = std::fs::remove_dir_all(&drive);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let context = format!("{exe}\nstdout:\n{stdout}\nstderr:\n{}", String::from_utf8_lossy(&output.stderr));
        let lines: Vec<&str> = stdout.lines().map(str::trim).filter(|l| l.split(' ').count() == 3 && l.as_bytes()[1] == b' ').collect();
        let expected = [
            // GetMessageA, DispatchMessageA to the ANSI window.
            "1 get 92", "1 procA 92", "1 get e9", "1 procA e9", "1 get 7a", "1 procA 7a",
            // GetMessageW, DispatchMessageW to the ANSI window.
            "2 get 2019", "2 procA 92", "2 get e9", "2 procA e9", "2 get 17c", "2 procA 7a",
            // GetMessageA, DispatchMessageA to the Unicode window: what the
            // code page lacks stays its best fit.
            "3 get 92", "3 procW 2019", "3 get e9", "3 procW e9", "3 get 7a", "3 procW 7a",
            // PeekMessageW, DispatchMessageW to the Unicode window.
            "4 get 2019", "4 procW 2019", "4 get e9", "4 procW e9", "4 get 17c", "4 procW 17c",
            // Posted: PostMessageA's 0x92 to GetMessageW, PostMessageW's ż
            // to PeekMessageA (then dispatched to the ANSI window).
            "p postA-getW 2019", "p postW-peekA 7a", "p procA 7a",
            "e done 0",
        ];
        assert_eq!(lines, expected, "{context}");
        assert!(stdout.contains("guest exited with status 0x00000000"), "{context}");
    }
}
