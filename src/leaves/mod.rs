//! The DLL families outside the Win32 core, registered with it (#399,
//! #401): the one place that lists them. The core asks them through
//! `win32::dlls::registry` and never names them; what builds the system
//! (a program's `Vm`, which the runner, the desktop session and the
//! bare-metal kernel all make) registers them before the first program's
//! image is made.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32;

/// Register the leaves with the core (again: nothing).
pub fn register() {
    win32::ucrt::register_hooks();
    win32::console::register_hooks();
    win32::menu::register_hooks();
    win32::dlls::register(&[
        &win32::ucrt::DLL,
        &win32::console::DLL,
        &win32::dwrite::DLL,
        &win32::usp10::DLL,
        &win32::icu::DLL,
        &win32::gdiplus::DLL,
        &win32::wic::DLL,
        &win32::audio::DLL,
        &win32::opengl::api::DLL,
        &win32::d3d11::api::DLL,
        &win32::msi::DLL,
        &win32::winsock::DLL,
        &win32::cryptapi::DLL,
        &win32::comctl32::DLL,
        &win32::shelllink::DLL,
        &win32::storage::DLL,
        &win32::oleaut::DLL,
        &win32::propsys::DLL,
        &win32::xmllite::DLL,
        &win32::dinput8::DLL,
        // Direct2D's factory and WIC bitmap targets, for cairo's glyphs (#2003).
        &win32::dwrite::d2d::DLL,
        // Common dialogs and built-in programs (#2821).
        &win32::apps::DLL,
        // USER32's built-in controls, dialogs, message boxes, menus, and UxTheme (#2821).
        &win32::controls::DLL,
    ]);
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod msys2_autoload_tests;

#[cfg(test)]
mod arg_counts_tests;

#[cfg(test)]
mod system_exports_tests;

#[cfg(test)]
mod oleaut_ordinals_tests;

#[cfg(test)]
mod named_ordinals_tests;

#[cfg(test)]
mod also_exported_tests;

#[cfg(test)]
mod classobj_tests;

#[cfg(test)]
mod route_tests;
