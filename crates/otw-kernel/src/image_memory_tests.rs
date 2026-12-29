//! The pages of a program's image shared by its processes (#2853).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::image_file::{self, tests::program};
use crate::pe::ReadAt;
use crate::sized::TestHeap;

const SIZE: usize = 0x40_0000;

/// A file that is there once, however many read it.
struct File(Vec<u8>);

impl ReadAt for File {
    fn len(&self) -> u64 {
        self.0.len() as u64
    }
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> usize {
        self.0.read_at(offset, buffer)
    }
}

/// An image of `file` in parts, for one process more.
fn opened(file: &Arc<File>, identity: &str) -> PeImage {
    image_file::parse(file.clone(), identity).unwrap()
}

fn same(one: &ImageMemory, other: &ImageMemory) -> bool {
    Arc::ptr_eq(one.shared().unwrap(), other.shared().unwrap())
}

#[test]
fn processes_of_one_file_at_one_base_have_one_set_of_pages() {
    let file = Arc::new(File(program(true, 0, SIZE)));
    let image = opened(&file, "same A");
    let whole = loader::map_image("app.exe", &PeImage::parse(file.0.clone()).unwrap()).unwrap();
    let mut first = ImageMemory::of("app.exe", &image).unwrap();
    let second = ImageMemory::of("app.exe", &opened(&file, "same A")).unwrap();
    assert!(same(&first, &second));
    assert_eq!(first.shared().unwrap().filled_count(), 0, "nothing is read before it is touched");

    // What one writes, over a page's end too, the other does not see.
    first.write(0x2FFE, b"mine").unwrap();
    assert_eq!(first.read(0x2FFC, 8).unwrap(), [&whole[0x2FFC..0x2FFE], b"mine", &whole[0x3002..0x3004]].concat());
    assert_eq!(second.read(0x2FFC, 8).unwrap(), whole[0x2FFC..0x3004]);
    let own: Vec<(usize, usize)> = first.own().map(|(at, bytes)| (at, bytes.len())).collect();
    assert_eq!(own, [(0x2000, 0x1000), (0x3000, 0x1000)]);
    assert_eq!(second.own().count(), 0);

    // Another base is another image; so is another file by that name.
    let mut moved = image.clone();
    moved.image_base = 0x2345_0000;
    let moved = ImageMemory::of("app.exe", &moved).unwrap();
    assert!(!same(&first, &moved));
    assert!(moved.read(0, whole.len()).unwrap() != whole, "relocated");
    let replaced = Arc::new(File(program(true, 0, SIZE).into_iter().map(|b| if b == 0x55 { 0x56 } else { b }).collect()));
    assert!(!same(&first, &ImageMemory::of("app.exe", &opened(&replaced, "same B")).unwrap()));
    assert_eq!(second.read(0, whole.len()).unwrap(), whole, "it keeps the bytes of its own file");

    // Its pages go with the last process that has them.
    let pages = Arc::downgrade(first.shared().unwrap());
    drop(first);
    assert!(pages.upgrade().is_some());
    drop(second);
    assert!(pages.upgrade().is_none());
}

#[test]
fn what_follows_the_image_is_the_processes_own() {
    let file = Arc::new(File(program(false, 0, SIZE)));
    let mut memory = ImageMemory::of("app.exe", &opened(&file, "tail")).unwrap();
    let end = memory.len();
    assert_eq!(memory.write(end - 1, b"ab"), None, "past its end");
    memory.grow(end + 0x100).unwrap();
    memory.write(end - 1, b"ab").unwrap();
    assert_eq!(memory.read(end - 1, 3).unwrap(), b"ab\0");
    assert_eq!(memory.read(end + 0xFF, 2), None);
    // In parts, all of it: what the process has.
    let mut all = Vec::new();
    assert!(memory.all(|at, bytes| {
        assert_eq!(at, all.len());
        all.extend_from_slice(bytes);
        true
    }));
    assert_eq!(all, memory.read(0, memory.len()).unwrap());
    // Memory of a list alone behaves the same.
    let mut list = ImageMemory::from(all[..end].to_vec());
    list.grow(end + 0x100).unwrap();
    list.write(end - 1, b"ab").unwrap();
    assert_eq!(list.read(0, list.len()).unwrap(), all);
}

