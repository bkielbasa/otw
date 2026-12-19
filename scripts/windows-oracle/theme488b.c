/* The rest of the visual style as programs see it, for #1046, #488, #1047
 * and #1051:
 *
 *   cl /nologo /W3 theme488b.c uxtheme.lib user32.lib gdi32.lib dwmapi.lib
 *   theme488b.exe > out\theme488b.txt
 *
 * Part "settheme" (#1046): SetWindowTheme's answer and the messages a
 * window (and its child) get for each kind of call: a sub-application, the
 * same again, NULL and empty names, a sub-id list, a child, NULL and a
 * destroyed window; GetWindowTheme before and after, and which variant a
 * window's OpenThemeData then opens.
 * Part "props" (#488): every property id (1..7999) GetThemeString,
 * GetThemeFilename, GetThemePosition, GetThemeRect, GetThemeIntList,
 * GetThemeBitmap and GetThemeStream answer for each part of the classes,
 * GetThemeSysString/SysInt, and what they fail with.
 * Part "composition": IsCompositionActive.
 * Part "buffered" (#488): BeginBufferedPaint/EndBufferedPaint on a 32-bit
 * DIB target: the buffer's DC, origin, bitmap, first contents, what is
 * copied on End, clipping, BPPF_ERASE/NOCLIP, the paint bits, clear, alpha.
 * Part "textex" (#488): DrawThemeTextEx's options: the rectangle
 * DTT_CALCRECT gives, and the ink, its box and its alpha for each option.
 * Part "subapps" (#1047): for sub-application names x classes, whether
 * the parts (sizes, margins, fonts, colours, and the colours a drawn part
 * shows at its centre and edges) differ from the base class's.
 * Part "hc" (#1051): IsThemeActive, IsAppThemed, OpenThemeData,
 * GetThemeSysColor, GetThemeColor and a themed button's pixels before,
 * with and after high contrast, and the messages a window gets. */
#define UNICODE
#define _UNICODE
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <dwmapi.h>
#include <stdio.h>
#include <string.h>
#include <uxtheme.h>
#include <vssym32.h>

#pragma comment(linker, "\"/manifestdependency:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")

