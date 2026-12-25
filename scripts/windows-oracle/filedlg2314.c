/* Which folder a file dialog opens in when the program names none, what a
 * placement left behind does with another owner, and what an Explorer-style
 * dialog's File name combo box holds (#2314, #2315, #2316).
 *
 * Each dialog is closed by the probe itself: a second thread reads the
 * window once it is shown, then closes it (WM_CLOSE), or accepts it
 * (WM_COMMAND IDOK from its default button; the name was put in File name
 * before it came up), and ends the process if the dialog stays up.
 *
 *   filedlg2314.exe GROUP...   GROUP: folder folder2 classic classic-empty
 *                              nohook place place-again initdir
 *                              initdir-again initdir2 kind kind-again
 *                              controls names names2 kind2 kind3
 *
 * What Windows keeps belongs to the program's file name, so the workflow
 * runs each group from a copy of the program with a name of its own
 * (folder2 and place-again: a second copy and the same copy again).
 * The folders are made by the probe: C:\fd2314\a, b, c (one.txt in each),
 * cwd-txt (x.txt in it) and cwd-empty.
 *
 * cl /nologo /W3 /MT filedlg2314.c user32.lib gdi32.lib ole32.lib uuid.lib
 *    comdlg32.lib shell32.lib advapi32.lib comctl32.lib
 */
#define COBJMACROS
#define UNICODE
#define _UNICODE
#include <windows.h>
#include <commctrl.h>
#include <commdlg.h>
#include <oleidl.h>
#include <shlobj.h>
#include <shobjidl.h>
#include <stdio.h>
#include <string.h>

static HWND volatile g_dlg;
static HANDLE g_done;
static DWORD g_main_thread;
static int g_events;
/* What the second thread prints of the dialog shown: its child windows;
 * File name's list, dropped. */
static int g_children, g_names;
/* The combo boxes' measures are printed once a process. */
static int g_measured;
/* nFilterIndex of the dialogs to come (0: the first type). */
static int g_filter_index;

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
    if (depth < 3 && lstrcmpW(cls, L"SysHeader32"))
        printf("    child depth=%d class=%ls id=%d visible=%d at %ld,%ld %ldx%ld style=%08lx exstyle=%08lx text=\"%ls\"\n", depth, cls, GetDlgCtrlID(h),
               IsWindowVisible(h), r.left, r.top, r.right - r.left, r.bottom - r.top, (unsigned long)GetWindowLongW(h, GWL_STYLE),
               (unsigned long)GetWindowLongW(h, GWL_EXSTYLE), text);
    return TRUE;
}

/* File name's list (cmb13), as it is and once it is dropped. */
static void names_lines(HWND dialog)
{
    HWND ex = GetDlgItem(dialog, 0x47C);
    long count, i, pass;
    if (!ex)
        return;
    for (pass = 0; pass < 2; pass++) {
        count = (long)SendMessageW(ex, CB_GETCOUNT, 0, 0);
        printf("  cmb13 %s: CB_GETCOUNT %ld\n", pass ? "dropped" : "shown", count);
        for (i = 0; i < count && i < 40; i++) {
            wchar_t text[260] = L"";
            COMBOBOXEXITEMW item;
            memset(&item, 0, sizeof item);
            item.mask = CBEIF_TEXT;
            item.iItem = i;
            item.pszText = text;
            item.cchTextMax = 260;
            SendMessageW(ex, CBEM_GETITEMW, 0, (LPARAM)&item);
            printf("  cmb13 item %ld: \"%ls\"\n", i, text);
        }
        if (!pass) {
            SendMessageW(ex, CB_SHOWDROPDOWN, TRUE, 0);
            Sleep(500);
        } else {
            SendMessageW(ex, CB_SHOWDROPDOWN, FALSE, 0);
            Sleep(200);
        }
    }
}

enum { JUST_CLOSE, ACCEPT, MOVE };
static struct {
    int kind, x, y, w, h;
} g_action;

static void rect_line(const char *what, HWND h)
{
    RECT w = {0}, c = {0};
    GetWindowRect(h, &w);
    GetClientRect(h, &c);
    printf("  %s: window %ld,%ld %ldx%ld client %ldx%ld visible=%d\n", what, w.left, w.top, w.right - w.left, w.bottom - w.top, c.right, c.bottom,
           IsWindowVisible(h));
}

