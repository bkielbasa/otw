/* What a program is told about the screen's scale (#23): its DPI
 * awareness from a manifest and the awareness calls, the DPI the APIs give
 * it, and the metrics and fonts Windows has for each scale
 * (GetSystemMetricsForDpi, SystemParametersInfoForDpi,
 * AdjustWindowRectExForDpi), which do not need the runner's own scale
 * changed.
 *
 *   dpi23.exe            the state of a program without a manifest, then
 *                        the tables for 96, 120, 144, 168, 192 and 240
 *   dpi23.exe state      the state only (the manifest builds run this)
 *   dpi23.exe CALLS...   the state after each call in turn: aware
 *                        (SetProcessDPIAware), ctxN (SetProcessDpiAwareness
 *                        Context(-N)), shN (SetProcessDpiAwareness(N)),
 *                        threadN (SetThreadDpiAwarenessContext(-N)),
 *                        fonts1773 (the stock fonts, dialog base units and
 *                        System font files, #1773: see `fonts1773`)
 *   dpi23.exe virt       DPI virtualization at the monitor scales the
 *                        runner takes (#1771, `virtualized`)
 */
#define WINVER 0x0A00
#define _WIN32_WINNT 0x0A00
#define NTDDI_VERSION 0x0A000006
#include <windows.h>
#include <shellscalingapi.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>

static LRESULT CALLBACK proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    return DefWindowProcW(h, m, w, l);
}

static int context_number(DPI_AWARENESS_CONTEXT c) {
    int i;
    for (i = 1; i <= 5; i++) {
        if (AreDpiAwarenessContextsEqual(c, (DPI_AWARENESS_CONTEXT)(INT_PTR)-i)) return -i;
    }
    return 0;
}

static void state(const char *label) {
    HDC dc = GetDC(NULL);
    PROCESS_DPI_AWARENESS pa = (PROCESS_DPI_AWARENESS)-1;
    HRESULT hr = GetProcessDpiAwareness(NULL, &pa);
    DPI_AWARENESS_CONTEXT tc = GetThreadDpiAwarenessContext();
    HWND w = CreateWindowExW(0, L"dpi23", L"dpi23", WS_OVERLAPPEDWINDOW, 0, 0, 300, 200, NULL, NULL, GetModuleHandleW(NULL), NULL);
    LOGFONTW lf;
    NONCLIENTMETRICSW ncm;
    TEXTMETRICW tm;
    HGDIOBJ old;
    printf("[%s]\n", label);
    printf("GetDpiForSystem %u\n", GetDpiForSystem());
    printf("LOGPIXELSX %d LOGPIXELSY %d\n", GetDeviceCaps(dc, LOGPIXELSX), GetDeviceCaps(dc, LOGPIXELSY));
    printf("HORZRES %d VERTRES %d DESKTOPHORZRES %d DESKTOPVERTRES %d\n", GetDeviceCaps(dc, HORZRES), GetDeviceCaps(dc, VERTRES),
           GetDeviceCaps(dc, DESKTOPHORZRES), GetDeviceCaps(dc, DESKTOPVERTRES));
    printf("IsProcessDPIAware %d\n", IsProcessDPIAware());
    printf("GetProcessDpiAwareness hr %08lx value %d\n", (unsigned long)hr, (int)pa);
    printf("thread context %d awareness %d dpi %u\n", context_number(tc), (int)GetAwarenessFromDpiAwarenessContext(tc),
           GetDpiFromDpiAwarenessContext(tc));
    if (w) {
        DPI_AWARENESS_CONTEXT wc = GetWindowDpiAwarenessContext(w);
        printf("window context %d awareness %d GetDpiForWindow %u\n", context_number(wc), (int)GetAwarenessFromDpiAwarenessContext(wc), GetDpiForWindow(w));
        DestroyWindow(w);
    }
    printf("GetDialogBaseUnits %08lx\n", (unsigned long)GetDialogBaseUnits());
    GetObjectW(GetStockObject(DEFAULT_GUI_FONT), sizeof lf, &lf);
    printf("DEFAULT_GUI_FONT %ld %ls\n", lf.lfHeight, lf.lfFaceName);
    GetObjectW(GetStockObject(SYSTEM_FONT), sizeof lf, &lf);
    printf("SYSTEM_FONT %ld %ls\n", lf.lfHeight, lf.lfFaceName);
    old = SelectObject(dc, GetStockObject(SYSTEM_FONT));
    GetTextMetricsW(dc, &tm);
    printf("SYSTEM_FONT tmHeight %ld tmAveCharWidth %ld\n", tm.tmHeight, tm.tmAveCharWidth);
    SelectObject(dc, old);
    ncm.cbSize = sizeof ncm;
    SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof ncm, &ncm, 0);
    printf("SPI_GETNONCLIENTMETRICS caption %d message font %ld\n", ncm.iCaptionHeight, ncm.lfMessageFont.lfHeight);
    printf("SM_CYCAPTION %d SM_CXVSCROLL %d SM_CXICON %d SM_CXSMICON %d\n", GetSystemMetrics(SM_CYCAPTION), GetSystemMetrics(SM_CXVSCROLL),
           GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CXSMICON));
    ReleaseDC(NULL, dc);
}

