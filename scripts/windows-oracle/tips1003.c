/* What a tooltip does that #981 and #985 left open (#1003, #1009).
 *
 * #1003: where a tooltip breaks its lines under TTM_SETMAXTIPWIDTH. For
 * balloon and standard tips, tracked, at many maximum widths, the
 * window's size, and every DrawText, DrawTextEx, DrawThemeText,
 * DrawThemeTextEx and GetThemeTextExtent comctl32 calls while it sizes
 * and paints the tip (its import tables patched): the flags, the
 * rectangle it passes and the one it gets back. The words' widths in the
 * tip's font are printed beside them.
 *
 * #1009: where a tip shows from the pointer. The pointer is put on a
 * tool (TTF_IDISHWND | TTF_SUBCLASS) with SetCursorPos while the tool
 * shows one of several cursors (system ones and made ones, with their
 * hot spots and the rows they cover printed), and the tip's window is
 * printed from the pointer.
 *
 * #1007: a tree view's NM_CUSTOMDRAW (every NMTVCUSTOMDRAW its parent
 * gets) for several answers, items, selections and repaints, with the
 * colour left where a label is drawn.
 *
 *   cl /nologo /W3 tips1003.c user32.lib gdi32.lib comctl32.lib
 *   cl /nologo /W3 /DTIPS_V6 /Fetips1003v6.exe tips1003.c user32.lib gdi32.lib comctl32.lib
 *
 * Without TIPS_V6 no manifest: comctl32 version 5. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#define _CRT_SECURE_NO_WARNINGS
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <commctrl.h>
#include <uxtheme.h>
#include <stdio.h>
#include <string.h>

#ifdef TIPS_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static HINSTANCE inst;
static HWND top, tool;
static HCURSOR cur;
static int logging;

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

/* ---- the hooks ---- */

typedef int(WINAPI *DrawTextW_t)(HDC, LPCWSTR, int, LPRECT, UINT);
typedef int(WINAPI *DrawTextExW_t)(HDC, LPWSTR, int, LPRECT, UINT, LPDRAWTEXTPARAMS);
typedef HRESULT(WINAPI *DrawThemeText_t)(HTHEME, HDC, int, int, LPCWSTR, int, DWORD, DWORD, LPCRECT);
typedef HRESULT(WINAPI *DrawThemeTextEx_t)(HTHEME, HDC, int, int, LPCWSTR, int, DWORD, LPRECT, const DTTOPTS *);
typedef HRESULT(WINAPI *GetThemeTextExtent_t)(HTHEME, HDC, int, int, LPCWSTR, int, DWORD, LPCRECT, LPRECT);
static DrawTextW_t real_DrawTextW;
static DrawTextExW_t real_DrawTextExW;
static DrawThemeText_t real_DrawThemeText;
static DrawThemeTextEx_t real_DrawThemeTextEx;
static GetThemeTextExtent_t real_GetThemeTextExtent;

static void show_text(LPCWSTR text, int n) {
    int i;
    if (n < 0)
        n = (int)wcslen(text);
    printf("\"");
    for (i = 0; i < n && i < 80; i++)
        printf("%c", text[i] < 128 ? (char)text[i] : '?');
    printf("\"");
}

static int WINAPI hook_DrawTextW(HDC dc, LPCWSTR text, int n, LPRECT rc, UINT flags) {
    RECT in = *rc;
    int r = real_DrawTextW(dc, text, n, rc, flags);
    if (logging) {
        printf("      DrawTextW flags %#x rect %ld,%ld..%ld,%ld -> %ld,%ld..%ld,%ld = %d ", flags, in.left, in.top, in.right, in.bottom, rc->left, rc->top, rc->right, rc->bottom, r);
        show_text(text, n);
        printf("\n");
    }
    return r;
}

static int WINAPI hook_DrawTextExW(HDC dc, LPWSTR text, int n, LPRECT rc, UINT flags, LPDRAWTEXTPARAMS p) {
    RECT in = *rc;
    int r = real_DrawTextExW(dc, text, n, rc, flags, p);
    if (logging) {
        printf("      DrawTextExW flags %#x rect %ld,%ld..%ld,%ld -> %ld,%ld..%ld,%ld = %d", flags, in.left, in.top, in.right, in.bottom, rc->left, rc->top, rc->right, rc->bottom, r);
        if (p)
            printf(" params tab %d left %d right %d", p->iTabLength, p->iLeftMargin, p->iRightMargin);
        printf(" ");
        show_text(text, n);
        printf("\n");
    }
    return r;
}

