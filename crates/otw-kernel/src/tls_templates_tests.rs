use super::*;

#[test]
fn a_dll_loaded_and_freed_again_and_again_has_one_index() {
    let mut templates = Templates::from(vec![vec![1, 2]]);
    assert_eq!(templates.add(&[7; 8]), Added::New(1));
    for _ in 0..100 {
        templates.remove(1);
        assert_eq!(templates.add(&[7; 8]), Added::Again(1, vec![7; 8]));
    }
    assert_eq!(templates.list().len(), 2);
}

#[test]
fn an_index_is_taken_by_data_that_fits_its_blocks() {
    let mut templates = Templates::new();
    assert_eq!(templates.add(&[1; 4]), Added::New(0));
    assert_eq!(templates.add(&[2; 8]), Added::New(1));
    templates.remove(0);
    templates.remove(0);
    // A thread that starts meanwhile has a block for it all the same.
    assert_eq!(templates.list()[0], [0; 4]);
    // Too large for the blocks given back: an index of its own.
    assert_eq!(templates.add(&[3; 6]), Added::New(2));
    // Smaller: nothing of the DLL before is left after it.
    assert_eq!(templates.add(&[4; 2]), Added::Again(0, vec![4, 4, 0, 0]));
    assert_eq!(templates.add(&[5; 2]), Added::New(3));
    // An index there is not.
    templates.remove(9);
    assert_eq!(templates.add(&[]), Added::New(4));
}