/* The item dialog's address bar names the folder shown. */
static BOOL CALLBACK address_line(HWND h, LPARAM lp)
{
    wchar_t text[200] = L"";
    int i;
    (void)lp;
    SendMessageTimeoutW(h, WM_GETTEXT, 199, (LPARAM)text, SMTO_ABORTIFHUNG, 500, NULL);
    if (wcsncmp(text, L"Address: ", 9))
        return TRUE;
    for (i = 0; text[i]; i++)
        if (text[i] < 32 || text[i] > 126)
            text[i] = L'?';
    printf("  address bar: \"%ls\"\n", text + 9);
    return TRUE;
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
    DWORD start = GetTickCount();
    HWND h, found = NULL;
    (void)param;
    while (!g_dlg && GetTickCount() - start < 10000) {
        Sleep(50);
        if (GetTickCount() - start > 3000) {
            EnumThreadWindows(g_main_thread, find_cb, (LPARAM)&found);
            if (found)
                g_dlg = found;
        }
    }
    h = g_dlg;
    if (!h) {
        printf("  no dialog window after 10 s: ending\n");
        fflush(stdout);
        ExitProcess(4);
    }
    start = GetTickCount();
    while (!IsWindowVisible(h) && GetTickCount() - start < 5000)
        Sleep(50);
    Sleep(1200);
    rect_line("shown", h);
    EnumChildWindows(h, address_line, 0);
    if (g_children)
        EnumChildWindows(h, child_line, (LPARAM)h);
    if (g_names)
        names_lines(h);
    if (g_action.kind == MOVE) {
        SetWindowPos(h, NULL, g_action.x, g_action.y, g_action.w, g_action.h, SWP_NOZORDER | SWP_NOACTIVATE);
        Sleep(400);
        rect_line("after SetWindowPos", h);
    }
    if (g_action.kind == ACCEPT) {
        PostMessageW(h, WM_COMMAND, MAKEWPARAM(IDOK, BN_CLICKED), (LPARAM)GetDlgItem(h, IDOK));
        if (WaitForSingleObject(g_done, 5000) == WAIT_OBJECT_0) {
            printf("  accepted by WM_COMMAND IDOK\n");
            return 0;
        }
        printf("  WM_COMMAND IDOK did not end it\n");
        EnumThreadWindows(g_main_thread, find_cb, (LPARAM)&found);
        if (found && found != h) {
            wchar_t text[200] = L"";
            GetWindowTextW(found, text, 199);
            printf("  another dialog is up: \"%ls\"\n", text);
            PostMessageW(found, WM_CLOSE, 0, 0);
            Sleep(500);
        }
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
    }
    return 0;
}

static DWORD WINAPI give_up(void *param)
{
    (void)param;
    Sleep(420000);
    printf("out of time: ending\n");
    fflush(stdout);
    ExitProcess(9);
}

/* ── the dialog's events: its window and its first folder ──────────────── */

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
        if (h)
            g_dlg = h;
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
        wc.lpszClassName = L"Owner2314";
        wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
        RegisterClassW(&wc);
        registered = 1;
    }
    owner = CreateWindowExW(0, L"Owner2314", L"owner", WS_OVERLAPPEDWINDOW | WS_VISIBLE, x, y, w, h, NULL, NULL, GetModuleHandleW(NULL), NULL);
    pump();
    rect_line("owner made", owner);
    return owner;
}

/* ── an item dialog ─────────────────────────────────────────────────────── */

static IShellItem *item_of(const wchar_t *path)
{
    IShellItem *item = NULL;
    HRESULT hr = SHCreateItemFromParsingName(path, NULL, &IID_IShellItem, (void **)&item);
    if (FAILED(hr))
        printf("  SHCreateItemFromParsingName(%ls)=%08lx\n", path, (unsigned long)hr);
    return item;
}

static void item_round(const char *name, int save, HWND owner, const GUID *guid, const wchar_t *folder, const wchar_t *default_folder, const wchar_t *file,
                       int clear, int action)
{
    IFileDialog *fd = NULL;
    IShellItem *item;
    DWORD cookie = 0;
    HANDLE thread;
    HRESULT hr;
    printf("round %s: %s, %s%s%s%s%s%s\n", name, save ? "IFileSaveDialog" : "IFileOpenDialog", owner ? "owner" : "no owner", guid ? ", SetClientGuid" : "",
           clear ? ", ClearClientData" : "", folder ? ", SetFolder" : "", default_folder ? ", SetDefaultFolder" : "", file ? ", SetFileName" : "");
    hr = CoCreateInstance(save ? &CLSID_FileSaveDialog : &CLSID_FileOpenDialog, NULL, CLSCTX_INPROC_SERVER, &IID_IFileDialog, (void **)&fd);
    if (FAILED(hr)) {
        printf("  CoCreateInstance=%08lx\n", (unsigned long)hr);
        return;
    }
    if (guid)
        printf("  SetClientGuid(%08lx-%04x)=%08lx\n", guid->Data1, guid->Data2, (unsigned long)IFileDialog_SetClientGuid(fd, guid));
    if (clear)
        printf("  ClearClientData=%08lx\n", (unsigned long)IFileDialog_ClearClientData(fd));
    if (folder && (item = item_of(folder)) != NULL) {
        printf("  SetFolder(%ls)=%08lx\n", folder, (unsigned long)IFileDialog_SetFolder(fd, item));
        IShellItem_Release(item);
    }
    if (default_folder && (item = item_of(default_folder)) != NULL) {
        printf("  SetDefaultFolder(%ls)=%08lx\n", default_folder, (unsigned long)IFileDialog_SetDefaultFolder(fd, item));
        IShellItem_Release(item);
    }
    if (file)
        printf("  SetFileName(%ls)=%08lx\n", file, (unsigned long)IFileDialog_SetFileName(fd, file));
    IFileDialog_Advise(fd, &g_sink, &cookie);
    g_dlg = NULL;
    g_events = 0;
    g_action.kind = action;
    ResetEvent(g_done);
    thread = CreateThread(NULL, 0, watcher, NULL, 0, NULL);
    hr = IFileDialog_Show(fd, owner);
    SetEvent(g_done);
    WaitForSingleObject(thread, INFINITE);
    CloseHandle(thread);
    printf("  Show=%08lx\n", (unsigned long)hr);
    if (SUCCEEDED(hr) && SUCCEEDED(IFileDialog_GetResult(fd, &item))) {
        wchar_t *path = NULL;
        if (SUCCEEDED(IShellItem_GetDisplayName(item, SIGDN_FILESYSPATH, &path)) && path) {
            printf("  result: %ls\n", path);
            CoTaskMemFree(path);
        }
        IShellItem_Release(item);
    }
    IFileDialog_Unadvise(fd, cookie);
    IFileDialog_Release(fd);
    pump();
    fflush(stdout);
}

