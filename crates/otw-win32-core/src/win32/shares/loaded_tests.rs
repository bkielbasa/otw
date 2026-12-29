//! The table of loaded files on its own (#2451); what programs see of it
//! is in `image2451_tests.rs`.

use super::*;

struct Folder(::std::path::PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let folder = ::std::env::temp_dir().join(format!("otw-loaded-{name}-{}", ::std::process::id()));
        let _ = ::std::fs::remove_dir_all(&folder);
        ::std::fs::create_dir_all(&folder).unwrap();
        Folder(folder)
    }

    fn file(&self, name: &str) -> String {
        let path = self.0.join(name);
        ::std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        ::std::fs::write(&path, name).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn path(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = ::std::fs::remove_dir_all(&self.0);
    }
}

const A: Loader = (71, 0x1000_0000);
const B: Loader = (72, 0x1000_0000);

#[test]
fn an_image_counts_over_a_data_view_and_each_loader_lets_go_of_its_own() {
    let folder = Folder::new("kinds");
    let file = folder.file("a.dll");
    let mut shares = Shares::new();
    shares.hold(&file, A, Kind::Data);
    assert_eq!(shares.loaded_as(&file), Some(Kind::Data));
    shares.hold(&file, B, Kind::Image);
    assert_eq!(shares.loaded_as(&file), Some(Kind::Image));
    shares.let_go_all(72);
    assert_eq!(shares.loaded_as(&file), Some(Kind::Data));
    shares.let_go(A);
    assert_eq!(shares.loaded_as(&file), None);
    // No file, no hold.
    shares.hold(&folder.path("none.dll"), A, Kind::Image);
    shares.hold(&folder.0.to_string_lossy(), B, Kind::Image);
    assert!(shares.loaded.is_empty());
}

#[test]
fn a_process_that_ends_lets_go_of_all_it_loaded() {
    let folder = Folder::new("end");
    let (program, dll) = (folder.file("a.exe"), folder.file("a.dll"));
    let mut shares = Shares::new();
    shares.hold(&program, (71, PROGRAM), Kind::Image);
    shares.hold(&dll, A, Kind::Image);
    shares.hold(&dll, B, Kind::Image);
    shares.release(71, None);
    assert_eq!(shares.may_delete_file(&program), Ok(()));
    assert_eq!(shares.may_delete_file(&dll), Err(ERROR_ACCESS_DENIED), "the other process has it");
    shares.release(72, None);
    assert_eq!(shares.may_delete_file(&dll), Ok(()));
}

#[test]
fn a_file_is_followed_when_it_or_a_folder_above_it_is_renamed() {
    let folder = Folder::new("moved");
    let file = folder.file("app/bin/a.dll");
    let mut shares = Shares::new();
    shares.hold(&file, A, Kind::Image);
    let above = File::of(&folder.path("app"));
    ::std::fs::rename(folder.path("app"), folder.path("app2")).unwrap();
    shares.rename(&above, &folder.path("app2"));
    let moved = folder.path("app2/bin/a.dll");
    assert_eq!(shares.loaded_as(&moved), Some(Kind::Image));
    let name = File::of(&moved);
    ::std::fs::rename(&moved, folder.path("app2/bin/old.dll")).unwrap();
    shares.rename(&name, &folder.path("app2/bin/old.dll"));
    assert_eq!(shares.loaded_as(&folder.path("app2/bin/old.dll")), Some(Kind::Image));
    // A new file by the old name is nobody's.
    let new = folder.file("app2/bin/a.dll");
    assert_eq!(shares.loaded_as(&new), None);
    // A folder whose name only starts alike did not move.
    let near = File::of(&folder.path("app2/bi"));
    shares.rename(&near, &folder.path("elsewhere"));
    assert_eq!(shares.loaded_as(&folder.path("app2/bin/old.dll")), Some(Kind::Image));
}

#[test]
fn a_file_kept_by_its_path_alone_is_followed_too() {
    // FAT has no file numbers: the key is the name. (As `key` makes one:
    // the entry is put in by hand.)
    let folder = Folder::new("fat");
    let file = folder.file("a.dll");
    let name = path_key(&file);
    let mut shares = Shares::new();
    shares.loaded.push(Held { loader: A, kind: Kind::Image, key: name.clone(), at: Some((name.clone(), file.clone())) });
    shares.loaded_name_gone(&File { key: name.clone(), name });
    assert!(shares.loaded.is_empty(), "the next file of that name is another");
}

#[test]
fn a_file_otw_itself_put_in_the_place_of_a_loaded_one_is_not_refused() {
    let folder = Folder::new("behind");
    let file = folder.file("a.dll");
    let mut shares = Shares::new();
    shares.hold(&file, A, Kind::Image);
    // Behind the table's back, as the Windows Installer engine writes.
    ::std::fs::rename(folder.file("new.dll"), &file).unwrap();
    assert_eq!(shares.may_write(&file, true, true), Ok(()));
    assert_eq!(shares.may_delete_file(&file), Ok(()));
}

#[test]
fn only_what_may_change_the_data_in_place_is_a_writer() {
    for (access, writes) in [
        (0x4000_0000, true),
        (0x1000_0000, true),
        (0x0200_0000, true),
        (2, true),
        (4, false),
        (0x8000_0000, false),
        (0x100, false),
        (0x1_0000, false),
        (0, false),
    ] {
        assert_eq!(writes_data(access), writes, "{access:#x}");
    }
}
