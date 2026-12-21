/* Which TTTOOLINFO sizes a tooltip takes in each message, and what it
 * answers and writes back (#1292).
 *
 * tip1280.c found version 5's TTM_ADDTOOLW refusing a 72-byte (V3)
 * TTTOOLINFOW of a 64-bit program, taking the V2 size. This asks every
 * message that takes a TTTOOLINFO with sizes around V1, V2 and V3 (and
 * 0, 12, 0x1000), A and W, each on a fresh tooltip with two tools: the
 * pane (TTF_IDISHWND | TTF_SUBCLASS, text "pane") and tool 5 (a rect of
 * the parent, TTF_TRACK | TTF_ABSOLUTE, text "bee", lParam 0x77), both
 * added with the V2 size (tool 5 with the size asked when that is
 * taken). For each message: its answer, which fields of the TTTOOLINFO
 * changed (filled with 0xAB but for cbSize, hwnd, uId and lpszText, a
 * buffer filled with 0xAB), bytes changed past the whole TTTOOLINFO,
 * the text put in the buffer, and what tool 5 is afterwards (asked with
 * a V2 TTTOOLINFOW).
 *
 * Part 3 (printed before part 2): W sizes below V1: every tool
 * TTM_ADDTOOLW adds with each, and the other messages on tool 5 added
 * with V2; TTM_GETTEXT of a tool there is not.
 *
 * Part 2: the sizes the controls' own TTTOOLINFOs have, as their
 * tooltips get them (a WH_CALLWNDPROC hook): a toolbar, a status bar, a
 * tab control, a list view, a tree view and a trackbar.
 *
 *   cl /nologo /W3 tip1292.c user32.lib comctl32.lib
 *   cl /nologo /W3 /DTB_V6 /Fetip1292v6.exe tip1292.c user32.lib comctl32.lib
 *
 * (x64 and x86.) Without TB_V6 no manifest: comctl32 version 5. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>

#ifdef TB_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

#define V1 ((UINT)TTTOOLINFOW_V1_SIZE)
#define V2 ((UINT)TTTOOLINFOW_V2_SIZE)
#define V3 ((UINT)sizeof(TTTOOLINFOW))
#define PAST 0x1000

static HWND top, pane, tt;
static __declspec(align(16)) BYTE store[sizeof(TTHITTESTINFOW) + PAST + 64];
static BYTE before[sizeof store];
static WCHAR textw[128];
static char texta[256];

static const struct {
    const char *name;
    size_t at, size;
} fields[] = {
    {"cbSize", offsetof(TTTOOLINFOW, cbSize), sizeof(UINT)},
    {"uFlags", offsetof(TTTOOLINFOW, uFlags), sizeof(UINT)},
    {"hwnd", offsetof(TTTOOLINFOW, hwnd), sizeof(HWND)},
    {"uId", offsetof(TTTOOLINFOW, uId), sizeof(UINT_PTR)},
    {"rect", offsetof(TTTOOLINFOW, rect), sizeof(RECT)},
    {"hinst", offsetof(TTTOOLINFOW, hinst), sizeof(HINSTANCE)},
    {"lpszText", offsetof(TTTOOLINFOW, lpszText), sizeof(LPWSTR)},
    {"lParam", offsetof(TTTOOLINFOW, lParam), sizeof(LPARAM)},
    {"lpReserved", offsetof(TTTOOLINFOW, lpReserved), sizeof(void *)},
};

static void spin(int ms) {
    DWORD end = GetTickCount() + ms;
    MSG msg;
    for (;;) {
        while (PeekMessageW(&msg, 0, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if ((int)(end - GetTickCount()) <= 0)
            break;
        Sleep(5);
    }
}

/* A TTTOOLINFO at `at` in store naming (hwnd, id) with size, the rest
 * 0xAB, lpszText the text buffer (filled with 0xAB). */