static const char *phase = "start";
static int logging = 0;

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (logging) {
        switch (msg) {
        case WM_SETTINGCHANGE:
            printf("  [%s] %p WM_SETTINGCHANGE wp=%#Ix lp=\"%ls\"\n", phase, (void *)hwnd, wp, lp ? (wchar_t *)lp : L"(null)");
            break;
        case WM_GETICON:
        case WM_NCHITTEST:
        case WM_SETCURSOR:
        case WM_MOUSEMOVE:
        case WM_GETMINMAXINFO:
        case WM_GETOBJECT:
            break;
        default:
            printf("  [%s] %p msg %#x wp=%#Ix lp=%#Ix\n", phase, (void *)hwnd, msg, wp, lp);
        }
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void pump(DWORD ms) {
    DWORD end = GetTickCount() + ms;
    do {
        MsgWaitForMultipleObjects(0, NULL, FALSE, 20, QS_ALLINPUT);
        MSG m;
        while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    } while ((LONG)(end - GetTickCount()) > 0);
}

/* Bit k set: IsThemePartDefined(theme, k, 0), parts 0..15. */
static unsigned defined_parts(HTHEME theme) {
    unsigned bits = 0;
    for (int k = 0; k < 16; k++)
        if (theme && IsThemePartDefined(theme, k, 0))
            bits |= 1u << k;
    return bits;
}

/* ── settheme (#1046) ── */

static void set_theme(const char *what, HWND hwnd, const wchar_t *sub, const wchar_t *ids) {
    char label[160];
    _snprintf(label, sizeof label, "%s (%s%ls%s, %s%ls%s)", what, sub ? "\"" : "", sub ? sub : L"NULL", sub ? "\"" : "", ids ? "\"" : "",
              ids ? ids : L"NULL", ids ? "\"" : "");
    phase = label;
    HTHEME before = GetWindowTheme(hwnd);
    logging = 1;
    HRESULT hr = SetWindowTheme(hwnd, sub, ids);
    printf("SetWindowTheme %s = %#lx\n", label, (unsigned long)hr);
    phase = "posted";
    pump(150);
    logging = 0;
    HTHEME after = GetWindowTheme(hwnd);
    HTHEME tree = OpenThemeData(hwnd, L"TreeView");
    HTHEME button = OpenThemeData(hwnd, L"Button");
    printf("  window theme before=%d after=%d; TreeView opens=%d parts=%#x; Button opens=%d parts=%#x; GetWindowTheme now=%d\n",
           before != NULL, after != NULL, tree != NULL, defined_parts(tree), button != NULL, defined_parts(button),
           GetWindowTheme(hwnd) == button && button);
    if (tree)
        CloseThemeData(tree);
    if (button)
        CloseThemeData(button);
}

static void settheme(void) {
    printf("== settheme\n");
    HWND top = CreateWindowW(L"Theme488b", L"top", WS_OVERLAPPEDWINDOW, 0, 0, 300, 200, NULL, NULL, NULL, NULL);
    HWND child = CreateWindowW(L"Theme488b", L"child", WS_CHILD | WS_VISIBLE, 0, 0, 50, 50, top, NULL, NULL, NULL);
    HWND grandchild = CreateWindowW(L"Theme488b", L"grandchild", WS_CHILD | WS_VISIBLE, 0, 0, 20, 20, child, NULL, NULL, NULL);
    HWND gone = CreateWindowW(L"Theme488b", L"gone", WS_OVERLAPPEDWINDOW, 0, 0, 30, 20, NULL, NULL, NULL, NULL);
    DestroyWindow(gone);
    printf("top %p child %p grandchild %p\n", (void *)top, (void *)child, (void *)grandchild);
    pump(200);
    {
        HTHEME base = OpenThemeData(NULL, L"TreeView"), explorer = OpenThemeData(NULL, L"Explorer::TreeView");
        printf("no window: TreeView parts=%#x Explorer::TreeView parts=%#x\n", defined_parts(base), defined_parts(explorer));
        CloseThemeData(base);
        CloseThemeData(explorer);
    }
    /* A window that opened a theme first. */
    HTHEME opened = OpenThemeData(top, L"Button");
    printf("opened Button on top: %d, GetWindowTheme same=%d\n", opened != NULL, GetWindowTheme(top) == opened);
    set_theme("top", top, L"Explorer", NULL);
    set_theme("top again", top, L"Explorer", NULL);
    set_theme("top", top, L"DarkMode_Explorer", NULL);
    set_theme("top", top, NULL, NULL);
    set_theme("top", top, L"", L"");
    set_theme("top again", top, L"", L"");
    set_theme("top", top, NULL, NULL);
    set_theme("top", top, L"", NULL);
    set_theme("top", top, NULL, L"");
    set_theme("top", top, NULL, L"TreeView");
    set_theme("top", top, L"Explorer", L"TreeView;ListView");
    set_theme("top", top, L"NoSuchApp", NULL);
    set_theme("top", top, NULL, NULL);
    set_theme("child", child, L"Explorer", NULL);
    set_theme("child", child, L"", L"");
    set_theme("child", child, NULL, NULL);
    set_theme("null", NULL, L"Explorer", NULL);
    set_theme("destroyed", gone, L"Explorer", NULL);
    set_theme("desktop", GetDesktopWindow(), L"Explorer", NULL);
    if (opened)
        CloseThemeData(opened);
    DestroyWindow(top);
    pump(50);
}

/* ── props (#488) ── */

static const char *PROP_CLASSES[] = {"BUTTON", "EDIT", "SCROLLBAR", "TAB", "PROGRESS", "TOOLBAR", "REBAR", "HEADER", "LISTVIEW",
                                     "TREEVIEW", "COMBOBOX", "STATUS", "SPIN", "TRACKBAR", "WINDOW", "TOOLTIP", "LISTBOX", "MENU",
                                     "TEXTSTYLE", "TASKDIALOG", "LINK", "MONTHCAL", "DATEPICKER", "NAVIGATION", "GLOBALS"};

static HINSTANCE style_module;

/* One function's failures in a class: the HRESULTs and how many ids. */
struct fails {
    HRESULT hr[8];
    int count[8];
    int n;
};

static void fail(struct fails *f, HRESULT hr) {
    for (int k = 0; k < f->n; k++)
        if (f->hr[k] == hr) {
            f->count[k]++;
            return;
        }
    if (f->n < 8) {
        f->hr[f->n] = hr;
        f->count[f->n++] = 1;
    }
}

static void print_fails(const char *cls, const char *fn, struct fails *f) {
    printf("fails %s %s:", cls, fn);
    for (int k = 0; k < f->n; k++)
        printf(" %08lX x%d", (unsigned long)f->hr[k], f->count[k]);
    printf("\n");
}

static void props(void) {
    printf("== props\n");
    wchar_t file[MAX_PATH] = L"";
    HRESULT hr = GetCurrentThemeName(file, MAX_PATH, NULL, 0, NULL, 0);
    style_module = LoadLibraryExW(file, NULL, LOAD_LIBRARY_AS_DATAFILE);
    printf("theme hr=%#lx module=%d\n", (unsigned long)hr, style_module != NULL);
    /* NULL handles. */
    {
        wchar_t s[64];
        POINT p;
        RECT r;
        INTLIST l;
        HBITMAP b;
        void *v;
        DWORD cb;
        printf("null handle: string %08lX filename %08lX position %08lX rect %08lX intlist %08lX bitmap %08lX stream %08lX\n",
               (unsigned long)GetThemeString(NULL, 1, 1, TMT_TEXT, s, 64), (unsigned long)GetThemeFilename(NULL, 1, 1, TMT_IMAGEFILE, s, 64),
               (unsigned long)GetThemePosition(NULL, 1, 1, TMT_OFFSET, &p), (unsigned long)GetThemeRect(NULL, 1, 1, TMT_DEFAULTPANESIZE, &r),
               (unsigned long)GetThemeIntList(NULL, 1, 1, TMT_TRANSITIONDURATIONS, &l),
               (unsigned long)GetThemeBitmap(NULL, 1, 1, TMT_DIBDATA, GBF_DIRECT, &b),
               (unsigned long)GetThemeStream(NULL, 1, 1, TMT_DISKSTREAM, &v, &cb, style_module));
    }
    for (size_t c = 0; c < sizeof PROP_CLASSES / sizeof *PROP_CLASSES; c++) {
        wchar_t name[64];
        MultiByteToWideChar(CP_ACP, 0, PROP_CLASSES[c], -1, name, 64);
        HTHEME theme = OpenThemeData(NULL, name);
        if (!theme) {
            printf("class %s open=0\n", PROP_CLASSES[c]);
            continue;
        }
        printf("class %s\n", PROP_CLASSES[c]);
        struct fails f[7] = {0};
        for (int part = 0; part <= 40; part++) {
            if (part && !IsThemePartDefined(theme, part, 0))
                continue;
            for (int state = 0; state <= 1; state++)
                for (int id = 1; id < 8000; id++) {
                    wchar_t s[300];
                    POINT p;
                    RECT r;
                    INTLIST l;
                    HBITMAP b;
                    void *v;
                    DWORD cb;
                    __try {
                        s[0] = 0;
                        hr = GetThemeString(theme, part, state, id, s, 300);
                        if (hr == S_OK)
                            printf("string %s %d %d %d \"%ls\"\n", PROP_CLASSES[c], part, state, id, s);
                        else if (!state)
                            fail(&f[0], hr);
                        s[0] = 0;
                        hr = GetThemeFilename(theme, part, state, id, s, 300);
                        if (hr == S_OK)
                            printf("filename %s %d %d %d \"%ls\"\n", PROP_CLASSES[c], part, state, id, s);
                        else if (!state)
                            fail(&f[1], hr);
                        hr = GetThemePosition(theme, part, state, id, &p);
                        if (hr == S_OK)
                            printf("position %s %d %d %d %ld,%ld\n", PROP_CLASSES[c], part, state, id, p.x, p.y);
                        else if (!state)
                            fail(&f[2], hr);
                        hr = GetThemeRect(theme, part, state, id, &r);
                        if (hr == S_OK)
                            printf("rect %s %d %d %d %ld,%ld,%ld,%ld\n", PROP_CLASSES[c], part, state, id, r.left, r.top, r.right, r.bottom);
                        else if (!state)
                            fail(&f[3], hr);
                        memset(&l, 0, sizeof l);
                        hr = GetThemeIntList(theme, part, state, id, &l);
                        if (hr == S_OK) {
                            printf("intlist %s %d %d %d n=%d", PROP_CLASSES[c], part, state, id, l.iValueCount);
                            for (int k = 0; k < l.iValueCount && k < 24; k++)
                                printf(" %d", l.iValues[k]);
                            printf("\n");
                        } else if (!state)
                            fail(&f[4], hr);
                        b = NULL;
                        hr = GetThemeBitmap(theme, part, state, id, GBF_DIRECT, &b);
                        if (hr == S_OK) {
                            BITMAP bm = {0};
                            GetObjectW(b, sizeof bm, &bm);
                            printf("bitmap %s %d %d %d %ldx%ld bpp=%d\n", PROP_CLASSES[c], part, state, id, bm.bmWidth, bm.bmHeight, bm.bmBitsPixel);
                        } else if (!state)
                            fail(&f[5], hr);
                        v = NULL;
                        cb = 0;
                        hr = GetThemeStream(theme, part, state, id, &v, &cb, style_module);
                        if (hr == S_OK)
                            printf("stream %s %d %d %d size=%lu\n", PROP_CLASSES[c], part, state, id, cb);
                        else if (!state)
                            fail(&f[6], hr);
                    } __except (EXCEPTION_EXECUTE_HANDLER) {
                        printf("exception %s %d %d %d %#lx\n", PROP_CLASSES[c], part, state, id, GetExceptionCode());
                    }
                }
        }
        const char *fns[7] = {"string", "filename", "position", "rect", "intlist", "bitmap", "stream"};
        for (int k = 0; k < 7; k++)
            print_fails(PROP_CLASSES[c], fns[k], &f[k]);
        if (c == 0) {
            struct fails sf[2] = {0};
            for (int id = 1; id < 8000; id++) {
                wchar_t s[300];
                int n = 0;
                s[0] = 0;
                hr = GetThemeSysString(theme, id, s, 300);
                if (hr == S_OK)
                    printf("sysstring %d \"%ls\"\n", id, s);
                else
                    fail(&sf[0], hr);
                hr = GetThemeSysInt(theme, id, &n);
                if (hr == S_OK)
                    printf("sysint %d %d\n", id, n);
                else
                    fail(&sf[1], hr);
            }
            print_fails("sys", "string", &sf[0]);
            print_fails("sys", "int", &sf[1]);
        }
        CloseThemeData(theme);
    }
    fflush(stdout);
}

/* ── buffered painting (#488) ── */

static HDC target_dc;
static DWORD *target_bits;
#define TW 200
#define TH 100

static void make_target(void) {
    BITMAPINFO bi = {0};
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = TW;
    bi.bmiHeader.biHeight = -TH;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    target_dc = CreateCompatibleDC(NULL);
    HBITMAP bmp = CreateDIBSection(target_dc, &bi, DIB_RGB_COLORS, (void **)&target_bits, NULL, 0);
    SelectObject(target_dc, bmp);
}

static void fill_target(DWORD value) {
    GdiFlush();
    for (int k = 0; k < TW * TH; k++)
        target_bits[k] = value;
}

static DWORD tpx(int x, int y) {
    GdiFlush();
    return target_bits[y * TW + x];
}

static const char *FORMATS[] = {"COMPATIBLEBITMAP", "DIB", "TOPDOWNDIB", "TOPDOWNMONODIB"};

static void begin_case(const char *what, int format, DWORD flags, const RECT *excl, BOOL update, int clip) {
    fill_target(0x00112233);
    SaveDC(target_dc);
    if (clip)
        IntersectClipRect(target_dc, 0, 0, 50, 50);
    SetTextColor(target_dc, RGB(0, 0, 255));
    SetBkMode(target_dc, TRANSPARENT);
    SetViewportOrgEx(target_dc, 0, 0, NULL);
    RECT rc = {10, 20, 110, 70};
    BP_PAINTPARAMS params = {sizeof params, flags, excl, NULL};
    HDC mem = NULL;
    HPAINTBUFFER h = BeginBufferedPaint(target_dc, &rc, (BP_BUFFERFORMAT)format, flags || excl ? &params : NULL, &mem);
    printf("buffered %s %s flags=%#lx clip=%d: handle=%d mem=%d\n", what, FORMATS[format], flags, clip, h != NULL, mem != NULL);
    if (!h) {
        printf("  error %lu\n", GetLastError());
        RestoreDC(target_dc, -1);
        return;
    }
    RECT tr = {0};
    HRESULT hr = GetBufferedPaintTargetRect(h, &tr);
    printf("  target rect hr=%#lx %ld,%ld,%ld,%ld dc same=%d target dc same=%d\n", (unsigned long)hr, tr.left, tr.top, tr.right, tr.bottom,
           GetBufferedPaintDC(h) == mem, GetBufferedPaintTargetDC(h) == target_dc);
    RGBQUAD *bits = NULL;
    int row = 0;
    hr = GetBufferedPaintBits(h, &bits, &row);
    printf("  bits hr=%#lx row=%d", (unsigned long)hr, row);
    if (hr == S_OK && bits)
        printf(" first=%08lX", *(DWORD *)&bits[0]);
    printf("\n");
    POINT vp, wo;
    GetViewportOrgEx(mem, &vp);
    GetWindowOrgEx(mem, &wo);
    RECT box;
    int kind = GetClipBox(mem, &box);
    BITMAP bm = {0};
    GetObjectW(GetCurrentObject(mem, OBJ_BITMAP), sizeof bm, &bm);
    printf("  viewport %ld,%ld window %ld,%ld clip %d %ld,%ld,%ld,%ld bitmap %ldx%ld bpp=%d\n", vp.x, vp.y, wo.x, wo.y, kind, box.left,
           box.top, box.right, box.bottom, bm.bmWidth, bm.bmHeight, bm.bmBitsPixel);
    printf("  text color %#lx (target's %d) bk mode %d font same=%d brush same=%d\n", GetTextColor(mem), GetTextColor(mem) == RGB(0, 0, 255),
           GetBkMode(mem), GetCurrentObject(mem, OBJ_FONT) == GetCurrentObject(target_dc, OBJ_FONT),
           GetCurrentObject(mem, OBJ_BRUSH) == GetCurrentObject(target_dc, OBJ_BRUSH));
    printf("  first pixels %#lx %#lx %#lx\n", GetPixel(mem, 10, 20), GetPixel(mem, 60, 45), GetPixel(mem, 109, 69));
    HBRUSH red = CreateSolidBrush(RGB(255, 0, 0));
    RECT fill = {30, 30, 50, 50};
    FillRect(mem, &fill, red);
    SetPixelV(mem, 5, 5, RGB(0, 255, 0));
    SetPixelV(mem, 105, 65, RGB(0, 255, 0));
    DeleteObject(red);
    printf("  before end: target %08lX\n", tpx(35, 35));
    hr = EndBufferedPaint(h, update);
    printf("  end(%d) hr=%#lx target: drawn %08lX outside %08lX corner %08lX undrawn %08lX far %08lX clipped %08lX\n", update,
           (unsigned long)hr, tpx(35, 35), tpx(5, 5), tpx(105, 65), tpx(100, 60), tpx(150, 90), tpx(80, 40));
    RestoreDC(target_dc, -1);
}

static void buffered(void) {
    printf("== buffered\n");
    printf("BufferedPaintInit %#lx\n", (unsigned long)BufferedPaintInit());
    make_target();
    for (int f = 0; f < 4; f++)
        begin_case("plain", f, 0, NULL, TRUE, 0);
    begin_case("no update", 0, 0, NULL, FALSE, 0);
    begin_case("erase", 0, BPPF_ERASE, NULL, TRUE, 0);
    begin_case("erase", 2, BPPF_ERASE, NULL, TRUE, 0);
    begin_case("clipped", 0, 0, NULL, TRUE, 1);
    begin_case("noclip", 0, BPPF_NOCLIP, NULL, TRUE, 1);
    RECT excl = {40, 40, 60, 60};
    begin_case("exclude", 0, 0, &excl, TRUE, 0);
    /* Clear and alpha. */
    fill_target(0x00112233);
    RECT rc = {10, 20, 110, 70};
    HDC mem;
    HPAINTBUFFER h = BeginBufferedPaint(target_dc, &rc, BPBF_TOPDOWNDIB, NULL, &mem);
    RGBQUAD *bits;
    int row;
    if (h && GetBufferedPaintBits(h, &bits, &row) == S_OK) {
        PatBlt(mem, 10, 20, 100, 50, WHITENESS);
        printf("whiteness bits %08lX\n", *(DWORD *)&bits[0]);
        printf("clear hr=%#lx bits %08lX\n", (unsigned long)BufferedPaintClear(h, NULL), *(DWORD *)&bits[0]);
        PatBlt(mem, 10, 20, 100, 50, WHITENESS);
        RECT half = {10, 20, 60, 70};
        printf("setalpha hr=%#lx bits %08lX %08lX\n", (unsigned long)BufferedPaintSetAlpha(h, &half, 128), *(DWORD *)&bits[0],
               *(DWORD *)&bits[60]);
        EndBufferedPaint(h, TRUE);
        printf("after setalpha target %08lX %08lX\n", tpx(10, 20), tpx(70, 20));
    }
    /* Nested, empty, NULL. */
    HDC m1, m2;
    HPAINTBUFFER a = BeginBufferedPaint(target_dc, &rc, BPBF_COMPATIBLEBITMAP, NULL, &m1);
    HPAINTBUFFER b = BeginBufferedPaint(target_dc, &rc, BPBF_COMPATIBLEBITMAP, NULL, &m2);
    printf("nested: %d %d different=%d dcs different=%d\n", a != NULL, b != NULL, a != b, m1 != m2);
    printf("  end inner %#lx outer %#lx\n", (unsigned long)EndBufferedPaint(b, TRUE), (unsigned long)EndBufferedPaint(a, TRUE));
    RECT empty = {10, 10, 10, 10};
    HDC m3 = (HDC)1;
    SetLastError(0);
    HPAINTBUFFER e = BeginBufferedPaint(target_dc, &empty, BPBF_COMPATIBLEBITMAP, NULL, &m3);
    printf("empty rect: handle=%d mem=%p err=%lu\n", e != NULL, (void *)m3, GetLastError());
    if (e)
        EndBufferedPaint(e, FALSE);
    m3 = (HDC)1;
    SetLastError(0);
    e = BeginBufferedPaint(NULL, &rc, BPBF_COMPATIBLEBITMAP, NULL, &m3);
    printf("null dc: handle=%d mem=%p err=%lu\n", e != NULL, (void *)m3, GetLastError());
    if (e)
        EndBufferedPaint(e, FALSE);
    printf("end null %#lx\n", (unsigned long)EndBufferedPaint(NULL, TRUE));
    printf("BufferedPaintUnInit %#lx\n", (unsigned long)BufferedPaintUnInit());
    fflush(stdout);
}

/* ── DrawThemeTextEx (#488) ── */

static int calls;

static int WINAPI text_callback(HDC dc, LPWSTR text, int len, LPRECT rc, UINT flags, LPARAM lp) {
    calls++;
    printf("  callback dc=%d text=\"%.*ls\" len=%d rect=%ld,%ld,%ld,%ld flags=%#x lp=%#Ix\n", dc != NULL, len < 0 ? 64 : len, text, len,
           rc->left, rc->top, rc->right, rc->bottom, flags, lp);
    return 0;
}

static void ink(const char *what) {
    GdiFlush();
    int l = TW, t = TH, r = -1, b = -1, n = 0;
    DWORD colors[8] = {0};
    int counts[8] = {0}, nc = 0;
    int alpha_ink = -1, alpha_bg = (int)(target_bits[0] >> 24);
    for (int y = 0; y < TH; y++)
        for (int x = 0; x < TW; x++) {
            DWORD p = target_bits[y * TW + x];
            if ((p & 0xFFFFFF) == 0xFFFFFF)
                continue;
            n++;
            if (x < l)
                l = x;
            if (y < t)
                t = y;
            if (x > r)
                r = x;
            if (y > b)
                b = y;
            int k;
            for (k = 0; k < nc; k++)
                if (colors[k] == (p & 0xFFFFFF))
                    break;
            if (k == nc && nc < 8)
                colors[nc++] = p & 0xFFFFFF;
            if (k < nc) {
                counts[k]++;
                if ((p & 0xFFFFFF) == 0 || alpha_ink < 0)
                    alpha_ink = (int)(p >> 24);
            }
        }
    int best = 0;
    for (int k = 1; k < nc; k++)
        if (counts[k] > counts[best])
            best = k;
    /* The darkest ink. */
    DWORD dark = 0xFFFFFF;
    int darkest = 3 * 255;
    for (int y = 0; y < TH; y++)
        for (int x = 0; x < TW; x++) {
            DWORD p = target_bits[y * TW + x] & 0xFFFFFF;
            int sum = (p & 0xFF) + ((p >> 8) & 0xFF) + ((p >> 16) & 0xFF);
            if (sum < darkest) {
                darkest = sum;
                dark = p;
            }
        }
    printf("  %s: ink pixels=%d box=%d,%d,%d,%d most=%06lX darkest=%06lX alpha ink=%d bg=%d\n", what, n, l, t, r + 1, b + 1,
           nc ? colors[best] : 0, dark, alpha_ink, alpha_bg);
}

static void text_case(const char *what, HTHEME theme, int part, int state, DWORD flags, DTTOPTS *o, const wchar_t *text) {
    fill_target(0x00FFFFFF);
    RECT rc = {10, 10, 190, 90};
    calls = 0;
    HRESULT hr = DrawThemeTextEx(theme, target_dc, part, state, text, -1, flags, &rc, o);
    printf("textex %s part=%d state=%d dtflags=%#lx opts=%#lx: hr=%#lx rect=%ld,%ld,%ld,%ld calls=%d\n", what, part, state, flags,
           o ? o->dwFlags : 0, (unsigned long)hr, rc.left, rc.top, rc.right, rc.bottom, calls);
    ink(what);
}

static void textex(void) {
    printf("== textex\n");
    HFONT font = CreateFontW(-16, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, NONANTIALIASED_QUALITY, 0, L"Arial");
    SelectObject(target_dc, font);
    SetTextColor(target_dc, RGB(0, 128, 0));
    HTHEME button = OpenThemeData(NULL, L"BUTTON");
    HTHEME style = OpenThemeData(NULL, L"TEXTSTYLE");
    const wchar_t *t = L"Hello OTW";
    DWORD single = DT_SINGLELINE | DT_LEFT | DT_TOP;
    DTTOPTS o;
#define OPTS(f) (memset(&o, 0, sizeof o), o.dwSize = sizeof o, o.dwFlags = (f), &o)
    text_case("none", button, BP_PUSHBUTTON, PBS_NORMAL, single, NULL, t);
    text_case("zero opts", button, BP_PUSHBUTTON, PBS_NORMAL, single, OPTS(0), t);
    text_case("disabled state", button, BP_PUSHBUTTON, PBS_DISABLED, single, OPTS(0), t);
    text_case("textcolor", button, BP_PUSHBUTTON, PBS_NORMAL, single, (OPTS(DTT_TEXTCOLOR), o.crText = RGB(255, 0, 0), &o), t);
    text_case("calcrect", button, BP_PUSHBUTTON, PBS_NORMAL, single, OPTS(DTT_CALCRECT), t);
    text_case("calcrect wrap", button, BP_PUSHBUTTON, PBS_NORMAL, DT_WORDBREAK, OPTS(DTT_CALCRECT),
              L"A longer line of text that wraps in the rectangle given");
    text_case("dt_calcrect", button, BP_PUSHBUTTON, PBS_NORMAL, single | DT_CALCRECT, OPTS(0), t);
    text_case("border", button, BP_PUSHBUTTON, PBS_NORMAL, single,
              (OPTS(DTT_BORDERSIZE | DTT_BORDERCOLOR), o.iBorderSize = 2, o.crBorder = RGB(0, 0, 255), &o), t);
    text_case("border calcrect", button, BP_PUSHBUTTON, PBS_NORMAL, single,
              (OPTS(DTT_BORDERSIZE | DTT_BORDERCOLOR | DTT_CALCRECT), o.iBorderSize = 2, o.crBorder = RGB(0, 0, 255), &o), t);
    text_case("shadow single", button, BP_PUSHBUTTON, PBS_NORMAL, single,
              (OPTS(DTT_SHADOWTYPE | DTT_SHADOWCOLOR | DTT_SHADOWOFFSET), o.iTextShadowType = TST_SINGLE, o.crShadow = RGB(255, 0, 255),
               o.ptShadowOffset.x = 3, o.ptShadowOffset.y = 3, &o),
              t);
    text_case("shadow continuous", button, BP_PUSHBUTTON, PBS_NORMAL, single,
              (OPTS(DTT_SHADOWTYPE | DTT_SHADOWCOLOR | DTT_SHADOWOFFSET), o.iTextShadowType = TST_CONTINUOUS,
               o.crShadow = RGB(255, 0, 255), o.ptShadowOffset.x = 3, o.ptShadowOffset.y = 3, &o),
              t);
    text_case("shadow calcrect", button, BP_PUSHBUTTON, PBS_NORMAL, single,
              (OPTS(DTT_SHADOWTYPE | DTT_SHADOWCOLOR | DTT_SHADOWOFFSET | DTT_CALCRECT), o.iTextShadowType = TST_SINGLE,
               o.crShadow = RGB(255, 0, 255), o.ptShadowOffset.x = 3, o.ptShadowOffset.y = 3, &o),
              t);
    text_case("glow", button, BP_PUSHBUTTON, PBS_NORMAL, single, (OPTS(DTT_GLOWSIZE), o.iGlowSize = 8, &o), t);
    text_case("glow composited", button, BP_PUSHBUTTON, PBS_NORMAL, single, (OPTS(DTT_GLOWSIZE | DTT_COMPOSITED), o.iGlowSize = 8, &o), t);
    text_case("glow calcrect", button, BP_PUSHBUTTON, PBS_NORMAL, single, (OPTS(DTT_GLOWSIZE | DTT_CALCRECT), o.iGlowSize = 8, &o), t);
    text_case("composited", button, BP_PUSHBUTTON, PBS_NORMAL, single, OPTS(DTT_COMPOSITED), t);
    text_case("colorprop", style, TEXT_MAININSTRUCTION, 0, single, (OPTS(DTT_COLORPROP), o.iColorPropId = TMT_TEXTCOLOR, &o), t);
    text_case("main no opts", style, TEXT_MAININSTRUCTION, 0, single, OPTS(0), t);
    text_case("colorprop fill", button, BP_PUSHBUTTON, PBS_NORMAL, single, (OPTS(DTT_COLORPROP), o.iColorPropId = TMT_FILLCOLOR, &o), t);
    text_case("fontprop", style, TEXT_MAININSTRUCTION, 0, single, (OPTS(DTT_FONTPROP), o.iFontPropId = TMT_FONT, &o), t);
    text_case("fontprop calcrect", style, TEXT_MAININSTRUCTION, 0, single, (OPTS(DTT_FONTPROP | DTT_CALCRECT), o.iFontPropId = TMT_FONT, &o),
              t);
    text_case("fontprop button", button, BP_PUSHBUTTON, PBS_NORMAL, single, (OPTS(DTT_FONTPROP), o.iFontPropId = TMT_FONT, &o), t);
    text_case("stateid", button, BP_PUSHBUTTON, PBS_NORMAL, single, (OPTS(DTT_STATEID), o.iStateId = PBS_DISABLED, &o), t);
    text_case("callback", button, BP_PUSHBUTTON, PBS_NORMAL, single, (OPTS(DTT_CALLBACK), o.pfnDrawTextCallback = text_callback, o.lParam = 0x1234, &o),
              t);
    text_case("applyoverlay", button, BP_PUSHBUTTON, PBS_NORMAL, single, OPTS(DTT_APPLYOVERLAY), t);
    text_case("bad size", button, BP_PUSHBUTTON, PBS_NORMAL, single, (OPTS(DTT_TEXTCOLOR), o.crText = RGB(255, 0, 0), o.dwSize = 8, &o), t);
    text_case("null theme", NULL, BP_PUSHBUTTON, PBS_NORMAL, single, OPTS(0), t);
    /* DrawThemeText's DTT_GRAYED. */
    fill_target(0x00FFFFFF);
    RECT rc = {10, 10, 190, 90};
    HRESULT hr = DrawThemeText(button, target_dc, BP_PUSHBUTTON, PBS_NORMAL, t, -1, single, DTT_GRAYED, &rc);
    printf("text grayed hr=%#lx\n", (unsigned long)hr);
    ink("grayed");
    fill_target(0x00FFFFFF);
    hr = DrawThemeText(button, target_dc, BP_PUSHBUTTON, PBS_NORMAL, t, -1, single, 0, &rc);
    printf("text plain hr=%#lx\n", (unsigned long)hr);
    ink("plain");
    CloseThemeData(button);
    CloseThemeData(style);
    fflush(stdout);
}

/* ── sub-applications (#1047) ── */

static const char *BASES[] = {"BUTTON", "EDIT", "SCROLLBAR", "TAB", "PROGRESS", "TOOLBAR", "REBAR", "HEADER", "LISTVIEW", "TREEVIEW",
                              "COMBOBOX", "STATUS", "SPIN", "TRACKBAR", "TOOLTIP", "LISTBOX", "MENU", "COMBOBOXEX", "ITEMSVIEW",
                              "NAVIGATION", "SEARCHEDITBOX", "STATIC"};
static const char *APPS[] = {"Explorer", "DarkMode_Explorer", "DarkMode_CFD", "CFD", "ItemsView", "DarkMode_ItemsView", "DarkMode",
                             "DarkMode_DarkTheme", "DarkMode_ImmersiveStart", "Placesbar", "BBComposited", "InfoPaneToolbar", "Media",
                             "Communications", "ExplorerNavPane", "ExplorerStatusBar", "ExplorerMenu", "Navigation", "TaskBar",
                             "StartMenu", "AddressComposited", "SearchBoxComposited", "Help", "PreviewPane", "DarkMode_Explorer_Default"};

static HDC sample_dc;
static DWORD *sample_bits;
#define SW 64

static void color_text(char *out, size_t size, HTHEME theme, int part, int state, int prop) {
    COLORREF c;
    if (GetThemeColor(theme, part, state, prop, &c) == S_OK)
        _snprintf(out, size, "#%02X%02X%02X", GetRValue(c), GetGValue(c), GetBValue(c));
    else
        _snprintf(out, size, "-");
}

/* The colours a drawn part shows: centre, left edge, top edge (- where
 * the background shows). */
static void sample(char *out, size_t size, HTHEME theme, int part, int state) {
    SIZE s = {24, 24};
    if (GetThemePartSize(theme, sample_dc, part, state, NULL, TS_TRUE, &s) != S_OK || s.cx < 4 || s.cy < 4)
        s.cx = s.cy = 24;
    if (s.cx > SW)
        s.cx = SW;
    if (s.cy > SW)
        s.cy = SW;
    GdiFlush();
    for (int k = 0; k < SW * SW; k++)
        sample_bits[k] = 0x00FF00FF;
    RECT r = {0, 0, s.cx, s.cy};
    HRESULT hr = DrawThemeBackground(theme, sample_dc, part, state, &r, NULL);
    GdiFlush();
    DWORD p[3] = {sample_bits[(s.cy / 2) * SW + s.cx / 2], sample_bits[(s.cy / 2) * SW], sample_bits[s.cx / 2]};
    char c[3][12];
    for (int k = 0; k < 3; k++)
        if ((p[k] & 0xFFFFFF) == 0xFF00FF)
            strcpy(c[k], "-");
        else
            _snprintf(c[k], sizeof c[k], "#%02X%02X%02X", (p[k] >> 16) & 0xFF, (p[k] >> 8) & 0xFF, p[k] & 0xFF);
    _snprintf(out, size, "drawn=%s%s/%s/%s/%s", hr == S_OK ? "" : "fail", hr == S_OK ? "" : "", c[0], c[1], c[2]);
}

static void describe(char *out, size_t size, HTHEME theme, int part, int state) {
    char text[16], fill[16], border[16], glyph[16], font[96], sz[3][32], marg[2][48], drawn[64];
    SIZE s;
    RECT r = {0, 0, 100, 40};
    for (int k = 0; k < 3; k++) {
        HRESULT hr = GetThemePartSize(theme, sample_dc, part, state, k == 2 ? &r : NULL, (enum THEMESIZE)k, &s);
        if (hr == S_OK)
            _snprintf(sz[k], sizeof sz[k], "%ldx%ld", s.cx, s.cy);
        else
            _snprintf(sz[k], sizeof sz[k], "%08lX", (unsigned long)hr);
    }
    int props[2] = {TMT_SIZINGMARGINS, TMT_CONTENTMARGINS};
    for (int k = 0; k < 2; k++) {
        MARGINS m = {0};
        if (GetThemeMargins(theme, sample_dc, part, state, props[k], &r, &m) == S_OK)
            _snprintf(marg[k], sizeof marg[k], "%d,%d,%d,%d", m.cxLeftWidth, m.cxRightWidth, m.cyTopHeight, m.cyBottomHeight);
        else
            _snprintf(marg[k], sizeof marg[k], "-");
    }
    LOGFONTW lf;
    if (GetThemeFont(theme, sample_dc, part, state, TMT_FONT, &lf) == S_OK)
        _snprintf(font, sizeof font, "%ls/%ld/%ld/%d", lf.lfFaceName, lf.lfHeight, lf.lfWeight, lf.lfItalic);
    else
        _snprintf(font, sizeof font, "-");
    color_text(text, sizeof text, theme, part, state, TMT_TEXTCOLOR);
    color_text(fill, sizeof fill, theme, part, state, TMT_FILLCOLOR);
    color_text(border, sizeof border, theme, part, state, TMT_BORDERCOLOR);
    color_text(glyph, sizeof glyph, theme, part, state, TMT_GLYPHTEXTCOLOR);
    int bsize = -1, bg = -1;
    if (GetThemeInt(theme, part, state, TMT_BORDERSIZE, &bsize) != S_OK)
        bsize = -1;
    if (GetThemeEnumValue(theme, part, state, TMT_BGTYPE, &bg) != S_OK)
        bg = -1;
    sample(drawn, sizeof drawn, theme, part, state);
    _snprintf(out, size, "min=%s true=%s draw=%s sizing=%s content=%s font=%s text=%s fill=%s border=%s glyph=%s bsize=%d bg=%d %s", sz[0],
              sz[1], sz[2], marg[0], marg[1], font, text, fill, border, glyph, bsize, bg, drawn);
}

/* A class's listing (as theme488.c's, with the drawn colours) into buf. */
static size_t listing(char *buf, size_t cap, const char *name, HTHEME theme) {
    size_t at = 0;
    for (int part = 0; part <= 40; part++) {
        int defined = IsThemePartDefined(theme, part, 0);
        if (!defined && part != 0)
            continue;
        char first[640], other[640];
        describe(first, sizeof first, theme, part, 1);
        at += _snprintf(buf + at, cap - at, "part %s %d def=%d %s\n", name, part, defined, first);
        for (int state = 2; state <= 20; state++) {
            describe(other, sizeof other, theme, part, state);
            if (strcmp(first, other))
                at += _snprintf(buf + at, cap - at, "  state %d %s\n", state, other);
        }
        if (at > cap - 4096)
            break;
    }
    return at;
}

static char base_buf[sizeof BASES / sizeof *BASES][200000];

/* The listing with the class name taken out, to compare. */
static void unnamed(char *out, const char *in, const char *name) {
    size_t n = strlen(name);
    while (*in) {
        if (!strncmp(in, name, n)) {
            in += n;
            *out++ = '@';
        } else
            *out++ = *in++;
    }
    *out = 0;
}

static char cmp_a[200000], cmp_b[200000], var_buf[200000];

static void subapps(void) {
    printf("== subapps\n");
    BITMAPINFO bi = {0};
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = SW;
    bi.bmiHeader.biHeight = -SW;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    sample_dc = CreateCompatibleDC(NULL);
    SelectObject(sample_dc, CreateDIBSection(sample_dc, &bi, DIB_RGB_COLORS, (void **)&sample_bits, NULL, 0));
    for (size_t c = 0; c < sizeof BASES / sizeof *BASES; c++) {
        wchar_t name[64];
        MultiByteToWideChar(CP_ACP, 0, BASES[c], -1, name, 64);
        HTHEME theme = OpenThemeData(NULL, name);
        printf("base %s open=%d\n", BASES[c], theme != NULL);
        base_buf[c][0] = 0;
        if (!theme)
            continue;
        listing(base_buf[c], sizeof base_buf[c], BASES[c], theme);
        fputs(base_buf[c], stdout);
        CloseThemeData(theme);
    }
    fflush(stdout);
    for (size_t a = 0; a < sizeof APPS / sizeof *APPS; a++) {
        int same = 0, closed = 0;
        for (size_t c = 0; c < sizeof BASES / sizeof *BASES; c++) {
            char full[128];
            wchar_t name[128];
            _snprintf(full, sizeof full, "%s::%s", APPS[a], BASES[c]);
            MultiByteToWideChar(CP_ACP, 0, full, -1, name, 128);
            HTHEME theme = OpenThemeData(NULL, name);
            if (!theme) {
                closed++;
                continue;
            }
            listing(var_buf, sizeof var_buf, full, theme);
            CloseThemeData(theme);
            unnamed(cmp_a, var_buf, full);
            unnamed(cmp_b, base_buf[c], BASES[c]);
            if (!strcmp(cmp_a, cmp_b)) {
                same++;
                continue;
            }
            printf("class %s differs\n", full);
            fputs(var_buf, stdout);
        }
        printf("app %s: %d as the base, %d not opened\n", APPS[a], same, closed);
        fflush(stdout);
    }
    /* A window's sub-application. */
    HWND w = CreateWindowW(L"Theme488b", L"sub", WS_OVERLAPPEDWINDOW, 0, 0, 100, 100, NULL, NULL, NULL, NULL);
    const wchar_t *apps[] = {L"Explorer", L"DarkMode_Explorer", L"DarkMode_CFD", L"ItemsView"};
    const wchar_t *classes[] = {L"TreeView", L"ListView", L"Button", L"ComboBox", L"Header", L"Edit", L"ScrollBar"};
    for (int a = 0; a < 4; a++) {
        SetWindowTheme(w, apps[a], NULL);
        for (int c = 0; c < 7; c++) {
            wchar_t full[64];
            _snwprintf(full, 64, L"%ls::%ls", apps[a], classes[c]);
            HTHEME via = OpenThemeData(w, classes[c]);
            HTHEME named = OpenThemeData(NULL, full);
            char x[640], y[640];
            int equal = via && named;
            for (int part = 0; equal && part < 12; part++) {
                describe(x, sizeof x, via, part, 1);
                describe(y, sizeof y, named, part, 1);
                equal = !strcmp(x, y);
            }
            printf("window %ls + %ls: as %ls=%d parts=%#x\n", apps[a], classes[c], full, equal, defined_parts(via));
            if (via)
                CloseThemeData(via);
            if (named)
                CloseThemeData(named);
        }
    }
    DestroyWindow(w);
    fflush(stdout);
}

/* ── high contrast (#1051) ── */

static const int SYS[] = {COLOR_WINDOW, COLOR_WINDOWTEXT, COLOR_BTNFACE, COLOR_BTNTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_GRAYTEXT,
                          COLOR_HOTLIGHT, COLOR_3DSHADOW, COLOR_WINDOWFRAME, COLOR_3DHIGHLIGHT, COLOR_3DDKSHADOW};

static void pixels(const char *what, HWND hwnd) {
    RECT r;
    GetClientRect(hwnd, &r);
    BITMAPINFO bi = {0};
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = r.right;
    bi.bmiHeader.biHeight = -r.bottom;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    DWORD *bits;
    HDC dc = CreateCompatibleDC(NULL);
    HBITMAP bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, NULL, 0);
    HGDIOBJ old = SelectObject(dc, bmp);
    for (int k = 0; k < r.right * r.bottom; k++)
        bits[k] = 0x00FF00FF;
    BOOL ok = PrintWindow(hwnd, dc, PW_CLIENTONLY);
    GdiFlush();
    int w = r.right, h = r.bottom;
#define PX(x, y) (bits[(y) * w + (x)] & 0xFFFFFF)
    DWORD dark = 0xFFFFFF, light = 0;
    int dsum = 999, lsum = -1;
    for (int y = 0; y < h; y++)
        for (int x = 0; x < w; x++) {
            DWORD p = PX(x, y);
            int s = (p & 0xFF) + ((p >> 8) & 0xFF) + ((p >> 16) & 0xFF);
            if (s < dsum)
                dsum = s, dark = p;
            if (s > lsum)
                lsum = s, light = p;
        }
    printf("  %s: print=%d %dx%d corner %06lX edge %06lX inner %06lX centre-left %06lX darkest %06lX lightest %06lX\n", what, ok, w, h,
           PX(0, 0), PX(0, h / 2), PX(1, h / 2), PX(4, h / 2), dark, light);
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
}

