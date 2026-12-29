/* The shell's progress dialog, CLSID_ProgressDialog (#2771).
 *
 * Prints what IProgressDialog and IOleWindow answer before
 * StartProgressDialog, while the dialog is up and after
 * StopProgressDialog; which thread the window belongs to, who owns it and
 * whether the owner is enabled, with each PROGDLG_* flag; when it is on the
 * screen; its styles, its place and its children; when HasUserCancelled
 * turns true and what the window does then; what the progress bar holds
 * after SetProgress and SetProgress64. The calling thread never pumps
 * messages between Start and Stop unless a part says so.
 *
 * Texts are not printed: only their length and whether they are the
 * probe's own.
 *
 *   cl /nologo /W3 /MT /EHsc prog2771.cpp ole32.lib user32.lib gdi32.lib shell32.lib advapi32.lib uuid.lib
 */
#define UNICODE
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <shlobj.h>
#include <shlwapi.h>
#include <commctrl.h>
#include <stdio.h>

static const char *part = "";
static HWND owner;
static DWORD me;
static const wchar_t *mine[] = { L"probe title", L"probe one", L"probe two", L"probe three", L"probe cancel" };

static const char *whose(HWND w) {
    static char other[80];
    if (!w) return "none";
    if (w == owner) return "owner";
    if (w == GetDesktopWindow()) return "desktop";
    char c[60] = "";
    GetClassNameA(w, c, 60);
    sprintf(other, "class:%s", c);
    return other;
}

static const char *text_of(HWND w) {
    static char out[60];
    wchar_t t[300] = L"";
    DWORD_PTR n = 0;
    if (!SendMessageTimeoutW(w, WM_GETTEXT, 300, (LPARAM)t, SMTO_ABORTIFHUNG, 2000, &n)) return "no answer";
    for (int i = 0; i < 5; i++)
        if (!wcscmp(t, mine[i])) {
            sprintf(out, "mine%d", i);
            return out;
        }
    sprintf(out, "len%d", (int)wcslen(t));
    return out;
}

static BOOL CALLBACK child(HWND w, LPARAM) {
    char c[80] = "";
    RECT r;
    GetClassNameA(w, c, 80);
    GetWindowRect(w, &r);
    MapWindowPoints(NULL, GetAncestor(w, GA_ROOT), (POINT *)&r, 2);
    printf("%s   child class=%s id=%d style=%08lx ex=%08lx visible=%d enabled=%d at=%ld,%ld size=%ldx%ld text=%s", part, c, GetDlgCtrlID(w), GetWindowLongW(w, GWL_STYLE),
           GetWindowLongW(w, GWL_EXSTYLE), IsWindowVisible(w), IsWindowEnabled(w), r.left, r.top, r.right - r.left, r.bottom - r.top, text_of(w));
    if (!_stricmp(c, "msctls_progress32"))
        printf(" bar pos=%ld low=%ld high=%ld", (long)SendMessageW(w, PBM_GETPOS, 0, 0), (long)SendMessageW(w, PBM_GETRANGE, 1, 0), (long)SendMessageW(w, PBM_GETRANGE, 0, 0));
    printf("\n");
    return TRUE;
}

struct Find { HWND got; };
static BOOL CALLBACK other_thread(HWND w, LPARAM l) {
    DWORD pid, tid = GetWindowThreadProcessId(w, &pid);
    char c[80] = "";
    GetClassNameA(w, c, 80);
    if (pid == GetCurrentProcessId() && w != owner && (IsWindowVisible(w) || !strcmp(c, "#32770") || !strcmp(c, "OperationStatusWindow"))) {
        printf("%s   top class=%s mythread=%d visible=%d\n", part, c, tid == me, IsWindowVisible(w));
        ((Find *)l)->got = w;
    }
    return TRUE;
}

static HWND window_of(IUnknown *p, const char *when) {
    IOleWindow *o = NULL;
    HRESULT q = p->QueryInterface(IID_IOleWindow, (void **)&o);
    HWND w = (HWND)(LONG_PTR)0x1234;
    HRESULT g = 0;
    if (o) {
        g = o->GetWindow(&w);
        o->Release();
    }
    printf("%s %s IOleWindow=%08lx GetWindow=%08lx window=%s\n", part, when, q, g, w == (HWND)(LONG_PTR)0x1234 ? "untouched" : w ? "some" : "none");
    return w == (HWND)(LONG_PTR)0x1234 ? NULL : w;
}

