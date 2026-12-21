/* A status bar part's icon (#1291).
 *
 * SB_SETICON gives a part (or, with -1, simple mode) an icon. This asks
 * what SB_GETICON answers after SB_SETICON for a part, for -1, for a
 * part there is not, after SB_SETPARTS with fewer parts and after
 * SB_SETICON NULL; then where the bar draws the icon and where the text
 * then starts: the bar is printed (WM_PRINTCLIENT) into a bitmap without
 * the icon, with it, with it and a text, and with the text alone, and
 * the box of the pixels each step changed is printed. Icons 16, 24 and
 * 32 square (red inside a blue edge, so a scaled one shows), parts with
 * 0, SBT_NOBORDERS, SBT_POPOUT and SBT_OWNERDRAW (with the parent's
 * WM_DRAWITEM rcItem), a text at the left, after a tab and after two,
 * with and without SBARS_SIZEGRIP, simple mode, the bar's own font and
 * DejaVu Sans 16 (added from the repository's fonts), themed and with
 * SetWindowTheme(L"", L"") in version 6. Then the bar's height with a
 * 32 icon, SB_GETRECT, SB_GETTEXTLENGTH and when a text counts as cut
 * off (the parent asked TTN_GETDISPINFOW) as the part grows, without an
 * icon and with each.
 *
 *   cl /nologo /W3 sb1291.c user32.lib gdi32.lib comctl32.lib uxtheme.lib
 *   cl /nologo /W3 /DTB_V6 /Fesb1291v6.exe sb1291.c user32.lib gdi32.lib comctl32.lib uxtheme.lib
 *
 * Run from scripts/windows-oracle (the fonts are ..\..\fonts). Without
 * TB_V6 no manifest: comctl32 version 5. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <uxtheme.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef TB_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static HWND top, bar;
static HICON icons[3];
static const int sizes[3] = {16, 24, 32};
static char notes[2048];

static void note(const char *format, ...) {
    va_list args;
    va_start(args, format);
    size_t used = strlen(notes);
    vsnprintf(notes + used, sizeof notes - used, format, args);
    va_end(args);
}

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_DRAWITEM) {
        DRAWITEMSTRUCT *d = (DRAWITEMSTRUCT *)lp;
        note(" WM_DRAWITEM(id %u, item %u, rcItem (%d, %d, %d, %d), data %s)", (unsigned)d->CtlID, d->itemID, (int)d->rcItem.left, (int)d->rcItem.top,
             (int)d->rcItem.right, (int)d->rcItem.bottom, d->itemData ? "given" : "0");
        return TRUE;
    }
    if (msg == WM_NOTIFY) {
        NMHDR *h = (NMHDR *)lp;
        if ((int)h->code == (int)TTN_GETDISPINFOW)
            note(" asked");
        return 0;
    }
    if (msg == WM_SIZE && bar)
        SendMessageW(bar, WM_SIZE, wp, lp);
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static DWORD WINAPI watchdog(LPVOID arg) {
    (void)arg;
    Sleep(240000);
    printf("watchdog\n");
    fflush(stdout);
    ExitProcess(3);
}

static LONG WINAPI crashed(EXCEPTION_POINTERS *e) {
    void *pc = e->ExceptionRecord->ExceptionAddress;
    HMODULE module = 0;
    char name[MAX_PATH] = "?";
    GetModuleHandleExA(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, (LPCSTR)pc, &module);
    if (module)
        GetModuleFileNameA(module, name, MAX_PATH);
    printf("\ncrashed: %lx at %s+%llx\n", (unsigned long)e->ExceptionRecord->ExceptionCode, strrchr(name, '\\') ? strrchr(name, '\\') + 1 : name,
           (unsigned long long)((char *)pc - (char *)module));
    ExitProcess(4);
}

/* A square icon: red inside, its edge blue, opaque. */
static HICON make_icon(int size) {
    BITMAPINFO bi;
    memset(&bi, 0, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = size;
    bi.bmiHeader.biHeight = -size;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    DWORD *bits = 0;
    HDC dc = GetDC(0);
    HBITMAP colour = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, 0, 0);
    ReleaseDC(0, dc);
    for (int y = 0; y < size; y++)
        for (int x = 0; x < size; x++)
            bits[y * size + x] = (x == 0 || y == 0 || x == size - 1 || y == size - 1) ? 0xFF0000FF : 0xFFFF0000;
    BYTE *zeros = calloc(size * size, 1);
    HBITMAP mask = CreateBitmap(size, size, 1, 1, zeros);
    ICONINFO ii = {TRUE, 0, 0, mask, colour};
    HICON icon = CreateIconIndirect(&ii);
    DeleteObject(colour);
    DeleteObject(mask);
    free(zeros);
    return icon;
}

