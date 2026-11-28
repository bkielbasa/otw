//! The firewall's policy and its one decision: what happens to a
//! connection a program makes or accepts. Pure: no registry, no sockets.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::{Ipv4Addr, SocketAddrV4};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Allow,
    Block,
}

/// Traffic into the computer (a program listening, accepting, receiving)
/// or out of it (connecting, sending).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    In,
    Out,
}

/// What a rule covers: TCP, UDP, any protocol, or another IP protocol by
/// number (kept from rules Windows wrote; it matches no socket here).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    Any,
    Tcp,
    Udp,
    Other(u8),
}

/// The protocol of a socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    Tcp,
    Udp,
}

impl Protocol {
    fn covers(self, transport: Transport) -> bool {
        matches!(
            (self, transport),
            (Protocol::Any, _) | (Protocol::Tcp, Transport::Tcp) | (Protocol::Udp, Transport::Udp)
        )
    }
}

/// A port, or ports from..=to, or a Windows keyword (`RPC`, `mDNS`, …:
/// kept, never matched).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ports {
    Range(u16, u16),
    Keyword(String),
}

impl Ports {
    pub fn single(port: u16) -> Self {
        Ports::Range(port, port)
    }

    fn contains(&self, port: u16) -> bool {
        matches!(self, Ports::Range(from, to) if (*from..=*to).contains(&port))
    }
}

/// Remote addresses: one, a subnet (address and prefix length), a range,
/// or a Windows keyword (`LocalSubnet`, `DNS`, …: kept, never matched).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Addresses {
    Single(Ipv4Addr),
    Subnet(Ipv4Addr, u8),
    Range(Ipv4Addr, Ipv4Addr),
    Keyword(String),
}

impl Addresses {
    fn contains(&self, address: Ipv4Addr) -> bool {
        let value = u32::from(address);
        match self {
            Addresses::Single(single) => *single == address,
            Addresses::Subnet(network, prefix) => {
                let mask = subnet_mask(*prefix);
                value & mask == u32::from(*network) & mask
            }
            Addresses::Range(from, to) => (u32::from(*from)..=u32::from(*to)).contains(&value),
            Addresses::Keyword(_) => false,
        }
    }
}

/// The mask of a prefix length (`/24` is 255.255.255.0).
pub fn subnet_mask(prefix: u8) -> u32 {
    match prefix {
        0 => 0,
        prefix => u32::MAX << (32 - prefix.min(32) as u32),
    }
}

/// The prefix length of a mask, when it is one (ones, then zeros).
pub fn mask_prefix(mask: u32) -> Option<u8> {
    let prefix = mask.leading_ones();
    (subnet_mask(prefix as u8) == mask).then_some(prefix as u8)
}

/// One firewall rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    /// Its registry value name, which identifies it.
    pub id: String,
    pub name: String,
    /// The program it is for (none: any program), as written.
    pub program: Option<String>,
    pub direction: Direction,
    pub action: Action,
    pub protocol: Protocol,
    /// Empty lists match any port or address.
    pub local_ports: Vec<Ports>,
    pub remote_ports: Vec<Ports>,
    pub remote_addresses: Vec<Addresses>,
    pub enabled: bool,
    /// The rule-string version it was read with (`v2.10`).
    pub version: String,
    /// Fields of Windows' rule strings this firewall does not use
    /// (`Profile`, `Desc`, `EmbedCtxt`, …), kept in order.
    pub extra: Vec<(String, String)>,
}

