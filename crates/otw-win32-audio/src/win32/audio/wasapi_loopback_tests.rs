//! Loopback capture on a render endpoint (#1966: OBS Studio's desktop
//! audio), as Windows answers it (`scripts/windows-oracle/loop1966.cpp`,
//! round loop, runs 51662337657 on Server 2025 and 2022 with VB-CABLE).
//! The mixer here has a "card" (no clock): what plays is what the tests
//! render.

use super::*;
use crate::win32::nt6::testing::Sparse;

/// The mix period and the smallest loopback buffer at 48 kHz.
const PERIOD: u32 = 480;
const BUFFER: u32 = 1056;

fn mixer_lock() -> std::sync::MutexGuard<'static, ()> {
    let guard = crate::win32::audio::TEST_MIXER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    mixer::with(|m| {
        m.attach_hardware("test");
        m.outputs = crate::audio::outputs::Outputs::new();
        m.set_master(1.0, false);
    });
    guard
}

struct Test {
    ctx: ApiContext,
    memory: Sparse,
    scratch: u32,
}

impl Test {
    fn new(ptr_size: u32) -> Self {
        let ctx = ApiContext::default();
        // The tests take the notices themselves.
        ctx.shared.borrow_mut().ext.get_mut::<crate::win32::audio::State>().delivering = true;
        Self { ctx, memory: Sparse::new(ptr_size), scratch: 0x8000 }
    }

    fn iid(&mut self, text: &str) -> u32 {
        let at = self.scratch;
        self.scratch += 16;
        let _ = self.memory.write_bytes(at, &guid(text));
        at
    }

    fn call(&mut self, kind: Kind, method: &str, args: &[u32]) -> u32 {
        let name = format!("{}{method}", prefix(kind));
        dispatch(&self.ctx, &mut self.memory, &name, args).unwrap_or_else(|| panic!("{name}")).value
    }

    fn out(&mut self) -> u32 {
        self.memory.read_ptr(0x7000).unwrap() as u32
    }

    /// The default endpoint's audio client: render (0) or capture (1).
    fn client(&mut self, flow: u32) -> u32 {
        create(&self.ctx, &mut self.memory, &guid(IID_ENUMERATOR), 0x7000);
        let enumerator = self.out();
        assert_eq!(self.call(Kind::Enumerator, "GetDefaultAudioEndpoint", &[enumerator, flow, 0, 0x7000]), S_OK);
        let device = self.out();
        let iid = self.iid(IID_AUDIO_CLIENT);
        assert_eq!(self.call(Kind::Device, "Activate", &[device, iid, 1, 0, 0x7000]), S_OK);
        let client = self.out();
        self.call(Kind::Device, "Release", &[device]);
        self.call(Kind::Enumerator, "Release", &[enumerator]);
        client
    }

    /// Initialize(shared, flags, duration, 0, format at 0x6000).
    fn initialize(&mut self, client: u32, flags: u32, duration: u32, format: Format) -> u32 {
        let _ = self.memory.write_bytes(0x6000, &format.extensible());
        self.call(Kind::Client, "Initialize", &[client, 0, flags, duration, 0, 0, 0, 0x6000, 0])
    }

    fn service(&mut self, client: u32, iid: &str) -> (u32, u32) {
        let iid = self.iid(iid);
        let hr = self.call(Kind::Client, "GetService", &[client, iid, 0x7000]);
        (hr, self.out())
    }

    fn u32_out(&mut self, method: (Kind, &str), object: u32) -> u32 {
        self.call(method.0, method.1, &[object, 0x7100]);
        self.memory.read_u32(0x7100).unwrap()
    }

    /// GetBuffer: (answer, data, frames, flags, device position).
    fn get_buffer(&mut self, capture: u32) -> (u32, u64, u32, u32, u64) {
        let _ = self.memory.write_u32(0x7214, 77);
        let hr = self.call(Kind::Capture, "GetBuffer", &[capture, 0x7200, 0x7210, 0x7214, 0x7218, 0x7220]);
        let m = &mut self.memory;
        (hr, m.read_ptr(0x7200).unwrap(), m.read_u32(0x7210).unwrap(), m.read_u32(0x7214).unwrap(), m.read_u64(0x7218).unwrap())
    }

