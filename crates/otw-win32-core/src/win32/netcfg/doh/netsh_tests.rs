//! netsh's DNS-over-HTTPS commands against what Windows printed and
//! wrote (doh526.ps1's netsh round, Windows Server 2025 and 2022: see
//! `../testdata/doh526-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::{entry, global, Global, PARAMETERS, SERVERS};
use super::*;

fn netsh(line: &str) -> (String, u32) {
    let words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
    run(&words)
}

fn flags(server: &str) -> Option<u64> {
    crate::win32::registry::query(&format!("{SERVERS}\\{server}"), "Flags").map(|(kind, data)| {
        assert_eq!(kind, 11, "a REG_QWORD");
        u64::from_le_bytes(data.try_into().unwrap())
    })
}

fn template(server: &str) -> Option<String> {
    crate::win32::registry::query(&format!("{SERVERS}\\{server}"), "Template").map(|(_, data)| String::from_utf8(data).unwrap())
}

#[test]
fn show_encryption_lists_as_windows_does() {
    let _drive = crate::win32::netcfg::tests::Drive::new("netsh-show");
    let (text, code) = netsh("dns show encryption server=1.1.1.1");
    assert_eq!(code, 0);
    assert_eq!(
        text,
        "\r\nEncryption settings for 1.1.1.1 \r\n----------------------------------------------------------------------\r\nDNS-over-HTTPS template     : https://cloudflare-dns.com/dns-query\r\nAuto-upgrade                : no\r\nUDP-fallback                : no\r\n\r\n"
    );
    // Positional, and an IPv6 server.
    assert_eq!(netsh("dns show encryption 2606:4700:4700::1111").0.lines().nth(1), Some("Encryption settings for 2606:4700:4700::1111 "));
    // A server not listed: a blank line; not an address: error 87.
    assert_eq!(netsh("dns show encryption server=192.0.2.1"), ("\r\n".to_string(), 0));
    assert_eq!(netsh("dns show encryption server=notanaddress"), ("The parameter is incorrect.\r\n\r\n\r\n".to_string(), 1));
    // All of them, in Windows' order.
    let (all, code) = netsh("dns show encryption");
    assert_eq!(code, 0);
    let servers: Vec<&str> = all.lines().filter_map(|l| l.strip_prefix("Encryption settings for ")).map(str::trim_end).collect();
    assert_eq!(servers.len(), 12);
    assert_eq!(servers[..3], ["149.112.112.112", "9.9.9.9", "8.8.8.8"]);
    assert!(all.starts_with("\r\nEncryption settings for 149.112.112.112 \r\n") && all.ends_with("UDP-fallback                : no\r\n\r\n"));
}

#[test]
fn add_set_and_delete_write_what_netsh_writes() {
    let _drive = crate::win32::netcfg::tests::Drive::new("netsh-add");
    // Defaults: no and no (Flags 0).
    assert_eq!(netsh("dns add encryption server=192.0.2.53 dohtemplate=https://doh526.example/dns-query"), ("\r\n".to_string(), 0));
    assert_eq!((template("192.0.2.53").as_deref(), flags("192.0.2.53")), (Some("https://doh526.example/dns-query"), Some(0)));
    // Adding again replaces; set changes, unnamed switches back to no.
    assert_eq!(netsh("dns set encryption server=192.0.2.53 dohtemplate=https://doh526.example/other autoupgrade=no udpfallback=yes").1, 0);
    assert_eq!((template("192.0.2.53").as_deref(), flags("192.0.2.53")), (Some("https://doh526.example/other"), Some(4)));
    assert!(netsh("dns show encryption server=192.0.2.53").0.contains("UDP-fallback                : yes\r\n"));
    assert_eq!(netsh("dns add encryption 192.0.2.70 https://doh526.example/q yes no").1, 0);
    assert_eq!(flags("192.0.2.70"), Some(8));
    assert_eq!(netsh("dns add encryption server=192.0.2.70 dohtemplate=https://doh526.example/other").1, 0);
    assert_eq!((template("192.0.2.70").as_deref(), flags("192.0.2.70")), (Some("https://doh526.example/other"), Some(0)));
    assert_eq!(netsh("dns add encryption server=192.0.2.54 dohtemplate=https://doh526.example/dns-query{?dns} autoupgrade=YES udpfallback=Yes").1, 0);
    assert_eq!(flags("192.0.2.54"), Some(12));
    assert_eq!(netsh("dns set encryption server=192.0.2.99 dohtemplate=https://doh526.example/q").1, 0, "set adds a server not listed");
    assert_eq!(flags("192.0.2.99"), Some(0));
    // Kept as given: case, port, query, http.
    netsh("dns add encryption server=192.0.2.60 dohtemplate=https://DOH526.Example:8443/Dns-Query?x=1");
    assert_eq!(template("192.0.2.60").as_deref(), Some("https://DOH526.Example:8443/Dns-Query?x=1"));
    netsh("dns add encryption server=192.0.2.56 dohtemplate=http://doh526.example/dns-query");
    assert_eq!(template("192.0.2.56").as_deref(), Some("http://doh526.example/dns-query"));
    netsh("dns add encryption server=::ffff:192.0.2.75 dohtemplate=https://doh526.example/q");
    assert_eq!(template("::ffff:192.0.2.75").as_deref(), Some("https://doh526.example/q"));
    // Delete: values go, the key stays; again: nothing; DoT's: nothing.
    assert_eq!(netsh("dns delete encryption server=192.0.2.53"), ("\r\n".to_string(), 0));
    assert_eq!(template("192.0.2.53"), None);
    assert!(crate::win32::registry::key_exists(&format!("{SERVERS}\\192.0.2.53")));
    assert_eq!(netsh("dns delete encryption server=192.0.2.53"), ("\r\n".to_string(), 0));
    assert_eq!(netsh("dns delete encryption server=192.0.2.54 protocol=dot").1, 0);
    assert!(entry("192.0.2.54".parse().unwrap()).is_some());
    assert_eq!(netsh("dns delete encryption server=192.0.2.54 protocol=doh").1, 0);
    assert!(entry("192.0.2.54".parse().unwrap()).is_none());
    assert_eq!(netsh("dns delete encryption 9.9.9.9").1, 0, "a shipped one too");
    assert_eq!(netsh("dns show encryption server=9.9.9.9"), ("\r\n".to_string(), 0));
}