static TTTOOLINFOW *prep(size_t at, UINT size, HWND hwnd, UINT_PTR id, int wide) {
    TTTOOLINFOW *ti = (TTTOOLINFOW *)(store + at);
    memset(store, 0xAB, sizeof store);
    memset(textw, 0xAB, sizeof textw);
    memset(texta, 0xAB, sizeof texta);
    ti->cbSize = size;
    ti->hwnd = hwnd;
    ti->uId = id;
    ti->lpszText = wide ? textw : (LPWSTR)texta;
    return ti;
}

static void snap(void) {
    memcpy(before, store, sizeof store);
}

static void print_text(const void *p, int wide) {
    char out[64];
    int n = 0;
    if (wide) {
        const WCHAR *w = p;
        while (n < 40 && w[n] && w[n] != 0xABAB) {
            out[n] = w[n] < 128 ? (char)w[n] : '?';
            n++;
        }
    } else {
        const unsigned char *a = p;
        while (n < 40 && a[n] && a[n] != 0xAB) {
            out[n] = a[n] < 128 ? (char)a[n] : '?';
            n++;
        }
    }
    out[n] = 0;
    printf("'%s'", out);
}

/* What changed in the TTTOOLINFO at `at` since snap(). */
static void changes(size_t at, int wide) {
    TTTOOLINFOW *ti = (TTTOOLINFOW *)(store + at);
    int any = 0;
    printf(" wrote");
    for (size_t i = 0; i < sizeof fields / sizeof fields[0]; i++) {
        if (memcmp(store + at + fields[i].at, before + at + fields[i].at, fields[i].size)) {
            any = 1;
            printf(" %s", fields[i].name);
            if (i == 0) printf("=%u", ti->cbSize);
            if (i == 1) printf("=%#x", ti->uFlags);
            if (i == 4) printf("=(%d,%d,%d,%d)", (int)ti->rect.left, (int)ti->rect.top, (int)ti->rect.right, (int)ti->rect.bottom);
            if (i == 6) {
                if (ti->lpszText == LPSTR_TEXTCALLBACKW) printf("=callback");
                else if ((ULONG_PTR)ti->lpszText < 0x10000) printf("=%u", (unsigned)(ULONG_PTR)ti->lpszText);
                else printf("=other");
            }
            if (i == 7) printf("=%#x", (unsigned)ti->lParam);
        }
    }
    size_t last = 0, count = 0;
    for (size_t i = at + V3; i < sizeof store; i++)
        if (store[i] != before[i]) {
            count++;
            last = i - at - V3 + 1;
        }
    if (count) {
        any = 1;
        printf(" past(%u bytes, to +%u)", (unsigned)count, (unsigned)last);
    }
    if (!any) printf(" nothing");
    if (wide ? textw[0] != 0xABAB : (BYTE)texta[0] != 0xAB) {
        printf(" text ");
        print_text(wide ? (void *)textw : (void *)texta, wide);
    }
}

/* Tool 5 as a V2 TTTOOLINFOW finds it. */
static void peek(void) {
    TTTOOLINFOW ti;
    WCHAR buf[128];
    memset(&ti, 0, sizeof ti);
    memset(buf, 0, sizeof buf);
    ti.cbSize = V2;
    ti.hwnd = top;
    ti.uId = 5;
    ti.lpszText = buf;
    if (!SendMessageW(tt, TTM_GETTOOLINFOW, 0, (LPARAM)&ti)) {
        printf("; tool 5 gone; count %d\n", (int)SendMessageW(tt, TTM_GETTOOLCOUNT, 0, 0));
        return;
    }
    printf("; tool 5 flags %#x rect (%d,%d,%d,%d) text ", ti.uFlags, (int)ti.rect.left, (int)ti.rect.top, (int)ti.rect.right, (int)ti.rect.bottom);
    if (ti.lpszText == LPSTR_TEXTCALLBACKW) printf("callback");
    else if (ti.lpszText == buf) print_text(buf, 1);
    else printf("%u", (unsigned)(ULONG_PTR)ti.lpszText);
    printf(" lParam %#x; count %d\n", (unsigned)ti.lParam, (int)SendMessageW(tt, TTM_GETTOOLCOUNT, 0, 0));
}

static const char tool5a[] = "bee";
static const WCHAR tool5w[] = L"bee";

