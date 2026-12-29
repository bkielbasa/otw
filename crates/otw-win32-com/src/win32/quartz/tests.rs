//! The probe's rounds played and two against the same filters, line by
//! line as Windows had them; the classes, their aggregation and their
//! registration.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::test_support::*;
use super::*;

const PLAY: &str = include_str!("testdata/graph2756-play.txt");
const TWO: &str = include_str!("testdata/graph2756-two.txt");

pub const GRAPH: &str = "E436EBB3-524F-11CE-9F53-0020AF0BA770";
const IID_GRAPH2: &str = "36B73882-C2C8-11CF-8B46-00805F6CEF60";

/// The probe's program: the graph, and what it wrote.
pub struct Program<'a> {
    pub world: World<'a>,
    pub graph: u64,
}

impl<'a> Program<'a> {
    pub fn new(ctx: &'a ApiContext, ptr: u32) -> Program<'a> {
        let mut world = World::new(ctx, ptr);
        let graph = world.create(GRAPH, 0, IID_GRAPH2).unwrap();
        Program { world, graph }
    }

    /// The graph's interface.
    pub fn face(&mut self, iface: Iface) -> u64 {
        let id = Mem::new(self.world.ctx, &mut self.world).ours(self.graph).unwrap();
        Mem::new(self.world.ctx, &mut self.world).face(id, iface)
    }

    pub fn on(&mut self, iface: Iface, method: &str, args: &[u64]) -> u32 {
        let face = self.face(iface);
        self.world.call(face, iface, method, args)
    }

    fn put(&mut self, line: String) {
        self.world.log.push(line);
    }

    /// The call, and what the probe prints of it: `label hr=...`.
    fn say(&mut self, label: &str, iface: Iface, method: &str, args: &[u64]) {
        let hr = self.on(iface, method, args);
        self.put(format!("{label} hr={}", hex(hr)));
    }

    fn add(&mut self, label: &str, filter: u64, name: Option<&str>) {
        let name = name.map_or(0, |name| self.world.text(AT + 0x100, name));
        self.say(label, Iface::Graph, "AddFilter", &[filter, name]);
    }

    fn list(&mut self, when: &str) {
        assert_eq!(self.on(Iface::Graph, "EnumFilters", &[AT + 0x40]), S_OK);
        let list = self.world.ptr_at(AT + 0x40);
        let mut names = String::new();
        while self.world.call(list, Iface::EnumFilters, "Next", &[1, AT + 0x48, 0]) == S_OK {
            let filter = self.world.ptr_at(AT + 0x48);
            let ctx = self.world.ctx;
            let id = Mem::new(ctx, &mut self.world).ours(self.graph).unwrap();
            let mut mem = Mem::new(ctx, &mut self.world);
            let name = mem.with_graph(id, |g| g.filters.iter().find(|f| f.filter == filter).unwrap().name.clone()).unwrap();
            mem.release(filter);
            names += &format!(" [{}]", String::from_utf16_lossy(&name));
        }
        self.world.call(list, Iface::EnumFilters, "Release", &[]);
        self.put(format!("{when} filters:{names}"));
    }

    fn pump(&mut self) {
        while let Some((w, l)) = self.world.posted.pop_front() {
            self.put(format!("  window told wparam={w} lparam={l}"));
        }
    }

    fn state(&mut self, when: &str, ms: u64) {
        let hr = self.on(Iface::Control, "GetState", &[ms, AT + 0x50]);
        let state = self.world.u32(AT + 0x50);
        self.put(format!("{when} GetState({ms}) hr={} {state}", hex(hr)));
    }

    /// The next event: its code and parameters as the probe prints them.
    fn event(&mut self) -> Result<String, u32> {
        let hr = self.on(Iface::Event, "GetEvent", &[AT + 0x60, AT + 0x68, AT + 0x70, 100]);
        if hr != S_OK {
            return Err(hr);
        }
        let (code, a, b) = (self.world.u32(AT + 0x60), self.world.ptr_at(AT + 0x68), self.world.ptr_at(AT + 0x70));
        let text = |value: u64| if value < 10 { value.to_string() } else { "some".to_owned() };
        assert_eq!(self.on(Iface::Event, "FreeEventParams", &[u64::from(code), a, b]), S_OK);
        Ok(format!("{code:#x} a={} b={}", text(a), text(b)))
    }

    fn events(&mut self, when: &str) {
        loop {
            match self.event() {
                Ok(event) => self.put(format!("{when} event {event}")),
                Err(hr) => return self.put(format!("{when} no more events hr={}", hex(hr))),
            }
        }
    }

    fn user_event(&mut self) {
        let event = self.event().unwrap();
        self.put(format!("user GetEvent hr=0 code={event}"));
    }

    fn wait(&mut self, label: &str) {
        let hr = self.on(Iface::Event, "WaitForCompletion", &[100, AT + 0x50]);
        let code = self.world.u32(AT + 0x50);
        self.put(format!("{label} hr={} {}", hex(hr), hex(code)));
    }

    /// The position: in tenths of a second, or as it is.
    fn position(&mut self, when: &str, tenths: bool) {
        let hr = self.on(Iface::Seeking, "GetCurrentPosition", &[AT + 0x50]);
        let at = self.world.u64(AT + 0x50) as i64;
        let text = if tenths { format!("tenths={}", (at + 500_000) / 1_000_000) } else { at.to_string() };
        self.put(format!("{when} GetCurrentPosition hr={} {text}", hex(hr)));
    }

    fn seek(&mut self, label: &str, to: u64, flags: u64, stop: bool) {
        self.world.put_u64(AT + 0x58, to);
        self.say(label, Iface::Seeking, "SetPositions", &[AT + 0x58, flags, if stop { AT + 0x58 } else { 0 }, 0]);
    }
}

fn play(ptr: u32) -> Vec<String> {
    let ctx = context(ptr);
    let mut p = Program::new(&ctx, ptr);
    let src = p.world.add(filter("src", false));
    let ren = p.world.add(Filter { has_seek: true, has_clock: true, ..filter("ren", true) });
    let other = p.world.add(filter("other", true));
    let (out, into, others) = (p.world.face(0, Kinds::Pin), p.world.face(1, Kinds::Pin), p.world.face(2, Kinds::Pin));

    p.say("SetNotifyWindow", Iface::Event, "SetNotifyWindow", &[WINDOW, 0x8000, 2756]);
    p.add("AddFilter src", src, Some("Source"));
    p.add("AddFilter ren", ren, Some("Renderer"));
    p.add("AddFilter same name", other, Some("Source"));
    p.list("three");
    p.say("RemoveFilter other", Iface::Graph, "RemoveFilter", &[other]);
    p.say("RemoveFilter other again", Iface::Graph, "RemoveFilter", &[other]);
    p.add("AddFilter no name", other, None);
    p.list("no name");
    p.say("RemoveFilter other", Iface::Graph, "RemoveFilter", &[other]);
    p.add("AddFilter empty name", other, Some(""));
    p.list("empty name");
    p.say("RemoveFilter other", Iface::Graph, "RemoveFilter", &[other]);
    let name = p.world.text(AT + 0x100, "Renderer");
    let hr = p.on(Iface::Graph, "FindFilterByName", &[name, AT + 0x50]);
    assert_eq!(p.world.ptr_at(AT + 0x50), ren);
    p.world.filters[1].refs -= 1;
    p.put(format!("FindFilterByName hr={} ren", hex(hr)));
    p.events("added");

    p.say("ConnectDirect in out", Iface::Graph, "ConnectDirect", &[into, out, 0]);
    p.world.filters[1].receive = 0x8004_022A;
    p.say("ConnectDirect refused", Iface::Graph, "ConnectDirect", &[out, into, 0]);
    p.world.filters[1].receive = S_OK;
    p.say("ConnectDirect not in the graph", Iface::Graph, "ConnectDirect", &[out, others, 0]);
    // (The probe disconnects the source's pin and the other's itself.)
    for pin in [out, others] {
        Mem::new(&ctx, &mut p.world).method(pin, graph::slot::PIN_DISCONNECT, "", &[]);
    }
    p.say("ConnectDirect", Iface::Graph, "ConnectDirect", &[out, into, 0]);
    p.list("connected");
    p.say("Reconnect", Iface::Graph, "Reconnect", &[out]);
    p.say("Disconnect src", Iface::Graph, "Disconnect", &[out]);
    p.say("Disconnect ren", Iface::Graph, "Disconnect", &[into]);
    p.say("Disconnect ren again", Iface::Graph, "Disconnect", &[into]);
    p.say("Connect", Iface::Graph, "Connect", &[out, into]);
    p.say("Connect again", Iface::Graph, "Connect", &[out, into]);
    p.events("connected");

    p.say("Pause", Iface::Control, "Pause", &[]);
    p.state("paused", 1000);
    p.say("Pause again", Iface::Control, "Pause", &[]);
    p.pump();
    p.events("paused");
    p.say("Run", Iface::Control, "Run", &[]);
    p.state("running", 1000);
    p.say("Run again", Iface::Control, "Run", &[]);
    p.world.now += 10_100_000;
    p.position("after 1 s", true);
    p.seek("SetPositions running", 20_000_000, 1, false);
    p.position("then", true);
    p.say("Pause", Iface::Control, "Pause", &[]);
    p.position("paused", true);
    p.seek("SetPositions paused", 30_000_000, 1, false);
    p.position("then", false);
    p.seek("SetPositions relative", 10_000_000, 2, false);
    p.seek("SetPositions returning time", 10_000_000, 13, true);
    p.say("SetRate(2)", Iface::Seeking, "SetRate", &[2f64.to_bits()]);
    let hr = p.on(Iface::Seeking, "GetRate", &[AT + 0x50]);
    let rate = f64::from_bits(p.world.u64(AT + 0x50));
    p.put(format!("GetRate hr={} {rate}", hex(hr)));
    p.say("SetRate(0)", Iface::Seeking, "SetRate", &[0]);
    p.say("SetRate(1)", Iface::Seeking, "SetRate", &[1f64.to_bits()]);
    p.say("Run", Iface::Control, "Run", &[]);
    p.pump();
    p.events("run");

    p.say("Notify(USER)", Iface::Sink, "Notify", &[0x8000, 5, 6]);
    p.pump();
    p.user_event();
    p.say("Notify(COMPLETE)", Iface::Sink, "Notify", &[1, 0, ren]);
    p.pump();
    p.events("complete");
    p.say("Notify(COMPLETE) twice", Iface::Sink, "Notify", &[1, 0, ren]);
    p.pump();
    p.wait("WaitForCompletion");
    p.events("complete twice");
    p.state("completed", 0);
    // (As long after the start as it was on Windows.)
    p.world.now += 100_000 + 10_060_000;
    p.position("completed", true);
    p.say("Stop", Iface::Control, "Stop", &[]);
    p.state("stopped", 1000);
    p.position("stopped", false);
    p.seek("SetPositions stopped", 0, 1, false);
    p.say("Stop again", Iface::Control, "Stop", &[]);
    p.say("Run from stopped", Iface::Control, "Run", &[]);
    p.say("Stop from running", Iface::Control, "Stop", &[]);

    p.world.filters[1].pause_answer = S_FALSE;
    p.world.filters[1].state_answer = control::VFW_S_STATE_INTERMEDIATE;
    p.say("Pause not ready", Iface::Control, "Pause", &[]);
    p.state("not ready", 0);
    p.state("not ready", 100);
    p.say("Run not ready", Iface::Control, "Run", &[]);
    p.state("run not ready", 100);
    p.pump();
    p.put("made ready".to_owned());
    p.world.filters[1].state_answer = S_OK;
    p.world.run_threads();
    p.pump();
    p.state("run ready", 1000);
    p.world.filters[1].pause_answer = S_OK;
    p.world.now += 100_000 + 1_460_000;
    p.say("Stop", Iface::Control, "Stop", &[]);

    p.say("StopWhenReady", Iface::Control, "StopWhenReady", &[]);
    p.pump();
    p.state("stop when ready", 1000);
    p.say("CancelDefaultHandling", Iface::Event, "CancelDefaultHandling", &[1]);
    p.on(Iface::Control, "Run", &[]);
    p.say("Notify(COMPLETE) not handled", Iface::Sink, "Notify", &[1, 0, ren]);
    p.pump();
    p.events("not handled");
    p.world.take_log()
}

#[test]
fn a_stream_played_sought_and_stopped_calls_its_filters_as_on_windows() {
    let windows = kept(PLAY);
    for ptr in [4, 8] {
        assert_same(&play(ptr), &windows);
    }
}

fn two(ptr: u32) -> Vec<String> {
    let ctx = context(ptr);
    let mut p = Program::new(&ctx, ptr);
    let seeks = |label, duration| Filter { has_seek: true, duration, stop: duration, ..filter(label, true) };
    let src = p.world.add(filter("src", false));
    let ren = p.world.add(seeks("ren", 50_000_000));
    let src2 = p.world.add(filter("src2", false));
    let ren2 = p.world.add(seeks("ren2", 70_000_000));
    for (filter, name) in [(src, "Source"), (ren, "Renderer"), (src2, "Source 2"), (ren2, "Renderer 2")] {
        p.add("", filter, Some(name));
    }
    for (from, to) in [(0, 1), (2, 3)] {
        let pins = [p.world.face(from, Kinds::Pin), p.world.face(to, Kinds::Pin), 0];
        p.say("", Iface::Graph, "ConnectDirect", &pins);
    }
    p.world.take_log();
    p.list("two");
    p.put("-- two streams".to_owned());
    let hr = p.on(Iface::Seeking, "GetDuration", &[AT + 0x50]);
    let length = p.world.u64(AT + 0x50);
    p.put(format!("GetDuration hr={} {length}", hex(hr)));
    for method in ["GetPositions", "GetAvailable"] {
        let hr = p.on(Iface::Seeking, method, &[AT + 0x50, AT + 0x58]);
        let (a, b) = (p.world.u64(AT + 0x50), p.world.u64(AT + 0x58));
        p.put(format!("{method} hr={} {a} {b}", hex(hr)));
    }
    let seconds = |p: &mut Program, method: &str| {
        let hr = p.on(Iface::Position, method, &[AT + 0x50]);
        let value = f64::from_bits(p.world.u64(AT + 0x50));
        p.put(format!("{method} hr={} {value}", hex(hr)));
    };
    seconds(&mut p, "get_Duration");
    p.say("put_CurrentPosition", Iface::Position, "put_CurrentPosition", &[1.5f64.to_bits()]);
    seconds(&mut p, "get_CurrentPosition");
    seconds(&mut p, "get_StopTime");
    let hr = p.on(Iface::Position, "CanSeekForward", &[AT + 0x50]);
    let can = p.world.u32(AT + 0x50) as i32;
    p.put(format!("CanSeekForward hr={} {can}", hex(hr)));
    p.seek("SetPositions", 0, 1, false);
    p.say("Run", Iface::Control, "Run", &[]);
    p.say("Notify(COMPLETE) ren", Iface::Sink, "Notify", &[1, 0, ren]);
    p.events("one of two");
    p.wait("one of two WaitForCompletion");
    p.say("Notify(COMPLETE) ren2", Iface::Sink, "Notify", &[1, 0, ren2]);
    p.wait("both WaitForCompletion");
    p.events("both");
    p.put("-- sought after the end".to_owned());
    p.seek("SetPositions", 10_000_000, 1, false);
    let both = |p: &mut Program| {
        p.say("Notify(COMPLETE) ren", Iface::Sink, "Notify", &[1, 0, ren]);
        p.say("Notify(COMPLETE) ren2", Iface::Sink, "Notify", &[1, 0, ren2]);
    };
    both(&mut p);
    p.events("sought");
    p.put("-- paused and run after the end".to_owned());
    p.on(Iface::Control, "Pause", &[]);
    p.on(Iface::Control, "Run", &[]);
    both(&mut p);
    p.events("paused and run");
    let hr = p.on(Iface::Event, "GetEventHandle", &[AT + 0x50]);
    let handle = p.world.ptr_at(AT + 0x50);
    let set = |p: &Program| u32::from(p.world.events[&handle].0);
    let before = set(&p);
    p.on(Iface::Sink, "Notify", &[0x8000, 5, 6]);
    p.put(format!("GetEventHandle hr={} signalled={before} with an event={}", hex(hr), set(&p)));
    p.user_event();
    p.put(format!("after it={}", set(&p)));
    p.world.take_log()
}

#[test]
fn two_streams_are_as_long_as_the_longer_and_end_together() {
    let windows = kept(TWO);
    for ptr in [4, 8] {
        assert_same(&two(ptr), &windows);
    }
}

#[test]
fn the_filters_are_let_go_with_the_graph() {
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut p = Program::new(&ctx, ptr);
        let src = p.world.add(filter("src", false));
        let ren = p.world.add(Filter { has_seek: true, has_clock: true, ..filter("ren", true) });
        p.add("", src, Some("Source"));
        p.add("", ren, Some("Renderer"));
        let pins = [p.world.face(0, Kinds::Pin), p.world.face(1, Kinds::Pin), 0];
        p.say("", Iface::Graph, "ConnectDirect", &pins);
        p.on(Iface::Control, "Run", &[]);
        p.world.take_log();
        let graph = p.graph;
        assert_eq!(p.world.call(graph, Iface::Graph, "Release", &[]), 0);
        let log = p.world.take_log();
        for last in ["    ren JoinFilterGraph NULL (null)", "    src JoinFilterGraph NULL (null)", "    ren.pin Disconnect", "    src.pin Disconnect"] {
            assert_eq!(log.iter().filter(|line| *line == last).count(), 1, "{last}: {log:#?}");
        }
        let refs: Vec<i64> = p.world.filters.iter().map(|f| f.refs).collect();
        assert_eq!(refs, [1, 1], "{ptr}: only the program holds them");
        assert!(ctx.shared.borrow().ext.get::<State>().objects.is_empty());
        assert!(p.world.events.is_empty(), "the graph's event is closed");
    }
}