impl Rule {
    /// A rule for one program, any protocol, port and address.
    pub fn for_program(id: &str, name: &str, program: &str, direction: Direction, action: Action) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            program: Some(program.into()),
            direction,
            action,
            protocol: Protocol::Any,
            local_ports: Vec::new(),
            remote_ports: Vec::new(),
            remote_addresses: Vec::new(),
            enabled: true,
            version: "v2.10".into(),
            extra: Vec::new(),
        }
    }

    /// Whether the rule is for `program` (a full path).
    pub fn is_for(&self, program: &str) -> bool {
        match &self.program {
            Some(own) => same_program(own, program),
            None => true,
        }
    }

    /// How the rule applies to `request`.
    fn applies(&self, request: &Request<'_>) -> Applies {
        if !self.enabled
            || self.direction != request.direction
            || !self.protocol.covers(request.transport)
            || !self.is_for(request.program)
        {
            return Applies::No;
        }
        let local_port = request.local.port();
        if !self.local_ports.is_empty() && !self.local_ports.iter().any(|p| p.contains(local_port)) {
            return Applies::No;
        }
        let Some(remote) = request.remote else {
            // Listening: who will connect is not known yet.
            return if self.remote_ports.is_empty() && self.remote_addresses.is_empty() {
                Applies::Yes
            } else {
                Applies::Partly
            };
        };
        if !self.remote_ports.is_empty() && !self.remote_ports.iter().any(|p| p.contains(remote.port())) {
            return Applies::No;
        }
        if !self.remote_addresses.is_empty() && !self.remote_addresses.iter().any(|a| a.contains(*remote.ip())) {
            return Applies::No;
        }
        Applies::Yes
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Applies {
    No,
    /// To some of the connections a listening program may get.
    Partly,
    Yes,
}

/// A program path compared as Windows does: case-insensitively, with the
/// environment variables Windows' own rules use expanded.
pub fn normalize_program(path: &str) -> String {
    let mut text = path.trim().trim_matches('"').replace('/', "\\");
    for (variable, value) in [
        ("%SystemRoot%", "C:\\WINDOWS"),
        ("%windir%", "C:\\WINDOWS"),
        ("%ProgramFiles(x86)%", "C:\\Program Files (x86)"),
        ("%ProgramFiles%", "C:\\Program Files"),
        ("%SystemDrive%", "C:"),
    ] {
        if text.len() >= variable.len() && text[..variable.len()].eq_ignore_ascii_case(variable) {
            text = format!("{value}{}", &text[variable.len()..]);
        }
    }
    text.to_ascii_lowercase()
}

/// Whether two program paths name the same program.
pub fn same_program(a: &str, b: &str) -> bool {
    normalize_program(a) == normalize_program(b)
}

/// The firewall's settings (Windows' `StandardProfile`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub enabled: bool,
    pub default_inbound: Action,
    pub default_outbound: Action,
    /// Block every incoming connection, the allowed programs' too.
    pub block_all_inbound: bool,
    /// Ask the user when a program with no rule first listens.
    pub notify: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            default_inbound: Action::Block,
            default_outbound: Action::Allow,
            block_all_inbound: false,
            notify: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    pub settings: Settings,
    pub rules: Vec<Rule>,
}

/// A connection, or a program starting to listen (`remote` none).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request<'a> {
    /// The program's full path.
    pub program: &'a str,
    pub direction: Direction,
    pub transport: Transport,
    /// The local address and port (port 0: not known yet).
    pub local: SocketAddrV4,
    pub remote: Option<SocketAddrV4>,
}