/* Tool 5 for TTM_ADDTOOL/TTM_SETTOOLINFO: every field given. */
static TTTOOLINFOW *tool5(UINT size, int wide, const char *texta5, const WCHAR *textw5, LPARAM lp, int l, int t) {
    TTTOOLINFOW *ti = prep(0, size, top, 5, wide);
    ti->uFlags = TTF_TRACK | TTF_ABSOLUTE;
    SetRect(&ti->rect, l, t, l + 20, t + 20);
    ti->hinst = 0;
    ti->lpszText = wide ? (LPWSTR)textw5 : (LPWSTR)texta5;
    ti->lParam = lp;
    ti->lpReserved = 0;
    return ti;
}

static void one(UINT size, int wide) {
    const char *c = wide ? "W" : "A";
    LRESULT r;
    TTTOOLINFOW base;
    tt = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, 0, WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, top, 0, 0, 0);
    memset(&base, 0, sizeof base);
    base.cbSize = V2;
    base.uFlags = TTF_IDISHWND | TTF_SUBCLASS;
    base.hwnd = top;
    base.uId = (UINT_PTR)pane;
    base.lpszText = L"pane";
    SendMessageW(tt, TTM_ADDTOOLW, 0, (LPARAM)&base);

    printf("%s size %u\n", c, size);
    tool5(size, wide, tool5a, tool5w, 0x77, 10, 10);
    snap();
    r = SendMessageW(tt, wide ? TTM_ADDTOOLW : TTM_ADDTOOLA, 0, (LPARAM)store);
    printf("  ADDTOOL -> %d", (int)r);
    changes(0, wide);
    peek();
    if (!r) {
        tool5(V2, 1, tool5a, tool5w, 0x77, 10, 10);
        SendMessageW(tt, TTM_ADDTOOLW, 0, (LPARAM)store);
    }

    prep(0, size, top, 5, wide);
    snap();
    r = SendMessageW(tt, wide ? TTM_GETTOOLINFOW : TTM_GETTOOLINFOA, 0, (LPARAM)store);
    printf("  GETTOOLINFO -> %d", (int)r);
    changes(0, wide);
    printf("\n");

    prep(0, size, 0, 0, wide);
    snap();
    r = SendMessageW(tt, wide ? TTM_ENUMTOOLSW : TTM_ENUMTOOLSA, 1, (LPARAM)store);
    printf("  ENUMTOOLS 1 -> %d", (int)r);
    changes(0, wide);
    printf("\n");

    {
        POINT s = {150, 50};
        ClientToScreen(pane, &s);
        SetCursorPos(s.x, s.y);
        spin(60);
    }
    r = SendMessageW(tt, wide ? TTM_GETCURRENTTOOLW : TTM_GETCURRENTTOOLA, 0, 0);
    prep(0, size, 0, 0, wide);
    snap();
    printf("  GETCURRENTTOOL (without %d) -> %d", (int)r, (int)SendMessageW(tt, wide ? TTM_GETCURRENTTOOLW : TTM_GETCURRENTTOOLA, 0, (LPARAM)store));
    changes(0, wide);
    printf("\n");

    {
        size_t at = offsetof(TTHITTESTINFOW, ti);
        TTHITTESTINFOW *h = (TTHITTESTINFOW *)store;
        prep(at, size, 0, 0, wide);
        h->hwnd = pane;
        h->pt.x = 150;
        h->pt.y = 50;
        snap();
        r = SendMessageW(tt, wide ? TTM_HITTESTW : TTM_HITTESTA, 0, (LPARAM)store);
        printf("  HITTEST -> %d", (int)r);
        changes(at, wide);
        printf("\n");
    }
    SetCursorPos(5, 5);
    spin(60);

    prep(0, size, top, 5, wide);
    snap();
    r = SendMessageW(tt, wide ? TTM_GETTEXTW : TTM_GETTEXTA, 100, (LPARAM)store);
    printf("  GETTEXT -> %d", (int)r);
    changes(0, wide);
    printf("\n");

    {
        TTTOOLINFOW *ti = prep(0, size, top, 5, wide);
        SetRect(&ti->rect, 11, 12, 13, 14);
        snap();
        r = SendMessageW(tt, wide ? TTM_NEWTOOLRECTW : TTM_NEWTOOLRECTA, 0, (LPARAM)store);
        printf("  NEWTOOLRECT -> %d", (int)r);
        changes(0, wide);
        peek();
    }

    {
        TTTOOLINFOW *ti = prep(0, size, top, 5, wide);
        ti->hinst = 0;
        ti->lpszText = wide ? (LPWSTR)L"upd" : (LPWSTR)"upd";
        snap();
        r = SendMessageW(tt, wide ? TTM_UPDATETIPTEXTW : TTM_UPDATETIPTEXTA, 0, (LPARAM)store);
        printf("  UPDATETIPTEXT -> %d", (int)r);
        changes(0, wide);
        peek();
    }

    tool5(size, wide, "set", L"set", 0x99, 21, 22);
    snap();
    r = SendMessageW(tt, wide ? TTM_SETTOOLINFOW : TTM_SETTOOLINFOA, 0, (LPARAM)store);
    printf("  SETTOOLINFO -> %d", (int)r);
    changes(0, wide);
    peek();

    SendMessageW(tt, TTM_TRACKPOSITION, 0, MAKELPARAM(300, 300));
    prep(0, size, top, 5, wide);
    snap();
    r = SendMessageW(tt, TTM_TRACKACTIVATE, TRUE, (LPARAM)store);
    spin(30);
    printf("  TRACKACTIVATE on -> %d, tip %s;", (int)r, IsWindowVisible(tt) ? "shown" : "hidden");
    changes(0, wide);
    printf("\n");
    {
        TTTOOLINFOW ti;
        memset(&ti, 0, sizeof ti);
        ti.cbSize = V2;
        ti.hwnd = top;
        ti.uId = 5;
        SendMessageW(tt, TTM_TRACKACTIVATE, TRUE, (LPARAM)&ti);
        spin(30);
        printf("  (on with V2: tip %s)", IsWindowVisible(tt) ? "shown" : "hidden");
    }
    prep(0, size, top, 5, wide);
    r = SendMessageW(tt, TTM_TRACKACTIVATE, FALSE, (LPARAM)store);
    spin(30);
    printf(" TRACKACTIVATE off -> %d, tip %s", (int)r, IsWindowVisible(tt) ? "shown" : "hidden");
    SendMessageW(tt, TTM_TRACKACTIVATE, FALSE, 0);
    spin(30);
    printf("; off with NULL: tip %s\n", IsWindowVisible(tt) ? "shown" : "hidden");

    prep(0, size, top, 5, wide);
    snap();
    r = SendMessageW(tt, wide ? TTM_DELTOOLW : TTM_DELTOOLA, 0, (LPARAM)store);
    printf("  DELTOOL -> %d", (int)r);
    changes(0, wide);
    peek();
    fflush(stdout);
    DestroyWindow(tt);
    tt = 0;
}

