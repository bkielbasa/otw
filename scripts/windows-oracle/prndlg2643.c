/* What Windows' print, page setup, find and replace dialogs answer, and
 * what they write into the caller's structures (#2643).
 *
 *   prndlg2643.exe GROUP [CASE]
 *     GROUP: sizes quiet-ex quiet-pd quiet-ps quiet-fr printex print setup
 *     find jobs; CASE: only that one of printex (27), print (28) or setup
 *     (14), so that a dialog that never ends costs one case.
 *
 * - sizes: the structures' sizes and offsets.
 * - quiet: what is answered with no dialog: wrong sizes, no owner,
 *   PD_RETURNDEFAULT and PSD_RETURNDEFAULT, the DEVMODE and DEVNAMES made.
 * - printex, print, setup, find: the dialog comes up; a thread writes its
 *   controls down (ids, classes, places, never the texts), sets some and
 *   presses a button. What the callbacks, hooks and the owner are told.
 * - jobs: GetJob with no job there.
 *
 * Results are followed by CommDlgExtendedError or GetLastError (set to
 * 48879 before the call). Nothing is printed: no StartDoc is made.
 *
 * cl /nologo /W3 /MT prndlg2643.c user32.lib gdi32.lib comdlg32.lib winspool.lib ole32.lib
 */
#define _CRT_SECURE_NO_WARNINGS
#define _WIN32_WINNT 0x0A00
#define COBJMACROS
#include <windows.h>
#include <initguid.h>
#include <ole2.h>
#include <ocidl.h>
#include <commdlg.h>
#include <dlgs.h>
#include <winspool.h>
#include <stdio.h>
#include <stdlib.h>
#include <stddef.h>
#include <string.h>

static HWND owner;
static UINT find_message, help_message;
static volatile LONG deadline;
static int find_wide;

/* ── What is written down ─────────────────────────────────────────────── */

static void devmode(const char *what, HGLOBAL h, int wide) {
    if (!h) { printf("  %s devmode: none\n", what); return; }
    if (wide) {
        DEVMODEW *d = GlobalLock(h);
        printf("  %s devmode: flags=%x whole=%d spec=%x size=%d fields=%lx orient=%d paper=%d copies=%d collate=%d\n", what, GlobalFlags(h) & 0xff00,
               GlobalSize(h) >= (SIZE_T)d->dmSize + d->dmDriverExtra, d->dmSpecVersion, d->dmSize, d->dmFields, d->dmOrientation, d->dmPaperSize, d->dmCopies, d->dmCollate);
    } else {
        DEVMODEA *d = GlobalLock(h);
        printf("  %s devmode: flags=%x whole=%d spec=%x size=%d fields=%lx orient=%d paper=%d copies=%d collate=%d\n", what, GlobalFlags(h) & 0xff00,
               GlobalSize(h) >= (SIZE_T)d->dmSize + d->dmDriverExtra, d->dmSpecVersion, d->dmSize, d->dmFields, d->dmOrientation, d->dmPaperSize, d->dmCopies, d->dmCollate);
    }
    GlobalUnlock(h);
}

static void devnames(const char *what, HGLOBAL h, int wide) {
    DEVNAMES *d;
    if (!h) { printf("  %s devnames: none\n", what); return; }
    d = GlobalLock(h);
    printf("  %s devnames: flags=%x size=%d driver@%d device@%d output@%d default=%d ", what, GlobalFlags(h) & 0xff00, (int)GlobalSize(h),
           d->wDriverOffset, d->wDeviceOffset, d->wOutputOffset, d->wDefault);
    if (wide) printf("[%ls][%ls][%ls]\n", (WCHAR *)d + d->wDriverOffset, (WCHAR *)d + d->wDeviceOffset, (WCHAR *)d + d->wOutputOffset);
    else printf("[%s][%s][%s]\n", (char *)d + d->wDriverOffset, (char *)d + d->wDeviceOffset, (char *)d + d->wOutputOffset);
    GlobalUnlock(h);
}

static void dc(HDC h) {
    if (!h) { printf("  dc: none\n"); return; }
    printf("  dc: technology=%d type=%lu\n", GetDeviceCaps(h, TECHNOLOGY), GetObjectType(h));
}

static void drop(HGLOBAL *mode, HGLOBAL *names) {
    if (*mode) GlobalFree(*mode);
    if (*names) GlobalFree(*names);
    *mode = *names = NULL;
}

/* ── The dialog's visitor ─────────────────────────────────────────────── */

typedef struct { UINT id; UINT msg; WPARAM w; const char *text; } Step;
typedef struct { const char *name; int dump; const Step *steps; } Visit;

static HWND found;

static BOOL CALLBACK look(HWND h, LPARAM l) {
    WCHAR class[64];
    DWORD pid;
    (void)l;
    GetWindowThreadProcessId(h, &pid);
    if (pid != GetCurrentProcessId() || !IsWindowVisible(h)) return TRUE;
    GetClassNameW(h, class, 64);
    if (wcscmp(class, L"#32770")) return TRUE;
    found = h;
    return FALSE;
}

static BOOL CALLBACK control(HWND h, LPARAM l) {
    WCHAR class[64];
    RECT r;
    HWND top = (HWND)l, parent = GetParent(h);
    int depth = 0;
    for (; parent && parent != top; parent = GetParent(parent)) depth++;
    GetClassNameW(h, class, 64);
    GetWindowRect(h, &r);
    MapWindowPoints(NULL, top, (POINT *)&r, 2);
    printf("  control %lx: depth=%d class=%ls style=%08lx at=%ld,%ld size=%ldx%ld visible=%d enabled=%d", (long)GetWindowLongW(h, GWL_ID), depth, class,
           (long)GetWindowLongW(h, GWL_STYLE), r.left, r.top, r.right - r.left, r.bottom - r.top, IsWindowVisible(h), IsWindowEnabled(h));
    if (!wcscmp(class, L"Button")) printf(" check=%d", (int)SendMessageW(h, BM_GETCHECK, 0, 0));
    if (!wcscmp(class, L"Edit")) {
        char text[64] = "";
        SendMessageA(h, WM_GETTEXT, 64, (LPARAM)text);
        printf(" text=[%s] limit=%d", text, (int)SendMessageW(h, EM_GETLIMITTEXT, 0, 0));
    }
    printf("\n");
    return TRUE;
}

typedef struct { UINT id; HWND hwnd; } Want;

static BOOL CALLBACK by_id(HWND h, LPARAM l) {
    Want *w = (Want *)l;
    if ((UINT)GetWindowLongW(h, GWL_ID) == w->id && IsWindowVisible(h)) { w->hwnd = h; return FALSE; }
    return TRUE;
}

/* The other windows of this process: a message box is written down (its
 * buttons' ids) and closed with OK. */
static HWND told[16];
static int tolds;
static volatile LONG done;
static int only = -1;