#[test]
fn a_page_that_cannot_be_had_is_an_error_not_zeros() {
    /// Fails from the middle on, as a disk does.
    struct Broken(Vec<u8>);
    impl ReadAt for Broken {
        fn len(&self) -> u64 {
            self.0.len() as u64
        }
        fn read_at(&self, offset: u64, buffer: &mut [u8]) -> usize {
            if (0x10_0000..0x30_0000).contains(&offset) { 0 } else { self.0.read_at(offset, buffer) }
        }
    }
    let image = image_file::parse(Arc::new(Broken(program(true, 0, SIZE))), "broken").unwrap();
    let mut memory = ImageMemory::of("app.exe", &image).unwrap();
    assert!(memory.read(0, 0x1000).is_some());
    assert_eq!(memory.read(0x20_0000, 16), None);
    assert_eq!(memory.write(0x20_0000, b"x"), None);
    assert!(!memory.all(|_, _| true));
    assert!(memory.missed(), "and who made something of it can tell");
    // Nor without memory for a run of pages (one nothing has touched).
    let ((), refused) = TestHeap::refusing(0x1_0000, 0, || assert_eq!(memory.read(0x34_0000, 16), None));
    assert!(refused);
    assert!(memory.read(0x34_0000, 16).is_some(), "had once there is");
}

/// Each run of pages a start reads (its headers, its imports, its slots)
/// can fail for want of memory, and the start with it: no zeros stand in
/// for what could not be read, and what it took is given back.
#[test]
fn a_start_short_of_any_run_of_pages_fails_and_gives_all_back() {
    let file = Arc::new(File(program(true, 0, SIZE)));
    let load = || {
        let inputs = vec![("app.exe".to_owned(), opened(&file, "short"))];
        crate::image::Image::load(inputs, "app.exe --type=renderer", &crate::syscall::GenuineFirst, &[])
    };
    drop(load().unwrap());
    for given in 0.. {
        let ((failed, refused), kept) = TestHeap::net(|| {
            let (loaded, refused) = TestHeap::refusing(0x1_0000, given, load);
            (loaded.err().map(|error| error.to_string()), refused)
        });
        if !refused {
            assert_eq!(failed, None);
            assert!(given >= 2, "a run of pages and the room for the command line: {given}");
            break;
        }
        assert!(failed.is_some(), "started without block {given}");
        assert!(kept < 0x1000, "{kept} bytes kept after block {given}");
    }
}

/// What a process costs: the file's bytes, the image laid out and its
/// pages, 3 images each, before; one image for them all now.
#[test]
fn a_second_process_costs_what_it_writes() {
    let file = Arc::new(File(program(true, 0, SIZE)));
    let start = || {
        let image = opened(&file, "cost");
        let mut memory = ImageMemory::of("app.exe", &image).unwrap();
        // Its import slots, its command line, and all of it touched.
        memory.write(0x1000, &[1; 16]).unwrap();
        memory.grow(memory.len() + 64).unwrap();
        assert!(memory.all(|_, _| true));
        (image, memory)
    };
    let (first, for_first) = TestHeap::net(start);
    let (second, for_second) = TestHeap::net(start);
    let size = SIZE as i64;
    assert!(for_first >= size && for_first < size + size / 8, "the first: {for_first:#x} bytes for {size:#x}");
    assert!(for_second < 0x2_0000, "the second: {for_second:#x} bytes");
    assert!(first.1.own_bytes() < 0x2_0000);
    let ((), given_back) = TestHeap::net(|| drop((first, second)));
    assert!(given_back <= -(for_first + for_second) + 0x1000, "{given_back:#x}");
}
