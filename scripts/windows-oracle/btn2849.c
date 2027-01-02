/* Issue #2849: ScriptItemize with fMergeNeutralItems around format/control
 * characters, unassigned code points, emoji and symbols, and how a radio
 * button, push button and DrawTextW lay out and draw a label with U+200E
 * ("All Local Drives (\u200EC:\u200E)") in comctl32 5 and 6.
 *
 *   cl /nologo /W3 btn2849.c user32.lib gdi32.lib comctl32.lib usp10.lib
 *   cl /nologo /W3 /DBTN_V6 /Febtn2849v6.exe btn2849.c user32.lib gdi32.lib comctl32.lib usp10.lib
 *   btn2849.exe ..\..\fonts\DejaVuSans.ttf [triples]
 */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <usp10.h>
#include <stdio.h>
#include <string.h>

#ifdef BTN_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

#ifndef BCM_GETIDEALSIZE
#define BCM_GETIDEALSIZE 0x1601
#endif

static void dump_items(const char *tag, const WCHAR *text, int n, int merge, int state_level) {
    SCRIPT_ITEM list[32];
    SCRIPT_CONTROL control;
    SCRIPT_STATE state;
    int count = 0;
    memset(&control, 0, sizeof control);
    memset(&state, 0, sizeof state);
    control.fMergeNeutralItems = merge ? 1 : 0;
    if (state_level >= 0)
        state.uBidiLevel = (WORD)state_level;
    printf(" %s", tag);
    HRESULT hr = ScriptItemize(text, n, 31, merge ? &control : NULL, state_level >= 0 ? &state : NULL, list, &count);
    if (FAILED(hr)) {
        printf(" failed:%08lx", (unsigned long)hr);
        return;
    }
    for (int i = 0; i < count; i++) {
        if (state_level >= 0)
            printf(" %d:%u:%u:%u", list[i].iCharPos, list[i].a.eScript, list[i].a.s.uBidiLevel, list[i].a.fRTL);
        else
            printf(" %d:%u", list[i].iCharPos, list[i].a.eScript);
    }
}

static void probe_strings(void) {
    static const struct {
        const char *name;
        const WCHAR *text;
    } cases[] = {
        {"drives_lrm", L"All Local Drives (" L"\x200E" L"C:" L"\x200E" L")"},
        {"drives_plain", L"All Local Drives (C:)"},
        {"parens_lrm", L"(" L"\x200E" L"C:" L"\x200E" L")"},
        {"date_lrm", L"\x200E" L"12/" L"\x200E" L"29/" L"\x200E" L"2026"},
        {"date_rlm", L"\x200F" L"12/" L"\x200F" L"29/" L"\x200F" L"2026"},
        {"mid_lrm", L"a(" L"\x200E" L"b:" L"\x200E" L")c"},
        {"dot_lrm_a", L"." L"\x200E" L"a"},
        {"a_lrm_dot", L"a" L"\x200E" L"."},
        {"num_lrm_dot", L"1" L"\x200E" L"."},
        {"dot_lrm_num", L"." L"\x200E" L"1"},
        {"close_lrm_open", L")" L"\x200E" L"("},
    };
    for (int i = 0; i < (int)(sizeof cases / sizeof *cases); i++) {
        int n = lstrlenW(cases[i].text);
        printf("str2849 %s", cases[i].name);
        dump_items("plain", cases[i].text, n, 0, -1);
        dump_items("merge", cases[i].text, n, 1, -1);
        dump_items("state0", cases[i].text, n, 1, 0);
        dump_items("state1", cases[i].text, n, 1, 1);
        printf("\n");
    }
}

static int is_neutral_probe(WCHAR c) {
    return c == L'1' || c == L'.' || c == L',' || c == L')';
}

static void probe_triples(void) {
    static const WCHAR set[] = {
        L'a', L'1', L'.', L',', L')', L' ',
        0x200E, 0x200F, 0x202A, 0x202C,
        0x0009, 0x0001,
        0x2065, 0x2600, 0x2019, 0x05D0
    };
    int k = (int)(sizeof set / sizeof *set);
    for (int x = 0; x < k; x++)
        for (int y = 0; y < k; y++)
            for (int z = 0; z < k; z++) {
                if (!is_neutral_probe(set[x]) && !is_neutral_probe(set[y]) && !is_neutral_probe(set[z]))
                    continue;
                WCHAR text[3] = {set[x], set[y], set[z]};
                printf("m2849 %04x %04x %04x", text[0], text[1], text[2]);
                dump_items("plain", text, 3, 0, -1);
                dump_items("merge", text, 3, 1, -1);
                dump_items("state0", text, 3, 1, 0);
                dump_items("state1", text, 3, 1, 1);
                printf("\n");
            }
}

