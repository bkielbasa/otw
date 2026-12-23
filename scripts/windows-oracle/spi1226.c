/* What SystemParametersInfo's fWinIni tells the windows (#1226): each
 * SPI_SET* action OTW keeps is called with the value it has now (nothing
 * really changes), with fWinIni 0, SPIF_UPDATEINIFILE, SPIF_SENDCHANGE and
 * both, from the W and the A function. Logged: what each window gets
 * (WM_SETTINGCHANGE's wParam and lParam, as text when it is one), whether
 * it came during the call (in=1) and whether it was sent (InSendMessageEx),
 * for a Unicode and an ANSI window of the calling thread, a window of
 * another thread of the process and one of another process (both of which
 * take 300 and 700 ms over the message, so the call's time says whether it waits
 * for them), and how long the call took. Last, a window whose thread
 * stopped pumping 6 s before (hung) and one that stopped just before.
 *
 *   cl /nologo /W3 spi1226.c user32.lib
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>

static volatile LONG in_call;
static HANDLE out_lock;

static void say(const char *fmt, ...)
{
    va_list ap;
    WaitForSingleObject(out_lock, INFINITE);
    va_start(ap, fmt);
    vprintf(fmt, ap);
    va_end(ap);
    fflush(stdout);
    ReleaseMutex(out_lock);
}

static void lparam_text(char *buf, size_t n, LPARAM lp, BOOL wide)
{
    if (!lp) {
        _snprintf_s(buf, n, _TRUNCATE, "lp=0");
        return;
    }
    __try {
        if (wide)
            _snprintf_s(buf, n, _TRUNCATE, "lp=\"%ls\"", (wchar_t *)lp);
        else
            _snprintf_s(buf, n, _TRUNCATE, "lp=\"%s\"", (char *)lp);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        _snprintf_s(buf, n, _TRUNCATE, "lp=%#Ix (not text)", lp);
    }
}

static LRESULT log_proc(const char *who, HWND hwnd, UINT msg, WPARAM wp, LPARAM lp, BOOL wide, DWORD slow)
{
    if (msg == WM_SETTINGCHANGE) {
        char text[300];
        lparam_text(text, sizeof text, lp, wide);
        DWORD send = InSendMessageEx(NULL);
        say("  %s WM_SETTINGCHANGE wp=%#Ix %s in=%ld send=%#lx tick=%llu\n", who, wp, text, in_call, send, GetTickCount64());
        if (slow)
            Sleep(slow);
        return 0;
    }
    return wide ? DefWindowProcW(hwnd, msg, wp, lp) : DefWindowProcA(hwnd, msg, wp, lp);
}

static LRESULT CALLBACK proc_w(HWND h, UINT m, WPARAM w, LPARAM l) { return log_proc("W", h, m, w, l, TRUE, 0); }
static LRESULT CALLBACK proc_a(HWND h, UINT m, WPARAM w, LPARAM l) { return log_proc("A", h, m, w, l, FALSE, 0); }
static LRESULT CALLBACK proc_t(HWND h, UINT m, WPARAM w, LPARAM l) { return log_proc("thread", h, m, w, l, TRUE, 300); }
static LRESULT CALLBACK proc_p(HWND h, UINT m, WPARAM w, LPARAM l) { return log_proc("process", h, m, w, l, TRUE, 700); }
static LRESULT CALLBACK proc_h(HWND h, UINT m, WPARAM w, LPARAM l) { return log_proc("hung", h, m, w, l, TRUE, 0); }

static HWND make(const wchar_t *cls, WNDPROC proc, BOOL wide)
{
    if (wide) {
        WNDCLASSW wc = {0};
        wc.lpfnWndProc = proc;
        wc.hInstance = GetModuleHandleW(NULL);
        wc.lpszClassName = cls;
        RegisterClassW(&wc);
        return CreateWindowExW(0, cls, cls, WS_OVERLAPPEDWINDOW, 0, 0, 200, 100, NULL, NULL, wc.hInstance, NULL);
    }
    char name[64];
    WideCharToMultiByte(CP_ACP, 0, cls, -1, name, sizeof name, NULL, NULL);
    WNDCLASSA wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = name;
    RegisterClassA(&wc);
    return CreateWindowExA(0, name, name, WS_OVERLAPPEDWINDOW, 0, 0, 200, 100, NULL, NULL, wc.hInstance, NULL);
}

static void pump(DWORD ms)
{
    DWORD end = GetTickCount() + ms;
    while ((LONG)(end - GetTickCount()) > 0) {
        MsgWaitForMultipleObjects(0, NULL, FALSE, 20, QS_ALLINPUT);
        MSG m;
        while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

static HANDLE ready, stop;

static DWORD WINAPI thread_window(void *arg)
{
    (void)arg;
    make(L"spi1226thread", proc_t, TRUE);
    SetEvent(ready);
    while (WaitForSingleObject(stop, 0) == WAIT_TIMEOUT)
        pump(50);
    return 0;
}

static DWORD WINAPI hung_window(void *arg)
{
    (void)arg;
    make(L"spi1226hung", proc_h, TRUE);
    pump(50);
    SetEvent(ready);
    Sleep(20000);
    pump(500);
    return 0;
}

/* The child process: one Unicode window, pumping until told to stop. */
static int child(void)
{
    out_lock = CreateMutexW(NULL, FALSE, NULL);
    HANDLE go = OpenEventW(EVENT_ALL_ACCESS, FALSE, L"spi1226ready");
    HANDLE end = OpenEventW(EVENT_ALL_ACCESS, FALSE, L"spi1226stop");
    make(L"spi1226process", proc_p, TRUE);
    pump(50);
    SetEvent(go);
    while (WaitForSingleObject(end, 0) == WAIT_TIMEOUT)
        pump(50);
    return 0;
}

