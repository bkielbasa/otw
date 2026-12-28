/* Where a program's first file dialog comes up, by what its owner is
 * (#2464): the item dialog (IFileOpenDialog), GetOpenFileNameW with an
 * Explorer-style hook and with an old-style one, for owners that are a
 * top-level window, a child (with and without a size), hidden, minimised,
 * maximised, partly off the screen, a pop-up, another thread's, another
 * process's (and that one's child), no window any more; and what the second
 * dialog does when the first was moved.
 *
 *   fdplace2464.exe DIALOG OWNER   DIALOG: item hook old
 *                                  OWNER: a kind of the table below
 *   fdplace2464.exe DIALOG again-other | again-child
 *   fdplace2464.exe host KIND      (started by the probe itself: the
 *                                  other process with the owner)
 *
 * The place a dialog leaves belongs to the program's file name, so the
 * workflow runs each from a copy of the program with a name of its own.
 * Every dialog is closed by the probe's second thread. Only numbers and
 * the probe's own words are printed.
 *
 * cl /nologo /W3 /MT fdplace2464.c user32.lib gdi32.lib ole32.lib uuid.lib
 *    comdlg32.lib shell32.lib
 */
#define COBJMACROS
#define UNICODE
#define _UNICODE
#include <windows.h>
#include <commdlg.h>
#include <shobjidl.h>
#include <stdio.h>
#include <string.h>

static HANDLE g_done;
static DWORD g_main_thread;
static int g_move;      /* the watcher moves the dialog before closing it */
static HWND g_reported; /* the dialog a hook told of at WM_INITDIALOG */

static void place_line(const char *what, HWND h)
{
    RECT r = {0};
    POINT c = {0, 0};
    GetWindowRect(h, &r);
    ClientToScreen(h, &c);
    printf("  %s: window %ld,%ld %ldx%ld client at %ld,%ld visible=%d\n", what, r.left, r.top, r.right - r.left, r.bottom - r.top, c.x, c.y,
           IsWindowVisible(h));
}

static BOOL CALLBACK find_cb(HWND h, LPARAM lp)
{
    wchar_t cls[64] = L"";
    GetClassNameW(h, cls, 64);
    if (IsWindowVisible(h) && !lstrcmpW(cls, L"#32770")) {
        *(HWND *)lp = h;
        return FALSE;
    }
    return TRUE;
}

static DWORD WINAPI watcher(void *param)
{
    HWND h = NULL;
    int i;
    (void)param;
    for (i = 0; i < 160 && !h; i++) {
        if (WaitForSingleObject(g_done, 50) == WAIT_OBJECT_0)
            return 0;
        EnumThreadWindows(g_main_thread, find_cb, (LPARAM)&h);
    }
    if (!h && g_reported) {
        h = g_reported;
        printf("  never visible\n");
    }
    if (!h) {
        printf("  no dialog after 8 s: ending\n");
        ExitProcess(4);
    }
    Sleep(900);
    place_line("shown", h);
    if (g_move) {
        SetWindowPos(h, NULL, 10, 10, 700, 500, SWP_NOZORDER | SWP_NOACTIVATE);
        Sleep(300);
        place_line("moved", h);
    }
    PostMessageW(h, WM_CLOSE, 0, 0);
    if (WaitForSingleObject(g_done, 3000) != WAIT_OBJECT_0) {
        PostMessageW(h, WM_COMMAND, IDCANCEL, 0);
        if (WaitForSingleObject(g_done, 3000) != WAIT_OBJECT_0) {
            printf("  still up: ending\n");
            ExitProcess(5);
        }
    }
    return 0;
}

static UINT_PTR CALLBACK explorer_hook(HWND h, UINT message, WPARAM wp, LPARAM lp)
{
    (void)wp, (void)lp;
    if (message == WM_INITDIALOG) {
        g_reported = GetParent(h);
        place_line("at WM_INITDIALOG", g_reported);
    }
    if (message == WM_NOTIFY && ((NMHDR *)lp)->code == CDN_INITDONE)
        place_line("at CDN_INITDONE", GetParent(h));
    return 0;
}

static UINT_PTR CALLBACK old_hook(HWND h, UINT message, WPARAM wp, LPARAM lp)
{
    (void)wp, (void)lp;
    if (message == WM_INITDIALOG) {
        g_reported = h;
        place_line("at WM_INITDIALOG", h);
    }
    return 0;
}

static void pump(void)
{
    MSG msg;
    while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE))
        DispatchMessageW(&msg);
}

