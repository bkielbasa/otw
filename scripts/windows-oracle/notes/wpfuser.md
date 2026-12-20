---
program: wpfuser.cpp
issues: [460, 457, 461]
prints: "what WPF asks of user32 and UIAutomationCore: SetMessageExtraInfo/GetMessageExtraInfo per thread and after ..."
kept_as: []
---

# wpfuser: `wpfuser.cpp`

| Program | Prints | Kept as |
| --- | --- | --- |
| `wpfuser.cpp` | what WPF asks of user32 and UIAutomationCore: SetMessageExtraInfo/GetMessageExtraInfo per thread and after taking posted and SendInput messages (#460), UiaGetReservedMixedAttributeValue/NotSupportedValue's objects and their QueryInterface, AddRef, Release (#457), and the title of a window whose class procedure is DefWindowProcW's address, subclassed by a Unicode procedure that passes WM_SETTEXT on with CallWindowProcW (#461) | inline, in the tests of `nt6/display.rs`, `user.rs`, `xp_user.rs` and `unicode.rs` (crates/otw-win32-core/src/win32) |

Run 49669199699 (2026-12-15, Windows 10.0.26100, `cl /EHsc wpfuser.cpp
user32.lib uiautomationcore.lib ole32.lib uuid.lib`, run as `wpfuser.exe`,
from `ci.yml` on branch `ci-461`): #457, #460, #461.
