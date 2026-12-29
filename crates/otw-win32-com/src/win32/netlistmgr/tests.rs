#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::Sparse;

/// A process whose calls into its code are noted; a QueryInterface
/// (three arguments) answers with the object itself.
struct Program {
    memory: Sparse,
    calls: Vec<(u64, Vec<u64>)>,
    threads: Vec<(u32, u32)>,
}

impl GuestMemory for Program {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.calls.push((func, args.to_vec()));
        if args.len() == 3 {
            let _ = self.memory.write_ptr(args[2] as u32, args[0]);
        }
        Some(0)
    }
    fn create_thread(&mut self, entry: u32, param: u32, _stack_size: u32) -> Option<u32> {
        self.threads.push((entry, param));
        Some(9)
    }
}

const CARD_MAC: [u8; 6] = [0x52, 0x54, 0, 0x12, 0x34, 0x56];

fn on_network(on: bool) {
    let card = netcfg::CardStatus {
        driver: "virtio-net".into(),
        mac: CARD_MAC,
        link: on,
        address: on.then(|| (std::net::Ipv4Addr::new(10, 0, 2, 15), 24)),
        gateway: Some(std::net::Ipv4Addr::new(10, 0, 2, 2)),
        ..netcfg::CardStatus::default()
    };
    netcfg::set_test_cards(Some(vec![card]));
}

fn process(ptr_size: u32) -> (ApiContext, Program) {
    let mut ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = ptr_size == 8;
    let procs: HashMap<String, u32> = entry_names()
        .into_iter()
        .chain([watch::THREAD.to_string()])
        .enumerate()
        .map(|(i, name)| (name, 0x7100_0000 + 4 * i as u32))
        .collect();
    ctx.builtin = std::rc::Rc::new(procs);
    (ctx, Program { memory: Sparse::new(ptr_size), calls: Vec::new(), threads: Vec::new() })
}

/// `object`'s method `name` (its kind found from its vtable).
fn method(ctx: &ApiContext, m: &mut Program, object: u32, name: &str, args: &[u64]) -> u64 {
    let kind = ctx.shared.borrow().ext.get::<State>().objects[&object].kind;
    let all: Vec<u64> = core::iter::once(u64::from(object)).chain(args.iter().copied()).collect();
    let outcome = call(ctx, m, &entry_name(kind, name), &all).unwrap();
    outcome.wide.unwrap()
}

fn iid_at(m: &mut Program, at: u32, iid: &str) -> u64 {
    let _ = m.write_bytes(at, &guid_bytes(iid));
    u64::from(at)
}

fn ptr(m: &mut Program, at: u32) -> u32 {
    m.read_ptr(at).unwrap() as u32
}

