//! TCP/IP: smoltcp over the network card, its address from DHCP (or as
//! Settings set it by hand), names from the name servers DHCP names (or
//! those chosen). Connections to the machine itself
//! (127.0.0.0/8) never reach the card: they are pipes in memory.
//!
//! A task polls the stack every millisecond; every socket operation polls
//! it too. Nothing here waits for the network except `resolve`.

use alloc::collections::{BTreeMap, VecDeque};
use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};

use otw_vm::platform::net_demux::{self, Inbox, Received};
use otw_vm::platform::netcard::{self, CardConfig, CardStatus, InformStep, Informer};
use otw_vm::platform::{NetError, NetFilter as Filter, Network, SocketId};
use otw_vm::win32::firewall::frames::FrameFilter;
use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::{dhcpv4, dns, tcp, udp, Socket};
use smoltcp::time::Instant;
use smoltcp::wire::{DhcpOption, EthernetAddress, HardwareAddress, IpAddress, IpCidr, IpEndpoint, IpListenEndpoint, Ipv4Cidr};

use crate::card_snapshot::Snapshot;
use crate::dhcp_hold::DhcpHold;
use crate::sync::SpinLock;
use crate::net_stats::PollStats;
use crate::nic::Nic;
use crate::tcp_window::{Connection, ReceiveWindows};
use crate::{apic, sched};

const TCP_RECEIVE: usize = 256 * 1024;
const TCP_SEND: usize = 64 * 1024;
const LOOPBACK_LIMIT: usize = 256 * 1024;
/// How many connections from other computers a listener has on the way
/// at once (being made, or made and not taken yet).
const BACKLOG: usize = 8;

struct Card {
    nic: Box<dyn Nic>,
    /// The firewall's part here (`FrameFilter`): connection requests it
    /// turns down are dropped before TCP/IP sees them.
    filter: FrameFilter,
    /// Where it is on the PCI bus (`nic::place`).
    place: alloc::string::String,
    /// The receive window smoltcp last advertised on each connection:
    /// data past it is dropped before smoltcp sees it, as smoltcp 0.12
    /// panics on it (#1755).
    windows: ReceiveWindows,
    /// ICMP port unreachables of our datagrams that came, not yet given
    /// to their sockets (`net_demux::port_unreachable`: from, to).
    reports: Vec<(SocketAddrV4, SocketAddrV4)>,
    /// Frames taken from the card, and times receiving stopped for want
    /// of room to send, since the last poll (`net_stats`, #1757).
    taken: u64,
    send_full: u64,
}

struct Rx(Vec<u8>);
struct Tx<'a>(&'a mut dyn Nic, &'a FrameFilter, &'a mut ReceiveWindows);

impl RxToken for Rx {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}

impl TxToken for Tx<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, length: usize, f: F) -> R {
        let mut frame = alloc::vec![0u8; length];
        let result = f(&mut frame);
        // What smoltcp sent is what it reckons with, sent out or not.
        self.2.sent(&frame);
        // The firewall's stealth: no "port unreachable" goes out.
        if self.1.sends(&frame) {
            self.0.send(&frame);
        }
        result
    }
}

impl Device for Card {
    type RxToken<'a> = Rx;
    type TxToken<'a> = Tx<'a>;

    fn receive(&mut self, _: Instant) -> Option<(Rx, Tx<'_>)> {
        if !self.nic.can_send() {
            self.send_full += 1;
            return None;
        }
        let frame = loop {
            let frame = self.nic.receive()?;
            self.taken += 1;
            if !self.filter.admits(&frame) || !self.windows.admits(&frame) {
                continue;
            }
            // A datagram of ours found no one (smoltcp tells no UDP socket,
            // #1697): kept for its socket, and the frames behind it wait for
            // the next round, the datagrams before it given to the sockets
            // first (`Stack::exchange`), as they came.
            if let Some(report) = net_demux::port_unreachable(&frame) {
                self.reports.push(report);
                return None;
            }
            break frame;
        };
        Some((Rx(frame), Tx(&mut *self.nic, &self.filter, &mut self.windows)))
    }

    fn transmit(&mut self, _: Instant) -> Option<Tx<'_>> {
        self.nic.can_send().then(|| Tx(&mut *self.nic, &self.filter, &mut self.windows))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ethernet;
        caps.max_transmission_unit = 1514;
        caps
    }
}

/// One direction of a connection to the machine itself.
#[derive(Default)]
struct Pipe {
    data: VecDeque<u8>,
    closed: bool,
    /// The connection was reset (an abortive close): reads fail.
    reset: bool,
}

/// A connection to the machine itself: what it reads, what it writes.
struct LocalStream {
    incoming: Arc<SpinLock<Pipe>>,
    outgoing: Arc<SpinLock<Pipe>>,
    local: SocketAddr,
    peer: SocketAddr,
}

enum Entry {
    Tcp { handle: SocketHandle, peer: SocketAddr },
    Local(LocalStream),
    /// Listening at `at` (its port chosen): connections from the machine
    /// itself (`pending`) and, unless it listens on 127.0.0.0/8 only, from
    /// other computers (made ones in `made`: the port's stack sockets wait
    /// for them, `tcp_waiting`), with the firewall's `filter` for those.
    /// Several may listen on one port (#1699), each connection going to
    /// the one Windows would give it to (`net_demux::receiver`).
    Listener { at: SocketAddrV4, pending: VecDeque<(LocalStream, SocketAddr)>, made: VecDeque<(SocketHandle, SocketAddr)>, filter: Option<Filter> },
    /// A datagram socket bound to `at` (its port chosen): its datagrams
    /// from the machine itself and from other computers (through its
    /// port's stack socket, `udp_ports`) and its reports, as they came.
    Udp { at: SocketAddrV4, peer: Option<SocketAddr>, inbox: Inbox },
}

struct Stack {
    card: Card,
    iface: Interface,
    sockets: SocketSet<'static>,
    /// The DHCP client: among the stack's sockets while it may ask for a
    /// lease, else parked beside them (`dhcp_parked`; exactly one is set).
    dhcp: Option<SocketHandle>,
    dhcp_parked: Option<Box<dhcpv4::Socket<'static>>>,
    /// Whether it may ask yet: not before the saved settings are applied,
    /// and never for a card set by hand (#41).
    hold: DhcpHold,
    dns: SocketHandle,
    address: Option<Ipv4Addr>,
    /// How the addresses are set (Settings), and what is in use.
    config: CardConfig,
    prefix: u8,
    gateway: Option<Ipv4Addr>,
    dns_servers: Vec<Ipv4Addr>,
    /// What DHCP last gave: its name servers and its server.
    dhcp_dns: Vec<Ipv4Addr>,
    dhcp_server: Option<Ipv4Addr>,
    /// The lease's domain name (option 15) and WPAD's script address
    /// (option 252, #528).
    dhcp_domain: Option<alloc::string::String>,
    wpad: Option<alloc::string::String>,
    /// Every option of the server's last answer (the lease's ACK, or the
    /// ACK to a DHCPINFORM), as sent: what DhcpRequestParams gives (#637).
    dhcp_options: Vec<(u8, Vec<u8>)>,
    /// With an address set by hand: when to ask the network's options
    /// with a DHCPINFORM (#638), and the socket on port 68 waiting for the
    /// answer.
    informer: Informer,
    inform_socket: Option<SocketHandle>,
    /// The computer's name, for DHCP's host name option.
    host_name: Option<alloc::string::String>,
    entries: BTreeMap<SocketId, Entry>,
    next_id: SocketId,
    next_port: u16,
    /// Streams closed by the program, kept until they finish closing.
    closing: Vec<SocketHandle>,
    reported: u64,
    /// Each port's one stack socket for datagrams from other computers,
    /// while a socket of the port takes them (bound to other than
    /// 127.0.0.0/8): the stack gives each datagram to its socket
    /// (`receive_datagrams`), whichever sockets share the port.
    udp_ports: BTreeMap<u16, SocketHandle>,
    /// Each port's stack sockets listening for connections from other
    /// computers, while a listener of the port takes them (one set,
    /// whichever listeners share the port: `take_connections` gives each
    /// connection made to its listener).
    tcp_waiting: BTreeMap<u16, Vec<SocketHandle>>,
    /// How often the card is polled and what each poll finds (#1757).
    stats: PollStats,
}