typedef struct {
    const char *name;
    UINT action;
    UINT ui;
    void *pv;
} Call;

static void run(const Call *c, UINT flags, BOOL wide, DWORD wait)
{
    say("== %s %s fWinIni=%u\n", c->name, wide ? "W" : "A", flags);
    in_call = 1;
    ULONGLONG t0 = GetTickCount64();
    SetLastError(0);
    BOOL r = wide ? SystemParametersInfoW(c->action, c->ui, c->pv, flags) : SystemParametersInfoA(c->action, c->ui, c->pv, flags);
    DWORD err = GetLastError();
    ULONGLONG t = GetTickCount64() - t0;
    in_call = 0;
    say("  r=%d err=%lu ms=%llu tick=%llu..%llu\n", r, err, t, t0, t0 + t);
    pump(wait);
}

static int round1522(void);
static int child1522(void);

int main(int argc, char **argv)
{
    if (argc > 1 && !strcmp(argv[1], "child"))
        return child();
    if (argc > 1 && !strcmp(argv[1], "r1522"))
        return round1522();
    if (argc > 1 && !strcmp(argv[1], "child1522"))
        return child1522();
    out_lock = CreateMutexW(NULL, FALSE, NULL);
    make(L"spi1226w", proc_w, TRUE);
    make(L"spi1226a", proc_a, FALSE);
    ready = CreateEventW(NULL, FALSE, FALSE, NULL);
    stop = CreateEventW(NULL, TRUE, FALSE, NULL);
    CreateThread(NULL, 0, thread_window, NULL, 0, NULL);
    WaitForSingleObject(ready, 5000);

    HANDLE child_ready = CreateEventW(NULL, FALSE, FALSE, L"spi1226ready");
    HANDLE child_stop = CreateEventW(NULL, TRUE, FALSE, L"spi1226stop");
    wchar_t self[MAX_PATH], line[MAX_PATH + 16];
    GetModuleFileNameW(NULL, self, MAX_PATH);
    _snwprintf_s(line, MAX_PATH + 16, _TRUNCATE, L"\"%ls\" child", self);
    STARTUPINFOW si = {sizeof si};
    PROCESS_INFORMATION pi;
    BOOL started = CreateProcessW(NULL, line, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi);
    say("child started=%d ready=%lu\n", started, WaitForSingleObject(child_ready, 10000));
    pump(200);

    /* The values as they are now. */
    wchar_t wallpaper[MAX_PATH] = {0};
    char wallpaper_a[MAX_PATH] = {0};
    SystemParametersInfoW(SPI_GETDESKWALLPAPER, MAX_PATH, wallpaper, 0);
    SystemParametersInfoA(SPI_GETDESKWALLPAPER, MAX_PATH, wallpaper_a, 0);
    ICONMETRICSW icons_w = {sizeof icons_w};
    SystemParametersInfoW(SPI_GETICONMETRICS, sizeof icons_w, &icons_w, 0);
    ICONMETRICSA icons_a = {sizeof icons_a};
    SystemParametersInfoA(SPI_GETICONMETRICS, sizeof icons_a, &icons_a, 0);
    LOGFONTW title_w;
    SystemParametersInfoW(SPI_GETICONTITLELOGFONT, sizeof title_w, &title_w, 0);
    LOGFONTA title_a;
    SystemParametersInfoA(SPI_GETICONTITLELOGFONT, sizeof title_a, &title_a, 0);
    BOOL wrap = 0, full = 0;
    SystemParametersInfoW(SPI_GETICONTITLEWRAP, 0, &wrap, 0);
    SystemParametersInfoW(SPI_GETDRAGFULLWINDOWS, 0, &full, 0);
    UINT hover_w = 0, hover_h = 0, hover_t = 0, wheel = 0;
    SystemParametersInfoW(SPI_GETMOUSEHOVERWIDTH, 0, &hover_w, 0);
    SystemParametersInfoW(SPI_GETMOUSEHOVERHEIGHT, 0, &hover_h, 0);
    SystemParametersInfoW(SPI_GETMOUSEHOVERTIME, 0, &hover_t, 0);
    SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, &wheel, 0);
    NONCLIENTMETRICSW ncm_w = {sizeof ncm_w};
    SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof ncm_w, &ncm_w, 0);
    NONCLIENTMETRICSA ncm_a = {sizeof ncm_a};
    SystemParametersInfoA(SPI_GETNONCLIENTMETRICS, sizeof ncm_a, &ncm_a, 0);
    RECT work;
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &work, 0);
    say("now: wallpaper \"%ls\" icons %d x %d wrap %d full %d hover %u %u %u wheel %u work %ld %ld %ld %ld\n", wallpaper,
        icons_w.iHorzSpacing, icons_w.iVertSpacing, wrap, full, hover_w, hover_h, hover_t, wheel, work.left, work.top,
        work.right, work.bottom);

    Call w_calls[] = {
        {"SPI_SETDESKWALLPAPER", SPI_SETDESKWALLPAPER, 0, wallpaper},
        {"SPI_ICONHORIZONTALSPACING", SPI_ICONHORIZONTALSPACING, (UINT)icons_w.iHorzSpacing, NULL},
        {"SPI_ICONVERTICALSPACING", SPI_ICONVERTICALSPACING, (UINT)icons_w.iVertSpacing, NULL},
        {"SPI_SETICONTITLEWRAP", SPI_SETICONTITLEWRAP, (UINT)wrap, NULL},
        {"SPI_SETICONTITLELOGFONT", SPI_SETICONTITLELOGFONT, sizeof title_w, &title_w},
        {"SPI_SETICONMETRICS", SPI_SETICONMETRICS, sizeof icons_w, &icons_w},
        {"SPI_SETDRAGFULLWINDOWS", SPI_SETDRAGFULLWINDOWS, (UINT)full, NULL},
        {"SPI_SETMOUSEHOVERWIDTH", SPI_SETMOUSEHOVERWIDTH, hover_w, NULL},
        {"SPI_SETMOUSEHOVERHEIGHT", SPI_SETMOUSEHOVERHEIGHT, hover_h, NULL},
        {"SPI_SETMOUSEHOVERTIME", SPI_SETMOUSEHOVERTIME, hover_t, NULL},
        {"SPI_SETWHEELSCROLLLINES", SPI_SETWHEELSCROLLLINES, wheel, NULL},
        {"SPI_SETNONCLIENTMETRICS", SPI_SETNONCLIENTMETRICS, sizeof ncm_w, &ncm_w},
        {"SPI_SETWORKAREA", SPI_SETWORKAREA, 0, &work},
    };
    Call a_calls[] = {
        {"SPI_SETDESKWALLPAPER", SPI_SETDESKWALLPAPER, 0, wallpaper_a},
        {"SPI_SETICONTITLELOGFONT", SPI_SETICONTITLELOGFONT, sizeof title_a, &title_a},
        {"SPI_SETICONMETRICS", SPI_SETICONMETRICS, sizeof icons_a, &icons_a},
        {"SPI_SETDRAGFULLWINDOWS", SPI_SETDRAGFULLWINDOWS, (UINT)full, NULL},
        {"SPI_SETNONCLIENTMETRICS", SPI_SETNONCLIENTMETRICS, sizeof ncm_a, &ncm_a},
    };
    UINT flag_sets[] = {0, SPIF_UPDATEINIFILE, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE};
    for (int i = 0; i < (int)(sizeof w_calls / sizeof *w_calls); i++)
        for (int f = 0; f < 4; f++)
            run(&w_calls[i], flag_sets[f], TRUE, flag_sets[f] & SPIF_SENDCHANGE ? 2000 : 600);
    for (int i = 0; i < (int)(sizeof a_calls / sizeof *a_calls); i++)
        run(&a_calls[i], SPIF_UPDATEINIFILE | SPIF_SENDCHANGE, FALSE, 2000);

    /* The work area changed (8 pixels less high), and back. */
    RECT smaller = work;
    smaller.bottom -= 8;
    Call less = {"SPI_SETWORKAREA smaller", SPI_SETWORKAREA, 0, &smaller};
    Call back = {"SPI_SETWORKAREA back", SPI_SETWORKAREA, 0, &work};
    run(&less, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE, TRUE, 2000);
    run(&back, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE, TRUE, 2000);

    /* A window whose thread has not pumped for 6 s, and then one that
     * stopped just now. */
    CreateThread(NULL, 0, hung_window, NULL, 0, NULL);
    WaitForSingleObject(ready, 5000);
    pump(6500);
    say("-- hung for 6 s\n");
    run(&w_calls[6], SPIF_UPDATEINIFILE | SPIF_SENDCHANGE, TRUE, 2000);
    say("-- the hung thread pumps again (after 20 s)\n");
    pump(15000);
    CreateThread(NULL, 0, hung_window, NULL, 0, NULL);
    WaitForSingleObject(ready, 5000);
    say("-- stopped just now\n");
    run(&w_calls[6], SPIF_UPDATEINIFILE | SPIF_SENDCHANGE, TRUE, 2000);
    pump(22000);

    SetEvent(stop);
    SetEvent(child_stop);
    if (started)
        WaitForSingleObject(pi.hProcess, 5000);
    say("done\n");
    return 0;
}

