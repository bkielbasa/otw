---
program: toast584.cpp vtbl584.py
issues: [584]
prints: "WinRT toasts of an unpackaged program (#584): the IIDs of Windows.UI.Notifications' and ..."
kept_as:
  - crates/otw-win32-com/src/win32/toast/tests.rs
---

# toast584: `toast584.cpp`, `vtbl584.py`

| Program | Prints | Kept as |
| --- | --- | --- |
| `toast584.cpp` (`cl /EHsc toast584.cpp runtimeobject.lib shell32.lib`; run plain and as `toast584.exe aumid`) with `vtbl584.py` (the vtable order of the WinRT interfaces, from the SDK's C declarations) | WinRT toasts of an unpackaged program (#584): the IIDs of Windows.UI.Notifications' and Windows.Data.Xml.Dom's interfaces and delegates; what each factory and object answers and its runtime class name; `LoadXml` of good and bad XML and `GetXml`; `GetTemplateContent` of the eight legacy templates; `CreateToastNotifier()` with and without an explicit AppUserModelID, `...WithId` of an empty or null id; a notifier's `Setting`; `Show`, `Hide` (again, never shown) and the events they raise, on which thread; a tag too long; a toast of the same tag shown after another; an expired one; the history's methods with and without an id. Runs 50509517109, 50509656945, 50509897042 and 50510075904 (2026-12-19, Server 2025 and 2022, the same but for the 2022 SDK's lack of IToastActivatedEventArgs2; a workflow of its own on branch `ci-584`) | inline, in `crates/otw-win32-com/src/win32/toast/tests.rs` and `toast.rs`'s notes |