static void look(HWND w, const char *when, bool children) {
    if (!w) return;
    if (!IsWindow(w)) {
        printf("%s %s gone\n", part, when);
        return;
    }
    RECT r, c;
    char k[80] = "";
    DWORD pid = 0, tid = GetWindowThreadProcessId(w, &pid);
    DWORD_PTR n = 0;
    GetClassNameA(w, k, 80);
    GetWindowRect(w, &r);
    GetClientRect(w, &c);
    LRESULT answers = SendMessageTimeoutW(w, WM_NULL, 0, 0, SMTO_ABORTIFHUNG, 2000, &n);
    printf("%s %s class=%s mythread=%d mypid=%d visible=%d enabled=%d owner=%s parent=%s ownerenabled=%d style=%08lx ex=%08lx size=%ldx%ld client=%ldx%ld answers=%d text=%s\n", part, when, k, tid == me,
           pid == GetCurrentProcessId(), IsWindowVisible(w), IsWindowEnabled(w), whose(GetWindow(w, GW_OWNER)), whose(GetAncestor(w, GA_PARENT)), IsWindowEnabled(owner), GetWindowLongW(w, GWL_STYLE),
           GetWindowLongW(w, GWL_EXSTYLE), r.right - r.left, r.bottom - r.top, c.right, c.bottom, answers != 0, text_of(w));
    if (children) {
        RECT o, wa;
        GetWindowRect(owner, &o);
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &wa, 0);
        printf("%s %s place: window %ld,%ld owner %ld,%ld %ldx%ld work %ldx%ld menuclose=%x active=%s\n", part, when, r.left, r.top, o.left, o.top, o.right - o.left, o.bottom - o.top, wa.right, wa.bottom,
               GetMenuState(GetSystemMenu(w, FALSE), SC_CLOSE, MF_BYCOMMAND), whose(GetForegroundWindow()));
        EnumChildWindows(w, child, 0);
    }
}

static IProgressDialog *make() {
    IProgressDialog *p = NULL;
    HRESULT h = CoCreateInstance(CLSID_ProgressDialog, NULL, CLSCTX_INPROC_SERVER, IID_IProgressDialog, (void **)&p);
    if (h) printf("%s create=%08lx\n", part, h);
    return p;
}

static void answers(IProgressDialog *p, const char *when) {
    printf("%s %s SetTitle=%08lx null=%08lx\n", part, when, p->SetTitle(mine[0]), p->SetTitle(NULL));
    p->SetTitle(mine[0]);
    printf("%s %s SetLine 0=%08lx 1=%08lx 2=%08lx 3=%08lx 4=%08lx null=%08lx\n", part, when, p->SetLine(0, L"x", FALSE, NULL), p->SetLine(1, mine[1], FALSE, NULL), p->SetLine(2, mine[2], FALSE, NULL),
           p->SetLine(3, mine[3], FALSE, NULL), p->SetLine(4, L"x", FALSE, NULL), p->SetLine(1, NULL, FALSE, NULL));
    p->SetLine(1, mine[1], FALSE, NULL);
    printf("%s %s SetCancelMsg=%08lx null=%08lx\n", part, when, p->SetCancelMsg(mine[4], NULL), p->SetCancelMsg(NULL, NULL));
    p->SetCancelMsg(mine[4], NULL);
    printf("%s %s SetAnimation none=%08lx bad=%08lx\n", part, when, p->SetAnimation(NULL, 0), p->SetAnimation(GetModuleHandleW(NULL), 77));
    printf("%s %s SetProgress=%08lx zero=%08lx over=%08lx SetProgress64=%08lx zero=%08lx\n", part, when, p->SetProgress(1, 4), p->SetProgress(0, 0), p->SetProgress(9, 4), p->SetProgress64(1, 4), p->SetProgress64(0, 0));
    printf("%s %s Timer reset=%08lx pause=%08lx resume=%08lx other=%08lx\n", part, when, p->Timer(PDTIMER_RESET, NULL), p->Timer(PDTIMER_PAUSE, NULL), p->Timer(PDTIMER_RESUME, NULL), p->Timer(9, NULL));
    printf("%s %s HasUserCancelled=%d\n", part, when, p->HasUserCancelled());
}

