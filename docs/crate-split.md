# Splitting otw-vm into a workspace: the analysis (#399, step 1)

OTW is one crate, `otw-vm`: 356k lines in 470 files, `src/win32` 286k of
them. Any module can reach any other through `crate::`, so nothing says
which programs a change can affect: every merge reruns every real-program
test, and every build compiles one 356k-line unit. Issue #399 proposes a
workspace that follows the layers and the DLL families. This is step 1:
what the code looks like today, what has to change, and how much. No code
was moved.

Everything below can be rerun:

- `scripts/module-deps.py` reads `src/` (no compiler) and prints the
  module graph, its cycles, the leaves, the proposed crates and the
  references that point the wrong way (`--crates`), the unit tests per
  module and what `tests/*.rs` name (`--tests`), and `--json FILE` with
  every reference site. `--self-test` checks the parser.
- `scripts/test-dlls.sh` runs every real-program (`#[ignore]`) test with
  `OTW_TRACE_API=1` and counts, per test, the calls into each DLL.

The real-program tests counted here are the 34 of 2026-12-12. Since #893
eight of them remain, as the pre-release check (`make test-release`);
[section 4](#4-which-tests-load-which-dlls) has today's table, and the
"of 34" figures below are of that day.

## Summary

| | |
|---|---|
| Units (modules; `kernel`/`win32` one level down, `nt6`/`d3d11`/`opengl` two) | 245 |
| References found (paths, `use` names, globs, `super::`, `$crate::`) | 34,614 (10,167 in test code) |
| win32 strongly connected component, as is | **121 of the 135 win32 modules**, 278k lines |
| ... with dispatch, COM classes, window procedures and state behind a registry | 103 units, 178k lines: the core |
| References from the core up to a proposed leaf crate: replaced by the registry | 218 (144 distinct items) |
| ... and the rest, which have to move or be inverted by hand | **45 items** (~90 sites) |
| `SharedState`/`GuiState` fields of leaf types, and their uses | 30 fields, ~700 sites |
| Proposed crates | 17 (4 base, 1 core, 11 leaves, the top) |
| Core size after the split | 156k lines (44%), 1,576 of 3,347 unit tests |
| Real-program tests per leaf (from traced runs) | gfx3d / d3dcompiler 5, audio 4, gdiplus 6, msi 5 of 34; net 21, shell 20, com 22 |
| Merges of 2026-12-11/12 that would have needed only a partial retest | 4 of 10 (#379, #382, #375, #376): 5 of 34 real tests each |

Recommendation: do it, in the order of [the plan](#6-order-of-work), and
split out the leaves that pay first. The core stays big (USER, GDI,
KERNEL32, NTDLL, the CRTs and COM's plumbing are one tangle, and that is
fine: every program loads them). The win is at the graphics and media
leaves, where most of the new work of the last weeks went: otw-shader,
d3dcompiler, gfx3d (D3D11, DXGI, DComp, OpenGL), audio, gdiplus, msi.
Each is loaded by 4-6 of the 34 real-program tests, so a change there
rebuilds ~10-75k lines instead of 356k and reruns a sixth of the real
tests. The small COM/shell/comctl/net/crypto leaves are loaded by almost
every installer; splitting them shrinks the core's build but saves
little test time, so they can come last or stay in the core. A change to
the core still rebuilds and retests everything, and 6 of the last 10
merges touched the core, the kernel or the platform.

The plan is about a week of agent work in 5-7 merges: the registry first
(the only part that changes behaviour-bearing code: the dispatch order),
then 45 small inversions, then mechanical moves.

## 1. The module graph today

`tests/layering.rs` already holds the top-level layers (kernel < win32 <
vm < session < shell) and the script finds no upward reference among
them, except `platform -> kernel::sized` (the bare-metal file system's
`resize`, 2 sites; `sized` belongs in `platform`). Inside `win32`
nothing holds anything:

```mermaid
flowchart TB
  top["vm, session, machine, shell (24.8k)"]
  subgraph w["win32: 135 modules, 286k lines"]
    disp["win32/mod.rs, x64.rs, x86.rs<br/>dispatch: if-chains naming ~60 modules"]
    core["user, gdi, kernel32, nt, sync, kobj,<br/>security, registry, crt, ucrt, unicode, ..."]
    leaves["d3d11, opengl, d3dcompiler, dwrite, gdiplus,<br/>audio, msi, inet, trust, comctl32, msxml, ..."]
    disp -->|"arg_count / dispatch / call"| leaves
    disp --> core
    leaves --> core
    core -->|"state types, COM classes,<br/>window procs, helpers"| leaves
  end
  kernel["kernel (18.7k)"]
  fs["fat32, ntfs, archive, acpi, audio, update (20k)"]
  platform["platform (4.6k)"]
  top --> w --> kernel --> platform
  w --> fs --> platform
```

The biggest families and who uses them from outside the family (normal
code; `--tests` lists all 245):

| Family | Lines | Unit tests | Used from outside by (besides the dispatch) |
|---|---:|---:|---|
| opengl | 32.6k (22.5k + 10k of tests) | 480 (gfx3d, with d3d11) | d3dcompiler (the GLSL lexer) |
| d3d11 | 20.6k | (see above) | opengl, d3dcompiler (`dxbc`, `bc`) |
| gdiplus | 15.8k | 123 | nobody: **leaf** |
| d3dcompiler | 10.6k | 54 | d3d11 (`compile`, `disassemble`, `reflect`) |
| user | 9.9k | 56 | 35 modules |
| nt6 | 9.9k | 115 | 9 modules (WinHTTP, WinTrust, display, iphlp in one family) |
| cmd | 9.4k | 162 | console |
| ucrt | 8.4k | 82 | 11 modules |
| gdi | 8.0k | 66 | 25 modules |
| audio | 5.1k | 34 | sync, user (`poll`, `busy`, `message_beep`), com, appassoc |
| msi | 5.1k | 21 | jobs, sync (`run`, `Job`, `start`) |
| dwrite | 5.1k | 51 | gdipath, ttfont (`outline_figures`, `Segment`), native |

## 2. Cycles

As the code is, 121 of the 135 win32 modules are one strongly connected
component: `win32/mod.rs` names ~60 modules in its dispatch and holds their
state in `SharedState`, and every module uses `win32/mod.rs`
(`ApiContext`, `GuestMemory`, `ApiOutcome`). That cycle is the dispatch,
not a design problem: it goes away when the leaves register. (The 14
outside it are helpers that use nothing of win32: adapter, cab, colr,
emf, endsession, fontvar, gpu, lnk, locks, png, raster, shares, tid,
xml.)

What a registry replaces (the script's `is_registry_ref`): references from
the core to a leaf's **dispatch** (`arg_count*`, `dispatch*`, `call`,
`handles`, `ordinal_name`, `entry_names`, `METHODS`: 87 items), the
leaf's **state** kept in `SharedState`/`GuiState` (28 types), its **COM
classes** (`create`, `is_class`, `CLSID_*`: 20) and its **window
procedures** (9). With those taken out, three cycles are left:

| SCC | Units | Lines | What it is |
|---|---:|---:|---|
| the core | 103 | 178k | USER, GDI, KERNEL32, NTDLL, CRTs, COM plumbing, shell32/shlwapi helpers, sync, security... |
| opengl's own modules | 19 | 17.6k | one crate anyway |
| `d3d11::bc` <-> `d3d11::format` | 2 | 1.4k | one crate anyway |

and `d3d11 -> d3dcompiler -> d3d11` is gone once `d3d11::dxbc` (the
shader bytecode and its interpreter), `d3d11::bc`/`format`/`tessellator`,
`opengl::glsl` and `raster` move into a library of their own: they use
nothing but `platform` (`otw-shader` below).

The core's cycle is real (e.g. `user -> gdi` 114 references, 17 items;
`gdi -> user` 3: `dc_geometry`, `origin_in_top`; `menu -> user` 32
items; `emfdc -> gdi` 14). Breaking it would take 176 edges, 402 items
(`feedback_arcs`), for no gain: every program loads USER32, GDI32 and
KERNEL32. It stays one crate.

```mermaid
flowchart LR
  subgraph core["otw-win32-core (one SCC, stays one crate)"]
    user <-->|"114 refs / 3 refs"| gdi
    menu --> user
    sync <--> kobj
    kernel32 <--> nt
  end
  comctl32 -->|"36 refs: painting, scroll bars"| user
  user -.->|"listview_proc, sheet_proc, tab_proc<br/>(window class registry)"| comctl32
  controls -.->|"draw_image, icon_image (2)"| commctrl
  d3dcompiler -->|"650 refs: Shader, Instruction..."| dxbc
  d3d11 -->|"compile, disassemble, reflect"| d3dcompiler
  d3d11 --> dxbc
  opengl --> dxbc
  d3dcompiler -->|"GLSL lexer"| glsl
  subgraph shader["otw-shader (platform only)"]
    dxbc
    glsl
    raster
  end
  sync -.->|"audio::poll, busy, msi::run<br/>(idle hooks)"| audio
  ttfont -.->|"dwrite::outline_figures, Segment"| dwrite
```

Dashed: references from the core up to a leaf that the split has to
invert. All of them, with the proposed crates (`--crates`):

| From the core | To | Items | What to do |
|---|---|---:|---|
| `gdipath`, `ttfont` | dwrite | 2 (`outline_figures`, `Segment`: 14 sites) | move the glyph outline code from dwrite down to `ttfont` |
| `native`, `win32` | dwrite | 2 (`native32`, `widen32`) | registry (dwrite's native code) |
| `sync`, `user`, `com`, `win32` | audio | 4 (`poll`, `busy`, `message_beep`, `guid`) | idle/wait hooks registered by the leaf; `message_beep` through a `sound` hook |
| `appassoc` (shell) | audio | 1 (`guid`, 8 sites) | move the GUID helper to `com` |
| `jobs`, `sync` | msi, fdi | 5 (`Job`, `start`, `run`) | jobs registry: a leaf registers its job kinds |
| `nt`, `nt6::ui10` | winrt | 2 (`activation_factory`, `guid_bytes`) | RoGetActivationFactory through the registry |
| `ole` | storage | 2 (`api_args`, `method_args`) | part of storage's dispatch |
| `sync`, `netcfg`, `nt6` | winsock, inet | 4 (`select_ready`, `local_ipv4`, `Handles`) | wait hook; `local_ipv4` moves to `netcfg` |
| `security`, `userchoice` | trust, cryptapi | 3 (`publisher`, `Md5`, `base64`) | `Md5`/`base64` to a small `hash` module in core; `publisher` via a hook (UAC prompt) |
| `controls`, `ole`, `misc` | commdlg, filedialog | 4 (the color dialog's panel, `choose_color`, `item_from_parsing_name`) | dialog registry, or keep commdlg in core |
| `controls` | commctrl | 2 (`draw_image`, `icon_image`) | image lists' drawing moves to core (`icon`) |
| `nt6` (its own dispatch) | nt6::wintrust, inet, urlmon, gdiplus | 5 | nt6's sub-dispatch registers like the rest |
| `msi` (leaf) | lnk | 2 | `lnk` to core (the shell uses it too) |

Together: 45 items, about 90 sites, plus the registry itself.

**Clean leaves today** (nothing outside the family uses them except
through what a registry replaces): gdiplus (15.8k), comctl32, treeview,
rebar, tabs, msxml, webbrowser, shelllink, appassoc, bindctx, picture,
catmgr, advpack, rpcrt4, profile, ntnative, published, endsession (and
`ole`, `x86`, which are dispatchers themselves).
Nearly clean (one hook or one moved helper): d3d11 + opengl (via
otw-shader), d3dcompiler, dwrite, audio, msi/fdi/cab, taskschd, winrt,
inet + nt6's WinHTTP, trust + nt6's WinTrust, winsock.

Modules the leaves' families pull in but the core needs too, so they
stay in the core: `controls` (USER's built-in controls, `message_box`),
`adapter`/`gpu` (the display adapter: `nt`, `nt6::display`, `user`),
`fonts`, `fontvar`, `fontlink` (GDI's text), `assoc`, `explorer`,
`shellfolder`, `userchoice` (ShellExecute lives in `unicode`, `xp_user`
and `shell32`), `wallpaper`, `netcfg` (computer name, proxy settings).
`xml` goes with msxml and taskschd, its only users.

## 3. How a call finds its function, and a registry

Today a call goes `kernel` -> `SystemCalls::call` (`ApiContext` in
`win32/mod.rs`) -> one of two hand-written chains:

- 32-bit: `dispatch_with_memory` (`win32/mod.rs`, ~190 lines) asks
  module after module: ordinals first (winsock, commctrl, modern, fdi, msi,
  shell, ole, mfc), cross-process messages (`xmsg`), then by name
  (`clock::api`, `power`, `sync`, `security::api`, `services::api`,
  `cryptapi`, then by DLL name: rpcrt4, advpack, cabinet, jobs, ktm, msi,
  gdiplus, version, shell32, advapi32 registry, `emfdc`/`gdipath`/`ttfont`
  intercepting GDI, comctl32, commctrl, xp_user, profile, unicode, xp,
  misc, modern), and last the big per-DLL modules (winsock, msvcrt20,
  kernel32_base, user, gdi, shell32, shlwapi, comdlg32). `arg_count` /
  `own_arg_count` repeat the same chain to give the stack size, and
  `has_implementation` a third time.
- 64-bit: `x64::call` (~150 lines): `sandbox` first, then ucrt, msvcrt64,
  dwrite, nt6's gdiplus, audio, opengl, d3d11, taskschd (`TS_`), winrt
  (`WR_`), `sync::preempt`, console, procs, ipc, seh64, nt, nt6, its own
  64-bit functions, and then the 32-bit chain with the arguments narrowed.
- COM methods and GetProcAddress thunks: `entry_points()` lists every
  method name per pseudo-DLL (`OLE32.dll`: storage, shelllink,
  shellfolder, bindctx, picture, catmgr, msxml, filedialog, webbrowser,
  audio; `d3d11.dll`, `DWrite.dll`, `combase.dll`, `taskschd.dll`), and
  `com::create_instance` compares the CLSID against each leaf's.
- Window classes: `user` maps class names to procedures, comctl32's and
  commctrl's among them.

The order is part of the behaviour (the sandbox's check comes first, a
metafile DC's GDI calls are recorded before GDI draws them, a 32-bit
program's pipes go to `ipc`). A registry must keep it, and must keep
`arg_count` and the call agreeing.

A leaf can register without the core naming it, as `kernel::contain`
learns how a process ends (`host::on_ended`, #387):

```rust
// otw-win32-core: win32/dlls/registry.rs
pub trait Dll: Sync {
    /// Lower runs first (sandbox 0, interceptors 10, by-name 50, by-DLL 90).
    fn order(&self) -> u8 { 50 }
    /// Stack slots of a 32-bit call, or None when it is not this DLL's.
    fn arg_count32(&self, dll: &str, name: &ImportName) -> Option<usize>;
    fn arg_count64(&self, dll: &str, name: &str) -> Option<usize> { None }
    fn call32(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str,
              name: &ImportName, args: &[u32], caller: u32) -> Option<ApiOutcome>;
    fn call64(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str,
              name: &str, args: &[u64]) -> Option<ApiOutcome> { None }
    /// COM methods and other guest-callable entry points: (pseudo-DLL, name).
    fn entry_points(&self) -> Vec<(String, String)> { Vec::new() }
    /// CoCreateInstance: the objects this DLL makes.
    fn create_instance(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory,
                       clsid: &[u8; 16], out: u32) -> Option<u32> { None }
    /// Window classes it implements: (class name, procedure).
    fn window_classes(&self) -> &'static [(&'static str, WndProc)] { &[] }
    /// Called while a thread waits or idles (audio buffers, MSI's jobs).
    fn poll(&self, ctx: &ApiContext) -> bool { false }
}

static DLLS: OnceLock<Vec<&'static dyn Dll>> = OnceLock::new();
/// Called once, before the first program starts, by the crate that
/// builds the system (the `otw` crate, the bare-metal kernel's main).
pub fn register(dlls: Vec<&'static dyn Dll>) { /* sort by order(), set */ }
```

```rust
// otw (the top crate) or baremetal/src/main.rs: the only list of leaves
otw_win32_core::dlls::register(vec![
    &otw_win32_gfx3d::D3D11, &otw_win32_gfx3d::OPENGL, &otw_win32_d3dcompiler::DLL,
    &otw_win32_dwrite::DLL, &otw_win32_gdiplus::DLL, &otw_win32_audio::DLL, ...
]);
```

The leaf's per-process state leaves `SharedState`: a type-keyed slot
(`shared.ext::<d3d11::State>()`, a `HashMap<TypeId, Box<dyn Any>>` made
on first use) instead of 30 named fields. That is the bulk of the
mechanical work (~700 `shared.d3d11`-style sites, 116 of them audio's, 99
d3d11's), but a sed-like change per field.

Why not a linker-section registry (`inventory`, `linkme`): the bare-metal
kernels are UEFI PE images built with `build-std` for a custom target; an
explicit list in the one crate that builds the system costs one line per
leaf and works on every target. The probe order costs what today's chain
costs (it is the same chain, in a `Vec`); a name -> handler table could
come later, but needs each leaf to list its names, which `match`-based
`arg_count`s don't today.

## 4. Which tests load which DLLs

### Real-program tests

Eight test files run a real program today (nine `#[ignore]` tests): the
pre-release check, `make test-release` (#893). Everything else a real
program needed is held by unit tests of OTW's code alone, which a change
selects by crate. The table below is `tests/real-test-dlls.tsv`, which
`scripts/affected-tests.py` reads to say which of the eight a change can
affect:

| Test file | Tests | Leaf crates its program calls | From (`tests/real-test-dlls.tsv`) |
|---|---:|---|---|
| `dotnet_ilspy` | 1 | com, crypto, dwrite, gdiplus, net | not traced (ILSpy 9.1, a real .NET 8 WPF program, #58): WIC (in otw-win32-gdiplus) for its bitmaps, DirectWrite for its text, BCrypt for its single-instance mutex name, urlmon for its pack URIs, COM/OLE by its runtime |
| `dotnet_winforms` | 1 | com, comctl, dwrite, gdiplus, shell | not traced (a .NET 8 WinForms program, #171): GDI+ for drawing, comctl32 for its ListView and ImageList, shell32 icons, COM/OLE, DirectWrite by its runtime |
| `firefox32_start` | 1 | audio, crypto, d3dcompiler, dwrite, gfx3d, net, shell | audio 1/1, crypto 30/3, d3dcompiler 14/1, dwrite 5249/64, gfx3d 2740/148, net 26067/40, shell 2/2 |
| `firefox_setup` | 1 | com, dwrite, net, shell | com 57/42, dwrite 8/2, net 224/33, shell 105/16 |
| `firefox_start` | 1 | audio, com, crypto, dwrite, gfx3d, net, shell | audio 1/1, com 6/3, crypto 30/3, dwrite 10417/74, gfx3d 6423/11, net 14430/40, shell 32/9 |
| `libreoffice_setup` | 1 | dwrite, gdiplus, msi, net, shell | msiexec not traced (LibreOffice 26.8.3's MSI through the built-in msiexec, #482: Windows Installer's engine and its cabinet unpacking); soffice.exe/soffice.bin to the Start Center: dwrite 1145/41, gdiplus 1/1, net 6/3, shell 4/2 |
| `notepadpp_unicode` | 1 | comctl, shell | not traced (#706): Notepad++'s installer and editor use the common controls and shell links, and the common item dialogs (shell) |
| `vlc_play` | 2 | audio, com, crypto, gfx3d, net, shell | audio 2606564/8, com 4/2, crypto 1030/1, gfx3d 35869/53, net 18/3, shell 126/9 |

`dotnet_ilspy`, `dotnet_winforms` and `notepadpp_unicode` were never
traced (their rows are written by hand from what the programs use);
`libreoffice_setup`'s is traced for LibreOffice itself, by hand for
msiexec. `scripts/test-dlls.sh` rewrites the rows of the tests it traces.

Turned around, with the leaf crates' own dependencies as `cargo metadata`
gives them (a change to dwrite rebuilds comctl, which uses it; net ->
crypto -> msi; d3dcompiler -> gfx3d):

| A change in | Rebuilds (leaves) | Pre-release tests it can affect | of |
|---|---|---|---:|
| d3dcompiler | d3dcompiler, gfx3d | `firefox32_start`, `firefox_start`, `vlc_play` | 3 of 8 |
| gfx3d | gfx3d | `firefox32_start`, `firefox_start`, `vlc_play` | 3 of 8 |
| dwrite | comctl, dwrite | `dotnet_ilspy`, `dotnet_winforms`, `firefox32_start`, `firefox_setup`, `firefox_start`, `libreoffice_setup`, `notepadpp_unicode` | 7 of 8 |
| gdiplus | gdiplus | `dotnet_ilspy`, `dotnet_winforms`, `libreoffice_setup` | 3 of 8 |
| audio | audio | `firefox32_start`, `firefox_start`, `vlc_play` | 3 of 8 |
| msi | msi | `libreoffice_setup` | 1 of 8 |
| net | crypto, msi, net | `dotnet_ilspy`, `firefox32_start`, `firefox_setup`, `firefox_start`, `libreoffice_setup`, `vlc_play` | 6 of 8 |
| crypto | crypto, msi | `dotnet_ilspy`, `firefox32_start`, `firefox_start`, `libreoffice_setup`, `vlc_play` | 5 of 8 |
| comctl | comctl | `dotnet_winforms`, `notepadpp_unicode` | 2 of 8 |
| shell | shell | `dotnet_winforms`, `firefox32_start`, `firefox_setup`, `firefox_start`, `libreoffice_setup`, `notepadpp_unicode`, `vlc_play` | 7 of 8 |
| com | com | `dotnet_ilspy`, `dotnet_winforms`, `firefox_setup`, `firefox_start`, `vlc_play` | 5 of 8 |

A change to the core, the kernel, the platform or another crate below
the leaves can affect all eight.

How the table was first made (2026-12-12, before #893): there were 34
`#[ignore]` tests in 28 files then (Firefox's installers, updater and
tasks, IE5, IrfanView, Notepad++, NotepadNext, the VC++ redistributable,
VLC's installer, ANGLE and several guest programs besides the ones kept),
and the numbers of the rest of this document that say "of 34" count
those. `scripts/test-dlls.sh` ran them on mini2 (20 min, three at a time,
each under `timeout 15m`) with `OTW_TRACE_API=1`, which logs every call
into the subsystem as `api DLL!Name`, COM methods and GetProcAddress
thunks resolved to their (pseudo-)DLL. Tests that start the `otw-vm`
binary (Firefox, VLC) send its stderr to a log in `target/tmp`; those
logs were counted the same way. The trace slows the programs down, so
many tests ran out of their own time limits: what is counted is what they
called until then (Firefox's start: 1.4 million calls to 816 functions;
Firefox 32-bit: 4.5 million to 961).

A call goes to a leaf crate when its DLL is the leaf's as a whole
(d3d11, dxgi, dcomp, opengl32, d3dcompiler_47, dwrite, gdiplus, msi,
cabinet, advpack, wininet, winhttp, ws2_32, wsock32, crypt32, wintrust,
taskschd, msxml), or when the only dispatch that names the function
(`"Name" =>` in a match, or a COM method table) is in one leaf
(`ShellLinkW_SetPath` -> shell, `Xml_Release` -> com, `ImageList_Create`
-> comctl, `waveOutOpen` -> audio); everything else, KERNEL32, USER32,
GDI32, ADVAPI32's registry, the CRTs, is the core's
(`scripts/module-deps.py --test-dlls DIR`).

What the 34 showed, and what still holds for the eight: there are two
kinds of leaf. The graphics and media ones (gfx3d, d3dcompiler, audio,
gdiplus, msi) are loaded by few programs, so a change there leaves most
of the real programs alone. The small COM, shell, common-control,
networking and crypto families are loaded by nearly every installer and
program (shell links, IXMLDOMDocument, image lists, WinVerifyTrust,
sockets): splitting them out shrank the core and its build, but says
little about which programs a change can affect.


### The other tests

- Unit tests (3,347 `#[test]` in `src/`) move with their module; the
  counts per module are in `scripts/module-deps.py --tests`. Per proposed
  crate: core 1,576, gfx3d 480, otw-fs 234, otw (shell, vm) 222,
  kernel 161, otw-shader 139, gdiplus 123, net 111, dwrite 59,
  d3dcompiler 54, audio 34, com 31, crypto 31, msi 28, shell 28,
  platform 26, comctl 10.
- Integration tests that run a small guest program (`tests/*_vm.rs`,
  not ignored) belong to what their program exercises:
  `d3d11_vm` (14 tests) -> gfx3d + d3dcompiler, `opengl_vm` (5) ->
  gfx3d (`gdiplus_vm` and `fonts_vm`, listed here at first, are unit
  tests of gdiplus and of the core's fonts since #893), `audio_vm`, `sound_vm` -> audio, `winsock_vm` -> net, `console*_vm`,
  `spawn_vm`, `threads*_vm`, `tids_vm`, `hello*_vm`, `eh_vm`, `seh64_vm`,
  `dep_vm`, `dbgstr_vm`, `endsession_vm`, `tray_vm`, `window_menu`,
  `clipboard_color`, `paint_vm`, `pe_smoke`, `arm64_guests` -> core +
  kernel (they run whatever any program needs). `fat32_fsck`,
  `otw_disk`, `ntfs_3g`, `own_drive` -> otw-fs; `update_release` ->
  update; `boot_machine`, `kernel_machine`, `vga_video` -> machine/kernel;
  `layering` -> all (to be replaced, see risks).

## 5. Proposed layout

```mermaid
flowchart BT
  platform["otw-platform 4.6k<br/>platform, std shim, print macros, sized"]
  kernel["otw-kernel 18.7k"]
  fs["otw-fs 20.2k<br/>fat32, ntfs, filesystem, archive, acpi, audio, update"]
  shader["otw-shader 15.3k<br/>dxbc, bc, format, tessellator, glsl, raster"]
  core["otw-win32-core 156k<br/>NTDLL, KERNEL32, USER32, GDI32, CRTs, COM plumbing,<br/>shell32/shlwapi helpers, registry, security, sync, dispatch"]
  d3dc["d3dcompiler 10.6k"]
  gfx["gfx3d 39.8k<br/>d3d11, dxgi, dcomp, opengl"]
  dw["dwrite 5.4k"]
  gp["gdiplus 15.9k"]
  au["audio 5.1k"]
  msi["msi 7.4k<br/>msi, cab, fdi, advpack, inf"]
  net["net 10.5k<br/>wininet, winhttp, winsock, firewall"]
  cr["crypto 4.0k<br/>cryptapi, wintrust"]
  cc["comctl 4.9k"]
  sh["shell 3.9k<br/>shelllink, file dialogs, commdlg, webbrowser"]
  com["com 7.6k<br/>msxml, taskschd, winrt, storage, ..."]
  otw["otw 24.8k<br/>vm, session, machine, shell; registers the leaves"]
  bm["baremetal (otw-kernel binary)"]
  kernel --> platform
  fs --> platform
  shader --> platform
  core --> kernel & fs
  d3dc --> shader
  gfx --> core & shader & d3dc & dw
  dw --> core
  gp --> core & dw
  au --> core
  msi --> core & cr
  net --> core
  cr --> core & net
  cc --> core
  sh --> core & cc & com
  com --> core
  otw --> gfx & gp & au & msi & sh & net & cr & cc & com & dw & d3dc
  bm --> otw
```

(`--crates` prints the sizes and checks the layout: with the inversions of
section 2 done, nothing points the wrong way.)

### Sizes

| Crate | Lines | Files | Unit tests |
|---|---:|---:|---:|
| otw-platform | 4,625 | 19 | 26 |
| otw-kernel | 18,718 | 24 | 161 |
| otw-fs | 20,175 | 45 | 234 |
| otw-shader | 15,310 | 22 | 139 |
| otw-win32-core | 155,754 | 174 | 1,576 |
| otw-win32-d3dcompiler | 10,589 | 13 | 54 |
| otw-win32-gfx3d | 39,806 | 54 | 480 |
| otw-win32-dwrite | 5,416 | 2 | 59 |
| otw-win32-gdiplus | 15,854 | 16 | 123 |
| otw-win32-audio | 5,137 | 4 | 34 |
| otw-win32-msi | 7,395 | 15 | 28 |
| otw-win32-net | 10,458 | 18 | 111 |
| otw-win32-crypto | 3,980 | 8 | 31 |
| otw-win32-comctl | 4,934 | 5 | 10 |
| otw-win32-shell | 3,904 | 6 | 28 |
| otw-win32-com | 7,616 | 13 | 31 |
| otw (top) | 24,789 | 32 | 222 |

## 6. Order of work

Each step builds and passes the whole suite on its own; nothing moves
before the registry exists.

1. **Registry in place, in one crate** (the largest step, no file moves):
   the `Dll` trait, `register`, the type-keyed state; turn
   `dispatch_with_memory`, `arg_count`, `has_implementation`, `x64::call`,
   `entry_points`, `com::create_instance` and `user`'s class table into
   loops over it; one leaf at a time (d3dcompiler, gdiplus, dwrite, d3d11
   + opengl, audio, msi, net, crypto, comctl, shell, com). Size: ~218
   references in the core rewritten, 30 state fields and ~700 field
   uses, ~13 `impl Dll`. A test per leaf pins that its functions still
   reach it (and in the same order relative to the interceptors). Risk:
   order and dispatch speed (#390, #397 just took allocations out of this
   path): `cargo test --lib x64` and the allocation tests of #390 hold it.
2. **The 45 inversions** of section 2 (move `outline_figures`, GUID/MD5
   helpers, `local_ipv4`, image-list drawing; idle and job hooks). ~90
   sites. Small, independent commits. **Done (#403)**: see
   [step 2 as done](#step-2-as-done-403).
3. **otw-platform** and **otw-shader** out (no registry needed: they use
   nothing above them). platform: the `std` shim, `eprintln!`/`println!`/
   `thread_local!` for no_std as `#[macro_export]` macros, `sized` moved
   in, `TestHeap`. shader: 22 files. **Done (#402)**: see
   [step 3 as done](#step-3-as-done-402).
4. **otw-kernel**, **otw-fs** out. kernel has no reference above it.
   **Done (#404)**: see [step 4 as done](#step-4-as-done-404).
5. **otw-win32-core** and the leaves: move the directories; in each
   leaf, `lib.rs` is `pub mod win32 { pub use otw_win32_core::win32::*;
   pub mod d3d11; }` plus `pub use otw_win32_core::{kernel, platform};`,
   so the leaf's `crate::win32::gdi::...` and `super::` paths keep
   resolving and almost no path is rewritten (glob re-exports lose to the
   local module). 14 `pub(crate)` items the leaves use become `pub`.
   **The core done (#405)**, the leaves still in `otw-vm`: see
   [step 5, the core, as done](#step-5-the-core-as-done-405).
   **First leaves done (#405)**: d3dcompiler, dwrite, gdiplus, gfx3d;
   see [step 6, the first leaves, as done](#step-6-the-first-leaves-as-done-405).
6. **The top crate `otw`** (vm, session, machine, shell) keeps the name
   `otw-vm`, so `baremetal/` and `tests/` keep `otw_vm::`, and registers the
   leaves. Integration tests stay there.
7. **CI selection**: `cargo metadata` gives crates -> reverse dependencies;
   the test -> DLL table of section 4 (kept as a file, refreshed by
   `scripts/test-dlls.sh`) gives the real-program tests per leaf.
   verify.sh reruns everything when the core or below changed.

Honest size: steps 1-2 are 2-4 agent-days of careful work (the registry
touches the hottest path and the order matters); steps 3-6 are mostly
mechanical moves plus fixing what the compiler finds, 2-3 days, mostly
waiting for builds; step 7 one day. About a week, done in 5-7 merges,
each a full verify.

### Risks

- **The bare-metal kernels.** `baremetal/` depends on `otw-vm` with
  `default-features = false` and builds for two UEFI targets plus the
  `x86_64-otw-uefi.json` target with `build-std`: every new crate must be
  `no_std` + `alloc` without `std`, take `std`/`emulator` features and
  forward them (`otw-win32-core/std`, ...). A feature forgotten in one
  leaf builds on the host and fails only in the kernel build: both kernel
  builds belong in every step's check.
- **The std shim.** Every file starts with `use crate::platform as std;`
  and `use crate::platform::prelude::*;`; lib.rs defines `eprintln!`,
  `println!`, `print!`, `thread_local!` for no_std. In a leaf `crate::`
  is the leaf, so either the leaf's lib.rs re-exports `platform` (step
  5's shim does) or each file changes to `otw_platform`. The macros must
  be `#[macro_export]`ed from otw-platform and imported with
  `#[macro_use] extern crate otw_platform;`.
- **build.rs** only sets `OTW_BUILD_VERSION` for `update::VERSION`; it
  moves with `update` (otw-fs). `include_str!`/`include_bytes!` with
  relative paths (fonts in `binaries/fonts/`, `scripts/fonts.manifest`:
  6 in `fonts`, `gfx`, `fontlink`, `ttfont` tests) and 24
  `CARGO_MANIFEST_DIR` uses (test data, `test_binary`) need their paths
  adjusted per crate.
- **Generics.** 907 functions are generic over `M: GuestMemory + ?Sized`.
  Across crates they are instantiated again in each crate that calls
  them: more code to compile than now unless the hot ones take
  `&mut dyn GuestMemory` (540 already do).
- **Proc macros:** none in the crate; nothing to do.
- **tests/layering.rs** reads `src/<layer>`; after the split cargo itself
  enforces the layers. Keep it until step 6, then replace it with a check
  of `cargo metadata` (no leaf depends on another leaf except the allowed
  ones; nothing depends on `otw`).
- **Unit tests that cross families** (10k references in test code, e.g.
  `opengl::tests_*` using d3d11's shaders, d3d11's pipeline tests using
  d3dcompiler) become dev-dependencies; a dev-dependency on a crate that
  depends on you (core's tests using a leaf) compiles a second copy of the
  core and its types don't match. The script lists test edges in
  `--json` (`test_edges`): those from the core to a leaf have to move to
  the leaf's tests.
- **Coverage of the parser.** `module-deps.py` resolves names, not types:
  a method call on a value of a leaf type (`state.flush()`) has no path
  and is not counted, and a macro that builds a path from pieces would be
  missed. The compiler will find what it missed in step 5; the numbers
  here are a floor for the sites, not for the items (an item is always
  named once, where it is imported or called).

### What it would change in build time and memory

Estimates, not measurements (to be measured at step 3, with
`cargo build --timings`): rustc's time and memory grow with the code in
one crate; today the lib's test build peaks at ~8 GB and takes 5-8 min.

- A change in a leaf (d3dcompiler): rebuilds d3dcompiler (10.6k), gfx3d
  (39.8k, which uses it) and the top crate (24.8k), then relinks the test
  binaries: ~75k lines instead of 356k, roughly 1-2 min, and the lib's
  peak memory is that of the biggest crate built (~1-2 GB).
- A change in the core: core (156k) then the 11 leaves in parallel
  (the longest, gfx3d, 40k) then the top: ~220k lines on the critical
  path, ~60% of today, with more parallelism; peak memory ~45% of today's
  (the core alone), more if several leaves build at once (cap with `-j`).
- No change: as now.

### The merges of 2026-12-11/12, under the split

| Merge | Files | Crates changed | Retest |
|---|---|---|---|
| #382 d3d11 split draws | d3d11 api/pipeline/stats (+ baremetal heap/runner) | gfx3d | **partial**: gfx3d's 480 unit tests, `d3d11_vm`, `opengl_vm`, 5 of 34 real tests (`firefox_start`, `firefox32_start`, `vlc_play` x2, `angle_real`); the baremetal part: the kernel builds |
| #379 dcomp surfaces | d3d11 api, com, api/composition | gfx3d | **partial**, as #382 |
| #375 hull/domain shaders | d3dcompiler (+ a d3d11 pipeline test) | d3dcompiler, gfx3d's tests | **partial**: d3dcompiler's and gfx3d's unit tests, the same 5 real tests |
| #376 D3DDisassemble | d3dcompiler, d3d11 api | d3dcompiler, gfx3d | **partial**, as #375 |
| #374 dwrite variable fonts | dwrite, fonts, fontvar, win32/mod.rs | dwrite **and core** | full (fonts/fontvar are GDI's too) |
| #373 32-bit threads on kernel tasks | kernel32, xp, baremetal | core | full |
| #387 kernel lock | kernel/lock.rs, commctrl | kernel, comctl | full |
| #389 OTW's fonts on every host | fonts | core | full |
| #390 dispatch allocations | kernel, win32/mod.rs, x64, d3d11, raster, audio, cryptapi, ole | kernel, core, ... | full |
| #397 trace switches once | platform, x64 | platform, core | full |

4 of 10 partial: each would have run 5 of the 34 real-program tests
(Firefox 32/64-bit start, VLC's two playback tests, ANGLE) and the unit
tests of 2-3 crates (~600 of 3,347), and skipped the installers (Firefox
setup x7, IE5, IrfanView x2, Notepad++ x2, NotepadNext x3, vcredist x2,
VLC setup), the updater tests and 14 crates' unit tests. The other 6
touched the core, the kernel or the platform and need everything, as
today.

## Step 2 as done (#403)

After the registry (#401) took the dispatch, state, COM classes, window
procedures, idle/wait hooks, jobs and the UAC publisher out of the core,
`--crates` counted 18 references from the core to a leaf (CORE-LEAF)
and four other wrong-way edges. Each helper moved down, with its tests:

| Helper | From (leaf) | To (core) | Users |
|---|---|---|---|
| `outline_figures`, `Segment`, `Figure` (TrueType contours as lines and cubic Béziers) | `dwrite` | `ttfont` | `ttfont` (GGO_BEZIER), `gdipath` (text in a path), `dwrite` |
| `Md5`, `base64` | `cryptapi` | new `hash` | `userchoice` (Firefox's UserChoice hash), `cryptapi` |
| `icon_image`, `draw_image` (an icon handle's image, drawn into a DC) | `commctrl` | `icon` | `controls` (SS_ICON), `commctrl`, `treeview` |
| `guid` (a GUID's text as its bytes) | `audio::wasapi` | `com` | `appassoc`, `audio` |
| `lnk` (the .LNK format) | `otw-win32-shell` | the core (no file moved) | `msi`, `shelllink`, `shell::setup` |

And `registry.rs`'s `#[cfg(test)] crate::leaves::register();` was a
statement the script counted as normal code; a `#[cfg(test)]` statement
or item is test code now. CORE-LEAF is 0 and no edge points the wrong
way: `scripts/module-deps.py --check` says so (exit 1 and the
references otherwise), and `tests/layering.rs`'s `the_core_uses_no_leaf`
runs it in `cargo test`.

## Step 3 as done (#402)

The repo is a Cargo workspace: `otw-vm` at the root, `crates/otw-platform`
and `crates/otw-shader` beside it (`default-members` = all three, so
`cargo test` at the root builds and runs all of them into the one
`target/`; `baremetal/`, `apps/` and `vendor/` are excluded and keep their
own). `otw-vm` re-exports both where they were (`crate::platform`,
`kernel::sized`, `win32::d3d11::{dxbc, bc, format, tessellator}`,
`win32::opengl::glsl`, `win32::raster`), so no call site changed; the
dxbc test shaders moved to `crates/otw-shader/src/dxbc/testdata` and the
`include_bytes!` paths of d3d11's and d3dcompiler's tests with them.
`module-deps.py` reads the crates where `otw-vm` re-exports them.

What the analysis did not see: `sized` used `kernel::contain` (the
headless runner's containment of a nested process, #366), an edge inside
`kernel` until `sized` left it. The `fallible()` counter moved down into
`sized`; `TestHeap` calls a refusal hook that `contain::host` registers
in `nested(pid)`. And four dxbc tests compile HLSL with `d3dcompiler`:
their HLSL parts moved to `otw-vm` (`win32::d3d11::compiled_shader_tests`),
sharing the interpreter's checks through otw-shader's `testing` feature
(a dev-dependency of `otw-vm`).

Measured on mini2 (16 threads, another job in the other slot), with
`scripts/cargo.sh test --no-run` (all test binaries) unless noted; the
edit is a constant in `dxbc/exec.rs`; peak memory is the largest
process (GNU time's maximum RSS):

| | before (master 62bc7553) | after |
|---|---|---|
| clean (dependencies included) | 7m 15s, 13.9 GB | 7m 32s, 13.7 GB |
| the workspace's crates from scratch | 7m 26s, 13.7 GB (otw-vm) | 6m 54s, 13.6 GB (otw-vm alone); 6m 25s (all three) |
| a shader file edited | 2m 58s, 9.0 GB: all of otw-vm | **41 s, 5.9 GB**: otw-shader, then otw-vm (incremental: nothing of its own changed) and the test binaries relinked |
| ... and edited back | 3m 04s, 8.8 GB | 43 s, 5.7 GB |
| a shader file touched | 1m 18s, 5.7 GB | 38 s, 5.6 GB |
| a shader file edited, `test -p otw-shader --no-run` | (no such unit: the lib's 2m 58s) | **5.9 s, 0.54 GB** |

The shader's 139 tests then run in their own binary
(`cargo test -p otw-shader`, 108 s at opt-level 1, most of it the
quad/helper property tests). The clean build does not change: `otw-vm`,
336k lines, is still one unit, and it is the build's critical path and
its peak memory. What changes is an edit below it: rustc's incremental
cache sees otw-shader's interface unchanged and keeps nearly all of
otw-vm's work, where before the same edit, inside the crate, redid 3
minutes of it.

## Step 4 as done (#404)

`crates/otw-kernel` is the kernel (`src/kernel`, 18.8k lines, 161 unit
tests) and `crates/otw-fs` the file-system/update layer (`fat32`, `ntfs`,
`filesystem`, `archive`, `acpi`, `audio`, `update`: 20.2k lines, 234
unit tests). `module-deps.py --crates` found nothing above them, and the
compiler agreed: neither crate needed a hook. Both take `std` (and the
kernel `emulator`, for Unicorn's `cpu`, `space`, `scheduler`) from
`otw-vm`'s features and build without std for the three bare-metal
targets. `otw-vm` re-exports them where they were
(`pub use ::otw_kernel as kernel;`, `pub use ::otw_fs::fat32;`, ...); in
otw-kernel the 46 `crate::kernel::` paths became `crate::`, and
`module-deps.py` reads the crate's `crate::` as `crate::kernel::`
(`CRATE_ROOT_AT`), so the graph is unchanged (245 units, 1,637 edges).
`build.rs` moved with `update` (`crates/otw-fs/build.rs`); the release
workflow reads the release key from `crates/otw-fs/src/update/mod.rs`.

What the analysis did not see:

- **A package already named `otw-kernel`.** The bare-metal kernel's
  package (`baremetal/`) was called `otw-kernel`, and Cargo refuses two
  packages of one name and version in one lockfile ("package collision in
  the lockfile"). The bare-metal package is now `otw-baremetal`; its
  binary keeps the name `otw-kernel`, so `otw-kernel.efi` and every
  script that boots it are unchanged.
- **Test helpers other modules' tests used.** `#[cfg(test)]` is set only
  for the crate under test, so helpers in the moved code that `otw-vm`'s
  tests called (`pe::testing` for small PE files, the resource builders
  `image_with`/`version_block`, `memory::TestWindow`, the FAT32
  `test_image`, the signed test manifests) vanished for them. They are now
  `#[cfg(any(test, feature = "testing"))]` modules named `testing`
  (`resources::testing`, `fat32::testing`, `update::manifest::testing`;
  the old `tests` modules re-export them), and `otw-vm` turns `testing` on
  as a dev-dependency, as with otw-shader.
- Paths: `include_bytes!` of the shell's tests into `archive`'s test data,
  and `CARGO_MANIFEST_DIR` (`binaries/guests/HELLO.EXE`, `test_binary`)
  now go up two directories from the crate.

Measured on mini2 as for step 3 (`scripts/cargo.sh test --no-run`, all
test binaries; another job in the other slot), the edit a string in
`stub_missing` (`kernel/mod.rs`, now `crates/otw-kernel/src/lib.rs`), a
non-generic function's body:

| | before (master 3dcb3188) | after |
|---|---|---|
| clean (dependencies included) | 5m 49s, 10.6 GB | 5m 48s, 10.4 GB |
| a kernel file edited | 1m 57s, 8.3 GB: all of otw-vm | **22 s, 4.4 GB**: otw-kernel, then otw-vm (incremental: nothing it sees changed) and the test binaries relinked |
| ... and edited back | 2m 04s, 8.4 GB | 21 s, 4.4 GB |
| a kernel file touched | 24 s, 4.6 GB | 21 s, 4.3 GB |
| a kernel file edited, `test -p otw-kernel --no-run` | (no such unit: the lib's 1m 57s) | 43 s, 0.52 GB (the first time: otw-kernel's lib is built again with its own features, without `testing`) |

The clean build stays where it was (otw-vm, 300k lines, is still its
critical path and its peak memory); an edit in the kernel or the file
systems no longer recompiles the Win32 layers.

## Step 7 as done (#406)

`scripts/affected-tests.py RANGE` (default `origin/master..HEAD`) prints
the crates a change is in, the crates that depend on them, the
`cargo test` arguments (`--format cargo`: `--workspace`, `-p A -p B`, or
nothing) and the real-program test files to run (`--format real`: `ALL`
or one per line). It reads the workspace from `cargo metadata` (a file
belongs to the deepest package directory that holds it; dependencies of
every kind, followed backwards), so a crate #405 adds needs no edit. The
real-program tests come from `tests/real-test-dlls.tsv`, the table of
section 4 as a file: per test file, the leaf crates its program calls.
`scripts/test-dlls.sh` rewrites the rows of the tests it traced
(`affected-tests.py --update-table DIR`, which maps each call to a crate
with `module-deps.py`'s DLL and dispatch-name rules); a test file missing
from the table always runs.

The rules, per changed file:

| A change to | runs |
|---|---|
| `*.md`, `docs/`, `blog/`, `LICENSE` | nothing |
| `Cargo.toml`, `Cargo.lock`, `build.rs` (any), `.cargo/`, `vendor/`, `baremetal/`, `.github/`, `scripts/cargo.sh`, `scripts/toolchain.sh`, `tests/common/` | everything |
| a file of crate C | `cargo test` of C and every crate that depends on it; real-program tests: if one of those crates is neither a leaf of the table nor the top crate (`otw-vm`), all of them, else those that call one of the leaves |
| `src/win32/<family>/...` of the top crate, while the families still live there | the crate `module-deps.py` proposes for the file; if it is a leaf and no crate but leaves and the top uses it (references in normal code, followed backwards, not past the top crate), the tests that call those leaves, else all |
| `tests/NAME.rs` | `otw-vm`'s tests, and NAME if it is a real-program test |
| a script, `binaries/...` or test data | what uses it: the tests that name it, directly or through other scripts (`tests/d3d11_vm.rs` -> `build-graphics-guests.sh` -> `guests/d3d11tri.c`); everything if code names it (`include_str!`, a build script); nothing for a script nothing names (`run-os.sh`) |
| anything else (`fonts/`, `Makefile`, `apps/`, ...) | everything |

(The figures and examples below are of the day this was done, with 34
real-program tests; eight remain, see section 4.) On the 300 commits
before it (each commit's files against that day's crates and module
graph), the selection would have run 5,142 of the 10,200
real-program test runs (34 tests each time): 112 commits none (101 of
them documentation), 42 some, 146 all of them. Examples:

| Commit | Files | cargo test | Real-program tests |
|---|---|---|---|
| 94d10e8e perf(d3d11) | `src/win32/d3d11/pipeline*.rs` | `-p otw-vm` | 5 of 34: `angle_real`, `firefox32_start`, `firefox_start`, `vlc_play` |
| 6762fda2 feat(d3dcompiler) | `src/win32/d3dcompiler/*`, a d3d11 test | `-p otw-vm` | the same 5 |
| e90c71d5 feat(dwrite) | `src/win32/dwrite.rs` | `-p otw-vm` | 11 of 34 |
| 3e8b980e docs(blog) | `blog/` | nothing | none |
| b873ce6e test(kernel) | a guest `.EXE`, its script, `tests/threads32_vm.rs` | `-p otw-vm` | none |
| 7a4dbd71 perf(win32) | the dispatch (`src/win32/mod.rs`, `x64.rs`) and three leaves | `-p otw-vm` | all 34 |
| 1a1b0c9e refactor(workspace) | `Cargo.toml`, `build.rs`, ... | `--workspace` | all 34 |
| a kernel file today (`crates/otw-kernel/src/...`) | | `-p otw-kernel -p otw-vm` | all 34 |

The unit tests are chosen per crate, so while the families are modules of
`otw-vm` every Win32 change still runs all of `otw-vm`'s tests; #405
narrows that without a change here. The selection is used by CI (a pull
request's `select` job; pushes to master run everything) and by the full
check with `OTW_SELECT=1`. Its tests: `affected-tests.py --self-test` (a
made-up workspace and module graph, run by `tests/affected_tests.rs`, which
also runs it on this workspace).

## Step 5, the core, as done (#405)

`crates/otw-win32-core` is the Win32 core: 177 files of `src/win32` (157k
lines, 1,579 unit tests), everything `module-deps.py` does not put in a
leaf crate. The leaves (38 modules and 7 of `nt6`'s, 116k lines) stay in
`otw-vm` for now, under the shim of step 5: `src/win32/mod.rs` is
`pub use otw_win32_core::win32::*;` and the leaves' `pub mod` lines,
`src/win32/nt6/mod.rs` the same for `nt6`. No path in a leaf, the
bare-metal kernel, the tools or the integration tests changed
(`otw_vm::win32::gdi::...` is the core's through the glob). The core
compiled the first time: #403 had left no reference from it to a leaf.
`module-deps.py` reads the crate where `otw-vm` re-exports it (MOUNTS),
so `--crates` and `--check` see the same graph.

What the compiler found in `otw-vm`:

- **Private items the leaves used.** A child module sees its parent's
  private items; across a crate line it sees only the glob's `pub` ones.
  `nt6`'s helpers for its children (`read_text`, `write_text`,
  `text_units`, `alloc`, `fail`, `set_error`, `new_handle`, `win32`),
  `SharedState::alloc_handle`/`bump_alloc`, `nt::write_random`,
  `user::show_scroll_bar`, `fonts::name_string`, `FaceData::parse`
  became `pub`, and `nt::fill_random`, which only WinINet's TLS uses on
  bare metal: the host build never compiled that call, the kernel build
  found it.
- **Test helpers** (`crt::TestDir`, `nt6::testing`, `slow::testing`,
  `adapter::tests::install_memory`, `netcfg::tests::Drive`, ...) are
  under `#[cfg(any(test, feature = "testing"))]`, as in step 4.
- **State that `cfg(test)` made per thread.** Ten places in the core
  chose, by `cfg(test)`, between a process-wide value and one per test
  thread (tests run side by side): drive C:, the display adapter, the
  logged-on session, prompts, the wallpaper, Explorer's requests, ...
  The shell's and the leaves' tests relied on them, and they are
  `otw-vm`'s tests now, where the core is built without `cfg(test)`. A
  feature cannot choose: `cargo test` builds every binary of the run with
  the dev-dependencies' features, the `otw-vm` runner the integration
  tests start among them, and that runner must keep one adapter for all
  its threads. So both are compiled in with the `testing` feature and
  chosen at run time: `otw_win32_core::testing::on()`, always true in
  the core's own tests, and turned on by `otw-vm`'s unit tests before
  `main` (a constructor, `otw_win32_core::before_unit_tests!`: in
  `.init_array` on Linux, `__mod_init_func` on macOS and `.CRT$XCU` on
  Windows; until #417 it used `.init_array` on Windows too, where
  nothing calls it, and the Windows tests ran without the leaves),
  which also registers the leaves (the core's `cfg(test)` registration
  could not name them any more).
- **Core tests that need the leaves.** 11 of the core's tests asked
  something a leaf answers (COMCTL32's argument counts, DrawIcon in a
  metafile, `SetWindowSubclass` in a 64-bit program, MSI's jobs,
  RoGetActivationFactory, the registry's own order and claims). Their
  leaf parts moved to `otw-vm`'s `leaves::tests`; three tests whose
  subject is a leaf moved to it (`winsock`: a name lookup without the
  lock; `trust`: UAC's publisher; `d3d11`: its DLL name without
  allocating), and SHA-1 moved to `hash` beside MD5 for the core's
  picture tests.
- `assoc`'s two URL tests shared one drive folder (`assoc-url-PID`);
  in the smaller core test binary they overlapped and one removed the
  other's drive. One is `assoc-scheme` now.

Measured on mini2 as for steps 3 and 4 (`scripts/cargo.sh test
--no-run`, all test binaries, another job in the other slot; the d3d11
edit a constant in `d3d11::api`, the gdi edit one in `gdi`'s font
families, each a function's body):

| | before (master fd6b6170) | after |
|---|---|---|
| clean (dependencies included) | 7m 38s, 10.7 GB | **5m 13s, 7.9 GB** |
| a d3d11 file edited | 1m 49s, 7.2 GB: all of otw-vm | **28 s, 1.8 GB**: otw-vm (the leaves, 116k lines) |
| ... and edited back | 1m 44s, 7.5 GB | 26 s, 2.1 GB |
| a gdi file edited | 2m 06s, 6.9 GB | 1m 47s, 5.7 GB: the core, then otw-vm |
| ... and edited back | 2m 03s, 6.9 GB | 1m 43s, 5.7 GB |
| a gdi file touched | 31 s, 4.0 GB | 21 s, 2.8 GB |

Unlike steps 3 and 4, the clean build moved: the biggest unit went from
otw-vm's 300k lines to the core's 157k, and rustc's time and memory grow
faster than the lines of one crate. A leaf's edit no longer rebuilds the
core; a core edit still rebuilds `otw-vm` (it sees the core's changed
metadata), so it costs nearly what it did, until the leaves are crates
of their own that build side by side.

The bare-metal kernels grew, as the Risks section expected of generics
instantiated per crate: `otw-kernel.efi` (release, fat LTO, one codegen
unit) from 14.96 to 16.82 MB on x86_64 (+12%) and from 18.06 to 19.74
MB on aarch64 (+9%). With `-Zshare-generics=y` (instances of the core's
generic functions reused by `otw-vm` instead of made again) the x86_64
one is 16.19 MB: a third of the growth. The rest is to be found (#407).

## Step 6, the first leaves, as done (#405)

Four leaf crates, 72k lines and 717 unit tests out of `otw-vm`:

| crate | modules | lines | unit tests |
|---|---|---|---|
| `otw-win32-d3dcompiler` | `d3dcompiler` | 10.7k | 54 |
| `otw-win32-dwrite` | `dwrite`, `colr` | 5.4k | 56 |
| `otw-win32-gdiplus` | `gdiplus` | 16.0k | 124 |
| `otw-win32-gfx3d` | `d3d11` (with DXGI, DirectComposition), `opengl` | 40.1k | 483 |

Each is the layout of section 6, item 5: the files under
`crates/<crate>/src/win32/`, and `lib.rs` holds an inline
`pub mod win32 { pub use otw_win32_core::win32::*; pub mod d3d11; ... }`
with `pub use` of the core's `platform`, `kernel` and `otw-fs` modules,
so no `crate::win32::...` or `super::` path in them changed. `otw-vm`
re-exports them where they were (`pub use otw_win32_gfx3d::win32::{d3d11,
opengl};` in `src/win32/mod.rs`), and `leaves::register` still names
`win32::d3d11::api::DLL` and the others. `gfx3d` depends on
`d3dcompiler` (its tests compile HLSL) and re-exports it in its `win32`;
neither `gfx3d` nor `gdiplus` uses DirectWrite after all, though section
5 allows both. The one rewrite: `d3dcompiler` named the shader crate
through Direct3D's and OpenGL's re-exports (`crate::win32::d3d11::dxbc`,
`crate::win32::opengl::glsl`), which would have made it depend on
`gfx3d`; those are `otw_shader::dxbc` and `otw_shader::glsl` now.

Each crate's unit tests do what `otw-vm`'s do before `main` (step 5): a
constructor turns on the core's per-test state and registers the
crate's own DLLs (`gfx3d`: OpenGL's and Direct3D's). None of the 717
needed a leaf of another crate; the counts add up to what `otw-vm` had
(1,229 passed, 5 ignored, before and after). `module-deps.py` reads
the four where `otw-vm` re-exports them (MOUNTS), `tests/layering.rs`
reads every `crates/otw-win32-*` as the win32 layer, and
`affected-tests.py` needed nothing: `cargo metadata` puts a file in
its leaf crate, and a leaf's reverse dependencies select its
real-program tests (`crates/otw-win32-gdiplus/...`: `-p otw-vm -p
otw-win32-gdiplus`, and then gdiplus_vm, notepadnext and vcredist; today
`dotnet_ilspy`, `dotnet_winforms` and `libreoffice_setup`).

Build times, measured as in step 5:

| | before the split | step 5 (core) | **step 6, first leaves** |
|---|---|---|---|
| clean | 7m 38s, 10.7 GB | 5m 13s, 7.9 GB | 5m 27s, 8.5 GB |
| a d3d11 file edited | 1m 49s, 7.2 GB | 28 s, 1.8 GB | **17 s, 1.0 GB**: gfx3d, then otw-vm |
| ... and edited back | 1m 44s, 7.5 GB | 26 s, 2.1 GB | 15 s, 1.0 GB |
| a gdi file edited | 2m 06s, 6.9 GB | 1m 47s, 5.7 GB | 1m 53s, 5.7 GB |
| ... and edited back | 2m 03s, 6.9 GB | 1m 43s, 5.7 GB | 1m 46s, 5.7 GB |
| a gdi file touched | 31 s, 4.0 GB | 21 s, 2.8 GB | 24 s, 2.7 GB |

(The clean build ran beside a kernel build in the other slot.) A core
edit costs what it did: the core is the long pole, and the leaves now
build side by side after it.

### The kernel's size (#407)

`otw-kernel.efi` (release, fat LTO, one codegen unit), all three built
on mini2 with rustc 1.100.1, without and with `-Zshare-generics=y` (on
the command line: `--config 'target.<triple>.rustflags=["-Zshare-generics=y"]'`,
which adds to `baremetal/.cargo/config.toml`'s flags; `RUSTC_BOOTSTRAP=1`,
as `build-os-image.sh` already sets for the x86_64 image), in bytes:

| | before the split (552449c0) | step 5, the core (d492be96) | step 6, first leaves |
|---|---|---|---|
| x86_64-otw-uefi.json (the image's) | 14,899,200 | 16,355,328 | **19,695,104** |
| ... shared generics | 15,073,792 | 15,066,624 | **15,067,648** |
| x86_64-unknown-uefi | 14,950,400 | 16,809,984 | 19,726,848 |
| ... shared generics | 16,193,536 | 16,185,344 | 16,182,272 |
| aarch64-unknown-uefi | 18,051,584 | 19,729,920 | **22,993,920** |
| ... shared generics | 12,924,416 | 12,982,272 | **12,988,416** |

Each crate boundary costs more: +10% for the core, another +20% for
four leaves, all of it code (`.text` 13.7 MB before, 18.4 MB now on
x86_64; `.rdata` grew 0.09 MB). It is the generic functions: the core's
~540 `fn f<M: GuestMemory + ?Sized>` and the like are instantiated
again by every crate that calls them, with their generic callees, and
fat LTO does not merge the copies (each was optimised in its own crate
first). With shared generics a crate reuses the instance a crate below
it exported, and the split costs nothing: the three columns are within
0.5% of each other, on both architectures. Before the split, sharing
made x86_64 1-8% bigger and aarch64 28% smaller; it is a different
build, not only a fix for the split, so turning it on for the images
wants a boot of each and the real-program checks. With the eleven
leaves split, the plain builds would grow on (an estimate: +50% over
the unsplit kernel). Turning it on is `build-os-image.sh`'s two cargo
calls for x86_64 (already `RUSTC_BOOTSTRAP=1`) and the aarch64 one
(stable today); the stable `cargo build --target` checks keep their
plain size. Making the core's hot generic entry points take `&mut dyn
GuestMemory` would also cut the copies, on stable, but it is a rewrite
of hundreds of signatures, not a cheap fix.


## Step 6, the other leaves, and step 7's layering check, as done (#405)

Seven more leaf crates, 44.5k lines and 278 unit tests out of `otw-vm`:

| crate | modules | lines | unit tests | depends on |
|---|---|---|---|---|
| `otw-win32-audio` | `audio` (winmm, DirectSound, WASAPI) | 5.3k | 34 | |
| `otw-win32-net` | `inet`, `winsock`, `ws2`, `firewall`; `nt6::{winhttp, inet, iphlp, net, urlmon}` | 10.7k | 113 | rustls, webpki-roots |
| `otw-win32-crypto` | `cryptapi`, `cryptkey`, `trust`; `nt6::{wintrust, crypt}` | 4.0k | 33 | net, rustls, rsa |
| `otw-win32-msi` | `msi`, `cab`, `fdi`, `advpack`, `inf` | 7.6k | 29 | crypto |
| `otw-win32-comctl` | `comctl32`, `commctrl`, `treeview`, `rebar`, `tabs` | 5.1k | 11 | |
| `otw-win32-com` | `msxml`, `xml`, `taskschd`, `winrt`, `catmgr`, `bindctx`, `picture`, `storage` | 7.9k | 32 | |
| `otw-win32-shell` | `shelllink`, `filedialog`, `commdlg`, `webbrowser`, `appassoc` | 3.9k | 26 | |

Same layout as the first four. A crate that depends on another leaf
re-exports that leaf's modules in its own `win32` (crypto re-exports
net's, msi re-exports crypto's), so `crate::win32::winsock` still
resolves in `cryptapi`. `nt6` gets the same treatment: an inline
`pub mod nt6 { pub use otw_win32_core::win32::nt6::*; pub mod winhttp; ... }`.
`otw-vm`'s `src/win32/mod.rs` is now only re-exports, and
`src/win32/nt6/mod.rs` is gone. The TLS stack (rustls, its RustCrypto
provider, webpki, the roots), `rsa`, `sha2` and the custom `getrandom`
moved with the network and crypto crates. `otw-vm` keeps rustls only as
a dev-dependency, for the Firefox stub download test's HTTPS server.
Shell links (`lnk`) are used by both MSI and the shell, so they went to
the core, not to a leaf.

Two leftovers from moving the tests:
- `otw-vm`'s shell tests lock the audio mixer that the sound tests
  share (`win32::audio::TEST_MIXER`). It was `#[cfg(test)]`, which a
  dependency's lib doesn't see, so it is `pub` behind the audio crate's
  `testing` feature, which `otw-vm`'s dev-dependency turns on.
- msi's test constructor registers Winsock through crypto
  (`otw_win32_crypto::win32::winsock::DLL`).

The counts add up: `otw-vm` 512 -> 231 unit tests, the seven leaves
278, the core 1580 -> 1583 (lnk's). `otw-vm` itself is down to 27.2k
lines: vm, session, machine, shell, the leaf registration and the
re-exports.

Build times, measured as before (`scripts/cargo.sh test --no-run` on
mini2, 16 threads):

| | before the split | step 5 (core) | first leaves | **all leaves** |
|---|---|---|---|---|
| clean | 7m 38s, 10.7 GB | 5m 13s, 7.9 GB | 5m 27s, 8.5 GB | **5m 00s, 8.5 GB** |
| a d3d11 file edited | 1m 49s, 7.2 GB | 28 s, 1.8 GB | 17 s, 1.0 GB | **12 s, 0.7 GB** |
| ... and edited back | 1m 44s, 7.5 GB | 26 s, 2.1 GB | 15 s, 1.0 GB | 12 s, 0.7 GB |
| a gdi file edited | 2m 06s, 6.9 GB | 1m 47s, 5.7 GB | 1m 53s, 5.7 GB | 1m 51s, 5.7 GB |
| ... and edited back | 2m 03s, 6.9 GB | 1m 43s, 5.7 GB | 1m 46s, 5.7 GB | 1m 44s, 5.6 GB |
| a gdi file touched | 31 s, 4.0 GB | 21 s, 2.8 GB | 24 s, 2.7 GB | 20 s, 2.5 GB |

A leaf edit got cheaper again: Direct3D's crate rebuilds, then
`otw-vm`, which is smaller now. A core edit is still bounded by the
core itself (about 1m 30s of the 1m 51s); splitting the core further
is #399's later work.

**Step 7: the layering check reads `cargo metadata`.** `tests/layering.rs`
used to scan every `.rs` file for `crate::win32::...` paths. Now it
asks cargo:
- It runs `$CARGO metadata --format-version 1 --no-deps --offline` and
  reads each workspace crate's dependencies (a small JSON reader, with
  its own test).
- `crates_use_only_the_crates_below_them` checks each crate's
  dependencies against a table:
  - `BELOW_THE_CORE`: platform, kernel, fs, shader.
  - `LEAF_USES`: gfx3d -> d3dcompiler, dwrite; gdiplus -> dwrite;
    shell -> comctl, com; crypto -> net; msi -> crypto.
  - Anything else across leaves, or a leaf below the core, fails.
- `every_dll_family_is_in_the_system`: `otw-vm` depends on every
  `otw-win32-*`, so a new family can't be left out of the image.

The source scan stays only for what cargo can't see: the layers inside
`otw-vm` (win32 re-exports < vm < session < shell), the kernel not
naming Win32 API names, and the core naming no leaf.

### The kernel's size with every leaf split

`-Zshare-generics=y` is on for every kernel build now. It lives in
`baremetal/.cargo/config.toml`: the flag in the rustflags of all three
targets, and `[env] RUSTC_BOOTSTRAP = "1"`. So `build-os-image.sh`,
CI's and the release's kernel jobs and `verify.sh` (all `cd baremetal;
cargo build`) get it without changes of their own. A stable `cargo
check --target x86_64-unknown-uefi` with `RUSTC_BOOTSTRAP` unset
builds too.

The kernels with all eleven leaves split, in bytes:

| | step 6, first leaves, shared (mini2) | **all leaves, shared** |
|---|---|---|
| x86_64-otw-uefi.json (the image's) | 15,067,648 | **15,092,736** (mini2, +0.2%) |
| aarch64-unknown-uefi (the image's) | 12,988,416 | **12,985,856** (Mac's image build) |
| x86_64-unknown-uefi | 16,182,272 | 16,206,336 (Mac, `--locked`) |
| aarch64-unknown-uefi | | 13,000,704 (Mac, `--locked`) |

So the whole split costs the image 1.3% on x86_64 over the unsplit
kernel (14,899,200). On ARM64 the image is 28% smaller than the
unsplit one (18,051,584).

Both images booted on a fresh test disk to the desktop, and ran
D3D11TRI.EXE (Direct3D 11, the gfx3d leaf) from the start menu:
- x86_64: mini2's VM slot.
- aarch64: the Mac's.

Each drew its window: the triangle, the four colour squares and the
green and magenta quads.

## The core's functions take `&mut dyn GuestMemory` (#411)

The copies `-Zshare-generics` removed came from ~900 functions generic
over the guest memory, `fn f<M: GuestMemory + ?Sized>(memory: &mut M)`:
in the core (~550), in `otw-kernel` (`eh`, the context readers, the
image mapper, `read_cstr`), and in the leaves. In OTW they are only ever
instantiated with `M = dyn GuestMemory` (the CPU back ends hand the
subsystem a `&mut dyn GuestMemory`, `SystemCalls::call`), so making them
take `&mut dyn GuestMemory` changes no code that runs; it only stops each
crate from compiling the core again. The rewrite was mechanical
(`<M: GuestMemory + ?Sized>` dropped, `&mut M` and `&M` became `&mut dyn
GuestMemory` and `&dyn GuestMemory`, `::<M>` went), plus:
- five calls that passed `memory` and a value read from it in one
  argument list, `f(memory, memory.current_thread())`, read the value
  first. A `&mut dyn` argument is coerced (its object lifetime is
  shortened), and a coercion is not a two-phase borrow, so the second
  argument may no longer borrow `memory`; with `&mut M` it was a plain
  reborrow, which is.
- the core's `AsDyn(&mut *memory)` wrappers (a second vtable in
  front of the first) are gone. `AsDyn` stays for tests that hold a
  concrete memory.

What each crate compiles of the core's code, counted in the rlibs of a
debug build with `-Zshare-generics=n` (functions under
`otw_win32_core::`, not counting std's generics instantiated with the
core's types):

| crate | before | after |
|---|---|---|
| `otw-win32-core` itself | 9,798 | 7,525 |
| each of gfx3d, gdiplus, comctl, shell, com, audio, msi, dwrite | 2,303-2,328 | 0-14 |
| net, crypto | 30, 8 | 10, 4 |

What is left is the core's functions that take a closure
(`with_dc`, `with_painter`, `slow::rendering`, `convert_message`), one
instance per closure, which no sharing could merge.

`otw-kernel.efi` (release, fat LTO, one codegen unit, h13, rustc
1.100.1; "shared" is `-Zshare-generics=y`), in bytes:

| | before, plain | before, shared | after, plain | after, shared |
|---|---|---|---|---|
| x86_64-otw-uefi.json (the image's) | 23,671,296 | 15,144,960 | **15,042,560** | 15,107,072 |
| x86_64-unknown-uefi | 23,647,232 | 16,251,904 | **15,117,824** | 16,197,120 |
| aarch64-unknown-uefi (the image's) | 27,169,792 | 13,078,016 | 18,244,608 | **13,059,584** |

So without sharing the split now costs nothing: the plain kernels are
about 1% larger than the unsplit plain ones (14,899,200, 14,950,400 and
18,051,584). With sharing, the x86_64 kernels are larger than without
(by 0.4% and 7%, as before the split), and the ARM64 one 28% smaller
(as before the split: 12,924,416 against 18,051,584): that is a
property of the ARM64 build, not of the crates. So
`baremetal/.cargo/config.toml` turns sharing off for the two x86_64
targets and keeps it for `aarch64-unknown-uefi`, with `RUSTC_BOOTSTRAP`
in `[env]` for that one (the image's x86_64 kernel needs it anyway, for
`-Zbuild-std`). Without the ARM64 flag everything would build on
stable, at 5.2 MB more of ARM64 kernel.

The time of a call through the core did not change measurably
(`dispatch_with_memory` in a loop, release build, before and after
binaries alternated ten times on h13): GetTickCount, lstrlenA,
MultiByteToWideChar, SetRect, GetSystemMetrics, CreateSolidBrush with
DeleteObject and a leaf's ImageList_GetBkColor all within the host's
noise (medians 3-13% faster after, minimums -15% to +22%, under a load
of 40 on 20 cores). Nothing else was to be expected: the code that runs
is the same `dyn` instance as before.

## The ARM64 kernel without shared generics (#422)

What the 5.2 MB were: the heap. Disassembled (`llvm-objdump -d`, named
with an `lld-link /lldmap`), the plain ARM64 kernel (18,437,120 bytes,
Mac, rustc 1.100.1) has 4.31 M instructions against 3.00 M shared, and
the extra ones are the heap's allocation path inlined wherever memory is
taken or given back: 74,989 reads of `TPIDR_EL1` (the CPU's index, for
`sched::note_lock` in the spin lock's guard) against 15,687, and 69,032
`ldaxrb` (the spin lock) against 17,130. The functions both kernels have
(9,533) are 4.7 MB larger in all, and nothing was copied more often
(h13's builds, compared by `/lldmap`); `Shell::execute`, for one,
is 24.9 KB against 9.5 KB, its body the lock-count-allocate-unlock
sequence again and again. With sharing, `String`'s drop and
`RawVecInner`'s deallocate and allocate were one copy each (14,796,
7,859 and 4,227 calls to them), so the heap went into those few; each
crate's own copies were inlined into their callers, and the heap with
them. Only ARM64: there the CPU's index is one `mrs`, so `Heap::alloc`
and `dealloc` stay under LLVM's inline threshold; on x86_64 it is
`rdpid`/`rdtscp` with an APIC-id search behind it, too large to inline.

The fix is `#[inline(never)]` on the two `GlobalAlloc` functions
(`baremetal/src/heap.rs`), and `baremetal/.cargo/config.toml` has no
`-Z` flag and no `RUSTC_BOOTSTRAP` any more (the image's x86_64 kernel,
built with `-Zbuild-std`, gets it on its own command line in
`build-os-image.sh` and `verify.sh`). `otw-kernel.efi`, Mac, rustc
1.100.1, in bytes:

| | plain | shared | **plain, heap not inlined** |
|---|---|---|---|
| aarch64-unknown-uefi | 18,437,120 | 13,206,528 | **12,014,080** |
| x86_64-unknown-uefi | 14,462,464 | | **14,462,464** |
| x86_64-otw-uefi.json | 14,382,592 | | **14,382,592** |

The ARM64 kernel is 9% smaller than it was with sharing; the x86_64
ones are the same to the byte (their heap was never inlined).

## Controls, menus, UxTheme and common dialogs (#2821)

Two more families were split out of `otw-win32-core` once it had grown
past 290k lines:

- `otw-win32-controls` (`controls`, `menu`, `uxtheme`): USER32's
  built-in controls (`Button`, `Static`, `Edit`, `ListBox`, `ComboBox`,
  `ScrollBar`, `ComboBoxEx32`, `msctls_progress32`, `msctls_statusbar32`,
  `RichEdit20W`, `DefDlgProc`, message boxes, MDI's More Windows dialog),
  menus and accelerators (`menu`), and `UxTheme.dll` visual styles
  (`uxtheme`). Small core helpers that USER32's window manager and the
  CRTs share (`printf`, `notify_format`, `edit_fonts`, `theme_state`)
  stayed in `otw-win32-core`, and `menu` registers its bar/loop hooks
  through `dlls::menu_hooks`.
- `otw-win32-dialogs` (`comdlg32`, `filedlg*`, `fontdlg*`, `finddlg`,
  `pagesetup`, `printdlg*`, `apps`): COMDLG32's Open, Save, Font, Print,
  Page Setup and Find/Replace dialogs, and OTW's built-in Notepad and
  Calculator (`apps`), sitting above `otw-win32-controls` and below
  `otw-win32-shell`.


## Console and CMD runner (#2821)

Extracted `otw-win32-console` from the core. It holds the built-in CMD runner, `condrv` serving, input loops, screen buffers, and console-dependent unit tests. It is a leaf crate registered into the core's `dlls::registry`.

## C and C++ runtimes (#2821)

Extracted `otw-win32-crt` (`ucrt`, `msvcrt`, `msvcrt64`, `msvcrt20`, `ntdll_crt`, `cxx`, `crt_heap64`, `crt_math64`, `crt_getc`) from `otw-win32-core`. Small stateless helpers (`crt_base`: DLL classification, command-line splitting, `cstr`/`wstr`, C-locale byte classification, ARM64 `setjmp` restore; and `crt_pool`: the per-thread small-block heap pool) remain in `otw-win32-core`, while `otw-win32-crt` registers `CrtHooks` and `ucrt::DLL` into `dlls::registry`.
