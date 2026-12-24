use super::*;
use crate::memory::{GuestMemory, SharedPages, FILL_RUN};
use ::std::sync::{Arc, Mutex};

const PAGE: usize = 0x1000;

/// A file that counts what is read of it.
#[derive(Clone)]
struct Counted {
    bytes: Arc<Vec<u8>>,
    asked: Arc<Mutex<Vec<(u64, usize)>>>,
    /// Bytes from here up cannot be read (a failing drive).
    broken_from: u64,
}

impl Counted {
    fn new(bytes: Vec<u8>) -> Self {
        Self { bytes: Arc::new(bytes), asked: Default::default(), broken_from: u64::MAX }
    }

    fn bytes_read(&self) -> usize {
        self.asked.lock().unwrap().iter().map(|&(_, n)| n).sum()
    }

    fn reads(&self) -> Vec<(u64, usize)> {
        self.asked.lock().unwrap().clone()
    }
}

impl ReadAt for Counted {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> usize {
        if offset + buffer.len() as u64 > self.broken_from {
            return 0;
        }
        let n = self.bytes.read_at(offset, buffer);
        self.asked.lock().unwrap().push((offset, n));
        n
    }
}

/// Guest memory from `base`, as `map_image_into` writes it.
struct Flat {
    base: u32,
    bytes: Vec<u8>,
}

impl GuestMemory for Flat {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        let at = (va - self.base) as usize;
        self.bytes.get(at..at + len).map(<[u8]>::to_vec)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        let at = (va - self.base) as usize;
        self.bytes.get_mut(at..at + bytes.len())?.copy_from_slice(bytes);
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
}