static BOOL CALLBACK other(HWND h, LPARAM l) {
    WCHAR class[64];
    DWORD pid;
    int i;
    GetWindowThreadProcessId(h, &pid);
    if (pid != GetCurrentProcessId() || !IsWindowVisible(h) || h == found || h == owner) return TRUE;
    GetClassNameW(h, class, 64);
    for (i = 0; i < tolds; i++) if (told[i] == h) break;
    if (i == tolds && tolds < 16) {
        told[tolds++] = h;
        printf("  over it: class=%ls style=%08lx overdialog=%d\n", class, (long)GetWindowLongW(h, GWL_STYLE), GetAncestor(GetWindow(h, GW_OWNER), GA_ROOT) == found);
        if (l) EnumChildWindows(h, control, (LPARAM)h);
    }
    if (!wcscmp(class, L"#32770")) PostMessageW(h, WM_COMMAND, IDOK, 0);
    return TRUE;
}

static void boxes(int dump) { EnumWindows(other, dump); Sleep(300); }

static DWORD WINAPI visitor(void *p) {
    const Visit *v = p;
    const Step *s;
    RECT client;
    int i;
    found = NULL;
    for (i = 0; i < 100 && !found && !done; i++) { Sleep(100); EnumWindows(look, 0); }
    if (!found && done) return 0;
    if (!found) { printf("  no dialog came up\n"); return 0; }
    Sleep(1500);
    GetClientRect(found, &client);
    printf("  dialog: client=%ldx%ld style=%08lx ex=%08lx owned=%d ownerenabled=%d focus=", client.right, client.bottom,
           (long)GetWindowLongW(found, GWL_STYLE), (long)GetWindowLongW(found, GWL_EXSTYLE), GetWindow(found, GW_OWNER) == owner, IsWindowEnabled(owner));
    {
        GUITHREADINFO info = {sizeof info};
        GetGUIThreadInfo(GetWindowThreadProcessId(found, NULL), &info);
        printf("%lx\n", info.hwndFocus ? (long)GetWindowLongW(info.hwndFocus, GWL_ID) : -1);
    }
    if (v->dump) EnumChildWindows(found, control, (LPARAM)found);
    for (s = v->steps; s->msg; s++) {
        Want w = {s->id, NULL};
        HWND on;
        if (s->id == 0xFFFF) w.hwnd = found; else EnumChildWindows(found, by_id, (LPARAM)&w);
        on = w.hwnd;
        if (!on) { printf("  step: no control %x\n", s->id); continue; }
        printf("  step: %x msg=%x w=%x enabled=%d\n", s->id, s->msg, (unsigned)s->w, IsWindowEnabled(on));
        if (s->msg == WM_SETTEXT) SendMessageA(on, WM_SETTEXT, 0, (LPARAM)s->text);
        else if (s->msg == BM_CLICK) PostMessageW(on, BM_CLICK, 0, 0);
        else SendMessageW(on, s->msg, s->w, 0);
        Sleep(600);
        boxes(1);
    }
    /* Until it is over: what else is up is closed, then the dialog. */
    for (i = 0; i < 20 && !done; i++) {
        Sleep(500);
        if (done) break;
        boxes(1);
        if (i > 5 && IsWindow(found)) { printf("  still up: cancelled\n"); PostMessageW(found, WM_COMMAND, IDCANCEL, 0); }
    }
    return 0;
}

static HANDLE visit(const Visit *v) {
    printf("case %s\n", v->name);
    done = 0;
    deadline = GetTickCount() + 30000;
    return CreateThread(NULL, 0, visitor, (void *)v, 0, NULL);
}

static void visited(HANDLE thread) {
    done = 1;
    WaitForSingleObject(thread, 15000);
    CloseHandle(thread);
    deadline = 0;
}

static DWORD WINAPI watchdog(void *p) {
    (void)p;
    for (;;) {
        LONG d = deadline;
        Sleep(500);
        if (d && (LONG)(GetTickCount() - d) > 0) { printf("  STUCK: given up\n"); fflush(stdout); ExitProcess(3); }
    }
}

/* ── The owner ────────────────────────────────────────────────────────── */

static LRESULT CALLBACK owner_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == find_message && m) {
        FINDREPLACEW *f = (FINDREPLACEW *)l;
        printf("  told: findmsgstring w=%x flags=%lx", (unsigned)w, f->Flags);
        if (find_wide) printf(" find=[%ls]", f->lpstrFindWhat); else printf(" find=[%s]", (char *)f->lpstrFindWhat);
        if (f->lpstrReplaceWith) { if (find_wide) printf(" with=[%ls]", f->lpstrReplaceWith); else printf(" with=[%s]", (char *)f->lpstrReplaceWith); }
        printf("\n");
        if (f->Flags & FR_DIALOGTERM) PostThreadMessageW(GetCurrentThreadId(), WM_APP, 0, 0);
        return 0;
    }
    if (m == help_message && m) { printf("  told: helpmsgstring\n"); return 0; }
    return DefWindowProcW(h, m, w, l);
}

/* ── PrintDlgEx ───────────────────────────────────────────────────────── */

typedef struct { IPrintDialogCallbackVtbl *v; IObjectWithSiteVtbl *site; int moves; } Callback;
static IPrintDialogServices *services;