/* ---- Round 1522 (`spi1226.exe r1522`, #1522 and #1523) ----
 * #1522: what a window of another process gets when a program sends it a
 * message whose lParam points at a text or a structure (SendMessageTimeout
 * from the W and the A function, to a Unicode and an ANSI window), whether
 * PostMessage and SendNotifyMessage take such a message, and a program's
 * own WM_SETTINGCHANGE broadcast.
 * #1523: SPI_SETNONCLIENTMETRICS, SPI_SETWHEELSCROLLLINES and
 * SPI_SETWORKAREA: what they take, what the GETs answer afterwards and what
 * follows (system metrics, a maximised window, the monitor's work area).
 * Every setting changed is put back. */

typedef struct {
    UINT msg;
    const char *name;
    int structure;
} Probe1522;

static const Probe1522 probes1522[] = {
    {WM_SETTINGCHANGE, "WM_SETTINGCHANGE", 0},
    {WM_DEVMODECHANGE, "WM_DEVMODECHANGE", 0},
    {WM_SETTEXT, "WM_SETTEXT", 0},
    {EM_REPLACESEL, "EM_REPLACESEL", 0},
    {LB_ADDSTRING, "LB_ADDSTRING", 0},
    {WM_HELP, "WM_HELP", 1},
    {WM_NOTIFY, "WM_NOTIFY", 1},
    {WM_GETMINMAXINFO, "WM_GETMINMAXINFO", 1},
    {WM_SIZING, "WM_SIZING", 1},
    {WM_MOVING, "WM_MOVING", 1},
    {WM_COPYDATA, "WM_COPYDATA", 1},
};
#define PROBES1522 ((int)(sizeof probes1522 / sizeof *probes1522))

