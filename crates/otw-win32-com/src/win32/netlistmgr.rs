//! The Network List Manager (`CLSID_NetworkListManager`, NETPROFM.DLL's
//! COM class): whether the computer is on a network and on the internet,
//! what the connection costs, and events when either changes (#577,
//! #574).
//!
//! Firefox creates it at start (its network ID and link checks), as do
//! Chromium (the connection's cost), updaters and stores. It answers from
//! `netcfg::status`: the internet check's last answer and the metered
//! setting, as IP Helper's `GetNetworkConnectivityHint` and WinINet's
//! `InternetGetConnectedState` do.
//!
//! - The manager: `INetworkListManager` (`GetConnectivity`,
//!   `IsConnectedToInternet`, `IsConnected`, `GetNetworks`,
//!   `GetNetworkConnections`, ...), `INetworkCostManager` (`GetCost`:
//!   `NLM_CONNECTION_COST_FIXED` on a metered connection, else
//!   `UNRESTRICTED`; `GetDataPlanStatus`: nothing known) and
//!   `IConnectionPointContainer`, whose connection points take sinks of
//!   `INetworkListManagerEvents`, `INetworkCostManagerEvents`,
//!   `INetworkEvents`, `INetworkConnectionEvents` and
//!   `INetworkConnectionCostEvents`: each is told at a change on the
//!   process's network thread (`netcfg::watch`).
//! - One network (the one the computer is on: the Wi-Fi network's name,
//!   or "Network"), with one connection (the card's), which answers
//!   `INetworkConnectionCost` too; and their enumerators.
//!
//! For 64-bit programs and 32-bit ones: vtables and interface pointers
//! are the process's pointer size; 32-bit callers' methods are `stdcall`,
//! a GUID by value in four stack slots. The interfaces deriving from
//! IDispatch serve no type information (scripts cannot drive them).
//! Objects live as long as the program (AddRef and Release count
//! nothing), but a sink is held (AddRef) from Advise to Unadvise.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::netcfg::{self, status, watch};
use crate::win32::nt6::typeinfo::{call_method, read_ptr};
use crate::win32::{winrt::guid_bytes, ApiContext, ApiOutcome, GuestMemory};

const S_OK: u64 = 0;
const S_FALSE: u64 = 1;
const E_NOTIMPL: u64 = 0x8000_4001;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_POINTER: u64 = 0x8000_4003;
const E_OUTOFMEMORY: u32 = 0x8007_000E;
const E_INVALIDARG: u64 = 0x8007_0057;
const CLASS_E_NOAGGREGATION: u32 = 0x8004_0110;
const CONNECT_E_NOCONNECTION: u64 = 0x8004_0200;
const CONNECT_E_CANNOTCONNECT: u64 = 0x8004_0202;
/// What a data plan does not say.
const NLM_UNKNOWN_DATAPLAN_STATUS: u32 = 0xFFFF_FFFF;

pub const CLSID: &str = "DCB00C01-570F-4A9B-8D69-199FDBA5723B";
const IUNKNOWN: &str = "00000000-0000-0000-C000-000000000046";
const IDISPATCH: &str = "00020400-0000-0000-C000-000000000046";
const ICONNECTION_POINT_CONTAINER: &str = "B196B284-BAB4-101A-B69C-00AA00341D07";
const ICONNECTION_POINT: &str = "B196B286-BAB4-101A-B69C-00AA00341D07";

/// An NLM interface's IID: `DCB000nn-570F-4A9B-8D69-199FDBA5723B`.
fn nlm(n: u8) -> String {
    format!("DCB000{n:02X}-570F-4A9B-8D69-199FDBA5723B")
}

/// The events a connection point takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Events {
    List,
    Cost,
    Network,
    Connection,
    ConnectionCost,
}

const EVENTS: [Events; 5] = [Events::List, Events::Cost, Events::Network, Events::Connection, Events::ConnectionCost];

impl Events {
    fn iid(self) -> String {
        nlm(match self {
            Events::List => 0x01,
            Events::Network => 0x04,
            Events::Connection => 0x07,
            Events::Cost => 0x09,
            Events::ConnectionCost => 0x0B,
        })
    }