    fn notices(&self) -> usize {
        self.ctx.shared.borrow().ext.get::<crate::win32::audio::State>().notices.len()
    }
}

/// A stream playing a constant `level` (as another program would).
fn playing(level: f32, frames: usize) -> u32 {
    mixer::with(|m| {
        let id = m.open(99, mixer::RATE, "tone");
        m.write(id, &vec![[level, -level]; frames]);
        m.set_running(id, true);
        id
    })
}

fn render(frames: usize) {
    mixer::with(|m| m.render(&mut vec![[0.0; 2]; frames]));
}

#[test]
fn initialize_answers_as_windows() {
    let _mixer = mixer_lock();
    for ptr_size in [4, 8] {
        let mut t = Test::new(ptr_size);
        // The mix format, 0 and 1 ms asked: 1056 frames; 200 ms: 9600.
        for (duration, frames) in [(0, BUFFER), (10_000, BUFFER), (2_000_000, 9600)] {
            let client = t.client(0);
            assert_eq!(t.initialize(client, AUDCLNT_STREAMFLAGS_LOOPBACK, duration, mix_format()), S_OK);
            assert_eq!(t.u32_out((Kind::Client, "GetBufferSize"), client), frames);
            assert_eq!(t.u32_out((Kind::Client, "GetCurrentPadding"), client), 0);
            let (hr, capture) = t.service(client, IID_CAPTURE_CLIENT);
            assert_eq!(hr, S_OK);
            t.call(Kind::Capture, "Release", &[capture]);
            t.call(Kind::Client, "Release", &[client]);
        }
        // Another sample format at the mix's rate is taken; another rate
        // only with AUTOCONVERTPCM.
        let cases = [
            (Format::pcm(48_000, 2, 16), 0, S_OK),
            (Format::pcm(44_100, 2, 16), 0, AUDCLNT_E_UNSUPPORTED_FORMAT),
            (Format::pcm(44_100, 2, 16), AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, S_OK),
        ];
        for (format, more, answer) in cases {
            let client = t.client(0);
            assert_eq!(t.initialize(client, AUDCLNT_STREAMFLAGS_LOOPBACK | more, 0, format), answer, "{format:?}");
            t.call(Kind::Client, "Release", &[client]);
        }
        // Event driven: Start without an event handle fails.
        let client = t.client(0);
        assert_eq!(t.initialize(client, AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK, 0, mix_format()), S_OK);
        assert_eq!(t.call(Kind::Client, "Start", &[client]), AUDCLNT_E_EVENTHANDLE_NOT_SET);
        t.call(Kind::Client, "Release", &[client]);
        // Loopback on the capture endpoint: the wrong endpoint type.
        let client = t.client(1);
        assert_eq!(t.initialize(client, AUDCLNT_STREAMFLAGS_LOOPBACK, 0, mix_format()), AUDCLNT_E_WRONG_ENDPOINT_TYPE);
        t.call(Kind::Client, "Release", &[client]);
    }
}

#[test]
fn before_start_and_while_nothing_came_the_buffer_is_empty_and_the_flags_left_alone() {
    let _mixer = mixer_lock();
    for ptr_size in [4, 8] {
        let mut t = Test::new(ptr_size);
        let client = t.client(0);
        t.initialize(client, AUDCLNT_STREAMFLAGS_LOOPBACK, 0, mix_format());
        let (_, capture) = t.service(client, IID_CAPTURE_CLIENT);
        render(PERIOD as usize);
        assert_eq!(t.u32_out((Kind::Capture, "GetNextPacketSize"), capture), 0);
        let _ = t.memory.write_ptr(0x7200, 1);
        let (hr, data, frames, flags, _) = t.get_buffer(capture);
        assert_eq!((hr, data, frames, flags), (AUDCLNT_S_BUFFER_EMPTY, 0, 0, 77));
        t.call(Kind::Capture, "Release", &[capture]);
        t.call(Kind::Client, "Release", &[client]);
    }
}

