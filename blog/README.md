# OTW blog

Write-ups of findings made while building OTW, an operating system in Rust
that boots on bare metal and runs unmodified Windows programs by
reimplementing the Win32 API. Each post covers one finding: the symptom, how
it was tracked down, the root cause, the fix, and what it teaches. They are
written for readers who know Windows or OS internals but not OTW, and every
detail comes from the project's issues, commits and code.

One Markdown file per finding, named `YYYY-MM-DD-short-slug.md` after the
date of the fixing commit, with `title`, `date`, `issue` and `tags` in the
front matter.

The blog site is built from this folder with Jekyll (GitHub Pages): the
post list, tag pages and Atom feed come from each post's front matter, using
the templates in `_layouts/` and `_includes/`.

## Posts

- [A 1080p video froze the whole desktop: a 2.9-second draw under the process lock, and shaders without SSE](2026-12-07-a-video-frame-that-froze-the-desktop.md) (#161, #159, #164, #168)
- [The same C runtime for 32-bit callers: doubles on the x87 stack, and an errno that was never OTW's to set](2026-12-07-the-same-c-runtime-for-32-bit-callers.md) (#153, #160)
- [GDI+ for WinForms: one renderer, three calling conventions, and the float hiding in FillPieI](2026-12-07-gdiplus-one-engine-three-abis.md) (#56)
- [Every store on the slow path: why 7-Zip unpacked at 1.4 MB/s under Unicorn](2026-12-07-every-store-on-the-slow-path.md) (#147)
- [A heap that could not grow: 346 MiB for one patched DLL in Firefox's updater](2026-12-07-a-heap-that-could-not-grow.md) (#157)
- [An error message that crashed VLC: msvcrt's data exports, and a WASAPI argument split twice](2026-12-07-an-error-message-that-crashed-vlc.md) (#158)
- [Two DLLs at one base, and the two answers that made Firefox's installer pick 32-bit](2026-12-07-two-dlls-at-one-base.md) (#146, #153)
- [A signature read backwards: CryptoAPI's byte order and Firefox's update check](2026-12-07-a-signature-read-backwards.md) (#148, #157)
- [GLSL on a Direct3D shader interpreter: OpenGL 2.1 and 3.3 core without a second shader engine](2026-12-07-glsl-on-a-direct3d-shader-interpreter.md) (#65)
- [A silent audio element in Firefox: AudioIPC was fine, the device ID was an empty string](2026-12-07-firefox-audio-an-empty-device-id.md) (#145, #61)
- [Mipmaps without a quad: helper pixels by re-execution, a geometry stage and BC1 to BC7 in a software Direct3D 11](2026-12-06-d3d11-helper-pixels-geometry-shaders-and-bc.md) (#66)
- [Services that start with the machine, and stop after the session](2026-12-06-services-at-boot.md) (#143, #144)
- [A box waiting for input nobody had: the stub installer that never took up its script](2026-12-05-a-box-waiting-for-input-nobody-had.md) (#142)
- [WinVerifyTrust for real: checking Authenticode signatures, and which roots a code-signing OS trusts](2026-12-05-checking-authenticode-signatures.md) (#141)
- [DirectSound's two cursors on a mixer that has no hardware buffer, and a line in fed from a file](2026-12-05-directsound-cursors-and-a-line-in.md) (#63, #62, #61)
- [A service control manager for Firefox's maintenance service, and three small calls that only looked like they worked](2026-12-05-a-service-control-manager.md) (#72, #74)
- [regsvr32 for a 64-bit DLL from a 32-bit installer, and what NdrDllRegisterProxy writes](2026-12-05-regsvr32-as-wide-as-its-dll.md) (#74)
- [Forty bytes of ARM64: giving ARM64 processes a BaseThreadInitThunk their threads start in](2026-12-05-arm64-base-thread-init-thunk.md) (#140)
- [DEP switched on mid-run: giving a running emulated CPU a TLB hook it was not born with](2026-12-05-dep-switched-on-mid-run.md) (#132)
- [A Task Scheduler without a service: ITaskService, task XML on drive C: and runs from the session](2026-12-05-a-task-scheduler-without-a-service.md) (#73)
- [A WinINet for OTW: HTTPS inside a kernel that has no SSE, and a stub installer that finally downloads](2026-12-05-wininet-tls-in-a-kernel-without-sse.md) (#75)
- [中文 in Segoe UI: font linking, and why GetGlyphIndices must still say no](2026-12-05-characters-a-face-lacks.md) (#107, #47)
- [Idle, not hung: VLC waited for input that no thread was allowed to play](2026-12-05-idle-not-hung.md) (#139)
- [A program that must live above 4 GiB: mapping vlc-cache-gen.exe twice](2026-12-05-a-program-that-must-live-above-4-gib.md) (#129)
- [The run that ended too soon: a launcher exits, and the program it started still has the script](2026-12-05-the-run-that-ended-too-soon.md) (#87)
- [A hook that was installed and never called: starting every thread in BaseThreadInitThunk](2026-12-05-threads-start-in-base-thread-init-thunk.md) (#115, #133)
- [Windows 8 for programs that never said 10: GetVersionEx, VerifyVersionInfo and the manifest's supportedOS](2026-12-05-windows-8-for-programs-that-never-said-10.md) (#131)
- [start C:\WINDOWS: asking for a folder window from a shell that is not a process](2026-12-05-a-shell-that-is-not-a-process.md) (#122, #118, #138)
- [One font, forty threads waiting: DirectWrite and CreateProcess without the process lock](2026-12-05-font-tables-and-new-processes-without-the-lock.md) (#110, #106)
- [A thread handle that was always signalled: how VLC's Qt interface lost its thread data 13 ms after making it](2026-12-04-a-thread-handle-that-was-always-signalled.md) (#137, #126)
- [Who gets the keyboard? A Qt window that was activated while disabled, and a 0 x 0 window that took the foreground](2026-12-04-who-gets-the-keyboard.md) (#134, #135, #136)
- [Alt+F4 and the sign of GetKeyState: why Qt saw no modifiers, and a Find box that Alt+F4 destroyed](2026-12-04-alt-f4-and-the-sign-of-getkeystate.md) (#34, #36, #55)
- [A button that did nothing: Qt 5 wakes its event loop from a WH_GETMESSAGE hook](2026-12-04-qt-wakes-itself-from-a-hook.md) (#126)
- [A function KERNEL32 does not have: VLC, WaitOnAddress, and a condition variable that was never looked up](2026-12-04-a-function-kernel32-does-not-have.md) (#126)
- [Made again from the start: SignalObjectAndWait, UnregisterWaitEx's event and a condition variable that slept through its wake-up](2026-12-04-calls-made-again.md) (#127, #128, #130)
- [Eight shortcuts or nine: an installer that asked RtlGetVersion, got zeros, and decided it was on Windows 8](2026-12-04-a-version-check-that-meant-windows-8.md) (#43)
- [A full drive C: that couldn't take a smaller file: copy-on-write replacement, an update that checks first, and growing FAT32 in place](2026-12-04-a-full-drive-c.md) (#125)
- [Double-free? An int3 in mozjemalloc, and a blocking UnregisterWaitEx that stopped blocking the second time it was called](2026-12-04-unregister-wait-made-again.md) (#124)
- [A publish that was never made: a helper process's firewall change, and a counter shared by every drive](2026-12-04-a-publish-that-was-never-made.md) (#123)
- [Whose changes are these? A per-thread "don't save" flag that outlived the per-thread registry](2026-12-04-read-only-belongs-to-the-data.md) (#121)
- ["Firefox is already running, but is not responding": a FindWindow that saw one process, and a COPYDATASTRUCT read at the wrong width](2026-12-04-firefox-remote-findwindow.md) (#120)
- [start https://example.com/: what cmd's start hands to CreateProcess and what to the shell](2026-12-04-what-start-hands-to-the-shell.md) (#119, #113)
- [Seven registry tests that failed only at 16 threads: a cache that threw away its handles with its tree](2026-12-04-registry-handles-outlive-the-tree.md) (#117)
- [IsValidLocaleName and FlsGetValue2: which locale names Windows knows, and a getter that leaves the last error alone](2026-12-04-is-valid-locale-name.md) (#114)
- [Running native ARM64 Windows programs and the App Center in EL0: separate float registers, .pdata opcodes, a 1 KiB Unicorn TLB, and GICv3 on Apple Silicon](2026-12-03-arm64-windows-programs-and-app-center.md) (#14)
- [The hand-off was cheap: a process lock that was simply busy, and the APIC id read that kept it so](2026-12-03-the-hand-off-was-cheap.md) (#102, #82, #93)
- [98 GetProcAddress misses: the functions a program only asks about, and why "just return NULL" was not enough](2026-12-03-functions-firefox-looks-up.md) (#108)
- [fs:[0x24] and the window's thread: the places a program finds a thread id](2026-12-03-where-a-thread-finds-its-id.md) (#112, #111, #104)
- [The profiler in the input path: a report that stalled the keys it was timing](2026-12-03-the-profiler-in-the-input-path.md) (#105, #79)
- [Whose last error is it? Per-thread state in a process-wide struct, across a wait](2026-12-03-last-error-across-a-wait.md) (#103, #89, #90)
- [94 ms to the desktop on ARM64: a TRB read backwards, an emptied TTBR0, and MADV_DONTNEED on 16 KiB pages](2026-12-03-arm64-kernel-tso-and-caches.md) (#14)
- ["Make Firefox your default browser?" at every start: UserChoice hashes and the question Firefox asks Windows](2026-12-03-firefox-default-browser-userchoice.md) (#109, #99)
- [Reading a file without holding the door: slow work outside a process's lock](2026-12-01-slow-work-without-the-lock.md) (#89, #90, #91, #102, #79)
- [Fonts that measure like Windows': choosing free stand-ins by their numbers](2026-12-01-fonts-that-measure-like-windows.md) (#101)
- [Thread 3 of which process? System-wide thread ids, and stubs that say what they hid](2026-12-01-thread-ids-and-silent-stubs.md) (#86, #88)
- [CreateTransaction returned NULL: giving Firefox's registry writes a real commit](2026-12-01-registry-transactions.md) (#85, #84)
- ["parking_lot requires either NT Keyed Events or WaitOnAddress": a Rust crash that waited for a contended lock](2026-12-01-parking-lot-api-set.md) (#92)
- [1,800 certificates in a folder: path lookups that listed every directory, and a cache every write threw away](2026-12-01-firefox-certificate-import-fat32.md) (#93, #82)
- [Which windows get a taskbar button: an installer that re-ran itself elevated](2026-12-01-which-windows-get-a-taskbar-button.md) (#100, #97)
- [A build of master that wanted to "update" to an older release](2026-12-01-dev-build-offered-old-release.md) (#98)
- [An installer that runs on timer callbacks: Firefox's stub, a WebBrowser control and APCs](2026-12-01-stub-installer-timers.md) (#95)
- ["Error 2": a Firefox installer failure that no way of starting it would reproduce](2026-12-01-error-2-that-would-not-reproduce.md) (#94, #95)
- [A minute to close Firefox: a kernel heap that walked its free list on every free](2026-12-01-firefox-linger-kernel-heap.md) (#82, #93)
- [Ctrl+L, then a URL in the page: a lock that a hundred threads took turns not giving up](2026-12-01-ctrl-l-and-the-process-lock.md) (#79)
- [Black wizard pictures and "Browse?": the three small gaps behind Firefox's setup wizard](2026-12-01-firefox-wizard-black-bitmaps.md) (#81)
- [Empty about:support in one runner, full in the other: a debugging switch left on, and a page Firefox refuses to show](2026-12-01-two-runners-one-stub.md) (#69)
- [A thread spinning inside a window procedure, on a scheduler that cannot take it off the CPU](2026-12-01-spinning-inside-a-window-procedure.md) (#59)
- [Delete on reboot: how NSIS uninstallers clean up after themselves](2026-12-01-delete-on-reboot.md) (#80)
- [What Firefox's real installer needed: UPX, _EH_prolog, an unquoted space and a newline default](2026-11-30-firefox-installer.md) (#9)
- [Eight copies of xul.dll: how a 3 GiB machine panicked, and copy-on-write pages fixed it](2026-11-30-copy-on-write-xul.md) (#77)
- [A Windows 95 address in a 64-bit Firefox: why KERNEL32 needs real export tables](2026-11-30-kernel32-at-0xbff70000.md) (#78)
- [No key was dropped: GetKeyState, MsgWaitForMultipleObjects, and two Firefox input bugs that weren't where they looked](2026-11-30-getkeystate-and-msgwait.md) (#70, #71)
- [Running Firefox's Windows sandbox for real: tokens, a broker that patches NTDLL, and the road from level 7 to 9](2026-11-30-firefox-sandbox-level-9.md) (#10, #67)
- [A software Direct3D 11: a DXBC interpreter, a depth buffer that cleared to zero, and 55,719 WaitForVBlank calls](2026-11-30-software-d3d11-and-waitforvblank.md) (#7)
- [An HD Audio codec that answered only once: RINTCNT, RIRBSTS and QEMU's controller](2026-11-30-hda-qemu-rintcnt.md) (#6)
- [Writing a Bluetooth host with no Bluetooth adapter: sans-I/O, packet traces and SMP's byte-order trap](2026-11-30-bluetooth-without-an-adapter.md) (#13)
- [Running CoreCLR: IL-only DLLs, and a 2 TiB section mapped twice](2026-11-30-dotnet-il-only-and-sec-reserve.md)
- [When CreateProcess stopped blocking: the bugs a synchronous child had been hiding](2026-11-29-createprocess-alongside.md) (#3)
- [4.4 seconds per keystroke: a log window that logged itself, and a lock the desktop always lost](2026-11-29-a-log-that-logs-itself.md) (#1)
- [XCHG is always atomic, except in Unicorn: lost wake-ups in a multi-CPU emulator](2026-11-26-unicorn-xchg-not-atomic.md)
