//! Which class a name means to a module (#2716): a class belongs to the
//! module that registered it, as Windows has it (`class2716.c`). Two
//! modules of a program can each have one of the same name: PeaZip and its
//! drag and drop DLL are both Lazarus programs and both register "Window".

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::{ClassScope, GuestWindow};

const ERROR_CLASS_ALREADY_EXISTS: u32 = 1410;
const ERROR_CLASS_DOES_NOT_EXIST: u32 = 1411;
const ERROR_CLASS_HAS_WINDOWS: u32 = 1412;
const CS_GLOBALCLASS: u32 = 0x4000;

fn shared_by_all(gui: &GuiState, name: &str) -> Option<usize> {
    let of = |scope: ClassScope| gui.classes.iter().position(|c| c.scope == scope && c.name.eq_ignore_ascii_case(name));
    of(ClassScope::Global).or_else(|| of(ClassScope::System))
}

/// The class CreateWindowEx makes a window of for an hInstance: the
/// module's own, else a global one, else the system's. NULL finds the
/// class of any module, the newest first.
pub(super) fn class_for_window<'a>(gui: &'a GuiState, name: &str, module: u32) -> Option<&'a GuestClass> {
    gui.classes
        .iter()
        .rev()
        .find(|c| c.scope == ClassScope::Local && (module == 0 || c.instance == module) && c.name.eq_ignore_ascii_case(name))
        .or_else(|| shared_by_all(gui, name).map(|at| &gui.classes[at]))
}

/// The class GetClassInfo tells of: as [`class_for_window`]'s, but NULL
/// has no classes of its own.
pub(super) fn class_for_info<'a>(gui: &'a GuiState, name: &str, module: u32) -> Option<&'a GuestClass> {
    if module == 0 {
        return shared_by_all(gui, name).map(|at| &gui.classes[at]);
    }
    class_for_window(gui, name, module)
}

/// Where in the process's list the class of a window is: the one it was
/// made of (`GuestWindow::class_id`), or for a window that names none the
/// system's or any other of the name.
fn index_of_window(gui: &GuiState, window: &GuestWindow) -> Option<usize> {
    if window.class_id != 0 {
        if let Some(at) = gui.classes.iter().position(|c| c.id == window.class_id) {
            return Some(at);
        }
    }
    shared_by_all(gui, &window.class).or_else(|| gui.classes.iter().position(|c| c.name.eq_ignore_ascii_case(&window.class)))
}

/// The class of a window.
pub fn class_of_window<'a>(gui: &'a GuiState, window: &GuestWindow) -> Option<&'a GuestClass> {
    index_of_window(gui, window).map(|at| &gui.classes[at])
}

/// The class of window `hwnd`, to change.
pub fn class_of_window_mut(gui: &mut GuiState, hwnd: u32) -> Option<&mut GuestClass> {
    let at = index_of_window(gui, gui.window(hwnd)?)?;
    Some(&mut gui.classes[at])
}

/// RegisterClass: the class kept for its module (NULL: the program's,
/// `program`) and its atom, or the error. A module has one class of a
/// name, the process one global class of it; a module's own may have the
/// name of a global one or of the system's, which then stay as they are.
/// One name is one atom, whoever has it.
pub(super) fn register(gui: &mut GuiState, program: u32, mut class: GuestClass) -> Result<u32, u32> {
    class.scope = if class.style & CS_GLOBALCLASS != 0 { ClassScope::Global } else { ClassScope::Local };
    if class.instance == 0 {
        class.instance = program;
    }
    let taken = gui.classes.iter().any(|c| {
        c.name.eq_ignore_ascii_case(&class.name)
            && match class.scope {
                ClassScope::Local => c.scope == ClassScope::Local && c.instance == class.instance,
                _ => c.scope != ClassScope::Local,
            }
    });
    if taken {
        return Err(ERROR_CLASS_ALREADY_EXISTS);
    }
    class.atom = match gui.classes.iter().find(|c| c.name.eq_ignore_ascii_case(&class.name)) {
        Some(same) => same.atom,
        None => {
            let mut atom = 0xC100 + gui.classes.len() as u32 + gui.atoms.len() as u32;
            while gui.classes.iter().any(|c| c.atom == atom) {
                atom += 1;
            }
            atom
        }
    };
    gui.last_class_id += 1;
    class.id = gui.last_class_id;
    let atom = class.atom;
    gui.classes.push(class);
    Ok(atom)
}

/// UnregisterClass: the module's class gone (NULL: the program's), its
/// menu's name for the caller to free, or the error: it has windows, it is another module's global one or the
/// system's, or there is none.
pub(super) fn unregister(gui: &mut GuiState, program: u32, name: &str, module: u32) -> Result<classmenu::MenuName, u32> {
    let module = if module == 0 { program } else { module };
    let own = |scope: ClassScope| gui.classes.iter().position(|c| c.scope == scope && c.instance == module && c.name.eq_ignore_ascii_case(name));
    let Some(at) = own(ClassScope::Local).or_else(|| own(ClassScope::Global)) else {
        return Err(if shared_by_all(gui, name).is_some() { ERROR_CLASS_HAS_WINDOWS } else { ERROR_CLASS_DOES_NOT_EXIST });
    };
    let id = gui.classes[at].id;
    if gui.windows.iter().any(|w| w.class_id == id) {
        return Err(ERROR_CLASS_HAS_WINDOWS);
    }
    Ok(gui.classes.remove(at).menu)
}