/* Wait (no messages taken) until the window is on the screen; ms or -1. */
static int shown_after(HWND w, DWORD most) {
    DWORD t = GetTickCount();
    while (GetTickCount() - t < most) {
        if (IsWindowVisible(w)) return (int)(GetTickCount() - t);
        Sleep(10);
    }
    return -1;
}

static int gone_after(HWND w, DWORD most) {
    DWORD t = GetTickCount();
    while (GetTickCount() - t < most) {
        if (!IsWindow(w)) return (int)(GetTickCount() - t);
        Sleep(10);
    }
    return -1;
}

static void object() {
    part = "object";
    static const struct { const char *name; const wchar_t *iid; } ids[] = {
        { "IUnknown", L"{00000000-0000-0000-C000-000000000046}" },
        { "IProgressDialog", L"{EBBC7C04-315E-11D2-B62F-006097DF5BD4}" },
        { "IOleWindow", L"{00000114-0000-0000-C000-000000000046}" },
        { "IActionProgressDialog", L"{49FF1172-EADC-446D-9285-156453A6431C}" },
        { "IActionProgress", L"{49FF1173-EADC-446D-9285-156453A6431C}" },
        { "IOperationsProgressDialog", L"{0C9FB851-E5C9-43EB-A370-F0677B13874C}" },
        { "IObjectWithSite", L"{FC4801A3-2BA9-11CF-A229-00AA003D7352}" },
        { "IServiceProvider", L"{6D5140C1-7436-11CE-8034-00AA006009FA}" },
        { "IPersist", L"{0000010C-0000-0000-C000-000000000046}" },
        { "IDispatch", L"{00020400-0000-0000-C000-000000000046}" },
        { "IMarshal", L"{00000003-0000-0000-C000-000000000046}" },
        { "IAgileObject", L"{94EA2B94-E9CC-49E0-C0FF-EE64CA8F5B90}" },
    };
    for (auto &i : ids) {
        IID iid;
        IUnknown *u = NULL;
        CLSIDFromString(i.iid, &iid);
        HRESULT h = CoCreateInstance(CLSID_ProgressDialog, NULL, CLSCTX_INPROC_SERVER, iid, (void **)&u);
        printf("object %s create=%08lx\n", i.name, h);
        if (u) u->Release();
    }
    IProgressDialog *p = make();
    if (!p) return;
    IUnknown *agg = NULL;
    HRESULT h = CoCreateInstance(CLSID_ProgressDialog, p, CLSCTX_INPROC_SERVER, IID_IUnknown, (void **)&agg);
    printf("object aggregated=%08lx\n", h);
    ULONG a = p->AddRef(), r = p->Release();
    printf("object addref=%lu release=%lu\n", a, r);
    IOleWindow *o = NULL;
    p->QueryInterface(IID_IOleWindow, (void **)&o);
    if (o) {
        printf("object olewindow same=%d help=%08lx/%08lx\n", (void *)o == (void *)p, o->ContextSensitiveHelp(TRUE), o->ContextSensitiveHelp(FALSE));
        o->Release();
    }
    printf("object last release=%lu\n", p->Release());
}

static void states() {
    part = "states";
    IProgressDialog *p = make();
    if (!p) return;
    window_of(p, "before");
    printf("states before Stop=%08lx\n", p->StopProgressDialog());
    answers(p, "before");
    printf("states Start=%08lx\n", p->StartProgressDialog(owner, NULL, PROGDLG_NORMAL, NULL));
    HWND w = window_of(p, "started");
    look(w, "at once", false);
    p->AddRef();
    printf("states refs while up=%lu\n", p->Release());
    printf("states Start again=%08lx\n", p->StartProgressDialog(owner, NULL, PROGDLG_NORMAL, NULL));
    printf("states same window=%d\n", window_of(p, "started again") == w);
    answers(p, "up");
    Sleep(1500);
    Find f = {};
    EnumWindows(other_thread, (LPARAM)&f);
    printf("states Stop=%08lx\n", p->StopProgressDialog());
    look(w, "at Stop's return", false);
    printf("states gone=%s\n", gone_after(w, 3000) >= 0 ? "yes" : "no");
    window_of(p, "stopped");
    answers(p, "stopped");
    printf("states Stop again=%08lx\n", p->StopProgressDialog());
    printf("states Start after Stop=%08lx\n", p->StartProgressDialog(owner, NULL, PROGDLG_NORMAL, NULL));
    HWND again = window_of(p, "restarted");
    printf("states restarted shown=%s\n", shown_after(again, 4000) >= 0 ? "yes" : "no");
    printf("states Stop of that=%08lx\n", p->StopProgressDialog());
    printf("states last release=%lu\n", p->Release());
}