impl Request<'_> {
    /// Whether the traffic stays on this computer (127.0.0.0/8).
    pub fn is_loopback(&self) -> bool {
        match self.remote {
            Some(remote) => remote.ip().is_loopback(),
            None => self.local.ip().is_loopback(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Block,
    /// No rule says: the user is to be asked (until then, blocked).
    Ask,
}

impl Policy {
    /// The rules for `program` in `direction`.
    pub fn rules_for<'a>(&'a self, program: &'a str, direction: Direction) -> impl Iterator<Item = &'a Rule> + 'a {
        self.rules.iter().filter(move |r| r.direction == direction && r.program.as_deref().is_some_and(|p| same_program(p, program)))
    }

    /// A rule id not used yet.
    pub fn new_id(&self) -> String {
        (1..)
            .map(|n| format!("{{OTW-{n:04}}}"))
            .find(|id| !self.rules.iter().any(|r| r.id.eq_ignore_ascii_case(id)))
            .expect("a free id")
    }
}

/// What happens to `request` under `policy`. Traffic on this computer is
/// always allowed; a matching Block rule wins over a matching Allow rule;
/// with no rule, the default action for the direction (inbound, with
/// notifications on: ask).
pub fn decide(policy: &Policy, request: &Request<'_>) -> Decision {
    let settings = &policy.settings;
    if !settings.enabled || request.is_loopback() {
        return Decision::Allow;
    }
    if request.direction == Direction::In && settings.block_all_inbound {
        return Decision::Block;
    }
    let (mut allow, mut block, mut partly) = (false, false, false);
    for rule in &policy.rules {
        match (rule.applies(request), rule.action) {
            (Applies::Yes, Action::Allow) => allow = true,
            (Applies::Yes, Action::Block) => block = true,
            (Applies::Partly, _) => partly = true,
            (Applies::No, _) => {}
        }
    }
    if block {
        return Decision::Block;
    }
    // A listening program with rules for some of its connections listens;
    // each connection is decided when it comes.
    if allow || partly {
        return Decision::Allow;
    }
    match request.direction {
        Direction::Out => match settings.default_outbound {
            Action::Allow => Decision::Allow,
            Action::Block => Decision::Block,
        },
        Direction::In => match settings.default_inbound {
            Action::Allow => Decision::Allow,
            Action::Block if settings.notify => Decision::Ask,
            Action::Block => Decision::Block,
        },
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    const APP: &str = "C:\\Program Files\\Server\\server.exe";

    fn addr(text: &str) -> SocketAddrV4 {
        text.parse().unwrap()
    }

    fn inbound<'a>(program: &'a str, local: &str, remote: Option<&str>) -> Request<'a> {
        Request { program, direction: Direction::In, transport: Transport::Tcp, local: addr(local), remote: remote.map(addr) }
    }

    fn outbound<'a>(program: &'a str, remote: &str) -> Request<'a> {
        Request { program, direction: Direction::Out, transport: Transport::Tcp, local: addr("0.0.0.0:0"), remote: Some(addr(remote)) }
    }

    fn policy(rules: Vec<Rule>) -> Policy {
        Policy { settings: Settings::default(), rules }
    }

    #[test]
    fn defaults_block_inbound_by_asking_and_allow_outbound() {
        let policy = Policy::default();
        assert!(policy.settings.enabled);
        assert_eq!(decide(&policy, &inbound(APP, "0.0.0.0:80", None)), Decision::Ask);
        assert_eq!(decide(&policy, &inbound(APP, "0.0.0.0:80", Some("10.0.0.5:4000"))), Decision::Ask);
        assert_eq!(decide(&policy, &outbound(APP, "93.184.216.34:80")), Decision::Allow);
    }

    #[test]
    fn without_notifications_inbound_is_blocked_quietly() {
        let mut policy = Policy::default();
        policy.settings.notify = false;
        assert_eq!(decide(&policy, &inbound(APP, "0.0.0.0:80", None)), Decision::Block);
        policy.settings.default_inbound = Action::Allow;
        assert_eq!(decide(&policy, &inbound(APP, "0.0.0.0:80", None)), Decision::Allow);
    }

    #[test]
    fn default_outbound_block_is_honoured() {
        let mut policy = Policy::default();
        policy.settings.default_outbound = Action::Block;
        assert_eq!(decide(&policy, &outbound(APP, "1.1.1.1:53")), Decision::Block);
    }

    #[test]
    fn loopback_is_always_allowed() {
        let mut policy = policy(vec![Rule { program: None, ..Rule::for_program("1", "all", "", Direction::Out, Action::Block) }]);
        policy.settings.block_all_inbound = true;
        policy.settings.default_outbound = Action::Block;
        assert_eq!(decide(&policy, &outbound(APP, "127.0.0.1:80")), Decision::Allow);
        assert_eq!(decide(&policy, &outbound(APP, "127.10.20.30:80")), Decision::Allow);
        assert_eq!(decide(&policy, &inbound(APP, "127.0.0.1:80", None)), Decision::Allow);
        assert_eq!(decide(&policy, &inbound(APP, "0.0.0.0:80", Some("127.0.0.1:5000"))), Decision::Allow);
        assert_eq!(decide(&policy, &outbound(APP, "128.0.0.1:80")), Decision::Block);
    }

    #[test]
    fn a_disabled_firewall_allows_everything() {
        let mut policy = policy(vec![Rule::for_program("1", "x", APP, Direction::Out, Action::Block)]);
        policy.settings.enabled = false;
        policy.settings.block_all_inbound = true;
        assert_eq!(decide(&policy, &outbound(APP, "1.2.3.4:80")), Decision::Allow);
        assert_eq!(decide(&policy, &inbound(APP, "0.0.0.0:80", None)), Decision::Allow);
    }

    #[test]
    fn program_rules_match_case_insensitively() {
        let policy = policy(vec![Rule::for_program("1", "srv", "c:\\program files\\SERVER\\Server.EXE", Direction::In, Action::Allow)]);
        assert_eq!(decide(&policy, &inbound(APP, "0.0.0.0:80", None)), Decision::Allow);
        assert_eq!(decide(&policy, &inbound("C:\\OTHER.EXE", "0.0.0.0:80", None)), Decision::Ask);
        assert!(same_program("%ProgramFiles%\\Server\\server.exe", APP));
        assert!(same_program("\"C:/Program Files/Server/server.exe\"", APP));
        assert!(same_program("%SystemRoot%\\notepad.exe", "C:\\WINDOWS\\NOTEPAD.EXE"));
    }

    #[test]
    fn a_rule_without_a_program_is_for_every_program() {
        let mut rule = Rule::for_program("1", "web", "", Direction::In, Action::Allow);
        rule.program = None;
        rule.local_ports = vec![Ports::single(80)];
        let policy = policy(vec![rule]);
        assert_eq!(decide(&policy, &inbound(APP, "0.0.0.0:80", None)), Decision::Allow);
        assert_eq!(decide(&policy, &inbound("C:\\B.EXE", "0.0.0.0:80", None)), Decision::Allow);
        assert_eq!(decide(&policy, &inbound("C:\\B.EXE", "0.0.0.0:81", None)), Decision::Ask);
    }

    #[test]
    fn block_wins_over_allow() {
        let policy = policy(vec![
            Rule::for_program("1", "allow", APP, Direction::In, Action::Allow),
            Rule::for_program("2", "block", APP, Direction::In, Action::Block),
        ]);
        assert_eq!(decide(&policy, &inbound(APP, "0.0.0.0:80", None)), Decision::Block);
        let mut reversed = policy.clone();
        reversed.rules.reverse();
        assert_eq!(decide(&reversed, &inbound(APP, "0.0.0.0:80", None)), Decision::Block);
    }

    #[test]
    fn block_all_inbound_overrides_allow_rules_but_not_outbound() {
        let mut policy = policy(vec![Rule::for_program("1", "allow", APP, Direction::In, Action::Allow)]);
        policy.settings.block_all_inbound = true;
        assert_eq!(decide(&policy, &inbound(APP, "0.0.0.0:80", None)), Decision::Block);
        assert_eq!(decide(&policy, &outbound(APP, "1.2.3.4:80")), Decision::Allow);
    }

    #[test]
    fn disabled_rules_and_other_directions_do_not_count() {
        let mut rule = Rule::for_program("1", "x", APP, Direction::Out, Action::Block);
        assert_eq!(decide(&policy(vec![rule.clone()]), &inbound(APP, "0.0.0.0:80", None)), Decision::Ask);
        assert_eq!(decide(&policy(vec![rule.clone()]), &outbound(APP, "1.2.3.4:80")), Decision::Block);
        rule.enabled = false;
        assert_eq!(decide(&policy(vec![rule]), &outbound(APP, "1.2.3.4:80")), Decision::Allow);
    }

    #[test]
    fn protocols_ports_and_ranges_narrow_rules() {
        let mut rule = Rule::for_program("1", "x", APP, Direction::Out, Action::Block);
        rule.protocol = Protocol::Udp;
        rule.remote_ports = vec![Ports::single(53), Ports::Range(6000, 6010)];
        let policy = policy(vec![rule]);
        let mut request = outbound(APP, "8.8.8.8:53");
        assert_eq!(decide(&policy, &request), Decision::Allow, "TCP is not covered");
        request.transport = Transport::Udp;
        assert_eq!(decide(&policy, &request), Decision::Block);
        request.remote = Some(addr("8.8.8.8:6005"));
        assert_eq!(decide(&policy, &request), Decision::Block);
        request.remote = Some(addr("8.8.8.8:6011"));
        assert_eq!(decide(&policy, &request), Decision::Allow);
        let mut keyword = Rule::for_program("2", "rpc", APP, Direction::Out, Action::Block);
        keyword.remote_ports = vec![Ports::Keyword("RPC".into())];
        keyword.protocol = Protocol::Other(1);
        assert_eq!(decide(&Policy { rules: vec![keyword], ..Policy::default() }, &request), Decision::Allow);
    }

    #[test]
    fn remote_addresses_match_singles_subnets_and_ranges() {
        let mut rule = Rule::for_program("1", "x", APP, Direction::Out, Action::Block);
        rule.remote_addresses = vec![
            Addresses::Single("1.2.3.4".parse().unwrap()),
            Addresses::Subnet("10.0.0.0".parse().unwrap(), 8),
            Addresses::Range("192.168.1.10".parse().unwrap(), "192.168.1.20".parse().unwrap()),
            Addresses::Keyword("LocalSubnet".into()),
        ];
        let policy = policy(vec![rule]);
        for (remote, decision) in [
            ("1.2.3.4:80", Decision::Block),
            ("1.2.3.5:80", Decision::Allow),
            ("10.200.3.4:80", Decision::Block),
            ("11.0.0.1:80", Decision::Allow),
            ("192.168.1.15:80", Decision::Block),
            ("192.168.1.21:80", Decision::Allow),
        ] {
            assert_eq!(decide(&policy, &outbound(APP, remote)), decision, "{remote}");
        }
    }

    #[test]
    fn listening_with_rules_for_some_remotes_listens_and_decides_each_connection() {
        let mut rule = Rule::for_program("1", "lan only", APP, Direction::In, Action::Block);
        rule.remote_addresses = vec![Addresses::Subnet("10.0.0.0".parse().unwrap(), 8)];
        let policy = policy(vec![rule]);
        assert_eq!(decide(&policy, &inbound(APP, "0.0.0.0:80", None)), Decision::Allow);
        assert_eq!(decide(&policy, &inbound(APP, "0.0.0.0:80", Some("10.1.1.1:999"))), Decision::Block);
        assert_eq!(decide(&policy, &inbound(APP, "0.0.0.0:80", Some("8.8.8.8:999"))), Decision::Ask);
    }

    #[test]
    fn local_ports_narrow_inbound_rules() {
        let mut rule = Rule::for_program("1", "web", APP, Direction::In, Action::Allow);
        rule.local_ports = vec![Ports::Range(8000, 8080)];
        let policy = policy(vec![rule]);
        assert_eq!(decide(&policy, &inbound(APP, "0.0.0.0:8080", None)), Decision::Allow);
        assert_eq!(decide(&policy, &inbound(APP, "0.0.0.0:9000", None)), Decision::Ask);
    }

    #[test]
    fn masks_and_prefixes_convert() {
        assert_eq!(subnet_mask(24), 0xFFFF_FF00);
        assert_eq!(subnet_mask(0), 0);
        assert_eq!(subnet_mask(32), u32::MAX);
        assert_eq!(mask_prefix(0xFFFF_0000), Some(16));
        assert_eq!(mask_prefix(0xFF00_FF00), None);
    }

    #[test]
    fn new_ids_are_unused() {
        let mut policy = Policy::default();
        let first = policy.new_id();
        policy.rules.push(Rule::for_program(&first, "a", APP, Direction::In, Action::Allow));
        assert_ne!(policy.new_id(), first);
    }
}
