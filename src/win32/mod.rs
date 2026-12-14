//! The Win32 environment subsystem: the API DLLs programs call.
//!
//! The core (NTDLL, KERNEL32, USER32, GDI32, the CRTs, COM's plumbing, the
//! dispatch) is the crate `otw-win32-core` (#405), re-exported here as it
//! is; the DLL families outside it are the modules below, which keep their
//! `crate::win32::...` paths through that re-export (a module declared
//! here wins over the glob). They register with the core
//! (`crate::leaves`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub use otw_win32_core::win32::*;

// What the core's `win32` module imports for its children (`super::...`).
#[allow(unused_imports)]
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    rc::Rc,
};
#[allow(unused_imports)]
use crate::kernel::{
    image::Image,
    pe::{ImportName, PeImage},
    syscall::{ImportPolicy, SystemCalls},
};

/// NT 6's functions: the core's, and the network's and trust's here.
pub mod nt6;

pub mod audio;
pub mod appassoc;
pub mod advpack;
pub mod bindctx;
pub mod picture;
pub mod d3d11;
pub mod d3dcompiler;
pub mod colr;
pub mod dwrite;
pub mod opengl;
pub mod tabs;
pub mod rebar;
pub mod catmgr;
pub mod inet;
pub mod cab;
pub mod gdiplus;
pub mod cryptapi;
pub mod cryptkey;
pub mod fdi;
pub mod comctl32;
pub mod commctrl;
pub mod commdlg;
pub mod inf;
pub mod storage;
pub mod treeview;
pub mod webbrowser;
pub mod winsock;
pub mod ws2;
pub mod firewall;
pub mod lnk;
pub mod filedialog;
pub mod shelllink;
pub mod xml;
pub mod msxml;
pub mod msi;
pub mod winrt;
pub mod taskschd;
pub mod trust;