static STACK: SpinLock<Option<Stack>> = SpinLock::new(None);
/// The card's status as the network task last read it, for readers that
/// must not wait for the card (#1778).
static CARD: SpinLock<Snapshot<Option<CardStatus>>> = SpinLock::new(Snapshot::new());
/// The stack is made (it is never taken down).
static STARTED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

fn now() -> Instant {
    Instant::from_micros(apic::now_us() as i64)
}

fn is_local(ip: IpAddr) -> bool {
    ip.is_loopback()
}

impl Stack {
    /// The stack's rounds with the card: each datagram that came is given
    /// to its socket, and each report behind the datagrams that came
    /// before it (a round ends at a report, `Card::receive`).
    fn exchange(&mut self) {
        for _ in 0..16 {
            self.iface.poll(now(), &mut self.card, &mut self.sockets);
            self.receive_datagrams();
            if self.card.reports.is_empty() {
                break;
            }
            for (from, to) in core::mem::take(&mut self.card.reports) {
                self.report(from, SocketAddr::V4(to));
            }
        }
        let (taken, send_full) = (core::mem::take(&mut self.card.taken), core::mem::take(&mut self.card.send_full));
        self.stats.polled(apic::now_us(), taken, send_full);
    }

    /// The datagrams the ports' stack sockets got, each to the socket of
    /// its port Windows would give it to (`net_demux::receiver`); dropped
    /// when there is none (bound to another address) or it has no room.
    fn receive_datagrams(&mut self) {
        let own = self.local_ip();
        for (&port, &handle) in &self.udp_ports {
            let socket = self.sockets.get_mut::<udp::Socket>(handle);
            while let Ok((data, meta)) = socket.recv() {
                let to = match meta.local_address {
                    Some(IpAddress::Ipv4(ip)) => ip,
                    None => own,
                };
                let sockets = self.entries.iter().filter_map(|(&id, entry)| match entry {
                    Entry::Udp { at, .. } => Some((id, *at)),
                    _ => None,
                });
                if let Some(Entry::Udp { inbox, .. }) = net_demux::receiver(sockets, SocketAddrV4::new(to, port)).and_then(|id| self.entries.get_mut(&id)) {
                    inbox.datagram(data, from_endpoint(meta.endpoint));
                }
            }
        }
    }

    /// A report of a datagram from `from` to `to`, for the socket a
    /// datagram to `from` would go to (Windows' choice of a shared port's
    /// socket, whichever sent it: `bind1246.c sp1699`).
    fn report(&mut self, from: SocketAddrV4, to: SocketAddr) {
        let sockets = self.entries.iter().filter_map(|(&id, entry)| match entry {
            Entry::Udp { at, .. } => Some((id, *at)),
            _ => None,
        });
        if let Some(Entry::Udp { inbox, .. }) = net_demux::receiver(sockets, from).and_then(|id| self.entries.get_mut(&id)) {
            inbox.unreachable(to);
        }
    }

    /// The stack socket of `port` for datagrams from other computers.
    fn open_udp_port(&mut self, port: u16) -> Result<SocketHandle, NetError> {
        if let Some(&handle) = self.udp_ports.get(&port) {
            return Ok(handle);
        }
        let mut socket = udp::Socket::new(
            udp::PacketBuffer::new(alloc::vec![udp::PacketMetadata::EMPTY; 64], alloc::vec![0; 64 * 1024]),
            udp::PacketBuffer::new(alloc::vec![udp::PacketMetadata::EMPTY; 64], alloc::vec![0; 64 * 1024]),
        );
        socket.bind(IpListenEndpoint { addr: None, port }).map_err(|_| NetError::AddrInUse)?;
        let handle = self.sockets.add(socket);
        self.udp_ports.insert(port, handle);
        Ok(handle)
    }

    /// The stack socket of `port` goes once no socket of the port takes
    /// datagrams from other computers.
    fn close_udp_port(&mut self, port: u16) {
        let used = self.entries.values().any(|entry| matches!(entry, Entry::Udp { at, .. } if at.port() == port && !is_local(IpAddr::V4(*at.ip()))));
        if !used {
            if let Some(handle) = self.udp_ports.remove(&port) {
                self.sockets.remove(handle);
            }
        }
    }

    /// A port no socket of the kind has (`udp`: datagram sockets, else
    /// listeners), for a bind of port 0.
    fn free_port(&mut self, udp: bool) -> u16 {
        for _ in 0..16384 {
            let port = self.ephemeral();
            let used = self.entries.values().any(|entry| match entry {
                Entry::Udp { at, .. } => udp && at.port() == port,
                Entry::Listener { at, .. } => !udp && at.port() == port,
                _ => false,
            });
            if !used {
                return port;
            }
        }
        self.ephemeral()
    }