fn put32(file: &mut [u8], at: usize, value: u32) {
    file[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn get32(file: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(file[at..at + 4].try_into().unwrap())
}

/// The page that a fixup on the last page of the first run lies on.
const RUN_END_PAGE: u32 = (FILL_RUN as u32 - 1) * PAGE as u32;

/// `pe::testing::pe`'s DLL with a code section of `pages` pages after its
/// data, a relocation section with fixups (at a code page's start, a
/// HIGHLOW, and one reaching over the end of its page, on the first code
/// page and on the last page of the first fill run), then an overlay.
fn big_dll(is64: bool, pages: usize) -> Vec<u8> {
    let mut file = crate::pe::testing::pe(is64, true, &[("KERNEL32.dll", &["Sleep"])], &["one"]);
    let optional = 0x58;
    let table = optional + if is64 { 0xF0 } else { 0xE0 };
    let directories = optional + if is64 { 112 } else { 96 };
    let code_rva = get32(&file, optional + 56);
    assert!(code_rva < RUN_END_PAGE && (code_rva as usize) + pages * PAGE > RUN_END_PAGE as usize + PAGE);
    let code_raw = file.len();
    file.extend((0..pages * PAGE).map(|i| (i * 13 + 5) as u8));
    let reloc_rva = code_rva + (pages * PAGE) as u32;
    let reloc_raw = file.len();
    let (kind, straddling) = if is64 { (0xA000u16, 0xFFCu16) } else { (0x3000, 0xFFE) };
    let mut relocations = Vec::new();
    for page in [code_rva, RUN_END_PAGE] {
        relocations.extend_from_slice(&page.to_le_bytes());
        relocations.extend_from_slice(&16u32.to_le_bytes());
        for entry in [kind, 0x3100, kind | straddling, 0] {
            relocations.extend_from_slice(&entry.to_le_bytes());
        }
    }
    let reloc_size = relocations.len() as u32;
    relocations.resize(0x200, 0);
    file.extend_from_slice(&relocations);
    file.extend(vec![0x7Au8; 0x10000]);
    for (index, (name, rva, raw, size)) in [(b".text\0\0\0", code_rva, code_raw, pages * PAGE), (b".reloc\0\0", reloc_rva, reloc_raw, 0x200)].into_iter().enumerate() {
        let header = table + 40 * (index + 1);
        file[header..header + 8].copy_from_slice(name);
        put32(&mut file, header + 8, size as u32);
        put32(&mut file, header + 12, rva);
        put32(&mut file, header + 16, size as u32);
        put32(&mut file, header + 20, raw as u32);
        put32(&mut file, header + 36, 0x6000_0020);
    }
    file[0x46..0x48].copy_from_slice(&3u16.to_le_bytes());
    put32(&mut file, optional + 56, reloc_rva + PAGE as u32);
    put32(&mut file, directories + 40, reloc_rva);
    put32(&mut file, directories + 44, reloc_size);
    file
}

/// The image as `map_image_into` lays it out at `base`.
fn eager(image: &PeImage, base: u32) -> Vec<u8> {
    let mut memory = Flat { base, bytes: vec![0; image.size_of_image as usize] };
    assert!(crate::loader::map_image_into("big.dll", image, &mut memory, base).unwrap());
    memory.bytes
}

fn page_bytes(pages: &SharedPages, index: usize) -> Vec<u8> {
    let page = pages.page(index).expect("filled");
    // SAFETY: a filled page of `pages`, PAGE bytes, only read.
    unsafe { core::slice::from_raw_parts(page, PAGE) }.to_vec()
}

#[test]
fn an_image_filled_a_run_at_a_time_is_the_image_laid_out_whole() {
    // PE32, PE32+, and PE32+ linked above 4 GiB (moved below it even at
    // the base it gets, its header naming that base).
    for (is64, high) in [(false, false), (true, false), (true, true)] {
        let mut file = big_dll(is64, 40);
        if high {
            put32(&mut file, 0x58 + 28, 1);
        }
        let whole = PeImage::parse(file.clone()).unwrap();
        assert_eq!(whole.preferred_base > u64::from(u32::MAX), high);
        // At its own base (no relocations applied) and moved.
        for base in [whole.image_base, 0x2345_0000] {
            let expected = eager(&whole, base);
            let counted = Counted::new(file.clone());
            let image = PeImage::parse_file(&counted).unwrap();
            let source = ImageSource::new("big.dll", &image, base, Box::new(counted.clone())).unwrap();
            assert_eq!(source.size(), expected.len());
            let pages = SharedPages::lazy(source.size(), Box::new(source)).unwrap();
            // The page a fixup from the run before reaches into first.
            let count = pages.len() / PAGE;
            let first = FILL_RUN;
            for index in core::iter::once(first).chain((0..count).rev()) {
                assert_eq!(page_bytes(&pages, index), expected[index * PAGE..(index + 1) * PAGE], "64-bit {is64} at {base:#x}, page {index}");
            }
            if base != whole.image_base || high {
                // The fixups over the ends of pages were applied.
                let code = &whole.sections[1];
                let at = RUN_END_PAGE as usize + if is64 { 0xFFC } else { 0xFFE };
                let raw = code.raw_offset as usize + at - code.virtual_address as usize;
                assert_ne!(expected[at..at + 8], file[raw..raw + 8], "relocated over the page's end");
            }
        }
    }
}

#[test]
fn a_dll_parsed_through_its_file_reads_its_headers_and_tables_only() {
    for is64 in [false, true] {
        let file = big_dll(is64, 256);
        let whole = PeImage::parse(file.clone()).unwrap();
        let counted = Counted::new(file.clone());
        let image = PeImage::parse_file(&counted).unwrap();
        assert_eq!(format!("{:?}", image.sections), format!("{:?}", whole.sections));
        assert_eq!(format!("{:?}", image.imports), format!("{:?}", whole.imports));
        let exports = |image: &PeImage| {
            let directory = image.export_directory.as_ref().unwrap();
            let mut names: Vec<_> = directory.names.iter().map(|(name, &index)| (name.clone(), index)).collect();
            names.sort();
            (directory.addresses.clone(), names)
        };
        assert_eq!(exports(&image), exports(&whole));
        assert_eq!((image.image_base, image.size_of_image, image.relocations, image.is64), (whole.image_base, whole.size_of_image, whole.relocations, whole.is64));
        assert_eq!(*image.bytes, file[..whole.size_of_headers as usize], "its headers kept");
        assert!(counted.bytes_read() <= 32 * 1024, "{:?}", counted.reads());
        // Laid out at another base: the relocation table read, then one
        // code page touched reads its run (and of a fixup over its edge).
        let before = counted.bytes_read();
        let source = ImageSource::new("big.dll", &image, 0x2345_0000, Box::new(counted.clone())).unwrap();
        let pages = SharedPages::lazy(source.size(), Box::new(source)).unwrap();
        assert!(counted.bytes_read() - before <= 0x200, "the relocation table: {:?}", counted.reads());
        let before = counted.bytes_read();
        pages.page(100).unwrap();
        assert_eq!(pages.filled_count(), FILL_RUN);
        let fill = counted.bytes_read() - before;
        assert!(fill <= FILL_RUN * PAGE + 16, "{fill}");
        let overlay = file.len() as u64 - 0x10000;
        assert!(counted.reads().iter().all(|&(at, n)| at + n as u64 <= overlay), "never the overlay");
        assert!(counted.bytes_read() < file.len() / 8);
    }
}

#[test]
fn a_run_reads_beyond_itself_only_the_bytes_of_a_fixup_over_its_edge() {
    // A run's neighbours are other blocks of the file (#1973): a fill read
    // 8 bytes on each side, a 64 KiB block from the disk for each.
    for is64 in [false, true] {
        let file = big_dll(is64, 40);
        let counted = Counted::new(file.clone());
        let image = PeImage::parse_file(&counted).unwrap();
        let source = ImageSource::new("big.dll", &image, 0x2345_0000, Box::new(counted.clone())).unwrap();
        let pages = SharedPages::lazy(source.size(), Box::new(source)).unwrap();
        // The second run: a fixup from the first run's last page reaches
        // into it (8 bytes from 0xFFC, 4 from 0xFFE), all of it code.
        let before = counted.bytes_read();
        pages.page(FILL_RUN).unwrap();
        let reach = if is64 { 4 } else { 2 };
        assert_eq!(counted.bytes_read() - before, FILL_RUN * PAGE + reach, "64-bit {is64}: {:?}", counted.reads());
        // The third: no fixup near, its own bytes only (code, then the
        // relocation section, then nothing in the file).
        let before = counted.bytes_read();
        pages.page(2 * FILL_RUN).unwrap();
        assert!(counted.bytes_read() - before <= FILL_RUN * PAGE, "64-bit {is64}: {:?}", counted.reads());
        // Still the image laid out whole.
        let whole = PeImage::parse(file.clone()).unwrap();
        let expected = eager(&whole, 0x2345_0000);
        for index in FILL_RUN..(3 * FILL_RUN).min(pages.len() / PAGE) {
            assert_eq!(page_bytes(&pages, index), expected[index * PAGE..(index + 1) * PAGE], "64-bit {is64}, page {index}");
        }
    }
}

#[test]
fn an_image_view_filled_a_run_at_a_time_is_the_view_laid_out_whole() {
    // CreateFileMapping(SEC_IMAGE)'s view (#1973): what `map_image` lays
    // out at the view's address, its header naming it, for PE32 and
    // PE32+ (linked below and above 4 GiB), moved and not.
    for (is64, high) in [(false, false), (true, false), (true, true)] {
        let mut file = big_dll(is64, 40);
        if high {
            put32(&mut file, 0x58 + 28, 1);
        }
        let whole = PeImage::parse(file.clone()).unwrap();
        let own = (whole.preferred_base <= u64::from(u32::MAX)).then_some(whole.preferred_base as u32);
        for view in own.into_iter().chain([0x2345_0000]) {
            let mut at = whole.clone();
            at.image_base = view;
            let expected = crate::loader::map_image("view", &at).unwrap();
            let counted = Counted::new(file.clone());
            let image = PeImage::parse_file(&counted).unwrap();
            let source = ImageViewSource::new("view", &image, view, Box::new(counted.clone())).unwrap();
            let pages = SharedPages::lazy(expected.len(), Box::new(source)).unwrap();
            assert_eq!(pages.filled_count(), 0, "nothing laid out when mapped");
            for index in (0..pages.len() / PAGE).rev() {
                assert_eq!(page_bytes(&pages, index), expected[index * PAGE..(index + 1) * PAGE], "64-bit {is64} high {high} at {view:#x}, page {index}");
            }
        }
    }
}

#[test]
fn a_touch_reads_its_run_and_untouched_pages_nothing() {
    let file: Vec<u8> = (0..(1 << 20) + 100).map(|i: usize| (i * 7 + 3) as u8).collect();
    let counted = Counted::new(file.clone());
    let pages = SharedPages::lazy(file.len(), Box::new(FileRangeSource::new(Box::new(counted.clone()), 0, file.len()))).unwrap();
    assert!(pages.is_lazy());
    assert_eq!((pages.filled_count(), counted.bytes_read()), (0, 0), "nothing read when mapped");
    assert_eq!(page_bytes(&pages, 37), file[37 * PAGE..38 * PAGE]);
    assert_eq!(counted.reads(), [(32 * PAGE as u64, FILL_RUN * PAGE)], "its run, in one read");
    assert_eq!(pages.filled_count(), FILL_RUN);
    assert!((32..48).all(|i| pages.filled(i).is_some()) && pages.filled(31).is_none() && pages.filled(48).is_none());
    page_bytes(&pages, 40);
    assert_eq!(counted.reads().len(), 1, "a page of a filled run reads nothing");
    // The last run: the file's last 100 bytes, zeros after.
    let last = pages.len() / PAGE - 1;
    assert_eq!(pages.run_of(last), 256..257);
    let tail = page_bytes(&pages, last);
    assert_eq!(tail[..100], file[1 << 20..]);
    assert!(tail[100..].iter().all(|&b| b == 0));
    assert_eq!(counted.bytes_read(), FILL_RUN * PAGE + 100);
}

#[test]
fn a_view_past_the_end_of_its_file_or_its_length_is_zeros() {
    let file: Vec<u8> = (0..0x15000usize).map(|i| (i % 251) as u8 + 1).collect();
    // From 64 KiB on, 0x9000 bytes: 0x4000 of them past the file's end.
    let view = SharedPages::lazy(0x9000, Box::new(FileRangeSource::new(Box::new(Counted::new(file.clone())), 0x10000, 0x9000))).unwrap();
    let bytes = view.read(0, 0x9000);
    assert_eq!(bytes[..0x5000], file[0x10000..]);
    assert!(bytes[0x5000..].iter().all(|&b| b == 0));
    // A view 0x1234 bytes long: its page past them is zeros.
    let short = SharedPages::lazy(0x1234, Box::new(FileRangeSource::new(Box::new(Counted::new(file.clone())), 0, 0x1234))).unwrap();
    let page = page_bytes(&short, 1);
    assert_eq!(page[..0x234], file[0x1000..0x1234]);
    assert!(page[0x234..].iter().all(|&b| b == 0));
}

#[test]
fn the_kernel_reading_pages_not_filled_reads_the_files_bytes() {
    // What a call reading the process's memory there reaches (the
    // kernel's `touch`, through `SharedPages::page`): never zeros.
    let file: Vec<u8> = (0..0x40000usize).map(|i| (i * 31 + 7) as u8).collect();
    let counted = Counted::new(file.clone());
    let pages = SharedPages::lazy(file.len(), Box::new(FileRangeSource::new(Box::new(counted.clone()), 0, file.len()))).unwrap();
    // Across the end of the first run.
    let at = FILL_RUN * PAGE - 0x10;
    assert_eq!(pages.read(at, 0x20), file[at..at + 0x20]);
    assert_eq!(pages.filled_count(), 2 * FILL_RUN);
}

#[test]
fn a_page_that_cannot_be_read_is_not_filled_and_others_are() {
    let file: Vec<u8> = (0..0x40000usize).map(|i| i as u8).collect();
    let mut counted = Counted::new(file.clone());
    counted.broken_from = 0x20000;
    let pages = SharedPages::lazy(file.len(), Box::new(FileRangeSource::new(Box::new(counted), 0, file.len()))).unwrap();
    assert!(pages.page(FILL_RUN * 2 + 1).is_none(), "its fault is the program's, not zeros");
    assert_eq!(pages.filled_count(), 0);
    assert_eq!(page_bytes(&pages, 3), file[3 * PAGE..4 * PAGE]);
}

#[test]
fn unmapping_the_pages_lets_go_of_the_file() {
    let counted = Counted::new(vec![1u8; 0x8000]);
    let pages = SharedPages::lazy(0x8000, Box::new(FileRangeSource::new(Box::new(counted.clone()), 0, 0x8000))).unwrap();
    page_bytes(&pages, 0);
    assert_eq!(Arc::strong_count(&counted.bytes), 2);
    drop(pages);
    assert_eq!(Arc::strong_count(&counted.bytes), 1, "the range and its file gone with the mapping");
}

#[test]
fn pages_filled_once_are_not_filled_again_by_another_process() {
    // Several processes map the pages: the second asking reads nothing.
    let counted = Counted::new(vec![9u8; 0x20000]);
    let pages = Arc::new(SharedPages::lazy(0x20000, Box::new(FileRangeSource::new(Box::new(counted.clone()), 0, 0x20000))).unwrap());
    let other = pages.clone();
    ::std::thread::spawn(move || {
        other.page(5).unwrap();
    })
    .join()
    .unwrap();
    let reads = counted.reads().len();
    assert_eq!(pages.page(6), pages.filled(6));
    assert_eq!(counted.reads().len(), reads);
}

#[test]
fn a_files_first_page_tells_a_native_image_from_an_assembly() {
    use crate::pe::{data_directory, testing, CLR_DIRECTORY};
    // (What decides whether a big DLL is read in parts.)
    for is64 in [false, true] {
        assert_eq!(data_directory(&big_dll(is64, 20)[..4096], CLR_DIRECTORY), Some((0, 0)));
    }
    let assembly = testing::with_clr_header(testing::pe(false, true, &[], &[]), 1);
    assert_eq!(data_directory(&assembly[..4096.min(assembly.len())], CLR_DIRECTORY), Some((0x180, 72)));
    assert_eq!(data_directory(&[0x4D, 0x5A, 0, 0], CLR_DIRECTORY), None, "too short to tell");
    assert_eq!(data_directory(&vec![1u8; 4096], CLR_DIRECTORY), None, "no PE file");
}

#[test]
fn rights_given_to_pages_not_mapped_yet_are_kept_for_them() {
    let mut rights = PageRights::new(8);
    assert!((0..8).all(|i| rights.get(i) == PageAccess::ReadWrite), "copy-on-write until told otherwise");
    // From before the range into its third page.
    rights.set(0x1000_0000, 0x0FFF_F000, 0x3001, PageAccess::ReadOnly);
    assert_eq!((0..4).map(|i| rights.get(i)).collect::<Vec<_>>(), [PageAccess::ReadOnly, PageAccess::ReadOnly, PageAccess::ReadOnly, PageAccess::ReadWrite]);
    // Past its end: its last pages only.
    rights.set(0x1000_0000, 0x1000_6800, 0x10_0000, PageAccess::NoAccess);
    assert_eq!((5..9).map(|i| rights.get(i)).collect::<Vec<_>>(), [PageAccess::ReadWrite, PageAccess::NoAccess, PageAccess::NoAccess, PageAccess::ReadWrite]);
    // Outside it altogether: nothing.
    let before = rights.clone();
    rights.set(0x1000_0000, 0x2000_0000, 0x1000, PageAccess::NoAccess);
    rights.set(0x1000_0000, 0x0F00_0000, 0x1000, PageAccess::NoAccess);
    assert_eq!(rights, before);
}
