/* ncm1538: which system metrics, frames and window sizes follow
 * SPI_SETNONCLIENTMETRICS (#1538).
 *
 * For the runner's own metrics and a few sets of NONCLIENTMETRICSW it
 * prints: what SPI_GETNONCLIENTMETRICS answers then, GetSystemMetrics 0..99,
 * AdjustWindowRectEx of some styles, three windows made before the set
 * (their window and client rectangles, the messages they got during the
 * set and after it, the title bar, menu bar and scroll bar rectangles)
 * and the same windows made after it, and WM_GETMINMAXINFO's defaults.
 * The runner's own metrics are set back at the end (and on a crash).
 *
 * cl /nologo /W3 /MT ncm1538.c user32.lib gdi32.lib
 */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdarg.h>
#include <stdio.h>
#include <string.h>

static NONCLIENTMETRICSW orig;
static BOOL have_orig;
static int logging;
static char log_buf[8192];

static void restore(void)
{
    if (have_orig)
        SystemParametersInfoW(SPI_SETNONCLIENTMETRICS, sizeof orig, &orig, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);
}

static LONG WINAPI crashed(EXCEPTION_POINTERS *e)
{
    (void)e;
    restore();
    printf("crashed\n");
    fflush(stdout);
    return EXCEPTION_EXECUTE_HANDLER;
}

static void note(const char *fmt, ...)
{
    va_list ap;
    size_t n = strlen(log_buf);
    if (n > sizeof log_buf - 200)
        return;
    va_start(ap, fmt);
    vsnprintf(log_buf + n, sizeof log_buf - n, fmt, ap);
    va_end(ap);
}

static const char *msg_name(UINT m)
{
    switch (m) {
    case WM_NCCALCSIZE: return "NCCALCSIZE";
    case WM_WINDOWPOSCHANGING: return "POSCHANGING";
    case WM_WINDOWPOSCHANGED: return "POSCHANGED";
    case WM_SIZE: return "SIZE";
    case WM_MOVE: return "MOVE";
    case WM_NCPAINT: return "NCPAINT";
    case WM_PAINT: return "PAINT";
    case WM_ERASEBKGND: return "ERASEBKGND";
    case WM_SETTINGCHANGE: return "SETTINGCHANGE";
    case WM_GETMINMAXINFO: return "GETMINMAXINFO";
    case WM_SYSCOLORCHANGE: return "SYSCOLORCHANGE";
    case WM_THEMECHANGED: return "THEMECHANGED";
    case WM_DWMNCRENDERINGCHANGED: return "DWMNCRENDERINGCHANGED";
    case WM_NCACTIVATE: return "NCACTIVATE";
    case WM_GETICON: return "GETICON";
    case WM_GETTEXT: return "GETTEXT";
    case WM_GETTEXTLENGTH: return "GETTEXTLENGTH";
    case WM_SETFONT: return "SETFONT";
    case 0x0093: return "UAHINITMENU?93";
    case 0x0091: return "UAH91";
    case 0x0092: return "UAH92";
    case 0x0094: return "UAH94";
    case 0x0095: return "UAH95";
    case WM_NCHITTEST: return "NCHITTEST";
    case WM_SETCURSOR: return "SETCURSOR";
    case WM_NCMOUSEMOVE: return "NCMOUSEMOVE";
    case WM_MOUSEMOVE: return "MOUSEMOVE";
    case 0x02E0: return "DPICHANGED";
    case WM_DISPLAYCHANGE: return "DISPLAYCHANGE";
    case WM_STYLECHANGING: return "STYLECHANGING";
    case WM_STYLECHANGED: return "STYLECHANGED";
    case WM_CHILDACTIVATE: return "CHILDACTIVATE";
    default: return NULL;
    }
}

static MINMAXINFO last_mmi;
static int have_mmi;