static const char *who(HWND h) {
    if (!h) return "0";
    if (h == top) return "parent";
    if (h == pane) return "pane";
    return "other";
}

/* Every tool as a V2 TTTOOLINFOW gives it. */
static void tools(void) {
    int n = (int)SendMessageW(tt, TTM_GETTOOLCOUNT, 0, 0);
    printf("   %d tools:", n);
    for (int i = 0; i < n; i++) {
        TTTOOLINFOW ti;
        WCHAR buf[128];
        memset(&ti, 0, sizeof ti);
        memset(buf, 0, sizeof buf);
        ti.cbSize = V2;
        ti.lpszText = buf;
        SendMessageW(tt, TTM_ENUMTOOLSW, i, (LPARAM)&ti);
        printf(" {flags %#x hwnd %s id ", ti.uFlags, who(ti.hwnd));
        if ((HWND)ti.uId == pane) printf("pane");
        else printf("%#llx", (unsigned long long)ti.uId);
        printf(" rect (%d,%d,%d,%d) text ", (int)ti.rect.left, (int)ti.rect.top, (int)ti.rect.right, (int)ti.rect.bottom);
        if (ti.lpszText == buf) print_text(buf, 1);
        else printf("%#llx", (unsigned long long)(ULONG_PTR)ti.lpszText);
        printf(" lParam %#x}", (unsigned)ti.lParam);
    }
    printf("\n");
}

