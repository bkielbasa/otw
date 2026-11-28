//! Windows' firewall rule strings, the REG_SZ values under
//! `FirewallPolicy\FirewallRules`:
//!
//! `v2.10|Action=Allow|Active=TRUE|Dir=In|Protocol=6|LPort=80|App=C:\app.exe|Name=App|`
//!
//! A version, then `Field=value` pairs, each ended by `|`. A field may
//! come more than once (`LPort=80|LPort=443|`). Fields this firewall does
//! not use are kept and written back.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::Ipv4Addr;

use super::policy::{mask_prefix, subnet_mask, Action, Addresses, Direction, Ports, Protocol, Rule};

/// A rule from its registry value: `id` is the value's name. `None` when
/// the text is not a rule this firewall can enforce (no direction or
/// action it knows).
pub fn parse(id: &str, text: &str) -> Option<Rule> {
    let mut fields = text.split('|');
    let version = fields.next()?.trim();
    if !version.starts_with(['v', 'V']) {
        return None;
    }
    let mut rule = Rule {
        id: id.into(),
        name: String::new(),
        program: None,
        direction: Direction::In,
        action: Action::Allow,
        protocol: Protocol::Any,
        local_ports: Vec::new(),
        remote_ports: Vec::new(),
        remote_addresses: Vec::new(),
        enabled: true,
        version: version.into(),
        extra: Vec::new(),
    };
    let (mut direction, mut action) = (None, None);
    for field in fields.filter(|f| !f.is_empty()) {
        let (key, value) = field.split_once('=').unwrap_or((field, ""));
        match key.to_ascii_lowercase().as_str() {
            "action" => {
                action = match value.to_ascii_lowercase().as_str() {
                    "allow" => Some(Action::Allow),
                    "block" => Some(Action::Block),
                    _ => return None,
                }
            }
            "active" => rule.enabled = value.eq_ignore_ascii_case("TRUE"),
            "dir" => {
                direction = match value.to_ascii_lowercase().as_str() {
                    "in" => Some(Direction::In),
                    "out" => Some(Direction::Out),
                    _ => return None,
                }
            }
            "protocol" => {
                rule.protocol = match value.parse::<u16>().ok()? {
                    6 => Protocol::Tcp,
                    17 => Protocol::Udp,
                    256 => Protocol::Any,
                    number => Protocol::Other(u8::try_from(number).ok()?),
                }
            }
            "lport" | "lport2_10" | "lport2_20" | "lport2_24" => rule.local_ports.extend(parse_ports(value)),
            "rport" | "rport2_10" => rule.remote_ports.extend(parse_ports(value)),
            "ra4" | "ra42" => rule.remote_addresses.extend(parse_addresses(value)),
            "app" => rule.program = Some(value.into()),
            "name" => rule.name = value.into(),
            _ => rule.extra.push((key.into(), value.into())),
        }
    }
    rule.direction = direction?;
    rule.action = action?;
    Some(rule)
}

fn parse_ports(value: &str) -> Vec<Ports> {
    value
        .split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|part| {
            let range = match part.split_once('-') {
                Some((from, to)) => from.trim().parse().ok().zip(to.trim().parse().ok()),
                None => part.parse().ok().map(|port| (port, port)),
            };
            match range {
                Some((from, to)) if from <= to => Ports::Range(from, to),
                _ => Ports::Keyword(part.into()),
            }
        })
        .collect()
}

fn parse_addresses(value: &str) -> Vec<Addresses> {
    value
        .split(',')
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .map(|part| parse_address(part).unwrap_or_else(|| Addresses::Keyword(part.into())))
        .collect()
}

fn parse_address(part: &str) -> Option<Addresses> {
    if let Some((network, mask)) = part.split_once('/') {
        let network: Ipv4Addr = network.trim().parse().ok()?;
        let prefix = match mask.trim().parse::<Ipv4Addr>() {
            Ok(mask) => mask_prefix(u32::from(mask))?,
            Err(_) => mask.trim().parse::<u8>().ok().filter(|&p| p <= 32)?,
        };
        return Some(if prefix == 32 { Addresses::Single(network) } else { Addresses::Subnet(network, prefix) });
    }
    if let Some((from, to)) = part.split_once('-') {
        let (from, to): (Ipv4Addr, Ipv4Addr) = (from.trim().parse().ok()?, to.trim().parse().ok()?);
        return (u32::from(from) <= u32::from(to)).then_some(Addresses::Range(from, to));
    }
    part.parse().ok().map(Addresses::Single)
}

