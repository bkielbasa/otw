//! `pipe1582.c` (#1582): DisconnectNamedPipe of a pipe's client end (a
//! named pipe's, or an anonymous pipe's write end) while it is connected,
//! and what the calls after it do, replayed line for line
//! (`testdata/pipe1582-windows.txt`: Server 2022 and 2025, x64 and x86
//! printed the same). The probe's file case is not replayed here (`not_pipe`
//! has it).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const KEPT: &str = include_str!("../testdata/pipe1582-windows.txt");

impl Me {
    /// The probe's res(): "label: ret=R gle=E".
    fn p_res(label: &str, ret: u64, gle: u32) -> String {
        format!("{label}: ret={} gle={}", u32::from(ret != 0), if ret != 0 { 0 } else { gle })
    }

    fn p_call(&mut self, label: &str, name: &str, args: &[u64]) {
        let (ret, gle) = self.checked(name, args, false);
        self.lines.push(Self::p_res(label, ret, gle));
    }

    fn p_wr(&mut self, label: &str, h: u64, bytes: &[u8]) {
        self.m.write_bytes(BUF as u32 + 0x400, bytes).unwrap();
        self.m.write_u32(N as u32, DEAD).unwrap();
        let (ret, gle) = self.checked("WriteFile", &[h, BUF + 0x400, bytes.len() as u64, N, 0], false);
        let n = self.u32_at(N);
        self.lines.push(Self::p_res(label, ret, gle) + &format!(" n={n}"));
    }

    fn p_pk(&mut self, label: &str, h: u64) {
        for at in [N, N2, N3] {
            self.m.write_u32(at as u32, DEAD).unwrap();
        }
        let (ret, gle) = self.checked("PeekNamedPipe", &[h, BUF, 64, N, N2, N3], false);
        let (n, avail, left) = (self.u32_at(N), self.u32_at(N2), self.u32_at(N3));
        self.lines.push(Self::p_res(label, ret, gle) + &format!(" n={n} avail={avail} left={left}"));
    }

    /// The probe's rd(): a read only when a peek found data.
    fn p_rd(&mut self, label: &str, h: u64) {
        self.m.write_u32(N2 as u32, 0).unwrap();
        let peek = self.call("PeekNamedPipe", &[h, 0, 0, 0, N2, 0]);
        if peek != 0 && self.u32_at(N2) == 0 {
            self.lines.push(format!("{label}: skipped (nothing to read)"));
            return;
        }
        self.dots();
        self.m.write_u32(N as u32, DEAD).unwrap();
        let (ret, gle) = self.checked("ReadFile", &[h, BUF, 64, N, 0], false);
        let n = self.u32_at(N);
        let mut line = Self::p_res(label, ret, gle) + &format!(" n={n}");
        if ret != 0 && n != 0 {
            line += &self.data(BUF, n);
        }
        self.lines.push(line);
    }

    fn p_state(&mut self, label: &str, h: u64) {
        self.m.write_u32(N as u32, DEAD).unwrap();
        self.m.write_u32(N2 as u32, DEAD).unwrap();
        let (ret, gle) = self.checked("GetNamedPipeHandleStateA", &[h, N, N2, 0, 0, 0, 0], false);
        let (state, instances) = (self.u32_at(N), self.u32_at(N2));
        self.lines.push(Self::p_res(label, ret, gle) + &format!(" state={state:x} instances={instances}"));
    }

    fn p_info(&mut self, label: &str, h: u64) {
        for at in [N, N2, N3, N4] {
            self.m.write_u32(at as u32, DEAD).unwrap();
        }
        let (ret, gle) = self.checked("GetNamedPipeInfo", &[h, N, N2, N3, N4], false);
        let (flags, out, input, max) = (self.u32_at(N), self.u32_at(N2), self.u32_at(N3), self.u32_at(N4));
        self.lines.push(Self::p_res(label, ret, gle) + &format!(" flags={flags:x} out={out} in={input} max={max}"));
    }

    /// The probe's mk(): a server end and its client, connected.
    fn p_pair(&mut self, tag: &str, mode: u64) -> (u64, u64) {
        self.name();
        let s = self.server(0, mode, 4, 512);
        let c = self.client(0);
        self.lines.push(format!("{tag}-setup: server=1 client=1"));
        self.p_call(&format!("{tag}"), "ConnectNamedPipe", &[s, 0]);
        (s, c)
    }