    fn poll(&mut self) {
        self.exchange();
        let polled = self.dhcp.and_then(|handle| self.sockets.get_mut::<dhcpv4::Socket>(handle).poll());
        let event = match polled {
            Some(dhcpv4::Event::Configured(config)) => {
                // The options past smoltcp's own, from the packet it kept.
                let mut options: Vec<(u8, Vec<u8>)> = Vec::new();
                if let Some(packet) = &config.packet {
                    for option in packet.options() {
                        match options.iter_mut().find(|(code, _)| *code == option.kind) {
                            Some((_, data)) => data.extend_from_slice(option.data),
                            None => options.push((option.kind, option.data.to_vec())),
                        }
                    }
                }
                options.retain(|(code, _)| *code != 53);
                Some(Some((config.address, config.router, config.dns_servers.iter().copied().collect::<Vec<_>>(), config.server.identifier, options)))
            }
            Some(dhcpv4::Event::Deconfigured) => Some(None),
            None => None,
        };
        // A lease counts only while the addresses come from DHCP.
        match event.filter(|_| self.config.dhcp) {
            Some(Some((address, router, dns_servers, server, options))) => {
                let (domain, wpad) = Self::named_options(&options);
                self.dhcp_options = options;
                // Renewals come here too (the packet is kept): said once.
                let renewed = self.address == Some(address.address()) && self.dhcp_dns == dns_servers && self.dhcp_domain == domain && self.wpad == wpad;
                self.dhcp_dns = dns_servers.clone();
                self.dhcp_server = Some(server);
                if wpad != self.wpad {
                    crate::log!("OTW kernel: network: DHCP's proxy auto-config script (option 252): {:?}", wpad);
                }
                self.dhcp_domain = domain;
                self.wpad = wpad;
                self.set_addresses(Some(address), router);
                self.use_name_servers();
                if !renewed {
                    crate::nic::note(
                        alloc::format!(
                            "network address {} (router {:?}, name servers {:?}, domain {:?})",
                            address, router, self.dns_servers, self.dhcp_domain
                        ),
                        0,
                    );
                }
            }
            Some(None) => {
                self.set_addresses(None, None);
                self.dhcp_server = None;
                self.forget_options();
            }
            None => {}
        }
        self.inform();
        if self.address.is_none() && apic::now_us() / 5_000_000 != self.reported {
            self.reported = apic::now_us() / 5_000_000;
            let (received, sent) = self.card.nic.counters();
            let link = if self.card.nic.link_up() { "link up" } else { "no link" };
            crate::nic::note(alloc::format!("network: no address yet ({link}, {received} frames received, {sent} sent)"), "network: no address yet".len());
        }
        self.take_connections();
        // Closed streams the program let go of.
        let sockets = &mut self.sockets;
        self.closing.retain(|&handle| {
            if sockets.get::<tcp::Socket>(handle).state() == tcp::State::Closed {
                sockets.remove(handle);
                false
            } else {
                true
            }
        });
        self.forget_windows();
    }

    /// Forget the receive windows of connections smoltcp no longer has
    /// (#1755); looked at only when more are known than it has streams.
    fn forget_windows(&mut self) {
        let streams = self.sockets.iter().filter(|(_, s)| matches!(s, Socket::Tcp(_))).count();
        if self.card.windows.len() <= streams {
            return;
        }
        let live: Vec<Connection> = self
            .sockets
            .iter()
            .filter_map(|(_, socket)| match socket {
                Socket::Tcp(s) => Some((s.local_endpoint()?, s.remote_endpoint()?)),
                _ => None,
            })
            .map(|(local, remote)| {
                let (IpAddress::Ipv4(here), IpAddress::Ipv4(there)) = (local.addr, remote.addr);
                (u32::from(here), local.port, u32::from(there), remote.port)
            })
            .collect();
        self.card.windows.retain(|c| live.contains(c));
    }

    /// The domain name (15) and WPAD's script (252) among a server's
    /// options.
    fn named_options(options: &[(u8, Vec<u8>)]) -> (Option<alloc::string::String>, Option<alloc::string::String>) {
        let find = |code: u8| options.iter().find(|(c, _)| *c == code).map(|(_, data)| data.as_slice());
        (find(netcard::OPTION_DOMAIN_NAME).and_then(netcard::dhcp_text), find(netcard::OPTION_WPAD).and_then(netcard::dhcp_wpad))
    }

    /// The options a server gave go (another network, another way of
    /// setting the address).
    fn forget_options(&mut self) {
        self.dhcp_domain = None;
        self.wpad = None;
        self.dhcp_options.clear();
    }

    /// With an address set by hand, the network's options by DHCPINFORM
    /// (#638): sent once the saved settings are applied and the cable is
    /// in, again on another address, router or link, retried while
    /// unanswered; the ACK's options are kept as a lease's are.
    fn inform(&mut self) {
        let network = match self.address {
            Some(address) if !self.config.dhcp && self.hold.settings_known() && self.card.nic.link_up() => Some((address, self.gateway)),
            _ => None,
        };
        let seed = (apic::now_us() ^ crate::arch::rdtsc()) as u32;
        match self.informer.step(apic::now_us(), network, seed) {
            InformStep::Wait => {}
            InformStep::Forget => {
                self.close_inform();
                if !self.config.dhcp {
                    self.forget_options();
                }
            }
            InformStep::GiveUp => {
                self.close_inform();
                crate::log!("OTW kernel: network: no answer to DHCPINFORM (the network's options stay unknown)");
            }
            InformStep::Send(xid) => {
                let Some((address, _)) = network else { return };
                let handle = match self.inform_socket {
                    Some(handle) => handle,
                    None => {
                        let mut socket = udp::Socket::new(
                            udp::PacketBuffer::new(alloc::vec![udp::PacketMetadata::EMPTY; 4], alloc::vec![0; 4 * 1536]),
                            udp::PacketBuffer::new(alloc::vec![udp::PacketMetadata::EMPTY; 2], alloc::vec![0; 2 * 1536]),
                        );
                        if socket.bind(netcard::DHCP_CLIENT_PORT).is_err() {
                            return;
                        }
                        let handle = self.sockets.add(socket);
                        self.inform_socket = Some(handle);
                        handle
                    }
                };
                let packet = netcard::inform_packet(self.card.nic.mac(), address, xid, self.host_name.as_deref());
                let to = IpEndpoint::new(IpAddress::Ipv4(Ipv4Addr::BROADCAST), netcard::DHCP_SERVER_PORT);
                let sent = self.sockets.get_mut::<udp::Socket>(handle).send_slice(&packet, to).is_ok();
                crate::log!("OTW kernel: network: DHCPINFORM from {} (xid {:#010x}){}", address, xid, if sent { "" } else { ": not sent" });
            }
        }
        // Its answer.
        let (Some(xid), Some(handle)) = (self.informer.waiting(), self.inform_socket) else { return };
        let mac = self.card.nic.mac();
        loop {
            let (options, from) = {
                let socket = self.sockets.get_mut::<udp::Socket>(handle);
                let Ok((data, meta)) = socket.recv() else { return };
                (netcard::inform_ack(data, xid, mac), meta.endpoint.addr)
            };
            let Some(options) = options else { continue };
            let (domain, wpad) = Self::named_options(&options);
            crate::log!(
                "OTW kernel: network: DHCPACK to DHCPINFORM from {} (options {:?}; domain {:?}, proxy auto-config script (option 252) {:?})",
                from,
                options.iter().map(|(code, _)| *code).collect::<Vec<_>>(),
                domain,
                wpad
            );
            self.dhcp_domain = domain;
            self.wpad = wpad;
            self.dhcp_options = options;
            self.informer.answered();
            self.close_inform();
            return;
        }
    }

    /// The DHCPINFORM's socket goes.
    fn close_inform(&mut self) {
        if let Some(handle) = self.inform_socket.take() {
            self.sockets.remove(handle);
        }
    }