static HRESULT STDMETHODCALLTYPE cb_qi(IPrintDialogCallback *t, REFIID iid, void **out) {
    Callback *c = (Callback *)t;
    if (IsEqualGUID(iid, &IID_IUnknown) || IsEqualGUID(iid, &IID_IPrintDialogCallback)) { printf("  callback: query %s\n", IsEqualGUID(iid, &IID_IUnknown) ? "unknown" : "callback"); *out = t; return S_OK; }
    if (IsEqualGUID(iid, &IID_IObjectWithSite)) { printf("  callback: query site\n"); *out = &c->site; return S_OK; }
    printf("  callback: query %08lx\n", iid->Data1);
    *out = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE cb_ref(IPrintDialogCallback *t) { (void)t; return 2; }
static void ask_services(void) {
    WCHAR name[256];
    BYTE mode[8192];
    UINT n;
    HRESULT hr;
    if (!services) return;
    n = 256; hr = services->lpVtbl->GetCurrentPrinterName(services, name, &n); printf("    services: name %08lx n=%u [%ls]\n", hr, n, hr == S_OK && n ? name : L"");
    n = 256; hr = services->lpVtbl->GetCurrentPortName(services, name, &n); printf("    services: port %08lx n=%u [%ls]\n", hr, n, hr == S_OK && n ? name : L"");
    n = sizeof mode; hr = services->lpVtbl->GetCurrentDevMode(services, (DEVMODEW *)mode, &n);printf("    services: devmode %08lx some=%d\n", hr, n >= 220);
}
static HRESULT STDMETHODCALLTYPE cb_init(IPrintDialogCallback *t) { (void)t; printf("  callback: initdone\n"); ask_services(); return S_FALSE; }
static HRESULT STDMETHODCALLTYPE cb_change(IPrintDialogCallback *t) { (void)t; printf("  callback: selectionchange\n"); return S_FALSE; }
static HRESULT STDMETHODCALLTYPE cb_message(IPrintDialogCallback *t, HWND h, UINT m, WPARAM w, LPARAM l, LRESULT *r) {
    (void)t; (void)h; (void)l; (void)r;
    if (m == WM_INITDIALOG || m == WM_COMMAND || m == WM_NOTIFY || m == WM_DESTROY) printf("  callback: message %x w=%x\n", m, m == WM_COMMAND ? (unsigned)w : 0);
    return S_FALSE;
}
static HRESULT STDMETHODCALLTYPE site_qi(IObjectWithSite *t, REFIID iid, void **out) { return cb_qi((IPrintDialogCallback *)((char *)t - offsetof(Callback, site)), iid, out); }
static ULONG STDMETHODCALLTYPE site_ref(IObjectWithSite *t) { (void)t; return 2; }
static HRESULT STDMETHODCALLTYPE site_set(IObjectWithSite *t, IUnknown *site) {
    (void)t;
    printf("  callback: setsite %s\n", site ? "some" : "null");
    services = NULL;
    if (site) printf("    services: query %08lx\n", IUnknown_QueryInterface(site, &IID_IPrintDialogServices, (void **)&services));
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE site_get(IObjectWithSite *t, REFIID iid, void **out) { (void)t; (void)iid; *out = NULL; return E_NOTIMPL; }
static IPrintDialogCallbackVtbl cb_vtbl = {cb_qi, cb_ref, cb_ref, cb_init, cb_change, cb_message};
static IObjectWithSiteVtbl site_vtbl = {site_qi, site_ref, site_ref, site_set, site_get};
static Callback callback = {&cb_vtbl, &site_vtbl, 0};

static PRINTPAGERANGE ranges[4];

static PRINTDLGEXW ex(DWORD flags) {
    PRINTDLGEXW p;
    memset(&p, 0, sizeof p);
    memset(ranges, 0, sizeof ranges);
    p.lStructSize = sizeof p;
    p.hwndOwner = owner;
    p.Flags = flags;
    p.nMaxPageRanges = 4;
    p.lpPageRanges = ranges;
    p.nPageRanges = 1;
    ranges[0].nFromPage = 2;
    ranges[0].nToPage = 3;
    p.nMinPage = 1;
    p.nMaxPage = 9;
    p.nCopies = 1;
    p.nStartPage = START_PAGE_GENERAL;
    p.dwResultAction = 0x77;
    return p;
}

static void ex_run(const char *name, PRINTDLGEXW *p, int wide) {
    HRESULT hr;
    if (name) printf("case %s\n", name);
    hr = 0;
    __try { hr = wide ? PrintDlgExW(p) : PrintDlgExA((PRINTDLGEXA *)p); } __except (1) { printf("  raised %08lx\n", GetExceptionCode()); }
    printf("  answer %08lx error=%lx\n", hr, CommDlgExtendedError());
    if (!p || p->lStructSize != sizeof *p) return;
    printf("  out: action=%lu flags=%lx flags2=%lx excl=%lx copies=%lu ranges=%lu %lu-%lu %lu-%lu\n", p->dwResultAction, p->Flags, p->Flags2, p->ExclusionFlags, p->nCopies, p->nPageRanges,
           ranges[0].nFromPage, ranges[0].nToPage, ranges[1].nFromPage, ranges[1].nToPage);
    devmode("out", p->hDevMode, wide);
    devnames("out", p->hDevNames, wide);
    dc(p->hDC);
    if (p->hDC) DeleteDC(p->hDC);
    p->hDC = NULL;
}

/* A devmode of the default printer's, turned to landscape. */
static HGLOBAL turned(int wide) {
    HGLOBAL h = NULL;
    if (wide) {
        PRINTDLGW p; DEVMODEW *d;
        memset(&p, 0, sizeof p); p.lStructSize = sizeof p; p.Flags = PD_RETURNDEFAULT;
        if (!PrintDlgW(&p)) return NULL;
        h = p.hDevMode; d = GlobalLock(h); d->dmOrientation = 2; d->dmFields |= DM_ORIENTATION | DM_COPIES; d->dmCopies = 3; GlobalUnlock(h);
        GlobalFree(p.hDevNames);
    } else {
        PRINTDLGA p; DEVMODEA *d;
        memset(&p, 0, sizeof p); p.lStructSize = sizeof p; p.Flags = PD_RETURNDEFAULT;
        if (!PrintDlgA(&p)) return NULL;
        h = p.hDevMode; d = GlobalLock(h); d->dmOrientation = 2; d->dmFields |= DM_ORIENTATION | DM_COPIES; d->dmCopies = 3; GlobalUnlock(h);
        GlobalFree(p.hDevNames);
    }
    return h;
}

static void quiet_ex(void) {
    PRINTDLGEXW p;
    ex_run("ex-null", NULL, 1);
    p = ex(PD_RETURNDEFAULT); p.lStructSize--; ex_run("ex-size-less", &p, 1);
    p = ex(PD_RETURNDEFAULT); p.lStructSize++; ex_run("ex-size-more", &p, 1);
    p = ex(PD_RETURNDEFAULT); ex_run("ex-default", &p, 1); drop(&p.hDevMode, &p.hDevNames);
    p = ex(PD_RETURNDEFAULT); ex_run("ex-default-a", &p, 0); drop(&p.hDevMode, &p.hDevNames);
    p = ex(PD_RETURNDEFAULT | PD_RETURNDC); ex_run("ex-default-dc", &p, 1); drop(&p.hDevMode, &p.hDevNames);
    p = ex(PD_RETURNDEFAULT | PD_RETURNIC); ex_run("ex-default-ic", &p, 1); drop(&p.hDevMode, &p.hDevNames);
    p = ex(PD_RETURNDEFAULT); p.hwndOwner = NULL; ex_run("ex-default-noowner", &p, 1); drop(&p.hDevMode, &p.hDevNames);
    p = ex(PD_RETURNDEFAULT); p.hwndOwner = (HWND)(UINT_PTR)0x7777; ex_run("ex-default-badowner", &p, 1); drop(&p.hDevMode, &p.hDevNames);
    p = ex(PD_RETURNDEFAULT); p.hDevMode = turned(1); ex_run("ex-default-devmode", &p, 1); drop(&p.hDevMode, &p.hDevNames);
    p = ex(PD_RETURNDEFAULT); p.nStartPage = 5; ex_run("ex-default-startpage", &p, 1); drop(&p.hDevMode, &p.hDevNames);
    p = ex(PD_RETURNDEFAULT); p.nMaxPageRanges = 0; p.lpPageRanges = NULL; ex_run("ex-default-noranges", &p, 1); drop(&p.hDevMode, &p.hDevNames);
    p = ex(PD_RETURNDEFAULT | PD_NOPAGENUMS); p.nMaxPageRanges = 0; p.lpPageRanges = NULL; ex_run("ex-default-nopagenums", &p, 1); drop(&p.hDevMode, &p.hDevNames);
}

static void group_printex(void) {
    static const Step cancel[] = {{IDCANCEL, BM_CLICK, 0, 0}, {0, 0, 0, 0}};
    static const Step print[] = {{IDOK, BM_CLICK, 0, 0}, {0, 0, 0, 0}};
    static const Step apply[] = {{0x3021, WM_ENABLE + 0x1000, 0, 0}, {0x3021, BM_CLICK, 0, 0}, {IDCANCEL, BM_CLICK, 0, 0}, {0, 0, 0, 0}};
    static const Visit v[] = {
        {"exdlg-cancel", 1, cancel}, {"exdlg-print", 0, print}, {"exdlg-print-a", 0, print}, {"exdlg-apply", 0, apply},
        {"exdlg-callback", 0, print}, {"exdlg-pagenums-dc", 0, print}, {"exdlg-devmode", 0, print}, {"exdlg-copies", 0, print},
        {"exdlg-copies-devmode", 0, print}, {"exdlg-selection", 1, print}, {"exdlg-current", 0, print}, {"exdlg-callback-cancel", 0, cancel},
        {"ex-noowner", 0, cancel}, {"ex-noranges", 0, cancel}, {"ex-startpage", 0, cancel}, {"ex-manyranges", 0, cancel}, {"ex-minmax", 0, cancel}, {"ex-outofrange", 0, cancel},
        {"ex-norange", 0, print}, {"ex-nopagenums", 0, print}, {"ex-minzero", 0, print}, {"ex-actionzero", 0, print}, {"ex-nocopies", 0, print}, {"ex-flagsnone-a", 0, cancel},
        {"ex-instance", 0, print}, {"ex-viewer", 1, print}, {"ex-viewer-a", 0, print}};
    int i;
    for (i = only < 0 ? 0 : only; i < (only < 0 ? (int)(sizeof v / sizeof *v) : only + 1); i++) {
        PRINTDLGEXW p = ex(0);
        HANDLE t;
        if (i == 4 || i == 11) p.lpCallback = (IUnknown *)&callback;
        if (i == 5) p.Flags = PD_PAGENUMS | PD_RETURNDC;
        if (i == 6) p.hDevMode = turned(1);
        if (i == 7) { p.nCopies = 3; p.Flags = PD_COLLATE; }
        if (i == 8) { p.nCopies = 3; p.Flags = PD_USEDEVMODECOPIESANDCOLLATE | PD_COLLATE; }
        if (i == 9) p.Flags = PD_SELECTION | PD_NOPAGENUMS | PD_NOCURRENTPAGE;
        if (i == 10) p.Flags = PD_CURRENTPAGE | PD_NOSELECTION | PD_HIDEPRINTTOFILE;
        if (i == 12) p.hwndOwner = NULL;
        if (i == 13) { p.nMaxPageRanges = 0; p.lpPageRanges = NULL; }
        if (i == 14) p.nStartPage = 5;
        if (i == 15) p.nPageRanges = 5;
        if (i == 16) { p.nMinPage = 9; p.nMaxPage = 1; }
        if (i == 17) { p.Flags = PD_PAGENUMS; ranges[0].nToPage = 99; }
        if (i == 18) p.nPageRanges = 0;
        if (i == 19) { p.Flags = PD_NOPAGENUMS; p.nPageRanges = p.nMaxPageRanges = 0; p.lpPageRanges = NULL; }
        if (i == 20) p.nMinPage = 0;
        if (i == 21) p.dwResultAction = 0;
        if (i == 22) p.nCopies = 0;
        if (i == 24) p.hInstance = GetModuleHandleW(NULL);
        /* As a viewer asks: nothing selected, the copies the driver's. */
        if (i >= 25) { p.Flags = PD_USEDEVMODECOPIESANDCOLLATE | PD_COLLATE | PD_NOSELECTION | PD_NOCURRENTPAGE; p.nPageRanges = 0; p.dwResultAction = 0; }
        t = visit(&v[i]);
        ex_run(NULL, &p, i != 2 && i != 23 && i != 26);
        drop(&p.hDevMode, &p.hDevNames);
        visited(t);
    }
}

/* ── PrintDlg ─────────────────────────────────────────────────────────── */

static UINT_PTR CALLBACK print_hook(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_INITDIALOG) printf("  hook: initdialog w=%lx custdata=%d\n", (long)GetWindowLongW((HWND)w, GWL_ID), (int)((PRINTDLGW *)l)->lCustData);
    if (m == WM_COMMAND) printf("  hook: command %x\n", (unsigned)w);
    (void)h;
    return 0;
}

static PRINTDLGW pd(DWORD flags) {
    PRINTDLGW p;
    memset(&p, 0, sizeof p);
    p.lStructSize = sizeof p;
    p.hwndOwner = owner;
    p.Flags = flags;
    p.nFromPage = 2; p.nToPage = 3; p.nMinPage = 1; p.nMaxPage = 9; p.nCopies = 1;
    p.lCustData = 42;
    p.lpfnPrintHook = print_hook;
    return p;
}

static void pd_run(const char *name, PRINTDLGW *p, int wide) {
    BOOL ok;
    if (name) printf("case %s\n", name);
    ok = 0;
    __try { ok = wide ? PrintDlgW(p) : PrintDlgA((PRINTDLGA *)p); } __except (1) { printf("  raised %08lx\n", GetExceptionCode()); }
    printf("  answer %d error=%lx\n", ok, CommDlgExtendedError());
    if (!p || p->lStructSize != sizeof *p) return;
    printf("  out: flags=%lx from=%d to=%d min=%d max=%d copies=%d\n", p->Flags, p->nFromPage, p->nToPage, p->nMinPage, p->nMaxPage, p->nCopies);
    devmode("out", p->hDevMode, wide);
    devnames("out", p->hDevNames, wide);
    dc(p->hDC);
    if (p->hDC) DeleteDC(p->hDC);
    p->hDC = NULL;
}

static void quiet_pd(void) {
    PRINTDLGW p;
    pd_run("pd-null", NULL, 1);
    p = pd(PD_RETURNDEFAULT); p.lStructSize--; pd_run("pd-size-less", &p, 1);
    p = pd(PD_RETURNDEFAULT); p.lStructSize++; pd_run("pd-size-more", &p, 1);
    p = pd(PD_RETURNDEFAULT); pd_run("pd-default", &p, 1); drop(&p.hDevMode, &p.hDevNames);
    p = pd(PD_RETURNDEFAULT); pd_run("pd-default-a", &p, 0); drop(&p.hDevMode, &p.hDevNames);
    p = pd(PD_RETURNDEFAULT | PD_RETURNDC); pd_run("pd-default-dc", &p, 1); drop(&p.hDevMode, &p.hDevNames);
    p = pd(PD_RETURNDEFAULT | PD_RETURNIC); pd_run("pd-default-ic", &p, 1); drop(&p.hDevMode, &p.hDevNames);
    p = pd(PD_RETURNDEFAULT); p.hwndOwner = NULL; pd_run("pd-default-noowner", &p, 1); drop(&p.hDevMode, &p.hDevNames);
    p = pd(PD_RETURNDEFAULT); p.hwndOwner = (HWND)(UINT_PTR)0x7777; pd_run("pd-default-badowner", &p, 1); drop(&p.hDevMode, &p.hDevNames);
    p = pd(PD_RETURNDEFAULT); p.hDevMode = turned(1); pd_run("pd-default-devmode", &p, 1); drop(&p.hDevMode, &p.hDevNames);
    p = pd(PD_ENABLEPRINTHOOK); p.lpfnPrintHook = NULL; pd_run("pd-nohook", &p, 1); drop(&p.hDevMode, &p.hDevNames);
}

static void group_print(void) {
    static const Step cancel[] = {{IDCANCEL, BM_CLICK, 0, 0}, {0, 0, 0, 0}};
    static const Step ok[] = {{IDOK, BM_CLICK, 0, 0}, {0, 0, 0, 0}};
    static const Step pages[] = {{rad3, BM_CLICK, 0, 0}, {edt1, WM_SETTEXT, 0, "4"}, {edt2, WM_SETTEXT, 0, "6"}, {edt3, WM_SETTEXT, 0, "2"}, {IDOK, BM_CLICK, 0, 0}, {0, 0, 0, 0}};
    static const Step beyond[] = {{rad3, BM_CLICK, 0, 0}, {edt1, WM_SETTEXT, 0, "4"}, {edt2, WM_SETTEXT, 0, "60"}, {IDOK, BM_CLICK, 0, 0}, {IDCANCEL, BM_CLICK, 0, 0}, {0, 0, 0, 0}};
    static const Step swapped[] = {{rad3, BM_CLICK, 0, 0}, {edt1, WM_SETTEXT, 0, "6"}, {edt2, WM_SETTEXT, 0, "4"}, {IDOK, BM_CLICK, 0, 0}, {IDCANCEL, BM_CLICK, 0, 0}, {0, 0, 0, 0}};
    static const Step nocopies[] = {{edt3, WM_SETTEXT, 0, "0"}, {IDOK, BM_CLICK, 0, 0}, {IDCANCEL, BM_CLICK, 0, 0}, {0, 0, 0, 0}};
    static const Visit v[] = {
        {"pddlg-cancel", 1, cancel}, {"pddlg-ok", 0, ok}, {"pddlg-ok-a", 0, ok}, {"pddlg-pages", 0, pages}, {"pddlg-beyond", 0, beyond},
        {"pddlg-swapped", 0, swapped}, {"pddlg-nocopies", 0, nocopies}, {"pddlg-hook", 0, ok}, {"pddlg-dc", 0, ok}, {"pddlg-devmode", 0, ok},
        {"pddlg-flags", 1, ok}, {"pddlg-devmodecopies", 0, ok}, {"pddlg-range", 0, ok}, {"pddlg-oneofone", 1, ok},
        {"pd-outofrange", 0, cancel}, {"pd-minmax", 0, cancel}, {"old-cancel", 1, cancel}, {"old-pages", 0, pages}, {"old-beyond", 0, beyond}, {"old-swapped", 0, swapped},
        {"old-nocopies", 0, nocopies}, {"old-range", 1, ok}, {"old-flags", 1, ok}, {"old-selection", 1, ok}, {"old-devmodecopies", 0, ok}, {"old-dc", 0, ok}, {"old-devmode", 0, ok}, {"old-a", 0, pages}};
    int i;
    for (i = only < 0 ? 0 : only; i < (only < 0 ? (int)(sizeof v / sizeof *v) : only + 1); i++) {
        PRINTDLGW p = pd(0);
        HANDLE t;
        if (i == 7) p.Flags = PD_ENABLEPRINTHOOK;
        if (i == 8) p.Flags = PD_RETURNDC;
        if (i == 9) p.hDevMode = turned(1);
        if (i == 10) p.Flags = PD_NOSELECTION | PD_NOPAGENUMS | PD_HIDEPRINTTOFILE | PD_SHOWHELP | PD_COLLATE;
        if (i == 11) { p.Flags = PD_USEDEVMODECOPIESANDCOLLATE | PD_COLLATE; p.nCopies = 3; }
        if (i == 12) { p.Flags = PD_PAGENUMS | PD_COLLATE | PD_NOSELECTION; p.nCopies = 3; }
        if (i == 13) { p.Flags = PD_SELECTION; p.nMinPage = p.nMaxPage = p.nFromPage = p.nToPage = 1; }
        if (i == 14) { p.Flags = PD_PAGENUMS; p.nToPage = 99; }
        if (i == 15) { p.nMinPage = 9; p.nMaxPage = 1; p.nFromPage = p.nToPage = 5; }
        if (i == 21) { p.Flags = PD_PAGENUMS | PD_COLLATE | PD_NOSELECTION; p.nCopies = 3; }
        if (i == 22) p.Flags = PD_NOSELECTION | PD_NOPAGENUMS | PD_HIDEPRINTTOFILE | PD_SHOWHELP | PD_COLLATE;
        if (i == 23) { p.Flags = PD_SELECTION | PD_PRINTTOFILE; p.nMinPage = p.nMaxPage = p.nFromPage = p.nToPage = 1; }
        if (i == 24) { p.Flags = PD_USEDEVMODECOPIESANDCOLLATE | PD_COLLATE; p.nCopies = 3; }
        if (i == 25) p.Flags = PD_RETURNDC;
        if (i == 26) p.hDevMode = turned(1);
        /* With a hook Windows shows its older dialog. */
        if (i >= 16) p.Flags |= PD_ENABLEPRINTHOOK;
        t = visit(&v[i]);
        pd_run(NULL, &p, i != 2 && i != 27);
        drop(&p.hDevMode, &p.hDevNames);
        visited(t);
    }
}

/* ── PageSetupDlg ─────────────────────────────────────────────────────── */

static UINT_PTR CALLBACK setup_hook(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_INITDIALOG) printf("  hook: initdialog w=%lx custdata=%d\n", (long)GetWindowLongW((HWND)w, GWL_ID), (int)((PAGESETUPDLGW *)l)->lCustData);
    if (m == WM_COMMAND) printf("  hook: command %x\n", (unsigned)w);
    (void)h;
    return 0;
}