static HRESULT WINAPI hook_DrawThemeText(HTHEME th, HDC dc, int part, int state, LPCWSTR text, int n, DWORD flags, DWORD flags2, LPCRECT rc) {
    HRESULT r = real_DrawThemeText(th, dc, part, state, text, n, flags, flags2, rc);
    if (logging) {
        printf("      DrawThemeText part %d state %d flags %#lx rect %ld,%ld..%ld,%ld = %#lx ", part, state, flags, rc->left, rc->top, rc->right, rc->bottom, r);
        show_text(text, n);
        printf("\n");
    }
    return r;
}

static HRESULT WINAPI hook_DrawThemeTextEx(HTHEME th, HDC dc, int part, int state, LPCWSTR text, int n, DWORD flags, LPRECT rc, const DTTOPTS *o) {
    RECT in = *rc;
    HRESULT r = real_DrawThemeTextEx(th, dc, part, state, text, n, flags, rc, o);
    if (logging) {
        printf("      DrawThemeTextEx part %d state %d flags %#lx rect %ld,%ld..%ld,%ld -> %ld,%ld..%ld,%ld opts %#lx = %#lx ", part, state, flags, in.left, in.top, in.right, in.bottom, rc->left, rc->top, rc->right, rc->bottom, o ? o->dwFlags : 0, r);
        show_text(text, n);
        printf("\n");
    }
    return r;
}

static HRESULT WINAPI hook_GetThemeTextExtent(HTHEME th, HDC dc, int part, int state, LPCWSTR text, int n, DWORD flags, LPCRECT bound, LPRECT out) {
    HRESULT r = real_GetThemeTextExtent(th, dc, part, state, text, n, flags, bound, out);
    if (logging) {
        printf("      GetThemeTextExtent part %d state %d flags %#lx bound ", part, state, flags);
        if (bound)
            printf("%ld,%ld..%ld,%ld", bound->left, bound->top, bound->right, bound->bottom);
        else
            printf("none");
        printf(" -> %ld,%ld..%ld,%ld = %#lx ", out->left, out->top, out->right, out->bottom, r);
        show_text(text, n);
        printf("\n");
    }
    return r;
}

static const struct {
    const char *name;
    void *hook;
} hooks[] = {
    {"DrawTextW", (void *)hook_DrawTextW},
    {"DrawTextExW", (void *)hook_DrawTextExW},
    {"DrawThemeText", (void *)hook_DrawThemeText},
    {"DrawThemeTextEx", (void *)hook_DrawThemeTextEx},
    {"GetThemeTextExtent", (void *)hook_GetThemeTextExtent},
};

static int patch_thunks(BYTE *base, IMAGE_THUNK_DATA *names, IMAGE_THUNK_DATA *slots) {
    int patched = 0;
    for (; names->u1.AddressOfData; names++, slots++) {
        IMAGE_IMPORT_BY_NAME *by;
        int i;
        if (IMAGE_SNAP_BY_ORDINAL(names->u1.Ordinal))
            continue;
        by = (IMAGE_IMPORT_BY_NAME *)(base + names->u1.AddressOfData);
        for (i = 0; i < (int)(sizeof hooks / sizeof hooks[0]); i++) {
            if (!strcmp((const char *)by->Name, hooks[i].name)) {
                DWORD old;
                VirtualProtect(&slots->u1.Function, sizeof slots->u1.Function, PAGE_READWRITE, &old);
                slots->u1.Function = (ULONG_PTR)hooks[i].hook;
                VirtualProtect(&slots->u1.Function, sizeof slots->u1.Function, old, &old);
                patched++;
            }
        }
    }
    return patched;
}

