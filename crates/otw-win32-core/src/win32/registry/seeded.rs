//! Keys every Windows has that programs open and give up on, or log an
//! error about, when they are missing (#2132), as the runners of
//! windows-oracle `vsc2132.c` had them (run 51767167001,
//! testdata/vsc2132-windows.txt):
//!
//! - Chromium's DNS configuration watches `Tcpip\Parameters` ("DNS
//!   registry watch failed to start" without it), `Tcpip6\Parameters` and
//!   `Dnscache\Parameters` (the DNS client's policy key is not there on
//!   Windows either). `Tcpip\Parameters` holds the hosts file's folder
//!   (`DataBasePath`) and the TCP/IP defaults beside the names `netcfg`
//!   keeps there.
//! - VS Code's telemetry reads `SOFTWARE\Microsoft\SQMClient`'s
//!   `MachineId` (a braced GUID in upper case; the 32-bit view's key is
//!   there and empty), and its accessibility service the user's
//!   `Control Panel\Accessibility\Keyboard Preference` `On` ("0": access
//!   keys underlined only when Alt is pressed); `@vscode/windows-registry`
//!   throws "Unable to open registry key" for a key that is not there.
//!
//! What a drive has stays; the machine id is made once, at random.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const SERVICES: &str = "HKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Services";
pub(super) const SQM_CLIENT: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\SQMClient";
const SQM_CLIENT_32: &str = "HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Microsoft\\SQMClient";
const KEYBOARD_PREFERENCE: &str = "Control Panel\\Accessibility\\Keyboard Preference";

/// A GUID as the registry spells a machine's: braced, upper case.
pub(super) fn braced_guid(bytes: &[u8; 16]) -> String {
    let d1 = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let d2 = u16::from_le_bytes([bytes[4], bytes[5]]);
    let d3 = u16::from_le_bytes([bytes[6], bytes[7]]);
    let tail: String = bytes[10..].iter().map(|b| format!("{b:02X}")).collect();
    format!("{{{d1:08X}-{d2:04X}-{d3:04X}-{:02X}{:02X}-{tail}}}", bytes[8], bytes[9])
}

impl Registry {
    /// A value of the key at `path`, made with the key when either is not
    /// there.
    fn seed_missing(&mut self, path: &str, values: &[(&str, u32, Vec<u8>)]) {
        let path = split(path);
        self.root.create(&path);
        let key = self.root.find_mut(&path).expect("created");
        for (name, kind, data) in values {
            if key.value(name).is_none() {
                key.set_value(name, *kind, data.clone());
            }
        }
    }

    pub(super) fn seed_watched_keys(&mut self) {
        let dword = |v: u32| v.to_le_bytes().to_vec();
        self.seed_missing(
            &format!("{SERVICES}\\Tcpip\\Parameters"),
            &[
                ("DataBasePath", REG_EXPAND_SZ, sz(b"%SystemRoot%\\System32\\drivers\\etc")),
                ("Domain", REG_SZ, sz(b"")),
                ("ForwardBroadcasts", REG_DWORD, dword(0)),
                ("ICSDomain", REG_SZ, sz(b"mshome.net")),
                ("IPEnableRouter", REG_DWORD, dword(0)),
                ("NameServer", REG_SZ, sz(b"")),
                ("SyncDomainWithMembership", REG_DWORD, dword(1)),
            ],
        );
        self.seed_missing(&format!("{SERVICES}\\Tcpip6\\Parameters"), &[]);
        self.seed_missing(&format!("{SERVICES}\\Dnscache\\Parameters"), &[]);
        let machine = self.root.find(&split(SQM_CLIENT)).and_then(|k| k.value("MachineId")).is_some();
        if !machine {
            let mut bytes = [0u8; 16];
            bytes.copy_from_slice(&crate::win32::security::store::random(16));
            // (A random GUID: version 4, the RFC 4122 variant.)
            bytes[7] = bytes[7] & 0x0F | 0x40;
            bytes[8] = bytes[8] & 0x3F | 0x80;
            self.seed_missing(SQM_CLIENT, &[("MachineId", REG_SZ, sz(braced_guid(&bytes).as_bytes()))]);
        }
        self.seed_missing(SQM_CLIENT_32, &[]);
        // Each user's, and the defaults new users get.
        let users: Vec<String> = self.root.find(&split("HKEY_USERS")).map(|k| k.subkeys.iter().map(|u| u.name.clone()).collect()).unwrap_or_default();
        for user in users {
            self.seed_missing(&format!("HKEY_USERS\\{user}\\{KEYBOARD_PREFERENCE}"), &[("On", REG_SZ, sz(b"0"))]);
        }
    }
}