    /// The DHCP client, wherever it is.
    fn dhcp_socket(&mut self) -> &mut dhcpv4::Socket<'static> {
        match (self.dhcp, self.dhcp_parked.as_deref_mut()) {
            (Some(handle), _) => self.sockets.get_mut::<dhcpv4::Socket>(handle),
            (None, Some(socket)) => socket,
            (None, None) => unreachable!("the DHCP client is in the sockets or parked"),
        }
    }

    /// Let the DHCP client ask for a lease, or park it, as `hold` says: a
    /// parked client sends nothing.
    fn sync_dhcp(&mut self) {
        if self.hold.runs() {
            if let Some(mut socket) = self.dhcp_parked.take() {
                // It asks afresh.
                socket.reset();
                self.dhcp = Some(self.sockets.add(*socket));
                crate::nic::note("network: asking DHCP for an address".into(), 0);
            }
        } else if let Some(handle) = self.dhcp.take() {
            if let Socket::Dhcpv4(socket) = self.sockets.remove(handle) {
                self.dhcp_parked = Some(Box::new(socket));
            }
        }
    }

    /// The card's address (and prefix) and the default route.
    fn set_addresses(&mut self, address: Option<Ipv4Cidr>, router: Option<Ipv4Addr>) {
        self.iface.update_ip_addrs(|addrs| {
            addrs.clear();
            if let Some(address) = address {
                let _ = addrs.push(IpCidr::Ipv4(address));
            }
        });
        match router.filter(|_| address.is_some()) {
            Some(router) => {
                let _ = self.iface.routes_mut().add_default_ipv4_route(router);
            }
            None => {
                self.iface.routes_mut().remove_default_ipv4_route();
            }
        }
        self.address = address.map(|a| a.address());
        self.prefix = address.map_or(0, |a| a.prefix_len());
        self.gateway = router.filter(|_| address.is_some());
    }

    /// The name servers chosen, else DHCP's.
    fn use_name_servers(&mut self) {
        self.dns_servers = if self.config.dns.is_empty() { self.dhcp_dns.clone() } else { self.config.dns.clone() };
        let servers: Vec<IpAddress> = self.dns_servers.iter().map(|s| IpAddress::Ipv4(*s)).collect();
        self.sockets.get_mut::<dns::Socket>(self.dns).update_servers(&servers);
    }

    /// Settings' configuration, at once.
    fn configure(&mut self, config: &CardConfig) {
        let was_dhcp = self.config.dhcp;
        self.config = config.clone();
        if config.dhcp != was_dhcp {
            // The lease's options, or those a DHCPINFORM learnt, were for
            // the other way.
            self.forget_options();
        }
        self.hold.set_automatic(config.dhcp);
        if config.dhcp {
            if !was_dhcp {
                // Back to DHCP: the address by hand goes, and a new lease
                // is asked for (`sync_dhcp` starts the client afresh).
                self.set_addresses(None, None);
            }
        } else {
            let address = config.address.map(|(ip, prefix)| Ipv4Cidr::new(ip, prefix));
            self.set_addresses(address, config.gateway);
            self.dhcp_server = None;
        }
        self.sync_dhcp();
        self.use_name_servers();
        crate::log!(
            "OTW kernel: network set {} (address {:?}/{}, router {:?}, name servers {:?})",
            if config.dhcp { "by DHCP" } else { "by hand" },
            self.address,
            self.prefix,
            self.gateway,
            self.dns_servers
        );
    }

    fn status(&mut self) -> CardStatus {
        let (received, sent) = self.card.nic.counters();
        CardStatus {
            driver: self.card.nic.name().into(),
            mac: self.card.nic.mac(),
            link: self.card.nic.link_up(),
            speed: None,
            dhcp: self.config.dhcp,
            address: self.address.map(|a| (a, self.prefix)),
            gateway: self.gateway,
            dns: self.dns_servers.clone(),
            dhcp_server: self.dhcp_server,
            dhcp_domain: self.dhcp_domain.clone(),
            wpad: self.wpad.clone(),
            dhcp_options: self.dhcp_options.clone(),
            received,
            sent,
        }
    }

    /// A stack socket listening on `port` for a connection from elsewhere.
    fn listening_socket(&mut self, port: u16) -> Result<SocketHandle, NetError> {
        let mut socket = tcp::Socket::new(
            tcp::SocketBuffer::new(alloc::vec![0; TCP_RECEIVE]),
            tcp::SocketBuffer::new(alloc::vec![0; TCP_SEND]),
        );
        socket.set_nagle_enabled(false);
        socket.listen(port).map_err(|_| NetError::AddrInUse)?;
        Ok(self.sockets.add(socket))
    }

    /// Connections made to the ports' listening stack sockets: each to
    /// the listener of its port Windows would give it to (the one of the
    /// address it came to over the wildcard's, else the first: #1699),
    /// ready to be taken; reset when that one has its backlog full. Each
    /// port listens again in the place of a socket that got one.
    fn take_connections(&mut self) {
        let own = self.local_ip();
        let mut renew = Vec::new();
        let (sockets, entries, closing) = (&mut self.sockets, &mut self.entries, &mut self.closing);
        for (&port, waiting) in self.tcp_waiting.iter_mut() {
            waiting.retain(|&handle| {
                let socket = sockets.get::<tcp::Socket>(handle);
                match socket.state() {
                    tcp::State::Listen | tcp::State::SynReceived => return true,
                    tcp::State::Closed => {
                        sockets.remove(handle);
                    }
                    _ => {
                        let from = socket.remote_endpoint().map(from_endpoint).unwrap_or(SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)));
                        let to = match socket.local_endpoint().map(from_endpoint) {
                            Some(SocketAddr::V4(to)) => to,
                            _ => SocketAddrV4::new(own, port),
                        };
                        let listeners = entries.iter().filter_map(|(&id, entry)| match entry {
                            Entry::Listener { at, .. } if !is_local(IpAddr::V4(*at.ip())) => Some((id, *at)),
                            _ => None,
                        });
                        match net_demux::receiver(listeners, to).and_then(|id| entries.get_mut(&id)) {
                            Some(Entry::Listener { made, .. }) if made.len() < BACKLOG => made.push_back((handle, from)),
                            _ => {
                                sockets.get_mut::<tcp::Socket>(handle).abort();
                                closing.push(handle);
                            }
                        }
                    }
                }
                renew.push(port);
                false
            });
        }
        for port in renew {
            self.refill(port);
        }
    }

    /// Whether a listener takes connections from other computers on
    /// `port` (`room`: one with room in its backlog).
    fn listened(&self, port: u16, room: bool) -> bool {
        self.entries.values().any(|entry| {
            matches!(entry, Entry::Listener { at, made, .. }
                if at.port() == port && !is_local(IpAddr::V4(*at.ip())) && (!room || made.len() < BACKLOG))
        })
    }

    /// `port`'s listening stack sockets: as many as the backlog takes on
    /// the way at once while a listener of it has room; none once no
    /// listener takes connections from other computers (those waiting
    /// refused, reset).
    fn refill(&mut self, port: u16) {
        if !self.listened(port, false) {
            for handle in self.tcp_waiting.remove(&port).unwrap_or_default() {
                self.sockets.get_mut::<tcp::Socket>(handle).abort();
                self.closing.push(handle);
            }
            return;
        }
        if !self.listened(port, true) {
            return;
        }
        while self.tcp_waiting.get(&port).map_or(0, Vec::len) < BACKLOG / 2 {
            match self.listening_socket(port) {
                Ok(handle) => self.tcp_waiting.entry(port).or_default().push(handle),
                Err(_) => break,
            }
        }
    }

    /// The firewall's filter of `port`: the one of the listener a
    /// connection from another computer goes to (the one of this
    /// computer's address, else the first of the wildcard); none listens:
    /// the port is closed to them.
    fn refilter(&mut self, port: u16) {
        let to = SocketAddrV4::new(self.local_ip(), port);
        let listeners = self.entries.iter().filter_map(|(&id, entry)| match entry {
            Entry::Listener { at, .. } if !is_local(IpAddr::V4(*at.ip())) => Some((id, *at)),
            _ => None,
        });
        match net_demux::receiver(listeners, to).and_then(|id| self.entries.get(&id)) {
            Some(Entry::Listener { filter, .. }) => {
                let filter = filter.clone();
                self.card.filter.set_filter(port, filter);
            }
            _ => self.card.filter.closed(port),
        }
    }

    /// Whether a bind of `at` that does not share its port overlaps
    /// another socket of the kind (`udp`: datagram sockets, else
    /// listeners).
    fn taken(&self, at: SocketAddrV4, udp: bool) -> bool {
        self.entries.values().any(|entry| match entry {
            Entry::Udp { at: other, .. } => udp && net_demux::overlap(*other, at),
            Entry::Listener { at: other, .. } => !udp && net_demux::overlap(*other, at),
            _ => false,
        })
    }

    fn add(&mut self, entry: Entry) -> SocketId {
        self.next_id += 1;
        self.entries.insert(self.next_id, entry);
        self.next_id
    }

    fn ephemeral(&mut self) -> u16 {
        self.next_port = if self.next_port >= 65000 { 49152 } else { self.next_port + 1 };
        self.next_port
    }

    fn local_ip(&self) -> Ipv4Addr {
        self.address.unwrap_or(Ipv4Addr::UNSPECIFIED)
    }
}