/* A text's units, ASCII as it is, the rest as \xNN (ANSI) or \uNNNN. */
static void units_text(char *buf, size_t n, const void *p, BOOL wide)
{
    size_t at = 0;
    buf[0] = 0;
    __try {
        for (int i = 0; i < 64 && at + 8 < n; i++) {
            unsigned u = wide ? ((const unsigned short *)p)[i] : ((const unsigned char *)p)[i];
            if (!u)
                break;
            if (u >= 0x20 && u < 0x7F) {
                buf[at++] = (char)u;
                buf[at] = 0;
            } else {
                int k = _snprintf_s(buf + at, n - at, _TRUNCATE, wide ? "\\u%04x" : "\\x%02x", u);
                if (k > 0)
                    at += (size_t)k;
            }
        }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        _snprintf_s(buf, n, _TRUNCATE, "(not readable)");
    }
}

static const Probe1522 *probe_of(UINT msg)
{
    for (int i = 0; i < PROBES1522; i++)
        if (probes1522[i].msg == msg)
            return &probes1522[i];
    return NULL;
}

/* A window of round 1522: logs each probed message, what lParam points
 * at (a structure's first eight dwords; the second then overwritten with
 * 5a5a5a5a, to see whether the sender gets it back). */
static LRESULT recv1522(const char *who, HWND h, UINT m, WPARAM w, LPARAM l, BOOL wide)
{
    const Probe1522 *p = probe_of(m);
    if (!p)
        return wide ? DefWindowProcW(h, m, w, l) : DefWindowProcA(h, m, w, l);
    char text[400], t[300];
    DWORD send = InSendMessageEx(NULL);
    if (!l) {
        _snprintf_s(text, sizeof text, _TRUNCATE, "lp=0");
    } else if (!p->structure) {
        units_text(t, sizeof t, (void *)l, wide);
        _snprintf_s(text, sizeof text, _TRUNCATE, "lp=\"%s\"", t);
    } else {
        __try {
            DWORD *d = (DWORD *)l;
            t[0] = 0;
            if (m == WM_COPYDATA) {
                COPYDATASTRUCT *c = (COPYDATASTRUCT *)l;
                units_text(t, sizeof t, c->lpData, FALSE);
            }
            _snprintf_s(text, sizeof text, _TRUNCATE, "lp=[%08lx %08lx %08lx %08lx %08lx %08lx %08lx %08lx] %s", d[0], d[1], d[2],
                d[3], d[4], d[5], d[6], d[7], t);
            if (m != WM_COPYDATA)
                d[1] = 0x5A5A5A5A;
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            _snprintf_s(text, sizeof text, _TRUNCATE, "lp=(not readable)");
        }
    }
    say("  %s got %s wp=%#Ix %s send=%#lx\n", who, p->name, w, text, send);
    return p->structure ? 0x77 : 0;
}

static LRESULT CALLBACK proc_1522w(HWND h, UINT m, WPARAM w, LPARAM l) { return recv1522("pw", h, m, w, l, TRUE); }
static LRESULT CALLBACK proc_1522a(HWND h, UINT m, WPARAM w, LPARAM l) { return recv1522("pa", h, m, w, l, FALSE); }
static LRESULT CALLBACK proc_1522own(HWND h, UINT m, WPARAM w, LPARAM l)
{
    if (m == WM_SETTINGCHANGE)
        return recv1522("own", h, m, w, l, TRUE);
    return DefWindowProcW(h, m, w, l);
}

static int child1522(void)
{
    out_lock = CreateMutexW(NULL, FALSE, NULL);
    HANDLE go = OpenEventW(EVENT_ALL_ACCESS, FALSE, L"spi1522ready");
    HANDLE end = OpenEventW(EVENT_ALL_ACCESS, FALSE, L"spi1522stop");
    make(L"spi1522w", proc_1522w, TRUE);
    make(L"spi1522a", proc_1522a, FALSE);
    pump(50);
    SetEvent(go);
    while (WaitForSingleObject(end, 0) == WAIT_TIMEOUT)
        pump(50);
    return 0;
}