static void patch(HMODULE module) {
    BYTE *base = (BYTE *)module;
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)(base + ((IMAGE_DOS_HEADER *)base)->e_lfanew);
    IMAGE_DATA_DIRECTORY *dir = &nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT];
    IMAGE_DATA_DIRECTORY *delay = &nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_DELAY_IMPORT];
    int patched = 0;
    HMODULE ux = LoadLibraryW(L"uxtheme.dll");
    HMODULE user = GetModuleHandleW(L"user32.dll");
    real_DrawTextW = (DrawTextW_t)GetProcAddress(user, "DrawTextW");
    real_DrawTextExW = (DrawTextExW_t)GetProcAddress(user, "DrawTextExW");
    real_DrawThemeText = (DrawThemeText_t)GetProcAddress(ux, "DrawThemeText");
    real_DrawThemeTextEx = (DrawThemeTextEx_t)GetProcAddress(ux, "DrawThemeTextEx");
    real_GetThemeTextExtent = (GetThemeTextExtent_t)GetProcAddress(ux, "GetThemeTextExtent");
    if (dir->VirtualAddress) {
        IMAGE_IMPORT_DESCRIPTOR *d = (IMAGE_IMPORT_DESCRIPTOR *)(base + dir->VirtualAddress);
        for (; d->Name; d++)
            if (d->OriginalFirstThunk)
                patched += patch_thunks(base, (IMAGE_THUNK_DATA *)(base + d->OriginalFirstThunk), (IMAGE_THUNK_DATA *)(base + d->FirstThunk));
    }
    if (delay->VirtualAddress) {
        IMAGE_DELAYLOAD_DESCRIPTOR *d = (IMAGE_DELAYLOAD_DESCRIPTOR *)(base + delay->VirtualAddress);
        for (; d->DllNameRVA; d++)
            if (d->ImportNameTableRVA)
                patched += patch_thunks(base, (IMAGE_THUNK_DATA *)(base + d->ImportNameTableRVA), (IMAGE_THUNK_DATA *)(base + d->ImportAddressTableRVA));
    }
    printf("  comctl32's imports patched: %d\n", patched);
}

/* ---- #1003: lines ---- */

static void words_of(HWND tip, const WCHAR *text) {
    HDC dc = GetDC(tip);
    HFONT font = (HFONT)SendMessageW(tip, WM_GETFONT, 0, 0);
    HGDIOBJ old = SelectObject(dc, font ? font : GetStockObject(DEFAULT_GUI_FONT));
    const WCHAR *p = text;
    SIZE s;
    TEXTMETRICW tm;
    LOGFONTW lf = {0};
    GetObjectW(font, sizeof lf, &lf);
    GetTextMetricsW(dc, &tm);
    printf("    font %ls %ld, %ld high; words:", lf.lfFaceName, lf.lfHeight, tm.tmHeight);
    GetTextExtentPoint32W(dc, L" ", 1, &s);
    printf(" space %ld;", s.cx);
    while (*p) {
        const WCHAR *e = p;
        while (*e && *e != L' ')
            e++;
        GetTextExtentPoint32W(dc, p, (int)(e - p), &s);
        printf(" %.*ls %ld", (int)(e - p), p, s.cx);
        p = *e ? e + 1 : e;
    }
    printf("\n");
    SelectObject(dc, old);
    ReleaseDC(tip, dc);
}

static void lines_case(const WCHAR *text, DWORD style, int max_width, int words) {
    HWND tip = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, L"", WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP | style, 0, 0, 0, 0, top, 0, inst, 0);
    TTTOOLINFOW ti = {TTTOOLINFOW_V1_SIZE};
    RECT wr, cr;
    ti.uFlags = TTF_TRACK | TTF_ABSOLUTE;
    ti.hwnd = top;
    ti.uId = 1;
    ti.lpszText = (WCHAR *)text;
    SendMessageW(tip, TTM_ADDTOOLW, 0, (LPARAM)&ti);
    if (words)
        words_of(tip, text);
    SendMessageW(tip, TTM_SETMAXTIPWIDTH, 0, max_width);
    SendMessageW(tip, TTM_TRACKPOSITION, 0, MAKELPARAM(300, 250));
    printf("    %s, TTM_SETMAXTIPWIDTH %d:\n", style & TTS_BALLOON ? "balloon" : "standard", max_width);
    logging = 1;
    SendMessageW(tip, TTM_TRACKACTIVATE, TRUE, (LPARAM)&ti);
    UpdateWindow(tip);
    spin(50);
    logging = 0;
    GetWindowRect(tip, &wr);
    GetClientRect(tip, &cr);
    printf("      window %ld x %ld, client %ld x %ld\n", wr.right - wr.left, wr.bottom - wr.top, cr.right, cr.bottom);
    SendMessageW(tip, TTM_TRACKACTIVATE, FALSE, (LPARAM)&ti);
    DestroyWindow(tip);
}