#[test]
fn packets_are_what_plays_before_the_master_volume_a_period_each() {
    let _mixer = mixer_lock();
    for ptr_size in [4, 8] {
        let mut t = Test::new(ptr_size);
        mixer::with(|m| m.set_master(0.5, false));
        let tone = playing(0.5, 2000);
        let client = t.client(0);
        t.initialize(client, AUDCLNT_STREAMFLAGS_LOOPBACK, 0, mix_format());
        let (_, capture) = t.service(client, IID_CAPTURE_CLIENT);
        assert_eq!(t.call(Kind::Client, "Start", &[client]), S_OK);
        render(PERIOD as usize + 100);
        assert_eq!(t.u32_out((Kind::Client, "GetCurrentPadding"), client), PERIOD + 100);
        assert_eq!(t.u32_out((Kind::Capture, "GetNextPacketSize"), capture), PERIOD);
        // The first packet after Start: DATA_DISCONTINUITY, at 0.
        let (hr, data, frames, flags, position) = t.get_buffer(capture);
        assert_eq!((hr, frames, flags, position), (S_OK, PERIOD, AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY, 0));
        let bytes = t.memory.read_bytes(data as u32, 16).unwrap();
        assert_eq!(bytes, crate::audio::format::encode(&[[0.5, -0.5]; 2], &mix_format()), "the tone at 0.5 with the endpoint at 0.5");
        assert_eq!(t.call(Kind::Capture, "ReleaseBuffer", &[capture, 100]), AUDCLNT_E_INVALID_SIZE);
        assert_eq!(t.call(Kind::Capture, "ReleaseBuffer", &[capture, PERIOD]), S_OK);
        // 100 frames: not a packet yet.
        assert_eq!(t.get_buffer(capture).0, AUDCLNT_S_BUFFER_EMPTY);
        render(PERIOD as usize);
        let (hr, _, frames, flags, position) = t.get_buffer(capture);
        assert_eq!((hr, frames, flags, position), (S_OK, PERIOD, 0, u64::from(PERIOD)));
        t.call(Kind::Capture, "ReleaseBuffer", &[capture, PERIOD]);
        // The clock is the device position.
        let (_, clock) = t.service(client, IID_CLOCK);
        t.call(Kind::Clock, "GetPosition", &[clock, 0x7100, 0]);
        assert_eq!(t.memory.read_u64(0x7100), Some(u64::from(2 * PERIOD + 100) * 8));
        t.call(Kind::Clock, "Release", &[clock]);
        let stream = client_of(&t, client).stream;
        t.call(Kind::Capture, "Release", &[capture]);
        t.call(Kind::Client, "Release", &[client]);
        assert!(mixer::with(|m| m.tap(stream).is_none()), "the tap goes with the client");
        mixer::with(|m| {
            m.close(tone);
            m.set_master(1.0, false);
        });
    }
}

fn client_of(t: &Test, client: u32) -> Client {
    match t.ctx.shared.borrow().ext.get::<crate::win32::audio::State>().objects.get(&client) {
        Some(Object::Client(c)) => c.clone(),
        _ => panic!("not a client"),
    }
}

#[test]
fn silence_comes_as_zeros_without_the_silent_flag() {
    let _mixer = mixer_lock();
    let mut t = Test::new(8);
    let client = t.client(0);
    t.initialize(client, AUDCLNT_STREAMFLAGS_LOOPBACK, 0, Format::pcm(48_000, 2, 16));
    let (_, capture) = t.service(client, IID_CAPTURE_CLIENT);
    t.call(Kind::Client, "Start", &[client]);
    render(PERIOD as usize);
    let (hr, data, frames, flags, _) = t.get_buffer(capture);
    assert_eq!((hr, frames, flags & AUDCLNT_BUFFERFLAGS_SILENT), (S_OK, PERIOD, 0));
    assert_eq!(t.memory.read_bytes(data as u32, 4 * PERIOD as usize).unwrap(), vec![0; 4 * PERIOD as usize]);
    t.call(Kind::Capture, "ReleaseBuffer", &[capture, PERIOD]);
    t.call(Kind::Capture, "Release", &[capture]);
    t.call(Kind::Client, "Release", &[client]);
}