static void fonts1773(void);

static void font(const char *name, const LOGFONTW *lf) {
    printf("  %s %ld %ld %ld %ls\n", name, lf->lfHeight, lf->lfWidth, lf->lfWeight, lf->lfFaceName);
}

static void tables(void) {
    static const UINT dpis[] = {96, 120, 144, 168, 192, 240};
    static const DWORD styles[] = {WS_OVERLAPPEDWINDOW, WS_POPUP | WS_CAPTION | WS_SYSMENU | DS_MODALFRAME, WS_POPUP | WS_BORDER,
                                   WS_OVERLAPPEDWINDOW | WS_VSCROLL | WS_HSCROLL};
    int d, i;
    for (d = 0; d < (int)(sizeof dpis / sizeof dpis[0]); d++) {
        UINT dpi = dpis[d];
        NONCLIENTMETRICSW ncm;
        ICONMETRICSW im;
        LOGFONTW lf;
        printf("[dpi %u]\n", dpi);
        printf("metrics");
        for (i = 0; i < 100; i++) printf(" %d", GetSystemMetricsForDpi(i, dpi));
        printf("\n");
        ncm.cbSize = sizeof ncm;
        if (SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS, sizeof ncm, &ncm, 0, dpi)) {
            printf("ncm border %d scroll %d %d caption %d %d small %d %d menu %d %d padded %d\n", ncm.iBorderWidth, ncm.iScrollWidth,
                   ncm.iScrollHeight, ncm.iCaptionWidth, ncm.iCaptionHeight, ncm.iSmCaptionWidth, ncm.iSmCaptionHeight, ncm.iMenuWidth,
                   ncm.iMenuHeight, ncm.iPaddedBorderWidth);
            font("caption", &ncm.lfCaptionFont);
            font("small", &ncm.lfSmCaptionFont);
            font("menu", &ncm.lfMenuFont);
            font("status", &ncm.lfStatusFont);
            font("message", &ncm.lfMessageFont);
        } else {
            printf("ncm failed %lu\n", GetLastError());
        }
        im.cbSize = sizeof im;
        if (SystemParametersInfoForDpi(SPI_GETICONMETRICS, sizeof im, &im, 0, dpi)) {
            printf("icon spacing %d %d wrap %d\n", im.iHorzSpacing, im.iVertSpacing, im.iTitleWrap);
            font("icon", &im.lfFont);
        } else {
            printf("icon metrics failed %lu\n", GetLastError());
        }
        if (SystemParametersInfoForDpi(SPI_GETICONTITLELOGFONT, sizeof lf, &lf, 0, dpi)) {
            font("icontitle", &lf);
        } else {
            printf("icon title failed %lu\n", GetLastError());
        }
        for (i = 0; i < (int)(sizeof styles / sizeof styles[0]); i++) {
            RECT r = {0, 0, 100, 100};
            BOOL ok = AdjustWindowRectExForDpi(&r, styles[i], i == 0, 0, dpi);
            printf("adjust %08lx menu %d -> %d %ld %ld %ld %ld\n", (unsigned long)styles[i], i == 0, ok, r.left, r.top, r.right, r.bottom);
        }
    }
    printf("[contexts]\n");
    for (i = 1; i <= 5; i++) {
        DPI_AWARENESS_CONTEXT c = (DPI_AWARENESS_CONTEXT)(INT_PTR)-i;
        printf("context %d valid %d awareness %d dpi %u\n", -i, IsValidDpiAwarenessContext(c), (int)GetAwarenessFromDpiAwarenessContext(c),
               GetDpiFromDpiAwarenessContext(c));
    }
}