static UINT_PTR CALLBACK paint_hook(HWND h, UINT m, WPARAM w, LPARAM l) {
    static int said;
    (void)h;
    if (m == WM_PSD_PAGESETUPDLG && said++ < 2) printf("  paint: pagesetup w=%x l=%d\n", (unsigned)w, l != 0);
    return 0;
}

static PAGESETUPDLGW ps(DWORD flags) {
    PAGESETUPDLGW p;
    memset(&p, 0, sizeof p);
    p.lStructSize = sizeof p;
    p.hwndOwner = owner;
    p.Flags = flags;
    p.lCustData = 42;
    p.lpfnPageSetupHook = setup_hook;
    p.lpfnPagePaintHook = paint_hook;
    return p;
}

static void rect(const char *what, RECT r) { printf(" %s=%ld,%ld,%ld,%ld", what, r.left, r.top, r.right, r.bottom); }

static void ps_run(const char *name, PAGESETUPDLGW *p, int wide) {
    BOOL ok;
    if (name) printf("case %s\n", name);
    ok = 0;
    __try { ok = wide ? PageSetupDlgW(p) : PageSetupDlgA((PAGESETUPDLGA *)p); } __except (1) { printf("  raised %08lx\n", GetExceptionCode()); }
    printf("  answer %d error=%lx\n", ok, CommDlgExtendedError());
    if (!p || p->lStructSize != sizeof *p) return;
    printf("  out: flags=%lx paper=%ldx%ld", p->Flags, p->ptPaperSize.x, p->ptPaperSize.y);
    rect("min", p->rtMinMargin);
    rect("margin", p->rtMargin);
    printf("\n");
    devmode("out", p->hDevMode, wide);
    devnames("out", p->hDevNames, wide);
}