#define BW 260
#define BH 40
static DWORD pixels_a[BW * BH];
static DWORD pixels_b[BW * BH];
static DWORD pixels_f[BW * BH];

static void render_btn(HWND btn, DWORD *out) {
    BITMAPINFO info;
    memset(&info, 0, sizeof info);
    info.bmiHeader.biSize = sizeof info.bmiHeader;
    info.bmiHeader.biWidth = BW;
    info.bmiHeader.biHeight = -BH;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    DWORD *bits = NULL;
    HDC dc = CreateCompatibleDC(0);
    HBITMAP bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, (void **)&bits, 0, 0);
    HGDIOBJ old = SelectObject(dc, bmp);
    for (int i = 0; i < BW * BH; i++) bits[i] = 0xFFFFFF;
    SendMessageW(btn, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT | PRF_ERASEBKGND);
    GdiFlush();
    memcpy(out, bits, sizeof(DWORD) * BW * BH);
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
}

static BOOL is_dark(DWORD c) {
    return ((c >> 16 & 0xFF) + (c >> 8 & 0xFF) + (c & 0xFF)) < 0x180;
}

static void ink_bounds(const DWORD *buf, int from_x, int to_x, int *l, int *t, int *r, int *b) {
    *l = BW; *t = BH; *r = 0; *b = 0;
    for (int y = 3; y < BH - 3; y++)
        for (int x = from_x; x < to_x; x++)
            if (is_dark(buf[y * BW + x])) {
                if (x < *l) *l = x;
                if (x >= *r) *r = x + 1;
                if (y < *t) *t = y;
                if (y >= *b) *b = y + 1;
            }
}

static void focus_bounds(const DWORD *before, const DWORD *after, int from_x, int *l, int *t, int *r, int *b) {
    *l = BW; *t = BH; *r = 0; *b = 0;
    for (int y = 0; y < BH; y++)
        for (int x = from_x; x < BW; x++)
            if (before[y * BW + x] != after[y * BW + x]) {
                if (x < *l) *l = x;
                if (x >= *r) *r = x + 1;
                if (y < *t) *t = y;
                if (y >= *b) *b = y + 1;
            }
}