#[test]
fn mistakes_are_answered_as_windows_answers_them() {
    let _drive = crate::win32::netcfg::tests::Drive::new("netsh-errors");
    let syntax = "The syntax supplied for this command is not valid. Check help for the correct syntax.\r\n\r\nUsage: ";
    // Nothing written by any of these.
    for (line, starts, code) in [
        ("dns add encryption server=notanip dohtemplate=https://doh526.example/dns-query", "The parameter is incorrect.\r\n\r\n\r\n", 1),
        ("dns add encryption server=192.0.2.57 dohtemplate=notaurl", "\r\n", 1),
        ("dns add encryption server=192.0.2.72 dohtemplate=", "\r\n", 1),
        ("dns add encryption server=192.0.2.59 dohtemplate=https://doh526.example/dns-query autoupgrade=maybe", "Element not found.\r\n\r\n\r\n", 1),
        // A syntax error exits 0 (measured).
        ("dns add encryption server=192.0.2.58", syntax, 0),
        ("dns set encryption server=192.0.2.53 autoupgrade=yes udpfallback=no", syntax, 0),
        ("dns add encryption server=192.0.2.74 dohtemplate=https://doh526.example/q extra=1", "'extra' is not a valid argument for this command.\r\nThe syntax supplied", 0),
        ("dns delete encryption", "One or more essential parameters were not entered.\r\nVerify the required parameters, and reenter them.\r\nThe syntax supplied", 0),
        ("dns delete encryption server=notanip", "The parameter is incorrect.\r\n\r\n\r\n", 1),
        ("dns add global doh=maybe", "Element not found.\r\n\r\n\r\n", 1),
        ("dns add global", syntax, 0),
        ("dnsx", "The following command was not found: dnsx.\r\n", 1),
        ("dns foo", "The following command was not found: dns foo.\r\n", 1),
    ] {
        let (text, exit) = netsh(line);
        assert!(text.starts_with(starts), "{line}: {text:?}");
        assert_eq!(exit, code, "{line}");
    }
    for server in ["192.0.2.57", "192.0.2.58", "192.0.2.59", "192.0.2.72", "192.0.2.74"] {
        assert_eq!(template(server), None, "{server}");
    }
}

#[test]
fn the_global_switch_is_enable_auto_doh() {
    let _drive = crate::win32::netcfg::tests::Drive::new("netsh-global");
    assert_eq!(netsh("dns show global"), ("\r\nDoH settings                : enabled\r\n\r\n".to_string(), 0));
    for (line, value, shown) in [("dns add global doh=yes", 1u32, "enabled"), ("dns add global doh=no", 0, "disabled"), ("dns set global doh=auto", 2, "auto enabled"), ("dns add global no", 0, "disabled")] {
        assert_eq!(netsh(line), ("\r\n".to_string(), 0), "{line}");
        assert_eq!(crate::win32::registry::query(PARAMETERS, "EnableAutoDoh"), Some((4, value.to_le_bytes().to_vec())), "{line}");
        assert_eq!(netsh("dns show global").0, format!("\r\nDoH settings                : {shown}\r\n\r\n"));
    }
    assert_eq!(global(), Global::No);
}

#[test]
fn only_an_administrator_changes_them() {
    let words = |line: &str| line.split_whitespace().map(str::to_string).collect::<Vec<_>>();
    assert!(changes(&words("dns add encryption server=192.0.2.1 dohtemplate=https://x/q")));
    assert!(changes(&words("DNS Delete Encryption 192.0.2.1")));
    assert!(changes(&words("dns set global doh=no")));
    assert!(!changes(&words("dns show encryption")));
    assert!(!changes(&words("dns show global")));
}

#[test]
fn netsh_is_a_built_in_program() {
    let program = crate::win32::spawn::builtin_program("netsh.exe").unwrap();
    assert!(program.windows(9).any(|w| w == b"OTW_Netsh"), "its entry is OTW's");
    assert_eq!(program, crate::win32::spawn::builtin_program("NETSH.EXE").unwrap());
    assert_eq!(arg_count("OTW_Netsh"), Some(0));
}