    /// What a sink of them hears of, and by which method.
    fn listener(self, sink: u64, network: [u8; 16], connection: [u8; 16], copy: u32) -> (watch::Topic, watch::Target) {
        use watch::{Target, Topic};
        let sink_of = |index: u32, guid: Option<[u8; 16]>, null: bool| Target::Sink { sink, index, guid: guid.map(|g| (g, copy)), null };
        match self {
            // ConnectivityChanged(NLM_CONNECTIVITY).
            Events::List => (Topic::Connectivity, sink_of(3, None, false)),
            // CostChanged(cost, NLM_SOCKADDR *destination).
            Events::Cost => (Topic::Cost, sink_of(3, None, true)),
            // NetworkAdded, NetworkDeleted, NetworkConnectivityChanged(GUID, NLM_CONNECTIVITY).
            Events::Network => (Topic::Connectivity, sink_of(5, Some(network), false)),
            // NetworkConnectionConnectivityChanged(GUID, NLM_CONNECTIVITY).
            Events::Connection => (Topic::Connectivity, sink_of(3, Some(connection), false)),
            // ConnectionCostChanged(GUID, cost).
            Events::ConnectionCost => (Topic::Cost, sink_of(3, Some(connection), false)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Inner,
    Manager,
    CostManager,
    Container,
    Point(Events),
    Network,
    Connection,
    ConnectionCost,
    Networks,
    Connections,
}

const KINDS: [Kind; 14] = [
    Kind::Inner,
    Kind::Manager,
    Kind::CostManager,
    Kind::Container,
    Kind::Point(Events::List),
    Kind::Point(Events::Cost),
    Kind::Point(Events::Network),
    Kind::Point(Events::Connection),
    Kind::Point(Events::ConnectionCost),
    Kind::Network,
    Kind::Connection,
    Kind::ConnectionCost,
    Kind::Networks,
    Kind::Connections,
];

const UNKNOWN: &[(&str, &str)] = &[("QueryInterface", "pp"), ("AddRef", ""), ("Release", "")];
const DISPATCH: &[(&str, &str)] = &[("GetTypeInfoCount", "p"), ("GetTypeInfo", "uup"), ("GetIDsOfNames", "ppuup"), ("Invoke", "uuuuuuuu")];
const ENUM: &[(&str, &str)] = &[("get__NewEnum", "p"), ("Next", "upp"), ("Skip", "u"), ("Reset", ""), ("Clone", "p")];

/// A kind's own methods (after IUnknown's), each with its parameters:
/// `p` a pointer, `u` a number, `G` a GUID by value.
fn own_methods(kind: Kind) -> Vec<(&'static str, &'static str)> {
    let dispatch = |own: &[(&'static str, &'static str)]| DISPATCH.iter().chain(own).copied().collect::<Vec<_>>();
    match kind {
        Kind::Inner => Vec::new(),
        Kind::Manager => dispatch(&[
            ("GetNetworks", "up"),
            ("GetNetwork", "Gp"),
            ("GetNetworkConnections", "p"),
            ("GetNetworkConnection", "Gp"),
            ("get_IsConnectedToInternet", "p"),
            ("get_IsConnected", "p"),
            ("GetConnectivity", "p"),
            ("SetSimulatedProfileInfo", "p"),
            ("ClearSimulatedProfileInfo", ""),
        ]),
        Kind::CostManager => vec![("GetCost", "pp"), ("GetDataPlanStatus", "pp"), ("SetDestinationAddresses", "upu")],
        Kind::Container => vec![("EnumConnectionPoints", "p"), ("FindConnectionPoint", "pp")],
        Kind::Point(_) => vec![
            ("GetConnectionInterface", "p"),
            ("GetConnectionPointContainer", "p"),
            ("Advise", "pp"),
            ("Unadvise", "u"),
            ("EnumConnections", "p"),
        ],
        Kind::Network => dispatch(&[
            ("GetName", "p"),
            ("SetName", "p"),
            ("GetDescription", "p"),
            ("SetDescription", "p"),
            ("GetNetworkId", "p"),
            ("GetDomainType", "p"),
            ("GetNetworkConnections", "p"),
            ("GetTimeCreatedAndConnected", "pppp"),
            ("get_IsConnectedToInternet", "p"),
            ("get_IsConnected", "p"),
            ("GetConnectivity", "p"),
            ("GetCategory", "p"),
            ("SetCategory", "u"),
        ]),
        Kind::Connection => dispatch(&[
            ("GetNetwork", "p"),
            ("get_IsConnectedToInternet", "p"),
            ("get_IsConnected", "p"),
            ("GetConnectivity", "p"),
            ("GetConnectionId", "p"),
            ("GetAdapterId", "p"),
            ("GetDomainType", "p"),
        ]),
        Kind::ConnectionCost => vec![("GetCost", "p"), ("GetDataPlanStatus", "p")],
        Kind::Networks | Kind::Connections => dispatch(ENUM),
    }
}

fn methods(kind: Kind) -> Vec<(&'static str, &'static str)> {
    UNKNOWN.iter().copied().chain(own_methods(kind)).collect()
}

fn tag(kind: Kind) -> String {
    match kind {
        Kind::Point(events) => format!("Point{events:?}"),
        other => format!("{other:?}"),
    }
}

fn entry_name(kind: Kind, method: &str) -> String {
    format!("NL_{}_{method}", tag(kind))
}

/// Every method's entry-point name, for the thunk table.
pub fn entry_names() -> Vec<String> {
    KINDS.iter().flat_map(|&kind| methods(kind).into_iter().map(move |(m, _)| entry_name(kind, m))).collect()
}

fn parse(name: &str) -> Option<(Kind, &'static str, &'static str)> {
    let (tag_text, method) = name.strip_prefix("NL_")?.split_once('_')?;
    let kind = KINDS.into_iter().find(|&k| tag(k) == tag_text)?;
    let (m, spec) = methods(kind).into_iter().find(|(m, _)| *m == method)?;
    Some((kind, m, spec))
}

/// The arguments a 64-bit caller passes (`this` first).
pub fn arg_count(name: &str) -> Option<usize> {
    parse(name).map(|(_, _, spec)| 1 + spec.len())
}

/// The stack slots a 32-bit caller passes (`this` first; a GUID by value
/// takes four).
pub fn arg_count32(name: &str) -> Option<usize> {
    parse(name).map(|(_, _, spec)| 1 + spec.chars().map(|c| if c == 'G' { 4 } else { 1 }).sum::<usize>())
}

/// The IIDs an interface answers to (besides IUnknown).
fn iids(kind: Kind) -> Vec<String> {
    match kind {
        Kind::Inner => Vec::new(),
        Kind::Manager => vec![nlm(0x00), IDISPATCH.into()],
        Kind::CostManager => vec![nlm(0x08)],
        Kind::Container => vec![ICONNECTION_POINT_CONTAINER.into()],
        Kind::Point(_) => vec![ICONNECTION_POINT.into()],
        Kind::Network => vec![nlm(0x02), IDISPATCH.into()],
        Kind::Connection => vec![nlm(0x05), IDISPATCH.into()],
        Kind::ConnectionCost => vec![nlm(0x0A)],
        Kind::Networks => vec![nlm(0x03), IDISPATCH.into()],
        Kind::Connections => vec![nlm(0x06), IDISPATCH.into()],
    }
}

/// The kinds one object is (an interface of each): the manager is three.
fn siblings(kind: Kind) -> &'static [Kind] {
    match kind {
        Kind::Inner => &[],
        Kind::Manager | Kind::CostManager | Kind::Container => &[Kind::Manager, Kind::CostManager, Kind::Container],
        Kind::Connection | Kind::ConnectionCost => &[Kind::Connection, Kind::ConnectionCost],
        Kind::Network => &[Kind::Network],
        Kind::Point(_) => &[],
        Kind::Networks => &[Kind::Networks],
        Kind::Connections => &[Kind::Connections],
    }
}

/// The kind among `kind`'s siblings that `iid` names.
fn answers(kind: Kind, iid: &[u8]) -> Option<Kind> {
    if iid == guid_bytes(IUNKNOWN) {
        return Some(siblings(kind).first().copied().unwrap_or(kind));
    }
    let own = if siblings(kind).is_empty() { &[kind][..] } else { siblings(kind) };
    own.iter().copied().find(|&k| iids(k).iter().any(|g| iid == guid_bytes(g)))
}

pub fn is_class(clsid: &[u8]) -> bool {
    clsid == guid_bytes(CLSID)
}

/// An interface pointer handed out.
#[derive(Clone, Copy, Debug)]
struct Face {
    kind: Kind,
    /// An enumerator's place.
    position: u32,
    /// The non-delegating inner `IUnknown` of the aggregate it belongs to
    /// (0 when standalone).
    inner: u32,
}

#[derive(Default, Debug)]
struct Aggregate {
    outer: u64,
    refs: u32,
    faces: HashMap<Kind, u32>,
}

#[derive(Default, Debug)]
pub struct State {
    vtables: HashMap<Kind, u32>,
    objects: HashMap<u32, Face>,
    /// The process's one manager, network and connection: each kind's
    /// interface pointer.
    singletons: HashMap<Kind, u32>,
    /// Aggregated manager instances, by their inner `IUnknown` address.
    aggregates: HashMap<u32, Aggregate>,
    /// Sinks advised, by cookie: the sink (held) and its GUID copy.
    sinks: HashMap<u32, (u64, u32)>,
    next_cookie: u32,
}

fn vtable(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind) -> u32 {
    if let Some(&table) = ctx.shared.borrow().ext.get::<State>().vtables.get(&kind) {
        return table;
    }
    let names: Vec<String> = methods(kind).into_iter().map(|(m, _)| entry_name(kind, m)).collect();
    let size = memory.ptr_size();
    let table = ctx.shared.borrow_mut().heap.alloc(size * names.len() as u32).unwrap_or(0);
    for (index, name) in names.iter().enumerate() {
        let _ = memory.write_ptr(table + size * index as u32, u64::from(ctx.builtin_proc(name)));
    }
    ctx.shared.borrow_mut().ext.get_mut::<State>().vtables.insert(kind, table);
    table
}

/// A new interface pointer of `kind` (0: out of memory).
fn new_face(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind, position: u32) -> u32 {
    new_face_in(ctx, memory, kind, position, 0)
}

fn new_face_in(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind, position: u32, inner: u32) -> u32 {
    let table = vtable(ctx, memory, kind);
    let size = memory.ptr_size();
    let Some(va) = ctx.shared.borrow_mut().heap.alloc(2 * size) else { return 0 };
    let _ = memory.write_ptr(va, u64::from(table));
    let _ = memory.write_ptr(va + size, 0);
    let inner = if kind == Kind::Inner { va } else { inner };
    ctx.shared.borrow_mut().ext.get_mut::<State>().objects.insert(va, Face { kind, position, inner });
    va
}

/// An interface pointer of `kind` belonging to the aggregate at `inner`.
fn agg_face(ctx: &ApiContext, memory: &mut dyn GuestMemory, inner: u32, kind: Kind) -> u32 {
    if let Some(&va) = ctx.shared.borrow().ext.get::<State>().aggregates.get(&inner).and_then(|a| a.faces.get(&kind)) {
        return va;
    }
    let va = new_face_in(ctx, memory, kind, 0, inner);
    if let Some(agg) = ctx.shared.borrow_mut().ext.get_mut::<State>().aggregates.get_mut(&inner) {
        agg.faces.insert(kind, va);
    }
    va
}

/// The process's interface pointer of `kind` (the manager's, the
/// network's, the connection's, a connection point's).
fn singleton(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind) -> u32 {
    if let Some(&va) = ctx.shared.borrow().ext.get::<State>().singletons.get(&kind) {
        return va;
    }
    let va = new_face(ctx, memory, kind, 0);
    ctx.shared.borrow_mut().ext.get_mut::<State>().singletons.insert(kind, va);
    va
}

/// A pointer written at the out pointer's whole address (a 64-bit
/// program's may be above 4 GiB, #1653).
fn put_ptr(memory: &mut dyn GuestMemory, at: impl Into<u64>, value: u64) {
    let at = at.into();
    if at != 0 {
        crate::win32::nt6::typeinfo::write_ptr(memory, at, value);
    }
}

/// CoCreateInstance(CLSID_NetworkListManager, outer, ..., iid, &out).
pub fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, outer: u64, iid: &[u8], out: u32) -> u32 {
    if out == 0 {
        return E_POINTER as u32;
    }
    if outer != 0 {
        if iid != guid_bytes(IUNKNOWN) {
            put_ptr(memory, out, 0);
            return CLASS_E_NOAGGREGATION;
        }
        let inner = new_face_in(ctx, memory, Kind::Inner, 0, 0);
        if inner == 0 {
            put_ptr(memory, out, 0);
            return E_OUTOFMEMORY;
        }
        ctx.shared.borrow_mut().ext.get_mut::<State>().aggregates.insert(inner, Aggregate { outer, refs: 1, faces: HashMap::new() });
        put_ptr(memory, out, u64::from(inner));
        return S_OK as u32;
    }
    match answers(Kind::Manager, iid) {
        Some(kind) => {
            let va = singleton(ctx, memory, kind);
            put_ptr(memory, out, u64::from(va));
            S_OK as u32
        }
        None => {
            put_ptr(memory, out, 0);
            E_NOINTERFACE as u32
        }
    }
}

/// The network the computer is on: its card (the first with a link and
/// an address), and its name (the Wi-Fi network's, or "Network").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Network {
    pub name: String,
    pub id: [u8; 16],
    pub connection: [u8; 16],
}