/// Find the network card and start DHCP; the stack is polled from then on.
pub fn init(devices: &[crate::pci::Device]) -> bool {
    let Some((card, place)) = crate::nic::find(devices) else {
        return false;
    };
    let mac = card.mac();
    let name = card.name();
    let mut card = Card { nic: card, filter: FrameFilter::new(), place, windows: ReceiveWindows::new(), reports: Vec::new(), taken: 0, send_full: 0 };
    let mut config = Config::new(HardwareAddress::Ethernet(EthernetAddress(mac)));
    config.random_seed = apic::now_us() ^ crate::arch::rdtsc();
    let iface = Interface::new(config, &mut card, now());
    let mut sockets = SocketSet::new(Vec::new());
    // DHCP is held until the saved settings are applied (#41): a card set
    // by hand must never ask for a lease.
    let mut dhcp = Box::new(dhcpv4::Socket::new());
    // Ask for the domain name and WPAD's script too (#528), and keep the
    // packet to read them from (a frame's worth).
    dhcp.set_parameter_request_list(netcard::PARAMETER_REQUEST_LIST);
    dhcp.set_receive_packet_buffer(Box::leak(alloc::vec![0u8; 1514].into_boxed_slice()));
    let dns = sockets.add(dns::Socket::new(&[], Vec::new()));
    crate::nic::note(
        alloc::format!("network card ({}) {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", name, mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]),
        0,
    );
    *STACK.lock() = Some(Stack {
        card,
        iface,
        sockets,
        dhcp: None,
        dhcp_parked: Some(dhcp),
        hold: DhcpHold::new(),
        dns,
        address: None,
        config: CardConfig::automatic(),
        prefix: 0,
        gateway: None,
        dns_servers: Vec::new(),
        dhcp_dns: Vec::new(),
        dhcp_server: None,
        dhcp_domain: None,
        wpad: None,
        dhcp_options: Vec::new(),
        informer: Informer::new(),
        inform_socket: None,
        host_name: None,
        entries: BTreeMap::new(),
        next_id: 0,
        next_port: 49152 + (apic::now_us() % 10000) as u16,
        closing: Vec::new(),
        reported: 0,
        udp_ports: BTreeMap::new(),
        tcp_waiting: BTreeMap::new(),
        stats: PollStats::default(),
    });
    STARTED.store(true, core::sync::atomic::Ordering::Release);
    // Woken by the card's interrupt where it has one, else every
    // millisecond (`nic_irq`, #1768).
    sched::spawn(|| loop {
        let _tag = crate::profile::on().then(|| sched::tagged(crate::profile::tag("[network]")));
        let (busy, busy_polls) = match STACK.lock().as_mut() {
            Some(stack) => {
                let before = stack.stats.frames;
                stack.poll();
                stack.card.nic.interrupts_on();
                // The status readers take (`Net::cards`).
                if CARD.lock().due(apic::now_us()) {
                    keep_status(stack);
                }
                (stack.stats.frames > before, stack.stats.busy_polls)
            }
            None => (false, 0),
        };
        // (Frames came: the threads asleep until something happens to a
        // socket look, #2254. The stack's lock is given back by now.)
        if busy {
            tell();
        }
        crate::nic_irq::sleep_after_poll(busy, busy_polls);
    });
    true
}

/// The card's status read now (its registers: may wait, #1778), kept for
/// `Net::cards`.
fn keep_status(stack: &mut Stack) -> CardStatus {
    let status = stack.status();
    CARD.lock().store(Some(status.clone()), apic::now_us());
    status
}

/// Run `f` on the stack, polled before and after.
fn with<T>(f: impl FnOnce(&mut Stack) -> Result<T, NetError>) -> Result<T, NetError> {
    let (result, frames) = {
        let mut guard = STACK.lock();
        let stack = guard.as_mut().ok_or(NetError::Unreachable)?;
        let before = stack.stats.frames;
        stack.poll();
        let result = f(stack);
        stack.poll();
        (result, stack.stats.frames > before)
    };
    // (Frames these polls took, as the network task's, #2254.)
    if frames {
        tell();
    }
    result
}

/// Something happened to a socket (frames came, or a program's call
/// changed what a socket of this computer sees: a send or a receive over
/// loopback, a connect, a close): the threads asleep until then look
/// again (`kobj::socket_activity`, #2254). Never with the stack's lock.
fn tell() {
    otw_vm::win32::kobj::socket_activity();
}

fn endpoint(address: SocketAddr) -> Result<IpEndpoint, NetError> {
    match address {
        SocketAddr::V4(v4) => Ok(IpEndpoint::new(IpAddress::Ipv4(*v4.ip()), v4.port())),
        SocketAddr::V6(_) => Err(NetError::Unreachable),
    }
}

fn from_endpoint(endpoint: IpEndpoint) -> SocketAddr {
    match endpoint.addr {
        IpAddress::Ipv4(ip) => SocketAddr::V4(SocketAddrV4::new(ip, endpoint.port)),
    }
}

