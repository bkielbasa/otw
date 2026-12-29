---
program: nccreate2797.c
issues: [2797]
prints: "What a child window in the middle of being made is to its parent: at its HCBT_CREATEWND, WM_NCCREATE, WM_CREATE and after CreateWindowEx whether GetTopWindow, GetWindow(GW_CHILD), EnumChildWindows, FindWindowEx and GetDlgItem of the parent find it and what GetParent and IsChild say; then the messages parent and child get while the child takes WS_EX_CLIENTEDGE off the parent in its WM_NCCREATE or WM_CREATE (as MFC's splitter does)"
kept_as: []
---

# nccreate2797: `nccreate2797.c`

`cl /nologo /W3 /MT nccreate2797.c user32.lib gdi32.lib`, x86 and x64;
workflow `nccreate2797.yml` on branch `ci-2797`, Server 2025 and Server
2022. Run 52552869268 (2026-12-29): the four outputs are the same byte for
byte.

What it settled, for a child made in its parent's WM_CREATE and one made
later, the parent a plain child window or an MDI child:

- In its WH_CBT HCBT_CREATEWND and its WM_NCCREATE (also after
  DefWindowProc's part of it) none of the parent's walks finds the child:
  GetTopWindow, GetWindow(GW_CHILD), EnumChildWindows, FindWindowEx and
  GetDlgItem. IsWindow is 1.
- GetParent names the parent and IsChild is 1 in WM_NCCREATE already. In
  HCBT_CREATEWND GetParent answers another window (not the parent, not the
  top-level window of the probe; not looked into) and IsChild 0.
- From its WM_CREATE on everything finds it.
- SetWindowPos(SWP_FRAMECHANGED) of the parent in the child's WM_NCCREATE
  gives the parent its WM_SIZE at once (its client area grew), as at any
  other time; the parent finds no child to lay out there.

The answers are inline in `user::nccreate2797_tests`. OTW still answers the
parent and 1 to GetParent and IsChild in the hook.