static void lines(void) {
    static const WCHAR *texts[] = {
        L"A long tip that the maximum width breaks into lines between its words",
        L"The quick brown fox jumps over the lazy dog, then over the fence again",
    };
    static const int widths[] = {40, 60, 80, 90, 94, 96, 98, 100, 102, 104, 110, 120, 150, 200};
    static const DWORD styles[] = {TTS_BALLOON, 0};
    int t, s, w;
    printf("lines (#1003): tracked at 300,250\n");
    for (t = 0; t < 2; t++)
        for (s = 0; s < 2; s++)
            for (w = 0; w < (int)(sizeof widths / sizeof widths[0]); w++)
                lines_case(texts[t], styles[s], widths[w], w == 0);
}

/* ---- #1009: the place from the pointer ---- */

static LRESULT CALLBACK tool_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_SETCURSOR) {
        SetCursor(cur);
        return TRUE;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

/* The rows of a bitmap (top-down 32-bit pixels) that `test` picks. */
static void rows_where(HBITMAP bmp, int width, int height, int from, int what, int *first, int *last) {
    static DWORD px[128 * 256];
    BITMAPINFO bi = {0};
    HDC dc = GetDC(0);
    int x, y;
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = width;
    bi.bmiHeader.biHeight = -height;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    GetDIBits(dc, bmp, 0, height, px, &bi, DIB_RGB_COLORS);
    ReleaseDC(0, dc);
    *first = *last = -1;
    for (y = from; y < height && y - from < 128; y++)
        for (x = 0; x < width; x++) {
            DWORD p = px[y * width + x];
            int hit = what == 0 ? (p & 0xFFFFFF) == 0 : what == 1 ? (p & 0xFFFFFF) != 0 : (p >> 24) != 0;
            if (hit) {
                if (*first < 0)
                    *first = y - from;
                *last = y - from;
            }
        }
}

static void describe_cursor(HCURSOR c) {
    ICONINFO ii = {0};
    BITMAP bm = {0};
    int f, l;
    if (!c || !GetIconInfo(c, &ii)) {
        printf("no cursor");
        return;
    }
    GetObjectW(ii.hbmMask, sizeof bm, &bm);
    printf("hot spot %lu,%lu, mask %ld x %ld%s", ii.xHotspot, ii.yHotspot, bm.bmWidth, bm.bmHeight, ii.hbmColor ? " and colour" : " monochrome");
    {
        int h = ii.hbmColor ? bm.bmHeight : bm.bmHeight / 2;
        rows_where(ii.hbmMask, bm.bmWidth, bm.bmHeight, 0, 0, &f, &l);
        if (l >= h)
            l = h - 1;
        printf("; AND 0 in rows %d..%d", f, l);
        if (!ii.hbmColor) {
            rows_where(ii.hbmMask, bm.bmWidth, bm.bmHeight, h, 1, &f, &l);
            printf(", XOR 1 in rows %d..%d", f, l);
        } else {
            BITMAP cb = {0};
            GetObjectW(ii.hbmColor, sizeof cb, &cb);
            rows_where(ii.hbmColor, cb.bmWidth, cb.bmHeight, 0, 2, &f, &l);
            printf(", alpha in rows %d..%d", f, l);
            rows_where(ii.hbmColor, cb.bmWidth, cb.bmHeight, 0, 1, &f, &l);
            printf(", colour in rows %d..%d (%d bpp)", f, l, cb.bmBitsPixel);
        }
    }
    if (ii.hbmMask)
        DeleteObject(ii.hbmMask);
    if (ii.hbmColor)
        DeleteObject(ii.hbmColor);
}

static HCURSOR made(int w, int h, int hx, int hy, int from, int to, int xfrom, int xto) {
    static BYTE and_[64 * 64 / 8], xor_[64 * 64 / 8];
    int stride = w / 8, y, x;
    memset(and_, 0xFF, sizeof and_);
    memset(xor_, 0, sizeof xor_);
    for (y = from; y < to; y++)
        for (x = 0; x < 2 && x < stride; x++)
            and_[y * stride + x] = 0;
    for (y = xfrom; y < xto; y++)
        for (x = 0; x < 2 && x < stride; x++)
            xor_[y * stride + x] = 0xFF;
    return CreateCursor(inst, hx, hy, w, h, and_, xor_);
}

static void hover_case(HWND tip, HCURSOR c, const char *name, int px, int py) {
    RECT wr;
    POINT pt;
    cur = c;
    SendMessageW(tip, TTM_POP, 0, 0);
    SetCursorPos(5, 5);
    spin(150);
    SetCursorPos(px, py);
    spin(30);
    SetCursorPos(px, py + 1);
    spin(30);
    SetCursorPos(px, py);
    spin(500);
    GetCursorPos(&pt);
    GetWindowRect(tip, &wr);
    printf("    %s (", name);
    describe_cursor(GetCursor());
    if (IsWindowVisible(tip))
        printf("): pointer %ld,%ld; tip %ld,%ld..%ld,%ld, %+ld,%+ld from the pointer\n", pt.x, pt.y, wr.left, wr.top, wr.right, wr.bottom, wr.left - pt.x, wr.top - pt.y);
    else
        printf("): pointer %ld,%ld; no tip\n", pt.x, pt.y);
}

static void hover(DWORD style) {
    HWND tip = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, L"", WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP | style, 0, 0, 0, 0, top, 0, inst, 0);
    TTTOOLINFOW ti = {TTTOOLINFOW_V1_SIZE};
    static const struct {
        LPCWSTR id;
        const char *name;
    } system[] = {
        {IDC_ARROW, "IDC_ARROW"}, {IDC_IBEAM, "IDC_IBEAM"}, {IDC_HAND, "IDC_HAND"}, {IDC_CROSS, "IDC_CROSS"}, {IDC_WAIT, "IDC_WAIT"}, {IDC_APPSTARTING, "IDC_APPSTARTING"}, {IDC_NO, "IDC_NO"}, {IDC_SIZEALL, "IDC_SIZEALL"}, {IDC_SIZENS, "IDC_SIZENS"}, {IDC_SIZEWE, "IDC_SIZEWE"}, {IDC_SIZENWSE, "IDC_SIZENWSE"}, {IDC_SIZENESW, "IDC_SIZENESW"}, {IDC_UPARROW, "IDC_UPARROW"}, {IDC_HELP, "IDC_HELP"},
    };
    static const struct {
        int w, h, hx, hy, from, to, xfrom, xto;
    } custom[] = {
        {32, 32, 0, 0, 0, 10, 0, 0}, {32, 32, 0, 0, 0, 25, 0, 0}, {32, 32, 0, 0, 0, 32, 0, 0}, {32, 32, 0, 5, 0, 10, 0, 0}, {32, 32, 0, 0, 5, 15, 0, 0}, {32, 32, 3, 12, 0, 20, 0, 0}, {32, 32, 0, 0, 0, 1, 0, 0}, {32, 32, 0, 0, 0, 0, 0, 0}, {32, 32, 0, 31, 0, 32, 0, 0}, {48, 48, 0, 0, 0, 40, 0, 0}, {16, 16, 0, 0, 0, 16, 0, 0},
        {16, 16, 0, 0, 0, 8, 0, 0}, {16, 16, 0, 0, 0, 1, 0, 0}, {32, 32, 0, 0, 0, 0, 0, 12}, {32, 32, 0, 0, 0, 10, 10, 20}, {32, 32, 0, 0, 0, 10, 0, 20}, {32, 32, 0, 2, 0, 1, 0, 0}, {32, 32, 0, 2, 0, 3, 0, 0}, {32, 32, 0, 2, 0, 4, 0, 0}, {64, 64, 0, 0, 0, 50, 0, 0},
    };
    int i;
    ti.uFlags = TTF_IDISHWND | TTF_SUBCLASS;
    ti.hwnd = top;
    ti.uId = (UINT_PTR)tool;
    ti.lpszText = L"A tip";
    SendMessageW(tip, TTM_ADDTOOLW, 0, (LPARAM)&ti);
    SendMessageW(tip, TTM_SETDELAYTIME, TTDT_INITIAL, 50);
    SendMessageW(tip, TTM_SETDELAYTIME, TTDT_AUTOPOP, 30000);
    printf("  %s tip, tool at 150,150..450,350:\n", style & TTS_BALLOON ? "balloon" : "standard");
    for (i = 0; i < (int)(sizeof system / sizeof system[0]); i++)
        hover_case(tip, LoadCursorW(0, system[i].id), system[i].name, 300, 250);
    hover_case(tip, LoadCursorW(0, IDC_ARROW), "IDC_ARROW at 151,151", 151, 151);
    hover_case(tip, LoadCursorW(0, IDC_ARROW), "IDC_ARROW at 449,349", 449, 349);
    for (i = 0; i < (int)(sizeof custom / sizeof custom[0]); i++) {
        char name[160];
        HCURSOR c = made(custom[i].w, custom[i].h, custom[i].hx, custom[i].hy, custom[i].from, custom[i].to, custom[i].xfrom, custom[i].xto);
        sprintf(name, "made %d x %d, hot spot %d,%d, AND rows %d..%d, XOR rows %d..%d", custom[i].w, custom[i].h, custom[i].hx, custom[i].hy, custom[i].from, custom[i].to - 1, custom[i].xfrom, custom[i].xto - 1);
        hover_case(tip, c, name, 300, 250);
        cur = LoadCursorW(0, IDC_ARROW);
        SetCursor(cur);
        DestroyCursor(c);
    }
    DestroyWindow(tip);
}