#[test]
fn an_aggregated_objects_interfaces_are_the_outer_objects() {
    // MPC-HC's graph manager aggregates the filter graph. (`aggregated`
    // lines of every round, run 52491452954.)
    for ptr in [4, 8] {
        for (clsid, inside, iface) in [
            (GRAPH, IID_GRAPH2, Iface::Graph),
            ("1E651CC0-B199-11D0-8212-00C04FC32C45", "56A8689C-0AD4-11CE-B03A-0020AF0BA770", Iface::Allocator),
            ("E436EBB1-524F-11CE-9F53-0020AF0BA770", iface::IID_IREFERENCE_CLOCK, Iface::Clock),
            ("060AF76C-68DD-11D0-8FC1-00C04FD9189D", "36B73883-C2C8-11CF-8B46-00805F6CEF60", Iface::PassThru),
            ("CDA42200-BD88-11D0-BD4E-00A0C911CE86", "B79BB0B0-33C1-11D1-ABE1-00A0C905F375", Iface::Mapper),
        ] {
            let ctx = context(ptr);
            let mut world = World::new(&ctx, ptr);
            let outer = world.add(filter("outer", true));
            assert_eq!(world.create(clsid, outer, inside), Err(E_NOINTERFACE));
            let inner = world.create(clsid, outer, iface::IID_IUNKNOWN).unwrap();
            assert_eq!(world.filters[0].refs, 1);
            assert_eq!(world.query(inner, Iface::Unknown, iface::IID_IUNKNOWN), Ok(inner));
            assert_eq!(world.filters[0].refs, 1);
            world.call(inner, Iface::Unknown, "Release", &[]);
            let face = world.query(inner, Iface::Unknown, inside).unwrap();
            assert_eq!(world.filters[0].refs, 2, "{clsid}: the outer object is held");
            assert_eq!(world.query(face, iface, iface::IID_IUNKNOWN), Ok(outer));
            world.filters[0].refs -= 1;
            world.call(face, iface, "Release", &[]);
            assert_eq!(world.filters[0].refs, 1);
            assert_eq!(world.call(inner, Iface::Unknown, "Release", &[]), 0);
            assert!(ctx.shared.borrow().ext.get::<State>().objects.is_empty(), "{clsid}");
        }
    }
}