static const char *icon_name(LRESULT h) {
    if (!h) return "0";
    for (int i = 0; i < 3; i++)
        if ((HICON)h == icons[i])
            return i == 0 ? "icon16" : i == 1 ? "icon24" : "icon32";
    return "other";
}

/* The DC's background colour WM_PRINTCLIENT is given (CLR_INVALID: as
 * made), and whether the bar is copied from the screen instead. */
static COLORREF print_bk = CLR_INVALID;
static int from_screen;

/* The bar's client printed into a 32-bit bitmap; the caller frees it. */
static DWORD *capture(int *w, int *h) {
    RECT cr;
    GetClientRect(bar, &cr);
    *w = cr.right;
    *h = cr.bottom;
    BITMAPINFO bi;
    memset(&bi, 0, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = cr.right;
    bi.bmiHeader.biHeight = -cr.bottom;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    DWORD *bits = 0;
    HDC dc = CreateCompatibleDC(0);
    HBITMAP bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, 0, 0);
    HGDIOBJ old = SelectObject(dc, bmp);
    FillRect(dc, &cr, (HBRUSH)GetStockObject(WHITE_BRUSH));
    notes[0] = 0;
    if (print_bk != CLR_INVALID)
        SetBkColor(dc, print_bk);
    if (from_screen) {
        RedrawWindow(bar, 0, 0, RDW_INVALIDATE | RDW_ERASE | RDW_UPDATENOW);
        GdiFlush();
        Sleep(100);
        HDC screen = GetDC(bar);
        BitBlt(dc, 0, 0, cr.right, cr.bottom, screen, 0, 0, SRCCOPY);
        ReleaseDC(bar, screen);
    } else {
        SendMessageW(bar, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT | PRF_ERASEBKGND);
    }
    GdiFlush();
    DWORD *copy = malloc(cr.right * cr.bottom * 4);
    for (int i = 0; i < cr.right * cr.bottom; i++)
        copy[i] = bits[i] & 0xFFFFFF;
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    return copy;
}

/* The box of the pixels that differ between a and b, into out. */
static void diff(char *out, size_t size, const DWORD *a, const DWORD *b, int w, int h, const DWORD *colours_of) {
    int l = w, t = h, r = -1, btm = -1, n = 0;
    for (int y = 0; y < h; y++)
        for (int x = 0; x < w; x++)
            if (a[y * w + x] != b[y * w + x]) {
                n++;
                if (x < l) l = x;
                if (x > r) r = x;
                if (y < t) t = y;
                if (y > btm) btm = y;
            }
    if (!n) {
        snprintf(out, size, "none");
        return;
    }
    int at = snprintf(out, size, "(%d, %d, %d, %d) %d", l, t, r + 1, btm + 1, n);
    if (colours_of) {
        /* The colours along the box's middle row, run-length. */
        int y = (t + btm) / 2;
        at += snprintf(out + at, size - at, " row %d:", y);
        DWORD last = 0xFFFFFFFF;
        int run = 0;
        for (int x = l; x <= r + 1 && at < (int)size - 24; x++) {
            DWORD c = x <= r ? colours_of[y * w + x] : 0xFFFFFFFE;
            if (c != last && run) {
                at += snprintf(out + at, size - at, " %06lx*%d", (unsigned long)last, run);
                run = 0;
            }
            last = c;
            run++;
        }
    }
}

