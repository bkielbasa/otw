---
program: theme1080b.c
issues: [1080]
prints: "SetWindowTheme on a shown top-level window of a program without comctl32 6 (#1080): IsAppThemed before (0) ..."
kept_as: []
---

# theme1080b: `theme1080b.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `theme1080b.c` (`cl /nologo /W3 theme1080b.c uxtheme.lib user32.lib gdi32.lib`, and with `/DV6`) | SetWindowTheme on a shown top-level window of a program without comctl32 6 (#1080): IsAppThemed before (0) and after (1) its first window; for a sub-application, the same again, `CFD`, NULL and empty names the messages it gets: WM_THEMECHANGED (-1, 0x80000001), WM_WINDOWPOSCHANGING, WM_NCCALCSIZE, WM_NCPAINT, WM_ERASEBKGND, WM_WINDOWPOSCHANGED and no WM_SIZE, nothing posted after (no WM_PAINT); empty names WM_THEMECHANGED alone. The same with comctl32 6. Run 50548238963 (2026-12-19, Server 2022 and 2025, branch `ci-1080spin`) | inline, in `user::tests::a_frame_change_that_leaves_the_client_area_sends_no_size_and_no_paint` |