static void hc_state(const char *when, HWND top, HWND button, HWND check, HWND edit, HTHEME old) {
    printf("%s: IsThemeActive=%d IsAppThemed=%d\n", when, IsThemeActive(), IsAppThemed());
    HTHEME fresh = OpenThemeData(top, L"BUTTON");
    printf("  OpenThemeData(BUTTON)=%d err=%lu GetWindowTheme(button)=%d\n", fresh != NULL, GetLastError(), GetWindowTheme(button) != NULL);
    for (int k = 0; k < (int)(sizeof SYS / sizeof *SYS); k++)
        printf("  sys %d: GetSysColor %06lX theme(null) %06lX theme(old) %06lX theme(new) %06lX\n", SYS[k], GetSysColor(SYS[k]),
               GetThemeSysColor(NULL, SYS[k]), GetThemeSysColor(old, SYS[k]), fresh ? GetThemeSysColor(fresh, SYS[k]) : 0xEEEEEEEE);
    HTHEME which[2] = {old, fresh};
    for (int t = 0; t < 2; t++) {
        if (!which[t])
            continue;
        char text[16], fill[16], border[16];
        color_text(text, sizeof text, which[t], BP_PUSHBUTTON, PBS_NORMAL, TMT_TEXTCOLOR);
        color_text(fill, sizeof fill, which[t], BP_PUSHBUTTON, PBS_NORMAL, TMT_FILLCOLOR);
        color_text(border, sizeof border, which[t], BP_PUSHBUTTON, PBS_NORMAL, TMT_BORDERCOLOR);
        COLORREF c = 0;
        HRESULT hr = GetThemeColor(which[t], BP_PUSHBUTTON, PBS_NORMAL, TMT_TEXTCOLOR, &c);
        printf("  %s handle: push text=%s fill=%s border=%s (hr %#lx) defined=%d\n", t ? "new" : "old", text, fill, border,
               (unsigned long)hr, IsThemePartDefined(which[t], BP_PUSHBUTTON, 0));
    }
    pixels("button", button);
    pixels("check", check);
    pixels("edit", edit);
    if (fresh)
        CloseThemeData(fresh);
    fflush(stdout);
}

