---
program: dcomp3020.c
issues: [3020]
prints: "which DCompositionCreateDevice* makes which device interface and what QueryInterface of it answers; what CreateTargetForHwnd of an IDCompositionDevice answers for a second target; the colours on the screen of a popup over a red window with and without DwmEnableBlurBehindWindow, before and with a premultiplied DirectComposition picture"
kept_as: []
---

# dcomp3020: `dcomp3020.c`

Built `cl /nologo /W3 /EHsc /Tp dcomp3020.c user32.lib gdi32.lib dwmapi.lib
d3d11.lib dxgi.lib dcomp.lib ole32.lib`, x64, by `dcomp3020.yml` on the
throwaway branch `ci-3020` (deleted), Windows Server 2025 and 2022 in a
matrix. Run 52714193860 (2026-12-30): the two outputs are the same. The
answers used are inline in `api/composition/first_device_tests.rs` (gfx3d)
and `see_through_blur_tests.rs` (core).

Why: Qt Quick on Direct3D 11 (Audacity 4, MuseScore 4) makes a window with
alpha with IDCompositionDevice, and its menus had a black frame on OTW.

- DCompositionCreateDevice makes an IDCompositionDevice only;
  DCompositionCreateDevice2 and 3 that or an IDCompositionDesktopDevice.
  Every other interface, IUnknown and IDCompositionDevice2 too, is
  E_NOINTERFACE and a null out, with or without a DXGI device.
- The first function's device answers for no newer interface. Those of the
  other two answer for each other's, as another pointer (OTW: E_NOINTERFACE
  between the two).
- A second topmost target for a window is 0x88980800, a not topmost one
  beside it S_OK; no window is E_INVALIDARG (OTW makes them all).
- With DWM_BB_ENABLE and fEnable the whole window is composed with its
  pixels' alpha, whatever the region: GDI's have none, so black is
  see-through and blue over red is magenta. The same for a layered window
  at alpha 255. fEnable 0 makes it opaque again.
- Without a region (or inside the one given) what is behind is dimmed
  too: red ff0000 shows as ab0303. OTW does not dim.
- A window without a class brush that nothing was drawn in shows what is
  behind it also without the blur.
- A target that is not topmost looked the same as a topmost one (no child
  windows here), and a picture with DXGI_ALPHA_MODE_IGNORE is opaque.
