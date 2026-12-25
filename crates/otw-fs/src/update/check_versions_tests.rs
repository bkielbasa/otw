//! The versions of the report in #2178, as the look compares them: an
//! OTW whose kernel and App Center are a development repository's build
//! is offered nothing, by that repository or by the releases; only a part
//! not replaced is offered, from where it is newest.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::manifest::{self, tests::manifest_text, Manifest};
use super::super::version::{is_offered, Version};
use super::*;

const KERNEL_915: &str = "0.5.0+dev.915.g1228ef80";
const APP_CENTER_915: &str = "0.1.0+dev.915.g1228ef80";

fn manifest_of(release: &str, kernel: &str, app_center: &str) -> Manifest {
    let text = manifest_text(release, &[("kernel", kernel, &[("otw-kernel.efi", b"k")]), ("app-center", app_center, &[("app-center.exe", b"a")])]);
    manifest::parse(text.as_bytes()).unwrap()
}

fn ids(offers: &[Offer]) -> Vec<(&str, &str, usize)> {
    offers.iter().map(|o| (o.part.id.as_str(), o.part.version.as_str(), o.source)).collect()
}

#[test]
fn the_development_build_installed_is_offered_nothing_by_either_repository() {
    // The releases (GitHub's v0.5.0) and the development repository.
    let releases = manifest_of("v0.5.0", "0.5.0", "0.1.0");
    let dev = manifest_of("v0.5.0-dev.915.g1228ef80", KERNEL_915, APP_CENTER_915);
    let installed = Installed { kernel: KERNEL_915.into(), app_center_installed: true, app_center: Some(APP_CENTER_915.into()) };
    for explicit in [false, true] {
        assert!(newest(&[&releases, &dev], &installed, &[], explicit).is_empty());
        assert!(newest(&[&dev, &releases], &installed, &[], explicit).is_empty());
    }
    // The App Center not replaced: it alone, from the development
    // repository; the kernel is not.
    let old_app_center = Installed { app_center: Some("0.1.0".into()), ..installed.clone() };
    assert_eq!(ids(&newest(&[&releases, &dev], &old_app_center, &[], false)), [("app-center", APP_CENTER_915, 1)]);
    // The kernel not replaced (the old one still boots): it alone.
    let old_kernel = Installed { kernel: "0.5.0+dev.900.g0aa1bb2".into(), ..installed };
    assert_eq!(ids(&newest(&[&releases, &dev], &old_kernel, &[], false)), [("kernel", KERNEL_915, 1)]);
    // Refused (it did not start, or no start tried it): not offered.
    assert!(newest(&[&releases, &dev], &old_kernel, &[KERNEL_915.into()], true).is_empty());
}

#[test]
fn hash_lengths_and_a_leading_v_do_not_make_a_build_newer() {
    // Another `git describe` may write the commit with more or fewer
    // digits; only the count orders builds.
    for other in ["0.5.0+dev.915.g1228ef8", "0.5.0+dev.915.g1228ef80aa", "v0.5.0+dev.915.g1228ef80"] {
        assert!(!is_offered(other, KERNEL_915, true), "{other}");
        assert!(!is_offered(KERNEL_915, other, true), "{other}");
    }
    // The release's name (a '-' where a version has '+') is a SemVer
    // pre-release, older than the build: were it ever taken for the
    // version, it would offer nothing rather than everything.
    let name = Version::parse("v0.5.0-dev.915.g1228ef80").unwrap();
    assert!(name < Version::parse(KERNEL_915).unwrap());
    assert!(!is_offered("v0.5.0-dev.915.g1228ef80", KERNEL_915, true));
}