static void move_to(int x, int y, int w, int h)
{
    g_action.x = x;
    g_action.y = y;
    g_action.w = w;
    g_action.h = h;
}

/* ── GetOpenFileName / GetSaveFileName ──────────────────────────────────── */

static void combo_lines(const char *what, HWND combo)
{
    RECT dropped = {0}, own = {0};
    COMBOBOXINFO info = {sizeof info};
    if (!combo) {
        printf("  %s: absent\n", what);
        return;
    }
    GetWindowRect(combo, &own);
    SendMessageW(combo, CB_GETDROPPEDCONTROLRECT, 0, (LPARAM)&dropped);
    printf("  %s: %ldx%ld, dropped %ldx%ld, item height %ld, field height %ld, count %ld, style %08lx exstyle %08lx\n", what, own.right - own.left,
           own.bottom - own.top, dropped.right - dropped.left, dropped.bottom - dropped.top, (long)SendMessageW(combo, CB_GETITEMHEIGHT, 0, 0),
           (long)SendMessageW(combo, CB_GETITEMHEIGHT, (WPARAM)-1, 0), (long)SendMessageW(combo, CB_GETCOUNT, 0, 0),
           (unsigned long)GetWindowLongW(combo, GWL_STYLE), (unsigned long)GetWindowLongW(combo, GWL_EXSTYLE));
    if (GetComboBoxInfo(combo, &info))
        printf("  %s: item %ld,%ld %ldx%ld button %ld,%ld %ldx%ld\n", what, info.rcItem.left, info.rcItem.top, info.rcItem.right - info.rcItem.left,
               info.rcItem.bottom - info.rcItem.top, info.rcButton.left, info.rcButton.top, info.rcButton.right - info.rcButton.left,
               info.rcButton.bottom - info.rcButton.top);
}

/* File name's combo box (cmb13): what its list holds. */
static void name_combo_lines(HWND dialog)
{
    HWND ex = GetDlgItem(dialog, 0x47C), inner;
    LOGFONTW lf;
    HFONT font;
    long count, i;
    if (!ex) {
        printf("  cmb13: absent\n");
        return;
    }
    inner = (HWND)SendMessageW(ex, CBEM_GETCOMBOCONTROL, 0, 0);
    count = (long)SendMessageW(ex, CB_GETCOUNT, 0, 0);
    printf("  cmb13: extended style %08lx, image list %s, edit %s, CB_GETCOUNT %ld, CB_GETCURSEL %ld, CB_LIMITTEXT-free text length %ld\n",
           (unsigned long)SendMessageW(ex, CBEM_GETEXTENDEDSTYLE, 0, 0), SendMessageW(ex, CBEM_GETIMAGELIST, 0, 0) ? "yes" : "none",
           SendMessageW(ex, CBEM_GETEDITCONTROL, 0, 0) ? "yes" : "none", count, (long)SendMessageW(ex, CB_GETCURSEL, 0, 0),
           (long)SendMessageW(ex, WM_GETTEXTLENGTH, 0, 0));
    for (i = 0; i < count && i < 8; i++) {
        wchar_t text[260] = L"";
        COMBOBOXEXITEMW item;
        memset(&item, 0, sizeof item);
        item.mask = CBEIF_TEXT;
        item.iItem = i;
        item.pszText = text;
        item.cchTextMax = 260;
        SendMessageW(ex, CBEM_GETITEMW, 0, (LPARAM)&item);
        printf("  cmb13 item %ld: \"%ls\"\n", i, text);
    }
    combo_lines("cmb13's combo box", inner);
    combo_lines("cmb1", GetDlgItem(dialog, 0x470));
    combo_lines("cmb2", GetDlgItem(dialog, 0x471));
    font = (HFONT)SendMessageW(GetDlgItem(dialog, 0x470), WM_GETFONT, 0, 0);
    memset(&lf, 0, sizeof lf);
    if (font && GetObjectW(font, sizeof lf, &lf))
        printf("  cmb1's font: %ls %ld weight %ld\n", lf.lfFaceName, lf.lfHeight, lf.lfWeight);
    else
        printf("  cmb1's font: none\n");
}

static UINT_PTR CALLBACK hook(HWND h, UINT message, WPARAM wp, LPARAM lp)
{
    (void)wp;
    if (message == WM_NOTIFY && ((NMHDR *)lp)->code == CDN_INITDONE) {
        wchar_t folder[MAX_PATH] = L"";
        HWND parent = GetParent(h);
        LRESULT n = SendMessageW(parent, CDM_GETFOLDERPATH, MAX_PATH, (LPARAM)folder);
        printf("  at CDN_INITDONE: CDM_GETFOLDERPATH=%ld \"%ls\"\n", (long)n, folder);
        if (!g_measured++)
            name_combo_lines(parent);
        g_dlg = parent;
    }
    if (message == WM_NOTIFY && ((NMHDR *)lp)->code == CDN_FOLDERCHANGE) {
        wchar_t folder[MAX_PATH] = L"";
        SendMessageW(GetParent(h), CDM_GETFOLDERPATH, MAX_PATH, (LPARAM)folder);
        printf("  CDN_FOLDERCHANGE: \"%ls\"\n", folder);
    }
    return 0;
}