static void hc(void) {
    printf("== hc\n");
    HWND top = CreateWindowW(L"Theme488b", L"hc", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 300, 200, NULL, NULL, NULL, NULL);
    HWND button = CreateWindowW(L"BUTTON", L"Button", WS_CHILD | WS_VISIBLE | BS_PUSHBUTTON, 10, 10, 100, 30, top, NULL, NULL, NULL);
    HWND check = CreateWindowW(L"BUTTON", L"Check", WS_CHILD | WS_VISIBLE | BS_AUTOCHECKBOX, 10, 50, 100, 20, top, NULL, NULL, NULL);
    HWND edit = CreateWindowExW(WS_EX_CLIENTEDGE, L"EDIT", L"Edit", WS_CHILD | WS_VISIBLE, 10, 80, 100, 24, top, NULL, NULL, NULL);
    pump(300);
    HTHEME old = OpenThemeData(top, L"BUTTON");
    hc_state("before", top, button, check, edit, old);
    HIGHCONTRASTW h = {sizeof h};
    SystemParametersInfoW(SPI_GETHIGHCONTRAST, sizeof h, &h, 0);
    DWORD flags = h.dwFlags;
    printf("high contrast flags %#lx\n", flags);
    phase = "hc on";
    logging = 1;
    h.cbSize = sizeof h;
    h.dwFlags = flags | HCF_HIGHCONTRASTON;
    h.lpszDefaultScheme = NULL;
    printf("on: %d\n", SystemParametersInfoW(SPI_SETHIGHCONTRAST, sizeof h, &h, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE));
    pump(4000);
    logging = 0;
    hc_state("on", top, button, check, edit, old);
    phase = "hc off";
    logging = 1;
    h.cbSize = sizeof h;
    h.dwFlags = flags & ~HCF_HIGHCONTRASTON;
    h.lpszDefaultScheme = NULL;
    printf("off: %d\n", SystemParametersInfoW(SPI_SETHIGHCONTRAST, sizeof h, &h, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE));
    pump(4000);
    logging = 0;
    hc_state("off", top, button, check, edit, old);
    if (old)
        CloseThemeData(old);
    DestroyWindow(top);
}

