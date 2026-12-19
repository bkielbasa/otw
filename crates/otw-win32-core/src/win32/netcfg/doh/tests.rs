#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::message::{self, Failure, TYPE_A, TYPE_AAAA, TYPE_CNAME, TYPE_SOA};
use super::*;
use std::cell::RefCell;
use std::net::Ipv6Addr;
use std::sync::Mutex;

/// RFC 8484 4.1.1's question: www.example.com's A records, ID 0, RD.
const RFC_QUESTION: [u8; 33] = [
    0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x77, 0x77, 0x77, 0x07, 0x65, 0x78, 0x61, 0x6d, 0x70, 0x6c, 0x65, 0x03,
    0x63, 0x6f, 0x6d, 0x00, 0x00, 0x01, 0x00, 0x01,
];

/// RFC 8484 4.2.2's answer: www.example.com's AAAA record, the name a
/// compression pointer, TTL 3709.
const RFC_ANSWER: [u8; 61] = [
    0x00, 0x00, 0x81, 0x80, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x03, 0x77, 0x77, 0x77, 0x07, 0x65, 0x78, 0x61, 0x6d, 0x70, 0x6c, 0x65, 0x03,
    0x63, 0x6f, 0x6d, 0x00, 0x00, 0x1c, 0x00, 0x01, 0xc0, 0x0c, 0x00, 0x1c, 0x00, 0x01, 0x00, 0x00, 0x0e, 0x7d, 0x00, 0x10, 0x20, 0x01, 0x0d, 0xb8, 0xab,
    0xcd, 0x00, 0x12, 0x00, 0x01, 0x00, 0x02, 0x00, 0x03, 0x00, 0x04,
];