static LRESULT CALLBACK proc(HWND hwnd, UINT m, WPARAM wp, LPARAM lp)
{
    wchar_t name[16];
    InternalGetWindowText(hwnd, name, 16);
    if (m == WM_GETMINMAXINFO) {
        last_mmi = *(MINMAXINFO *)lp;
        have_mmi = 1;
    }
    if (logging && m != WM_NCHITTEST && m != WM_SETCURSOR && m != WM_MOUSEMOVE && m != WM_NCMOUSEMOVE
        && m != WM_GETTEXT && m != WM_GETTEXTLENGTH && !(m >= 0x90 && m <= 0x95)) {
        const char *n = msg_name(m);
        if (n)
            note(" %ls:%s", name, n);
        else
            note(" %ls:0x%04X", name, m);
        if (m == WM_NCCALCSIZE)
            note("(%d)", (int)wp);
        if (m == WM_WINDOWPOSCHANGING || m == WM_WINDOWPOSCHANGED) {
            WINDOWPOS *p = (WINDOWPOS *)lp;
            note("(%d,%d %dx%d f=0x%X)", p->x, p->y, p->cx, p->cy, p->flags);
        }
        if (m == WM_SIZE)
            note("(%d %dx%d)", (int)wp, LOWORD(lp), HIWORD(lp));
        if (m == WM_SETTINGCHANGE) {
            if (lp)
                note("(0x%X \"%ls\")", (unsigned)wp, (wchar_t *)lp);
            else
                note("(0x%X null)", (unsigned)wp);
        }
    }
    return DefWindowProcW(hwnd, m, wp, lp);
}

#define WS_TOOL (WS_CAPTION | WS_SYSMENU | WS_THICKFRAME)
#define WS_MAIN (WS_OVERLAPPEDWINDOW | WS_VSCROLL | WS_HSCROLL)
#define WS_KID (WS_CHILD | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_VSCROLL | WS_HSCROLL)

struct trio { HWND main, tool, kid; };

static struct trio make(const char *suffix)
{
    struct trio t;
    wchar_t name[16];
    HMENU menu = CreateMenu();
    AppendMenuW(menu, MF_STRING, 1, L"&File");
    AppendMenuW(menu, MF_STRING, 2, L"&Edit");
    swprintf(name, 16, L"main%hs", suffix);
    t.main = CreateWindowExW(0, L"ncm1538", name, WS_MAIN, 100, 100, 400, 300, NULL, menu, NULL, NULL);
    swprintf(name, 16, L"tool%hs", suffix);
    t.tool = CreateWindowExW(WS_EX_TOOLWINDOW, L"ncm1538", name, WS_TOOL, 520, 100, 300, 200, NULL, NULL, NULL, NULL);
    swprintf(name, 16, L"kid%hs", suffix);
    t.kid = CreateWindowExW(0, L"ncm1538", name, WS_KID, 10, 10, 200, 150, t.main, NULL, NULL, NULL);
    ShowWindow(t.main, SW_SHOWNOACTIVATE);
    ShowWindow(t.tool, SW_SHOWNOACTIVATE);
    ShowWindow(t.kid, SW_SHOWNOACTIVATE);
    return t;
}

static void pump(void)
{
    MSG msg;
    while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE))
        DispatchMessageW(&msg);
}