static int icon_colour(DWORD c) { return c == 0x0000FF || c == 0xFF0000; }

/* The box of the icon's own colours in a capture. */
static void icon_box(char *out, size_t size, const DWORD *a, int w, int h) {
    int l = w, t = h, r = -1, b = -1;
    for (int y = 0; y < h; y++)
        for (int x = 0; x < w; x++)
            if (icon_colour(a[y * w + x])) {
                if (x < l) l = x;
                if (x > r) r = x;
                if (y < t) t = y;
                if (y > b) b = y;
            }
    if (r < 0)
        snprintf(out, size, "none");
    else
        snprintf(out, size, "(%d, %d, %d, %d)", l, t, r + 1, b + 1);
}

/* The box of the text's ink: what differs from `none` that is not the
 * icon's colours nor white. */
static void ink_box(char *out, size_t size, const DWORD *both, const DWORD *none, int w, int h) {
    int l = w, t = h, r = -1, b = -1;
    for (int y = 0; y < h; y++)
        for (int x = 0; x < w; x++) {
            DWORD c = both[y * w + x];
            if (c != none[y * w + x] && !icon_colour(c) && c != 0xFFFFFF) {
                if (x < l) l = x;
                if (x > r) r = x;
                if (y < t) t = y;
                if (y > b) b = y;
            }
        }
    if (r < 0)
        snprintf(out, size, "none");
    else
        snprintf(out, size, "(%d, %d, %d, %d)", l, t, r + 1, b + 1);
}

/* The colours along row y from x0 to x1 (or column x from y0 to y1),
 * run-length. */
static void runs(const char *what, const DWORD *a, int w, int x0, int y0, int dx, int dy, int n) {
    printf("      %s:", what);
    DWORD last = 0xFFFFFFFF;
    int run = 0, start = 0;
    for (int i = 0; i <= n; i++) {
        DWORD c = i < n ? a[(y0 + i * dy) * w + x0 + i * dx] : 0xFFFFFFFE;
        if (c != last && run) {
            printf(" %d:%06lx*%d", start, (unsigned long)last, run);
            run = 0;
        }
        if (!run)
            start = dx ? x0 + i : y0 + i;
        last = c;
        run++;
    }
    printf("\n");
}

static int dump;

static void wide_text(char *out, size_t size, const WCHAR *text) {
    size_t at = 0;
    out[0] = 0;
    for (int i = 0; text[i] && at + 8 < size; i++)
        at += snprintf(out + at, size - at, text[i] < 0x80 ? "%c" : "\\u%04x", text[i]);
}

static void rect_of(int part, char *out, size_t size) {
    RECT r;
    LRESULT ok = SendMessageW(bar, SB_GETRECT, part, (LPARAM)&r);
    snprintf(out, size, "%d (%d, %d, %d, %d)", (int)ok, (int)r.left, (int)r.top, (int)r.right, (int)r.bottom);
}

/* One part's icon and text: the boxes of the icon (no text), the text
 * with the icon there, the text alone. */