#[test]
fn a_program_reads_the_internet_and_the_cost_from_the_manager() {
    // Firefox and Chromium: CoCreateInstance(CLSID_NetworkListManager,
    // IID_INetworkListManager), then GetConnectivity / IsConnectedToInternet,
    // and INetworkCostManager::GetCost (#577, #574).
    on_network(true);
    status::set_metered(false);
    let (ctx, mut m) = process(8);
    let iid = iid_at(&mut m, 0x1000, &nlm(0));
    assert_eq!(create(&ctx, &mut m, 0, &guid_bytes(&nlm(0)), 0x2000), 0);
    let manager = ptr(&mut m, 0x2000);
    assert_eq!(method(&ctx, &mut m, manager, "GetConnectivity", &[0x3000]), S_OK);
    assert_eq!(m.read_u32(0x3000), Some(status::NLM_CONNECTIVITY_IPV4_INTERNET));
    assert_eq!(method(&ctx, &mut m, manager, "get_IsConnectedToInternet", &[0x3010]), S_OK);
    assert_eq!(m.read_bytes(0x3010, 2).unwrap(), [0xFF, 0xFF], "VARIANT_TRUE");
    // The cost manager is the same object: IUnknown agrees.
    iid_at(&mut m, 0x1010, &nlm(8));
    assert_eq!(method(&ctx, &mut m, manager, "QueryInterface", &[0x1010, 0x2008]), S_OK);
    let costs = ptr(&mut m, 0x2008);
    assert_ne!(costs, manager);
    iid_at(&mut m, 0x1020, IUNKNOWN);
    method(&ctx, &mut m, manager, "QueryInterface", &[0x1020, 0x2010]);
    method(&ctx, &mut m, costs, "QueryInterface", &[0x1020, 0x2018]);
    assert_eq!(ptr(&mut m, 0x2010), ptr(&mut m, 0x2018));
    assert_eq!(method(&ctx, &mut m, costs, "QueryInterface", &[iid, 0x2020]), S_OK);
    assert_eq!(ptr(&mut m, 0x2020), manager);
    assert_eq!(method(&ctx, &mut m, costs, "GetCost", &[0x3020, 0]), S_OK);
    assert_eq!(m.read_u32(0x3020), Some(status::NLM_CONNECTION_COST_UNRESTRICTED));
    // Metered (the network panel's switch): FIXED.
    status::set_metered(true);
    method(&ctx, &mut m, costs, "GetCost", &[0x3020, 0]);
    assert_eq!(m.read_u32(0x3020), Some(status::NLM_CONNECTION_COST_FIXED));
    // No data plan known.
    assert_eq!(method(&ctx, &mut m, costs, "GetDataPlanStatus", &[0x3100, 0]), S_OK);
    assert_eq!(m.read_bytes(0x3100, 16).unwrap(), netcfg::guid_bytes(&netcfg::guid(&CARD_MAC)));
    assert_eq!(m.read_u32(0x3100 + 32), Some(NLM_UNKNOWN_DATAPLAN_STATUS), "no data limit");
    // Something else: E_NOINTERFACE.
    iid_at(&mut m, 0x1030, "00000000-0000-0000-0000-000000000001");
    assert_eq!(method(&ctx, &mut m, manager, "QueryInterface", &[0x1030, 0x2028]), E_NOINTERFACE);
}

#[test]
fn the_one_network_and_its_connection_are_listed() {
    // Firefox's network ID: GetNetworks(CONNECTED), each network's ID and
    // its connections' adapters.
    on_network(true);
    status::set_metered(true);
    let (ctx, mut m) = process(8);
    create(&ctx, &mut m, 0, &guid_bytes(&nlm(0)), 0x2000);
    let manager = ptr(&mut m, 0x2000);
    assert_eq!(method(&ctx, &mut m, manager, "GetNetworks", &[1, 0x2100]), S_OK);
    let networks = ptr(&mut m, 0x2100);
    assert_eq!(method(&ctx, &mut m, networks, "Next", &[2, 0x2200, 0x2300]), S_FALSE, "one of two");
    assert_eq!(m.read_u32(0x2300), Some(1));
    let network = ptr(&mut m, 0x2200);
    assert_eq!(method(&ctx, &mut m, networks, "Next", &[1, 0x2208, 0x2300]), S_FALSE);
    assert_eq!(m.read_u32(0x2300), Some(0), "the end");
    method(&ctx, &mut m, networks, "Reset", &[]);
    assert_eq!(method(&ctx, &mut m, networks, "Next", &[1, 0x2208, 0]), S_OK);
    assert_eq!(method(&ctx, &mut m, network, "GetName", &[0x2400]), S_OK);
    let name = ptr(&mut m, 0x2400);
    assert_eq!(m.read_u32(name - 4), Some(14), "a BSTR's length");
    assert_eq!(String::from_utf16_lossy(&crate::win32::unicode::read_wstr(&mut m, name)), "Network");
    method(&ctx, &mut m, network, "GetNetworkId", &[0x2500]);
    let id = m.read_bytes(0x2500, 16).unwrap();
    assert_ne!(id, [0u8; 16]);
    // GetNetwork(that ID): the same network; by value, a pointer for a
    // 64-bit program.
    assert_eq!(method(&ctx, &mut m, manager, "GetNetwork", &[0x2500, 0x2600]), S_OK);
    assert_eq!(ptr(&mut m, 0x2600), network);
    // Its connection, whose cost is the connection's.
    assert_eq!(method(&ctx, &mut m, network, "GetNetworkConnections", &[0x2700]), S_OK);
    let connections = ptr(&mut m, 0x2700);
    assert_eq!(method(&ctx, &mut m, connections, "Next", &[1, 0x2800, 0]), S_OK);
    let connection = ptr(&mut m, 0x2800);
    method(&ctx, &mut m, connection, "GetAdapterId", &[0x2900]);
    assert_eq!(m.read_bytes(0x2900, 16).unwrap(), netcfg::guid_bytes(&netcfg::guid(&CARD_MAC)));
    iid_at(&mut m, 0x1000, &nlm(0x0A));
    assert_eq!(method(&ctx, &mut m, connection, "QueryInterface", &[0x1000, 0x2a00]), S_OK);
    let cost = ptr(&mut m, 0x2a00);
    method(&ctx, &mut m, cost, "GetCost", &[0x2b00]);
    assert_eq!(m.read_u32(0x2b00), Some(status::NLM_CONNECTION_COST_FIXED));
}

