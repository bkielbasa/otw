//! WINMM's argument counts the Win32 metadata showed wrong (#2206): a
//! 32-bit stdcall function pops its arguments' stack dwords, so ESP after
//! the call is 4 past the return address plus 4 for each.

use crate::kernel::abi32::call_return;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::nt6::testing::x86;

/// Where a 32-bit program's ESP is after its call of `WINMM.dll!name` with
/// `args` on its stack, ESP at the return address at 0x0010_0000.
fn esp_after(name: &str, args: &[u32]) -> u64 {
    let (ctx, mut m) = x86();
    let import = ImportName::ByName(name.into());
    assert_eq!(SystemCalls::arg_count(&ctx, "WINMM.dll", &import), Some(args.len()), "{name}: the stack slots read");
    let outcome = SystemCalls::call(&ctx, &mut m, "WINMM.dll", &import, &Args::narrow(args), 0).unwrap_or_else(|| panic!("{name} not handled"));
    call_return(0x0010_0000, &outcome).2
}

fn popped(n: u64) -> u64 {
    0x0010_0000 + 4 + 4 * n
}

#[test]
fn midi_out_open_pops_five() {
    // midiOutOpen(&handle, device, callback, instance, flags)
    assert_eq!(esp_after("midiOutOpen", &[0x2000, 0, 0, 0, 0]), popped(5));
}

#[test]
fn the_pitch_and_playback_rate_calls_pop_two() {
    // (hwo, &value) or (hwo, value)
    for name in ["waveOutGetPitch", "waveOutSetPitch", "waveOutGetPlaybackRate", "waveOutSetPlaybackRate"] {
        assert_eq!(esp_after(name, &[0x1234, 0x2000]), popped(2), "{name}");
    }
}