static void quiet_ps(void) {
    static const RECT margins = {1000, 1100, 1200, 1300};
    PAGESETUPDLGW p;
    ps_run("ps-null", NULL, 1);
    p = ps(PSD_RETURNDEFAULT); p.lStructSize--; ps_run("ps-size-less", &p, 1);
    p = ps(PSD_RETURNDEFAULT); p.lStructSize++; ps_run("ps-size-more", &p, 1);
    p = ps(PSD_RETURNDEFAULT); ps_run("ps-default", &p, 1); drop(&p.hDevMode, &p.hDevNames);
    p = ps(PSD_RETURNDEFAULT); ps_run("ps-default-a", &p, 0); drop(&p.hDevMode, &p.hDevNames);
    p = ps(PSD_RETURNDEFAULT | PSD_INHUNDREDTHSOFMILLIMETERS); ps_run("ps-default-mm", &p, 1); drop(&p.hDevMode, &p.hDevNames);
    p = ps(PSD_RETURNDEFAULT | PSD_INTHOUSANDTHSOFINCHES); ps_run("ps-default-in", &p, 1); drop(&p.hDevMode, &p.hDevNames);
    p = ps(PSD_RETURNDEFAULT | PSD_INTHOUSANDTHSOFINCHES | PSD_MARGINS); p.rtMargin = margins; ps_run("ps-default-margins", &p, 1); drop(&p.hDevMode, &p.hDevNames);
    p = ps(PSD_RETURNDEFAULT); p.hwndOwner = NULL; ps_run("ps-default-noowner", &p, 1); drop(&p.hDevMode, &p.hDevNames);
    p = ps(PSD_RETURNDEFAULT); p.hDevMode = turned(1); ps_run("ps-default-devmode", &p, 1); drop(&p.hDevMode, &p.hDevNames);
    p = ps(PSD_ENABLEPAGESETUPHOOK); p.lpfnPageSetupHook = NULL; ps_run("ps-nohook", &p, 1); drop(&p.hDevMode, &p.hDevNames);
    p = ps(PSD_ENABLEPAGEPAINTHOOK); p.lpfnPagePaintHook = NULL; ps_run("ps-nopainthook", &p, 1); drop(&p.hDevMode, &p.hDevNames);
}