static void fresh(void) {
    TTTOOLINFOW base;
    tt = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, 0, WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, top, 0, 0, 0);
    memset(&base, 0, sizeof base);
    base.cbSize = V2;
    base.uFlags = TTF_IDISHWND | TTF_SUBCLASS;
    base.hwnd = top;
    base.uId = (UINT_PTR)pane;
    base.lpszText = L"pane";
    SendMessageW(tt, TTM_ADDTOOLW, 0, (LPARAM)&base);
}

/* Part 3: W sizes below V1: what TTM_ADDTOOLW adds (every tool listed),
 * and the other messages on tool 5 added with V2; TTM_GETTEXT of a tool
 * there is not. */
static void small(void) {
    UINT sizes[] = {0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 44, 48, V1 - 1};
    LRESULT r;
    printf("part 3: small W sizes\n");
    for (size_t i = 0; i < sizeof sizes / sizeof sizes[0]; i++) {
        UINT size = sizes[i];
        if (size >= V1) continue;
        fresh();
        tool5(size, 1, tool5a, tool5w, 0x77, 10, 10);
        printf("W size %u: ADDTOOL -> %d\n", size, (int)SendMessageW(tt, TTM_ADDTOOLW, 0, (LPARAM)store));
        tools();
        DestroyWindow(tt);

        fresh();
        tool5(V2, 1, tool5a, tool5w, 0x77, 10, 10);
        SendMessageW(tt, TTM_ADDTOOLW, 0, (LPARAM)store);
        prep(0, size, top, 5, 1);
        snap();
        printf("  GETTOOLINFO -> %d", (int)SendMessageW(tt, TTM_GETTOOLINFOW, 0, (LPARAM)store));
        changes(0, 1);
        prep(0, size, top, 5, 1);
        snap();
        r = SendMessageW(tt, TTM_GETTEXTW, 100, (LPARAM)store);
        printf("\n  GETTEXT -> %d", (int)r);
        changes(0, 1);
        {
            TTTOOLINFOW *ti = prep(0, size, top, 5, 1);
            SetRect(&ti->rect, 11, 12, 13, 14);
            printf("\n  NEWTOOLRECT -> %d", (int)SendMessageW(tt, TTM_NEWTOOLRECTW, 0, (LPARAM)store));
            peek();
            ti = prep(0, size, top, 5, 1);
            ti->hinst = 0;
            ti->lpszText = L"upd";
            printf("  UPDATETIPTEXT -> %d", (int)SendMessageW(tt, TTM_UPDATETIPTEXTW, 0, (LPARAM)store));
            peek();
        }
        tool5(size, 1, "set", L"set", 0x99, 21, 22);
        printf("  SETTOOLINFO -> %d", (int)SendMessageW(tt, TTM_SETTOOLINFOW, 0, (LPARAM)store));
        peek();
        prep(0, size, top, 5, 1);
        printf("  DELTOOL -> %d", (int)SendMessageW(tt, TTM_DELTOOLW, 0, (LPARAM)store));
        peek();
        DestroyWindow(tt);
        fflush(stdout);
    }
    fresh();
    for (int wide = 1; wide >= 0; wide--) {
        prep(0, V2, top, 99, wide);
        snap();
        r = SendMessageW(tt, wide ? TTM_GETTEXTW : TTM_GETTEXTA, 100, (LPARAM)store);
        printf("%s GETTEXT of no tool -> %d", wide ? "W" : "A", (int)r);
        changes(0, wide);
        printf("\n");
    }
    DestroyWindow(tt);
    tt = 0;
}

/* Part 2. */
static int hooking;