/// A GUID from a text's hash (FNV-1a, twice), version 4's bits set: the
/// same network has the same ID each time.
fn hashed_guid(text: &str) -> [u8; 16] {
    let fnv = |seed: u64| text.bytes().fold(seed, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3));
    let mut out = [0u8; 16];
    out[..8].copy_from_slice(&fnv(0xCBF2_9CE4_8422_2325).to_le_bytes());
    out[8..].copy_from_slice(&fnv(0x8422_2325_CBF2_9CE4).to_le_bytes());
    out[7] = (out[7] & 0x0F) | 0x40;
    out[8] = (out[8] & 0x3F) | 0x80;
    out
}

/// The network of `cards` and the Wi-Fi's state (None: on none).
pub fn network_of(cards: &[netcfg::CardStatus], wifi: &crate::platform::wifi::Status) -> Option<Network> {
    let card = cards.iter().find(|c| c.link && c.address.is_some())?;
    let name = match &wifi.state {
        crate::platform::wifi::State::Connected(link) if wifi.present && wifi.mac == card.mac => link.ssid.clone(),
        _ => "Network".to_owned(),
    };
    let id = hashed_guid(&format!("{name} {:?}", card.gateway));
    Some(Network { name, id, connection: netcfg::guid_bytes(&netcfg::guid(&card.mac)) })
}