static void group_setup(void) {
    static const RECT margins = {1000, 1100, 1200, 1300};
    static const Step cancel[] = {{IDCANCEL, BM_CLICK, 0, 0}, {0, 0, 0, 0}};
    static const Step ok[] = {{IDOK, BM_CLICK, 0, 0}, {0, 0, 0, 0}};
    static const Step turn[] = {{rad2, BM_CLICK, 0, 0}, {IDOK, BM_CLICK, 0, 0}, {0, 0, 0, 0}};
    static const Step edit[] = {{edt4, WM_SETTEXT, 0, "2"}, {edt6, WM_SETTEXT, 0, "0.5"}, {IDOK, BM_CLICK, 0, 0}, {IDCANCEL, BM_CLICK, 0, 0}, {0, 0, 0, 0}};
    static const Step wide[] = {{edt4, WM_SETTEXT, 0, "9"}, {IDOK, BM_CLICK, 0, 0}, {IDCANCEL, BM_CLICK, 0, 0}, {0, 0, 0, 0}};
    static const Step bad[] = {{edt4, WM_SETTEXT, 0, "x"}, {IDOK, BM_CLICK, 0, 0}, {IDCANCEL, BM_CLICK, 0, 0}, {0, 0, 0, 0}};
    static const Visit v[] = {
        {"psdlg-cancel", 1, cancel}, {"psdlg-ok", 0, ok}, {"psdlg-ok-a", 0, ok}, {"psdlg-turn", 1, turn}, {"psdlg-edit", 0, edit}, {"psdlg-wide", 0, wide},
        {"psdlg-bad", 0, bad}, {"psdlg-hooks", 0, ok}, {"psdlg-mm", 1, ok}, {"psdlg-disabled", 1, ok}, {"psdlg-devmode", 0, ok}, {"psdlg-min", 0, ok}, {"ps-belowmin", 0, ok}, {"ps-widemargins", 1, ok}};
    int i;
    for (i = only < 0 ? 0 : only; i < (only < 0 ? (int)(sizeof v / sizeof *v) : only + 1); i++) {
        PAGESETUPDLGW p = ps(0);
        HANDLE t;
        if (i >= 3 && i <= 7) { p.Flags = PSD_MARGINS | PSD_INTHOUSANDTHSOFINCHES; p.rtMargin = margins; }
        if (i == 7) p.Flags |= PSD_ENABLEPAGESETUPHOOK | PSD_ENABLEPAGEPAINTHOOK;
        if (i == 8) { p.Flags = PSD_MARGINS | PSD_INHUNDREDTHSOFMILLIMETERS; p.rtMargin.left = p.rtMargin.top = p.rtMargin.right = 2500; p.rtMargin.bottom = 1050; }
        if (i == 9) p.Flags = PSD_DISABLEMARGINS | PSD_DISABLEORIENTATION | PSD_DISABLEPAPER | PSD_DISABLEPRINTER | PSD_SHOWHELP;
        if (i == 10) p.hDevMode = turned(1);
        if (i == 11) { p.Flags = PSD_MARGINS | PSD_MINMARGINS | PSD_INTHOUSANDTHSOFINCHES; p.rtMargin = margins; p.rtMinMargin.left = 500; p.rtMinMargin.top = 600; p.rtMinMargin.right = 700; p.rtMinMargin.bottom = 800; }
        if (i == 12) { p.Flags = PSD_MARGINS | PSD_MINMARGINS | PSD_INTHOUSANDTHSOFINCHES; p.rtMargin = margins; p.rtMinMargin.left = 5000; }
        if (i == 13) { p.Flags = PSD_MARGINS | PSD_INTHOUSANDTHSOFINCHES; p.rtMargin = margins; p.rtMargin.left = 1234; p.rtMargin.right = 9000; }
        t = visit(&v[i]);
        ps_run(NULL, &p, i != 2);
        drop(&p.hDevMode, &p.hDevNames);
        visited(t);
    }
}

/* ── FindText and ReplaceText ─────────────────────────────────────────── */