/* ---- #1007: a tree view's custom draw ---- */

static HTREEITEM tree_items[8];
static int tree_count;
static DWORD answer_prepaint, answer_item, answer_skip_item = (DWORD)-1;
static COLORREF set_text = CLR_DEFAULT, set_back = CLR_DEFAULT;
static int tree_logging;

static int item_number(DWORD_PTR spec) {
    int i;
    for (i = 0; i < tree_count; i++)
        if ((DWORD_PTR)tree_items[i] == spec)
            return i;
    return -1;
}

static LRESULT tree_notify(NMHDR *h) {
    NMTVCUSTOMDRAW *cd = (NMTVCUSTOMDRAW *)h;
    DWORD stage = cd->nmcd.dwDrawStage;
    LRESULT answer = CDRF_DODEFAULT;
    if (h->code != NM_CUSTOMDRAW || h->idFrom != 7 || !tree_logging)
        return 0;
    if (stage == CDDS_PREPAINT)
        answer = answer_prepaint;
    else if (stage == CDDS_ITEMPREPAINT) {
        answer = answer_item;
        if (item_number(cd->nmcd.dwItemSpec) == (int)answer_skip_item)
            answer = CDRF_SKIPDEFAULT;
    }
    printf("      NM_CUSTOMDRAW stage %#lx rc %ld %ld %ld %ld item %d (spec %s) state %#x lParam %ld text %#lx back %#lx level %d -> %#lx\n", stage, cd->nmcd.rc.left, cd->nmcd.rc.top, cd->nmcd.rc.right, cd->nmcd.rc.bottom, item_number(cd->nmcd.dwItemSpec), cd->nmcd.dwItemSpec ? "an item" : "0", cd->nmcd.uItemState, (long)cd->nmcd.lItemlParam, cd->clrText, cd->clrTextBk, cd->iLevel, (unsigned long)answer);
    if (stage == CDDS_ITEMPREPAINT) {
        if (set_text != CLR_DEFAULT)
            cd->clrText = set_text;
        if (set_back != CLR_DEFAULT)
            cd->clrTextBk = set_back;
    }
    return answer;
}