/// A field's value as written: no `|`, which would end it.
fn clean(value: &str) -> String {
    value.replace('|', "/")
}

/// The rule as Windows writes it.
pub fn write(rule: &Rule) -> String {
    let mut text = if rule.version.is_empty() { String::from("v2.10") } else { clean(&rule.version) };
    let mut field = |key: &str, value: &str| {
        text.push('|');
        text.push_str(key);
        text.push('=');
        text.push_str(&clean(value));
    };
    field("Action", match rule.action {
        Action::Allow => "Allow",
        Action::Block => "Block",
    });
    field("Active", if rule.enabled { "TRUE" } else { "FALSE" });
    field("Dir", match rule.direction {
        Direction::In => "In",
        Direction::Out => "Out",
    });
    match rule.protocol {
        Protocol::Any => {}
        Protocol::Tcp => field("Protocol", "6"),
        Protocol::Udp => field("Protocol", "17"),
        Protocol::Other(number) => field("Protocol", &number.to_string()),
    }
    for ports in &rule.local_ports {
        field("LPort", &ports_text(ports));
    }
    for ports in &rule.remote_ports {
        field("RPort", &ports_text(ports));
    }
    for addresses in &rule.remote_addresses {
        field("RA4", &addresses_text(addresses));
    }
    if let Some(program) = &rule.program {
        field("App", program);
    }
    field("Name", &rule.name);
    for (key, value) in &rule.extra {
        field(key, value);
    }
    text.push('|');
    text
}

fn ports_text(ports: &Ports) -> String {
    match ports {
        Ports::Range(from, to) if from == to => from.to_string(),
        Ports::Range(from, to) => format!("{from}-{to}"),
        Ports::Keyword(keyword) => keyword.clone(),
    }
}