static void flags(const char *name, DWORD f, HWND parent) {
    char label[60];
    sprintf(label, "flags %s", name);
    part = label;
    IProgressDialog *p = make();
    if (!p) return;
    p->SetTitle(mine[0]);
    p->SetLine(1, mine[1], FALSE, NULL);
    p->SetLine(2, mine[2], FALSE, NULL);
    printf("%s Start=%08lx\n", part, p->StartProgressDialog(parent, NULL, f, NULL));
    HWND w = window_of(p, "started");
    look(w, "at once", false);
    int ms = shown_after(w, 5000);
    printf("%s shown=%s\n", part, ms < 0 ? "never" : ms < 100 ? "at once" : ms < 700 ? "under 700 ms" : "later");
    fprintf(stderr, "%s shown after %d ms\n", part, ms);
    p->SetLine(3, mine[3], FALSE, NULL);
    p->SetProgress(1, 4);
    Sleep(500);
    look(w, "shown", true);
    p->SetProgress64(0x300000000ull, 0x400000000ull);
    Sleep(300);
    look(w, "at 3/4 of 16 GiB", true);
    printf("%s Stop=%08lx\n", part, p->StopProgressDialog());
    look(w, "at Stop's return", false);
    printf("%s ownerenabled=%d gone=%s\n", part, IsWindowEnabled(owner), gone_after(w, 3000) >= 0 ? "yes" : "no");
    p->Release();
}

static void cancel(const char *name, UINT msg, WPARAM wp, DWORD f) {
    char label[60];
    sprintf(label, "cancel %s", name);
    part = label;
    IProgressDialog *p = make();
    if (!p) return;
    p->SetTitle(mine[0]);
    p->SetCancelMsg(mine[4], NULL);
    p->SetLine(1, mine[1], FALSE, NULL);
    p->StartProgressDialog(owner, NULL, f, NULL);
    HWND w = window_of(p, "started");
    shown_after(w, 5000);
    p->SetLine(2, mine[2], FALSE, NULL);
    p->SetLine(3, mine[3], FALSE, NULL);
    p->SetProgress(1, 4);
    Sleep(300);
    printf("%s before=%d\n", part, p->HasUserCancelled());
    DWORD_PTR n = 0;
    LRESULT sent = SendMessageTimeoutW(w, msg, wp, 0, SMTO_ABORTIFHUNG, 3000, &n);
    printf("%s sent=%d cancelled as it returns=%d\n", part, sent != 0, p->HasUserCancelled());
    int i;
    for (i = 0; i < 100 && !p->HasUserCancelled(); i++) Sleep(20);
    printf("%s cancelled later=%d\n", part, p->HasUserCancelled());
    Sleep(300);
    look(w, "after", true);
    printf("%s SetLine=%08lx SetProgress=%08lx SetTitle=%08lx\n", part, p->SetLine(2, mine[3], FALSE, NULL), p->SetProgress(2, 4), p->SetTitle(mine[1]));
    Sleep(300);
    look(w, "set after", true);
    HRESULT stopped = p->StopProgressDialog();
    printf("%s Stop=%08lx cancelled=%d\n", part, stopped, p->HasUserCancelled());
    printf("%s gone=%s\n", part, gone_after(w, 3000) >= 0 ? "yes" : "no");
    printf("%s cancelled once gone=%d\n", part, p->HasUserCancelled());
    p->StartProgressDialog(owner, NULL, f, NULL);
    printf("%s started again cancelled=%d\n", part, p->HasUserCancelled());
    p->StopProgressDialog();
    p->Release();
}

/* The window's Cancel button pressed as a person does, by its own message. */
static BOOL CALLBACK find_button(HWND w, LPARAM l) {
    char c[40] = "";
    GetClassNameA(w, c, 40);
    if (!_stricmp(c, "Button") && IsWindowVisible(w)) {
        *(HWND *)l = w;
        return FALSE;
    }
    return TRUE;
}