static void show_window(const char *tag, HWND h)
{
    RECT w, c;
    POINT o = {0, 0};
    GetWindowRect(h, &w);
    GetClientRect(h, &c);
    ClientToScreen(h, &o);
    printf("  %s window=%ld,%ld %ldx%ld client=%ldx%ld at=%ld,%ld", tag, w.left, w.top, w.right - w.left, w.bottom - w.top,
        c.right, c.bottom, o.x - w.left, o.y - w.top);
    TITLEBARINFOEX tb = {sizeof tb};
    SendMessageW(h, WM_GETTITLEBARINFOEX, 0, (LPARAM)&tb);
    printf(" title=%ld,%ld %ldx%ld close=%ld,%ld %ldx%ld min=%ld,%ld %ldx%ld", tb.rcTitleBar.left - w.left, tb.rcTitleBar.top - w.top,
        tb.rcTitleBar.right - tb.rcTitleBar.left, tb.rcTitleBar.bottom - tb.rcTitleBar.top,
        tb.rgrect[5].left - w.left, tb.rgrect[5].top - w.top, tb.rgrect[5].right - tb.rgrect[5].left, tb.rgrect[5].bottom - tb.rgrect[5].top,
        tb.rgrect[2].left - w.left, tb.rgrect[2].top - w.top, tb.rgrect[2].right - tb.rgrect[2].left, tb.rgrect[2].bottom - tb.rgrect[2].top);
    MENUBARINFO mb = {sizeof mb};
    if (GetMenuBarInfo(h, OBJID_MENU, 0, &mb))
        printf(" menubar=%ld,%ld %ldx%ld", mb.rcBar.left - w.left, mb.rcBar.top - w.top, mb.rcBar.right - mb.rcBar.left, mb.rcBar.bottom - mb.rcBar.top);
    SCROLLBARINFO sb = {sizeof sb};
    if (GetScrollBarInfo(h, OBJID_VSCROLL, &sb))
        printf(" vscroll=%ld,%ld %ldx%ld arrow=%d", sb.rcScrollBar.left - w.left, sb.rcScrollBar.top - w.top,
            sb.rcScrollBar.right - sb.rcScrollBar.left, sb.rcScrollBar.bottom - sb.rcScrollBar.top, sb.dxyLineButton);
    SCROLLBARINFO hb = {sizeof hb};
    if (GetScrollBarInfo(h, OBJID_HSCROLL, &hb))
        printf(" hscroll=%ld,%ld %ldx%ld arrow=%d", hb.rcScrollBar.left - w.left, hb.rcScrollBar.top - w.top,
            hb.rcScrollBar.right - hb.rcScrollBar.left, hb.rcScrollBar.bottom - hb.rcScrollBar.top, hb.dxyLineButton);
    printf("\n");
}

static void show_trio(const char *tag, struct trio *t)
{
    char s[32];
    sprintf(s, "%s main", tag);
    show_window(s, t->main);
    sprintf(s, "%s tool", tag);
    show_window(s, t->tool);
    sprintf(s, "%s kid", tag);
    show_window(s, t->kid);
}

static void show_ncm(void)
{
    NONCLIENTMETRICSW m = {sizeof m};
    SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof m, &m, 0);
    printf("  ncm border=%d scroll=%d x %d caption=%d x %d sm=%d x %d menu=%d x %d padded=%d fonts=%ld %ld %ld %ld %ld\n",
        m.iBorderWidth, m.iScrollWidth, m.iScrollHeight, m.iCaptionWidth, m.iCaptionHeight, m.iSmCaptionWidth,
        m.iSmCaptionHeight, m.iMenuWidth, m.iMenuHeight, m.iPaddedBorderWidth, m.lfCaptionFont.lfHeight,
        m.lfSmCaptionFont.lfHeight, m.lfMenuFont.lfHeight, m.lfStatusFont.lfHeight, m.lfMessageFont.lfHeight);
}

static void show_metrics(void)
{
    int i;
    printf("  sm");
    for (i = 0; i < 100; i++)
        printf(" %d=%d", i, GetSystemMetrics(i));
    printf("\n");
}

static void show_adjust(void)
{
    static const struct { const char *name; DWORD style, ex; BOOL menu; } cases[] = {
        {"overlapped", WS_OVERLAPPEDWINDOW, 0, FALSE},
        {"overlapped+menu", WS_OVERLAPPEDWINDOW, 0, TRUE},
        {"caption", WS_CAPTION, 0, FALSE},
        {"caption+menu", WS_CAPTION | WS_SYSMENU, 0, TRUE},
        {"tool", WS_TOOL, WS_EX_TOOLWINDOW, FALSE},
        {"thick", WS_POPUP | WS_THICKFRAME, 0, FALSE},
        {"thick+border", WS_POPUP | WS_THICKFRAME | WS_BORDER, 0, FALSE},
        {"dlgframe", WS_POPUP | WS_DLGFRAME, 0, FALSE},
        {"modal", WS_POPUP, WS_EX_DLGMODALFRAME, FALSE},
        {"border", WS_POPUP | WS_BORDER, 0, FALSE},
        {"client", WS_POPUP, WS_EX_CLIENTEDGE, FALSE},
        {"scroll", WS_OVERLAPPEDWINDOW | WS_VSCROLL | WS_HSCROLL, 0, FALSE},
        {"childcap", WS_CHILD | WS_CAPTION, 0, FALSE},
    };
    int i;
    for (i = 0; i < (int)(sizeof cases / sizeof cases[0]); i++) {
        RECT r = {0, 0, 0, 0};
        AdjustWindowRectEx(&r, cases[i].style, cases[i].menu, cases[i].ex);
        printf("  adjust %s %ld %ld %ld %ld\n", cases[i].name, -r.left, -r.top, r.right, r.bottom);
    }
}

