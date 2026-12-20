---
program: audio501.cpp
issues: [501]
prints: "Where sound plays (#501): the endpoints in every state, the defaults by role, waveOut's devices; with an ..."
kept_as:
  - crates/otw-win32-audio/src/win32/audio/testdata/audio501-windows.txt
---

# audio501: `audio501.cpp`

| Program | Prints | Kept as |
| --- | --- | --- |
| `audio501.cpp` (`cl /nologo /EHsc audio501.cpp ole32.lib winmm.lib advapi32.lib user32.lib`; a workflow of its own installs VB-CABLE with `LABSN/sound-ci-helpers@v1`, which gives two render endpoints and one capture endpoint) | Where sound plays (#501): the endpoints in every state, the defaults by role, waveOut's devices; with an `IMMNotificationClient` registered, the callbacks (in order, on which thread) for `IPolicyConfig::SetDefaultEndpoint` of one role and of each, and for the default endpoint hidden and shown again (`SetEndpointVisibility`, the nearest to unplugging it); meanwhile a shared WASAPI client on the old default and a `waveOut` on `WAVE_MAPPER`. Runs 50550160182 (2026-12-19, Server 2025 and 2022, the same but for `OnPropertyValueChanged`'s keys). The runner has no audio device of its own (no endpoints; both defaults `E_NOTFOUND`). The callbacks come on a thread of Windows' own; setting eConsole moves eMultimedia too (console, then multimedia); when every role changes at once (hidden, shown): `OnDeviceStateChanged` first, then console, multimedia, communications; the client on the endpoint hidden answers `AUDCLNT_E_DEVICE_INVALIDATED` (also once shown again), one on the old default when only the default moved plays on (S_OK); `WAVE_MAPPER` plays on throughout; waveOut's device 0 is the default | `crates/otw-win32-audio/src/win32/audio/testdata/audio501-windows.txt` (Server 2025), replayed by `wasapi::tests::windows_order_and_answers_replayed` |