/* DPI virtualization (#1771): an unaware program's view of a screen whose
 * scale is above 100 %. The runner's scale is 100 % and its system DPI
 * changes only at a new sign-in, but the monitor's own scale (what an
 * unaware window is stretched by) follows Settings' slider at once; the
 * slider is SystemParametersInfo 0x9F (SPI_SETLOGICALDPIOVERRIDE, not
 * documented: a step relative to the recommended scale). The screen is
 * made 1920 x 1080 first where it can be (1024 x 768 offers only 100 %). */
static void unaware_thread(void) { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_UNAWARE); }
static void aware_thread(void) { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); }

static void rect(const char *name, RECT r) { printf("%s %ld %ld %ld %ld\n", name, r.left, r.top, r.right, r.bottom); }

static void view(const char *who, HWND w) {
    RECT r, work;
    MONITORINFO mi;
    POINT p;
    HDC dc = GetDC(NULL);
    POINT origin = {0, 0};
    HMONITOR m = MonitorFromPoint(origin, MONITOR_DEFAULTTOPRIMARY);
    DEVMODEW dm;
    printf("(%s)\n", who);
    printf("SM_CXSCREEN %d SM_CYSCREEN %d SM_CXVIRTUALSCREEN %d SM_CXMAXIMIZED %d SM_CYMAXIMIZED %d SM_CXFULLSCREEN %d\n", GetSystemMetrics(SM_CXSCREEN),
           GetSystemMetrics(SM_CYSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CXMAXIMIZED), GetSystemMetrics(SM_CYMAXIMIZED),
           GetSystemMetrics(SM_CXFULLSCREEN));
    printf("HORZRES %d VERTRES %d DESKTOPHORZRES %d DESKTOPVERTRES %d LOGPIXELSX %d\n", GetDeviceCaps(dc, HORZRES), GetDeviceCaps(dc, VERTRES),
           GetDeviceCaps(dc, DESKTOPHORZRES), GetDeviceCaps(dc, DESKTOPVERTRES), GetDeviceCaps(dc, LOGPIXELSX));
    ReleaseDC(NULL, dc);
    memset(&dm, 0, sizeof dm);
    dm.dmSize = sizeof dm;
    if (EnumDisplaySettingsW(NULL, ENUM_CURRENT_SETTINGS, &dm)) printf("EnumDisplaySettings %lu %lu\n", dm.dmPelsWidth, dm.dmPelsHeight);
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &work, 0);
    rect("SPI_GETWORKAREA", work);
    mi.cbSize = sizeof mi;
    if (GetMonitorInfoW(m, &mi)) {
        rect("rcMonitor", mi.rcMonitor);
        rect("rcWork", mi.rcWork);
    }
    GetCursorPos(&p);
    printf("GetCursorPos %ld %ld\n", p.x, p.y);
    if (w) {
        GetWindowRect(w, &r);
        rect("GetWindowRect", r);
        GetClientRect(w, &r);
        rect("GetClientRect", r);
        p.x = 0;
        p.y = 0;
        ClientToScreen(w, &p);
        printf("ClientToScreen(0,0) %ld %ld\n", p.x, p.y);
    }
}