fn addresses_text(addresses: &Addresses) -> String {
    match addresses {
        Addresses::Single(address) => address.to_string(),
        Addresses::Subnet(network, prefix) => format!("{network}/{}", Ipv4Addr::from(subnet_mask(*prefix))),
        Addresses::Range(from, to) => format!("{from}-{to}"),
        Addresses::Keyword(keyword) => keyword.clone(),
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn windows_rule_strings_parse() {
        let rule = parse(
            "{ABC}",
            "v2.10|Action=Allow|Active=TRUE|Dir=In|Protocol=6|Profile=Private|LPort=80|App=C:\\path\\app.exe|Name=My app|Desc=Serves pages|",
        )
        .unwrap();
        assert_eq!(rule.id, "{ABC}");
        assert_eq!(rule.version, "v2.10");
        assert_eq!((rule.action, rule.direction, rule.protocol, rule.enabled), (Action::Allow, Direction::In, Protocol::Tcp, true));
        assert_eq!(rule.local_ports, vec![Ports::single(80)]);
        assert_eq!(rule.program.as_deref(), Some("C:\\path\\app.exe"));
        assert_eq!(rule.name, "My app");
        assert_eq!(rule.extra, vec![("Profile".into(), "Private".into()), ("Desc".into(), "Serves pages".into())]);
    }

    #[test]
    fn ports_and_addresses_take_every_windows_form() {
        let rule = parse(
            "r",
            "v2.30|Action=Block|Active=FALSE|Dir=Out|Protocol=17|RPort=53|RPort=5000-5010,6000|LPort2_10=7000-7001|RPort=RPC|RA4=1.2.3.4|RA4=10.0.0.0/255.0.0.0|RA4=172.16.0.0/12|RA4=192.168.1.1-192.168.1.9|RA4=LocalSubnet|RA4=5.6.7.8/32|Name=x|",
        )
        .unwrap();
        assert!(!rule.enabled);
        assert_eq!(rule.protocol, Protocol::Udp);
        assert_eq!(
            rule.remote_ports,
            vec![Ports::single(53), Ports::Range(5000, 5010), Ports::single(6000), Ports::Keyword("RPC".into())]
        );
        assert_eq!(rule.local_ports, vec![Ports::Range(7000, 7001)]);
        assert_eq!(
            rule.remote_addresses,
            vec![
                Addresses::Single("1.2.3.4".parse().unwrap()),
                Addresses::Subnet("10.0.0.0".parse().unwrap(), 8),
                Addresses::Subnet("172.16.0.0".parse().unwrap(), 12),
                Addresses::Range("192.168.1.1".parse().unwrap(), "192.168.1.9".parse().unwrap()),
                Addresses::Keyword("LocalSubnet".into()),
                Addresses::Single("5.6.7.8".parse().unwrap()),
            ]
        );
    }

    #[test]
    fn strings_this_firewall_cannot_enforce_are_skipped() {
        assert_eq!(parse("r", ""), None);
        assert_eq!(parse("r", "garbage"), None);
        assert_eq!(parse("r", "v2.10|Action=Allow|Name=no direction|"), None);
        assert_eq!(parse("r", "v2.10|Dir=In|Name=no action|"), None);
        assert_eq!(parse("r", "v2.10|Action=ByPass|Dir=In|"), None);
        assert_eq!(parse("r", "v2.10|Action=Allow|Dir=Sideways|"), None);
        assert_eq!(parse("r", "v2.10|Action=Allow|Dir=In|Protocol=tcp|"), None);
        // ICMP rules are kept (they match no socket).
        assert_eq!(parse("r", "v2.10|Action=Allow|Dir=In|Protocol=1|").map(|r| r.protocol), Some(Protocol::Other(1)));
    }

    #[test]
    fn written_rules_read_back_the_same() {
        let mut rule = Rule::for_program("{OTW-0001}", "Server", "C:\\Program Files\\Server\\server.exe", Direction::In, Action::Block);
        rule.protocol = Protocol::Tcp;
        rule.local_ports = vec![Ports::single(80), Ports::Range(8000, 8080)];
        rule.remote_ports = vec![Ports::single(1234)];
        rule.remote_addresses = vec![
            Addresses::Single("1.2.3.4".parse().unwrap()),
            Addresses::Subnet("192.168.0.0".parse().unwrap(), 16),
            Addresses::Range("10.0.0.1".parse().unwrap(), "10.0.0.9".parse().unwrap()),
        ];
        rule.enabled = false;
        rule.extra = vec![("Desc".into(), "A server".into())];
        let text = write(&rule);
        assert_eq!(
            text,
            "v2.10|Action=Block|Active=FALSE|Dir=In|Protocol=6|LPort=80|LPort=8000-8080|RPort=1234|RA4=1.2.3.4|RA4=192.168.0.0/255.255.0.0|RA4=10.0.0.1-10.0.0.9|App=C:\\Program Files\\Server\\server.exe|Name=Server|Desc=A server|"
        );
        assert_eq!(parse("{OTW-0001}", &text), Some(rule));
    }

    #[test]
    fn windows_strings_write_back_unchanged() {
        for text in [
            "v2.10|Action=Allow|Active=TRUE|Dir=In|Protocol=6|LPort=80|App=C:\\path\\app.exe|Name=...|",
            "v2.10|Action=Block|Active=TRUE|Dir=Out|Name=Block all|",
            "v2.31|Action=Allow|Active=TRUE|Dir=In|Protocol=17|LPort=5353|App=%SystemRoot%\\system32\\svchost.exe|Name=@FirewallAPI.dll,-37302|Desc=@FirewallAPI.dll,-37303|EmbedCtxt=@FirewallAPI.dll,-37300|",
        ] {
            assert_eq!(write(&parse("id", text).unwrap()), text);
        }
    }

    #[test]
    fn a_rule_for_any_program_has_no_app() {
        let rule = parse("r", "v2.10|Action=Allow|Active=TRUE|Dir=In|Protocol=6|LPort=22|Name=SSH|").unwrap();
        assert_eq!(rule.program, None);
        assert!(!write(&rule).contains("App="));
    }

    #[test]
    fn bars_in_names_cannot_break_the_string() {
        let rule = Rule::for_program("r", "a|b", "C:\\A.EXE", Direction::In, Action::Allow);
        let text = write(&rule);
        assert_eq!(parse("r", &text).unwrap().name, "a/b");
    }
}