static void button() {
    part = "button";
    IProgressDialog *p = make();
    if (!p) return;
    p->StartProgressDialog(NULL, NULL, PROGDLG_NORMAL, NULL);
    HWND w = window_of(p, "started"), b = NULL;
    shown_after(w, 5000);
    EnumChildWindows(w, find_button, (LPARAM)&b);
    printf("button found=%d id=%d\n", b != NULL, b ? GetDlgCtrlID(b) : 0);
    if (b) {
        DWORD_PTR n;
        SendMessageTimeoutW(b, BM_CLICK, 0, 0, SMTO_ABORTIFHUNG, 3000, &n);
        Sleep(300);
        printf("button cancelled=%d enabled=%d visible=%d dialog=%d\n", p->HasUserCancelled(), IsWindowEnabled(b), IsWindowVisible(b), IsWindow(w));
    }
    p->StopProgressDialog();
    p->Release();
}

/* The last reference let go with the dialog up. */
static void left_open() {
    part = "left";
    IProgressDialog *p = make();
    if (!p) return;
    p->StartProgressDialog(owner, NULL, PROGDLG_NORMAL, NULL);
    HWND w = window_of(p, "started");
    shown_after(w, 5000);
    printf("left release=%lu\n", p->Release());
    int ms = gone_after(w, 3000);
    printf("left gone=%s\n", ms < 0 ? "no" : "yes");
}

/* Lines too long for the window, with and without fCompactPath. */
static void compact() {
    part = "compact";
    IProgressDialog *p = make();
    if (!p) return;
    const wchar_t *path = L"C:\\a folder with a long name\\another folder with a long name\\a third folder with a long name\\and the file at the end.txt";
    p->StartProgressDialog(owner, NULL, PROGDLG_NORMAL, NULL);
    HWND w = window_of(p, "started");
    shown_after(w, 5000);
    printf("compact plain=%08lx compact=%08lx given=%d\n", p->SetLine(1, path, FALSE, NULL), p->SetLine(2, path, TRUE, NULL), (int)wcslen(path));
    Sleep(300);
    look(w, "shown", true);
    p->StopProgressDialog();
    p->Release();
}

static LRESULT CALLBACK proc(HWND w, UINT m, WPARAM a, LPARAM b) { return DefWindowProcW(w, m, a, b); }

/* Round 2: what the first left open. */

static void pump(DWORD ms) {
    DWORD t = GetTickCount();
    MSG m;
    while (GetTickCount() - t < ms) {
        while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) DispatchMessageW(&m);
        Sleep(5);
    }
}

static BOOL CALLBACK find_bar(HWND w, LPARAM l) {
    char c[40] = "";
    GetClassNameA(w, c, 40);
    if (!_stricmp(c, "msctls_progress32")) *(HWND *)l = w;
    return TRUE;
}

/* When SetProgress stops answering S_FALSE; an owner that takes its
   messages; what the owner and the window are over Stop. */
static void timeline(const char *name, HWND parent, DWORD f, bool pumping) {
    char label[60];
    sprintf(label, "timeline %s", name);
    part = label;
    IProgressDialog *p = make();
    if (!p) return;
    p->StartProgressDialog(parent, NULL, f, NULL);
    HWND w = window_of(p, "started"), bar = NULL;
    int before = -1, after = -1, disabled_hidden = 0;
    DWORD t = GetTickCount(), shown = 0;
    for (int i = 0; i < 300; i++) {
        HRESULT h = p->SetProgress(i % 4, 4);
        if (IsWindowVisible(w)) {
            if (!shown) shown = GetTickCount() - t;
            after = h;
        } else {
            before = h;
            if (!IsWindowEnabled(owner)) disabled_hidden = 1;
        }
        if (shown && GetTickCount() - t > shown + 200) break;
        if (pumping) pump(10); else Sleep(10);
    }
    printf("%s SetProgress hidden=%08lx shown=%08lx evershown=%d ownerdisabledwhilehidden=%d ownerenabled=%d\n", part, (long)before, (long)after, shown != 0, disabled_hidden, IsWindowEnabled(owner));
    fprintf(stderr, "%s shown after %lu ms\n", part, shown);
    EnumChildWindows(w, find_bar, (LPARAM)&bar);
    static const DWORD steps[][2] = { { 1, 3 }, { 2, 3 }, { 9, 4 }, { 0, 0 }, { 1, 0 }, { 1, 2000 }, { 1999, 2000 }, { 0, 7 } };
    for (auto &s : steps) {
        HRESULT h = p->SetProgress(s[0], s[1]);
        if (pumping) pump(100); else Sleep(100);
        printf("%s SetProgress(%lu, %lu)=%08lx bar=%ld\n", part, s[0], s[1], h, (long)SendMessageW(bar, PBM_GETPOS, 0, 0));
    }
    HRESULT h = p->StopProgressDialog();
    printf("%s Stop=%08lx ownerenabled=%d", part, h, IsWindowEnabled(owner));
    if (pumping) pump(500); else Sleep(500);
    printf(" gone=%d ownerenabledlater=%d", !IsWindow(w), IsWindowEnabled(owner));
    printf(" release=%lu\n", p->Release());
}

