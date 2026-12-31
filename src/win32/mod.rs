//! The Win32 environment subsystem: the API DLLs programs call.
//!
//! The core (NTDLL, KERNEL32, USER32, GDI32, the CRTs, COM's plumbing, the
//! dispatch) is the crate `otw-win32-core` (#405), re-exported here as it
//! is. The DLL families outside it are crates of their own
//! (`otw-win32-gfx3d`, `otw-win32-net`, ...), re-exported here where they
//! were, so `otw_vm::win32::d3d11::...` and the like keep their paths.
//! They register with the core (`crate::leaves`).

pub use otw_win32_core::win32::*;

// The DLL families, where they were.
pub use otw_win32_audio::win32::audio;
pub use otw_win32_com::win32::{bindctx, catmgr, dinput8, msxml, oleaut, picture, propsys, storage, streams, taskschd, toast, winrt, xml, xmllite};
pub use otw_win32_comctl::win32::{comctl32, commctrl, rebar, tabs, treeview};
pub use otw_win32_console::win32::{cmd, console};

pub use otw_win32_controls::win32::{controls, menu, uxtheme};
pub use otw_win32_crt::win32::{crt_heap64, cxx, msvcrt, msvcrt64, ucrt};
pub use otw_win32_crypto::win32::{cryptapi, cryptkey, trust};
pub use otw_win32_d3dcompiler::win32::d3dcompiler;
pub use otw_win32_dialogs::win32::{apps, comdlg32, filedlg, filedlg_kept, filedlg_place, finddlg, fontdlg, fontdlg_build, fontdlg_lists, pagesetup, printdlg, printdlg_ui};
pub use otw_win32_dwrite::win32::{colr, dwrite, icu, usp10};
pub use otw_win32_gdiplus::win32::{gdiplus, wic};
pub use otw_win32_gfx3d::win32::{d3d11, opengl};
pub use otw_win32_msi::win32::{advpack, cab, fdi, inf, msi};
pub use otw_win32_net::win32::{firewall, inet, winsock, ws2};
pub use otw_win32_shell::win32::{appassoc, commdlg, filedialog, shelllink, webbrowser};

/// NT 6's functions: the core's, the network's and the trust's.
pub mod nt6 {
    pub use otw_win32_core::win32::nt6::*;
    pub use otw_win32_crypto::win32::nt6::{crypt, wintrust};
    pub use otw_win32_net::win32::nt6::{inet, iphlp, net, urlmon, winhttp, winhttp_requests};
}