#[test]
fn without_a_network_it_is_disconnected_and_costs_nothing_known() {
    on_network(false);
    status::set_metered(true);
    let (ctx, mut m) = process(8);
    create(&ctx, &mut m, 0, &guid_bytes(&nlm(8)), 0x2000);
    let costs = ptr(&mut m, 0x2000);
    method(&ctx, &mut m, costs, "GetCost", &[0x3000, 0]);
    assert_eq!(m.read_u32(0x3000), Some(status::NLM_CONNECTION_COST_UNKNOWN));
    iid_at(&mut m, 0x1000, &nlm(0));
    method(&ctx, &mut m, costs, "QueryInterface", &[0x1000, 0x2008]);
    let manager = ptr(&mut m, 0x2008);
    method(&ctx, &mut m, manager, "GetConnectivity", &[0x3000]);
    assert_eq!(m.read_u32(0x3000), Some(status::NLM_CONNECTIVITY_DISCONNECTED));
    method(&ctx, &mut m, manager, "get_IsConnected", &[0x3010]);
    assert_eq!(m.read_bytes(0x3010, 2).unwrap(), [0, 0]);
    method(&ctx, &mut m, manager, "GetNetworks", &[3, 0x2100]);
    let networks = ptr(&mut m, 0x2100);
    assert_eq!(method(&ctx, &mut m, networks, "Next", &[1, 0x2200, 0x2300]), S_FALSE);
    assert_eq!(m.read_u32(0x2300), Some(0));
}