fn network_now() -> Option<Network> {
    network_of(&netcfg::cards(), &crate::platform::wifi::status())
}

/// A BSTR for the program to free (SysFreeString).
fn bstr(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str) -> u32 {
    let units: Vec<u16> = text.encode_utf16().collect();
    let bytes = units.len() as u32 * 2;
    let Some(block) = ctx.shared.borrow_mut().heap.alloc(bytes + 6) else { return 0 };
    let _ = memory.write_u32(block, bytes);
    crate::win32::unicode::write_wide(memory, block + 4, &units, true);
    block + 4
}

fn variant_bool(memory: &mut dyn GuestMemory, at: u64, value: bool) -> u64 {
    if at == 0 {
        return E_POINTER;
    }
    let _ = memory.write_bytes_at(at, &(if value { 0xFFFFu16 } else { 0 }).to_le_bytes());
    S_OK
}

fn dword(memory: &mut dyn GuestMemory, at: u64, value: u32) -> u64 {
    if at == 0 {
        return E_POINTER;
    }
    let _ = memory.write_bytes_at(at, &value.to_le_bytes());
    S_OK
}

/// NLM_DATAPLAN_STATUS (56 bytes): the interface, and nothing known of a
/// plan.
fn data_plan(connection: [u8; 16]) -> [u8; 56] {
    let mut out = [0u8; 56];
    out[..16].copy_from_slice(&connection);
    let unknown = NLM_UNKNOWN_DATAPLAN_STATUS.to_le_bytes();
    // UsageInMegabytes; LastSyncTime 0; DataLimitInMegabytes,
    // Inbound/OutboundBandwidthInKbps; NextBillingCycle 0;
    // MaxTransferSizeInMegabytes; Reserved.
    for at in [16, 28, 32, 36, 48] {
        out[at..at + 4].copy_from_slice(&unknown);
    }
    out
}

