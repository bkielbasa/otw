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
 *                        threadN (SetThreadDpiAwarenessContext(-N))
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
