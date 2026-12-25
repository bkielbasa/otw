/* Where and how big the common item dialog (IFileSaveDialog, IFileOpenDialog)
 * and the Explorer-style GetSaveFileNameW dialog come up (#2253): with no
 * owner, with owners of several sizes and places, with and without a saved
 * placement (same program again, IFileDialog::SetClientGuid), the smallest
 * size they can be given, and their controls' places.
 *
 * Each dialog is closed by the probe itself: a second thread reads the
 * window once it is shown, then posts WM_CLOSE (IDCANCEL if that does not
 * close it), and ends the process if the dialog is still up after that.
 *
 *   filedlg2253.exe ROUND...      ROUND: save-none save-small save-mid
 *                                 save-big save-corner open-none open-big
 *                                 seq classic
 *   filedlg2253.exe setmode W H   change the display mode (stays for the
 *                                 session)
 *
 * A saved placement belongs to the program's file name, so the workflow
 * runs each first-time round from a copy of the program with its own name.
 *
 * cl /nologo /W3 /MT filedlg2253.c user32.lib gdi32.lib ole32.lib uuid.lib
 *    comdlg32.lib shell32.lib advapi32.lib
 */
#define COBJMACROS
#define UNICODE
#define _UNICODE
#include <windows.h>
#include <commdlg.h>
#include <oleidl.h>
#include <shobjidl.h>
#include <stdio.h>
#include <string.h>

static HWND volatile g_dlg;
static HANDLE g_done;
static DWORD g_main_thread;
static int g_events;

static void rect_line(const char *what, HWND h)
{
    RECT w = {0}, c = {0};
    GetWindowRect(h, &w);
    GetClientRect(h, &c);
    printf("  %s: window %ld,%ld %ldx%ld client %ldx%ld visible=%d\n", what, w.left, w.top, w.right - w.left, w.bottom - w.top, c.right, c.bottom,
           IsWindowVisible(h));
}

static BOOL CALLBACK child_line(HWND h, LPARAM lp)
{
    HWND dlg = (HWND)lp, p;
    wchar_t cls[64] = L"", text[48] = L"";
    RECT r = {0};
    int depth = 0, i;
    for (p = GetParent(h); p && p != dlg; p = GetParent(p))
        depth++;
    GetClassNameW(h, cls, 64);
    SendMessageTimeoutW(h, WM_GETTEXT, 47, (LPARAM)text, SMTO_ABORTIFHUNG, 500, NULL);
    for (i = 0; text[i]; i++)
        if (text[i] < 32 || text[i] > 126)
            text[i] = L'?';
    GetWindowRect(h, &r);
    MapWindowPoints(NULL, dlg, (POINT *)&r, 2);
    printf("    child depth=%d class=%ls id=%d visible=%d at %ld,%ld %ldx%ld style=%08lx text=\"%ls\"\n", depth, cls, GetDlgCtrlID(h), IsWindowVisible(h),
           r.left, r.top, r.right - r.left, r.bottom - r.top, (unsigned long)GetWindowLongW(h, GWL_STYLE), text);
    return TRUE;
}

static void dump(const char *what, HWND h, int children)
{
    wchar_t cls[64] = L"";
    HWND owner = GetWindow(h, GW_OWNER);
    MONITORINFO mi = {sizeof mi};
    MINMAXINFO mm;
    RECT o = {0};
    GetClassNameW(h, cls, 64);
    rect_line(what, h);
    printf("  class=%ls style=%08lx exstyle=%08lx owner=%s\n", cls, (unsigned long)GetWindowLongW(h, GWL_STYLE), (unsigned long)GetWindowLongW(h, GWL_EXSTYLE),
           owner ? "yes" : "none");
    if (owner) {
        GetWindowRect(owner, &o);
        printf("  owner window %ld,%ld %ldx%ld enabled=%d\n", o.left, o.top, o.right - o.left, o.bottom - o.top, IsWindowEnabled(owner));
    }
    GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mi);
    printf("  monitor %ld,%ld %ldx%ld work %ld,%ld %ldx%ld\n", mi.rcMonitor.left, mi.rcMonitor.top, mi.rcMonitor.right - mi.rcMonitor.left,
           mi.rcMonitor.bottom - mi.rcMonitor.top, mi.rcWork.left, mi.rcWork.top, mi.rcWork.right - mi.rcWork.left, mi.rcWork.bottom - mi.rcWork.top);
    memset(&mm, 0, sizeof mm);
    SendMessageTimeoutW(h, WM_GETMINMAXINFO, 0, (LPARAM)&mm, SMTO_ABORTIFHUNG, 1000, NULL);
    printf("  WM_GETMINMAXINFO (from zeroes): min track %ldx%ld max track %ldx%ld max size %ldx%ld\n", mm.ptMinTrackSize.x, mm.ptMinTrackSize.y,
           mm.ptMaxTrackSize.x, mm.ptMaxTrackSize.y, mm.ptMaxSize.x, mm.ptMaxSize.y);
    if (children)
        EnumChildWindows(h, child_line, (LPARAM)h);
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