static void show(const wchar_t *dialog, HWND owner)
{
    HANDLE thread;
    g_reported = NULL;
    ResetEvent(g_done);
    thread = CreateThread(NULL, 0, watcher, NULL, 0, NULL);
    if (!lstrcmpW(dialog, L"item")) {
        IFileDialog *fd = NULL;
        HRESULT hr = CoCreateInstance(&CLSID_FileOpenDialog, NULL, CLSCTX_INPROC_SERVER, &IID_IFileDialog, (void **)&fd);
        if (SUCCEEDED(hr)) {
            hr = IFileDialog_Show(fd, owner);
            IFileDialog_Release(fd);
        }
        printf("  answer %08lx\n", (unsigned long)hr);
    } else {
        OPENFILENAMEW ofn;
        wchar_t file[MAX_PATH] = L"";
        BOOL chosen, old = !lstrcmpW(dialog, L"old");
        memset(&ofn, 0, sizeof ofn);
        ofn.lStructSize = sizeof ofn;
        ofn.hwndOwner = owner;
        ofn.lpstrFilter = L"All files (*.*)\0*.*\0";
        ofn.lpstrFile = file;
        ofn.nMaxFile = MAX_PATH;
        ofn.Flags = OFN_ENABLEHOOK | OFN_HIDEREADONLY | (old ? 0 : OFN_EXPLORER | OFN_ENABLESIZING);
        ofn.lpfnHook = old ? old_hook : explorer_hook;
        chosen = GetOpenFileNameW(&ofn);
        printf("  answer %d, CommDlgExtendedError %lx\n", chosen, CommDlgExtendedError());
    }
    SetEvent(g_done);
    WaitForSingleObject(thread, INFINITE);
    CloseHandle(thread);
    pump();
}

/* ── owners ─────────────────────────────────────────────────────────────── */

static HWND make_top(const wchar_t *title, DWORD style, int x, int y, int w, int h, HWND parent)
{
    HWND made = CreateWindowExW(0, L"Owner2464", title, style, x, y, w, h, parent, NULL, GetModuleHandleW(NULL), NULL);
    pump();
    return made;
}

/* The owner of a kind in this process, and the top-level window it is in. */
static HWND make_owner(const wchar_t *kind, HWND *top)
{
    const DWORD frame = WS_OVERLAPPEDWINDOW | WS_VISIBLE;
    const wchar_t *title = L"owner2464";
    HWND h;
    *top = NULL;
    if (!lstrcmpW(kind, L"child") || !lstrcmpW(kind, L"child0") || !lstrcmpW(kind, L"childhidden")) {
        int none = !lstrcmpW(kind, L"child0");
        *top = make_top(title, frame, 120, 70, 500, 400, NULL);
        /* (child0: hidden, no size, at the corner, as a program makes a
         * window only to be an owner.) */
        if (none)
            return make_top(L"", WS_CHILD, 0, 0, 0, 0, *top);
        return make_top(L"", WS_CHILD | (kind[5] ? 0 : WS_VISIBLE), 50, 60, 200, 100, *top);
    }
    if (!lstrcmpW(kind, L"hidden"))
        h = make_top(title, WS_OVERLAPPEDWINDOW, 120, 70, 500, 400, NULL);
    else if (!lstrcmpW(kind, L"offleft"))
        h = make_top(title, frame, -200, -60, 500, 400, NULL);
    else if (!lstrcmpW(kind, L"offright"))
        h = make_top(title, frame, GetSystemMetrics(SM_CXSCREEN) - 100, GetSystemMetrics(SM_CYSCREEN) - 100, 500, 400, NULL);
    else if (!lstrcmpW(kind, L"popup"))
        h = make_top(title, WS_POPUP | WS_VISIBLE, 120, 70, 500, 400, NULL);
    else if (!lstrcmpW(kind, L"message"))
        h = make_top(title, 0, 120, 70, 500, 400, HWND_MESSAGE);
    else if (!lstrcmpW(kind, L"owned")) {
        HWND below = make_top(title, frame, 20, 10, 500, 400, NULL);
        h = make_top(title, WS_POPUP | WS_CAPTION | WS_VISIBLE, 200, 130, 300, 200, below);
    } else
        h = make_top(title, frame, 120, 70, 500, 400, NULL);
    if (!lstrcmpW(kind, L"minimised"))
        ShowWindow(h, SW_MINIMIZE);
    if (!lstrcmpW(kind, L"maximised"))
        ShowWindow(h, SW_MAXIMIZE);
    pump();
    *top = h;
    return h;
}

static HWND volatile g_threads;
static DWORD WINAPI owner_thread(void *param)
{
    MSG msg;
    HWND top;
    (void)param;
    g_threads = make_owner(L"top", &top);
    while (GetMessageW(&msg, NULL, 0, 0) > 0)
        DispatchMessageW(&msg);
    return 0;
}

/* The other process: its window, the owner's handle in a named mapping. */
static int host(const wchar_t *kind)
{
    MSG msg;
    HWND top, owner = make_owner(kind, &top);
    HANDLE map = OpenFileMappingW(FILE_MAP_ALL_ACCESS, FALSE, L"Local\\fdplace2464");
    LONG *view = map ? MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, 8) : NULL;
    if (!view)
        return 3;
    view[1] = (LONG)(LONG_PTR)top;
    InterlockedExchange(&view[0], (LONG)(LONG_PTR)owner);
    while (GetMessageW(&msg, NULL, 0, 0) > 0)
        DispatchMessageW(&msg);
    return 0;
}