static void virtualized(void) {
    DEVMODEW dm;
    UINT mx = 0, my = 0;
    int step, i;
    HMONITOR m;
    memset(&dm, 0, sizeof dm);
    dm.dmSize = sizeof dm;
    dm.dmPelsWidth = 1920;
    dm.dmPelsHeight = 1080;
    dm.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT;
    printf("[virtualized]\n");
    printf("ChangeDisplaySettings 1920x1080 -> %ld\n", ChangeDisplaySettingsW(&dm, 0));
    for (step = 0; step <= 4; step++) {
        int now = 0;
        HWND w;
        BOOL set;
        aware_thread();
        set = SystemParametersInfoW(0x9F, (UINT)step, NULL, SPIF_SENDCHANGE);
        Sleep(1500);
        SystemParametersInfoW(0x9E, 0, &now, 0);
        POINT origin = {0, 0};
        m = MonitorFromPoint(origin, MONITOR_DEFAULTTOPRIMARY);
        GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mx, &my);
        printf("[step %d] set %d override %d monitor dpi %u system dpi %u\n", step, set, now, mx, GetDpiForSystem());
        if (step > 0 && mx == 96) continue;
        unaware_thread();
        w = CreateWindowExW(0, L"dpi23", L"virt", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 101, 57, 333, 222, NULL, NULL, GetModuleHandleW(NULL), NULL);
        printf("window context %d GetDpiForWindow %u\n", context_number(GetWindowDpiAwarenessContext(w)), GetDpiForWindow(w));
        SetCursorPos(101, 57);
        view("unaware", w);
        aware_thread();
        view("per monitor v2", w);
        {
            POINT p;
            GetPhysicalCursorPos(&p);
            printf("GetPhysicalCursorPos %ld %ld\n", p.x, p.y);
        }
        /* Logical to physical: the unaware thread places the window at
         * (v, v) sized v x v; the aware one reads its rectangle. */
        printf("logical->physical");
        for (i = 1; i <= 14; i++) {
            RECT r;
            unaware_thread();
            SetWindowPos(w, NULL, i, i, 200 + i, 150 + i, SWP_NOZORDER | SWP_NOACTIVATE);
            aware_thread();
            GetWindowRect(w, &r);
            printf(" %d:%ld,%ld,%ld,%ld", i, r.left, r.top, r.right, r.bottom);
        }
        printf("\n");
        /* Physical to logical: the other way round. */
        printf("physical->logical");
        for (i = 1; i <= 14; i++) {
            RECT r;
            aware_thread();
            SetWindowPos(w, NULL, i, i, 250 + i, 190 + i, SWP_NOZORDER | SWP_NOACTIVATE);
            unaware_thread();
            GetWindowRect(w, &r);
            printf(" %d:%ld,%ld,%ld,%ld", i, r.left, r.top, r.right, r.bottom);
        }
        printf("\n");
        /* The pointer, both ways. */
        printf("cursor logical->physical");
        for (i = 1; i <= 14; i++) {
            POINT p;
            unaware_thread();
            SetCursorPos(i, i);
            aware_thread();
            GetCursorPos(&p);
            printf(" %d:%ld,%ld", i, p.x, p.y);
        }
        printf("\n");
        printf("cursor physical->logical");
        for (i = 1; i <= 14; i++) {
            POINT p;
            aware_thread();
            SetCursorPos(i, i);
            unaware_thread();
            GetCursorPos(&p);
            printf(" %d:%ld,%ld", i, p.x, p.y);
        }
        printf("\n");
        printf("LogicalToPhysicalPointForPerMonitorDPI");
        for (i = 1; i <= 14; i++) {
            POINT p = {i, i};
            aware_thread();
            LogicalToPhysicalPointForPerMonitorDPI(w, &p);
            printf(" %d:%ld,%ld", i, p.x, p.y);
        }
        printf("\n");
        unaware_thread();
        DestroyWindow(w);
    }
    aware_thread();
    SystemParametersInfoW(0x9F, 0, NULL, SPIF_SENDCHANGE);
    ChangeDisplaySettingsW(NULL, 0);
}

int main(int argc, char **argv) {
    WNDCLASSW wc;
    int i;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"dpi23";
    RegisterClassW(&wc);
    setvbuf(stdout, NULL, _IONBF, 0);
    state("start");
    if (argc == 1) {
        tables();
        return 0;
    }
    for (i = 1; i < argc; i++) {
        const char *a = argv[i];
        char label[64];
        if (strcmp(a, "state") == 0) return 0;
        if (strcmp(a, "fonts1773") == 0) {
            fonts1773();
            continue;
        }
        if (strcmp(a, "virt") == 0) {
            virtualized();
            return 0;
        }
        if (strcmp(a, "aware") == 0) {
            BOOL r = SetProcessDPIAware();
            printf("SetProcessDPIAware -> %d error %lu\n", r, GetLastError());
        } else if (strncmp(a, "ctx", 3) == 0) {
            int n = atoi(a + 3);
            BOOL r;
            SetLastError(0);
            r = SetProcessDpiAwarenessContext((DPI_AWARENESS_CONTEXT)(INT_PTR)-n);
            printf("SetProcessDpiAwarenessContext(%d) -> %d error %lu\n", -n, r, GetLastError());
        } else if (strncmp(a, "sh", 2) == 0) {
            int n = atoi(a + 2);
            HRESULT hr = SetProcessDpiAwareness((PROCESS_DPI_AWARENESS)n);
            printf("SetProcessDpiAwareness(%d) -> %08lx\n", n, (unsigned long)hr);
        } else if (strncmp(a, "thread", 6) == 0) {
            int n = atoi(a + 6);
            DPI_AWARENESS_CONTEXT old = SetThreadDpiAwarenessContext((DPI_AWARENESS_CONTEXT)(INT_PTR)-n);
            printf("SetThreadDpiAwarenessContext(%d) -> %d\n", -n, context_number(old));
        }
        snprintf(label, sizeof label, "after %s", a);
        state(label);
    }
    return 0;
}