static void one(const char *label, int part, int flags, const WCHAR *text, int icon) {
    int w, h;
    char rect[64], before[64], ib[512], tb[160], ab[160], ownerdraw[512] = "";
    WPARAM where = part == -1 ? SB_SIMPLEID : part;
    rect_of(part == -1 ? 0 : part, before, sizeof before);
    SendMessageW(bar, SB_SETICON, part, 0);
    SendMessageW(bar, SB_SETTEXTW, where | flags, (LPARAM)L"");
    DWORD *none = capture(&w, &h);
    SendMessageW(bar, SB_SETICON, part, (LPARAM)icons[icon]);
    DWORD *with_icon = capture(&w, &h);
    SendMessageW(bar, SB_SETTEXTW, where | flags, (LPARAM)text);
    DWORD *both = capture(&w, &h);
    snprintf(ownerdraw, sizeof ownerdraw, "%s", notes);
    rect_of(part == -1 ? 0 : part, rect, sizeof rect);
    LRESULT length = SendMessageW(bar, SB_GETTEXTLENGTHW, part == -1 ? 0 : part, 0);
    SendMessageW(bar, SB_SETICON, part, 0);
    DWORD *alone = capture(&w, &h);
    diff(ib, sizeof ib, none, with_icon, w, h, with_icon);
    diff(tb, sizeof tb, with_icon, both, w, h, 0);
    diff(ab, sizeof ab, none, alone, w, h, 0);
    char at1[64], at2[64], ink[64];
    icon_box(at1, sizeof at1, with_icon, w, h);
    icon_box(at2, sizeof at2, both, w, h);
    ink_box(ink, sizeof ink, both, none, w, h);
    printf("  %s, part %d, flags %x, icon %d, text \"%s\": client %d x %d; SB_GETRECT %s, with icon and text %s; SB_GETTEXTLENGTHW %x;"
           " icon %s; text with the icon %s; text alone %s; icon's colours %s, with the text %s; ink with the icon %s;%s\n",
           label, part, flags, sizes[icon], text[0] == L'\t' ? (text[1] == L'\t' ? "\\t\\tRight" : "\\tCentred") : "Text", w, h, before, rect,
           (unsigned)length, ib, tb, ab, at1, at2, ink, ownerdraw);
    if (dump) {
        RECT r;
        SendMessageW(bar, SB_GETRECT, part == -1 ? 0 : part, (LPARAM)&r);
        if (part == -1)
            r.left = 0, r.right = w;
        int mid = h / 2, x = r.left + 2 + sizes[icon] / 2;
        runs("row, none", none, w, r.left, mid, 1, 0, r.right - r.left);
        runs("row, icon", with_icon, w, r.left, mid, 1, 0, r.right - r.left);
        runs("row, both", both, w, r.left, mid, 1, 0, r.right - r.left);
        runs("column, none", none, w, x, 0, 0, 1, h);
        runs("column, icon", with_icon, w, x, 0, 0, 1, h);
        runs("column at left + 1, icon", with_icon, w, r.left + 1, 0, 0, 1, h);
        runs("column at left + icon + 4, icon", with_icon, w, r.left + 4 + sizes[icon], 0, 0, 1, h);
    }
    SendMessageW(bar, SB_SETTEXTW, where | flags, (LPARAM)L"");
    free(none);
    free(with_icon);
    free(both);
    free(alone);
    fflush(stdout);
}

static HWND make_bar(DWORD style) {
    if (bar)
        DestroyWindow(bar);
    bar = 0;
    HWND b = CreateWindowExW(0, STATUSCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | style, 0, 0, 0, 0, top, (HMENU)103, 0, 0);
    bar = b;
    int edges[3] = {200, 400, -1};
    SendMessageW(bar, SB_SETPARTS, 3, (LPARAM)edges);
    return b;
}

static void bar_height(const char *when) {
    RECT r;
    GetWindowRect(bar, &r);
    printf("  %s: bar %d high\n", when, (int)(r.bottom - r.top));
}

static const WCHAR *texts[3] = {L"Text", L"\tCentred", L"\t\tRight"};

