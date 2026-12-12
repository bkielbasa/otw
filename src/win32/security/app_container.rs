//! The AppContainers registered on the machine (KERNELBASE's
//! AppContainerRegisterSid, USERENV's CreateAppContainerProfile): each
//! package's SID and its moniker (the name it was made from), which
//! AppContainerLookupMoniker gives back. Every process sees them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, OnceLock},
};

use super::sid::Sid;

fn registered() -> MutexGuard<'static, HashMap<Sid, String>> {
    static REGISTERED: OnceLock<Mutex<HashMap<Sid, String>>> = OnceLock::new();
    REGISTERED.get_or_init(Default::default).lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Register `package` under `moniker`: whether it was not registered yet.
pub fn register(package: &Sid, moniker: &str) -> bool {
    registered().insert(package.clone(), moniker.to_string()).is_none()
}

pub fn unregister(package: &Sid) {
    registered().remove(package);
}

/// The moniker `package` was registered under.
pub fn moniker(package: &Sid) -> Option<String> {
    registered().get(package).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_registered_package_has_its_moniker() {
        let package = super::super::sid::app_container("otw.test.registered");
        assert!(register(&package, "otw.test.registered"));
        assert!(!register(&package, "otw.test.registered"), "already");
        assert_eq!(moniker(&package).as_deref(), Some("otw.test.registered"));
        unregister(&package);
        assert_eq!(moniker(&package), None);
    }
}