static void classic_round(const char *name, int save, HWND owner, DWORD flags, const wchar_t *initial_dir, const wchar_t *preset, int action)
{
    OPENFILENAMEW ofn;
    wchar_t file[MAX_PATH] = L"", cwd[MAX_PATH] = L"";
    HANDLE thread;
    BOOL chosen;
    if (preset)
        lstrcpynW(file, preset, MAX_PATH);
    printf("round %s: %s, %s, flags %08lx, lpstrInitialDir %ls, lpstrFile \"%ls\"\n", name, save ? "GetSaveFileNameW" : "GetOpenFileNameW",
           owner ? "owner" : "no owner", (unsigned long)flags, initial_dir ? initial_dir : L"(null)", file);
    memset(&ofn, 0, sizeof ofn);
    ofn.lStructSize = sizeof ofn;
    ofn.hwndOwner = owner;
    ofn.lpstrFilter = L"Text (*.txt)\0*.txt\0All files (*.*)\0*.*\0";
    ofn.nFilterIndex = g_filter_index;
    ofn.lpstrFile = file;
    ofn.nMaxFile = MAX_PATH;
    ofn.lpstrInitialDir = initial_dir;
    ofn.Flags = flags;
    ofn.lpfnHook = flags & OFN_ENABLEHOOK ? hook : NULL;
    g_dlg = NULL;
    g_action.kind = action;
    ResetEvent(g_done);
    thread = CreateThread(NULL, 0, watcher, NULL, 0, NULL);
    chosen = save ? GetSaveFileNameW(&ofn) : GetOpenFileNameW(&ofn);
    SetEvent(g_done);
    WaitForSingleObject(thread, INFINITE);
    CloseHandle(thread);
    GetCurrentDirectoryW(MAX_PATH, cwd);
    printf("  answer=%d CommDlgExtendedError=%lx lpstrFile \"%ls\" current directory %ls\n", chosen, CommDlgExtendedError(), file, cwd);
    pump();
    fflush(stdout);
}

static const GUID GUID_ONE = {0x6c1f2314, 0x0001, 0x4e5a, {0x91, 0x10, 0x23, 0x14, 0x00, 0x00, 0x00, 0x01}};
static const GUID GUID_TWO = {0x6c1f2314, 0x0002, 0x4e5a, {0x91, 0x10, 0x23, 0x14, 0x00, 0x00, 0x00, 0x02}};
static const GUID GUID_THREE = {0x6c1f2314, 0x0003, 0x4e5a, {0x91, 0x10, 0x23, 0x14, 0x00, 0x00, 0x00, 0x03}};

#define DIR_A L"C:\\fd2314\\a"
#define DIR_B L"C:\\fd2314\\b"
#define DIR_C L"C:\\fd2314\\c"
#define CWD_TXT L"C:\\fd2314\\cwd-txt"
#define CWD_EMPTY L"C:\\fd2314\\cwd-empty"

static void put_file(const wchar_t *path)
{
    HANDLE f = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    if (f != INVALID_HANDLE_VALUE) {
        DWORD written;
        WriteFile(f, "x\r\n", 3, &written, NULL);
        CloseHandle(f);
    }
}

static void make_folders(void)
{
    CreateDirectoryW(L"C:\\fd2314", NULL);
    CreateDirectoryW(DIR_A, NULL);
    CreateDirectoryW(DIR_B, NULL);
    CreateDirectoryW(DIR_C, NULL);
    CreateDirectoryW(CWD_TXT, NULL);
    CreateDirectoryW(CWD_EMPTY, NULL);
    put_file(DIR_A L"\\one.txt");
    put_file(DIR_B L"\\one.txt");
    put_file(DIR_C L"\\one.txt");
    put_file(CWD_TXT L"\\x.txt");
    put_file(DIR_A L"\\two.log");
}

static void cd(const wchar_t *folder)
{
    printf("current directory %ls: %d\n", folder, SetCurrentDirectoryW(folder));
}