#[test]
fn the_classes_and_methods_are_registered() {
    use crate::kernel::pe::ImportName;
    use crate::win32::dlls::Dll;
    let leaf = &crate::win32::storage::DLL;
    let mut entries = Vec::new();
    leaf.entry_points(&mut entries);
    let run = iface::entry_name(Iface::MediaFilter, "Run");
    assert!(entries.contains(&("quartz.dll".to_owned(), run.clone())));
    // Run(start): `this` and a 64-bit time.
    assert_eq!(leaf.arg_count64("quartz.dll", &ImportName::ByName(run.clone())), Some(Some(2)));
    assert_eq!(leaf.late32_arg_count("quartz.dll", &ImportName::ByName(run)), Some(Some(3)));
    assert_eq!(leaf.late32_arg_count("quartz.dll", &ImportName::ByName(worker::ENTRY.to_owned())), Some(Some(1)));
    assert_eq!(leaf.classes().iter().filter(|class| is_class(&class.clsid)).count(), CLASSES.len());
    for ptr in [4, 8] {
        let ctx = context(ptr);
        let mut world = World::new(&ctx, ptr);
        let outer = world.add(filter("outer", true));
        let iid = world.guid(AT + 0x10, iface::IID_IUNKNOWN) as u32;
        assert_eq!(leaf.create_instance(&ctx, &mut world, &guid_bytes(GRAPH), outer, iid, AT as u32), Some(S_OK));
        assert_ne!(world.ptr_at(AT), 0);
    }
}