#[test]
fn a_sink_is_held_from_advise_to_unadvise_and_told_by_the_network_thread() {
    // Chromium's cost notifier: FindConnectionPoint(INetworkCostManagerEvents),
    // Advise(sink): the sink is asked for the events' interface (held), a
    // listener of the cost is kept and the process's network thread
    // started; Unadvise releases it.
    on_network(true);
    let (ctx, mut m) = process(8);
    create(&ctx, &mut m, 0, &guid_bytes(ICONNECTION_POINT_CONTAINER), 0x2000);
    let container = ptr(&mut m, 0x2000);
    iid_at(&mut m, 0x1000, &nlm(0x09));
    assert_eq!(method(&ctx, &mut m, container, "FindConnectionPoint", &[0x1000, 0x2008]), S_OK);
    let point = ptr(&mut m, 0x2008);
    method(&ctx, &mut m, point, "GetConnectionInterface", &[0x2010]);
    assert_eq!(m.read_bytes(0x2010, 16).unwrap(), guid_bytes(&nlm(0x09)));
    // The sink: an object whose vtable is at 0x5100.
    let _ = m.write_ptr(0x5000, 0x5100);
    for i in 0..5u32 {
        let _ = m.write_ptr(0x5100 + 8 * i, 0x6000 + u64::from(i));
    }
    assert_eq!(method(&ctx, &mut m, point, "Advise", &[0x5000, 0x2020]), S_OK);
    let cookie = m.read_u32(0x2020).unwrap();
    assert_ne!(cookie, 0);
    assert_eq!(m.calls[0].0, 0x6000, "QueryInterface");
    assert_eq!(m.read_bytes(m.calls[0].1[1] as u32, 16).unwrap_or_default().len(), 16);
    assert_eq!(m.threads.len(), 1, "the network thread");
    let listeners: Vec<watch::Listener> = ctx.shared.borrow().ext.get::<watch::Watch>().listeners.values().cloned().collect();
    assert_eq!(listeners.len(), 1);
    assert_eq!(listeners[0].topic, watch::Topic::Cost);
    assert_eq!(listeners[0].target, watch::Target::Sink { sink: 0x5000, index: 3, guid: None, null: true });
    // Another IID: no such connection point.
    iid_at(&mut m, 0x1010, IUNKNOWN);
    assert_eq!(method(&ctx, &mut m, container, "FindConnectionPoint", &[0x1010, 0x2028]), CONNECT_E_NOCONNECTION);
    assert_eq!(method(&ctx, &mut m, point, "Unadvise", &[u64::from(cookie)]), S_OK);
    assert_eq!(m.calls.last().unwrap(), &(0x6002, vec![0x5000]), "Release");
    assert!(ctx.shared.borrow().ext.get::<watch::Watch>().listeners.is_empty());
    assert_eq!(method(&ctx, &mut m, point, "Unadvise", &[u64::from(cookie)]), CONNECT_E_NOCONNECTION);
}

#[test]
fn a_32_bit_program_passes_a_guid_in_four_stack_slots() {
    on_network(true);
    assert_eq!(arg_count32("NL_Manager_GetNetwork"), Some(6));
    assert_eq!(arg_count("NL_Manager_GetNetwork"), Some(3));
    assert_eq!(arg_count32("NL_Manager_Invoke"), Some(9));
    assert_eq!(arg_count32("NL_PointList_Advise"), Some(3));
    assert_eq!(arg_count32("NL_Nothing_Advise"), None);
    let (ctx, mut m) = process(4);
    create(&ctx, &mut m, 0, &guid_bytes(&nlm(0)), 0x2000);
    let manager = m.read_u32(0x2000).unwrap();
    assert_eq!(m.read_u32(0x2004), Some(0), "a 4-byte pointer");
    let vtable = m.read_u32(manager).unwrap();
    assert_eq!(m.read_u32(vtable + 4 * 13), Some(ctx.builtin_proc("NL_Manager_GetConnectivity")));
    let network = network_now().unwrap();
    let words: Vec<u64> = network.id.chunks_exact(4).map(|w| u64::from(u32::from_le_bytes([w[0], w[1], w[2], w[3]]))).collect();
    let mut args = vec![u64::from(manager)];
    args.extend(&words);
    args.push(0x3000);
    let outcome = call(&ctx, &mut m, "NL_Manager_GetNetwork", &args).unwrap();
    assert_eq!((outcome.wide, outcome.arg_count), (Some(S_OK), 6));
    assert_ne!(m.read_u32(0x3000), Some(0));
}