/* The fonts of a .fon file's RT_FONT resources (an NE file): each one's
 * FNT header and its letters' average width as GdiGetCharDimensions takes
 * it ("A".."Z" "a".."z" summed, (sum + 26) / 52). Numbers only. */
static void fon1773(const char *file) {
    char path[MAX_PATH];
    snprintf(path, sizeof path, "C:\\Windows\\Fonts\\%s", file);
    FILE *f = fopen(path, "rb");
    static unsigned char d[1 << 20];
    size_t size;
    unsigned ne, table, shift, at;
    if (!f) {
        printf("fon %s missing\n", file);
        return;
    }
    size = fread(d, 1, sizeof d, f);
    fclose(f);
#define U16(o) ((unsigned)d[(o)] | (unsigned)d[(o) + 1] << 8)
    if (size < 0x40) return;
    ne = U16(0x3C) | U16(0x3E) << 16;
    if (ne + 0x40 > size || d[ne] != 'N' || d[ne + 1] != 'E') {
        printf("fon %s not NE\n", file);
        return;
    }
    table = ne + U16(ne + 0x24);
    shift = U16(table);
    at = table + 2;
    while (at + 8 <= size && U16(at) != 0) {
        unsigned type = U16(at), count = U16(at + 2), i;
        for (i = 0; i < count && at + 8 + 12 * i + 12 <= size; i++) {
            unsigned e = at + 8 + 12 * i, o = U16(e) << shift, v, first, last, entry, sum = 0, c;
            if (type != 0x8008 || o + 118 > size) continue;
            v = U16(o);
            first = d[o + 95];
            last = d[o + 96];
            entry = v >= 0x300 ? 6 : 4;
            for (c = 'A'; c <= 'z'; c++) {
                if (c > 'Z' && c < 'a') continue;
                if (c >= first && c <= last) sum += U16(o + (v >= 0x300 ? 148 : 118) + (c - first) * entry);
            }
            printf("fon %s version %x points %u vres %u hres %u ascent %u internal %u external %u weight %u charset %u pixwidth %u "
                   "pixheight %u pitch %x avg %u max %u first %u last %u letters %u base %u\n",
                   file, v, U16(o + 68), U16(o + 70), U16(o + 72), U16(o + 74), U16(o + 76), U16(o + 78), U16(o + 83), d[o + 85],
                   U16(o + 86), U16(o + 88), d[o + 90], U16(o + 91), U16(o + 93), first, last, sum, (sum + 26) / 52);
        }
        at += 8 + 12 * count;
    }
#undef U16
}

/* A dialog from a template in memory: its base units by MapDialogRect and
 * its font. */
static INT_PTR CALLBACK dialog1773(HWND h, UINT m, WPARAM w, LPARAM l) {
    (void)h; (void)m; (void)w; (void)l;
    return FALSE;
}

static void dialog_units1773(const char *label, int font, const wchar_t *face, WORD points) {
    static WORD t[256];
    int n = 0, k;
    DLGTEMPLATE *d = (DLGTEMPLATE *)t;
    HWND h;
    memset(t, 0, sizeof t);
    d->style = WS_POPUP | WS_CAPTION | (font ? DS_SETFONT : 0) | (font == 2 ? DS_FIXEDSYS : 0);
    d->cx = 100;
    d->cy = 50;
    n = sizeof(DLGTEMPLATE) / 2;
    t[n++] = 0; /* menu */
    t[n++] = 0; /* class */
    t[n++] = 0; /* title */
    if (font) {
        t[n++] = points;
        for (k = 0; face[k]; k++) t[n++] = face[k];
        t[n++] = 0;
    }
    h = CreateDialogIndirectParamW(GetModuleHandleW(NULL), d, NULL, dialog1773, 0);
    if (!h) {
        printf("dialog %s failed %lu\n", label, GetLastError());
        return;
    }
    {
        RECT r = {0, 0, 4, 8}, big = {0, 0, 400, 800};
        HFONT f = (HFONT)SendMessageW(h, WM_GETFONT, 0, 0);
        LOGFONTW lf = {0};
        if (f) GetObjectW(f, sizeof lf, &lf);
        MapDialogRect(h, &r);
        MapDialogRect(h, &big);
        printf("dialog %s units %ld %ld big %ld %ld font %d %ld %ls\n", label, r.right, r.bottom, big.right, big.bottom, f != NULL, lf.lfHeight,
               lf.lfFaceName);
    }
    DestroyWindow(h);
}

