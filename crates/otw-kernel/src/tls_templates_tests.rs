use super::*;
use crate::loader::MappedModule;
use crate::pe::{testing::pe, PeImage};

/// A program linked at `base` without relocations, its TLS directory at
/// 0x1000 naming the data "abcd" at 0x1080, 4 bytes of zero fill and an
/// index variable at 0x10C0.
fn with_tls(is64: bool, base: u64) -> MappedModule {
    let mut file = pe(is64, false, &[], &[]);
    let optional = 0x58;
    file[optional + 16..optional + 20].copy_from_slice(&0x1000u32.to_le_bytes());
    if is64 {
        file[optional + 24..optional + 32].copy_from_slice(&base.to_le_bytes());
    } else {
        file[optional + 28..optional + 32].copy_from_slice(&(base as u32).to_le_bytes());
    }
    let image = PeImage::parse(file.clone()).unwrap();
    let mut memory = file;
    memory.resize(0x2000, 0);
    let (directories, width) = if is64 { (optional + 112, 8) } else { (optional + 96, 4) };
    memory[directories + 72..directories + 76].copy_from_slice(&0x1000u32.to_le_bytes());
    memory[directories + 76..directories + 80].copy_from_slice(&40u32.to_le_bytes());
    for (index, rva) in [0x1080u64, 0x1084, 0x10C0].into_iter().enumerate() {
        let at = 0x1000 + index * width;
        memory[at..at + width].copy_from_slice(&(base + rva).to_le_bytes()[..width]);
    }
    memory[0x1000 + 4 * width] = 4;
    memory[0x1080..0x1084].copy_from_slice(b"abcd");
    MappedModule { name: "APP.EXE".into(), image, memory: memory.into() }
}

/// Wherever the program runs: also where the low half of its base is not
/// its low view's (#2652), and is 0.
#[test]
fn a_programs_template_is_read_where_it_runs() {
    for (is64, base) in [(false, 0x40_0000u64), (true, 0x40_0000), (true, 0x1_4000_0000), (true, 0x1_0000_0000), (true, 0x7FF6_0000_0000)] {
        let mut written = Vec::new();
        let templates = of_modules(&[with_tls(is64, base), with_tls(is64, base)], |at, index| written.push((at, index)));
        assert_eq!(templates, [b"abcd\0\0\0\0".to_vec(), b"abcd\0\0\0\0".to_vec()], "{base:#x}");
        assert_eq!(written, [(base + 0x10C0, 0), (base + 0x10C0, 1)], "{base:#x}");
    }
}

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