/* Every case in one bar's look. */
static void suite(const char *look, HFONT dejavu) {
    char label[128];
    for (int grip = 1; grip >= 0; grip--) {
        make_bar(grip ? SBARS_SIZEGRIP : 0);
        if (!strcmp(look, "theme off"))
            printf("  SetWindowTheme -> %lx\n", (unsigned long)SetWindowTheme(bar, L"", L""));
        bar_height(grip ? "made with SBARS_SIZEGRIP" : "made without SBARS_SIZEGRIP");
        snprintf(label, sizeof label, "%s, %s", look, grip ? "grip" : "no grip");
        if (grip) {
            static const int flags[4] = {0, SBT_NOBORDERS, SBT_POPOUT, SBT_OWNERDRAW};
            for (int f = 0; f < 4; f++)
                for (int t = 0; t < 3; t++) {
                    dump = f == 0 && t == 0;
                    one(label, 1, flags[f], texts[t], 0);
                }
            for (int i = 1; i < 3; i++)
                for (int t = 0; t < 3; t++) {
                    dump = 0;
                    one(label, 1, 0, texts[t], i);
                }
            dump = 0;
            one(label, 0, 0, texts[0], 0);
            /* The DC's background green, and the bar copied from the
             * screen. */
            print_bk = RGB(0, 255, 0);
            snprintf(label, sizeof label, "%s, grip, the DC's background green", look);
            dump = 1;
            one(label, 1, 0, texts[0], 0);
            print_bk = CLR_INVALID;
            from_screen = 1;
            snprintf(label, sizeof label, "%s, grip, from the screen", look);
            one(label, 1, 0, texts[0], 0);
            from_screen = 0;
            dump = 0;
            snprintf(label, sizeof label, "%s, %s", look, "grip");
        }
        one(label, 2, 0, texts[0], 0);
        one(label, 2, 0, texts[2], 0);
        one(label, 2, 0, texts[2], 2);
        SendMessageW(bar, SB_SIMPLE, TRUE, 0);
        snprintf(label, sizeof label, "%s, %s, simple", look, grip ? "grip" : "no grip");
        dump = 0;
        one(label, -1, 0, texts[0], 0);
        dump = 0;
        one(label, -1, 0, texts[2], 2);
        SendMessageW(bar, SB_SETTEXTW, 1, (LPARAM)L"One");
        SendMessageW(bar, SB_SETTEXTW, SB_SIMPLEID, (LPARAM)L"Simple");
        printf("  simple, parts' texts \"\" and \"One\", simple \"Simple\": SB_GETTEXTLENGTHW 0 %x, 1 %x, 255 %x\n",
               (unsigned)SendMessageW(bar, SB_GETTEXTLENGTHW, 0, 0), (unsigned)SendMessageW(bar, SB_GETTEXTLENGTHW, 1, 0),
               (unsigned)SendMessageW(bar, SB_GETTEXTLENGTHW, 255, 0));
        for (int part = 0; part < 2; part++) {
            WCHAR got[32];
            char shown[64];
            got[0] = 0;
            LRESULT r = SendMessageW(bar, SB_GETTEXTW, part, (LPARAM)got);
            wide_text(shown, sizeof shown, got);
            printf("  simple: SB_GETTEXTW %d -> %x \"%s\"\n", part, (unsigned)r, shown);
        }
        SendMessageW(bar, SB_SIMPLE, FALSE, 0);
        printf("  not simple: SB_GETTEXTLENGTHW 0 %x, 1 %x, 255 %x\n", (unsigned)SendMessageW(bar, SB_GETTEXTLENGTHW, 0, 0),
               (unsigned)SendMessageW(bar, SB_GETTEXTLENGTHW, 1, 0), (unsigned)SendMessageW(bar, SB_GETTEXTLENGTHW, 255, 0));
        SendMessageW(bar, SB_SETTEXTW, 1, (LPARAM)L"");
    }
    if (dejavu) {
        make_bar(SBARS_SIZEGRIP);
        if (!strcmp(look, "theme off"))
            SetWindowTheme(bar, L"", L"");
        SendMessageW(bar, WM_SETFONT, (WPARAM)dejavu, TRUE);
        SendMessageW(bar, WM_SIZE, 0, 0);
        bar_height("DejaVu Sans 16");
        snprintf(label, sizeof label, "%s, DejaVu Sans 16", look);
        for (int i = 0; i < 3; i++)
            one(label, 1, 0, texts[0], i);
        one(label, 1, 0, texts[2], 0);
    }
    /* The height with a 32 icon. */
    make_bar(SBARS_SIZEGRIP);
    if (!strcmp(look, "theme off"))
        SetWindowTheme(bar, L"", L"");
    bar_height("before SB_SETICON 32");
    SendMessageW(bar, SB_SETICON, 0, (LPARAM)icons[2]);
    SendMessageW(bar, WM_SIZE, 0, 0);
    bar_height("SB_SETICON 0 32, WM_SIZE");
    SendMessageW(bar, SB_SIMPLE, TRUE, 0);
    SendMessageW(bar, SB_SETICON, -1, (LPARAM)icons[2]);
    SendMessageW(bar, WM_SIZE, 0, 0);
    bar_height("simple, SB_SETICON -1 32, WM_SIZE");
    SendMessageW(bar, SB_SIMPLE, FALSE, 0);
    fflush(stdout);
}