static HTREEITEM add_item(HWND tree, HTREEITEM parent, const WCHAR *text) {
    TVINSERTSTRUCTW is = {0};
    is.hParent = parent;
    is.hInsertAfter = TVI_LAST;
    is.item.mask = TVIF_TEXT | TVIF_PARAM;
    is.item.pszText = (WCHAR *)text;
    is.item.lParam = 100 + tree_count;
    tree_items[tree_count] = (HTREEITEM)SendMessageW(tree, TVM_INSERTITEMW, 0, (LPARAM)&is);
    return tree_items[tree_count++];
}

static void label_colours(HWND tree) {
    int i;
    HDC dc = GetDC(tree);
    for (i = 0; i < tree_count; i++) {
        RECT r;
        *(HTREEITEM *)&r = tree_items[i];
        if (SendMessageW(tree, TVM_GETITEMRECT, TRUE, (LPARAM)&r))
            printf("      item %d's label %ld,%ld..%ld,%ld: corner %#lx\n", i, r.left, r.top, r.right, r.bottom, GetPixel(dc, r.left + 1, r.top + 1));
    }
    ReleaseDC(tree, dc);
}

static void tree_case(const char *what, DWORD style, int items, DWORD prepaint, DWORD item, DWORD skip, COLORREF text, COLORREF back, int select, int focus) {
    HWND tree;
    tree_count = 0;
    tree_logging = 0;
    tree = CreateWindowExW(0, WC_TREEVIEWW, L"", WS_CHILD | WS_VISIBLE | style, 10, 10, 150, 60, top, (HMENU)7, inst, 0);
    add_item(tree, TVI_ROOT, L"Item");
    if (items > 1) {
        HTREEITEM p = add_item(tree, TVI_ROOT, L"Second");
        add_item(tree, p, L"Child");
        SendMessageW(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)p);
    }
    if (select >= 0)
        SendMessageW(tree, TVM_SELECTITEM, TVGN_CARET, (LPARAM)tree_items[select]);
    if (focus)
        SetFocus(tree);
    answer_prepaint = prepaint;
    answer_item = item;
    answer_skip_item = skip;
    set_text = text;
    set_back = back;
    printf("    %s:\n", what);
    UpdateWindow(tree);
    tree_logging = 1;
    InvalidateRect(tree, 0, TRUE);
    UpdateWindow(tree);
    label_colours(tree);
    if (items > 1) {
        TVITEMW it = {0};
        printf("     the second item's text changed:\n");
        it.mask = TVIF_TEXT;
        it.hItem = tree_items[1];
        it.pszText = L"Second!";
        SendMessageW(tree, TVM_SETITEMW, 0, (LPARAM)&it);
        UpdateWindow(tree);
    }
    tree_logging = 0;
    SetFocus(top);
    DestroyWindow(tree);
    set_text = set_back = CLR_DEFAULT;
    answer_skip_item = (DWORD)-1;
}

