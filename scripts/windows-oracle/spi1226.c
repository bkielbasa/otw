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

int main(int argc, char **argv)
{
    if (argc > 1 && !strcmp(argv[1], "child"))
        return child();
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