    fn p_client_end(&mut self, tag: &str, mode: u64) {
        let t = |what: &str| format!("{tag}-{what}");
        let (s, c) = self.p_pair(tag, mode);
        self.p_wr(&t("server-write"), s, b"hello");
        self.p_wr(&t("client-write"), c, b"abc");
        self.p_call(&t("client-disconnect"), "DisconnectNamedPipe", &[c]);
        self.p_pk(&t("client-peek"), c);
        self.p_rd(&t("client-read"), c);
        self.p_wr(&t("client-write-after"), c, b"x");
        self.p_state(&t("client-state"), c);
        self.p_info(&t("client-info"), c);
        self.p_pk(&t("server-peek"), s);
        self.p_rd(&t("server-read"), s);
        self.p_rd(&t("server-read-2"), s);
        self.p_wr(&t("server-write-after"), s, b"y");
        self.p_call(&t("client-flush"), "FlushFileBuffers", &[c]);
        self.p_call(&t("client-disconnect-again"), "DisconnectNamedPipe", &[c]);
        self.p_state(&t("server-state"), s);
        self.p_call(&t("server-connect-again"), "ConnectNamedPipe", &[s, 0]);
        self.p_call(&t("server-disconnect"), "DisconnectNamedPipe", &[s]);
        self.p_call(&t("client-after-server-disconnect"), "DisconnectNamedPipe", &[c]);
        self.p_wr(&t("client-write-after-server-disconnect"), c, b"z");
        self.close(&[c, s]);

        let (s, c) = self.p_pair(tag, mode);
        self.p_call(&t("quiet-client-disconnect"), "DisconnectNamedPipe", &[c]);
        self.p_wr(&t("quiet-server-write"), s, b"q");
        self.p_pk(&t("quiet-client-peek"), c);
        self.p_pk(&t("quiet-server-peek"), s);
        self.p_call(&t("quiet-client-close"), "CloseHandle", &[c]);
        self.p_wr(&t("quiet-server-write-after-close"), s, b"r");
        self.p_pk(&t("quiet-server-peek-after-close"), s);
        self.p_call(&t("quiet-server-disconnect"), "DisconnectNamedPipe", &[s]);
        self.close(&[s]);
    }

    fn p_anonymous(&mut self) {
        let pair = |me: &mut Me| {
            me.call("CreatePipe", &[N, N + 8, 0, 0]);
            (me.m.read_ptr(N as u32).unwrap(), me.m.read_ptr(N as u32 + 8).unwrap())
        };
        let (r, w) = pair(self);
        self.p_call("anon-write-end-first-disconnect", "DisconnectNamedPipe", &[w]);
        self.p_call("anon-write-end-first-disconnect-again", "DisconnectNamedPipe", &[w]);
        self.p_wr("anon-write-after-own-disconnect", w, b"a");
        self.close(&[r, w]);
        let (r, w) = pair(self);
        self.p_call("anon-read-end-disconnect", "DisconnectNamedPipe", &[r]);
        self.p_call("anon-write-end-disconnect", "DisconnectNamedPipe", &[w]);
        self.close(&[r, w]);
        let event = self.call("CreateEventA", &[0, 0, 0, 0]);
        self.p_call("event-disconnect", "DisconnectNamedPipe", &[event]);
        self.close(&[event]);
        let invalid = if self.wide { u64::MAX } else { 0xFFFF_FFFF };
        self.p_call("invalid-disconnect", "DisconnectNamedPipe", &[invalid]);
        self.p_call("null-disconnect", "DisconnectNamedPipe", &[0]);
    }
}

fn client_end_replay(wide: bool) {
    let mut me = Me::new(wide);
    me.p_client_end("byte", 0);
    me.p_client_end("msg", 6);
    me.p_anonymous();
    let kept: Vec<&str> = KEPT.lines().filter(|l| !l.starts_with('#') && !l.starts_with("file-")).collect();
    assert_eq!(me.lines, kept, "{} bits", me.ptr() * 8);
}

/// DisconnectNamedPipe of a connected client end (a named pipe's or an
/// anonymous pipe's write end) is ERROR_INVALID_FUNCTION and changes
/// nothing: both ends read, write and answer as before, the client end
/// again is the same, and once the server disconnected 233 (#1582).
#[test]
fn disconnecting_a_client_end_fails_as_on_windows_32_bit() {
    client_end_replay(false);
}

#[test]
fn disconnecting_a_client_end_fails_as_on_windows_64_bit() {
    client_end_replay(true);
}
