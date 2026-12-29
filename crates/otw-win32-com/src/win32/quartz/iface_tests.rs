#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The SDK's IIDs and vtables (`scripts/windows-oracle/slots2756.py`).
const SLOTS: &str = include_str!("testdata/graph2756-slots.txt");

#[test]
fn every_face_has_the_methods_of_the_interfaces_it_answers_for() {
    let mut seen = Vec::new();
    for line in SLOTS.lines().filter(|line| !line.starts_with('#')) {
        let mut words = line.split(' ');
        let (name, iid) = (words.next().unwrap(), words.next().unwrap());
        let face = ALL.into_iter().find(|face| face.answers(&guid_bytes(iid))).unwrap_or_else(|| panic!("nothing answers {name}"));
        let theirs: Vec<&str> = ["QueryInterface", "AddRef", "Release"].into_iter().chain(words).collect();
        let ours: Vec<&str> = face.methods().map(|(method, _)| method).collect();
        assert_eq!(ours[..theirs.len()], theirs, "{name}");
        seen.push(iid);
    }
    // (IUnknown and IPersist are not in the kept output.)
    for iid in ALL.into_iter().flat_map(|face| face.iids().iter()) {
        assert!(seen.contains(iid) || iid.starts_with("0000"), "{iid} is not the SDK's");
    }
}

#[test]
fn an_entry_point_name_is_taken_apart_again() {
    for face in ALL {
        for (method, spec) in face.methods() {
            assert_eq!(parse(&entry_name(face, method)), Some((face, method, spec)));
        }
    }
    assert_eq!(parse("QZ_FilterGraph_Nothing"), None);
    assert_eq!(parse("CreateFileW"), None);
}