static void show_minmax(HWND h)
{
    RECT w;
    GetWindowRect(h, &w);
    have_mmi = 0;
    SetWindowPos(h, NULL, 0, 0, w.right - w.left + 1, w.bottom - w.top, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    SetWindowPos(h, NULL, 0, 0, w.right - w.left, w.bottom - w.top, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    if (have_mmi)
        printf("  minmax maxsize=%ldx%ld maxpos=%ld,%ld mintrack=%ldx%ld maxtrack=%ldx%ld\n", last_mmi.ptMaxSize.x,
            last_mmi.ptMaxSize.y, last_mmi.ptMaxPosition.x, last_mmi.ptMaxPosition.y, last_mmi.ptMinTrackSize.x,
            last_mmi.ptMinTrackSize.y, last_mmi.ptMaxTrackSize.x, last_mmi.ptMaxTrackSize.y);
}

static struct trio before;

/* Set `m` (fWinIni `flags`), then print everything. */
static void state(const char *tag, NONCLIENTMETRICSW *m, UINT flags)
{
    printf("== %s flags=%u\n", tag, flags);
    if (m) {
        log_buf[0] = 0;
        logging = 1;
        BOOL r = SystemParametersInfoW(SPI_SETNONCLIENTMETRICS, sizeof *m, m, flags);
        DWORD e = GetLastError();
        printf("  set r=%d err=%lu during:%s\n", r, r ? 0 : e, log_buf);
        log_buf[0] = 0;
        pump();
        Sleep(300);
        pump();
        logging = 0;
        printf("  after:%s\n", log_buf);
    }
    show_ncm();
    show_metrics();
    show_adjust();
    show_trio("before", &before);
    struct trio now = make("N");
    pump();
    show_trio("made", &now);
    show_minmax(now.main);
    DestroyWindow(now.kid);
    DestroyWindow(now.main);
    DestroyWindow(now.tool);
    pump();
}

static void show_tm(const char *tag, const LOGFONTW *lf)
{
    HDC dc = GetDC(NULL);
    HFONT f = CreateFontIndirectW(lf);
    HGDIOBJ old = SelectObject(dc, f);
    TEXTMETRICW tm;
    SIZE dots;
    GetTextMetricsW(dc, &tm);
    GetTextExtentPoint32W(dc, L"...", 3, &dots);
    printf(" %s=h%ld,a%ld,il%ld,el%ld,avg%ld,max%ld,dots%ld", tag, tm.tmHeight, tm.tmAscent, tm.tmInternalLeading,
        tm.tmExternalLeading, tm.tmAveCharWidth, tm.tmMaxCharWidth, dots.cx);
    SelectObject(dc, old);
    DeleteObject(f);
    ReleaseDC(NULL, dc);
}

/* Round 2: one field at a time from the runner's own metrics. */
static void vary(const char *tag, NONCLIENTMETRICSW *m)
{
    SystemParametersInfoW(SPI_SETNONCLIENTMETRICS, sizeof orig, &orig, 0);
    BOOL r = SystemParametersInfoW(SPI_SETNONCLIENTMETRICS, sizeof *m, m, 0);
    printf("== vary %s r=%d\n", tag, r);
    show_ncm();
    show_metrics();
    NONCLIENTMETRICSW g = {sizeof g};
    SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof g, &g, 0);
    printf("  tm");
    show_tm("cap", &g.lfCaptionFont);
    show_tm("sm", &g.lfSmCaptionFont);
    show_tm("menu", &g.lfMenuFont);
    show_tm("status", &g.lfStatusFont);
    show_tm("msg", &g.lfMessageFont);
    printf("\n");
}

static void round2(void)
{
    static const struct { const char *tag; int field, value; } sizes[] = {
        {"cw30", 3, 30}, {"cw50", 3, 50}, {"ch18", 4, 18}, {"ch26", 4, 26}, {"ch30", 4, 30}, {"ch40", 4, 40},
        {"smw15", 5, 15}, {"smw30", 5, 30}, {"smh18", 6, 18}, {"smh26", 6, 26}, {"smh30", 6, 30},
        {"b2", 0, 2}, {"b4", 0, 4}, {"p0", 9, 0}, {"p8", 9, 8}, {"mh25", 8, 25}, {"mw25", 7, 25},
        {"sw25", 1, 25}, {"sh25", 2, 25}, {"sw12", 1, 12},
    };
    static const struct { const char *tag; int font, height, weight; const wchar_t *face; } fonts[] = {
        {"cap-16", 0, -16, 0, NULL}, {"cap-20", 0, -20, 0, NULL}, {"cap-24", 0, -24, 0, NULL}, {"cap-40", 0, -40, 0, NULL},
        {"cap+20", 0, 20, 0, NULL}, {"capbold", 0, -12, 700, NULL}, {"caparial", 0, -12, 0, L"Arial"},
        {"captimes-20", 0, -20, 0, L"Times New Roman"}, {"sm-20", 1, -20, 0, NULL}, {"sm-40", 1, -40, 0, NULL},
        {"menu-16", 2, -16, 0, NULL}, {"menu-20", 2, -20, 0, NULL}, {"menu-24", 2, -24, 0, NULL}, {"menu-40", 2, -40, 0, NULL},
        {"menuarial", 2, -12, 0, L"Arial"}, {"status-30", 3, -30, 0, NULL}, {"msg-30", 4, -30, 0, NULL},
    };
    int i;
    NONCLIENTMETRICSW m;
    m = orig;
    vary("same", &m);
    for (i = 0; i < (int)(sizeof sizes / sizeof sizes[0]); i++) {
        int *f[] = {&m.iBorderWidth, &m.iScrollWidth, &m.iScrollHeight, &m.iCaptionWidth, &m.iCaptionHeight,
            &m.iSmCaptionWidth, &m.iSmCaptionHeight, &m.iMenuWidth, &m.iMenuHeight, &m.iPaddedBorderWidth};
        m = orig;
        *f[sizes[i].field] = sizes[i].value;
        vary(sizes[i].tag, &m);
    }
    for (i = 0; i < (int)(sizeof fonts / sizeof fonts[0]); i++) {
        LOGFONTW *lf[] = {&m.lfCaptionFont, &m.lfSmCaptionFont, &m.lfMenuFont, &m.lfStatusFont, &m.lfMessageFont};
        m = orig;
        lf[fonts[i].font]->lfHeight = fonts[i].height;
        if (fonts[i].weight)
            lf[fonts[i].font]->lfWeight = fonts[i].weight;
        if (fonts[i].face)
            wcscpy(lf[fonts[i].font]->lfFaceName, fonts[i].face);
        vary(fonts[i].tag, &m);
    }
}

/* ---- Round r1583 (`ncm1538.exe r1583`, #1583) ----
 * Two processes: this one (A) sets SPI_SETNONCLIENTMETRICS,
 * SPI_SETWORKAREA and SPI_SETWHEELSCROLLLINES; another (B, `r1583b`, with
 * a main window, a tool window and a maximised one) waits in
 * WaitForMultipleObjects meanwhile, then prints what its GETs answer and
 * its windows' rectangles before it looks at its queue, the messages its
 * windows get when it does, and the same afterwards with a maximised window
 * made then. A third (C, `r1583c`), started after a set, prints its GETs and
 * a window it makes. The runner's values are set back at the end.
 * `ncm1538.exe r1583 pump`: B looks at its queue while it waits. */

static RECT work0;
static UINT wheel0;
/* `pump`: B looks at its queue while it waits (MsgWaitForMultipleObjects),
 * what it got then printed as "between". */
static int pump_mode;
static BOOL have_work0;

static void restore_all(void)
{
    restore();
    if (have_work0) {
        SystemParametersInfoW(SPI_SETWORKAREA, 0, &work0, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);
        SystemParametersInfoW(SPI_SETWHEELSCROLLLINES, wheel0, NULL, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);
    }
}

static LONG WINAPI crashed_all(EXCEPTION_POINTERS *e)
{
    (void)e;
    restore_all();
    printf("crashed\n");
    fflush(stdout);
    return EXCEPTION_EXECUTE_HANDLER;
}

static void show_values(const char *who)
{
    NONCLIENTMETRICSW m = {sizeof m};
    RECT work;
    UINT wheel = 0;
    MONITORINFO mi = {sizeof mi};
    SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof m, &m, 0);
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &work, 0);
    SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, &wheel, 0);
    POINT p = {200, 200};
    GetMonitorInfoW(MonitorFromPoint(p, MONITOR_DEFAULTTOPRIMARY), &mi);
    printf("  %s ncm border=%d scroll=%d x %d caption=%d x %d menu=%d x %d padded=%d work=%ld %ld %ld %ld monitor=%ld %ld %ld %ld wheel=%u"
        " sm cycaption=%d cxframe=%d cxvscroll=%d cymenu=%d cxsize=%d cxmaximized=%d cymaximized=%d cyfullscreen=%d\n",
        who, m.iBorderWidth, m.iScrollWidth, m.iScrollHeight, m.iCaptionWidth, m.iCaptionHeight, m.iMenuWidth, m.iMenuHeight,
        m.iPaddedBorderWidth, work.left, work.top, work.right, work.bottom, mi.rcWork.left, mi.rcWork.top, mi.rcWork.right,
        mi.rcWork.bottom, wheel, GetSystemMetrics(SM_CYCAPTION), GetSystemMetrics(SM_CXFRAME), GetSystemMetrics(SM_CXVSCROLL),
        GetSystemMetrics(SM_CYMENU), GetSystemMetrics(SM_CXSIZE), GetSystemMetrics(SM_CXMAXIMIZED),
        GetSystemMetrics(SM_CYMAXIMIZED), GetSystemMetrics(SM_CYFULLSCREEN));
}