static UINT_PTR CALLBACK find_hook(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_INITDIALOG) {
        printf("  hook: initdialog w=%lx custdata=%d\n", w ? (long)GetWindowLongW((HWND)w, GWL_ID) : 0, (int)((FINDREPLACEW *)l)->lCustData);
        ShowWindow(h, SW_SHOWNORMAL);
        return 1;
    }
    if (m == WM_COMMAND) printf("  hook: command %x\n", (unsigned)w);
    return 0;
}

/* A hook that answers WM_INITDIALOG with 0 and shows nothing itself. */
static UINT_PTR CALLBACK quiet_hook(HWND h, UINT m, WPARAM w, LPARAM l) {
    (void)h; (void)w; (void)l;
    if (m == WM_INITDIALOG) printf("  hook: initdialog answers 0\n");
    return 0;
}

static WCHAR what[80], with[80];

static FINDREPLACEW fr(DWORD flags, const char *a, const char *b, int wide) {
    FINDREPLACEW f;
    memset(&f, 0, sizeof f);
    f.lStructSize = sizeof f;
    f.hwndOwner = owner;
    f.Flags = flags;
    f.lpstrFindWhat = what; f.wFindWhatLen = 40;
    f.lpstrReplaceWith = with; f.wReplaceWithLen = 40;
    f.lCustData = 42;
    f.lpfnHook = find_hook;
    if (wide) { swprintf(what, 80, L"%hs", a); swprintf(with, 80, L"%hs", b); } else { strcpy((char *)what, a); strcpy((char *)with, b); }
    find_wide = wide;
    return f;
}

static void fr_loop(const Visit *v, FINDREPLACEW *f, int replace, int wide) {
    HANDLE t = visit(v);
    MSG m;
    HWND h = replace ? (wide ? ReplaceTextW(f) : ReplaceTextA((FINDREPLACEA *)f)) : (wide ? FindTextW(f) : FindTextA((FINDREPLACEA *)f));
    printf("  answer %s error=%lx visible=%d flags=%lx\n", h ? "window" : "null", CommDlgExtendedError(), h && IsWindowVisible(h), f->Flags);
    if (h) {
        while (GetMessageW(&m, NULL, 0, 0) > 0) {
            if (m.message == WM_APP && !m.hwnd) break;
            if (IsDialogMessageW(h, &m)) continue;
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) DispatchMessageW(&m);
        printf("  after: window=%d flags=%lx\n", IsWindow(h), f->Flags);
    }
    visited(t);
}

static void fr_fail(const char *name, FINDREPLACEW *f, int replace) {
    HWND h;
    printf("case %s\n", name);
    h = NULL;
    __try { h = replace ? ReplaceTextW(f) : FindTextW(f); } __except (1) { printf("  raised %08lx\n", GetExceptionCode()); }
    printf("  answer %s error=%lx\n", h ? "window" : "null", CommDlgExtendedError());
    if (h) DestroyWindow(h);
}

static void quiet_fr(void) {
    FINDREPLACEW f;
    fr_fail("fr-null", NULL, 0);
    f = fr(0, "a", "b", 1); f.lStructSize--; fr_fail("fr-size-less", &f, 0);
    f = fr(0, "a", "b", 1); f.lStructSize++; fr_fail("fr-size-more", &f, 0);
    f = fr(0, "a", "b", 1); f.hwndOwner = NULL; fr_fail("fr-noowner", &f, 0);
    f = fr(0, "a", "b", 1); f.hwndOwner = (HWND)(UINT_PTR)0x7777; fr_fail("fr-badowner", &f, 0);
    f = fr(0, "a", "b", 1); f.lpstrFindWhat = NULL; fr_fail("fr-nowhat", &f, 0);
    f = fr(0, "a", "b", 1); f.wFindWhatLen = 0; fr_fail("fr-whatlen", &f, 0);
    f = fr(0, "a", "b", 1); f.lpstrReplaceWith = NULL; fr_fail("fr-nowith-find", &f, 0);
    f = fr(0, "a", "b", 1); f.lpstrReplaceWith = NULL; fr_fail("fr-nowith-replace", &f, 1);
    f = fr(0, "a", "b", 1); f.wReplaceWithLen = 0; fr_fail("fr-withlen-replace", &f, 1);
    f = fr(FR_ENABLEHOOK, "a", "b", 1); f.lpfnHook = NULL; fr_fail("fr-nohook", &f, 0);
}

static void group_find(void) {
    static const Step cancel[] = {{IDCANCEL, BM_CLICK, 0, 0}, {0, 0, 0, 0}};
    static const Step next[] = {{edt1, WM_SETTEXT, 0, "needle"}, {IDOK, BM_CLICK, 0, 0}, {chx1, BM_CLICK, 0, 0}, {chx2, BM_CLICK, 0, 0}, {rad1, BM_CLICK, 0, 0}, {IDOK, BM_CLICK, 0, 0}, {IDCANCEL, BM_CLICK, 0, 0}, {0, 0, 0, 0}};
    static const Step replace[] = {{edt1, WM_SETTEXT, 0, "needle"}, {edt2, WM_SETTEXT, 0, "thread"}, {IDOK, BM_CLICK, 0, 0}, {psh1, BM_CLICK, 0, 0}, {psh2, BM_CLICK, 0, 0}, {chx2, BM_CLICK, 0, 0}, {psh1, BM_CLICK, 0, 0}, {IDCANCEL, BM_CLICK, 0, 0}, {0, 0, 0, 0}};
    static const Step shut[] = {{0xFFFF, WM_CLOSE, 0, 0}, {0, 0, 0, 0}};
    static const Step typed[] = {{edt1, WM_SETTEXT, 0, "needle"}, {chx1, BM_CLICK, 0, 0}, {IDCANCEL, BM_CLICK, 0, 0}, {0, 0, 0, 0}};
    static const Step help[] = {{pshHelp, BM_CLICK, 0, 0}, {IDCANCEL, BM_CLICK, 0, 0}, {0, 0, 0, 0}};
    static const Visit v[] = {
        {"find-cancel", 1, cancel}, {"find-next", 0, next}, {"find-next-a", 0, next}, {"find-flags", 1, cancel}, {"find-hidden", 1, shut}, {"find-hook", 0, next},
        {"replace-cancel", 1, cancel}, {"replace-all", 0, replace}, {"replace-all-a", 0, replace}, {"replace-help", 0, help}, {"find-terms", 0, cancel}, {"replace-hidden", 1, cancel},
        {"find-typed-cancel", 0, typed}, {"find-hook-quiet", 0, cancel}};
    int i;
    for (i = 0; i < 14; i++) {
        int wide = i != 2 && i != 8;
        FINDREPLACEW f = fr(FR_DOWN, i == 0 || i == 6 ? "" : "abc", i == 0 || i == 6 ? "" : "xyz", wide);
        if (i == 3) f.Flags = FR_MATCHCASE | FR_WHOLEWORD | FR_NOMATCHCASE | FR_NOWHOLEWORD | FR_NOUPDOWN | FR_SHOWHELP;
        if (i == 4) f.Flags = FR_HIDEMATCHCASE | FR_HIDEWHOLEWORD | FR_HIDEUPDOWN;
        if (i == 5) f.Flags |= FR_ENABLEHOOK;
        if (i == 9) f.Flags |= FR_SHOWHELP;
        if (i == 10) f.Flags = FR_DOWN | FR_FINDNEXT | FR_REPLACE | FR_REPLACEALL | FR_DIALOGTERM;
        if (i == 11) f.Flags = FR_HIDEMATCHCASE | FR_HIDEWHOLEWORD;
        if (i == 13) { f.Flags |= FR_ENABLEHOOK; f.lpfnHook = quiet_hook; }
        fr_loop(&v[i], &f, (i >= 6 && i <= 9) || i == 11, wide);
    }
}

