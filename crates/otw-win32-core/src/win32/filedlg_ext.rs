//! What the item Save As dialog (IFileSaveDialog) makes of the extension
//! in File name (#2953), as measured on Windows Server 2025 and 2022
//! (`scripts/windows-oracle/lo2953.c`, group names, kept in
//! `testdata/lo2953-windows.txt`). With a default extension set:
//!
//! * a name whose extension is no known one gets the chosen type's after
//!   it (`n.loqq` is `n.loqq.lodt`): a letter named after its date
//!   ("letter 30.12.2026") is still a file its program opens. A known one,
//!   of another type too (`n.lodx`, `n.txt`), stays as typed;
//! * another type chosen gives the name the new type's extension
//!   (`n.lodt` is `n.lodx`), before OnTypeChange: without it a document
//!   saved as the new type kept the old one's name. A program that sets
//!   the default extension while the dialog is up (from OnTypeChange)
//!   takes this over: a name with an extension stays from then on, one
//!   without gets the default extension set last.
//!
//! The GetSaveFileName dialogs were not measured and keep the name.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The extension a type's patterns begin with (`*.odt;*.ott` is `odt`);
/// None for one with a wildcard.
pub(super) fn of_patterns(patterns: &str) -> Option<&str> {
    let first = patterns.split(';').next().unwrap_or("").trim();
    first.find('.').map(|dot| &first[dot + 1..]).filter(|ext| !ext.is_empty() && !ext.contains(['*', '?']))
}

/// Whether the dialog is an item Save As (the shell's IFileSaveDialog).
pub(super) fn item_save(state: &State) -> bool {
    state.save && state.listener.is_some()
}

/// Whether a type's patterns name extension `ext`.
fn names(patterns: &str, ext: &str) -> bool {
    patterns.split(';').any(|pattern| pattern.trim().strip_prefix("*.").is_some_and(|p| p.eq_ignore_ascii_case(ext)))
}

/// Whether `ext` is an extension anyone knows: one of the dialog's types,
/// or one with a key among the user's or the machine's classes.
fn known(ctx: &ApiContext, state: &State, ext: &str) -> bool {
    if state.filter.iter().any(|(_, patterns)| names(patterns, ext)) {
        return true;
    }
    let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
    crate::win32::assoc::extension_rule(ext, &hkcu).is_some()
}

/// Whether the name in `path` is to get the type's extension: it has none,
/// or (in the item Save As dialog) one nobody knows.
pub(super) fn lacks(ctx: &ApiContext, state: &State, path: &str) -> bool {
    match extension_of(path) {
        None => true,
        Some(ext) => item_save(state) && !known(ctx, state, ext),
    }
}

/// `name` with the extension of the type now chosen, `patterns`, where it
/// had one of the type chosen before, `before`; None: it stays.
fn renamed(name: &str, before: &str, patterns: &str) -> Option<String> {
    let old = extension_of(name).filter(|ext| names(before, ext))?;
    let new = of_patterns(patterns).filter(|ext| !ext.eq_ignore_ascii_case(old))?;
    Some(format!("{}{new}", &name[..name.len() - old.len()]))
}

/// Another type was chosen in `dialog`, `before` the patterns of the last
/// one: the item Save As dialog's name follows it.
pub(super) fn type_chosen(ctx: &ApiContext, dialog: u32, before: &str) {
    let Some(state) = state(ctx, dialog) else {
        return;
    };
    let Some(default) = state.default_ext.as_ref().filter(|ext| item_save(&state) && !ext.is_empty()) else {
        return;
    };
    let name = file_name(ctx, dialog);
    let name = if !state.own_extension {
        renamed(&name, before, &type_patterns(&state))
    } else if !name.is_empty() && extension_of(&name).is_none() {
        Some(format!("{name}.{default}"))
    } else {
        None
    };
    if let Some(name) = name {
        set_file_name(ctx, dialog, &name);
    }
}

/// IFileDialog::SetDefaultExtension while the dialog is up: names typed
/// without one get it from now on, and the name no longer follows the type
/// by itself.
pub fn set_default(ctx: &ApiContext, dialog: u32, ext: &str) {
    with_state(ctx, dialog, |s| {
        s.default_ext = Some(ext.trim_start_matches('.').to_string());
        s.own_extension = true;
    });
}