static HWND make_max(const wchar_t *name)
{
    HWND h = CreateWindowExW(0, L"ncm1538", name, WS_OVERLAPPEDWINDOW, 150, 150, 300, 200, NULL, NULL, NULL, NULL);
    ShowWindow(h, SW_SHOWMAXIMIZED);
    return h;
}

static void show_b(const char *phase, struct trio *t, HWND max)
{
    char s[32];
    show_values(phase);
    sprintf(s, "%s main", phase);
    show_window(s, t->main);
    sprintf(s, "%s tool", phase);
    show_window(s, t->tool);
    sprintf(s, "%s max", phase);
    show_window(s, max);
    printf("  %s zoomed=%d queue=0x%lX\n", phase, IsZoomed(max), GetQueueStatus(QS_ALLINPUT));
}

/* B: report each time A says. */
static int round1583b(void)
{
    HANDLE go = OpenEventW(SYNCHRONIZE | EVENT_MODIFY_STATE, FALSE, L"ncm1583go");
    HANDLE done = OpenEventW(EVENT_MODIFY_STATE, FALSE, L"ncm1583done");
    HANDLE quit = OpenEventW(SYNCHRONIZE, FALSE, L"ncm1583quit");
    struct trio t;
    HWND max;
    if (!go || !done || !quit) {
        printf("  B no events %lu\n", GetLastError());
        return 1;
    }
    t = make("B");
    t.kid = NULL;
    max = make_max(L"maxB");
    pump();
    logging = 1;
    log_buf[0] = 0;
    SetEvent(done);
    for (;;) {
        HANDLE both[2] = {quit, go};
        DWORD w = pump_mode ? MsgWaitForMultipleObjects(2, both, FALSE, 30000, QS_ALLINPUT)
                            : WaitForMultipleObjects(2, both, FALSE, 30000);
        if (pump_mode && w == WAIT_OBJECT_0 + 2) {
            pump();
            continue;
        }
        if (w != WAIT_OBJECT_0 + 1)
            break;
        printf("  B between:%s\n", log_buf);
        log_buf[0] = 0;
        show_b("B pre", &t, max);
        printf("  B pre during:%s\n", log_buf);
        log_buf[0] = 0;
        pump();
        Sleep(300);
        pump();
        printf("  B pumped:%s\n", log_buf);
        log_buf[0] = 0;
        show_b("B post", &t, max);
        HWND made = make_max(L"madeB");
        pump();
        show_window("B post made max", made);
        DestroyWindow(made);
        pump();
        log_buf[0] = 0;
        SetEvent(done);
    }
    return 0;
}