/* The saved placements of the item dialogs: only whether there are any. */
static void saved_state(const char *when)
{
    HKEY key;
    DWORD values = 0;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, L"Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\ComDlg32\\CIDSizeMRU", 0, KEY_READ, &key)) {
        printf("  saved placements %s: no key\n", when);
        return;
    }
    RegQueryInfoKeyW(key, NULL, NULL, NULL, NULL, NULL, NULL, &values, NULL, NULL, NULL, NULL);
    RegCloseKey(key);
    printf("  saved placements %s: %lu values\n", when, values);
}

/* What the second thread does with the dialog before closing it. */
enum { JUST_CLOSE, RESIZE_AND_SHRINK, MOVE_640, WIDEN_AND_DUMP };

static DWORD WINAPI watcher(void *param)
{
    int action = (int)(INT_PTR)param;
    DWORD start = GetTickCount();
    HWND h, found = NULL;
    int told = 1;
    while (!g_dlg && GetTickCount() - start < 10000) {
        Sleep(50);
        if (GetTickCount() - start > 3000) {
            EnumThreadWindows(g_main_thread, find_cb, (LPARAM)&found);
            if (found) {
                told = 0;
                g_dlg = found;
            }
        }
    }
    h = g_dlg;
    if (!h) {
        printf("  no dialog window after 10 s: ending\n");
        fflush(stdout);
        ExitProcess(4);
    }
    printf("  window %s\n", told ? "told by the dialog" : "found among the thread's windows");
    start = GetTickCount();
    while (!IsWindowVisible(h) && GetTickCount() - start < 5000)
        Sleep(50);
    Sleep(1500);
    dump("shown", h, 1);
    if (action == RESIZE_AND_SHRINK) {
        SetWindowPos(h, NULL, 10, 10, 700, 500, SWP_NOZORDER | SWP_NOACTIVATE);
        Sleep(500);
        rect_line("after SetWindowPos 10,10 700x500", h);
        SetWindowPos(h, NULL, 0, 0, 100, 100, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        Sleep(500);
        rect_line("after SetWindowPos 100x100", h);
        SetWindowPos(h, NULL, 10, 10, 700, 500, SWP_NOZORDER | SWP_NOACTIVATE);
        Sleep(500);
        rect_line("after SetWindowPos 10,10 700x500 again", h);
    } else if (action == WIDEN_AND_DUMP) {
        RECT r = {0};
        GetWindowRect(h, &r);
        SetWindowPos(h, NULL, 0, 0, r.right - r.left + 100, r.bottom - r.top + 50, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        Sleep(500);
        dump("after 100 wider and 50 taller", h, 1);
    } else if (action == MOVE_640) {
        SetWindowPos(h, NULL, 200, 150, 640, 480, SWP_NOZORDER | SWP_NOACTIVATE);
        Sleep(500);
        rect_line("after SetWindowPos 200,150 640x480", h);
    }
    PostMessageW(h, WM_CLOSE, 0, 0);
    if (WaitForSingleObject(g_done, 4000) != WAIT_OBJECT_0) {
        printf("  WM_CLOSE did not close it: WM_COMMAND IDCANCEL\n");
        PostMessageW(h, WM_COMMAND, IDCANCEL, 0);
        if (WaitForSingleObject(g_done, 4000) != WAIT_OBJECT_0) {
            printf("  still up: ending\n");
            fflush(stdout);
            ExitProcess(5);
        }
    } else {
        printf("  closed by WM_CLOSE\n");
    }
    return 0;
}

static DWORD WINAPI give_up(void *param)
{
    (void)param;
    Sleep(150000);
    printf("out of time: ending\n");
    fflush(stdout);
    ExitProcess(9);
}

/* ── the dialog's events: only to learn its window as GTK does ─────────── */

static HRESULT STDMETHODCALLTYPE ev_qi(IFileDialogEvents *self, REFIID iid, void **out)
{
    if (IsEqualIID(iid, &IID_IUnknown) || IsEqualIID(iid, &IID_IFileDialogEvents)) {
        *out = self;
        return S_OK;
    }
    *out = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE ev_ref(IFileDialogEvents *self)
{
    (void)self;
    return 1;
}
static HRESULT STDMETHODCALLTYPE ev_ok(IFileDialogEvents *self, IFileDialog *fd)
{
    (void)self, (void)fd;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE ev_changing(IFileDialogEvents *self, IFileDialog *fd, IShellItem *item)
{
    (void)self, (void)fd, (void)item;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE ev_folder(IFileDialogEvents *self, IFileDialog *fd)
{
    IOleWindow *window;
    IShellItem *folder;
    (void)self;
    if (g_events++)
        return S_OK;
    if (SUCCEEDED(IFileDialog_GetFolder(fd, &folder))) {
        wchar_t *path = NULL;
        if (SUCCEEDED(IShellItem_GetDisplayName(folder, SIGDN_FILESYSPATH, &path)) && path) {
            printf("  first folder: %ls\n", path);
            CoTaskMemFree(path);
        }
        IShellItem_Release(folder);
    }
    if (SUCCEEDED(IFileDialog_QueryInterface(fd, &IID_IOleWindow, (void **)&window))) {
        HWND h = NULL;
        IOleWindow_GetWindow(window, &h);
        IOleWindow_Release(window);
        if (h) {
            rect_line("at the first OnFolderChange", h);
            g_dlg = h;
        }
    }
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE ev_selection(IFileDialogEvents *self, IFileDialog *fd)
{
    (void)self, (void)fd;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE ev_share(IFileDialogEvents *self, IFileDialog *fd, IShellItem *item, FDE_SHAREVIOLATION_RESPONSE *answer)
{
    (void)self, (void)fd, (void)item, (void)answer;
    return E_NOTIMPL;
}
static HRESULT STDMETHODCALLTYPE ev_type(IFileDialogEvents *self, IFileDialog *fd)
{
    (void)self, (void)fd;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE ev_overwrite(IFileDialogEvents *self, IFileDialog *fd, IShellItem *item, FDE_OVERWRITE_RESPONSE *answer)
{
    (void)self, (void)fd, (void)item, (void)answer;
    return E_NOTIMPL;
}
static IFileDialogEventsVtbl g_events_vtbl = {ev_qi, ev_ref, ev_ref, ev_ok, ev_changing, ev_folder, ev_selection, ev_share, ev_type, ev_overwrite};
static IFileDialogEvents g_sink = {&g_events_vtbl};

/* ── owners ─────────────────────────────────────────────────────────────── */

static void pump(void)
{
    MSG msg;
    while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE)) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

static HWND make_owner(int x, int y, int w, int h)
{
    static int registered;
    HWND owner;
    if (!registered) {
        WNDCLASSW wc = {0};
        wc.lpfnWndProc = DefWindowProcW;
        wc.hInstance = GetModuleHandleW(NULL);
        wc.lpszClassName = L"Owner2253";
        wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
        RegisterClassW(&wc);
        registered = 1;
    }
    owner = CreateWindowExW(0, L"Owner2253", L"owner", WS_OVERLAPPEDWINDOW | WS_VISIBLE, x, y, w, h, NULL, NULL, GetModuleHandleW(NULL), NULL);
    pump();
    rect_line("owner made", owner);
    return owner;
}

/* ── rounds ─────────────────────────────────────────────────────────────── */

static void item_round(const char *name, int save, HWND owner, const GUID *guid, int action)
{
    IFileDialog *fd = NULL;
    DWORD cookie = 0;
    HANDLE thread;
    HRESULT hr;
    printf("round %s: %s, %s\n", name, save ? "IFileSaveDialog" : "IFileOpenDialog", owner ? "owner" : "no owner");
    saved_state("before");
    hr = CoCreateInstance(save ? &CLSID_FileSaveDialog : &CLSID_FileOpenDialog, NULL, CLSCTX_INPROC_SERVER, &IID_IFileDialog, (void **)&fd);
    if (FAILED(hr)) {
        printf("  CoCreateInstance=%08lx\n", (unsigned long)hr);
        return;
    }
    if (guid)
        printf("  SetClientGuid=%08lx\n", (unsigned long)IFileDialog_SetClientGuid(fd, guid));
    IFileDialog_Advise(fd, &g_sink, &cookie);
    g_dlg = NULL;
    g_events = 0;
    ResetEvent(g_done);
    thread = CreateThread(NULL, 0, watcher, (void *)(INT_PTR)action, 0, NULL);
    hr = IFileDialog_Show(fd, owner);
    SetEvent(g_done);
    WaitForSingleObject(thread, INFINITE);
    CloseHandle(thread);
    printf("  Show=%08lx\n", (unsigned long)hr);
    IFileDialog_Unadvise(fd, cookie);
    IFileDialog_Release(fd);
    pump();
    saved_state("after");
    fflush(stdout);
}

/* Set for the round whose hook grows the dialog as it starts. */
static int g_grow;

static void screen_rect(const char *what, HWND h)
{
    RECT r = {-1, -1, -1, -1};
    BOOL ok = h ? GetWindowRect(h, &r) : FALSE;
    printf("  WM_INITDIALOG: %s %s screen %ld,%ld %ldx%ld visible=%d\n", what, h ? (ok ? "there" : "no rect") : "absent", r.left, r.top, r.right - r.left,
           r.bottom - r.top, h ? IsWindowVisible(h) : 0);
}

static UINT_PTR CALLBACK hook(HWND h, UINT message, WPARAM wp, LPARAM lp)
{
    (void)wp;
    if (message == WM_INITDIALOG) {
        /* The file dialog's controls as the hook's dialog starts: the
         * types (cmb1), File name's combo box (cmb13) and edit (edt1),
         * their labels (stc2, stc3). */
        HWND parent = GetParent(h);
        screen_rect("the file dialog", parent);
        screen_rect("the hook's dialog", h);
        screen_rect("cmb1", GetDlgItem(parent, 0x470));
        screen_rect("cmb13", GetDlgItem(parent, 0x47C));
        screen_rect("edt1", GetDlgItem(parent, 0x480));
        screen_rect("stc2", GetDlgItem(parent, 0x441));
        screen_rect("stc3", GetDlgItem(parent, 0x442));
        screen_rect("lst1", GetDlgItem(parent, 0x460));
        screen_rect("IDOK", GetDlgItem(parent, IDOK));
        if (g_grow) {
            /* A program that adds a row of its own below the types: the
             * dialog made taller by a row (and a pixel wider), a label
             * and an edit made in the file dialog, a row below the
             * types' label and box. */
            RECT types = {0}, name = {0}, label = {0}, root = {0}, whole = {0};
            HWND made;
            int row;
            GetWindowRect(GetDlgItem(parent, 0x470), &types);
            GetWindowRect(GetDlgItem(parent, 0x47C), &name);
            GetWindowRect(GetDlgItem(parent, 0x441), &label);
            GetWindowRect(h, &root);
            GetWindowRect(parent, &whole);
            row = types.top - name.top;
            printf("  WM_INITDIALOG: the row is %d; MoveWindow to %ldx%ld\n", row, whole.right - whole.left + 1, whole.bottom - whole.top + row);
            MoveWindow(parent, whole.left, whole.top, whole.right - whole.left + 1, whole.bottom - whole.top + row, FALSE);
            screen_rect("the file dialog after MoveWindow", parent);
            screen_rect("cmb1 after MoveWindow", GetDlgItem(parent, 0x470));
            made = CreateWindowExW(0, L"STATIC", L"Added:", WS_VISIBLE | WS_CHILD, CW_USEDEFAULT, CW_USEDEFAULT, types.left - label.left, label.bottom - label.top,
                                   parent, NULL, GetModuleHandleW(NULL), NULL);
            SetWindowPos(made, NULL, label.left - root.left, label.top + row - root.top, types.left - label.left, label.bottom - label.top,
                         SWP_SHOWWINDOW | SWP_NOZORDER);
            made = CreateWindowExW(WS_EX_CLIENTEDGE, L"EDIT", L"added", WS_VISIBLE | WS_CHILD | WS_TABSTOP | ES_AUTOHSCROLL, CW_USEDEFAULT, CW_USEDEFAULT,
                                   types.right - types.left, types.bottom - types.top, parent, NULL, GetModuleHandleW(NULL), NULL);
            SetWindowPos(made, NULL, types.left - root.left, types.top + row - root.top, types.right - types.left, types.bottom - types.top,
                         SWP_SHOWWINDOW | SWP_NOZORDER);
        }
    }
    if (message == WM_NOTIFY && ((NMHDR *)lp)->code == CDN_INITDONE) {
        rect_line("at CDN_INITDONE", GetParent(h));
        g_dlg = GetParent(h);
    }
    return 0;
}

static void classic_round(const char *name, int save, HWND owner, DWORD flags, int action)
{
    OPENFILENAMEW ofn;
    wchar_t file[MAX_PATH] = L"";
    HANDLE thread;
    BOOL chosen;
    printf("round %s: %s, %s, flags %08lx\n", name, save ? "GetSaveFileNameW" : "GetOpenFileNameW", owner ? "owner" : "no owner", (unsigned long)flags);
    memset(&ofn, 0, sizeof ofn);
    ofn.lStructSize = sizeof ofn;
    ofn.hwndOwner = owner;
    ofn.lpstrFilter = L"Text (*.txt)\0*.txt\0All files (*.*)\0*.*\0";
    ofn.lpstrFile = file;
    ofn.nMaxFile = MAX_PATH;
    ofn.Flags = flags;
    ofn.lpfnHook = flags & OFN_ENABLEHOOK ? hook : NULL;
    g_dlg = NULL;
    ResetEvent(g_done);
    thread = CreateThread(NULL, 0, watcher, (void *)(INT_PTR)action, 0, NULL);
    chosen = save ? GetSaveFileNameW(&ofn) : GetOpenFileNameW(&ofn);
    SetEvent(g_done);
    WaitForSingleObject(thread, INFINITE);
    CloseHandle(thread);
    printf("  answer=%d CommDlgExtendedError=%lx\n", chosen, CommDlgExtendedError());
    pump();
    fflush(stdout);
}

static const GUID GUID_ONE = {0x6c1f2253, 0x0001, 0x4e5a, {0x91, 0x10, 0x22, 0x53, 0x00, 0x00, 0x00, 0x01}};
static const GUID GUID_TWO = {0x6c1f2253, 0x0002, 0x4e5a, {0x91, 0x10, 0x22, 0x53, 0x00, 0x00, 0x00, 0x02}};

int wmain(int argc, wchar_t **argv)
{
    int sw, sh, i;
    HWND owner;
    setvbuf(stdout, NULL, _IONBF, 0);
    if (argc == 4 && !lstrcmpW(argv[1], L"setmode")) {
        DEVMODEW dm;
        LONG answer;
        memset(&dm, 0, sizeof dm);
        dm.dmSize = sizeof dm;
        dm.dmPelsWidth = _wtoi(argv[2]);
        dm.dmPelsHeight = _wtoi(argv[3]);
        dm.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT;
        answer = ChangeDisplaySettingsW(&dm, 0);
        printf("ChangeDisplaySettings %lux%lu = %ld; screen now %dx%d\n", dm.dmPelsWidth, dm.dmPelsHeight, answer, GetSystemMetrics(SM_CXSCREEN),
               GetSystemMetrics(SM_CYSCREEN));
        return 0;
    }
    g_main_thread = GetCurrentThreadId();
    g_done = CreateEventW(NULL, TRUE, FALSE, NULL);
    CloseHandle(CreateThread(NULL, 0, give_up, NULL, 0, NULL));
    CoInitializeEx(NULL, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    sw = GetSystemMetrics(SM_CXSCREEN);
    sh = GetSystemMetrics(SM_CYSCREEN);
    {
        HDC dc = GetDC(NULL);
        NONCLIENTMETRICSW ncm;
        memset(&ncm, 0, sizeof ncm);
        ncm.cbSize = sizeof ncm;
        SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof ncm, &ncm, 0);
        printf("screen %dx%d dpi %d frame %d,%d sizeframe %d,%d padded %d caption %d message font %ls %ld\n", sw, sh, GetDeviceCaps(dc, LOGPIXELSX),
               GetSystemMetrics(SM_CXFIXEDFRAME), GetSystemMetrics(SM_CYFIXEDFRAME), GetSystemMetrics(SM_CXSIZEFRAME), GetSystemMetrics(SM_CYSIZEFRAME),
               GetSystemMetrics(SM_CXPADDEDBORDER), GetSystemMetrics(SM_CYCAPTION), ncm.lfMessageFont.lfFaceName, ncm.lfMessageFont.lfHeight);
        ReleaseDC(NULL, dc);
    }
    for (i = 1; i < argc; i++) {
        const wchar_t *round = argv[i];
        int mw = sw - 100 < 1200 ? sw - 100 : 1200, mh = sh - 100 < 700 ? sh - 100 : 700;
        if (!lstrcmpW(round, L"save-none")) {
            item_round("save-none", 1, NULL, NULL, JUST_CLOSE);
        } else if (!lstrcmpW(round, L"save-small")) {
            owner = make_owner(60, 80, 300, 200);
            item_round("save-small", 1, owner, NULL, JUST_CLOSE);
            DestroyWindow(owner);
        } else if (!lstrcmpW(round, L"save-mid")) {
            owner = make_owner(sw - mw - 20, sh - mh - 60, mw, mh);
            item_round("save-mid", 1, owner, NULL, JUST_CLOSE);
            DestroyWindow(owner);
        } else if (!lstrcmpW(round, L"save-big")) {
            owner = make_owner(20, 10, sw - 150, sh - 120);
            item_round("save-big", 1, owner, NULL, JUST_CLOSE);
            DestroyWindow(owner);
        } else if (!lstrcmpW(round, L"save-corner")) {
            owner = make_owner(sw - 420, sh - 360, 400, 300);
            item_round("save-corner", 1, owner, NULL, JUST_CLOSE);
            DestroyWindow(owner);
        } else if (!lstrcmpW(round, L"open-none")) {
            item_round("open-none", 0, NULL, NULL, JUST_CLOSE);
        } else if (!lstrcmpW(round, L"open-big")) {
            owner = make_owner(20, 10, sw - 150, sh - 120);
            item_round("open-big", 0, owner, NULL, JUST_CLOSE);
            DestroyWindow(owner);
        } else if (!lstrcmpW(round, L"seq")) {
            /* One program, one owner: what a placement left behind does. */
            owner = make_owner(20, 10, sw - 150, sh - 120);
            item_round("seq-1 first", 1, owner, NULL, RESIZE_AND_SHRINK);
            item_round("seq-2 again after 10,10 700x500", 1, owner, NULL, JUST_CLOSE);
            item_round("seq-3 open after the save dialog's", 0, owner, NULL, JUST_CLOSE);
            item_round("seq-4 client guid one, first", 1, owner, &GUID_ONE, MOVE_640);
            item_round("seq-5 client guid one again after 200,150 640x480", 1, owner, &GUID_ONE, JUST_CLOSE);
            item_round("seq-6 client guid two, first", 1, owner, &GUID_TWO, JUST_CLOSE);
            item_round("seq-7 no guid again", 1, owner, NULL, JUST_CLOSE);
            item_round("seq-8 no guid, no owner", 1, NULL, NULL, JUST_CLOSE);
            DestroyWindow(owner);
            owner = make_owner(sw - 420, sh - 360, 400, 300);
            item_round("seq-9 no guid, another owner", 1, owner, NULL, JUST_CLOSE);
            DestroyWindow(owner);
        } else if (!lstrcmpW(round, L"classic")) {
            DWORD hooked = OFN_EXPLORER | OFN_ENABLEHOOK;
            classic_round("classic-hook-none", 1, NULL, hooked | OFN_HIDEREADONLY, JUST_CLOSE);
            owner = make_owner(sw - mw - 20, sh - mh - 60, mw, mh);
            classic_round("classic-hook-mid", 1, owner, hooked | OFN_HIDEREADONLY, JUST_CLOSE);
            classic_round("classic-hook-sizing-mid", 1, owner, hooked | OFN_HIDEREADONLY | OFN_ENABLESIZING, WIDEN_AND_DUMP);
            classic_round("classic-hook-open-mid", 0, owner, hooked, JUST_CLOSE);
            classic_round("classic-hook-save-readonly-mid", 1, owner, hooked, JUST_CLOSE);
            classic_round("classic-nohook-mid", 1, owner, OFN_EXPLORER | OFN_HIDEREADONLY, JUST_CLOSE);
            /* The hook grows the dialog by a row and adds a label and
             * an edit there (the flags are a drawing program's). */
            g_grow = 1;
            classic_round("classic-grow-sizing-mid", 1, owner, hooked | OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST | OFN_ENABLESIZING, WIDEN_AND_DUMP);
            classic_round("classic-grow-fixed-mid", 1, owner, hooked | OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST, JUST_CLOSE);
            g_grow = 0;
            DestroyWindow(owner);
            owner = make_owner(60, 80, 300, 200);
            classic_round("classic-hook-small", 1, owner, hooked | OFN_HIDEREADONLY, JUST_CLOSE);
            DestroyWindow(owner);
            owner = make_owner(sw - 420, sh - 360, 400, 300);
            classic_round("classic-hook-corner", 1, owner, hooked | OFN_HIDEREADONLY, JUST_CLOSE);
            DestroyWindow(owner);
        } else {
            printf("unknown round %ls\n", round);
        }
    }
    printf("done\n");
    return 0;
}
