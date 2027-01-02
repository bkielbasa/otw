/* #2815: what EnumDisplayMonitors returns, leaves in GetLastError and
 * passes to its callback across screen, monitor, window, memory, printer,
 * metafile, information and invalid DCs, clip rectangles and callbacks.
 *
 *   cl /nologo /W3 enummon2815.c user32.lib gdi32.lib winspool.lib
 */
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <winspool.h>
#include <stdio.h>
#include <string.h>

struct seen {
    HDC given;
    int count;
    int stop;
    int ret_val;
};

static BOOL CALLBACK cb(HMONITOR m, HDC dc, LPRECT r, LPARAM p) {
    struct seen *s = (struct seen *)p;
    printf(" cb{m=%d dc=%s rect=%ld,%ld,%ld,%ld}",
        m != NULL,
        dc == NULL ? "null" : (dc == s->given ? "same" : "other"),
        r->left, r->top, r->right, r->bottom);
    if (dc && dc != s->given) {
        RECT clip = { 0 };
        POINT org = { -1, -1 };
        int box = GetClipBox(dc, &clip);
        GetDCOrgEx(dc, &org);
        printf("[type=%lu box=%d:%ld,%ld,%ld,%ld org=%ld,%ld]",
            GetObjectType(dc), box, clip.left, clip.top, clip.right, clip.bottom, org.x, org.y);
    }
    s->count++;
    return s->stop ? s->ret_val : TRUE;
}

static void probe_ex(const char *label, HDC dc, const RECT *clip, MONITORENUMPROC fn, int stop, int ret_val) {
    struct seen s;
    BOOL ok = -1;
    DWORD err;
    DWORD exc = 0;
    s.given = dc;
    s.count = 0;
    s.stop = stop;
    s.ret_val = ret_val;
    printf("%s:", label);
    SetLastError(0xDEADBEEF);
    __try {
        ok = EnumDisplayMonitors(dc, clip, fn, (LPARAM)&s);
        err = GetLastError();
    } __except (exc = GetExceptionCode(), EXCEPTION_EXECUTE_HANDLER) {
        err = GetLastError();
    }
    if (exc)
        printf(" -> exc=0x%08lx error=%lu count=%d\n", exc, err, s.count);
    else
        printf(" -> ret=%d error=%lu count=%d\n", ok, err, s.count);
}

static void probe(const char *label, HDC dc, const RECT *clip) {
    probe_ex(label, dc, clip, cb, 0, TRUE);
}

static const WCHAR *wide(const char *s, WCHAR *out) {
    if (!s) return NULL;
    MultiByteToWideChar(CP_ACP, 0, s, -1, out, 128);
    return out;
}

static void probe_created(const char *fn, const char *driver, const char *device) {
    WCHAR a[128], b[128];
    char label[160];
    HDC dc;
    int ic = fn[6] == 'I', w = fn[strlen(fn) - 1] == 'W';
    if (w)
        dc = (ic ? CreateICW : CreateDCW)(wide(driver, a), wide(device, b), NULL, NULL);
    else
        dc = (ic ? CreateICA : CreateDCA)(driver, device, NULL, NULL);
    snprintf(label, sizeof label, "%s(%s,%s) made=%d",
        fn, driver ? (driver[0] ? driver : "\"\"") : "NULL",
        device ? (device[0] ? device : "\"\"") : "NULL", dc != NULL);
    if (dc) {
        probe(label, dc, NULL);
        DeleteDC(dc);
    } else {
        printf("%s\n", label);
    }
}