/* C: a process started after a set. */
static int round1583c(void)
{
    struct trio t = make("C");
    pump();
    show_values("C");
    show_window("C main", t.main);
    HWND max = make_max(L"maxC");
    pump();
    show_window("C max", max);
    return 0;
}

static HANDLE start(const char *arg)
{
    wchar_t exe[MAX_PATH], line[MAX_PATH + 32];
    STARTUPINFOW si = {sizeof si};
    PROCESS_INFORMATION pi;
    GetModuleFileNameW(NULL, exe, MAX_PATH);
    swprintf(line, MAX_PATH + 32, L"\"%ls\" %hs", exe, arg);
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
    si.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
    si.hStdError = GetStdHandle(STD_ERROR_HANDLE);
    if (!CreateProcessW(exe, line, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        printf("  start %s failed %lu\n", arg, GetLastError());
        return NULL;
    }
    CloseHandle(pi.hThread);
    return pi.hProcess;
}

static HANDLE go1583, done1583;

/* A sets (`what`), then B reports. */
static void step(const char *tag, UINT action, UINT ui, void *pv, UINT flags)
{
    DWORD t0 = GetTickCount();
    BOOL r = SystemParametersInfoW(action, ui, pv, flags);
    DWORD e = GetLastError();
    DWORD took = GetTickCount() - t0;
    printf("== %s fWinIni=%u r=%d err=%lu took=%lu\n", tag, flags, r, r ? 0 : e, took);
    show_values("A");
    SetEvent(go1583);
    if (WaitForSingleObject(done1583, 20000) != WAIT_OBJECT_0)
        printf("  B did not answer\n");
}

static int round1583(void)
{
    HANDLE quit = CreateEventW(NULL, TRUE, FALSE, L"ncm1583quit");
    HANDLE b;
    go1583 = CreateEventW(NULL, FALSE, FALSE, L"ncm1583go");
    done1583 = CreateEventW(NULL, FALSE, FALSE, L"ncm1583done");
    SetUnhandledExceptionFilter(crashed_all);
    have_work0 = SystemParametersInfoW(SPI_GETWORKAREA, 0, &work0, 0)
        && SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, &wheel0, 0);
    printf("== r1583 work %ld %ld %ld %ld wheel %u screen %d x %d\n", work0.left, work0.top, work0.right, work0.bottom, wheel0,
        GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    b = start(pump_mode ? "r1583b pump" : "r1583b");
    if (!b || WaitForSingleObject(done1583, 20000) != WAIT_OBJECT_0) {
        printf("  B did not start\n");
        return 1;
    }
    printf("== B ready\n");
    SetEvent(go1583);
    WaitForSingleObject(done1583, 20000);

    NONCLIENTMETRICSW m = orig;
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
    step("ncm changed", SPI_SETNONCLIENTMETRICS, sizeof m, &m, 0);
    step("ncm restored", SPI_SETNONCLIENTMETRICS, sizeof orig, &orig, 0);
    step("ncm changed told", SPI_SETNONCLIENTMETRICS, sizeof m, &m, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);
    {
        HANDLE c = start("r1583c");
        if (c) {
            WaitForSingleObject(c, 20000);
            CloseHandle(c);
        }
    }
    step("ncm restored told", SPI_SETNONCLIENTMETRICS, sizeof orig, &orig, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);

    RECT smaller = work0;
    smaller.left += 10;
    smaller.bottom -= 40;
    step("work smaller", SPI_SETWORKAREA, 0, &smaller, 0);
    step("work back", SPI_SETWORKAREA, 0, &work0, 0);
    RECT other = work0;
    other.left += 20;
    other.top += 30;
    other.bottom -= 60;
    step("work other told", SPI_SETWORKAREA, 0, &other, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);
    {
        HANDLE c = start("r1583c");
        if (c) {
            WaitForSingleObject(c, 20000);
            CloseHandle(c);
        }
    }
    step("work back told", SPI_SETWORKAREA, 0, &work0, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);

    step("wheel 7", SPI_SETWHEELSCROLLLINES, 7, NULL, 0);
    step("wheel 9 told", SPI_SETWHEELSCROLLLINES, 9, NULL, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);
    {
        HANDLE c = start("r1583c");
        if (c) {
            WaitForSingleObject(c, 20000);
            CloseHandle(c);
        }
    }
    step("wheel back", SPI_SETWHEELSCROLLLINES, wheel0, NULL, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);

    SetEvent(quit);
    WaitForSingleObject(b, 20000);
    restore_all();
    {
        NONCLIENTMETRICSW now = {sizeof now};
        RECT work;
        UINT wheel = 0;
        SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof now, &now, 0);
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &work, 0);
        SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, &wheel, 0);
        printf("same=%d work=%d wheel=%d\ndone\n", !memcmp(&now, &orig, sizeof now), EqualRect(&work, &work0), wheel == wheel0);
    }
    return 0;
}