static void trees(void) {
    DWORD style = TVS_HASBUTTONS | TVS_HASLINES | TVS_LINESATROOT;
    printf("tree custom draw (#1007): 150 x 60 at 10,10\n");
    tree_case("one item, CDRF_DODEFAULT", style, 1, CDRF_DODEFAULT, CDRF_DODEFAULT, (DWORD)-1, CLR_DEFAULT, CLR_DEFAULT, -1, 0);
    tree_case("one item, CDRF_NOTIFYITEMDRAW", style, 1, CDRF_NOTIFYITEMDRAW, CDRF_DODEFAULT, (DWORD)-1, CLR_DEFAULT, CLR_DEFAULT, -1, 0);
    tree_case("one item, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, items CDRF_NOTIFYPOSTPAINT", style, 1, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYPOSTPAINT, (DWORD)-1, CLR_DEFAULT, CLR_DEFAULT, -1, 0);
    tree_case("one item, CDRF_SKIPDEFAULT", style, 1, CDRF_SKIPDEFAULT | CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, CDRF_DODEFAULT, (DWORD)-1, CLR_DEFAULT, CLR_DEFAULT, -1, 0);
    tree_case("three items, the second selected, focused, all notified", style, 3, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYPOSTPAINT, (DWORD)-1, CLR_DEFAULT, CLR_DEFAULT, 1, 1);
    tree_case("three items, the second selected, not focused", style, 3, CDRF_NOTIFYITEMDRAW, CDRF_DODEFAULT, (DWORD)-1, CLR_DEFAULT, CLR_DEFAULT, 1, 0);
    tree_case("three items, the second selected, TVS_SHOWSELALWAYS, not focused", style | TVS_SHOWSELALWAYS, 3, CDRF_NOTIFYITEMDRAW, CDRF_DODEFAULT, (DWORD)-1, CLR_DEFAULT, CLR_DEFAULT, 1, 0);
    tree_case("three items, the first skipped (CDRF_SKIPDEFAULT)", style, 3, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYPOSTPAINT, 0, CLR_DEFAULT, CLR_DEFAULT, -1, 0);
    tree_case("three items, colours set (text red, back green)", style, 3, CDRF_NOTIFYITEMDRAW, CDRF_DODEFAULT, (DWORD)-1, RGB(255, 0, 0), RGB(0, 255, 0), 1, 1);
    tree_case("three items, colours set, CDRF_NEWFONT", style, 3, CDRF_NOTIFYITEMDRAW, CDRF_NEWFONT, (DWORD)-1, RGB(255, 0, 0), RGB(0, 255, 0), -1, 0);
    tree_case("three items, TVS_FULLROWSELECT, the second selected, focused", TVS_HASBUTTONS | TVS_FULLROWSELECT, 3, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT, CDRF_NOTIFYPOSTPAINT, (DWORD)-1, CLR_DEFAULT, CLR_DEFAULT, 1, 1);
}