/// Call a sink's method `index` (`this` first) from inside a call: the
/// sink, its vtable and the method at their whole addresses (a 64-bit
/// program's may be above 4 GiB, #1648); a method of 0 is not called.
fn sink_call(memory: &mut dyn GuestMemory, sink: u64, index: u32, args: &[u64]) -> Option<u64> {
    let size = u64::from(memory.ptr_size());
    let vtable = read_ptr(memory, sink);
    if vtable == 0 || read_ptr(memory, vtable + u64::from(index) * size) == 0 {
        return None;
    }
    call_method(memory, sink, index, args)
}

/// The arguments (`this` first): one per parameter, a GUID by value
/// read into its 16 bytes (from four stack slots, or a pointer).
fn arguments(memory: &mut dyn GuestMemory, spec: &str, a: &[u64]) -> (Vec<u64>, Option<[u8; 16]>) {
    let x64 = memory.ptr_size() == 8;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let mut at = 1;
    let mut slots = Vec::new();
    let mut guid = None;
    for c in spec.chars() {
        if c == 'G' {
            let mut bytes = [0u8; 16];
            if x64 {
                if let Some(read) = memory.read_bytes(arg(at) as u32, 16) {
                    bytes.copy_from_slice(&read);
                }
                at += 1;
            } else {
                for i in 0..4 {
                    bytes[i * 4..i * 4 + 4].copy_from_slice(&(arg(at + i) as u32).to_le_bytes());
                }
                at += 4;
            }
            guid = Some(bytes);
            slots.push(0);
        } else {
            slots.push(arg(at));
            at += 1;
        }
    }
    (slots, guid)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let (kind, method, spec) = parse(name)?;
    let count = if memory.ptr_size() == 8 { 1 + spec.len() } else { arg_count32(name)? };
    let this = a.first().copied().unwrap_or(0) as u32;
    let (args, guid) = arguments(memory, spec, a);
    let q = |i: usize| args.get(i).copied().unwrap_or(0) as u32;
    // The pointers whole (#1653), `w` so that no check takes them for
    // cut ones (#2028).
    let w = |i: usize| args.get(i).copied().unwrap_or(0);
    if std::env::var_os("OTW_TRACE_COM").is_some() {
        eprintln!("[netlistmgr] {}.{method}", tag(kind));
    }
    // `this` must be an interface pointer of the method's kind.
    let Some(face) = ctx.shared.borrow().ext.get::<State>().objects.get(&this).copied().filter(|f| f.kind == kind) else {
        return Some(ApiOutcome::wide(E_INVALIDARG, count));
    };
    if kind == Kind::Inner {
        let value = match method {
            "QueryInterface" => {
                if w(1) == 0 {
                    E_POINTER
                } else {
                    let wanted = memory.read_bytes_at(w(0), 16).unwrap_or_default();
                    if wanted == guid_bytes(IUNKNOWN) {
                        if let Some(agg) = ctx.shared.borrow_mut().ext.get_mut::<State>().aggregates.get_mut(&this) {
                            agg.refs += 1;
                        }
                        put_ptr(memory, w(1), u64::from(this));
                        S_OK
                    } else if let Some(found) = answers(Kind::Manager, &wanted) {
                        let va = agg_face(ctx, memory, this, found);
                        put_ptr(memory, w(1), u64::from(va));
                        let outer = ctx.shared.borrow().ext.get::<State>().aggregates.get(&this).map_or(0, |a| a.outer);
                        let _ = sink_call(memory, outer, 1, &[]);
                        S_OK
                    } else {
                        put_ptr(memory, w(1), 0);
                        E_NOINTERFACE
                    }
                }
            }
            "AddRef" => {
                let mut shared = ctx.shared.borrow_mut();
                let agg = shared.ext.get_mut::<State>().aggregates.get_mut(&this)?;
                agg.refs += 1;
                u64::from(agg.refs)
            }
            _ => {
                let mut shared = ctx.shared.borrow_mut();
                let state = shared.ext.get_mut::<State>();
                let agg = state.aggregates.get_mut(&this)?;
                agg.refs = agg.refs.saturating_sub(1);
                let refs = agg.refs;
                if refs == 0 {
                    let faces: Vec<u32> = state.aggregates.remove(&this).map(|r| r.faces.into_values().collect()).unwrap_or_default();
                    state.objects.remove(&this);
                    for &va in &faces {
                        state.objects.remove(&va);
                    }
                    shared.heap.free(this);
                    for va in faces {
                        shared.heap.free(va);
                    }
                }
                u64::from(refs)
            }
        };
        return Some(ApiOutcome::wide(value, count));
    }
    if face.inner != 0
        && matches!(kind, Kind::Manager | Kind::CostManager | Kind::Container)
        && matches!(method, "QueryInterface" | "AddRef" | "Release")
    {
        let outer = ctx.shared.borrow().ext.get::<State>().aggregates.get(&face.inner).map_or(0, |a| a.outer);
        let delegated = match method {
            "QueryInterface" => match sink_call(memory, outer, 0, &[w(0), w(1)]) {
                Some(hr) => hr & 0xFFFF_FFFF,
                None => {
                    if w(1) != 0 {
                        put_ptr(memory, w(1), 0);
                    }
                    E_NOINTERFACE
                }
            },
            "AddRef" => sink_call(memory, outer, 1, &[]).map_or(0, |v| v & 0xFFFF_FFFF),
            _ => sink_call(memory, outer, 2, &[]).map_or(0, |v| v & 0xFFFF_FFFF),
        };
        return Some(ApiOutcome::wide(delegated, count));
    }
    let net = status::now();
    let network = network_now().filter(|_| net.nlm_connectivity() != 0);
    let value = match method {
        "QueryInterface" => {
            let wanted = memory.read_bytes_at(w(0), 16).unwrap_or_default();
            if w(1) == 0 {
                E_POINTER
            } else {
                match answers(kind, &wanted) {
                    Some(found) if found == kind => {
                        put_ptr(memory, w(1), u64::from(this));
                        S_OK
                    }
                    Some(found) => {
                        let va = singleton(ctx, memory, found);
                        put_ptr(memory, w(1), u64::from(va));
                        S_OK
                    }
                    None => {
                        put_ptr(memory, w(1), 0);
                        E_NOINTERFACE
                    }
                }
            }
        }
        "AddRef" | "Release" => 1,
        "GetTypeInfoCount" => dword(memory, w(0), 0),
        "GetTypeInfo" | "GetIDsOfNames" | "Invoke" | "get__NewEnum" | "EnumConnectionPoints" | "EnumConnections" => E_NOTIMPL,
        "GetConnectivity" => dword(memory, w(0), net.nlm_connectivity()),
        "get_IsConnected" => variant_bool(memory, w(0), net.nlm_connectivity() != 0),
        "get_IsConnectedToInternet" => variant_bool(memory, w(0), net.internet() && net.nlm_connectivity() != 0),
        "SetSimulatedProfileInfo" | "ClearSimulatedProfileInfo" | "SetDestinationAddresses" | "SetName" | "SetDescription" | "SetCategory" => S_OK,
        // (flags: NLM_ENUM_NETWORK_CONNECTED 1, DISCONNECTED 2, ALL 3, &enum)
        "GetNetworks" => {
            let listed = network.is_some() && q(0) & 1 != 0;
            let va = new_face(ctx, memory, Kind::Networks, if listed { 0 } else { 1 });
            put_ptr(memory, w(1), u64::from(va));
            S_OK
        }
        "GetNetworkConnections" => {
            let va = new_face(ctx, memory, Kind::Connections, if network.is_some() { 0 } else { 1 });
            put_ptr(memory, w(0), u64::from(va));
            S_OK
        }
        // (GUID, &object)
        "GetNetwork" | "GetNetworkConnection" if kind == Kind::Manager => {
            let (wanted, of) = if method == "GetNetwork" { (network.as_ref().map(|n| n.id), Kind::Network) } else { (network.as_ref().map(|n| n.connection), Kind::Connection) };
            if wanted.is_some() && wanted == guid {
                let va = singleton(ctx, memory, of);
                put_ptr(memory, w(1), u64::from(va));
                S_OK
            } else {
                put_ptr(memory, w(1), 0);
                E_INVALIDARG
            }
        }
        // A connection's network.
        "GetNetwork" => {
            let va = singleton(ctx, memory, Kind::Network);
            put_ptr(memory, w(0), u64::from(va));
            S_OK
        }
        // (&cost, destination) or (&cost).
        "GetCost" => dword(memory, w(0), net.nlm_cost()),
        "GetDataPlanStatus" => {
            if w(0) == 0 {
                E_POINTER
            } else {
                let connection = network.as_ref().map(|n| n.connection).unwrap_or_default();
                let _ = memory.write_bytes_at(w(0), &data_plan(connection));
                S_OK
            }
        }
        "GetName" | "GetDescription" => {
            let text = network.as_ref().map_or_else(|| "Network".to_owned(), |n| n.name.clone());
            let text = bstr(ctx, memory, &text);
            put_ptr(memory, w(0), u64::from(text));
            S_OK
        }
        "GetNetworkId" | "GetConnectionId" | "GetAdapterId" => {
            let guid = network.as_ref().map(|n| if method == "GetNetworkId" { n.id } else { n.connection }).unwrap_or_default();
            if w(0) == 0 {
                E_POINTER
            } else {
                let _ = memory.write_bytes_at(w(0), &guid);
                S_OK
            }
        }
        // NLM_DOMAIN_TYPE_NON_DOMAIN_NETWORK; NLM_NETWORK_CATEGORY_PUBLIC
        // (Windows' for a network it has not been told of).
        "GetDomainType" | "GetCategory" => dword(memory, w(0), 0),
        "GetTimeCreatedAndConnected" => {
            for i in 0..4 {
                if w(i) != 0 {
                    let _ = memory.write_bytes_at(w(i), &0u32.to_le_bytes());
                }
            }
            S_OK
        }
        // IEnumNetworks / IEnumNetworkConnections: (count, items, &fetched).
        "Next" => {
            let wanted = q(0);
            let mut fetched = 0;
            let mut position = face.position;
            let item = if kind == Kind::Networks { Kind::Network } else { Kind::Connection };
            while fetched < wanted && position == 0 {
                let va = singleton(ctx, memory, item);
                let size = memory.ptr_size();
                put_ptr(memory, w(1) + u64::from(fetched * size), u64::from(va));
                fetched += 1;
                position += 1;
            }
            // The slots it has nothing for: NULL (`nlm1851.c`, Server 2025
            // and 2022, 32- and 64-bit). Qt's network information asks
            // for one until the slot it gets is NULL (#1851).
            let size = memory.ptr_size();
            for slot in (fetched..wanted.min(fetched + 4096)).filter(|_| w(1) != 0) {
                put_ptr(memory, w(1) + u64::from(slot * size), 0);
            }
            if let Some(o) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&this) {
                o.position = position;
            }
            if w(2) != 0 {
                let _ = memory.write_bytes_at(w(2), &fetched.to_le_bytes());
            }
            if fetched == wanted { S_OK } else { S_FALSE }
        }
        "Skip" => {
            let skipped = q(0).min(1u32.saturating_sub(face.position));
            if let Some(o) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&this) {
                o.position += q(0);
            }
            if skipped == q(0) { S_OK } else { S_FALSE }
        }
        "Reset" => {
            // An enumerator of nothing stays so (no network then).
            if network.is_some() {
                if let Some(o) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&this) {
                    o.position = 0;
                }
            }
            S_OK
        }
        "Clone" => {
            let va = new_face(ctx, memory, kind, face.position);
            put_ptr(memory, w(0), u64::from(va));
            S_OK
        }
        // IConnectionPointContainer::FindConnectionPoint(iid, &point).
        "FindConnectionPoint" => {
            let wanted = memory.read_bytes_at(w(0), 16).unwrap_or_default();
            match EVENTS.into_iter().find(|e| wanted == guid_bytes(&e.iid())) {
                Some(events) => {
                    let va = if face.inner != 0 {
                        agg_face(ctx, memory, face.inner, Kind::Point(events))
                    } else {
                        singleton(ctx, memory, Kind::Point(events))
                    };
                    put_ptr(memory, w(1), u64::from(va));
                    S_OK
                }
                None => {
                    put_ptr(memory, w(1), 0);
                    CONNECT_E_NOCONNECTION
                }
            }
        }
        "GetConnectionInterface" => {
            let Kind::Point(events) = kind else { return Some(ApiOutcome::wide(E_INVALIDARG, count)) };
            if w(0) == 0 {
                E_POINTER
            } else {
                let _ = memory.write_bytes_at(w(0), &guid_bytes(&events.iid()));
                S_OK
            }
        }
        "GetConnectionPointContainer" => {
            let va = if face.inner != 0 {
                let outer = ctx.shared.borrow().ext.get::<State>().aggregates.get(&face.inner).map_or(0, |a| a.outer);
                let _ = sink_call(memory, outer, 1, &[]);
                agg_face(ctx, memory, face.inner, Kind::Container)
            } else {
                singleton(ctx, memory, Kind::Container)
            };
            put_ptr(memory, w(0), u64::from(va));
            S_OK
        }
        // (sink, &cookie): the sink as the events' interface (its
        // QueryInterface, which holds it), told at each change.
        "Advise" => {
            let Kind::Point(events) = kind else { return Some(ApiOutcome::wide(E_INVALIDARG, count)) };
            advise(ctx, memory, events, args.first().copied().unwrap_or(0), w(1))
        }
        "Unadvise" => {
            let cookie = q(0);
            let sink = ctx.shared.borrow_mut().ext.get_mut::<State>().sinks.remove(&cookie);
            match sink {
                Some((sink, copy)) => {
                    watch::remove(ctx, u64::from(cookie) | COOKIE, None);
                    if copy != 0 {
                        ctx.shared.borrow_mut().heap.free(copy);
                    }
                    let _ = sink_call(memory, sink, 2, &[]);
                    S_OK
                }
                None => CONNECT_E_NOCONNECTION,
            }
        }
        _ => E_NOTIMPL,
    };
    Some(ApiOutcome::wide(value, count))
}