int main(int argc, char **argv)
{
    SetUnhandledExceptionFilter(crashed);
    setvbuf(stdout, NULL, _IONBF, 0);
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"ncm1538";
    wc.hCursor = LoadCursor(NULL, IDC_ARROW);
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    RegisterClassW(&wc);
    orig.cbSize = sizeof orig;
    if (argc > 1 && !strcmp(argv[1], "r1583b"))
        return pump_mode = argc > 2 && !strcmp(argv[2], "pump"), round1583b();
    if (argc > 1 && !strcmp(argv[1], "r1583c"))
        return round1583c();
    have_orig = SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof orig, &orig, 0);
    if (argc > 1 && !strcmp(argv[1], "r1583"))
        return pump_mode = argc > 2 && !strcmp(argv[2], "pump"), round1583();
    {
        HDC dc = GetDC(NULL);
        printf("dpi=%d have=%d\n", GetDeviceCaps(dc, LOGPIXELSY), have_orig);
        ReleaseDC(NULL, dc);
    }
    if (argc > 1 && !strcmp(argv[1], "r2")) {
        round2();
        restore();
        NONCLIENTMETRICSW now = {sizeof now};
        SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof now, &now, 0);
        printf("same=%d\ndone\n", !memcmp(&now, &orig, sizeof now));
        return 0;
    }
    before = make("");
    pump();

    state("default", NULL, 0);
    NONCLIENTMETRICSW m = orig;
    state("same", &m, 0);

    m = orig;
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
    state("changed", &m, 0);

    state("restored0", &orig, 0);
    state("changedtell", &m, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);
    m = orig;
    state("restoredtell", &m, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);

    m = orig;
    m.iBorderWidth = 5;
    m.iPaddedBorderWidth = 0;
    state("border5", &m, 0);

    m = orig;
    m.iScrollWidth = 30;
    m.iScrollHeight = 10;
    state("scroll30x10", &m, 0);

    m = orig;
    m.iCaptionHeight = 17;
    m.iSmCaptionHeight = 17;
    m.iMenuHeight = 17;
    m.iMenuWidth = 17;
    state("small", &m, 0);

    m = orig;
    m.lfCaptionFont.lfHeight = -30;
    m.lfSmCaptionFont.lfHeight = -30;
    m.lfMenuFont.lfHeight = -30;
    state("bigfonts", &m, 0);

    m = orig;
    m.iCaptionHeight = 40;
    m.iSmCaptionHeight = 35;
    m.iMenuHeight = 30;
    m.iMenuWidth = 25;
    m.iPaddedBorderWidth = 10;
    m.iBorderWidth = 1;
    state("big", &m, 0);

    m = orig;
    state("restored", &m, 0);
    NONCLIENTMETRICSW now = {sizeof now};
    SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof now, &now, 0);
    printf("same=%d\n", !memcmp(&now, &orig, sizeof now));
    restore();
    printf("done\n");
    return 0;
}