#[test]
fn a_network_is_named_for_its_wifi_and_keeps_its_id() {
    let card = netcfg::CardStatus { mac: CARD_MAC, link: true, address: Some(([10, 0, 0, 5].into(), 24)), ..netcfg::CardStatus::default() };
    let wifi = crate::platform::wifi::Status::default();
    let cable = network_of(&[card.clone()], &wifi).unwrap();
    assert_eq!(cable.name, "Network");
    assert_eq!(network_of(&[card.clone()], &wifi).unwrap().id, cable.id, "the same each time");
    assert_eq!(cable.id[7] & 0xF0, 0x40, "a version 4 GUID");
    let link = crate::platform::wifi::Link { ssid: "Cafe".into(), ..Default::default() };
    let wifi = crate::platform::wifi::Status { present: true, mac: CARD_MAC, state: crate::platform::wifi::State::Connected(link), ..Default::default() };
    let cafe = network_of(&[card.clone()], &wifi).unwrap();
    assert_eq!(cafe.name, "Cafe");
    assert_ne!(cafe.id, cable.id);
    assert_eq!(network_of(&[netcfg::CardStatus { link: false, ..card }], &wifi), None);
}

/// A 64-bit program whose IIDs, out pointers, sink and cookie are on its
/// heap above 4 GiB (#1653): CoCreateInstance through the leaves' classes
/// gives the manager whole at the out pointer (the IID and slot staged
/// below 4 GiB for the leaf), its methods write their out pointers whole,
/// and Advise asks the whole sink and writes the cookie whole.
#[test]
fn a_64_bit_program_s_pointers_above_4_gib_reach_the_manager_whole() {
    use crate::win32::nt6::testing::High;
    use crate::win32::nt6::typeinfo::read_ptr;
    const IID_AT: u64 = 0x2_0000_1000;
    const OUT: u64 = 0x2_0000_2000;
    const SINK: u64 = 0x2_0000_5000;
    on_network(true);
    let (ctx, _) = process(8);
    let mut m = High::new();
    let _ = m.write_bytes_at(IID_AT, &guid_bytes(ICONNECTION_POINT_CONTAINER));
    let clsid = guid_bytes(CLSID);
    assert_eq!(crate::win32::dlls::registry::create_instance(&ctx, &mut m, &clsid, 0, IID_AT, OUT), Some(0));
    let container = read_ptr(&mut m, OUT);
    assert!(container != 0 && container < 1 << 32, "{container:#x}");
    assert_eq!(m.read_bytes(OUT as u32, 8), Some(vec![0; 8]), "nothing at the low half");
    let method = |m: &mut High, object: u64, name: &str, args: &[u64]| {
        let kind = ctx.shared.borrow().ext.get::<State>().objects[&(object as u32)].kind;
        let all: Vec<u64> = core::iter::once(object).chain(args.iter().copied()).collect();
        call(&ctx, m, &entry_name(kind, name), &all).unwrap().wide.unwrap()
    };
    let _ = m.write_bytes_at(IID_AT, &guid_bytes(&nlm(0x09)));
    assert_eq!(method(&mut m, container, "FindConnectionPoint", &[IID_AT, OUT + 8]), S_OK);
    let point = read_ptr(&mut m, OUT + 8);
    assert_ne!(point, 0);
    assert_eq!(method(&mut m, point, "GetConnectionInterface", &[OUT + 16]), S_OK);
    assert_eq!(m.read_bytes_at(OUT + 16, 16), Some(guid_bytes(&nlm(0x09)).to_vec()));
    // The sink: its QueryInterface gives itself.
    let sink: Vec<u64> = (0..5).map(|i| 0x3_0000_0000 + 0x10 * i).collect();
    m.object(SINK, 0x2_0000_5100, &sink);
    m.answers.push((sink[0], 2, SINK));
    m.take_calls();
    assert_eq!(method(&mut m, point, "Advise", &[SINK, OUT + 32]), S_OK);
    let cookie = m.read_bytes_at(OUT + 32, 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap();
    assert_ne!(cookie, 0);
    let calls = m.take_calls();
    assert_eq!(calls[0].0, sink[0], "QueryInterface, through the whole vtable: {calls:x?}");
    assert_eq!(calls[0].1[0], SINK);
    assert_eq!(method(&mut m, point, "Unadvise", &[u64::from(cookie)]), S_OK);
    assert!(m.take_calls().iter().any(|(at, args)| *at == sink[2] && args[..] == [SINK]), "Release");
}

/// `nlm1851.c` (#1851) replayed against what Windows printed
/// (`testdata/nlm1851-windows.txt`, Server 2025 x64; 2022 and x86 the
/// same): an enumerator with nothing more gives S_FALSE, a count of 0 and
/// a NULL slot, and so again; the slot is not left as it was (Qt's network
/// information asked for networks until it got a NULL one, for ever).
/// Its `-two` lines (Next(2) after a Reset) and the runner's counts are
/// not replayed.
fn enumerators_end(ptr_size: u32) {
    const KEPT: u64 = 0x1234;
    const UNSET: u32 = 0xcdcd_cdcd;
    const SLOT: u32 = 0x2200;
    const COUNT: u32 = 0x2300;
    on_network(true);
    let (ctx, mut m) = process(ptr_size);
    create(&ctx, &mut m, 0, &guid_bytes(&nlm(0)), 0x2000);
    let manager = ptr(&mut m, 0x2000);
    let mut out = String::new();
    let slot = |m: &mut Program| match m.read_ptr(SLOT).unwrap() {
        0 => "null",
        KEPT => "kept",
        _ => "obj",
    };
    for (label, flags, counted) in [("all", 3u64, true), ("all-nocount", 3, false), ("connected", 1, false)] {
        let hr = method(&ctx, &mut m, manager, "GetNetworks", &[flags, 0x2100]);
        out += &format!("nlm-{label}-get hr=0x{hr:08x}\n");
        let list = ptr(&mut m, 0x2100);
        for round in 0..3 {
            m.write_ptr(SLOT, KEPT).unwrap();
            m.write_u32(COUNT, UNSET).unwrap();
            let hr = method(&ctx, &mut m, list, "Next", &[1, u64::from(SLOT), if counted { u64::from(COUNT) } else { 0 }]);
            if hr == S_OK && slot(&mut m) == "obj" {
                continue;
            }
            let state = slot(&mut m);
            if counted {
                out += &format!("nlm-{label}-end hr=0x{hr:08x} fetched={} slot={state}\n", m.read_u32(COUNT).unwrap());
            } else {
                out += &format!("nlm-{label}-end hr=0x{hr:08x} slot={state}\n");
            }
            m.write_ptr(SLOT, KEPT).unwrap();
            let hr = method(&ctx, &mut m, list, "Next", &[1, u64::from(SLOT), if counted { u64::from(COUNT) } else { 0 }]);
            out += &format!("nlm-{label}-again hr=0x{hr:08x} slot={}\n", slot(&mut m));
            assert!(round > 0, "the one network first");
            break;
        }
    }
    let hr = method(&ctx, &mut m, manager, "GetNetworkConnections", &[0x2100]);
    out += &format!("nlm-conn-get hr=0x{hr:08x}\n");
    let list = ptr(&mut m, 0x2100);
    for _ in 0..3 {
        m.write_ptr(SLOT, KEPT).unwrap();
        let hr = method(&ctx, &mut m, list, "Next", &[1, u64::from(SLOT), 0]);
        if hr == S_OK && slot(&mut m) == "obj" {
            continue;
        }
        out += &format!("nlm-conn-end hr=0x{hr:08x} slot={}\n", slot(&mut m));
        break;
    }
    let windows: Vec<&str> = include_str!("testdata/nlm1851-windows.txt")
        .lines()
        .filter(|l| ["-get ", "-end ", "-again "].iter().any(|k| l.contains(k)))
        .collect();
    let ours: Vec<&str> = out.lines().collect();
    assert_eq!(ours, windows);
}

#[test]
fn an_enumerator_at_its_end_gives_s_false_and_a_null_slot_64() {
    enumerators_end(8);
}

#[test]
fn an_enumerator_at_its_end_gives_s_false_and_a_null_slot_32() {
    enumerators_end(4);
}

#[test]
fn an_outer_object_aggregates_the_network_list_manager() {
    use crate::win32::nt6::testing::High;
    use crate::win32::nt6::typeinfo::read_ptr;
    const HIGH_OUTER: u64 = 0x2_0000_5000;
    const IID_AT: u64 = 0x2_0000_6000;
    const HIGH_OUT: u64 = 0x2_0000_7000;
    on_network(true);
    status::set_metered(false);
    let (ctx, _) = process(8);
    let mut m = High::new();
    let outer_vt = [0x3_0000_0100u64, 0x3_0000_0110, 0x3_0000_0120];
    m.object(HIGH_OUTER, 0x2_0000_5100, &outer_vt);
    m.answers.push((outer_vt[0], 2, HIGH_OUTER));

    // Standalone manager stays independent of aggregated instances.
    assert_eq!(create(&ctx, &mut m, 0, &guid_bytes(&nlm(0)), 0x400), 0);
    let standalone = read_ptr(&mut m, 0x400);

    assert_eq!(create(&ctx, &mut m, HIGH_OUTER, &guid_bytes(&nlm(0)), 0x500), CLASS_E_NOAGGREGATION);
    assert_eq!(read_ptr(&mut m, 0x500), 0);
    assert_eq!(create(&ctx, &mut m, HIGH_OUTER, &guid_bytes(IUNKNOWN), 0x500), 0);
    let inner = read_ptr(&mut m, 0x500);
    assert_ne!(inner, standalone);
    assert!(m.take_calls().is_empty());

    let call_face = |m: &mut High, object: u64, name: &str, args: &[u64]| {
        let kind = ctx.shared.borrow().ext.get::<State>().objects[&(object as u32)].kind;
        let all: Vec<u64> = core::iter::once(object).chain(args.iter().copied()).collect();
        call(&ctx, m, &entry_name(kind, name), &all).unwrap().wide.unwrap()
    };

    let _ = m.write_bytes_at(IID_AT, &guid_bytes(IUNKNOWN));
    assert_eq!(call_face(&mut m, inner, "QueryInterface", &[IID_AT, HIGH_OUT]), S_OK);
    assert_eq!(read_ptr(&mut m, HIGH_OUT), inner);
    assert_eq!(call_face(&mut m, inner, "Release", &[]), 1);
    assert!(m.take_calls().is_empty());

    for iid in [nlm(0), nlm(8), ICONNECTION_POINT_CONTAINER.to_owned()] {
        let _ = m.write_bytes_at(IID_AT, &guid_bytes(&iid));
        assert_eq!(call_face(&mut m, inner, "QueryInterface", &[IID_AT, HIGH_OUT]), S_OK);
        let face = read_ptr(&mut m, HIGH_OUT);
        assert!(face != 0 && face != inner && face != standalone);
        assert_eq!(m.take_calls(), [(outer_vt[1], vec![HIGH_OUTER])]);

        let _ = m.write_bytes_at(IID_AT, &guid_bytes(IUNKNOWN));
        assert_eq!(call_face(&mut m, face, "QueryInterface", &[IID_AT, HIGH_OUT + 8]), S_OK);
        assert_eq!(read_ptr(&mut m, HIGH_OUT + 8), HIGH_OUTER);
        assert_eq!(call_face(&mut m, face, "AddRef", &[]), 0);
        assert_eq!(call_face(&mut m, face, "Release", &[]), 0);
        assert_eq!(
            m.take_calls(),
            [(outer_vt[0], vec![HIGH_OUTER, IID_AT, HIGH_OUT + 8]), (outer_vt[1], vec![HIGH_OUTER]), (outer_vt[2], vec![HIGH_OUTER])]
        );
    }
    // Standalone manager still does not call outer.
    assert_eq!(call_face(&mut m, standalone, "AddRef", &[]), 1);
    assert!(m.take_calls().is_empty());

    assert_eq!(call_face(&mut m, inner, "Release", &[]), 0);
    assert!(ctx.shared.borrow().ext.get::<State>().aggregates.is_empty());
}