/* The stock fonts, the dialog base units and the System font files
 * (#1773): GetObject's LOGFONT and the realized TEXTMETRIC of each stock
 * font, GetDialogBaseUnits, a dialog's units without a font, with "MS
 * Shell Dlg" 8 and with DS_FIXEDSYS, the font files GDI is set up with
 * (GRE_Initialize) and the FNT headers of the System, fixed and OEM fonts
 * at 96 (vga) and 120 (8514) DPI.
 *   stock N HEIGHT WIDTH WEIGHT CHARSET PITCH "FACE" tm HEIGHT ASCENT AVE MAX WEIGHT PITCH CHARSET letters CX
 *   base HEX
 *   dialog LABEL units X Y big X Y font HAS HEIGHT FACE
 *   gre NAME VALUE
 *   fon FILE ... */
static void fonts1773(void) {
    static const int stock[] = {OEM_FIXED_FONT, ANSI_FIXED_FONT, ANSI_VAR_FONT, SYSTEM_FONT, DEVICE_DEFAULT_FONT, SYSTEM_FIXED_FONT, DEFAULT_GUI_FONT};
    static const char *files[] = {"vgasys.fon", "8514sys.fon", "vgafix.fon", "8514fix.fon", "vgaoem.fon", "8514oem.fon"};
    static const wchar_t letters[] = L"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    HDC dc = GetDC(NULL);
    HKEY key;
    int i;
    printf("[fonts1773] dpi %u\n", GetDpiForSystem());
    for (i = 0; i < (int)(sizeof stock / sizeof stock[0]); i++) {
        LOGFONTW lf = {0};
        TEXTMETRICW tm = {0};
        SIZE sz = {0};
        HGDIOBJ old;
        GetObjectW(GetStockObject(stock[i]), sizeof lf, &lf);
        old = SelectObject(dc, GetStockObject(stock[i]));
        GetTextMetricsW(dc, &tm);
        GetTextExtentPoint32W(dc, letters, 52, &sz);
        SelectObject(dc, old);
        printf("stock %d %ld %ld %ld %u %u \"%ls\" tm %ld %ld %ld %ld %ld %u %u letters %ld\n", stock[i], lf.lfHeight, lf.lfWidth, lf.lfWeight,
               lf.lfCharSet, lf.lfPitchAndFamily, lf.lfFaceName, tm.tmHeight, tm.tmAscent, tm.tmAveCharWidth, tm.tmMaxCharWidth, tm.tmWeight,
               tm.tmPitchAndFamily, tm.tmCharSet, sz.cx);
    }
    ReleaseDC(NULL, dc);
    printf("base %08lx\n", (unsigned long)GetDialogBaseUnits());
    dialog_units1773("none", 0, L"", 0);
    dialog_units1773("shell8", 1, L"MS Shell Dlg", 8);
    dialog_units1773("fixedsys", 2, L"MS Shell Dlg", 8);
    if (RegOpenKeyExW(HKEY_LOCAL_MACHINE, L"SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\GRE_Initialize", 0, KEY_READ, &key) == 0) {
        DWORD index;
        for (index = 0;; index++) {
            wchar_t name[256], value[512];
            DWORD nl = 256, vl = sizeof value, kind = 0;
            if (RegEnumValueW(key, index, name, &nl, NULL, &kind, (BYTE *)value, &vl)) break;
            if (kind == REG_SZ) printf("gre %ls %ls\n", name, value);
            else if (kind == REG_DWORD) printf("gre %ls %lu\n", name, *(DWORD *)value);
        }
        RegCloseKey(key);
    }
    for (i = 0; i < (int)(sizeof files / sizeof files[0]); i++) fon1773(files[i]);
}