/// The network card for Settings' About page: which card and where
/// (PCI ids and place, its version), its hardware address, the link, the
/// address and how it came, the router and the name servers, the frames
/// both ways, and the network's last lines of the log (#1698: what a
/// computer without a serial port shows of its network). None: no card
/// and nothing logged.
pub fn summary() -> Option<alloc::string::String> {
    use core::fmt::Write;
    let notes = crate::nic::notes();
    let mut guard = STACK.lock();
    let mut text = alloc::string::String::new();
    match guard.as_mut() {
        Some(stack) => {
            let m = stack.card.nic.mac();
            let detail = stack.card.nic.detail().map(|d| alloc::format!(", {d}")).unwrap_or_default();
            let _ = writeln!(text, "{} ({}{detail})", stack.card.nic.name(), stack.card.place);
            let _ = writeln!(text, "MAC {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}, {}", m[0], m[1], m[2], m[3], m[4], m[5], if stack.card.nic.link_up() { "link up" } else { "no link" });
            let how = if stack.config.dhcp { "from DHCP" } else { "set by hand" };
            match stack.address {
                Some(address) => {
                    let server = stack.dhcp_server.filter(|_| stack.config.dhcp).map(|s| alloc::format!(", server {s}")).unwrap_or_default();
                    let _ = writeln!(text, "address {address}/{} ({how}{server})", stack.prefix);
                }
                None => text.push_str("no address yet\n"),
            }
            let servers: Vec<alloc::string::String> = stack.dns_servers.iter().map(|s| alloc::format!("{s}")).collect();
            let gateway = stack.gateway.map(|g| alloc::format!("{g}")).unwrap_or_else(|| "none".into());
            let _ = writeln!(text, "router {gateway}, name servers {}", if servers.is_empty() { "none".into() } else { servers.join(", ") });
            let (received, sent) = stack.card.nic.counters();
            let _ = writeln!(text, "frames: {received} received, {sent} sent");
            let _ = write!(text, "{}\n{}", stack.stats.describe(), crate::nic_irq::describe());
            if let Some(more) = stack.card.nic.diagnostics() {
                let _ = write!(text, "\n{more}");
            }
        }
        None if notes.is_empty() => return None,
        None => text.push_str("no network card this kernel drives"),
    }
    drop(guard);
    for note in notes {
        text.push('\n');
        text.push_str(&note);
    }
    Some(text)
}

/// Whether there is a network. (Not by the stack's lock: every
/// `system().network()` asks, the desktop's on each step, #1778.)
pub fn available() -> bool {
    STARTED.load(core::sync::atomic::Ordering::Acquire)
}

pub struct Net;

impl Net {
    /// Start connecting a stream from local port `from_port` (0: one the
    /// stack picks), #1548.
    fn connect_port(&self, to: SocketAddr, from_port: u16) -> Result<SocketId, NetError> {
        with(|stack| {
            if is_local(to.ip()) {
                // A pipe to a listener here.
                let port = if from_port != 0 { from_port } else { stack.ephemeral() };
                let local = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port));
                let SocketAddr::V4(to4) = to else {
                    return Err(NetError::Refused);
                };
                // The listener of the port Windows gives it to (#1699).
                let listeners = stack.entries.iter().filter_map(|(&id, entry)| match entry {
                    Entry::Listener { at, .. } => Some((id, *at)),
                    _ => None,
                });
                let Some(Entry::Listener { pending, .. }) = net_demux::receiver(listeners, to4).and_then(|id| stack.entries.get_mut(&id)) else {
                    return Err(NetError::Refused);
                };
                let (a, b) = (Arc::new(SpinLock::new(Pipe::default())), Arc::new(SpinLock::new(Pipe::default())));
                pending.push_back((LocalStream { incoming: b.clone(), outgoing: a.clone(), local: to, peer: local }, local));
                return Ok(stack.add(Entry::Local(LocalStream { incoming: a, outgoing: b, local, peer: to })));
            }
            // No address yet (DHCP still asking): unreachable at once, as
            // with none on Windows. A blocking connect waits for one in
            // WinSock, without the process's lock (#1706); this ran with
            // it held, and slept up to 10 s here.
            if stack.address.is_none() {
                return Err(NetError::Unreachable);
            }
            let mut socket = tcp::Socket::new(
                tcp::SocketBuffer::new(alloc::vec![0; TCP_RECEIVE]),
                tcp::SocketBuffer::new(alloc::vec![0; TCP_SEND]),
            );
            socket.set_nagle_enabled(false);
            let port = if from_port != 0 { from_port } else { stack.ephemeral() };
            socket.connect(stack.iface.context(), endpoint(to)?, port).map_err(|_| NetError::Unreachable)?;
            let handle = stack.sockets.add(socket);
            Ok(stack.add(Entry::Tcp { handle, peer: to }))
        })
    }
}