static PROCESS_INFORMATION g_host;
static HWND start_host(const wchar_t *kind, HWND *top)
{
    static LONG *view;
    wchar_t self[MAX_PATH], line[MAX_PATH + 64];
    STARTUPINFOW si;
    int i;
    if (!view) {
        HANDLE map = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 8, L"Local\\fdplace2464");
        view = MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, 8);
    }
    view[0] = view[1] = 0;
    GetModuleFileNameW(NULL, self, MAX_PATH);
    wsprintfW(line, L"\"%s\" host %s", self, kind);
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    if (!CreateProcessW(NULL, line, NULL, NULL, FALSE, 0, NULL, NULL, &si, &g_host))
        return NULL;
    for (i = 0; i < 100 && !view[0]; i++)
        Sleep(50);
    Sleep(500);
    *top = (HWND)(LONG_PTR)view[1];
    return (HWND)(LONG_PTR)view[0];
}

static void owner_lines(HWND owner, HWND top)
{
    if (!owner) {
        printf("  owner: none\n");
        return;
    }
    if (!IsWindow(owner)) {
        printf("  owner: no window\n");
        return;
    }
    place_line("owner", owner);
    if (top && top != owner)
        place_line("its top-level window", top);
}

static void one(const wchar_t *dialog, const wchar_t *kind)
{
    HWND top = NULL, owner = NULL;
    if (!lstrcmpW(kind, L"none")) {
        /* No owner. */
    } else if (!lstrcmpW(kind, L"active")) {
        /* No owner named, the program with an active window. */
        HWND mine = make_owner(L"top", &top);
        SetForegroundWindow(mine);
        SetActiveWindow(mine);
        place_line("the active window", GetActiveWindow());
        top = NULL;
    } else if (!lstrcmpW(kind, L"gone")) {
        owner = make_owner(L"top", &top);
        DestroyWindow(owner);
        pump();
    } else if (!lstrcmpW(kind, L"desktop")) {
        top = owner = GetDesktopWindow();
    } else if (!lstrcmpW(kind, L"thread")) {
        CloseHandle(CreateThread(NULL, 0, owner_thread, NULL, 0, NULL));
        while (!g_threads)
            Sleep(20);
        Sleep(300);
        top = owner = g_threads;
    } else if (!wcsncmp(kind, L"other-", 6)) {
        owner = start_host(kind + 6, &top);
    } else {
        owner = make_owner(kind, &top);
    }
    owner_lines(owner, top);
    show(dialog, owner);
}

static void again(const wchar_t *dialog, int other)
{
    HWND top = NULL, owner = other ? start_host(L"top", &top) : make_owner(L"child", &top);
    printf(" first, then moved\n");
    owner_lines(owner, top);
    g_move = 1;
    show(dialog, owner);
    g_move = 0;
    printf(" second, the same owner\n");
    show(dialog, owner);
    if (!other) {
        g_move = 1;
        printf(" third, the child's top-level window, then moved\n");
        show(dialog, top);
        g_move = 0;
        printf(" fourth, the child again\n");
        show(dialog, owner);
        g_move = 1;
        printf(" fifth, the child, then moved\n");
        show(dialog, owner);
        g_move = 0;
        printf(" sixth, the child elsewhere in its window\n");
        SetWindowPos(owner, NULL, 90, 80, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        owner_lines(owner, top);
        show(dialog, owner);
        return;
    }
    printf(" third, the owner elsewhere\n");
    SetWindowPos(owner, NULL, 160, 110, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    Sleep(300);
    owner_lines(owner, top);
    show(dialog, owner);
}

static DWORD WINAPI give_up(void *param)
{
    (void)param;
    Sleep(90000);
    printf("  out of time: ending\n");
    if (g_host.hProcess)
        TerminateProcess(g_host.hProcess, 0);
    ExitProcess(9);
}

int wmain(int argc, wchar_t **argv)
{
    WNDCLASSW wc = {0};
    RECT work = {0};
    setvbuf(stdout, NULL, _IONBF, 0);
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"Owner2464";
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    RegisterClassW(&wc);
    if (argc != 3)
        return 2;
    if (!lstrcmpW(argv[1], L"host"))
        return host(argv[2]);
    g_main_thread = GetCurrentThreadId();
    g_done = CreateEventW(NULL, TRUE, FALSE, NULL);
    CloseHandle(CreateThread(NULL, 0, give_up, NULL, 0, NULL));
    CoInitializeEx(NULL, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &work, 0);
    printf("round %ls %ls: screen %dx%d work %ld,%ld %ldx%ld\n", argv[1], argv[2], GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN), work.left,
           work.top, work.right - work.left, work.bottom - work.top);
    if (!lstrcmpW(argv[2], L"again-other"))
        again(argv[1], 1);
    else if (!lstrcmpW(argv[2], L"again-child"))
        again(argv[1], 0);
    else
        one(argv[1], argv[2]);
    if (g_host.hProcess)
        TerminateProcess(g_host.hProcess, 0);
    return 0;
}