/* The last reference let go with the dialog up and the owner's thread
   taking its messages, or no owner. */
static void left_pumping(HWND parent) {
    part = parent ? "left pumping" : "left noowner";
    IProgressDialog *p = make();
    if (!p) return;
    p->StartProgressDialog(parent, NULL, PROGDLG_NORMAL, NULL);
    HWND w = window_of(p, "started");
    pump(1500);
    printf("%s release=%lu", part, p->Release());
    pump(1500);
    printf(" gone=%d\n", !IsWindow(w));
}

/* Where the window has ink: its client area in rows of anything but the
   colour of its first pixel, with their left and right ends. */
static void rows(HWND w, const char *when) {
    RECT c;
    GetClientRect(w, &c);
    HDC s = GetDC(w), d = CreateCompatibleDC(s);
    HBITMAP b = CreateCompatibleBitmap(s, c.right, c.bottom);
    SelectObject(d, b);
    BitBlt(d, 0, 0, c.right, c.bottom, s, 0, 0, SRCCOPY);
    int from = -1, left = 0, right = 0;
    COLORREF ground = GetPixel(d, 1, 1);
    printf("%s %s ground=%06lx below=%06lx rows", part, when, ground, GetPixel(d, 1, c.bottom - 2));
    for (int y = 0; y <= c.bottom; y++) {
        int l = -1, r = -1;
        COLORREF g = y < c.bottom ? GetPixel(d, 1, y) : 0;
        if (y < c.bottom)
            for (int x = 0; x < c.right; x++)
                if (GetPixel(d, x, y) != g) {
                    if (l < 0) l = x;
                    r = x;
                }
        if (l >= 0) {
            if (from < 0) from = y, left = l, right = r;
            if (l < left) left = l;
            if (r > right) right = r;
        } else if (from >= 0) {
            printf(" %d-%d:%d-%d", from, y - 1, left, right);
            from = -1;
        }
    }
    printf("\n");
    DeleteDC(d);
    DeleteObject(b);
    ReleaseDC(w, s);
}

static void inked(const char *name, int lines, DWORD f) {
    char label[60];
    sprintf(label, "ink %s", name);
    part = label;
    IProgressDialog *p = make();
    if (!p) return;
    p->SetTitle(mine[0]);
    p->SetCancelMsg(mine[4], NULL);
    for (int i = 1; i <= 3; i++)
        if (lines & 1 << i) p->SetLine(i, mine[i], FALSE, NULL);
    p->StartProgressDialog(NULL, NULL, f, NULL);
    HWND w = window_of(p, "started");
    pump(1600);
    SetWindowPos(w, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOSIZE);
    pump(300);
    rows(w, "shown");
    PostMessageW(w, WM_COMMAND, IDCANCEL, 0);
    pump(500);
    printf("%s cancelled=%d\n", part, p->HasUserCancelled());
    rows(w, "cancelled");
    p->SetLine(1, mine[1], FALSE, NULL);
    p->SetLine(2, mine[2], FALSE, NULL);
    p->SetLine(3, mine[3], FALSE, NULL);
    pump(300);
    rows(w, "lines set after");
    p->StopProgressDialog();
    p->Release();
    pump(300);
}

/* Round 3: the class's DLL; Cancel with no SetCancelMsg; whether a value
   SetProgress answered S_FALSE for is shown later, and when it does. */