static const char *tt_name(UINT m) {
    switch (m) {
    case TTM_ADDTOOLA: return "TTM_ADDTOOLA";
    case TTM_ADDTOOLW: return "TTM_ADDTOOLW";
    case TTM_DELTOOLA: return "TTM_DELTOOLA";
    case TTM_DELTOOLW: return "TTM_DELTOOLW";
    case TTM_NEWTOOLRECTA: return "TTM_NEWTOOLRECTA";
    case TTM_NEWTOOLRECTW: return "TTM_NEWTOOLRECTW";
    case TTM_GETTOOLINFOA: return "TTM_GETTOOLINFOA";
    case TTM_GETTOOLINFOW: return "TTM_GETTOOLINFOW";
    case TTM_SETTOOLINFOA: return "TTM_SETTOOLINFOA";
    case TTM_SETTOOLINFOW: return "TTM_SETTOOLINFOW";
    case TTM_UPDATETIPTEXTA: return "TTM_UPDATETIPTEXTA";
    case TTM_UPDATETIPTEXTW: return "TTM_UPDATETIPTEXTW";
    case TTM_TRACKACTIVATE: return "TTM_TRACKACTIVATE";
    case TTM_ENUMTOOLSA: return "TTM_ENUMTOOLSA";
    case TTM_ENUMTOOLSW: return "TTM_ENUMTOOLSW";
    case TTM_GETCURRENTTOOLA: return "TTM_GETCURRENTTOOLA";
    case TTM_GETCURRENTTOOLW: return "TTM_GETCURRENTTOOLW";
    case TTM_GETTEXTA: return "TTM_GETTEXTA";
    case TTM_GETTEXTW: return "TTM_GETTEXTW";
    }
    return 0;
}

static LRESULT CALLBACK hook(int code, WPARAM wp, LPARAM lp) {
    CWPSTRUCT *c = (CWPSTRUCT *)lp;
    if (code >= 0 && hooking && tt_name(c->message)) {
        WCHAR cls[64];
        if (GetClassNameW(c->hwnd, cls, 64) && !lstrcmpiW(cls, TOOLTIPS_CLASSW)) {
            printf("  %s", tt_name(c->message));
            if (c->lParam) printf(" cbSize %u", ((TTTOOLINFOW *)c->lParam)->cbSize);
            else printf(" NULL");
            printf("\n");
        }
    }
    return CallNextHookEx(0, code, wp, lp);
}

static void control(const char *name, const WCHAR *cls, DWORD style) {
    HWND h;
    printf("%s\n", name);
    fflush(stdout);
    hooking = 1;
    h = CreateWindowExW(0, cls, L"", WS_CHILD | WS_VISIBLE | style, 10, 160, 300, 60, top, (HMENU)50, 0, 0);
#define IS(x) !lstrcmpW(cls, x)
    if (IS(TOOLBARCLASSNAMEW)) {
        TBBUTTON b = {0};
        b.iBitmap = I_IMAGENONE;
        b.idCommand = 100;
        b.fsState = TBSTATE_ENABLED;
        b.iString = (INT_PTR)L"one";
        SendMessageW(h, TB_BUTTONSTRUCTSIZE, sizeof b, 0);
        SendMessageW(h, TB_ADDBUTTONSW, 1, (LPARAM)&b);
        SendMessageW(h, TB_AUTOSIZE, 0, 0);
    } else if (IS(STATUSCLASSNAMEW)) {
        int parts[] = {100, -1};
        SendMessageW(h, SB_SETPARTS, 2, (LPARAM)parts);
        SendMessageW(h, SB_SETTIPTEXTW, 0, (LPARAM)L"tip");
    } else if (IS(WC_TABCONTROLW)) {
        TCITEMW it = {TCIF_TEXT};
        it.pszText = L"one";
        SendMessageW(h, TCM_INSERTITEMW, 0, (LPARAM)&it);
        SendMessageW(h, TCM_INSERTITEMW, 1, (LPARAM)&it);
    } else if (IS(WC_LISTVIEWW)) {
        LVITEMW it = {LVIF_TEXT};
        it.pszText = L"one";
        SendMessageW(h, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_INFOTIP, LVS_EX_INFOTIP);
        SendMessageW(h, LVM_INSERTITEMW, 0, (LPARAM)&it);
    } else if (IS(WC_TREEVIEWW)) {
        TVINSERTSTRUCTW it = {0};
        it.hInsertAfter = TVI_LAST;
        it.item.mask = TVIF_TEXT;
        it.item.pszText = L"one";
        SendMessageW(h, TVM_INSERTITEMW, 0, (LPARAM)&it);
    } else if (IS(TRACKBAR_CLASSW)) {
        POINT s = {150, 30};
        MapWindowPoints(h, 0, &s, 1);
        SetCursorPos(s.x, s.y);
        spin(40);
        SendMessageW(h, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(150, 30));
        SendMessageW(h, WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(160, 30));
        SendMessageW(h, WM_LBUTTONUP, 0, MAKELPARAM(160, 30));
    }
    spin(40);
    {
        POINT s = {20, 20};
        MapWindowPoints(h, 0, &s, 1);
        SetCursorPos(s.x, s.y);
        spin(100);
        SetCursorPos(5, 5);
        spin(60);
    }
    DestroyWindow(h);
    spin(20);
    hooking = 0;
    fflush(stdout);
}

