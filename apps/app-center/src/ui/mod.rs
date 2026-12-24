//! The state, layout and text of the graphical App Center
//! (`app-center-gui`), kept free of Win32 so that it can be unit-tested on
//! any system. The binary in `src/bin/app-center-gui` only paints what
//! these modules describe and feeds them input.

pub mod app;
pub mod format;
pub mod geom;
pub mod installed;
pub mod kept;
pub mod layout;
pub mod repos;
pub mod scale;
pub mod scroll;
pub mod shape;
pub mod text_input;
pub mod theme;
pub mod updates;