static wchar_t text_w[] = L"Env\x00e9 1522";
static char text_a[] = "Env\xe9 1522";
static DWORD block1522[32];
static char copied1522[] = "hello";

/* lParam for message `p` from a W or an A sender, the block made afresh. */
static LPARAM lparam1522(const Probe1522 *p, BOOL wide)
{
    if (!p->structure)
        return wide ? (LPARAM)text_w : (LPARAM)text_a;
    for (int i = 0; i < 32; i++)
        block1522[i] = 0x11110000u + i;
    if (p->msg == WM_HELP)
        block1522[0] = sizeof(HELPINFO);
    if (p->msg == WM_COPYDATA) {
        COPYDATASTRUCT *c = (COPYDATASTRUCT *)block1522;
        c->dwData = 0x1522;
        c->cbData = sizeof copied1522;
        c->lpData = copied1522;
    }
    return (LPARAM)block1522;
}

static void show_ncm(const char *tag, BOOL ok, const NONCLIENTMETRICSW *m)
{
    const LOGFONTW *f[5] = {&m->lfCaptionFont, &m->lfSmCaptionFont, &m->lfMenuFont, &m->lfStatusFont, &m->lfMessageFont};
    char faces[5][100];
    for (int i = 0; i < 5; i++)
        units_text(faces[i], sizeof faces[i], f[i]->lfFaceName, TRUE);
    say("  %s r=%d cb=%u border=%d scroll=%d x %d caption=%d x %d sm=%d x %d menu=%d x %d padded=%d\n", tag, ok, m->cbSize,
        m->iBorderWidth, m->iScrollWidth, m->iScrollHeight, m->iCaptionWidth, m->iCaptionHeight, m->iSmCaptionWidth,
        m->iSmCaptionHeight, m->iMenuWidth, m->iMenuHeight, m->iPaddedBorderWidth);
    for (int i = 0; i < 5; i++)
        say("    font%d h=%ld w=%ld \"%s\"\n", i, f[i]->lfHeight, f[i]->lfWeight, faces[i]);
}

static void metrics_line(void)
{
    say("  metrics vscroll=%d hscroll=%d caption=%d size=%d x %d smsize=%d x %d smcaption=%d menusize=%d x %d menu=%d border=%d "
        "frame=%d padded=%d\n",
        GetSystemMetrics(SM_CXVSCROLL), GetSystemMetrics(SM_CYHSCROLL), GetSystemMetrics(SM_CYCAPTION),
        GetSystemMetrics(SM_CXSIZE), GetSystemMetrics(SM_CYSIZE), GetSystemMetrics(SM_CXSMSIZE), GetSystemMetrics(SM_CYSMSIZE),
        GetSystemMetrics(SM_CYSMCAPTION), GetSystemMetrics(SM_CXMENUSIZE), GetSystemMetrics(SM_CYMENUSIZE),
        GetSystemMetrics(SM_CYMENU), GetSystemMetrics(SM_CXBORDER), GetSystemMetrics(SM_CXFRAME),
        GetSystemMetrics(SM_CXPADDEDBORDER));
}

static NONCLIENTMETRICSW ncm_orig;

/* SPI_SETNONCLIENTMETRICS of `m` (uiParam `ui`, pvParam NULL when
 * `null`), from the values the runner had; what GET answers after. */
static void ncm_set(const char *tag, void *m, UINT ui, BOOL null)
{
    SystemParametersInfoW(SPI_SETNONCLIENTMETRICS, sizeof ncm_orig, &ncm_orig, 0);
    UINT cb = *(UINT *)m;
    SetLastError(0);
    BOOL r = SystemParametersInfoW(SPI_SETNONCLIENTMETRICS, ui, null ? NULL : m, 0);
    DWORD e = GetLastError();
    say("== ncm %s ui=%u cb=%u r=%d err=%lu cb_after=%u\n", tag, ui, cb, r, e, *(UINT *)m);
    NONCLIENTMETRICSW got = {sizeof got};
    BOOL g = SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof got, &got, 0);
    show_ncm("get", g, &got);
    metrics_line();
}

static HWND maxed;
static RECT work_orig;

static void show_area(const char *tag, BOOL r, DWORD e)
{
    RECT got = {0}, wr = {0};
    BOOL g = SystemParametersInfoW(SPI_GETWORKAREA, 0, &got, 0);
    MONITORINFO mi = {sizeof mi};
    GetMonitorInfoW(MonitorFromWindow(maxed, MONITOR_DEFAULTTOPRIMARY), &mi);
    pump(500);
    GetWindowRect(maxed, &wr);
    say("  %s r=%d err=%lu get=%d %ld %ld %ld %ld monitor work %ld %ld %ld %ld maxed %ld %ld %ld %ld zoomed=%d\n", tag, r, e, g,
        got.left, got.top, got.right, got.bottom, mi.rcWork.left, mi.rcWork.top, mi.rcWork.right, mi.rcWork.bottom, wr.left,
        wr.top, wr.right, wr.bottom, IsZoomed(maxed));
}