static void geticon(const char *when, const int *parts, int n) {
    printf("  %s:", when);
    for (int i = 0; i < n; i++)
        printf(" %d %s", parts[i], icon_name(SendMessageW(bar, SB_GETICON, parts[i], 0)));
    printf("\n");
}

/* Whether part 0's text is cut off (the parent asked) at each width. */
static void cut_sweep(const WCHAR *text) {
    SIZE size;
    HDC dc = GetDC(bar);
    HGDIOBJ old = SelectObject(dc, (HFONT)SendMessageW(bar, WM_GETFONT, 0, 0));
    GetTextExtentPoint32W(dc, text, lstrlenW(text), &size);
    RECT calc = {0, 0, 1000, 100};
    DrawTextW(dc, text, -1, &calc, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
    SelectObject(dc, old);
    ReleaseDC(bar, dc);
    printf("  cut off: the text is %d wide (DrawText %d)\n", (int)size.cx, (int)calc.right);
    for (int icon = -1; icon < 3; icon++) {
        SendMessageW(bar, SB_SETICON, 0, icon < 0 ? 0 : (LPARAM)icons[icon]);
        printf("    icon %d: cut at part widths", icon < 0 ? 0 : sizes[icon]);
        int last = -1;
        for (int width = size.cx - 4; width <= size.cx + 48; width++) {
            int edges[2] = {width, -1};
            SendMessageW(bar, SB_SETPARTS, 2, (LPARAM)edges);
            SendMessageW(bar, SB_SETTEXTW, 0, (LPARAM)text);
            UpdateWindow(bar);
            NMTTDISPINFOW d;
            memset(&d, 0, sizeof d);
            d.hdr.hwndFrom = bar;
            d.hdr.idFrom = 0;
            d.hdr.code = TTN_GETDISPINFOW;
            d.uFlags = 0x40;
            d.lpszText = d.szText;
            notes[0] = 0;
            SendMessageW(bar, WM_NOTIFY, 0, (LPARAM)&d);
            int cut = strstr(notes, "asked") != 0;
            if (cut != last)
                printf(" %d: %s", width, cut ? "cut" : "fits");
            last = cut;
        }
        printf("\n");
    }
    SendMessageW(bar, SB_SETICON, 0, 0);
    fflush(stdout);
}

int wmain(void) {
    setvbuf(stdout, 0, _IONBF, 0);
    SetUnhandledExceptionFilter(crashed);
    CloseHandle(CreateThread(0, 0, watchdog, 0, 0, 0));
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_BAR_CLASSES};
    InitCommonControlsEx(&icc);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.lpszClassName = L"Sb1291";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"Sb1291", L"Sb1291", WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 800, 300, 0, 0, 0, 0);
    int v6 = GetProcAddress(GetModuleHandleW(L"comctl32.dll"), "TaskDialog") != 0;
    printf("sb1291: comctl32 %s, SM_CXSMICON %d, SM_CYSMICON %d, SM_CXICON %d\n", v6 ? "6" : "5", GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON),
           GetSystemMetrics(SM_CXICON));
    for (int i = 0; i < 3; i++)
        icons[i] = make_icon(sizes[i]);
    HFONT dejavu = 0;
    if (AddFontResourceExA("..\\..\\fonts\\DejaVuSans.ttf", FR_PRIVATE, 0))
        dejavu = CreateFontW(-16, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"DejaVu Sans");
    printf("DejaVu Sans: %s\n", dejavu ? "added" : "not added");

    /* SB_GETICON. */
    printf("SB_GETICON:\n");
    make_bar(SBARS_SIZEGRIP | SBARS_TOOLTIPS);
    int four[4] = {100, 200, 300, -1};
    SendMessageW(bar, SB_SETPARTS, 4, (LPARAM)four);
    int all[8] = {0, 1, 2, 3, 4, 5, -1, 255};
    geticon("made, 4 parts", all, 8);
    printf("  SB_SETICON 0 icon16 -> %d\n", (int)SendMessageW(bar, SB_SETICON, 0, (LPARAM)icons[0]));
    printf("  SB_SETICON 2 icon32 -> %d\n", (int)SendMessageW(bar, SB_SETICON, 2, (LPARAM)icons[2]));
    printf("  SB_SETICON 5 icon16 (no such part) -> %d\n", (int)SendMessageW(bar, SB_SETICON, 5, (LPARAM)icons[0]));
    printf("  SB_SETICON 255 icon24 -> %d\n", (int)SendMessageW(bar, SB_SETICON, 255, (LPARAM)icons[1]));
    geticon("after SB_SETICON 0, 2, 5, 255", all, 8);
    printf("  SB_SETICON -1 icon24 (not simple) -> %d\n", (int)SendMessageW(bar, SB_SETICON, -1, (LPARAM)icons[1]));
    geticon("after SB_SETICON -1", all, 8);
    SendMessageW(bar, SB_SIMPLE, TRUE, 0);
    geticon("SB_SIMPLE TRUE", all, 8);
    printf("  SB_SETICON -1 icon32 (simple) -> %d\n", (int)SendMessageW(bar, SB_SETICON, -1, (LPARAM)icons[2]));
    printf("  SB_SETICON 1 icon16 (simple) -> %d\n", (int)SendMessageW(bar, SB_SETICON, 1, (LPARAM)icons[0]));
    geticon("after SB_SETICON -1, 1 in simple mode", all, 8);
    SendMessageW(bar, SB_SIMPLE, FALSE, 0);
    geticon("SB_SIMPLE FALSE", all, 8);
    int two[2] = {200, -1};
    printf("  SB_SETPARTS 2 -> %d\n", (int)SendMessageW(bar, SB_SETPARTS, 2, (LPARAM)two));
    geticon("SB_SETPARTS 200, -1", all, 8);
    SendMessageW(bar, SB_SETPARTS, 4, (LPARAM)four);
    geticon("SB_SETPARTS 4 again", all, 8);
    printf("  SB_SETICON 0 NULL -> %d\n", (int)SendMessageW(bar, SB_SETICON, 0, 0));
    printf("  SB_SETICON -1 NULL -> %d\n", (int)SendMessageW(bar, SB_SETICON, -1, 0));
    geticon("after SB_SETICON 0 NULL, -1 NULL", all, 8);
    printf("  SB_SETICON 1 icon16 again -> %d, again -> %d\n", (int)SendMessageW(bar, SB_SETICON, 1, (LPARAM)icons[0]),
           (int)SendMessageW(bar, SB_SETICON, 1, (LPARAM)icons[0]));
    geticon("after", all, 8);
    cut_sweep(L"Twelve chars here");
    cut_sweep(L"Measured, none kerned");
    if (v6) {
        printf("  theme off:\n");
        SetWindowTheme(bar, L"", L"");
        cut_sweep(L"Twelve chars here");
        cut_sweep(L"Measured, none kerned");
    }
    fflush(stdout);

    printf("drawing:\n");
    suite(v6 ? "themed" : "classic", dejavu);
    if (v6) {
        printf("drawing, theme off:\n");
        suite("theme off", dejavu);
    }
    DestroyWindow(bar);
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
