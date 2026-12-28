//! The table of defined names by itself; what the program's calls make of
//! it is `smallapi/kernel32_dosdev_tests.rs`.

use super::*;

fn seen(path: &str) -> String {
    String::from_utf8(through(path.as_bytes()).into_owned()).unwrap()
}

#[test]
fn a_path_on_a_defined_drive_is_the_folders() {
    assert_eq!(seen("Q:\\x"), "Q:\\x", "not defined");
    define_device("q:", "\\??\\C:\\one".into());
    for (path, is) in [
        ("Q:\\x\\y.txt", "C:\\one\\x\\y.txt"),
        ("q:/x", "C:\\one\\x"),
        ("\\\\?\\Q:\\x", "C:\\one\\x"),
        ("Q:\\", "C:\\one"),
        // Not out of the drive.
        ("Q:\\..\\..\\x\\..\\y", "C:\\one\\y"),
        ("C:\\Q:\\x", "C:\\Q:\\x"),
        ("\\\\server\\share\\x", "\\\\server\\share\\x"),
    ] {
        assert_eq!(seen(path), is, "{path}");
    }
    // A drive in a defined drive, and a whole drive.
    define_device("R:", "\\??\\Q:\\two\\".into());
    assert_eq!(seen("R:\\x"), "C:\\one\\two\\x");
    assert_eq!(drive_behind(b'R'), b'C');
    define_device("S:", format!("{}\\three", super::super::volume_device(b'C')));
    assert_eq!(seen("S:\\x"), "C:\\three\\x");
    define_device("T:", "\\??\\C:\\".into());
    assert_eq!((seen("T:\\"), seen("T:\\x")), ("C:\\".into(), "C:\\x".into()));
    // Two that stand for each other end somewhere, on no drive.
    define_device("U:", "\\??\\V:\\a".into());
    define_device("V:", "\\??\\U:\\b".into());
    assert!(!seen("U:\\x").starts_with("C:"));
    // No folder of a drive.
    define_device("W:", "\\Device\\Null".into());
    assert_eq!(seen("W:\\x"), "W:\\x");
}

#[test]
fn the_newest_definition_counts_until_it_is_taken_back() {
    define_device("Q:", "\\??\\C:\\one".into());
    define_device("Q:", "\\??\\C:\\two".into());
    assert_eq!(seen("Q:\\x"), "C:\\two\\x");
    assert_eq!(undefine_device("Q:", Some("\\??\\c:\\TWO"), true), Ok(()));
    assert_eq!(seen("Q:\\x"), "C:\\one\\x");
    assert_eq!(undefine_device("Q:", Some("\\??\\C:\\o"), true), Err(2));
    assert_eq!(undefine_device("Q:", Some("\\??\\C:\\o"), false), Ok(()));
    assert_eq!(defined_letters(), 0);
    // What is not there may be taken back.
    assert_eq!(undefine_device("Q:", None, false), Ok(()));
}
