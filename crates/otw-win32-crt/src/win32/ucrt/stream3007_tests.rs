//! `fgetc` and `fgets` take the bytes at hand from the stream's buffer
//! (`ready_byte`, #3007) and read a file as before.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::{on_drive, Sparse};
use super::*;

const EOF: u64 = 0xFFFF_FFFF;

/// A dictionary of 1,500 lines ending in CR LF: several fills of a
/// stream's buffer.
fn dictionary() -> Vec<u8> {
    (0..1500).flat_map(|i| format!("word{i}/AB\r\n").into_bytes()).collect()
}

fn open(ctx: &ApiContext, m: &mut Sparse, mode: &[u8]) -> u64 {
    m.write_bytes(0x200, b"C:\\DICT.TXT\0").unwrap();
    m.write_bytes(0x300, mode).unwrap();
    let file = crt(ctx, m, "fopen", &[0x200, 0x300]);
    assert_ne!(file, 0);
    file
}

fn crt(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    let outcome = call(ctx, m, name, args).unwrap();
    outcome.wide.unwrap_or(outcome.value as u64)
}

/// As Visual C++'s `std::ifstream` reads: `fgetc`, `ungetc` of it, and
/// `fgetc` again for every character, to the file's end.
#[test]
fn a_file_read_a_character_at_a_time_with_each_pushed_back_once_is_whole() {
    let (ctx, mut m) = on_drive("fgetc3007");
    let root = crate::win32::crt::TEST_DRIVE.with(|d| d.borrow().clone()).unwrap();
    let text = dictionary();
    std::fs::write(root.join("DICT.TXT"), &text).unwrap();
    let file = open(&ctx, &mut m, b"rb\0");
    assert_eq!(ready_byte(&ctx, file), None, "nothing read yet: the buffer is not filled");
    let mut got = Vec::new();
    let mut at_hand = 0;
    loop {
        let c = crt(&ctx, &mut m, "fgetc", &[file]) & 0xFFFF_FFFF;
        if c == EOF {
            break;
        }
        assert_eq!(crt(&ctx, &mut m, "ungetc", &[c, file]) & 0xFFFF_FFFF, c);
        // (The byte given back sits in the buffer, at hand.)
        let in_buffer = stream(&ctx, file).is_some_and(|s| s.pushed.is_empty())
            && with_buffer(&ctx, file, |b| b.read.get(b.taken).copied()) == Some(c as u8);
        at_hand += usize::from(in_buffer);
        assert_eq!(crt(&ctx, &mut m, "fgetc", &[file]) & 0xFFFF_FFFF, c);
        got.push(c as u8);
    }
    assert_eq!(got, text);
    assert_eq!(at_hand, text.len());
    assert_ne!(crt(&ctx, &mut m, "feof", &[file]), 0);
    assert_eq!(crt(&ctx, &mut m, "fgetc", &[file]) & 0xFFFF_FFFF, EOF);
    assert_eq!(ready_byte(&ctx, file), None, "nothing at the file's end");
    assert_eq!(crt(&ctx, &mut m, "fclose", &[file]), 0);
}

/// The bytes at hand are the buffer's next ones, and the stream's
/// position counts them.
#[test]
fn the_bytes_at_hand_are_the_next_of_the_buffer_and_move_the_position() {
    let (ctx, mut m) = on_drive("ready3007");
    let root = crate::win32::crt::TEST_DRIVE.with(|d| d.borrow().clone()).unwrap();
    let text = dictionary();
    std::fs::write(root.join("DICT.TXT"), &text).unwrap();
    let file = open(&ctx, &mut m, b"rb\0");
    assert_eq!(crt(&ctx, &mut m, "fgetc", &[file]), u64::from(b'w'), "the first one fills the buffer");
    assert_eq!(ready_byte(&ctx, file), Some(b'o'));
    assert_eq!(crt(&ctx, &mut m, "fgetc", &[file]), u64::from(b'r'));
    assert_eq!(crt(&ctx, &mut m, "ftell", &[file]), 3);
    // A read of any length goes on behind them.
    assert_eq!(crt(&ctx, &mut m, "fread", &[0x1000, 1, 4, file]), 4);
    assert_eq!(m.read_bytes(0x1000, 4).unwrap(), b"d0/A");
    // A binary seek inside the fill keeps it; one past the fill empties it.
    assert_eq!(crt(&ctx, &mut m, "fseek", &[file, 4, 0]), 0);
    assert_eq!(ready_byte(&ctx, file), Some(b'0'));
    assert_eq!(crt(&ctx, &mut m, "fseek", &[file, 5000, 0]), 0);
    assert_eq!(ready_byte(&ctx, file), None);
    assert_eq!(crt(&ctx, &mut m, "fgetc", &[file]), u64::from(text[5000]));
    assert_eq!(crt(&ctx, &mut m, "fclose", &[file]), 0);
    // No stream: none. Standard input is never read here.
    assert_eq!(ready_byte(&ctx, file), None);
    assert_eq!(ready_byte(&ctx, 0x1_0000_0000 | file), None, "a pointer above 4 GiB is no stream");
}

/// fgets in text mode: each line with its CR LF as one line feed, the
/// lines that end a fill of the buffer too, then NULL.
#[test]
fn fgets_reads_each_line_of_a_text_file() {
    let (ctx, mut m) = on_drive("fgets3007");
    let root = crate::win32::crt::TEST_DRIVE.with(|d| d.borrow().clone()).unwrap();
    std::fs::write(root.join("DICT.TXT"), dictionary()).unwrap();
    let file = open(&ctx, &mut m, b"r\0");
    for i in 0..1500 {
        assert_eq!(crt(&ctx, &mut m, "fgets", &[0x1000, 64, file]), 0x1000, "line {i}");
        let line = format!("word{i}/AB\n\0");
        assert_eq!(m.read_bytes(0x1000, line.len()).unwrap(), line.as_bytes(), "line {i}");
    }
    assert_eq!(crt(&ctx, &mut m, "fgets", &[0x1000, 64, file]), 0);
    // A line longer than the room given comes in pieces.
    assert_eq!(crt(&ctx, &mut m, "fseek", &[file, 0, 0]), 0);
    assert_eq!(crt(&ctx, &mut m, "fgets", &[0x1000, 4, file]), 0x1000);
    assert_eq!(m.read_bytes(0x1000, 4).unwrap(), b"wor\0");
    assert_eq!(crt(&ctx, &mut m, "fgets", &[0x1000, 64, file]), 0x1000);
    assert_eq!(m.read_bytes(0x1000, 7).unwrap(), b"d0/AB\n\0");
    assert_eq!(crt(&ctx, &mut m, "fclose", &[file]), 0);
}