static void round3() {
    part = "round3";
    wchar_t dll[MAX_PATH] = L"", model[40] = L"";
    DWORD size = sizeof dll;
    RegGetValueW(HKEY_CLASSES_ROOT, L"CLSID\\{F8383852-FCD3-11D1-A6B9-006097DF5BD4}\\InProcServer32", NULL, RRF_RT_ANY, NULL, dll, &size);
    size = sizeof model;
    RegGetValueW(HKEY_CLASSES_ROOT, L"CLSID\\{F8383852-FCD3-11D1-A6B9-006097DF5BD4}\\InProcServer32", L"ThreadingModel", RRF_RT_ANY, NULL, model, &size);
    printf("round3 server=%ls model=%ls\n", wcsrchr(dll, L'\\') ? wcsrchr(dll, L'\\') + 1 : dll, model);
    IProgressDialog *p = make();
    if (!p) return;
    p->SetTitle(mine[0]);
    for (int i = 1; i <= 3; i++) p->SetLine(i, mine[i], FALSE, NULL);
    p->StartProgressDialog(NULL, NULL, PROGDLG_NORMAL, NULL);
    HWND w = window_of(p, "started"), bar = NULL;
    pump(1600);
    EnumChildWindows(w, find_bar, (LPARAM)&bar);
    static const DWORD waits[] = { 1000, 50, 100, 150, 180, 190, 210, 220, 250, 300 };
    for (DWORD ms : waits) {
        Sleep(1000);
        p->SetProgress(1, 4);
        Sleep(ms);
        HRESULT h = p->SetProgress(3, 4);
        Sleep(500);
        printf("round3 SetProgress %lu ms after another=%08lx, half a second later bar=%ld\n", ms, h, (long)SendMessageW(bar, PBM_GETPOS, 0, 0));
    }
    SetWindowPos(w, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOSIZE);
    rows(w, "shown");
    SendMessageW(w, WM_COMMAND, IDCANCEL, 0);
    Sleep(500);
    printf("round3 cancelled=%d text=%s\n", p->HasUserCancelled(), text_of(w));
    rows(w, "cancelled");
    p->StopProgressDialog();
    p->Release();
}

static void round2() {
    timeline("owner still", owner, PROGDLG_NORMAL, false);
    timeline("owner pumping", owner, PROGDLG_NORMAL, true);
    timeline("modal pumping", owner, PROGDLG_MODAL, true);
    timeline("noowner still", NULL, PROGDLG_NORMAL, false);
    left_pumping(owner);
    left_pumping(NULL);
    inked("none", 0, PROGDLG_NORMAL);
    inked("1", 2, PROGDLG_NORMAL);
    inked("2", 4, PROGDLG_NORMAL);
    inked("3", 8, PROGDLG_NORMAL);
    inked("123", 14, PROGDLG_NORMAL);
    inked("123 autotime", 14, PROGDLG_AUTOTIME);
    inked("123 nocancel", 14, PROGDLG_NOCANCEL);
}

int main() {
    setvbuf(stdout, NULL, _IONBF, 0);
    me = GetCurrentThreadId();
    WNDCLASSW c = {};
    c.lpfnWndProc = proc;
    c.hInstance = GetModuleHandleW(NULL);
    c.lpszClassName = L"probe owner";
    RegisterClassW(&c);
    owner = CreateWindowW(L"probe owner", L"probe owner", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 80, 500, 400, NULL, NULL, c.hInstance, NULL);
    CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
    object();
    states();
    flags("normal", PROGDLG_NORMAL, owner);
    flags("noowner", PROGDLG_NORMAL, NULL);
    flags("modal", PROGDLG_MODAL, owner);
    flags("modalnoowner", PROGDLG_MODAL, NULL);
    flags("autotime", PROGDLG_AUTOTIME, owner);
    flags("notime", PROGDLG_NOTIME, owner);
    flags("nominimize", PROGDLG_NOMINIMIZE, owner);
    flags("nobar", PROGDLG_NOPROGRESSBAR, owner);
    flags("marquee", PROGDLG_MARQUEEPROGRESS, owner);
    flags("nocancel", PROGDLG_NOCANCEL, owner);
    cancel("command", WM_COMMAND, IDCANCEL, PROGDLG_NORMAL);
    cancel("close", WM_CLOSE, 0, PROGDLG_NORMAL);
    cancel("syscommand", WM_SYSCOMMAND, SC_CLOSE, PROGDLG_NORMAL);
    cancel("nocancel", WM_CLOSE, 0, PROGDLG_NOCANCEL);
    button();
    left_open();
    compact();
    round2();
    round3();
    printf("done\n");
    return 0;
}