impl Network for Net {
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, NetError> {
        if host.eq_ignore_ascii_case("localhost") {
            return Ok(alloc::vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]);
        }
        // Wait for an address first (DHCP), a few seconds at most.
        let deadline = apic::now_us() + 10_000_000;
        let query = loop {
            let started = with(|stack| {
                if stack.address.is_none() {
                    return Err(NetError::WouldBlock);
                }
                let dns = stack.sockets.get_mut::<dns::Socket>(stack.dns);
                dns.start_query(stack.iface.context(), host, smoltcp::wire::DnsQueryType::A).map_err(|_| NetError::NotFound)
            });
            match started {
                Err(NetError::WouldBlock) if apic::now_us() < deadline => sched::sleep_us(5000),
                other => break other?,
            }
        };
        loop {
            let result = with(|stack| {
                let dns = stack.sockets.get_mut::<dns::Socket>(stack.dns);
                match dns.get_query_result(query) {
                    Ok(addresses) => Ok(addresses
                        .iter()
                        .map(|a| match a {
                            IpAddress::Ipv4(ip) => IpAddr::V4(*ip),
                        })
                        .collect::<Vec<_>>()),
                    Err(dns::GetQueryResultError::Pending) => Err(NetError::WouldBlock),
                    Err(_) => Err(NetError::NotFound),
                }
            });
            match result {
                Err(NetError::WouldBlock) => sched::sleep_us(1000),
                other => return other,
            }
        }
    }

    fn tcp_connect(&self, to: SocketAddr) -> Result<SocketId, NetError> {
        let made = self.connect_port(to, 0);
        tell(); // (A listener here has a connection to accept.)
        made
    }

    fn tcp_connect_from(&self, from: SocketAddr, to: SocketAddr) -> Result<SocketId, NetError> {
        let made = self.connect_port(to, from.port());
        tell();
        made
    }


    fn tcp_connected(&self, socket: SocketId) -> Result<(), NetError> {
        with(|stack| match stack.entries.get(&socket) {
            Some(Entry::Local(_)) => Ok(()),
            Some(Entry::Tcp { handle, .. }) => match stack.sockets.get::<tcp::Socket>(*handle).state() {
                tcp::State::SynSent | tcp::State::SynReceived => Err(NetError::WouldBlock),
                tcp::State::Closed => Err(NetError::Refused),
                _ => Ok(()),
            },
            _ => Err(NetError::Invalid),
        })
    }

    fn tcp_listen(&self, at: SocketAddr) -> Result<SocketId, NetError> {
        self.tcp_listen_shared(at, false)
    }

    fn tcp_listen_shared(&self, at: SocketAddr, share: bool) -> Result<SocketId, NetError> {
        with(|stack| {
            let SocketAddr::V4(at) = at else {
                return Err(NetError::Invalid);
            };
            let port = if at.port() == 0 { stack.free_port(false) } else { at.port() };
            let at = SocketAddrV4::new(*at.ip(), port);
            if !share && stack.taken(at, false) {
                return Err(NetError::AddrInUse);
            }
            let id = stack.add(Entry::Listener { at, pending: VecDeque::new(), made: VecDeque::new(), filter: None });
            // On 127.0.0.0/8 only the machine itself connects.
            if !is_local(IpAddr::V4(*at.ip())) {
                stack.refill(port);
                stack.refilter(port);
            }
            Ok(id)
        })
    }

    fn tcp_accept(&self, listener: SocketId) -> Result<(SocketId, SocketAddr), NetError> {
        with(|stack| {
            let (local, remote, port) = match stack.entries.get_mut(&listener) {
                Some(Entry::Listener { pending, made, at, .. }) => match pending.pop_front() {
                    Some(local) => (Some(local), None, at.port()),
                    None => (None, Some(made.pop_front().ok_or(NetError::WouldBlock)?), at.port()),
                },
                _ => return Err(NetError::Invalid),
            };
            if let Some((stream, from)) = local {
                return Ok((stack.add(Entry::Local(stream)), from));
            }
            let (handle, from) = remote.ok_or(NetError::WouldBlock)?;
            stack.refill(port);
            Ok((stack.add(Entry::Tcp { handle, peer: from }), from))
        })
    }

    fn tcp_filter(&self, listener: SocketId, filter: Option<Filter>) {
        let _ = with(|stack| {
            let Some(Entry::Listener { at, filter: kept, .. }) = stack.entries.get_mut(&listener) else {
                return Err(NetError::Invalid);
            };
            if is_local(IpAddr::V4(*at.ip())) {
                return Err(NetError::Invalid);
            }
            *kept = filter;
            let port = at.port();
            stack.refilter(port);
            Ok(())
        });
    }

    fn udp_bind(&self, at: SocketAddr) -> Result<SocketId, NetError> {
        self.udp_bind_shared(at, false)
    }

    fn udp_bind_shared(&self, at: SocketAddr, share: bool) -> Result<SocketId, NetError> {
        with(|stack| {
            let SocketAddr::V4(at) = at else {
                return Err(NetError::Invalid);
            };
            let port = if at.port() == 0 { stack.free_port(true) } else { at.port() };
            if !share && stack.taken(SocketAddrV4::new(*at.ip(), port), true) {
                return Err(NetError::AddrInUse);
            }
            if !is_local(IpAddr::V4(*at.ip())) {
                stack.open_udp_port(port)?;
            }
            Ok(stack.add(Entry::Udp { at: SocketAddrV4::new(*at.ip(), port), peer: None, inbox: Inbox::default() }))
        })
    }

    fn udp_reports(&self, socket: SocketId) -> Vec<SocketAddr> {
        with(|stack| match stack.entries.get_mut(&socket) {
            Some(Entry::Udp { inbox, .. }) => Ok(inbox.reports()),
            _ => Err(NetError::Invalid),
        })
        .unwrap_or_default()
    }

    fn udp_connect(&self, socket: SocketId, to: SocketAddr) -> Result<(), NetError> {
        with(|stack| match stack.entries.get_mut(&socket) {
            Some(Entry::Udp { peer, .. }) => {
                *peer = Some(to);
                Ok(())
            }
            _ => Err(NetError::Invalid),
        })
    }

    fn send(&self, socket: SocketId, data: &[u8], to: Option<SocketAddr>) -> Result<usize, NetError> {
        let sent = with(|stack| {
            let local_ip = stack.local_ip();
            match stack.entries.get_mut(&socket) {
                Some(Entry::Local(stream)) => {
                    let mut pipe = stream.outgoing.lock();
                    if pipe.closed {
                        return Err(NetError::Reset);
                    }
                    let room = LOOPBACK_LIMIT.saturating_sub(pipe.data.len());
                    if room == 0 {
                        return Err(NetError::WouldBlock);
                    }
                    let n = room.min(data.len());
                    pipe.data.extend(&data[..n]);
                    Ok(n)
                }
                Some(Entry::Tcp { handle, .. }) => {
                    let s = stack.sockets.get_mut::<tcp::Socket>(*handle);
                    if !s.may_send() {
                        return Err(if s.state() == tcp::State::SynSent { NetError::WouldBlock } else { NetError::Reset });
                    }
                    match s.send_slice(data) {
                        Ok(0) => Err(NetError::WouldBlock),
                        Ok(n) => Ok(n),
                        Err(_) => Err(NetError::Reset),
                    }
                }
                Some(Entry::Udp { at, peer, .. }) => {
                    let to = to.or(*peer).ok_or(NetError::NotConnected)?;
                    let at = *at;
                    if is_local(to.ip()) {
                        let SocketAddr::V4(to) = to else {
                            return Err(NetError::Unreachable);
                        };
                        let from_ip = if is_local(IpAddr::V4(*at.ip())) { *at.ip() } else { Ipv4Addr::LOCALHOST };
                        let from = SocketAddrV4::new(from_ip, at.port());
                        let sockets = stack.entries.iter().filter_map(|(&id, entry)| match entry {
                            Entry::Udp { at, .. } => Some((id, *at)),
                            _ => None,
                        });
                        // The machine's own socket of the port, else none
                        // has it: a report, as Windows' loopback ICMP port
                        // unreachable is (#1697), for the socket a datagram
                        // to the sender's address goes to.
                        match net_demux::receiver(sockets, to) {
                            Some(id) => {
                                if let Some(Entry::Udp { inbox, .. }) = stack.entries.get_mut(&id) {
                                    inbox.datagram(data, SocketAddr::V4(from));
                                }
                            }
                            None => stack.report(from, SocketAddr::V4(to)),
                        }
                        return Ok(data.len());
                    }
                    let _ = local_ip;
                    if is_local(IpAddr::V4(*at.ip())) {
                        return Err(NetError::Unreachable);
                    }
                    let handle = stack.open_udp_port(at.port())?;
                    let s = stack.sockets.get_mut::<udp::Socket>(handle);
                    s.send_slice(data, endpoint(to)?).map_err(|_| NetError::WouldBlock)?;
                    Ok(data.len())
                }
                _ => Err(NetError::Invalid),
            }
        });
        // (What it sent may be a socket's here to read: loopback, #2254.)
        if matches!(sent, Ok(count) if count > 0) {
            tell();
        }
        sent
    }

    fn recv(&self, socket: SocketId, buffer: &mut [u8], peek: bool) -> Result<(usize, Option<SocketAddr>), NetError> {
        let received = with(|stack| match stack.entries.get_mut(&socket) {
            Some(Entry::Local(stream)) => {
                let mut pipe = stream.incoming.lock();
                if pipe.reset {
                    return Err(NetError::Reset);
                }
                if pipe.data.is_empty() {
                    return if pipe.closed { Ok((0, None)) } else { Err(NetError::WouldBlock) };
                }
                let n = buffer.len().min(pipe.data.len());
                for (i, byte) in pipe.data.iter().take(n).enumerate() {
                    buffer[i] = *byte;
                }
                if !peek {
                    pipe.data.drain(..n);
                }
                Ok((n, None))
            }
            Some(Entry::Tcp { handle, .. }) => {
                let s = stack.sockets.get_mut::<tcp::Socket>(*handle);
                if s.can_recv() {
                    let n = if peek { s.peek_slice(buffer) } else { s.recv_slice(buffer) }.map_err(|_| NetError::Reset)?;
                    return Ok((n, None));
                }
                match s.state() {
                    tcp::State::SynSent | tcp::State::SynReceived => Err(NetError::WouldBlock),
                    tcp::State::Closed if !s.may_recv() => Ok((0, None)),
                    _ if !s.may_recv() => Ok((0, None)),
                    _ => Err(NetError::WouldBlock),
                }
            }
            // (A report: the receive fails, its address kept for
            // `udp_reports`, #1697.)
            Some(Entry::Udp { inbox, .. }) => match inbox.receive(buffer, peek) {
                Received::Datagram { copied, from } => Ok((copied, Some(from))),
                Received::Unreachable => Err(NetError::Refused),
                Received::Empty => Err(NetError::WouldBlock),
            },
            _ => Err(NetError::Invalid),
        });
        // (What it took makes room for the sender here: loopback, #2254.)
        if !peek && matches!(received, Ok((count, _)) if count > 0) {
            tell();
        }
        received
    }

    fn local_addr(&self, socket: SocketId) -> Result<SocketAddr, NetError> {
        with(|stack| {
            let ip = stack.local_ip();
            match stack.entries.get(&socket) {
                Some(Entry::Local(stream)) => Ok(stream.local),
                Some(Entry::Tcp { handle, .. }) => stack
                    .sockets
                    .get::<tcp::Socket>(*handle)
                    .local_endpoint()
                    .map(from_endpoint)
                    .ok_or(NetError::NotConnected),
                Some(Entry::Listener { at, .. }) => Ok(SocketAddr::V4(*at)),
                // The address bound (the wildcard stays the wildcard, as
                // getsockname says on Windows and WinSock's table of binds
                // needs, #1699); connected from the wildcard, the address
                // its datagrams go from.
                Some(Entry::Udp { at, peer, .. }) => Ok(SocketAddr::V4(match peer {
                    Some(peer) if at.ip().is_unspecified() => {
                        SocketAddrV4::new(if is_local(peer.ip()) { Ipv4Addr::LOCALHOST } else { ip }, at.port())
                    }
                    _ => *at,
                })),
                None => Err(NetError::Invalid),
            }
        })
    }

    fn peer_addr(&self, socket: SocketId) -> Result<SocketAddr, NetError> {
        with(|stack| match stack.entries.get(&socket) {
            Some(Entry::Local(stream)) => Ok(stream.peer),
            Some(Entry::Tcp { peer, .. }) => Ok(*peer),
            Some(Entry::Udp { peer: Some(peer), .. }) => Ok(*peer),
            _ => Err(NetError::NotConnected),
        })
    }

    fn shutdown(&self, socket: SocketId) {
        let _ = with(|stack| {
            match stack.entries.get(&socket) {
                Some(Entry::Local(stream)) => stream.outgoing.lock().closed = true,
                Some(Entry::Tcp { handle, .. }) => stack.sockets.get_mut::<tcp::Socket>(*handle).close(),
                _ => {}
            }
            Ok(())
        });
        tell(); // (Its loopback peer reads the end, #2254.)
    }

    fn cards(&self) -> Vec<CardStatus> {
        // The desktop asks on every step: the status the network task kept,
        // not the card's registers, nor the stack's lock (#1778,
        // `card_snapshot`).
        let kept = CARD.lock().kept();
        match kept {
            Some(status) => status.into_iter().collect(),
            None => STACK.lock().as_mut().map(|stack| alloc::vec![keep_status(stack)]).unwrap_or_default(),
        }
    }

    fn configure(&self, index: usize, config: &CardConfig) -> Result<(), NetError> {
        if index != 0 {
            return Err(NetError::NotFound);
        }
        with(|stack| {
            stack.configure(config);
            // Read back at once with the addresses set.
            keep_status(stack);
            Ok(())
        })
    }

    fn set_host_name(&self, name: &str) {
        // DHCP's host name option (12), with every request from now on
        // (and a DHCPINFORM's, #638).
        let host: alloc::string::String = name.into();
        let name: &'static [u8] = Box::leak(name.as_bytes().to_vec().into_boxed_slice());
        let options: &'static [DhcpOption<'static>] = Box::leak(alloc::vec![DhcpOption { kind: 12, data: name }].into_boxed_slice());
        if let Some(stack) = STACK.lock().as_mut() {
            stack.dhcp_socket().set_outgoing_options(options);
            stack.host_name = Some(host);
        }
    }

    fn settings_applied(&self) {
        if let Some(stack) = STACK.lock().as_mut() {
            stack.hold.settings_applied();
            stack.sync_dhcp();
        }
    }

    fn stealth(&self, on: bool) {
        if let Some(stack) = STACK.lock().as_mut() {
            stack.card.filter.stealth = on;
        }
    }

    fn tcp_peer_closed(&self, socket: SocketId) -> bool {
        with(|stack| {
            Ok(match stack.entries.get(&socket) {
                Some(Entry::Local(stream)) => stream.incoming.lock().closed,
                // The FIN came (CLOSE_WAIT and after), data before it read
                // or not.
                Some(Entry::Tcp { handle, .. }) => matches!(
                    stack.sockets.get::<tcp::Socket>(*handle).state(),
                    tcp::State::CloseWait | tcp::State::LastAck | tcp::State::Closing | tcp::State::TimeWait
                ),
                _ => false,
            })
        })
        .unwrap_or(false)
    }

    fn abort(&self, socket: SocketId) {
        let stream = with(|stack| Ok(matches!(stack.entries.get(&socket), Some(Entry::Local(_) | Entry::Tcp { .. })))).unwrap_or(false);
        if !stream {
            return self.close(socket);
        }
        let _ = with(|stack| {
            match stack.entries.remove(&socket) {
                Some(Entry::Local(stream)) => {
                    // What the peer had not read of it is gone; its reads
                    // and sends fail with a reset.
                    for pipe in [&stream.outgoing, &stream.incoming] {
                        let mut pipe = pipe.lock();
                        pipe.data.clear();
                        pipe.closed = true;
                        pipe.reset = true;
                    }
                }
                Some(Entry::Tcp { handle, .. }) => {
                    stack.sockets.get_mut::<tcp::Socket>(handle).abort();
                    stack.closing.push(handle);
                }
                _ => {}
            }
            Ok(())
        });
        tell(); // (Its loopback peer sees the reset, #2254.)
    }

    fn close(&self, socket: SocketId) {
        let _ = with(|stack| {
            match stack.entries.remove(&socket) {
                Some(Entry::Local(stream)) => {
                    stream.outgoing.lock().closed = true;
                    stream.incoming.lock().closed = true;
                }
                Some(Entry::Tcp { handle, .. }) => {
                    stack.sockets.get_mut::<tcp::Socket>(handle).close();
                    stack.closing.push(handle);
                }
                Some(Entry::Udp { at, .. }) => stack.close_udp_port(at.port()),
                Some(Entry::Listener { at, made, .. }) => {
                    // Connections not taken are refused (reset), as
                    // Windows does when a listening socket is closed; the
                    // port's other listeners go on (its waiting sockets
                    // and the firewall's filter theirs, else gone).
                    for (handle, _) in made {
                        stack.sockets.get_mut::<tcp::Socket>(handle).abort();
                        stack.closing.push(handle);
                    }
                    if !is_local(IpAddr::V4(*at.ip())) {
                        stack.refill(at.port());
                        stack.refilter(at.port());
                    }
                }
                _ => {}
            }
            Ok(())
        });
        tell(); // (Its loopback peer reads the end, #2254.)
    }
}