int wmain(int argc, wchar_t **argv)
{
    int sw, sh, i, k;
    HWND owner, other;
    DWORD hooked = OFN_EXPLORER | OFN_ENABLEHOOK | OFN_HIDEREADONLY;
    setvbuf(stdout, NULL, _IONBF, 0);
    g_main_thread = GetCurrentThreadId();
    g_done = CreateEventW(NULL, TRUE, FALSE, NULL);
    CloseHandle(CreateThread(NULL, 0, give_up, NULL, 0, NULL));
    CoInitializeEx(NULL, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    make_folders();
    sw = GetSystemMetrics(SM_CXSCREEN);
    sh = GetSystemMetrics(SM_CYSCREEN);
    {
        wchar_t documents[MAX_PATH] = L"";
        RECT work = {0};
        HDC dc = GetDC(NULL);
        SHGetFolderPathW(NULL, CSIDL_PERSONAL, NULL, 0, documents);
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &work, 0);
        printf("screen %dx%d dpi %d work %ld,%ld %ldx%ld documents %ls\n", sw, sh, GetDeviceCaps(dc, LOGPIXELSX), work.left, work.top, work.right - work.left,
               work.bottom - work.top, documents);
        ReleaseDC(NULL, dc);
    }
    for (i = 1; i < argc; i++) {
        const wchar_t *group = argv[i];
        printf("group %ls\n", group);
        if (!lstrcmpW(group, L"folder")) {
            /* One program's item dialogs, one after another. */
            cd(CWD_EMPTY);
            item_round("f1 first", 1, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            item_round("f2 a file in a accepted", 1, NULL, NULL, NULL, NULL, DIR_A L"\\new1.txt", 0, ACCEPT);
            item_round("f3 save after it", 1, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            item_round("f4 open after it", 0, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            item_round("f5 open in b, cancelled", 0, NULL, NULL, DIR_B, NULL, NULL, 0, JUST_CLOSE);
            item_round("f6 open after the cancelled one", 0, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            item_round("f7 open in b, one.txt accepted", 0, NULL, NULL, DIR_B, NULL, L"one.txt", 0, ACCEPT);
            item_round("f8 save after it", 1, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            item_round("f9 save with a default folder c", 1, NULL, NULL, NULL, DIR_C, NULL, 0, JUST_CLOSE);
            item_round("f10 save with the folder c", 1, NULL, NULL, DIR_C, NULL, NULL, 0, JUST_CLOSE);
            item_round("f11 save after the cancelled one in c", 1, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            item_round("f12 guid one, first", 1, NULL, &GUID_ONE, NULL, NULL, NULL, 0, JUST_CLOSE);
            item_round("f13 guid one, default folder c, a file in a accepted", 1, NULL, &GUID_ONE, NULL, DIR_C, DIR_A L"\\new2.txt", 0, ACCEPT);
            item_round("f14 guid one after it", 1, NULL, &GUID_ONE, NULL, NULL, NULL, 0, JUST_CLOSE);
            item_round("f15 guid one after it, default folder c", 1, NULL, &GUID_ONE, NULL, DIR_C, NULL, 0, JUST_CLOSE);
            item_round("f16 guid two, first", 1, NULL, &GUID_TWO, NULL, NULL, NULL, 0, JUST_CLOSE);
            item_round("f17 no guid after them", 1, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            item_round("f18 guid three, a file in c accepted", 1, NULL, &GUID_THREE, NULL, NULL, DIR_C L"\\new3.txt", 0, ACCEPT);
            item_round("f19 guid one, ClearClientData", 1, NULL, &GUID_ONE, NULL, NULL, NULL, 1, JUST_CLOSE);
            item_round("f20 guid one after ClearClientData", 1, NULL, &GUID_ONE, NULL, NULL, NULL, 0, JUST_CLOSE);
            item_round("f21 a default folder c, a name alone accepted", 1, NULL, &GUID_TWO, NULL, DIR_C, L"new4.txt", 0, ACCEPT);
            item_round("f22 guid two after it", 1, NULL, &GUID_TWO, NULL, NULL, NULL, 0, JUST_CLOSE);
        } else if (!lstrcmpW(group, L"folder2")) {
            /* Another program after `folder`. */
            cd(CWD_EMPTY);
            item_round("g1 another program, first", 1, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            item_round("g2 another program, guid three", 1, NULL, &GUID_THREE, NULL, NULL, NULL, 0, JUST_CLOSE);
            item_round("g3 another program, open first", 0, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
        } else if (!lstrcmpW(group, L"classic")) {
            /* Explorer-style dialogs with a hook; the current directory
             * holds a file of the first type. */
            cd(CWD_TXT);
            classic_round("c1 open first", 0, NULL, hooked, NULL, NULL, JUST_CLOSE);
            classic_round("c2 open a\\one.txt named, accepted", 0, NULL, hooked | OFN_NOCHANGEDIR, NULL, DIR_A L"\\one.txt", ACCEPT);
            classic_round("c3 open after it", 0, NULL, hooked, NULL, NULL, JUST_CLOSE);
            classic_round("c4 open with lpstrInitialDir b", 0, NULL, hooked, DIR_B, NULL, JUST_CLOSE);
            classic_round("c5 open after the cancelled one", 0, NULL, hooked, NULL, NULL, JUST_CLOSE);
            classic_round("c6 save after them", 1, NULL, hooked, NULL, NULL, JUST_CLOSE);
            classic_round("c7 open with lpstrInitialDir b, one.txt accepted", 0, NULL, hooked | OFN_NOCHANGEDIR, DIR_B, L"one.txt", ACCEPT);
            classic_round("c8 open after it", 0, NULL, hooked, NULL, NULL, JUST_CLOSE);
            classic_round("c9 open with lpstrInitialDir c after it", 0, NULL, hooked, DIR_C, NULL, JUST_CLOSE);
            classic_round("c10 open c\\one.txt named, accepted, the directory changed", 0, NULL, hooked, NULL, DIR_C L"\\one.txt", ACCEPT);
            classic_round("c11 open after it", 0, NULL, hooked, NULL, NULL, JUST_CLOSE);
            item_round("c12 an item dialog after them", 0, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
        } else if (!lstrcmpW(group, L"classic-empty")) {
            /* The current directory holds nothing. */
            cd(CWD_EMPTY);
            classic_round("d1 open first", 0, NULL, hooked, NULL, NULL, JUST_CLOSE);
            classic_round("d2 save first", 1, NULL, hooked, NULL, NULL, JUST_CLOSE);
            cd(CWD_TXT);
            classic_round("d4 open, the directory with a text file", 0, NULL, hooked, NULL, NULL, JUST_CLOSE);
            classic_round("d5 save, the directory with a text file", 1, NULL, hooked, NULL, NULL, JUST_CLOSE);
        } else if (!lstrcmpW(group, L"nohook")) {
            /* GetOpenFileName without a hook: the item dialog's look. */
            cd(CWD_TXT);
            classic_round("e1 open first", 0, NULL, OFN_EXPLORER | OFN_HIDEREADONLY, NULL, NULL, JUST_CLOSE);
            classic_round("e2 save first", 1, NULL, OFN_EXPLORER | OFN_HIDEREADONLY, NULL, NULL, JUST_CLOSE);
            item_round("e3 an item dialog, first", 0, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            classic_round("e4 open a\\one.txt named, accepted", 0, NULL, OFN_EXPLORER | OFN_HIDEREADONLY | OFN_NOCHANGEDIR, NULL, DIR_A L"\\one.txt", ACCEPT);
            classic_round("e5 open after it", 0, NULL, OFN_EXPLORER | OFN_HIDEREADONLY, NULL, NULL, JUST_CLOSE);
            item_round("e6 an item dialog after it", 0, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            classic_round("e7 open with lpstrInitialDir b after it", 0, NULL, OFN_EXPLORER | OFN_HIDEREADONLY, DIR_B, NULL, JUST_CLOSE);
            item_round("e8 an item dialog, b\\one.txt accepted", 0, NULL, NULL, DIR_B, NULL, L"one.txt", 0, ACCEPT);
            classic_round("e9 open after it", 0, NULL, OFN_EXPLORER | OFN_HIDEREADONLY, NULL, NULL, JUST_CLOSE);
            classic_round("e10 open with a hook after it", 0, NULL, hooked, NULL, NULL, JUST_CLOSE);
        } else if (!lstrcmpW(group, L"place")) {
            /* A placement left at 10,10 625x200 with the owner A, then a
             * dialog with another owner; A's again in between shows what
             * the other's left. */
            static const int owners[][4] = {
                {300, 100, 600, 500}, {100, 50, 100, 100}, {20, 10, 500, 400}, {60, 40, 874, 648}, {604, 408, 400, 300}, {5, 5, 200, 150}, {30, 10, 874, 648},
                {20, 30, 874, 648},   {0, 0, 0, 0},
            };
            cd(CWD_EMPTY);
            owner = make_owner(20, 10, sw - 150, sh - 120);
            move_to(10, 10, 625, 200);
            item_round("place-0 owner A, first", 1, owner, NULL, NULL, NULL, NULL, 0, MOVE);
            for (k = 0; k < (int)(sizeof owners / sizeof owners[0]); k++) {
                char title[80];
                sprintf(title, "place-%d-a owner A again", k + 1);
                item_round(title, 1, owner, NULL, NULL, NULL, NULL, 0, MOVE);
                other = owners[k][2] ? make_owner(owners[k][0], owners[k][1], owners[k][2], owners[k][3]) : NULL;
                sprintf(title, "place-%d-b another owner", k + 1);
                item_round(title, 1, other, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
                if (other)
                    DestroyWindow(other);
            }
            /* Left by a dialog without an owner. */
            move_to(300, 200, 700, 400);
            item_round("place-n0 no owner, moved", 1, NULL, NULL, NULL, NULL, NULL, 0, MOVE);
            item_round("place-n1 owner A after it", 1, owner, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            item_round("place-n2 no owner, moved again", 1, NULL, NULL, NULL, NULL, NULL, 0, MOVE);
            other = make_owner(604, 408, 400, 300);
            item_round("place-n3 another owner after it", 1, other, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            DestroyWindow(other);
            item_round("place-n4 no owner after it", 1, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            /* The owner moved between two dialogs. */
            move_to(40, 60, 640, 300);
            item_round("place-m0 owner A, moved", 1, owner, NULL, NULL, NULL, NULL, 0, MOVE);
            SetWindowPos(owner, NULL, 120, 90, 0, 0, SWP_NOSIZE | SWP_NOZORDER);
            pump();
            rect_line("owner A moved", owner);
            item_round("place-m1 owner A after it moved", 1, owner, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            item_round("place-m2 owner A again", 1, owner, NULL, NULL, NULL, NULL, 0, MOVE);
            DestroyWindow(owner);
        } else if (!lstrcmpW(group, L"initdir")) {
            /* The same lpstrInitialDir given again, after a folder was
             * chosen. */
            cd(CWD_EMPTY);
            classic_round("h1 open with lpstrInitialDir b, first", 0, NULL, hooked, DIR_B, NULL, JUST_CLOSE);
            classic_round("h2 open a\\one.txt named, accepted", 0, NULL, hooked | OFN_NOCHANGEDIR, NULL, DIR_A L"\\one.txt", ACCEPT);
            classic_round("h3 open with lpstrInitialDir b again", 0, NULL, hooked, DIR_B, NULL, JUST_CLOSE);
            classic_round("h4 open with lpstrInitialDir c", 0, NULL, hooked, DIR_C, NULL, JUST_CLOSE);
            classic_round("h5 open with lpstrInitialDir c again", 0, NULL, hooked, DIR_C, NULL, JUST_CLOSE);
            classic_round("h6 open with lpstrInitialDir b after c", 0, NULL, hooked, DIR_B, NULL, JUST_CLOSE);
            classic_round("h7 open with none", 0, NULL, hooked, NULL, NULL, JUST_CLOSE);
            classic_round("h8 open with lpstrInitialDir c, the name one.txt", 0, NULL, hooked, DIR_C, L"one.txt", JUST_CLOSE);
            classic_round("h9 save with lpstrInitialDir c", 1, NULL, hooked, DIR_C, NULL, JUST_CLOSE);
        } else if (!lstrcmpW(group, L"initdir-again")) {
            cd(CWD_EMPTY);
            classic_round("h10 the program again: open with lpstrInitialDir b", 0, NULL, hooked, DIR_B, NULL, JUST_CLOSE);
            classic_round("h11 open with lpstrInitialDir c", 0, NULL, hooked, DIR_C, NULL, JUST_CLOSE);
            classic_round("h12 open with lpstrInitialDir c again", 0, NULL, hooked, DIR_C, NULL, JUST_CLOSE);
            classic_round("h13 open with none", 0, NULL, hooked, NULL, NULL, JUST_CLOSE);
        } else if (!lstrcmpW(group, L"initdir2")) {
            /* Another program: none given first; and the dialogs without a
             * hook (the item dialog's look). */
            cd(CWD_EMPTY);
            classic_round("i1 open with none, first", 0, NULL, hooked, NULL, NULL, JUST_CLOSE);
            classic_round("i2 open a\\one.txt named, accepted", 0, NULL, hooked | OFN_NOCHANGEDIR, NULL, DIR_A L"\\one.txt", ACCEPT);
            classic_round("i3 open with lpstrInitialDir b", 0, NULL, hooked, DIR_B, NULL, JUST_CLOSE);
            classic_round("i4 open with lpstrInitialDir b again", 0, NULL, hooked, DIR_B, NULL, JUST_CLOSE);
            classic_round("i5 open with lpstrInitialDir c, the name one.txt", 0, NULL, hooked, DIR_C, L"one.txt", JUST_CLOSE);
            classic_round("i6 open with lpstrInitialDir c again", 0, NULL, hooked, DIR_C, NULL, JUST_CLOSE);
            classic_round("i7 open with lpstrInitialDir b, c\\one.txt named", 0, NULL, hooked, DIR_B, DIR_C L"\\one.txt", JUST_CLOSE);
            classic_round("j1 no hook: open with lpstrInitialDir b, first", 0, NULL, OFN_EXPLORER | OFN_HIDEREADONLY, DIR_B, NULL, JUST_CLOSE);
            classic_round("j2 no hook: open a\\one.txt named, accepted", 0, NULL, OFN_EXPLORER | OFN_HIDEREADONLY | OFN_NOCHANGEDIR, NULL, DIR_A L"\\one.txt", ACCEPT);
            classic_round("j3 no hook: open with lpstrInitialDir b again", 0, NULL, OFN_EXPLORER | OFN_HIDEREADONLY, DIR_B, NULL, JUST_CLOSE);
            classic_round("j4 no hook: open with lpstrInitialDir c", 0, NULL, OFN_EXPLORER | OFN_HIDEREADONLY, DIR_C, NULL, JUST_CLOSE);
            classic_round("j5 no hook: open with lpstrInitialDir c again", 0, NULL, OFN_EXPLORER | OFN_HIDEREADONLY, DIR_C, NULL, JUST_CLOSE);
            classic_round("j6 no hook: open with none", 0, NULL, OFN_EXPLORER | OFN_HIDEREADONLY, NULL, NULL, JUST_CLOSE);
        } else if (!lstrcmpW(group, L"kind")) {
            /* A placement left by Save As and what Open makes of it (its
             * smallest size is taller), and the other way round; a
             * client GUID's placement and ClearClientData. */
            cd(CWD_EMPTY);
            move_to(50, 50, 700, 400);
            item_round("k1 save, moved to 50,50 700x400", 1, NULL, NULL, NULL, NULL, NULL, 0, MOVE);
            item_round("k2 open after it", 0, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            move_to(60, 60, 640, 300);
            item_round("k3 save, moved to 60,60 640x300", 1, NULL, NULL, NULL, NULL, NULL, 0, MOVE);
            item_round("k4 open after it", 0, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            item_round("k5 save after it", 1, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            move_to(70, 70, 650, 350);
            item_round("k6 open, moved to 70,70 650x350", 0, NULL, NULL, NULL, NULL, NULL, 0, MOVE);
            item_round("k7 save after it", 1, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            item_round("k8 open after it", 0, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            move_to(80, 80, 660, 250);
            item_round("k9 save, moved to 80,80 660x250", 1, NULL, NULL, NULL, NULL, NULL, 0, MOVE);
            move_to(90, 90, 800, 420);
            item_round("k10 guid one, moved to 90,90 800x420", 1, NULL, &GUID_ONE, NULL, NULL, NULL, 0, MOVE);
            item_round("k11 guid one, ClearClientData", 1, NULL, &GUID_ONE, NULL, NULL, NULL, 1, JUST_CLOSE);
            item_round("k12 guid one after it", 1, NULL, &GUID_ONE, NULL, NULL, NULL, 0, JUST_CLOSE);
        } else if (!lstrcmpW(group, L"kind-again")) {
            cd(CWD_EMPTY);
            item_round("k13 the program again: open", 0, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            item_round("k14 save", 1, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            item_round("k15 open again", 0, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
        } else if (!lstrcmpW(group, L"controls")) {
            /* The Explorer-style dialog's controls with and without the
             * Read only box and Help. */
            cd(CWD_EMPTY);
            g_children = 1;
            classic_round("ctl open, no read only box", 0, NULL, hooked, NULL, NULL, JUST_CLOSE);
            classic_round("ctl open, the read only box", 0, NULL, OFN_EXPLORER | OFN_ENABLEHOOK, NULL, NULL, JUST_CLOSE);
            classic_round("ctl open, help, no read only box", 0, NULL, hooked | OFN_SHOWHELP, NULL, NULL, JUST_CLOSE);
            classic_round("ctl open, help and the read only box", 0, NULL, OFN_EXPLORER | OFN_ENABLEHOOK | OFN_SHOWHELP, NULL, NULL, JUST_CLOSE);
            classic_round("ctl save", 1, NULL, hooked, NULL, NULL, JUST_CLOSE);
            classic_round("ctl save, help", 1, NULL, hooked | OFN_SHOWHELP, NULL, NULL, JUST_CLOSE);
            classic_round("ctl open, several files", 0, NULL, hooked | OFN_ALLOWMULTISELECT, NULL, NULL, JUST_CLOSE);
            g_children = 0;
        } else if (!lstrcmpW(group, L"names")) {
            /* File name's list after files were chosen. */
            cd(CWD_EMPTY);
            g_names = 1;
            classic_round("n1 open a\\one.txt named, accepted", 0, NULL, hooked | OFN_NOCHANGEDIR, NULL, DIR_A L"\\one.txt", ACCEPT);
            classic_round("n2 open after it", 0, NULL, hooked, NULL, NULL, JUST_CLOSE);
            classic_round("n3 save c\\kept.txt named, accepted", 1, NULL, hooked | OFN_NOCHANGEDIR, NULL, DIR_C L"\\kept.txt", ACCEPT);
            classic_round("n4 save after it", 1, NULL, hooked, NULL, NULL, JUST_CLOSE);
            classic_round("n5 open after it", 0, NULL, hooked, NULL, NULL, JUST_CLOSE);
            g_names = 0;
        } else if (!lstrcmpW(group, L"names2")) {
            /* A file of another type chosen, and many files: what File
             * name's list holds for each type, and how many. */
            cd(CWD_EMPTY);
            g_filter_index = 2;
            classic_round("m1 open a\\two.log named, all files, accepted", 0, NULL, hooked | OFN_NOCHANGEDIR, NULL, DIR_A L"\\two.log", ACCEPT);
            g_names = 1;
            classic_round("m2 open, all files", 0, NULL, hooked, NULL, NULL, JUST_CLOSE);
            g_filter_index = 1;
            classic_round("m3 open, text files", 0, NULL, hooked, NULL, NULL, JUST_CLOSE);
            g_names = 0;
            for (k = 1; k <= 27; k++) {
                wchar_t path[MAX_PATH];
                char title[60];
                wsprintfW(path, DIR_C L"\\many%02d.txt", k);
                sprintf(title, "m4 save many%02d.txt accepted", k);
                classic_round(title, 1, NULL, hooked | OFN_NOCHANGEDIR, NULL, path, ACCEPT);
            }
            g_names = 1;
            classic_round("m5 open, text files, after 27 more", 0, NULL, hooked, NULL, NULL, JUST_CLOSE);
            g_names = 0;
        } else if (!lstrcmpW(group, L"kind2")) {
            /* Open first: what Save As makes of its placement. */
            cd(CWD_EMPTY);
            move_to(55, 55, 720, 410);
            item_round("o1 open, moved to 55,55 720x410", 0, NULL, NULL, NULL, NULL, NULL, 0, MOVE);
            item_round("o2 save after it", 1, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            move_to(75, 75, 730, 330);
            item_round("o3 open, moved to 75,75 730x330", 0, NULL, NULL, NULL, NULL, NULL, 0, MOVE);
            item_round("o4 save after it", 1, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            item_round("o5 open after it", 0, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
        } else if (!lstrcmpW(group, L"kind3")) {
            /* Open's placement moved several times before the first Save
             * As. */
            cd(CWD_EMPTY);
            move_to(55, 55, 720, 410);
            item_round("p1 open, moved to 55,55 720x410", 0, NULL, NULL, NULL, NULL, NULL, 0, MOVE);
            move_to(75, 75, 730, 330);
            item_round("p2 open, moved to 75,75 730x330", 0, NULL, NULL, NULL, NULL, NULL, 0, MOVE);
            item_round("p3 save after them", 1, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
        } else if (!lstrcmpW(group, L"place-again")) {
            /* The same program started again. */
            cd(CWD_EMPTY);
            item_round("again-1 no owner", 1, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            item_round("again-2 open, no owner", 0, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
            item_round("again-3 ClearClientData", 1, NULL, NULL, NULL, NULL, NULL, 1, JUST_CLOSE);
            item_round("again-4 after ClearClientData", 1, NULL, NULL, NULL, NULL, NULL, 0, JUST_CLOSE);
        } else {
            printf("unknown group %ls\n", group);
        }
    }
    printf("done\n");
    return 0;
}