fn name_bytes(name: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for label in name.split('.').filter(|l| !l.is_empty()) {
        out.push(label.len() as u8);
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
    out
}

/// An answer to `name`'s question of `kind`: (owner, type, ttl, data)
/// records in the answer and authority sections.
pub fn reply(name: &str, kind: u16, rcode: u8, answers: &[(&str, u16, u32, Vec<u8>)], authority: &[(&str, u16, u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![0, 0, 0x81, 0x80 | rcode, 0, 1];
    out.extend_from_slice(&(answers.len() as u16).to_be_bytes());
    out.extend_from_slice(&(authority.len() as u16).to_be_bytes());
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&name_bytes(name));
    out.extend_from_slice(&kind.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    for (owner, kind, ttl, data) in answers.iter().chain(authority) {
        out.extend_from_slice(&name_bytes(owner));
        out.extend_from_slice(&kind.to_be_bytes());
        out.extend_from_slice(&1u16.to_be_bytes());
        out.extend_from_slice(&ttl.to_be_bytes());
        out.extend_from_slice(&(data.len() as u16).to_be_bytes());
        out.extend_from_slice(data);
    }
    out
}

pub fn a(octets: [u8; 4]) -> Vec<u8> {
    octets.to_vec()
}

fn soa(ttl_minimum: u32) -> Vec<u8> {
    let mut data = name_bytes("ns.example.com");
    data.extend_from_slice(&name_bytes("hostmaster.example.com"));
    for value in [2024010101u32, 7200, 3600, 1209600, ttl_minimum] {
        data.extend_from_slice(&value.to_be_bytes());
    }
    data
}

#[test]
fn the_question_is_rfc_8484s_bytes_in_post_and_get() {
    let question = message::query("www.example.com", TYPE_A).unwrap();
    assert_eq!(question, RFC_QUESTION);
    assert_eq!(message::query("www.example.com.", TYPE_A).unwrap(), RFC_QUESTION, "a final dot changes nothing");
    // RFC 8484 4.1.1: the same question in a GET.
    assert_eq!(message::base64url(&question), "AAABAAABAAAAAAAAA3d3dwdleGFtcGxlA2NvbQAAAQAB");
    let get = Template::parse("https://dnsserver.example.net/dns-query{?dns}").unwrap();
    assert_eq!(get, Template { host: "dnsserver.example.net".into(), port: 443, path: "/dns-query".into(), get: true });
    assert_eq!(get.request(&question), Request { get: true, target: "/dns-query?dns=AAABAAABAAAAAAAAA3d3dwdleGFtcGxlA2NvbQAAAQAB".into(), body: vec![] });
    // Without {?dns}: a POST with the message as its body.
    let post = Template::parse("https://dnsserver.example.net/dns-query").unwrap();
    assert_eq!(post.request(&question), Request { get: false, target: "/dns-query".into(), body: RFC_QUESTION.to_vec() });
    // An AAAA question differs in its type only.
    let six = message::query("www.example.com", TYPE_AAAA).unwrap();
    assert_eq!(&six[..29], &RFC_QUESTION[..29]);
    assert_eq!(&six[29..], &[0, 28, 0, 1]);
}

#[test]
fn base64url_has_no_padding_and_the_url_alphabet() {
    assert_eq!(message::base64url(b""), "");
    assert_eq!(message::base64url(b"f"), "Zg");
    assert_eq!(message::base64url(b"fo"), "Zm8");
    assert_eq!(message::base64url(b"foo"), "Zm9v");
    assert_eq!(message::base64url(&[0xfb, 0xff, 0xbf]), "-_-_");
}

#[test]
fn a_name_a_message_cannot_carry_has_no_question() {
    assert!(message::query(&"a".repeat(64), TYPE_A).is_none(), "a label longer than 63 bytes");
    assert!(message::query("a..b", TYPE_A).is_none(), "an empty label");
    let long = vec!["abcdefghi"; 26].join(".");
    assert!(message::query(&long, TYPE_A).is_none(), "longer than 255 bytes");
    assert!(message::query(&"a".repeat(63), TYPE_A).is_some());
}

#[test]
fn rfc_8484s_answer_reads_back_with_its_ttl() {
    let answer = message::parse(&RFC_ANSWER, "www.example.com", TYPE_AAAA).unwrap();
    assert_eq!(answer.v6, vec!["2001:db8:abcd:12:1:2:3:4".parse::<Ipv6Addr>().unwrap()]);
    assert_eq!((answer.v4.len(), answer.ttl), (0, 3709));
    // The question's name is matched without regard to case.
    assert!(message::parse(&RFC_ANSWER, "WWW.Example.COM.", TYPE_AAAA).is_ok());
    // Not the answer to another question.
    assert_eq!(message::parse(&RFC_ANSWER, "www.example.org", TYPE_AAAA), Err(Failure::Malformed));
    assert_eq!(message::parse(&RFC_ANSWER, "www.example.com", TYPE_A), Err(Failure::Malformed));
}

#[test]
fn a_cname_chain_is_followed_to_its_addresses_with_the_least_ttl() {
    let message = reply(
        "www.example.com",
        TYPE_A,
        0,
        &[
            ("www.example.com", TYPE_CNAME, 600, name_bytes("edge.example.net")),
            ("edge.example.net", TYPE_CNAME, 300, name_bytes("pop7.cdn.example")),
            ("pop7.cdn.example", TYPE_A, 60, a([192, 0, 2, 10])),
            ("pop7.cdn.example", TYPE_A, 120, a([192, 0, 2, 11])),
            // Not on the chain: left out.
            ("other.example", TYPE_A, 5, a([198, 51, 100, 1])),
        ],
        &[],
    );
    let answer = message::parse(&message, "www.example.com", TYPE_A).unwrap();
    assert_eq!(answer.v4, vec![Ipv4Addr::new(192, 0, 2, 10), Ipv4Addr::new(192, 0, 2, 11)]);
    assert_eq!(answer.aliases, vec!["edge.example.net".to_string(), "pop7.cdn.example".to_string()]);
    assert_eq!(answer.ttl, 60);
    // A loop ends.
    let looped = reply(
        "a.example",
        TYPE_A,
        0,
        &[("a.example", TYPE_CNAME, 60, name_bytes("b.example")), ("b.example", TYPE_CNAME, 60, name_bytes("a.example"))],
        &[],
    );
    assert!(message::parse(&looped, "a.example", TYPE_A).unwrap().v4.is_empty());
}

#[test]
fn the_rcodes_and_a_cut_answer_are_failures() {
    // NXDOMAIN: kept as the SOA says (the lesser of its TTL and MINIMUM).
    let missing = reply("nx.example.com", TYPE_A, 3, &[], &[("example.com", TYPE_SOA, 3600, soa(300))]);
    assert_eq!(message::parse(&missing, "nx.example.com", TYPE_A), Err(Failure::NoSuchName { ttl: Some(300) }));
    let missing = reply("nx.example.com", TYPE_A, 3, &[], &[("example.com", TYPE_SOA, 90, soa(300))]);
    assert_eq!(message::parse(&missing, "nx.example.com", TYPE_A), Err(Failure::NoSuchName { ttl: Some(90) }));
    assert_eq!(message::parse(&reply("nx.example.com", TYPE_A, 3, &[], &[]), "nx.example.com", TYPE_A), Err(Failure::NoSuchName { ttl: None }));
    // No record of the type: an answer with no address, kept as its SOA says.
    let none = message::parse(&reply("v6only.example", TYPE_A, 0, &[], &[("example", TYPE_SOA, 900, soa(60))]), "v6only.example", TYPE_A).unwrap();
    assert_eq!((none.v4.len(), none.ttl), (0, 60));
    assert_eq!(message::parse(&reply("x.example", TYPE_A, 2, &[], &[]), "x.example", TYPE_A), Err(Failure::ServerFailure));
    assert_eq!(message::parse(&reply("x.example", TYPE_A, 5, &[], &[]), "x.example", TYPE_A), Err(Failure::Refused));
    assert_eq!(message::parse(&reply("x.example", TYPE_A, 4, &[], &[]), "x.example", TYPE_A), Err(Failure::Code(4)));
    let mut cut = reply("x.example", TYPE_A, 0, &[("x.example", TYPE_A, 60, a([192, 0, 2, 1]))], &[]);
    cut[2] |= 0x02;
    assert_eq!(message::parse(&cut, "x.example", TYPE_A), Err(Failure::Truncated));
    // Not an answer: a question, another ID, short, a record cut off.
    let good = reply("x.example", TYPE_A, 0, &[("x.example", TYPE_A, 60, a([192, 0, 2, 1]))], &[]);
    assert!(message::parse(&good, "x.example", TYPE_A).is_ok());
    let mut question = good.clone();
    question[2] &= 0x7F;
    assert_eq!(message::parse(&question, "x.example", TYPE_A), Err(Failure::Malformed));
    let mut other_id = good.clone();
    other_id[1] = 7;
    assert_eq!(message::parse(&other_id, "x.example", TYPE_A), Err(Failure::Malformed));
    assert_eq!(message::parse(&good[..good.len() - 2], "x.example", TYPE_A), Err(Failure::Malformed));
    assert_eq!(message::parse(&good[..8], "x.example", TYPE_A), Err(Failure::Malformed));
    // A pointer loop.
    let mut pointing = RFC_ANSWER.to_vec();
    pointing[34] = 33;
    pointing[33] = 0xc0;
    assert!(message::parse(&pointing, "www.example.com", TYPE_AAAA).is_err());
}

#[test]
fn templates_are_read_as_uri_templates_and_only_https() {
    let t = Template::parse("https://DOH526.Example:8443/Dns-Query?x=1").unwrap();
    assert_eq!(t, Template { host: "doh526.example".into(), port: 8443, path: "/Dns-Query?x=1".into(), get: false });
    let t = Template::parse("https://doh.example/q?ct=1{&dns}").unwrap();
    assert!(t.get);
    assert_eq!(t.request(&[0]).target, "/q?ct=1&dns=AA");
    let t = Template::parse("https://[2001:db8::53]/dns-query{?dns}").unwrap();
    assert_eq!((t.host.as_str(), t.port, t.get), ("2001:db8::53", 443, true));
    assert_eq!(Template::parse("https://doh.example").unwrap().path, "/");
    // Windows keeps these too (measured), but OTW cannot ask them.
    for bad in ["http://doh526.example/dns-query", "notaurl", "https:///x", "https://doh.example:0/", "https://doh.example:99999/", "https://doh.example/{?other}", "https://u@doh.example/"] {
        assert_eq!(Template::parse(bad), None, "{bad}");
    }
}

/// A DoH server in the test: answers by name, or fails.
struct Fake {
    answers: Vec<(&'static str, Result<Vec<u8>, String>)>,
    asked: Mutex<Vec<(IpAddr, String, Request)>>,
}

impl Transport for Fake {
    fn exchange(&self, server: IpAddr, template: &Template, request: &Request, _timeout: Duration) -> Result<Vec<u8>, String> {
        self.asked.lock().unwrap().push((server, template.host.clone(), request.clone()));
        let host = template.host.as_str();
        self.answers.iter().find(|(h, _)| *h == host).map(|(_, r)| r.clone()).unwrap_or_else(|| Err("cannot connect".into()))
    }
}

fn fake(answers: Vec<(&'static str, Result<Vec<u8>, String>)>) -> Fake {
    Fake { answers, asked: Mutex::new(Vec::new()) }
}

fn server(address: [u8; 4], mode: Mode, template: &str) -> Server {
    Server { address: Ipv4Addr::from(address), mode, template: Some(template.to_string()) }
}

#[test]
fn doh_answers_where_a_server_asks_for_it() {
    let found = reply("intranet.example", TYPE_A, 0, &[("intranet.example", TYPE_A, 120, a([10, 1, 2, 3]))], &[]);
    let transport = fake(vec![("doh.test", Ok(found))]);
    let mut notes = Vec::new();
    // All off: the plain lookup, nothing sent over HTTPS.
    let off = [server([192, 0, 2, 53], Mode::Off, "https://doh.test/dns-query")];
    assert_eq!(ask("intranet.example", &off, Some(&transport), TIMEOUT, &mut notes), Decision::Plain);
    assert!(transport.asked.lock().unwrap().is_empty());
    // On: the template's host is reached at the server's address.
    let on = [server([192, 0, 2, 53], Mode::On, "https://doh.test/dns-query")];
    assert_eq!(ask("intranet.example", &on, Some(&transport), TIMEOUT, &mut notes), Decision::Answered { addresses: vec![Ipv4Addr::new(10, 1, 2, 3)], ttl: 120 });
    let asked = transport.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    assert_eq!((asked[0].0, asked[0].1.as_str()), (IpAddr::V4(Ipv4Addr::new(192, 0, 2, 53)), "doh.test"));
    assert_eq!(asked[0].2.body, message::query("intranet.example", TYPE_A).unwrap());
    assert!(notes.last().unwrap().contains("1 address(es), ttl 120"), "{notes:?}");
}

#[test]
fn doh_without_fallback_fails_closed_and_with_it_falls_back_and_says_so() {
    let transport = fake(vec![("wrong-cert.test", Err("the certificate is for another name".into()))]);
    for (mode, expected, said) in [(Mode::On, Decision::Failed, "no fallback"), (Mode::OnWithFallback, Decision::Fallback, "falling back to plain DNS")] {
        let mut notes = Vec::new();
        let servers = [server([192, 0, 2, 53], mode, "https://wrong-cert.test/dns-query")];
        assert_eq!(ask("www.example.com", &servers, Some(&transport), TIMEOUT, &mut notes), expected, "{mode:?}");
        assert_eq!(notes, vec![format!("DoH to 192.0.2.53: the certificate is for another name; {said}")]);
    }
    // A server that cannot be reached, an answer that is not one, no
    // template, no HTTPS client: the same.
    for (template, transport) in [
        ("https://silent.test/q", Some(&transport as &dyn Transport)),
        ("http://plain.test/q", Some(&transport as &dyn Transport)),
        ("https://ok.test/q", None),
    ] {
        let mut notes = Vec::new();
        assert_eq!(ask("www.example.com", &[server([192, 0, 2, 53], Mode::On, template)], transport, TIMEOUT, &mut notes), Decision::Failed, "{template}");
        assert_eq!(ask("www.example.com", &[server([192, 0, 2, 53], Mode::OnWithFallback, template)], transport, TIMEOUT, &mut notes), Decision::Fallback);
    }
    let garbage = fake(vec![("garbage.test", Ok(b"<html>".to_vec())), ("servfail.test", Ok(reply("www.example.com", TYPE_A, 2, &[], &[])))]);
    for host in ["garbage.test", "servfail.test"] {
        let mut notes = Vec::new();
        let servers = [server([192, 0, 2, 53], Mode::On, &format!("https://{host}/q"))];
        assert_eq!(ask("www.example.com", &servers, Some(&garbage), TIMEOUT, &mut notes), Decision::Failed, "{host}");
    }
}

#[test]
fn the_next_server_is_asked_when_one_fails_but_no_such_name_is_final() {
    let found = reply("www.example.com", TYPE_A, 0, &[("www.example.com", TYPE_A, 30, a([192, 0, 2, 80]))], &[]);
    let missing = reply("www.example.com", TYPE_A, 3, &[], &[("example.com", TYPE_SOA, 3600, soa(120))]);
    let transport = fake(vec![("second.test", Ok(found)), ("missing.test", Ok(missing))]);
    let mut notes = Vec::new();
    let servers = [server([192, 0, 2, 1], Mode::On, "https://first.test/q"), server([192, 0, 2, 2], Mode::On, "https://second.test/q")];
    assert_eq!(ask("www.example.com", &servers, Some(&transport), TIMEOUT, &mut notes), Decision::Answered { addresses: vec![Ipv4Addr::new(192, 0, 2, 80)], ttl: 30 });
    let servers = [server([192, 0, 2, 3], Mode::On, "https://missing.test/q"), server([192, 0, 2, 2], Mode::On, "https://second.test/q")];
    assert_eq!(ask("www.example.com", &servers, Some(&transport), TIMEOUT, &mut notes), Decision::Answered { addresses: vec![], ttl: 120 });
    // One server required over DoH, another plain: DoH's failure leaves
    // the plain one.
    let servers = [server([192, 0, 2, 1], Mode::On, "https://first.test/q"), server([192, 0, 2, 9], Mode::Off, "")];
    assert_eq!(ask("www.example.com", &servers, Some(&transport), TIMEOUT, &mut notes), Decision::Fallback);
}

fn with_drive(tag: &str) -> crate::win32::netcfg::tests::Drive {
    crate::win32::netcfg::tests::Drive::new(tag)
}

#[test]
fn a_new_registry_has_windows_shipped_servers_listed_as_netsh_lists_them() {
    let _drive = with_drive("doh-shipped");
    // Measured (doh526-windows.txt): the twelve, with no Flags, and
    // `netsh dns show encryption`'s order.
    let order: Vec<String> = entries().iter().map(|e| e.server.to_string()).collect();
    assert_eq!(
        order,
        [
            "149.112.112.112",
            "9.9.9.9",
            "8.8.8.8",
            "8.8.4.4",
            "1.1.1.1",
            "1.0.0.1",
            "2001:4860:4860::8844",
            "2001:4860:4860::8888",
            "2606:4700:4700::1001",
            "2606:4700:4700::1111",
            "2620:fe::9",
            "2620:fe::fe"
        ]
    );
    assert!(entries().iter().all(|e| !e.auto_upgrade && !e.udp_fallback));
    assert_eq!(crate::win32::registry::query(&format!("{SERVERS}\\1.1.1.1"), "Flags"), None);
    assert_eq!(entry("8.8.8.8".parse().unwrap()).unwrap().template, "https://dns.google/dns-query");
    assert_eq!(global(), Global::Yes, "no EnableAutoDoh: enabled");
}

#[test]
fn entries_are_kept_as_netsh_writes_them() {
    let _drive = with_drive("doh-entries");
    // Measured: Flags is a REG_QWORD, autoupgrade 8, udpfallback 4.
    for (auto_upgrade, udp_fallback, flags) in [(false, false, 0u64), (false, true, 4), (true, false, 8), (true, true, 12)] {
        let e = Entry { server: "192.0.2.54".parse().unwrap(), template: "https://doh526.example/dns-query{?dns}".into(), auto_upgrade, udp_fallback };
        save(&e);
        let key = format!("{SERVERS}\\192.0.2.54");
        assert_eq!(crate::win32::registry::query(&key, "Flags"), Some((11, flags.to_le_bytes().to_vec())));
        assert_eq!(crate::win32::registry::query(&key, "Template"), Some((1, b"https://doh526.example/dns-query{?dns}".to_vec())));
        assert_eq!(entry(e.server), Some(e));
    }
    // The order: 192.0.2.x before 9.9.9.9 (its in_addr, read little-endian,
    // is greater), after 149.112.112.112.
    let order: Vec<String> = entries().iter().map(|e| e.server.to_string()).take(3).collect();
    assert_eq!(order, ["149.112.112.112", "192.0.2.54", "9.9.9.9"]);
    // Deleting leaves the key without values (measured), and no entry.
    delete("192.0.2.54".parse().unwrap());
    assert!(crate::win32::registry::key_exists(&format!("{SERVERS}\\192.0.2.54")));
    assert_eq!(entry("192.0.2.54".parse().unwrap()), None);
    delete("9.9.9.9".parse().unwrap());
    assert_eq!(entries().len(), 11);
    // EnableAutoDoh: no 0, yes 1, auto 2 (a REG_DWORD).
    for (g, value) in [(Global::No, 0u32), (Global::Yes, 1), (Global::Auto, 2)] {
        set_global(g);
        assert_eq!(crate::win32::registry::query(PARAMETERS, ENABLE_AUTO_DOH), Some((4, value.to_le_bytes().to_vec())));
        assert_eq!(global(), g);
    }
}

#[test]
fn a_servers_mode_comes_from_the_card_then_its_entry_as_the_switch_allows() {
    let _drive = with_drive("doh-mode");
    let guid = "{4F54572D-0000-4000-8000-525400123456}";
    let cloudflare = Ipv4Addr::new(1, 1, 1, 1);
    // Shipped, no flags: plain.
    assert_eq!(super::server(Some(guid), cloudflare).mode, Mode::Off);
    // Global auto: a server with a template goes over DoH; one without
    // stays plain.
    set_global(Global::Auto);
    assert_eq!(super::server(Some(guid), cloudflare), Server { address: cloudflare, mode: Mode::On, template: Some("https://cloudflare-dns.com/dns-query".into()) });
    assert_eq!(super::server(Some(guid), Ipv4Addr::new(192, 0, 2, 1)).mode, Mode::Off);
    let entry = |up, fallback| Entry { server: IpAddr::V4(cloudflare), template: "https://cloudflare-dns.com/dns-query".into(), auto_upgrade: up, udp_fallback: fallback };
    save(&entry(false, true));
    assert_eq!(super::server(Some(guid), cloudflare).mode, Mode::OnWithFallback, "auto keeps the entry's fallback (measured)");
    set_global(Global::Yes);
    save(&entry(true, false));
    assert_eq!(super::server(Some(guid), cloudflare).mode, Mode::On);
    save(&entry(true, true));
    assert_eq!(super::server(Some(guid), cloudflare).mode, Mode::OnWithFallback);
    save(&entry(false, true));
    assert_eq!(super::server(Some(guid), cloudflare).mode, Mode::Off, "fallback alone does not turn DoH on");
    // The card's own setting wins, with its own template.
    let card = CardSetting { mode: Mode::OnWithFallback, template: Some("https://doh.corp.example/dns-query".into()) };
    save_card_setting(guid, cloudflare, &card);
    assert_eq!(card_setting(guid, cloudflare), Some(card.clone()));
    let key = format!("{INTERFACES}\\{}\\DohInterfaceSettings\\Doh\\1.1.1.1", guid.to_ascii_lowercase());
    assert_eq!(crate::win32::registry::query(&key, "DohFlags"), Some((11, (CARD_MANUAL_TEMPLATE | CARD_FALLBACK).to_le_bytes().to_vec())));
    assert_eq!(super::server(Some(guid), cloudflare), Server { address: cloudflare, mode: Mode::OnWithFallback, template: card.template.clone() });
    save_card_setting(guid, cloudflare, &CardSetting { mode: Mode::On, template: None });
    assert_eq!(crate::win32::registry::query(&key, "DohFlags"), Some((11, CARD_AUTO_TEMPLATE.to_le_bytes().to_vec())));
    assert_eq!(crate::win32::registry::query(&key, "DohTemplate"), None);
    assert_eq!(super::server(Some(guid), cloudflare), Server { address: cloudflare, mode: Mode::On, template: Some("https://cloudflare-dns.com/dns-query".into()) });
    // Off: the card's key goes, the entry decides again.
    save_card_setting(guid, cloudflare, &CardSetting::default());
    assert!(!crate::win32::registry::key_exists(&key));
    assert_eq!(card_setting(guid, cloudflare), None);
    // The switch off: never DoH.
    save(&entry(true, false));
    set_global(Global::No);
    assert_eq!(super::server(Some(guid), cloudflare).mode, Mode::Off);
}

#[test]
fn a_cards_dohflags_turn_doh_on_as_windows_reads_them() {
    let _drive = with_drive("doh-cardflags");
    let guid = "{4F54572D-0000-4000-8000-525400123456}";
    let server = Ipv4Addr::new(1, 1, 1, 1);
    let key = format!("{INTERFACES}\\{}\\DohInterfaceSettings\\Doh\\1.1.1.1", guid.to_ascii_lowercase());
    // Measured (doh526.c's SetInterfaceDnsSettings, then a lookup through
    // a template whose certificate is wrong): 1 and 2 fail closed, 5 and 6
    // fall back, 3, 4 and 7 leave DoH off.
    for (flags, mode) in [(1u64, Mode::On), (2, Mode::On), (3, Mode::Off), (4, Mode::Off), (5, Mode::OnWithFallback), (6, Mode::OnWithFallback), (7, Mode::Off)] {
        crate::win32::registry::set(&key, "DohFlags", 11, &flags.to_le_bytes());
        crate::win32::registry::set(&key, "DohTemplate", 1, b"https://doh.corp.example/dns-query");
        let setting = card_setting(guid, server);
        assert_eq!(setting.as_ref().map_or(Mode::Off, |s| s.mode), mode, "DohFlags {flags}");
        // The card's template counts with the manual bit only.
        if let Some(setting) = setting {
            assert_eq!(setting.template.is_some(), flags & CARD_MANUAL_TEMPLATE != 0, "DohFlags {flags}");
        }
    }
    // Written in small letters, as Windows writes the GUID; read whatever
    // the case.
    save_card_setting(guid, server, &CardSetting { mode: Mode::On, template: None });
    assert!(crate::win32::registry::subkeys(INTERFACES).contains(&guid.to_ascii_lowercase()));
    assert_eq!(card_setting(&guid.to_ascii_lowercase(), server).map(|s| s.mode), Some(Mode::On));
}

#[test]
fn the_servers_are_the_first_cards_as_dhcp_gave_them_or_as_set() {
    let _drive = with_drive("doh-servers");
    let mut card = crate::win32::netcfg::tests::qemu_card();
    card.dns = vec![Ipv4Addr::new(1, 1, 1, 1)];
    crate::win32::netcfg::set_test_cards(Some(vec![card.clone()]));
    save(&Entry { server: "1.1.1.1".parse().unwrap(), template: "https://cloudflare-dns.com/dns-query".into(), auto_upgrade: true, udp_fallback: false });
    assert_eq!(servers(), vec![Server { address: Ipv4Addr::new(1, 1, 1, 1), mode: Mode::On, template: Some("https://cloudflare-dns.com/dns-query".into()) }]);
    // No servers from DHCP: those set by hand.
    card.dns.clear();
    crate::win32::netcfg::set_test_cards(Some(vec![card.clone()]));
    let guid = crate::win32::netcfg::guid(&card.mac);
    let mut settings = crate::win32::netcfg::load(&guid);
    settings.config.dns = vec![Ipv4Addr::new(9, 9, 9, 9)];
    crate::win32::netcfg::save(&guid, &settings);
    assert_eq!(servers(), vec![Server { address: Ipv4Addr::new(9, 9, 9, 9), mode: Mode::Off, template: Some("https://dns.quad9.net/dns-query".into()) }]);
    crate::win32::netcfg::set_test_cards(Some(Vec::new()));
    assert!(servers().is_empty());
}

thread_local! {
    static PLAIN: RefCell<usize> = const { RefCell::new(0) };
}

#[test]
fn the_resolver_keeps_a_doh_answer_for_its_ttl_and_a_failure_not_at_all() {
    use crate::win32::netcfg::resolver::{self, ask_through, resolve_asking, Asked};
    let _drive = with_drive("doh-resolver");
    let found = reply("doh-ttl.example", TYPE_A, 0, &[("doh-ttl.example", TYPE_A, 7, a([192, 0, 2, 7]))], &[]);
    let transport = fake(vec![("doh.test", Ok(found))]);
    let plain = |_: &str| {
        PLAIN.with(|p| *p.borrow_mut() += 1);
        vec![Ipv4Addr::new(203, 0, 113, 1)]
    };
    let on = [server([192, 0, 2, 53], Mode::On, "https://doh.test/q")];
    let asked = ask_through("doh-ttl.example", &on, Some(&transport), &plain);
    assert_eq!(asked, Asked { addresses: vec![Ipv4Addr::new(192, 0, 2, 7)], ttl: Some(7), failed: false });
    assert_eq!(PLAIN.with(|p| *p.borrow()), 0, "no plain question");
    // Fail closed: nothing, no plain question; with fallback: the plain
    // answer.
    let silent = [server([192, 0, 2, 53], Mode::On, "https://silent.test/q")];
    assert_eq!(ask_through("doh-ttl.example", &silent, Some(&transport), &plain), Asked { failed: true, ..Asked::default() });
    assert_eq!(PLAIN.with(|p| *p.borrow()), 0);
    let fallback = [server([192, 0, 2, 53], Mode::OnWithFallback, "https://silent.test/q")];
    assert_eq!(ask_through("doh-ttl.example", &fallback, Some(&transport), &plain).addresses, vec![Ipv4Addr::new(203, 0, 113, 1)]);
    assert_eq!(PLAIN.with(|p| *p.borrow()), 1);
    // The cache: a failure is not kept (asked again), an answer is.
    let count = std::cell::Cell::new(0);
    let failing = |_: &str| {
        count.set(count.get() + 1);
        Asked { failed: true, ..Asked::default() }
    };
    resolver::flush();
    // A failure is a failure, not "no such name"; remembered a moment
    // only, so that a call's second look does not wait again.
    assert_eq!(resolver::lookup_asking("doh-fail.example", &failing), Err(resolver::ServerFailure));
    assert_eq!(resolver::lookup_asking("doh-fail.example", &failing), Err(resolver::ServerFailure));
    assert_eq!(count.get(), 1);
    let kept = resolver::kept_until("doh-fail.example").unwrap() - crate::win32::clock::now_secs();
    assert!((1..=resolver::KEEP_FAILURE_SECS).contains(&kept), "{kept}");
    assert_eq!(resolver::cached(), 0, "a failure is no name kept");
    resolver::flush();
    assert!(resolve_asking("doh-fail.example", &failing).is_empty());
    assert_eq!(count.get(), 2);
    let answering = |_: &str| {
        count.set(count.get() + 1);
        Asked { addresses: vec![Ipv4Addr::new(192, 0, 2, 7)], ttl: Some(7), failed: false }
    };
    assert_eq!(resolve_asking("doh-ttl.example", &answering), vec![Ipv4Addr::new(192, 0, 2, 7)]);
    assert_eq!(resolve_asking("doh-ttl.example", &answering), vec![Ipv4Addr::new(192, 0, 2, 7)]);
    assert_eq!(count.get(), 3, "kept");
    let kept = resolver::kept_until("doh-ttl.example").unwrap() - crate::win32::clock::now_secs();
    assert!((6..=7).contains(&kept), "{kept}");
    // A TTL of 0: not kept.
    let zero = |_: &str| {
        count.set(count.get() + 1);
        Asked { addresses: vec![Ipv4Addr::new(192, 0, 2, 8)], ttl: Some(0), failed: false }
    };
    resolve_asking("doh-zero.example", &zero);
    resolve_asking("doh-zero.example", &zero);
    assert_eq!(count.get(), 5);
    // A day at most.
    let long = |_: &str| Asked { addresses: vec![Ipv4Addr::new(192, 0, 2, 9)], ttl: Some(7 * 86400), failed: false };
    resolve_asking("doh-long.example", &long);
    let kept = resolver::kept_until("doh-long.example").unwrap() - crate::win32::clock::now_secs();
    assert!((86399..=86400).contains(&kept), "{kept}");
}