/* ── GetJob ───────────────────────────────────────────────────────────── */

static void group_jobs(void) {
    WCHAR name[256];
    DWORD size = 256, level, needed;
    HANDLE printer = NULL;
    static BYTE room[4096];
    if (!GetDefaultPrinterW(name, &size) || !OpenPrinterW(name, &printer, NULL)) { printf("no printer\n"); return; }
    for (level = 0; level <= 5; level++) {
        BOOL a, w;
        DWORD ew, ea;
        needed = 0x77; SetLastError(48879); w = GetJobW(printer, 1, level, NULL, 0, &needed); ew = GetLastError();
        printf("job level %lu w: %d error=%lu needed=%lu\n", level, w, ew, needed);
        needed = 0x77; SetLastError(48879); a = GetJobA(printer, 1, level, room, sizeof room, &needed); ea = GetLastError();
        printf("job level %lu a: %d error=%lu needed=%lu\n", level, a, ea, needed);
    }
    needed = 0x77; SetLastError(48879); printf("job null handle: %d", GetJobW(NULL, 1, 1, room, sizeof room, &needed)); printf(" error=%lu needed=%lu\n", GetLastError(), needed);
    needed = 0x77; SetLastError(48879); printf("job zero: %d", GetJobW(printer, 0, 1, room, sizeof room, &needed)); printf(" error=%lu needed=%lu\n", GetLastError(), needed);
    needed = 0x77; SetLastError(48879); printf("job null buffer: %d", GetJobW(printer, 1, 1, NULL, 64, &needed)); printf(" error=%lu needed=%lu\n", GetLastError(), needed);
    ClosePrinter(printer);
    needed = 0x77; SetLastError(48879); printf("job closed: %d", GetJobW(printer, 1, 1, room, sizeof room, &needed)); printf(" error=%lu needed=%lu\n", GetLastError(), needed);
}

#define AT(t, f) printf(" " #f "@%d", (int)offsetof(t, f))
static void group_sizes(void) {
    printf("PRINTDLGEX %d", (int)sizeof(PRINTDLGEXW));
    AT(PRINTDLGEXW, hwndOwner); AT(PRINTDLGEXW, hDevMode); AT(PRINTDLGEXW, hDevNames); AT(PRINTDLGEXW, hDC); AT(PRINTDLGEXW, Flags); AT(PRINTDLGEXW, Flags2);
    AT(PRINTDLGEXW, ExclusionFlags); AT(PRINTDLGEXW, nPageRanges); AT(PRINTDLGEXW, nMaxPageRanges); AT(PRINTDLGEXW, lpPageRanges); AT(PRINTDLGEXW, nMinPage); AT(PRINTDLGEXW, nMaxPage);
    AT(PRINTDLGEXW, nCopies); AT(PRINTDLGEXW, hInstance); AT(PRINTDLGEXW, lpPrintTemplateName); AT(PRINTDLGEXW, lpCallback); AT(PRINTDLGEXW, nPropertyPages);
    AT(PRINTDLGEXW, lphPropertyPages); AT(PRINTDLGEXW, nStartPage); AT(PRINTDLGEXW, dwResultAction);
    printf("\nPRINTDLG %d", (int)sizeof(PRINTDLGW));
    AT(PRINTDLGW, Flags); AT(PRINTDLGW, nFromPage); AT(PRINTDLGW, nCopies); AT(PRINTDLGW, hInstance); AT(PRINTDLGW, lCustData); AT(PRINTDLGW, lpfnPrintHook); AT(PRINTDLGW, hSetupTemplate);
    printf("\nPAGESETUPDLG %d", (int)sizeof(PAGESETUPDLGW));
    AT(PAGESETUPDLGW, hwndOwner); AT(PAGESETUPDLGW, hDevMode); AT(PAGESETUPDLGW, hDevNames); AT(PAGESETUPDLGW, Flags); AT(PAGESETUPDLGW, ptPaperSize); AT(PAGESETUPDLGW, rtMinMargin); AT(PAGESETUPDLGW, rtMargin);
    AT(PAGESETUPDLGW, hInstance); AT(PAGESETUPDLGW, lCustData); AT(PAGESETUPDLGW, lpfnPageSetupHook); AT(PAGESETUPDLGW, lpfnPagePaintHook); AT(PAGESETUPDLGW, hPageSetupTemplate);
    printf("\nFINDREPLACE %d", (int)sizeof(FINDREPLACEW));
    AT(FINDREPLACEW, hwndOwner); AT(FINDREPLACEW, hInstance); AT(FINDREPLACEW, Flags); AT(FINDREPLACEW, lpstrFindWhat); AT(FINDREPLACEW, lpstrReplaceWith); AT(FINDREPLACEW, wFindWhatLen);
    AT(FINDREPLACEW, wReplaceWithLen); AT(FINDREPLACEW, lCustData); AT(FINDREPLACEW, lpfnHook); AT(FINDREPLACEW, lpTemplateName);
    printf("\n");
}

int main(int argc, char **argv) {
    WNDCLASSW c;
    const char *g = argc > 1 ? argv[1] : "sizes";
    setvbuf(stdout, NULL, _IONBF, 0);
    OleInitialize(NULL);
    find_message = RegisterWindowMessageW(FINDMSGSTRINGW);
    help_message = RegisterWindowMessageW(HELPMSGSTRINGW);
    memset(&c, 0, sizeof c);
    c.lpfnWndProc = owner_proc;
    c.hInstance = GetModuleHandleW(NULL);
    c.lpszClassName = L"probe2643";
    RegisterClassW(&c);
    owner = CreateWindowW(L"probe2643", L"owner", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 600, 400, NULL, NULL, c.hInstance, NULL);
    CreateThread(NULL, 0, watchdog, NULL, 0, NULL);
    printf("group %s\n", g);
    if (!strcmp(g, "sizes")) group_sizes();
    if (argc > 2) only = atoi(argv[2]);
    if (!strcmp(g, "quiet-ex")) quiet_ex();
    if (!strcmp(g, "quiet-pd")) quiet_pd();
    if (!strcmp(g, "quiet-ps")) quiet_ps();
    if (!strcmp(g, "quiet-fr")) quiet_fr();
    if (!strcmp(g, "printex")) group_printex();
    if (!strcmp(g, "print")) group_print();
    if (!strcmp(g, "setup")) group_setup();
    if (!strcmp(g, "find")) group_find();
    if (!strcmp(g, "jobs")) group_jobs();
    printf("end\n");
    return 0;
}
