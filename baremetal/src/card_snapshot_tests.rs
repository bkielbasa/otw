use super::*;

#[test]
fn a_reader_gets_the_status_kept_last_however_old() {
    let mut snapshot: Snapshot<&str> = Snapshot::new();
    assert_eq!(snapshot.kept(), None, "none yet: the reader reads the card this once");
    snapshot.store("up", 10);
    assert_eq!(snapshot.kept(), Some("up"));
    snapshot.store("down", 20);
    assert_eq!(snapshot.kept(), Some("down"));
    // Never the card again, however long the network task takes.
    assert_eq!(snapshot.kept(), Some("down"));
}

#[test]
fn the_network_task_reads_the_card_a_quarter_second_after_the_last_time() {
    let mut snapshot = Snapshot::new();
    assert!(snapshot.due(0), "none kept yet");
    snapshot.store(1, 1_000);
    assert!(!snapshot.due(1_000));
    assert!(!snapshot.due(1_000 + REFRESH_US - 1));
    assert!(snapshot.due(1_000 + REFRESH_US));
    // A status stored at once (the settings changed) counts as the last.
    snapshot.store(2, 2_000_000);
    assert!(!snapshot.due(2_000_000 + REFRESH_US / 2));
    // (A clock read on another processor a little behind: not due.)
    assert!(!snapshot.due(1_999_000));
}
