//! The classes that describe the package a program runs from:
//! `Windows.Storage.ApplicationData`, `Windows.ApplicationModel.Package`
//! and `Windows.ApplicationModel.AppInfo`. OTW runs no packaged apps, and
//! desktop programs ask these to learn that they are not one:
//! Microsoft.Data.Sqlite asks `ApplicationData.Current` for its folders and
//! goes on without them when the answer is "no package"; with the class
//! unregistered it got an error it does not expect (ShareX 22.5, #2738).
//!
//! As measured (`scripts/windows-oracle/appdata2738.cpp`, Server 2025 and
//! 2022, x86 and x64 alike; `testdata/appdata2738-windows.txt`): the
//! factory is there and is one object, whichever interface is asked for;
//! `ActivateInstance` is E_NOTIMPL; `get_Current` fails with
//! APPMODEL_ERROR_NO_PACKAGE, AppInfo's with APPMODEL_ERROR_NO_APPLICATION
//! (it leaves its out as it was, the others write NULL); an activation
//! factory's GetRuntimeClassName is E_ILLEGAL_METHOD_CALL.
//!
//! The factories' other interfaces (IApplicationDataStatics2, what else a
//! Package's has) are not served.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{guid_bytes, iid, interface, put_ptr, Kind, State, IAGILEOBJECT, IINSPECTABLE, IUNKNOWN};
use crate::win32::{ApiContext, GuestMemory};

pub const APPLICATION_DATA_IID: &str = "5612147b-e843-45e3-94d8-06169e3c8e17";
pub const PACKAGE_IID: &str = "4e534bdf-2960-4878-97a4-9624deb72f2d";
pub const APP_INFO_IID: &str = "cf1f782a-e48b-4f0c-9b0b-79c3f8957dd7";

/// The classes' statics: the one method served, after IInspectable's.
pub const STATICS: &[&str] = &["get_Current"];

/// Each class with its activation factory and statics.
const CLASSES: [(&str, Kind, Kind); 3] = [
    ("Windows.Storage.ApplicationData", Kind::AppDataFactory, Kind::AppDataStatics),
    ("Windows.ApplicationModel.Package", Kind::PackageFactory, Kind::PackageStatics),
    ("Windows.ApplicationModel.AppInfo", Kind::AppInfoFactory, Kind::AppInfoStatics),
];

const E_NOTIMPL: u64 = 0x8000_4001;
const E_POINTER: u64 = 0x8000_4003;
const E_ILLEGAL_METHOD_CALL: u64 = 0x8000_000E;
const E_INVALIDARG: u64 = 0x8007_0057;
/// HRESULT_FROM_WIN32 of APPMODEL_ERROR_NO_PACKAGE and
/// APPMODEL_ERROR_NO_APPLICATION.
const NO_PACKAGE: u64 = 0x8007_3D54;
const NO_APPLICATION: u64 = 0x8007_3D57;

pub fn is_class(class: &str) -> bool {
    CLASSES.iter().any(|(name, ..)| *name == class)
}

/// The interface an IID names of the factory `kind` is an interface of
/// (None: not one of these classes', or not one of its interfaces).
pub fn query(kind: Kind, wanted: &[u8]) -> Option<Kind> {
    let &(_, factory, statics) = CLASSES.iter().find(|(_, factory, statics)| kind == *factory || kind == *statics)?;
    if [IUNKNOWN, IINSPECTABLE, IAGILEOBJECT, iid(factory)].iter().any(|g| wanted == guid_bytes(g)) {
        return Some(factory);
    }
    (wanted == guid_bytes(iid(statics))).then_some(statics)
}

/// The interface pointer `wanted` names of `class`'s one factory (None:
/// it has no such interface).
pub fn factory(ctx: &ApiContext, memory: &mut dyn GuestMemory, class: &str, wanted: &[u8]) -> Option<u32> {
    let &(_, factory, _) = CLASSES.iter().find(|(name, ..)| *name == class)?;
    let kind = query(factory, wanted)?;
    let existing = ctx.shared.borrow().ext.get::<State>().factories.get(&factory).copied();
    let object = existing.unwrap_or_else(|| {
        let made = interface(ctx, memory, 0, factory);
        ctx.shared.borrow_mut().ext.get_mut::<State>().factories.insert(factory, made);
        made
    });
    Some(interface(ctx, memory, object, kind))
}

/// A method of the classes' factories (None: IUnknown's and IInspectable's
/// shared answers, or not one of these objects). `out` is the method's
/// only argument after `this`.
pub fn call(memory: &mut dyn GuestMemory, kind: Kind, method: &str, out: u64) -> Option<u64> {
    if !CLASSES.iter().any(|(_, factory, statics)| kind == *factory || kind == *statics) {
        return None;
    }
    match method {
        "GetRuntimeClassName" => {
            put_ptr(memory, out, 0);
            Some(E_ILLEGAL_METHOD_CALL)
        }
        "ActivateInstance" => {
            put_ptr(memory, out, 0);
            Some(E_NOTIMPL)
        }
        "get_Current" if kind == Kind::AppInfoStatics => Some(if out == 0 { E_POINTER } else { NO_APPLICATION }),
        "get_Current" if out == 0 => Some(E_INVALIDARG),
        "get_Current" => {
            put_ptr(memory, out, 0);
            Some(NO_PACKAGE)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