int main(int argc, char **argv) {
    typedef LONG(WINAPI * RtlGetVersionFn)(OSVERSIONINFOW *);
    OSVERSIONINFOW v = {sizeof v};
    RtlGetVersionFn get = (RtlGetVersionFn)GetProcAddress(GetModuleHandleW(L"ntdll.dll"), "RtlGetVersion");
    if (get)
        get(&v);
    setvbuf(stdout, NULL, _IOFBF, 1 << 16);
    printf("windows %lu.%lu.%lu\n", v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber);
    printf("IsThemeActive %d IsAppThemed %d IsCompositionActive %d\n", IsThemeActive(), IsAppThemed(), IsCompositionActive());
    BOOL comp = 7;
    printf("DwmIsCompositionEnabled hr=%#lx %d\n", (unsigned long)DwmIsCompositionEnabled(&comp), comp);
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = proc;
    wc.lpszClassName = L"Theme488b";
    RegisterClassW(&wc);
    const char *only = argc > 1 ? argv[1] : NULL;
#define RUN(n, f) \
    if (!only || !strcmp(only, n)) f()
    RUN("settheme", settheme);
    RUN("buffered", buffered);
    if (!target_dc)
        make_target();
    RUN("textex", textex);
    RUN("subapps", subapps);
    RUN("hc", hc);
    RUN("props", props);
    fflush(stdout);
    return 0;
}
