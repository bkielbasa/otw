//! The host's X11 clipboard (through `xclip`) mirrored as `CF_TEXT`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn host_enabled(memory: &dyn GuestMemory) -> bool {
    memory.has_host()
        && std::env::var_os("DISPLAY").is_some()
        && std::env::var("OTW_HOST_CLIPBOARD")
            .map(|v| v != "0")
            .unwrap_or(true)
}

/// Windows text (Latin-1, CRLF) to host UTF-8 with LF.
#[cfg_attr(not(feature = "std"), allow(dead_code))]
pub(super) fn to_host_text(text: &[u8]) -> String {
    text.iter()
        .filter(|b| **b != b'\r')
        .map(|b| *b as char)
        .collect()
}

pub(super) fn from_host_text(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for ch in text.chars() {
        if ch == '\n' {
            out.extend_from_slice(b"\r\n");
        } else if ch == '\r' {
            continue;
        } else {
            out.push(if (ch as u32) < 0x100 { ch as u8 } else { b'?' });
        }
    }
    out
}

#[cfg(not(feature = "std"))]
pub(super) fn push_host(_ctx: &ApiContext, _text: &[u8]) {}

#[cfg(feature = "std")]
pub(super) fn push_host(ctx: &ApiContext, text: &[u8]) {
    use std::io::Write;
    let host = to_host_text(text);
    let child = std::process::Command::new("xclip")
        .args(["-selection", "clipboard", "-i"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if let Ok(mut child) = child {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(host.as_bytes());
        }
        // xclip forks to serve the selection; reap the foreground process.
        let _ = child.wait();
        ctx.shared.borrow_mut().clipboard.host_text = Some(host.into_bytes());
    }
}

/// Adopt host clipboard text that changed since we last looked.
pub(super) fn poll_host(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    if !host_enabled(memory) {
        return;
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        let clipboard = &mut shared.clipboard;
        if clipboard
            .host_polled
            .map(|t| t.elapsed() < std::time::Duration::from_millis(500))
            .unwrap_or(false)
        {
            return;
        }
        clipboard.host_polled = Some(std::time::Instant::now());
    }
    let Ok(output) = std::process::Command::new("xclip")
        .args(["-selection", "clipboard", "-o"])
        .stderr(std::process::Stdio::null())
        .output()
    else {
        return;
    };
    if !output.status.success() || output.stdout.is_empty() {
        return;
    }
    let mut shared = ctx.shared.borrow_mut();
    if shared.clipboard.host_text.as_deref() == Some(output.stdout.as_slice()) {
        return;
    }
    let text = from_host_text(&String::from_utf8_lossy(&output.stdout));
    shared.clipboard.host_text = Some(output.stdout);
    shared.clipboard.entries = vec![(ClipFormat::Standard(CF_TEXT), text)];
    shared.clipboard.delayed.clear();
    shared.clipboard.handles.clear();
    shared.clipboard.owner = 0;
    shared.clipboard.ole_source = 0;
    drop(shared);
    publish(ctx, memory);
}

// ── Storing data ─────────────────────────────────────────────────────────

/// Remember the host clipboard's current text without adopting it, so only
/// later host changes replace what the guest is about to store.
pub(super) fn snapshot_host(ctx: &ApiContext, memory: &dyn GuestMemory) {
    if !host_enabled(memory) {
        return;
    }
    let output = std::process::Command::new("xclip")
        .args(["-selection", "clipboard", "-o"])
        .stderr(std::process::Stdio::null())
        .output();
    let mut shared = ctx.shared.borrow_mut();
    shared.clipboard.host_text = output.ok().filter(|o| o.status.success()).map(|o| o.stdout);
    shared.clipboard.host_polled = Some(std::time::Instant::now());
}