/// A sink's listener's owner: its cookie, apart from IP Helper's handles.
const COOKIE: u64 = 1 << 41;

fn advise(ctx: &ApiContext, memory: &mut dyn GuestMemory, events: Events, sink: u64, cookie_out: u64) -> u64 {
    if sink == 0 || cookie_out == 0 {
        return E_POINTER;
    }
    // QueryInterface(the events' IID, &interface): the sink held.
    let Some(scratch) = ctx.shared.borrow_mut().heap.alloc(32) else { return CONNECT_E_CANNOTCONNECT };
    let _ = memory.write_bytes(scratch, &guid_bytes(&events.iid()));
    let _ = memory.write_u64(scratch + 16, 0);
    let asked = sink_call(memory, sink, 0, &[u64::from(scratch), u64::from(scratch + 16)]);
    let held = memory.read_ptr(scratch + 16).unwrap_or(0);
    ctx.shared.borrow_mut().heap.free(scratch);
    if asked != Some(0) || held == 0 {
        let _ = memory.write_bytes_at(cookie_out, &0u32.to_le_bytes());
        return CONNECT_E_CANNOTCONNECT;
    }
    let network = network_now();
    let copy = ctx.shared.borrow_mut().heap.alloc(16).unwrap_or(0);
    let cookie = {
        let mut shared = ctx.shared.borrow_mut();
        let state = shared.ext.get_mut::<State>();
        state.next_cookie += 1;
        let cookie = state.next_cookie;
        state.sinks.insert(cookie, (held, copy));
        cookie
    };
    let (topic, target) = events.listener(held, network.as_ref().map(|n| n.id).unwrap_or_default(), network.as_ref().map(|n| n.connection).unwrap_or_default(), copy);
    watch::add(ctx, memory, topic, target, u64::from(cookie) | COOKIE, false);
    let _ = memory.write_bytes_at(cookie_out, &cookie.to_le_bytes());
    S_OK
}

#[cfg(test)]
mod tests;
