use super::*;
use std::cell::Cell;
use std::rc::Rc;

/// A value that counts how many of its kind were let go.
struct Counted(u32, Rc<Cell<u32>>);

impl Drop for Counted {
    fn drop(&mut self) {
        self.1.set(self.1.get() + 1);
    }
}

#[test]
fn a_value_is_made_once_for_its_key() {
    let mut kept = Kept::new(8);
    let made = Cell::new(0);
    for _ in 0..3 {
        let v = kept.get_or_make(0xFF_FFFF, || {
            made.set(made.get() + 1);
            Some(7)
        });
        assert_eq!(v, Some(&7));
    }
    assert_eq!(made.get(), 1);
    assert_eq!(kept.get_or_make(0x00_0000, || Some(9)), Some(&9));
    assert_eq!(kept.len(), 2);
}

#[test]
fn what_could_not_be_made_is_not_kept_and_is_tried_again() {
    let mut kept: Kept<u32, u32> = Kept::new(8);
    assert_eq!(kept.get_or_make(1, || None), None);
    assert!(kept.is_empty());
    assert_eq!(kept.get_or_make(1, || Some(3)), Some(&3));
}

#[test]
fn a_full_store_lets_everything_go_and_starts_again() {
    let gone = Rc::new(Cell::new(0));
    let mut kept = Kept::new(3);
    for key in 0..3 {
        kept.get_or_make(key, || Some(Counted(key, gone.clone())));
    }
    assert_eq!((kept.len(), gone.get()), (3, 0));
    // Asked again: kept, nothing made or let go.
    assert_eq!(kept.get_or_make(1, || panic!("kept")).map(|c| c.0), Some(1));
    // A fourth: the three let go (freed), the fourth kept.
    let fourth = kept.get_or_make(3, || Some(Counted(3, gone.clone())));
    assert_eq!(fourth.map(|c| c.0), Some(3));
    assert_eq!((kept.len(), gone.get()), (1, 3));
    drop(kept);
    assert_eq!(gone.get(), 4, "and what is kept is let go with the store");
}