#[test]
fn an_event_driven_client_is_told_once_a_packet_has_played() {
    let _mixer = mixer_lock();
    for ptr_size in [4, 8] {
        let mut t = Test::new(ptr_size);
        let client = t.client(0);
        t.initialize(client, AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK, 0, mix_format());
        t.call(Kind::Client, "SetEventHandle", &[client, 0x99]);
        assert_eq!(t.call(Kind::Client, "Start", &[client]), S_OK);
        assert_eq!(t.notices(), 0, "nothing played yet");
        render(PERIOD as usize - 1);
        poll(&t.ctx, &mut t.memory);
        assert_eq!(t.notices(), 0);
        render(1);
        poll(&t.ctx, &mut t.memory);
        assert_eq!(t.notices(), 1, "a packet played");
        poll(&t.ctx, &mut t.memory);
        assert_eq!(t.notices(), 1, "not again for the same packet");
        render(2 * PERIOD as usize);
        poll(&t.ctx, &mut t.memory);
        assert_eq!(t.notices(), 2, "once for what came since");
        t.call(Kind::Client, "Stop", &[client]);
        render(PERIOD as usize);
        poll(&t.ctx, &mut t.memory);
        assert_eq!(t.notices(), 2, "stopped: none");
        t.call(Kind::Client, "Release", &[client]);
    }
}

/// Windows' answers to Initialize and GetService, line for line
/// (`testdata/loop1966-windows.txt`, Server 2025 with VB-CABLE): each
/// `loop init NAME` line's case made again here, its answer, buffer and
/// services compared.
#[test]
fn initialize_and_services_replayed_from_windows() {
    let _mixer = mixer_lock();
    let text = include_str!("testdata/loop1966-windows.txt");
    let field = |line: &str, key: &str| line.split(' ').find_map(|w| w.strip_prefix(key)).map(str::to_owned);
    let hex = |text: &str| u32::from_str_radix(text.trim_start_matches("0x"), 16).unwrap();
    let mut seen = 0;
    for line in text.lines().filter(|l| l.starts_with("loop init ")) {
        let name = line.split(' ').nth(2).unwrap();
        let (flow, format) = match name {
            "pcm16-44k" | "pcm16-44k-autoconvert" => (0, Format::pcm(44_100, 2, 16)),
            "pcm16-48k" => (0, Format::pcm(48_000, 2, 16)),
            "on-capture" => (1, mix_format()),
            _ => (0, mix_format()),
        };
        let flags = hex(&field(line, "flags=").unwrap());
        let duration: u32 = field(line, "duration=").unwrap().parse().unwrap();
        let mut t = Test::new(8);
        let client = t.client(flow);
        let hr = t.initialize(client, flags, duration, format);
        assert_eq!(hr, hex(&field(line, "hr=").unwrap()), "{line}");
        if hr == S_OK {
            // (Not OTW's: a plain render client's buffer, 960 frames, and
            // the 44.1 kHz loopback's, 971 for Windows' 974.)
            if !matches!(name, "render-plain" | "pcm16-44k-autoconvert") {
                let frames: u32 = field(line, "buffer=").unwrap().parse().unwrap();
                assert_eq!(t.u32_out((Kind::Client, "GetBufferSize"), client), frames, "{line}");
            }
            for (key, iid, kind) in [
                ("capture=", IID_CAPTURE_CLIENT, Kind::Capture),
                ("render=", IID_RENDER_CLIENT, Kind::Render),
                ("clock=", IID_CLOCK, Kind::Clock),
                ("volume=", IID_STREAM_VOLUME, Kind::StreamVolume),
                ("simplevolume=", IID_SIMPLE_VOLUME, Kind::SimpleVolume),
                ("session=", IID_SESSION_CONTROL, Kind::Session),
            ] {
                let answer = field(line, key).unwrap();
                let (want, out) = answer.split_once('/').unwrap();
                let (got, object) = t.service(client, iid);
                assert_eq!((got, object != 0), (hex(want), out == "object"), "{line}: {key}");
                if object != 0 {
                    t.call(kind, "Release", &[object]);
                }
            }
            assert_eq!(t.u32_out((Kind::Client, "GetCurrentPadding"), client), 0);
        }
        t.call(Kind::Client, "Release", &[client]);
        seen += 1;
    }
    assert_eq!(seen, 10);
}
