//! What a manifest and a configuration file say (#2653). How they are used
//! is replayed in `win32::sxs`'s tests.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

fn identity(name: &str, version: &str) -> Identity {
    Identity { name: name.into(), kind: Some("win32".into()), version: Some(version.into()), ..Identity::default() }
}

#[test]
fn a_manifest_says_who_it_is_what_it_needs_and_its_files() {
    let text = "\u{feff}<?xml version=\"1.0\"?>\r\n<!DOCTYPE x>\r\n<a:assembly xmlns:a=\"urn:schemas-microsoft-com:asm.v1\" manifestVersion=\"1.0\">
        <a:assemblyIdentity name = \"made up\" type='win32' version=\"1.0.0.0\" />
        <!-- <a:file name=\"no.dll\"/> -->
        <a:file name=\"a&amp;b.dll\" hash=\"1>2\"></a:file>
        <a:file name='sub\\c.dll'/>
        <a:dependency><a:dependentAssembly><a:assemblyIdentity type='win32' name='one' version='2.0.0.0'/></a:dependentAssembly></a:dependency>
        <a:dependency optional='yes'><a:dependentAssembly><a:assemblyIdentity type='win32' name='two' version='3.0.0.0'
            processorArchitecture='*' publicKeyToken='0123' language='*'/></a:dependentAssembly></a:dependency>
        <trustInfo><security><![CDATA[ </assembly> ]]></security></trustInfo>
    </a:assembly>";
    let manifest = manifest(text).unwrap();
    assert_eq!(manifest.identity, Some(identity("made up", "1.0.0.0")));
    assert_eq!(manifest.files, ["a&b.dll", "sub\\c.dll"]);
    let two = Identity { architecture: Some("*".into()), token: Some("0123".into()), language: Some("*".into()), ..identity("two", "3.0.0.0") };
    let needs = [Dependency { identity: identity("one", "2.0.0.0"), optional: false }, Dependency { identity: two, optional: true }];
    assert_eq!(manifest.dependencies, needs);
}

#[test]
fn a_text_that_is_no_whole_manifest_is_none() {
    for text in ["", "no manifest", "<assembly", "<assembly>", "<assembly><file name='a.dll'></assembly>", "<assembly><!-- </assembly>", "<other/>", "<assembly><file name='a.dll/></assembly>"] {
        assert_eq!(manifest(text), None, "{text:?}");
    }
    assert_eq!(manifest("<assembly/>"), Some(Manifest::default()));
}

#[test]
fn the_folders_of_all_probing_elements_are_as_written() {
    let text = "<configuration><runtime><assemblyBinding><probing privatePath='no'/></assemblyBinding></runtime>
        <windows><assemblyBinding><probing privatePath='bin; two\\three'/><probing privatePath='four'/></assemblyBinding></windows></configuration>";
    assert_eq!(probing(text).unwrap(), ["bin", " two\\three", "four"]);
    assert_eq!(probing("<configuration/>"), Some(Vec::new()));
    assert_eq!(probing("<configuration><windows>"), None);
    assert_eq!(probing("<configuration><windows></configuration></windows>"), None);
}