static LRESULT CALLBACK top_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_NOTIFY)
        return tree_notify((NMHDR *)lp);
    return DefWindowProcW(hwnd, msg, wp, lp);
}

int main(void) {
    WNDCLASSW wc = {0};
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_WIN95_CLASSES | ICC_TREEVIEW_CLASSES};
    OSVERSIONINFOW ver = {sizeof ver};
    setvbuf(stdout, 0, _IONBF, 0);
    inst = GetModuleHandleW(0);
    InitCommonControlsEx(&icc);
    wc.lpfnWndProc = top_proc;
    wc.hInstance = inst;
    wc.hCursor = LoadCursorW(0, IDC_ARROW);
    wc.hbrBackground = (HBRUSH)(COLOR_BTNFACE + 1);
    wc.lpszClassName = L"Tips1003";
    RegisterClassW(&wc);
    wc.lpfnWndProc = tool_proc;
    wc.hCursor = 0;
    wc.lpszClassName = L"Tips1003Tool";
    RegisterClassW(&wc);
#pragma warning(suppress : 4996)
    GetVersionExW(&ver);
#ifdef TIPS_V6
    printf("tips1003 (comctl32 version 6): Windows %lu.%lu.%lu\n", ver.dwMajorVersion, ver.dwMinorVersion, ver.dwBuildNumber);
#else
    printf("tips1003 (comctl32 version 5): Windows %lu.%lu.%lu\n", ver.dwMajorVersion, ver.dwMinorVersion, ver.dwBuildNumber);
#endif
    printf("  SM_CXCURSOR %d, SM_CYCURSOR %d, the screen %d x %d\n", GetSystemMetrics(SM_CXCURSOR), GetSystemMetrics(SM_CYCURSOR), GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    top = CreateWindowExW(0, L"Tips1003", L"tips1003", WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 500, 400, 0, 0, inst, 0);
    tool = CreateWindowExW(0, L"Tips1003Tool", L"", WS_CHILD | WS_VISIBLE, 50, 50, 300, 200, top, (HMENU)1, inst, 0);
    SetForegroundWindow(top);
    UpdateWindow(top);
    spin(100);
    {
        HMODULE cc = GetModuleHandleW(L"comctl32.dll");
        WCHAR path[MAX_PATH];
        GetModuleFileNameW(cc, path, MAX_PATH);
        printf("  comctl32: %ls\n", path);
        patch(cc);
    }
    lines();
    trees();
    printf("hover (#1009):\n");
    hover(0);
    hover(TTS_BALLOON);
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
