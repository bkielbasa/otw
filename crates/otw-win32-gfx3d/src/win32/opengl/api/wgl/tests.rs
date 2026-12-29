//! The profiles wglCreateContextAttribsARB gives (#2010, #2890).

use super::context_profile;

const MAJOR: u32 = 0x2091;
const MINOR: u32 = 0x2092;
const PROFILE: u32 = 0x9126;
const FLAGS: u32 = 0x2094;
const CORE: u32 = 1;
const COMPATIBILITY: u32 = 2;

#[test]
fn a_core_profile_asked_for_without_a_version_gets_a_compatibility_context() {
    // wgpu 30's OpenGL backend: a core profile mask and flags, no version
    // (FigCraft, PhotoCraft).
    assert_eq!(context_profile(&[(PROFILE, CORE), (FLAGS, 0)]), Some(false));
    assert_eq!(context_profile(&[]), Some(false));
}

#[test]
fn a_core_profile_is_one_asked_for_by_number_from_3_2() {
    assert_eq!(context_profile(&[(MAJOR, 3), (MINOR, 3), (PROFILE, CORE)]), Some(true));
    assert_eq!(context_profile(&[(MAJOR, 3), (MINOR, 2), (PROFILE, COMPATIBILITY)]), Some(false));
    // The profile mask counts only from 3.2.
    assert_eq!(context_profile(&[(MAJOR, 3), (MINOR, 1), (PROFILE, CORE)]), Some(false));
    assert_eq!(context_profile(&[(MAJOR, 2), (MINOR, 1)]), Some(false));
    assert_eq!(context_profile(&[(MAJOR, 1), (MINOR, 0), (PROFILE, CORE)]), Some(false));
}

#[test]
fn a_version_above_3_3_is_refused() {
    // wgpu 31 asks for 4.6 down to 3.3 and takes the first one given.
    for minor in 0..=6 {
        assert_eq!(context_profile(&[(MAJOR, 4), (MINOR, minor), (PROFILE, CORE)]), None);
    }
    assert_eq!(context_profile(&[(MAJOR, 3), (MINOR, 4)]), None);
}