static LRESULT CALLBACK top_proc(HWND h, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_DESTROY) PostQuitMessage(0);
    return DefWindowProcW(h, msg, wp, lp);
}

static DWORD WINAPI watchdog(LPVOID arg) {
    (void)arg;
    Sleep(240000);
    printf("watchdog\n");
    fflush(stdout);
    ExitProcess(3);
}

int wmain(void) {
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_WIN95_CLASSES};
    WNDCLASSW wc = {0};
    UINT sizes[] = {0, 12, V1 - 4, V1 - 1, V1, V1 + 1, V1 + 4, V2 - 1, V2, V2 + 1, V2 + 4, V3 - 1, V3, V3 + 1, V3 + 4, V3 + 8, V3 + 64, PAST};
    CreateThread(0, 0, watchdog, 0, 0, 0);
    InitCommonControlsEx(&icc);
    wc.lpfnWndProc = top_proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.hCursor = LoadCursorW(0, IDC_ARROW);
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    wc.lpszClassName = L"Tip1292";
    RegisterClassW(&wc);
    wc.lpfnWndProc = DefWindowProcW;
    wc.lpszClassName = L"Tip1292Pane";
    RegisterClassW(&wc);
    top = CreateWindowExW(WS_EX_TOPMOST, L"Tip1292", L"Tip1292", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 600, 300, 0, 0, 0, 0);
    SetForegroundWindow(top);
    pane = CreateWindowExW(0, L"Tip1292Pane", L"", WS_CHILD | WS_VISIBLE, 10, 50, 300, 100, top, (HMENU)7, 0, 0);
    printf("comctl32 %s, %d-bit: V1 %u, V2 %u, V3 %u\n",
#ifdef TB_V6
           "6",
#else
           "5",
#endif
           (int)(sizeof(void *) * 8), V1, V2, V3);
    SetCursorPos(5, 5);
    spin(100);
    for (int wide = 1; wide >= 0; wide--)
        for (size_t i = 0; i < sizeof sizes / sizeof sizes[0]; i++)
            one(sizes[i], wide);

    small();
    printf("part 2: the controls' own\n");
    SetWindowsHookExW(WH_CALLWNDPROC, hook, 0, GetCurrentThreadId());
    control("toolbar", TOOLBARCLASSNAMEW, TBSTYLE_TOOLTIPS | CCS_NOPARENTALIGN | CCS_NORESIZE);
    control("status bar", STATUSCLASSNAMEW, SBARS_TOOLTIPS | CCS_NOPARENTALIGN | CCS_NORESIZE);
    control("tab", WC_TABCONTROLW, TCS_TOOLTIPS);
    control("list view", WC_LISTVIEWW, LVS_LIST);
    control("tree view", WC_TREEVIEWW, 0);
    control("trackbar", TRACKBAR_CLASSW, TBS_TOOLTIPS);
    printf("done\n");
    return 0;
}