int main(void) {
    HDC screen, wscreen, mem0, mems, bmp_dc, emf_dc, wmf_dc, disp_dc, mon_dc, disp_ic;
    HBITMAP bmp;
    HENHMETAFILE emf;
    HMETAFILE wmf;
    HWND vis, hid, off, child, msgw;
    PAINTSTRUCT ps;
    HDC paint_dc;
    RECT inside = { 10, 20, 100, 200 };
    RECT outside = { 2000, 2000, 2100, 2100 };
    RECT empty = { 100, 100, 100, 100 };
    RECT inverted = { 200, 200, 100, 100 };
    BYTE pbuf[4096];
    DWORD needed = 0, returned = 0;

    setvbuf(stdout, NULL, _IONBF, 0);
    printf("width=%d\n", (int)sizeof(void *) * 8);

    probe("NULL", NULL, NULL);
    screen = GetDC(NULL);
    probe("GetDC(NULL)", screen, NULL);
    ReleaseDC(NULL, screen);

    wscreen = GetWindowDC(NULL);
    probe("GetWindowDC(NULL)", wscreen, NULL);
    ReleaseDC(NULL, wscreen);

    vis = CreateWindowExA(0, "STATIC", "vis", WS_POPUP | WS_VISIBLE, 10, 20, 200, 150, 0, 0, 0, 0);
    child = CreateWindowExA(0, "STATIC", "ch", WS_CHILD | WS_VISIBLE, 5, 6, 50, 40, vis, 0, 0, 0);
    hid = CreateWindowExA(0, "STATIC", "hid", WS_POPUP, 10, 20, 200, 150, 0, 0, 0, 0);
    off = CreateWindowExA(0, "STATIC", "off", WS_POPUP | WS_VISIBLE, 5000, 5000, 200, 150, 0, 0, 0, 0);
    msgw = CreateWindowExA(0, "STATIC", "msg", 0, 0, 0, 0, 0, HWND_MESSAGE, 0, 0, 0);

    {
        HDC dc = GetDC(vis);
        probe("GetDC(visible)", dc, NULL);
        ReleaseDC(vis, dc);
        probe("GetDC(visible) after ReleaseDC", dc, NULL);
    }
    {
        HDC dc = GetWindowDC(vis);
        probe("GetWindowDC(visible)", dc, NULL);
        ReleaseDC(vis, dc);
    }
    {
        HDC dc = GetDC(child);
        probe("GetDC(child)", dc, NULL);
        ReleaseDC(child, dc);
    }
    {
        HDC dc = GetDC(hid);
        probe("GetDC(hidden)", dc, NULL);
        ReleaseDC(hid, dc);
    }
    {
        HDC dc = GetDC(off);
        probe("GetDC(offscreen)", dc, NULL);
        ReleaseDC(off, dc);
    }
    {
        HDC dc = GetDC(msgw);
        probe("GetDC(HWND_MESSAGE)", dc, NULL);
        ReleaseDC(msgw, dc);
    }
    InvalidateRect(vis, NULL, TRUE);
    paint_dc = BeginPaint(vis, &ps);
    probe("BeginPaint(visible)", paint_dc, NULL);
    EndPaint(vis, &ps);

    {
        static const char *fns[] = { "CreateDCA", "CreateDCW", "CreateICA", "CreateICW" };
        static const char *pairs[][2] = {
            { "DISPLAY", NULL },
            { "DISPLAY", "" },
            { "DISPLAY", "DISPLAY" },
            { "DISPLAY", "nothing" },
            { "display", NULL },
            { "\\\\.\\DISPLAY1", NULL },
            { NULL, "\\\\.\\DISPLAY1" },
            { "\\\\.\\DISPLAY1", "\\\\.\\DISPLAY1" },
            { "DISPLAY", "\\\\.\\DISPLAY1" },
            { "\\\\.\\DISPLAY1", "DISPLAY" },
            { "\\\\.\\display1", NULL },
            { "WINSPOOL", "\\\\.\\DISPLAY1" },
        };
        int f, i;
        for (f = 0; f < 4; f++)
            for (i = 0; i < (int)(sizeof pairs / sizeof pairs[0]); i++)
                probe_created(fns[f], pairs[i][0], pairs[i][1]);
    }

    screen = GetDC(NULL);
    mem0 = CreateCompatibleDC(NULL);
    probe("CreateCompatibleDC(NULL)", mem0, NULL);
    mems = CreateCompatibleDC(screen);
    probe("CreateCompatibleDC(screen)", mems, NULL);
    bmp_dc = CreateCompatibleDC(screen);
    bmp = CreateCompatibleBitmap(screen, 100, 100);
    SelectObject(bmp_dc, bmp);
    probe("CreateCompatibleDC(100x100)", bmp_dc, NULL);
    DeleteDC(bmp_dc);
    DeleteObject(bmp);
    DeleteDC(mems);
    DeleteDC(mem0);
    ReleaseDC(NULL, screen);

    emf_dc = CreateEnhMetaFileA(NULL, NULL, NULL, NULL);
    probe("CreateEnhMetaFileA", emf_dc, NULL);
    emf = CloseEnhMetaFile(emf_dc);
    DeleteEnhMetaFile(emf);

    wmf_dc = CreateMetaFileA(NULL);
    probe("CreateMetaFileA", wmf_dc, NULL);
    wmf = CloseMetaFile(wmf_dc);
    DeleteMetaFile(wmf);

    if (EnumPrintersA(PRINTER_ENUM_LOCAL, NULL, 1, pbuf, sizeof pbuf, &needed, &returned) && returned > 0) {
        PRINTER_INFO_1A *pi = (PRINTER_INFO_1A *)pbuf;
        HDC pdc = CreateDCA("WINSPOOL", pi->pName, NULL, NULL);
        HDC pic = CreateICA("WINSPOOL", pi->pName, NULL, NULL);
        printf("printer found=%d dc=%d ic=%d\n", 1, pdc != NULL, pic != NULL);
        if (pdc) { probe("printer CreateDCA", pdc, NULL); DeleteDC(pdc); }
        if (pic) { probe("printer CreateICA", pic, NULL); DeleteDC(pic); }
    } else {
        printf("printer found=0\n");
    }

    probe("invalid 0x12345678", (HDC)(INT_PTR)0x12345678, NULL);
    disp_dc = CreateDCA("DISPLAY", NULL, NULL, NULL);
    DeleteDC(disp_dc);
    probe("deleted CreateDCA(DISPLAY)", disp_dc, NULL);

    {
        HWND temp = CreateWindowExA(0, "STATIC", "tmp", WS_POPUP | WS_VISIBLE, 10, 20, 100, 100, 0, 0, 0, 0);
        HDC dc = GetDC(temp);
        DestroyWindow(temp);
        probe("GetDC after DestroyWindow", dc, NULL);
    }

    disp_dc = CreateDCA("DISPLAY", NULL, NULL, NULL);
    mon_dc = CreateDCA("\\\\.\\DISPLAY1", NULL, NULL, NULL);
    disp_ic = CreateICA("DISPLAY", NULL, NULL, NULL);

    probe("NULL + clip inside", NULL, &inside);
    probe("NULL + clip outside", NULL, &outside);
    probe("NULL + clip empty", NULL, &empty);
    probe("NULL + clip inverted", NULL, &inverted);
    probe("DISPLAY DC + clip inside", disp_dc, &inside);
    probe("DISPLAY DC + clip outside", disp_dc, &outside);
    probe("DISPLAY1 DC + clip inside", mon_dc, &inside);
    probe("DISPLAY IC + clip inside", disp_ic, &inside);

    probe_ex("NULL + cb returns 0", NULL, NULL, cb, 1, 0);
    probe_ex("NULL + cb returns 2", NULL, NULL, cb, 1, 2);
    probe_ex("DISPLAY1 DC + cb NULL", mon_dc, NULL, NULL, 0, 1);
    probe_ex("DISPLAY IC + cb NULL", disp_ic, NULL, NULL, 0, 1);
    probe_ex("NULL + cb NULL", NULL, NULL, NULL, 0, 1);
    probe_ex("invalid DC + cb NULL", (HDC)(INT_PTR)0x12345678, NULL, NULL, 0, 1);
    probe("NULL + bad clip ptr", NULL, (const RECT *)(INT_PTR)1);
    probe("DISPLAY1 DC + bad clip ptr", mon_dc, (const RECT *)(INT_PTR)1);

    DeleteDC(disp_ic);
    DeleteDC(mon_dc);
    DeleteDC(disp_dc);
    DestroyWindow(msgw);
    DestroyWindow(off);
    DestroyWindow(hid);
    DestroyWindow(vis);
    return 0;
}
