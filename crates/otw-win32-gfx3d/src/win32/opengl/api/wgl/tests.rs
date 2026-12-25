//! The context versions wglCreateContextAttribsARB gives (#2010).

use super::context_version;

const MAJOR: u32 = 0x2091;
const MINOR: u32 = 0x2092;
const PROFILE: u32 = 0x9126;
const FLAGS: u32 = 0x2094;
const CORE: u32 = 1;
const COMPATIBILITY: u32 = 2;

#[test]
fn a_core_profile_asked_for_without_a_version_gets_the_newest_compatibility_context() {
    // wgpu 30's OpenGL backend: a core profile mask and flags, no version
    // (FigCraft, PhotoCraft); it needs 3.3 or later.
    assert_eq!(context_version(&[(PROFILE, CORE), (FLAGS, 0)]), Some(((3, 3), false)));
    assert_eq!(context_version(&[]), Some(((3, 3), false)));
}

#[test]
fn a_version_asked_for_by_number_is_given_as_before() {
    assert_eq!(context_version(&[(MAJOR, 3), (MINOR, 3), (PROFILE, CORE)]), Some(((3, 3), true)));
    assert_eq!(context_version(&[(MAJOR, 3), (MINOR, 2), (PROFILE, COMPATIBILITY)]), Some(((3, 3), false)));
    // The profile mask counts only from 3.2.
    assert_eq!(context_version(&[(MAJOR, 3), (MINOR, 1), (PROFILE, CORE)]), Some(((3, 3), false)));
    assert_eq!(context_version(&[(MAJOR, 2), (MINOR, 1)]), Some(((2, 1), false)));
    assert_eq!(context_version(&[(MAJOR, 1), (MINOR, 0), (PROFILE, CORE)]), Some(((2, 1), false)));
}

#[test]
fn a_version_above_3_3_is_refused() {
    // wgpu 31 asks for 4.6 down to 3.3 and takes the first one given.
    for minor in 0..=6 {
        assert_eq!(context_version(&[(MAJOR, 4), (MINOR, minor), (PROFILE, CORE)]), None);
    }
    assert_eq!(context_version(&[(MAJOR, 3), (MINOR, 4)]), None);
}