static void area_set(const char *tag, RECT *rect, UINT flags, BOOL restore)
{
    if (restore)
        SystemParametersInfoW(SPI_SETWORKAREA, 0, &work_orig, 0);
    if (rect)
        say("== work %s fWinIni=%u rect %ld %ld %ld %ld\n", tag, flags, rect->left, rect->top, rect->right, rect->bottom);
    else
        say("== work %s fWinIni=%u rect NULL\n", tag, flags);
    SetLastError(0);
    BOOL r = SystemParametersInfoW(SPI_SETWORKAREA, 0, rect, flags);
    DWORD e = GetLastError();
    show_area("after", r, e);
}

static int round1522(void)
{
    out_lock = CreateMutexW(NULL, FALSE, NULL);
    maxed = make(L"spi1522own", proc_1522own, TRUE);
    HANDLE child_ready = CreateEventW(NULL, FALSE, FALSE, L"spi1522ready");
    HANDLE child_stop = CreateEventW(NULL, TRUE, FALSE, L"spi1522stop");
    wchar_t self[MAX_PATH], line[MAX_PATH + 16];
    GetModuleFileNameW(NULL, self, MAX_PATH);
    _snwprintf_s(line, MAX_PATH + 16, _TRUNCATE, L"\"%ls\" child1522", self);
    STARTUPINFOW si = {sizeof si};
    PROCESS_INFORMATION pi;
    BOOL started = CreateProcessW(NULL, line, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi);
    say("child started=%d ready=%lu acp=%u\n", started, WaitForSingleObject(child_ready, 10000), GetACP());
    pump(200);
    HWND pw = FindWindowW(L"spi1522w", NULL), pa = FindWindowW(L"spi1522a", NULL);
    HWND targets[2] = {pw, pa};
    const char *target_names[2] = {"pw", "pa"};
    say("sender block at %p, texts at %p (W) %p (A)\n", (void *)block1522, (void *)text_w, (void *)text_a);

    /* Sent and waited for, from the W and the A function, to each window. */
    for (int wide = 1; wide >= 0; wide--)
        for (int t = 0; t < 2; t++)
            for (int i = 0; i < PROBES1522; i++) {
                const Probe1522 *p = &probes1522[i];
                LPARAM lp = lparam1522(p, wide);
                say("== send %s to %s %s\n", wide ? "W" : "A", target_names[t], p->name);
                DWORD_PTR res = 0;
                SetLastError(0);
                LRESULT r = wide ? SendMessageTimeoutW(targets[t], p->msg, 0x15, lp, SMTO_NORMAL, 3000, &res)
                                 : SendMessageTimeoutA(targets[t], p->msg, 0x15, lp, SMTO_NORMAL, 3000, &res);
                DWORD e = GetLastError();
                say("  r=%Id res=%#Ix err=%lu after=[%08lx %08lx]\n", r, res, e, block1522[0], block1522[1]);
            }

    /* Posted and sent unwaited for, to the Unicode window: whether they
     * go, and what arrives. */
    for (int wide = 1; wide >= 0; wide--)
        for (int i = 0; i < PROBES1522; i++) {
            const Probe1522 *p = &probes1522[i];
            for (int how = 0; how < 2; how++) {
                LPARAM lp = lparam1522(p, wide);
                say("== %s %s %s\n", how ? "notify" : "post", wide ? "W" : "A", p->name);
                SetLastError(0);
                BOOL r = how ? (wide ? SendNotifyMessageW(pw, p->msg, 0x15, lp) : SendNotifyMessageA(pw, p->msg, 0x15, lp))
                             : (wide ? PostMessageW(pw, p->msg, 0x15, lp) : PostMessageA(pw, p->msg, 0x15, lp));
                DWORD e = GetLastError();
                say("  r=%d err=%lu\n", r, e);
                pump(400);
            }
        }
    /* lParam 0 posts. */
    for (int how = 0; how < 2; how++) {
        say("== %s W WM_SETTINGCHANGE lp=0\n", how ? "notify" : "post");
        SetLastError(0);
        BOOL r = how ? SendNotifyMessageW(pw, WM_SETTINGCHANGE, 0, 0) : PostMessageW(pw, WM_SETTINGCHANGE, 0, 0);
        DWORD e = GetLastError();
        say("  r=%d err=%lu\n", r, e);
        pump(400);
    }

    /* A program's own broadcast of "Environment", as installers send it. */
    for (int k = 0; k < 6; k++) {
        static const char *names[6] = {"SendMessageTimeoutW", "SendMessageTimeoutA", "SendNotifyMessageW", "SendNotifyMessageA",
            "PostMessageW", "PostMessageA"};
        say("== broadcast %s \"Environment\"\n", names[k]);
        DWORD_PTR res = 0;
        SetLastError(0);
        LRESULT r = 0;
        LPARAM lw = (LPARAM)L"Environment", la = (LPARAM)"Environment";
        switch (k) {
        case 0: r = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, lw, SMTO_ABORTIFHUNG, 1000, &res); break;
        case 1: r = SendMessageTimeoutA(HWND_BROADCAST, WM_SETTINGCHANGE, 0, la, SMTO_ABORTIFHUNG, 1000, &res); break;
        case 2: r = SendNotifyMessageW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, lw); break;
        case 3: r = SendNotifyMessageA(HWND_BROADCAST, WM_SETTINGCHANGE, 0, la); break;
        case 4: r = PostMessageW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, lw); break;
        case 5: r = PostMessageA(HWND_BROADCAST, WM_SETTINGCHANGE, 0, la); break;
        }
        DWORD e = GetLastError();
        say("  r=%Id err=%lu\n", r, e);
        pump(800);
    }

    /* #1523: SPI_SETNONCLIENTMETRICS. */
    ncm_orig.cbSize = sizeof ncm_orig;
    BOOL got = SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof ncm_orig, &ncm_orig, 0);
    show_ncm("== ncm now", got, &ncm_orig);
    metrics_line();
    NONCLIENTMETRICSA ncm_a = {sizeof ncm_a};
    SystemParametersInfoA(SPI_GETNONCLIENTMETRICS, sizeof ncm_a, &ncm_a, 0);
    struct {
        NONCLIENTMETRICSW m;
        DWORD extra[4];
    } big;
    NONCLIENTMETRICSW m = ncm_orig;
    m.iBorderWidth = 3;
    m.iScrollWidth = 20;
    m.iScrollHeight = 21;
    m.iCaptionWidth = 30;
    m.iCaptionHeight = 25;
    m.iSmCaptionWidth = 18;
    m.iSmCaptionHeight = 19;
    m.iMenuWidth = 20;
    m.iMenuHeight = 21;
    m.iPaddedBorderWidth = 2;
    m.lfCaptionFont.lfHeight = -15;
    wcscpy_s(m.lfMessageFont.lfFaceName, LF_FACESIZE, L"Arial");
    ncm_set("changed", &m, sizeof m, FALSE);
    m = ncm_orig;
    m.iScrollWidth = 22;
    m.cbSize = 500;
    ncm_set("cb500", &m, 500, FALSE);
    m = ncm_orig;
    m.iScrollWidth = 23;
    ncm_set("ui0", &m, 0, FALSE);
    m = ncm_orig;
    m.iScrollWidth = 24;
    m.cbSize = 0;
    ncm_set("cb0", &m, sizeof m, FALSE);
    big.m = ncm_orig;
    big.m.iScrollWidth = 25;
    big.m.cbSize = sizeof big;
    ncm_set("cb520", &big, sizeof big, FALSE);
    m = ncm_orig;
    m.iScrollWidth = 26;
    ncm_set("ui500", &m, 500, FALSE);
    m = ncm_orig;
    ncm_set("null", &m, sizeof m, TRUE);
    m = ncm_orig;
    m.iBorderWidth = m.iScrollWidth = m.iScrollHeight = m.iCaptionWidth = m.iCaptionHeight = 0;
    m.iSmCaptionWidth = m.iSmCaptionHeight = m.iMenuWidth = m.iMenuHeight = m.iPaddedBorderWidth = 0;
    ncm_set("zeros", &m, sizeof m, FALSE);
    m = ncm_orig;
    m.iBorderWidth = m.iPaddedBorderWidth = -5;
    m.iScrollWidth = m.iScrollHeight = m.iCaptionWidth = m.iCaptionHeight = -5;
    m.iSmCaptionWidth = m.iSmCaptionHeight = m.iMenuWidth = m.iMenuHeight = -5;
    ncm_set("negative", &m, sizeof m, FALSE);
    m = ncm_orig;
    m.iBorderWidth = m.iPaddedBorderWidth = 60;
    m.iScrollWidth = m.iScrollHeight = m.iCaptionWidth = m.iCaptionHeight = 300;
    m.iSmCaptionWidth = m.iSmCaptionHeight = m.iMenuWidth = m.iMenuHeight = 300;
    ncm_set("large", &m, sizeof m, FALSE);
    {
        NONCLIENTMETRICSA a = ncm_a;
        a.iScrollWidth = 27;
        strcpy_s(a.lfMessageFont.lfFaceName, LF_FACESIZE, "Arial");
        SystemParametersInfoW(SPI_SETNONCLIENTMETRICS, sizeof ncm_orig, &ncm_orig, 0);
        SetLastError(0);
        BOOL r = SystemParametersInfoA(SPI_SETNONCLIENTMETRICS, sizeof a, &a, 0);
        say("== ncm A ui=%u r=%d err=%lu\n", (UINT)sizeof a, r, GetLastError());
        NONCLIENTMETRICSW g = {sizeof g};
        show_ncm("get", SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof g, &g, 0), &g);
        a = ncm_a;
        a.iScrollWidth = 28;
        a.cbSize = 340;
        SystemParametersInfoW(SPI_SETNONCLIENTMETRICS, sizeof ncm_orig, &ncm_orig, 0);
        SetLastError(0);
        r = SystemParametersInfoA(SPI_SETNONCLIENTMETRICS, 340, &a, 0);
        say("== ncm A340 ui=340 r=%d err=%lu\n", r, GetLastError());
        show_ncm("get", SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof g, &g, 0), &g);
    }
    /* The GET with a short cbSize after a SET (what is kept is whole). */
    {
        NONCLIENTMETRICSW g;
        memset(&g, 0xCC, sizeof g);
        g.cbSize = 500;
        SetLastError(0);
        BOOL r = SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, 500, &g, 0);
        say("== ncm get cb500 r=%d err=%lu cb=%u padded=%08x\n", r, GetLastError(), g.cbSize, (unsigned)g.iPaddedBorderWidth);
    }
    SystemParametersInfoW(SPI_SETNONCLIENTMETRICS, sizeof ncm_orig, &ncm_orig, 0);
    {
        NONCLIENTMETRICSW g = {sizeof g};
        SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof g, &g, 0);
        say("== ncm restored same=%d\n", !memcmp(&g, &ncm_orig, sizeof g));
    }

    /* SPI_SETWHEELSCROLLLINES. */
    UINT wheel0 = 0, chars0 = 0;
    SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, &wheel0, 0);
    SystemParametersInfoW(SPI_GETWHEELSCROLLCHARS, 0, &chars0, 0);
    say("== wheel now lines=%u chars=%u\n", wheel0, chars0);
    UINT wheel_values[] = {5, 0, 100, WHEEL_PAGESCROLL, 1000, 0x10000};
    for (int i = 0; i < (int)(sizeof wheel_values / sizeof *wheel_values); i++) {
        SetLastError(0);
        BOOL r = SystemParametersInfoW(SPI_SETWHEELSCROLLLINES, wheel_values[i], NULL, 0);
        DWORD e = GetLastError();
        UINT lines = 0xEEEE, chars = 0xEEEE;
        SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, &lines, 0);
        SystemParametersInfoW(SPI_GETWHEELSCROLLCHARS, 0, &chars, 0);
        say("== wheel set %#x r=%d err=%lu lines=%#x chars=%u\n", wheel_values[i], r, e, lines, chars);
    }
    {
        UINT dummy = 9;
        SetLastError(0);
        BOOL r = SystemParametersInfoW(SPI_SETWHEELSCROLLLINES, 6, &dummy, 0);
        DWORD e = GetLastError();
        UINT lines = 0;
        SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, &lines, 0);
        say("== wheel set 6 with pvParam r=%d err=%lu lines=%u pv=%u\n", r, e, lines, dummy);
    }
    SystemParametersInfoW(SPI_SETWHEELSCROLLLINES, wheel0, NULL, 0);
    say("== wheel changed to 7 fWinIni=3\n");
    SystemParametersInfoW(SPI_SETWHEELSCROLLLINES, 7, NULL, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);
    pump(800);
    say("== wheel back fWinIni=3\n");
    SystemParametersInfoW(SPI_SETWHEELSCROLLLINES, wheel0, NULL, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);
    pump(800);
    {
        UINT lines = 0;
        SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, &lines, 0);
        say("== wheel restored lines=%u\n", lines);
    }

    /* SPI_SETWORKAREA, with a maximised window of the caller's. */
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &work_orig, 0);
    ShowWindow(maxed, SW_MAXIMIZE);
    pump(300);
    int sw = GetSystemMetrics(SM_CXSCREEN), sh = GetSystemMetrics(SM_CYSCREEN);
    say("== work now %ld %ld %ld %ld screen %d x %d\n", work_orig.left, work_orig.top, work_orig.right, work_orig.bottom, sw, sh);
    show_area("now", 1, 0);
    RECT smaller = work_orig;
    smaller.left += 10;
    smaller.bottom -= 40;
    area_set("smaller", &smaller, 0, FALSE);
    {
        HWND later = make(L"spi1522later", proc_1522own, TRUE);
        ShowWindow(later, SW_MAXIMIZE);
        pump(300);
        RECT wr;
        GetWindowRect(later, &wr);
        say("  maximised after %ld %ld %ld %ld\n", wr.left, wr.top, wr.right, wr.bottom);
        DestroyWindow(later);
    }
    area_set("back", &work_orig, 0, FALSE);
    RECT inverted = {100, 100, 50, 50};
    area_set("inverted", &inverted, 0, TRUE);
    RECT beyond = work_orig;
    beyond.right = sw + 100;
    area_set("beyond", &beyond, 0, TRUE);
    RECT off = work_orig;
    off.left = -10;
    area_set("negative left", &off, 0, TRUE);
    RECT empty = {0, 0, 0, 0};
    area_set("empty", &empty, 0, TRUE);
    RECT tiny = {100, 100, 300, 200};
    area_set("small", &tiny, 0, TRUE);
    area_set("null", NULL, 0, TRUE);
    area_set("smaller told", &smaller, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE, TRUE);
    pump(800);
    area_set("smaller again told", &smaller, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE, FALSE);
    pump(800);
    area_set("back told", &work_orig, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE, FALSE);
    pump(800);
    SystemParametersInfoW(SPI_SETWORKAREA, 0, &work_orig, 0);
    {
        RECT g;
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &g, 0);
        say("== work restored same=%d\n", EqualRect(&g, &work_orig));
    }

    SetEvent(child_stop);
    if (started)
        WaitForSingleObject(pi.hProcess, 5000);
    say("done\n");
    return 0;
}