static void compare_buttons(HWND top, const char *font_name, HFONT font) {
    static const struct {
        const char *name;
        DWORD style;
        int from_x;
        int to_x;
    } styles[] = {
        {"radio", BS_AUTORADIOBUTTON, 15, BW},
        {"radio_right", BS_AUTORADIOBUTTON | BS_RIGHT, 15, BW},
        {"radio_center", BS_AUTORADIOBUTTON | BS_CENTER, 15, BW},
        {"radio_multi", BS_AUTORADIOBUTTON | BS_MULTILINE, 15, BW},
        {"push", BS_PUSHBUTTON, 6, BW - 6},
    };
    static const struct {
        const char *tag;
        const WCHAR *plain;
        const WCHAR *marked;
    } pairs[] = {
        {"drives", L"All Local Drives (C:)", L"All Local Drives (" L"\x200E" L"C:" L"\x200E" L")"},
        {"amp_head", L"&All Local Drives (C:)", L"&All Local Drives (" L"\x200E" L"C:" L"\x200E" L")"},
        {"amp_close", L"All Local Drives (C:&)", L"All Local Drives (" L"\x200E" L"C:" L"\x200E" L"&)"},
    };
    HDC dc = GetDC(top);
    HGDIOBJ old = font ? SelectObject(dc, font) : NULL;
    for (int p = 0; p < (int)(sizeof pairs / sizeof *pairs); p++) {
        RECT ra = {0, 0, 1000, 100}, rb = {0, 0, 1000, 100};
        DrawTextW(dc, pairs[p].plain, -1, &ra, DT_CALCRECT | DT_SINGLELINE);
        DrawTextW(dc, pairs[p].marked, -1, &rb, DT_CALCRECT | DT_SINGLELINE);
        SIZE sa = {0}, sb = {0};
        GetTextExtentPoint32W(dc, pairs[p].plain, lstrlenW(pairs[p].plain), &sa);
        GetTextExtentPoint32W(dc, pairs[p].marked, lstrlenW(pairs[p].marked), &sb);
        printf("dt %s %s: calcrect %ldx%ld vs %ldx%ld, ext32 %ldx%ld vs %ldx%ld\n",
            font_name, pairs[p].tag, ra.right, ra.bottom, rb.right, rb.bottom, sa.cx, sa.cy, sb.cx, sb.cy);
        for (int s = 0; s < (int)(sizeof styles / sizeof *styles); s++) {
            HWND ba = CreateWindowExW(0, L"BUTTON", pairs[p].plain, WS_CHILD | WS_VISIBLE | styles[s].style, 10, 10, BW, BH, top, (HMENU)201, 0, 0);
            HWND bb = CreateWindowExW(0, L"BUTTON", pairs[p].marked, WS_CHILD | WS_VISIBLE | styles[s].style, 10, 60, BW, BH, top, (HMENU)202, 0, 0);
            if (font) {
                SendMessageW(ba, WM_SETFONT, (WPARAM)font, 0);
                SendMessageW(bb, WM_SETFONT, (WPARAM)font, 0);
            }
            SetFocus(top);
            render_btn(ba, pixels_a);
            render_btn(bb, pixels_b);
            int same = memcmp(pixels_a, pixels_b, sizeof pixels_a) == 0;
            int al, at, ar, ab, bl, bt, br, bb_y;
            ink_bounds(pixels_a, styles[s].from_x, styles[s].to_x, &al, &at, &ar, &ab);
            ink_bounds(pixels_b, styles[s].from_x, styles[s].to_x, &bl, &bt, &br, &bb_y);
            SendMessageW(top, WM_UPDATEUISTATE, MAKEWPARAM(UIS_CLEAR, UISF_HIDEFOCUS), 0);
            SetFocus(ba);
            render_btn(ba, pixels_f);
            int fal, fat, far_, fab;
            focus_bounds(pixels_a, pixels_f, styles[s].style == BS_PUSHBUTTON ? 0 : 13, &fal, &fat, &far_, &fab);
            SetFocus(bb);
            render_btn(bb, pixels_f);
            int fbl, fbt, fbr, fbb;
            focus_bounds(pixels_b, pixels_f, styles[s].style == BS_PUSHBUTTON ? 0 : 13, &fbl, &fbt, &fbr, &fbb);
            SIZE ia = {0, 0}, ib = {0, 0};
            BOOL ok_a = (BOOL)SendMessageW(ba, BCM_GETIDEALSIZE, 0, (LPARAM)&ia);
            BOOL ok_b = (BOOL)SendMessageW(bb, BCM_GETIDEALSIZE, 0, (LPARAM)&ib);
            printf("btn %s %s %s: same=%d ink=%d,%d..%d,%d/%d,%d..%d,%d focus=%d,%d..%d,%d/%d,%d..%d,%d ideal=%d:%ldx%ld/%d:%ldx%ld\n",
                font_name, pairs[p].tag, styles[s].name, same,
                al, at, ar, ab, bl, bt, br, bb_y,
                fal, fat, far_, fab, fbl, fbt, fbr, fbb,
                ok_a, ia.cx, ia.cy, ok_b, ib.cx, ib.cy);
            DestroyWindow(ba);
            DestroyWindow(bb);
        }
    }
    if (old) SelectObject(dc, old);
    ReleaseDC(top, dc);
}

int wmain(int argc, WCHAR **argv) {
    int added = argc > 1 ? AddFontResourceExW(argv[1], FR_PRIVATE, 0) : 0;
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_STANDARD_CLASSES};
    InitCommonControlsEx(&icc);
    printf("btn2849: comctl32 %s, fonts added %d\n",
        GetProcAddress(GetModuleHandleW(L"comctl32.dll"), "TaskDialog") ? "6" : "5", added);
    if (argc > 2 && !wcscmp(argv[2], L"triples")) {
        probe_strings();
        probe_triples();
        return 0;
    }
    probe_strings();
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = GetModuleHandleW(0);
    wc.lpszClassName = L"Btn2849";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    RegisterClassW(&wc);
    HWND top = CreateWindowExW(0, L"Btn2849", L"Btn2849", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 400, 200, 0, 0, 0, 0);
    HFONT dejavu = CreateFontW(-16, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, NONANTIALIASED_QUALITY, 0, L"DejaVu Sans");
    HFONT segoe = CreateFontW(-12, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, NONANTIALIASED_QUALITY, 0, L"Segoe UI");
    HFONT sserif = CreateFontW(-13, 0, 0, 0, FW_NORMAL, 0, 0, 0, ANSI_CHARSET, 0, 0, DEFAULT_QUALITY, 0, L"MS Sans Serif");
    compare_buttons(top, "dejavu16", dejavu);
    compare_buttons(top, "segoe12", segoe);
    compare_buttons(top, "mssans13", sserif);
    compare_buttons(top, "system", NULL);
    DeleteObject(dejavu);
    DeleteObject(segoe);
    DeleteObject(sserif);
    DestroyWindow(top);
    return 0;
}
