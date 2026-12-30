/* What IFileSaveDialog makes of a typed name and of a file that is open
 * (#2953), as LibreOffice uses it: several file types, a default extension
 * changed from OnTypeChange, OnOverwrite and OnShareViolation not
 * implemented.
 *
 *   lo2953.exe names   names with no extension, the type's, another type's
 *                      and none's, with the first and the second type, and
 *                      the type changed while the dialog is up
 *   lo2953.exe open    an existing file, not open and held open by this
 *                      process with every access and sharing that matters
 *   lo2953.exe bar     what the MENU theme's bar parts draw over white, grey
 *                      and dark grounds
 *
 * A second thread accepts each dialog (WM_COMMAND IDOK) and closes the
 * boxes that come up over it. The probe's folder is C:\lo2953, its two
 * registered types .lodt and .lodx, .txt is Windows' own and .loqq is
 * nobody's.
 *
 * cl /nologo /W3 /MT lo2953.c user32.lib ole32.lib uuid.lib shell32.lib
 *    advapi32.lib gdi32.lib uxtheme.lib
 * (with a comctl32 version 6 manifest, or the theme is not there)
 */
#define COBJMACROS
#define UNICODE
#define _UNICODE
#include <windows.h>
#include <oleidl.h>
#include <shlobj.h>
#include <shobjidl.h>
#include <stdio.h>
#include <uxtheme.h>
#include <vssym32.h>

#pragma comment(linker, "\"/manifestdependency:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")

static HWND volatile g_dlg;
static HANDLE g_done;
static DWORD g_main_thread;
static int g_change_to; /* The type to choose while it is up (0: none). */
static int g_follow;    /* OnTypeChange sets the default extension. */
static IFileDialog *g_dialog;

static const COMDLG_FILTERSPEC g_types[] = {{L"First", L"*.lodt"}, {L"Second", L"*.lodx"}, {L"Third", L"*.txt"}};
static const wchar_t *g_extensions[] = {L"lodt", L"lodx", L"txt"};

static void print_item(const char *what, IShellItem *item)
{
    wchar_t *path = NULL;
    if (item && SUCCEEDED(IShellItem_GetDisplayName(item, SIGDN_FILESYSPATH, &path)) && path) {
        printf("  %s: %ls\n", what, path);
        CoTaskMemFree(path);
    } else
        printf("  %s: no path\n", what);
}

/* ── the sink ──────────────────────────────────────────────────────────── */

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
static void name_now(const char *what, IFileDialog *fd)
{
    wchar_t *name = NULL;
    UINT index = 0;
    IFileDialog_GetFileTypeIndex(fd, &index);
    if (SUCCEEDED(IFileDialog_GetFileName(fd, &name)) && name) {
        printf("  %s: name \"%ls\" type %u\n", what, name, index);
        CoTaskMemFree(name);
    } else
        printf("  %s: no name, type %u\n", what, index);
}
static HRESULT STDMETHODCALLTYPE ev_ok(IFileDialogEvents *self, IFileDialog *fd)
{
    IShellItem *item = NULL;
    (void)self;
    name_now("OnFileOk", fd);
    if (SUCCEEDED(IFileDialog_GetResult(fd, &item))) {
        print_item("OnFileOk result", item);
        IShellItem_Release(item);
    }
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
    (void)self;
    if (!g_dlg && SUCCEEDED(IFileDialog_QueryInterface(fd, &IID_IOleWindow, (void **)&window))) {
        HWND h = NULL;
        IOleWindow_GetWindow(window, &h);
        IOleWindow_Release(window);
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
    (void)self, (void)fd;
    printf("  OnShareViolation, answer holds %d\n", answer ? (int)*answer : -1);
    print_item("OnShareViolation item", item);
    return E_NOTIMPL;
}
static HRESULT STDMETHODCALLTYPE ev_type(IFileDialogEvents *self, IFileDialog *fd)
{
    UINT index = 0;
    (void)self;
    name_now("OnTypeChange", fd);
    if (g_follow && SUCCEEDED(IFileDialog_GetFileTypeIndex(fd, &index)) && index >= 1 && index <= 3) {
        printf("  SetDefaultExtension(%ls)=%08lx\n", g_extensions[index - 1], (unsigned long)IFileDialog_SetDefaultExtension(fd, g_extensions[index - 1]));
        name_now("after SetDefaultExtension", fd);
    }
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE ev_overwrite(IFileDialogEvents *self, IFileDialog *fd, IShellItem *item, FDE_OVERWRITE_RESPONSE *answer)
{
    (void)self, (void)fd;
    printf("  OnOverwrite, answer holds %d\n", answer ? (int)*answer : -1);
    print_item("OnOverwrite item", item);
    return E_NOTIMPL;
}
static IFileDialogEventsVtbl g_vtbl = {ev_qi, ev_ref, ev_ref, ev_ok, ev_changing, ev_folder, ev_selection, ev_share, ev_type, ev_overwrite};
static IFileDialogEvents g_sink = {&g_vtbl};

/* ── the second thread ─────────────────────────────────────────────────── */

struct found {
    HWND not_this, box;
};

static BOOL CALLBACK find_box(HWND h, LPARAM lp)
{
    struct found *f = (struct found *)lp;
    wchar_t cls[64] = L"";
    GetClassNameW(h, cls, 64);
    if (h != f->not_this && IsWindowVisible(h) && !lstrcmpW(cls, L"#32770")) {
        f->box = h;
        return FALSE;
    }
    return TRUE;
}

static int g_buttons;
static BOOL CALLBACK count_button(HWND h, LPARAM lp)
{
    wchar_t cls[64] = L"";
    (void)lp;
    GetClassNameW(h, cls, 64);
    g_buttons += !lstrcmpW(cls, L"Button") && IsWindowVisible(h);
    return TRUE;
}

/* The type's combo box: the one that has as many items as there are types
 * and the first type's name. */
static HWND g_combo;
static BOOL CALLBACK find_combo(HWND h, LPARAM lp)
{
    wchar_t cls[64] = L"";
    (void)lp;
    GetClassNameW(h, cls, 64);
    if (!lstrcmpW(cls, L"ComboBox") && SendMessageW(h, CB_GETCOUNT, 0, 0) == 3) {
        g_combo = h;
        return FALSE;
    }
    return TRUE;
}

static DWORD WINAPI watcher(void *param)
{
    DWORD start = GetTickCount();
    int round;
    HWND h;
    (void)param;
    while (!g_dlg && GetTickCount() - start < 10000)
        Sleep(50);
    h = g_dlg;
    if (!h) {
        printf("  no dialog after 10 s: ending\n");
        fflush(stdout);
        ExitProcess(4);
    }
    while (!IsWindowVisible(h) && GetTickCount() - start < 15000)
        Sleep(50);
    Sleep(900);
    if (g_change_to) {
        g_combo = NULL;
        EnumChildWindows(h, find_combo, 0);
        if (g_combo) {
            SendMessageW(g_combo, CB_SETCURSEL, g_change_to - 1, 0);
            SendMessageW(GetParent(g_combo), WM_COMMAND, MAKEWPARAM(GetDlgCtrlID(g_combo), CBN_SELCHANGE), (LPARAM)g_combo);
            SendMessageW(GetParent(g_combo), WM_COMMAND, MAKEWPARAM(GetDlgCtrlID(g_combo), CBN_SELENDOK), (LPARAM)g_combo);
            Sleep(500);
            name_now("after the choice", g_dialog);
        } else
            printf("  no combo box of the types\n");
    }
    PostMessageW(h, WM_COMMAND, MAKEWPARAM(IDOK, BN_CLICKED), (LPARAM)GetDlgItem(h, IDOK));
    for (round = 0; round < 4; round++) {
        struct found f = {h, NULL};
        if (WaitForSingleObject(g_done, 1500) == WAIT_OBJECT_0)
            return 0;
        EnumThreadWindows(g_main_thread, find_box, (LPARAM)&f);
        if (!f.box)
            break;
        g_buttons = 0;
        EnumChildWindows(f.box, count_button, 0);
        printf("  a box is up, %d buttons\n", g_buttons);
        /* Yes where it asks, else the box's only button (task dialogs). */
        PostMessageW(f.box, WM_USER + 102 /* TDM_CLICK_BUTTON */, g_buttons == 2 ? IDYES : IDOK, 0);
        Sleep(300);
        if (IsWindow(f.box))
            PostMessageW(f.box, WM_CLOSE, 0, 0);
    }
    printf("  still up: cancelled\n");
    PostMessageW(h, WM_CLOSE, 0, 0);
    if (WaitForSingleObject(g_done, 5000) != WAIT_OBJECT_0) {
        printf("  stays up: ending\n");
        fflush(stdout);
        ExitProcess(5);
    }
    return 0;
}

static DWORD WINAPI give_up(void *param)
{
    (void)param;
    Sleep(400000);
    printf("out of time: ending\n");
    fflush(stdout);
    ExitProcess(9);
}

/* ── a round ───────────────────────────────────────────────────────────── */

static void save_round(const char *name, const wchar_t *file, UINT type, const wchar_t *extension, int change_to, int follow)
{
    IFileDialog *fd = NULL;
    IShellItem *folder = NULL, *item = NULL;
    DWORD cookie = 0, options = 0;
    UINT index = 0;
    HANDLE thread;
    HRESULT hr;
    printf("round %s: name \"%ls\" type %u default extension %ls", name, file, type, extension ? extension : L"none");
    if (change_to)
        printf(", type %d chosen, %s", change_to, follow ? "the extension follows" : "the extension stays");
    printf("\n");
    if (FAILED(CoCreateInstance(&CLSID_FileSaveDialog, NULL, CLSCTX_INPROC_SERVER, &IID_IFileDialog, (void **)&fd)))
        return;
    IFileDialog_GetOptions(fd, &options);
    IFileDialog_SetFileTypes(fd, 3, g_types);
    IFileDialog_SetFileTypeIndex(fd, type);
    if (extension)
        IFileDialog_SetDefaultExtension(fd, extension);
    IFileDialog_SetFileName(fd, file);
    if (SUCCEEDED(SHCreateItemFromParsingName(L"C:\\lo2953", NULL, &IID_IShellItem, (void **)&folder))) {
        IFileDialog_SetFolder(fd, folder);
        IShellItem_Release(folder);
    }
    IFileDialog_Advise(fd, &g_sink, &cookie);
    g_dlg = NULL;
    g_dialog = fd;
    g_change_to = change_to;
    g_follow = follow;
    ResetEvent(g_done);
    thread = CreateThread(NULL, 0, watcher, NULL, 0, NULL);
    hr = IFileDialog_Show(fd, NULL);
    SetEvent(g_done);
    WaitForSingleObject(thread, INFINITE);
    CloseHandle(thread);
    IFileDialog_GetFileTypeIndex(fd, &index);
    printf("  Show=%08lx type %u options %08lx\n", (unsigned long)hr, index, (unsigned long)options);
    if (SUCCEEDED(hr) && SUCCEEDED(IFileDialog_GetResult(fd, &item))) {
        print_item("result", item);
        IShellItem_Release(item);
    }
    IFileDialog_Unadvise(fd, cookie);
    IFileDialog_Release(fd);
    fflush(stdout);
}

static void names(void)
{
    save_round("bare-1", L"n", 1, L"lodt", 0, 0);
    save_round("own-1", L"n.lodt", 1, L"lodt", 0, 0);
    save_round("other-1", L"n.lodx", 1, L"lodt", 0, 0);
    save_round("txt-1", L"n.txt", 1, L"lodt", 0, 0);
    save_round("nobody-1", L"n.loqq", 1, L"lodt", 0, 0);
    save_round("bare-2", L"n", 2, L"lodt", 0, 0);
    save_round("bare-2x", L"n", 2, L"lodx", 0, 0);
    save_round("other-2", L"n.lodt", 2, L"lodx", 0, 0);
    save_round("none-1", L"n", 1, NULL, 0, 0);
    save_round("none-other", L"n.lodx", 1, NULL, 0, 0);
    save_round("change-stay", L"n.lodt", 1, L"lodt", 2, 0);
    save_round("change-follow", L"n.lodt", 1, L"lodt", 2, 1);
    save_round("change-bare", L"n", 1, L"lodt", 2, 1);
    save_round("change-none", L"n", 1, NULL, 2, 0);
}

static void open_rounds(void)
{
    static const struct {
        const char *name;
        DWORD access, share;
    } holds[] = {
        {"r-r", GENERIC_READ, FILE_SHARE_READ},
        {"r-rw", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE},
        {"r-rwd", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE},
        {"r-0", GENERIC_READ, 0},
        {"rw-r", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ},
        {"rw-rw", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE},
        {"rw-0", GENERIC_READ | GENERIC_WRITE, 0},
        {"w-r", GENERIC_WRITE, FILE_SHARE_READ},
        {"r-w", GENERIC_READ, FILE_SHARE_WRITE},
    };
    int i;
    save_round("closed", L"there.lodt", 1, L"lodt", 0, 0);
    for (i = 0; i < (int)(sizeof holds / sizeof holds[0]); i++) {
        HANDLE h = CreateFileW(L"C:\\lo2953\\there.lodt", holds[i].access, holds[i].share, NULL, OPEN_EXISTING, 0, NULL);
        printf("held %s: %s\n", holds[i].name, h == INVALID_HANDLE_VALUE ? "not opened" : "open");
        save_round(holds[i].name, L"there.lodt", 1, L"lodt", 0, 0);
        CloseHandle(h);
    }
}

/* The menu bar's parts of the MENU theme on grounds of three colours: which
 * of them let the ground through. */
static void bar(void)
{
    static const wchar_t *lists[] = {L"Menu", L"DarkMode::Menu"};
    static const COLORREF grounds[] = {0xFFFFFF, 0x808080, 0x202020, 0x000000};
    HDC screen = GetDC(NULL), dc = CreateCompatibleDC(screen);
    HBITMAP bitmap = CreateCompatibleBitmap(screen, 60, 24);
    RECT all = {0, 0, 60, 24};
    int list, part, state, g;
    SelectObject(dc, bitmap);
    for (list = 0; list < 2; list++) {
        HTHEME theme = OpenThemeData(NULL, lists[list]);
        for (part = 7; part <= 8; part++)
            for (state = 1; state <= (part == 7 ? 2 : 6); state++) {
                COLORREF text = 0;
                HRESULT hr = GetThemeColor(theme, part, state, TMT_TEXTCOLOR, &text);
                printf("%ls part %d state %d: transparent %d text %08lx %06lx, middle, edge on", lists[list], part, state,
                       IsThemeBackgroundPartiallyTransparent(theme, part, state), (unsigned long)hr, (unsigned long)text);
                for (g = 0; g < 4; g++) {
                    HBRUSH brush = CreateSolidBrush(grounds[g]);
                    FillRect(dc, &all, brush);
                    DeleteObject(brush);
                    DrawThemeBackground(theme, dc, part, state, &all, NULL);
                    printf(" %06lx: %06lx %06lx", (unsigned long)grounds[g], (unsigned long)GetPixel(dc, 30, 12), (unsigned long)GetPixel(dc, 30, 0));
                }
                printf("\n");
            }
        CloseThemeData(theme);
    }
    DeleteDC(dc);
    DeleteObject(bitmap);
    ReleaseDC(NULL, screen);
}

static void registered(const wchar_t *extension, const wchar_t *id)
{
    wchar_t key[80];
    wsprintfW(key, L"Software\\Classes\\%s", extension);
    RegSetKeyValueW(HKEY_CURRENT_USER, key, NULL, REG_SZ, id, (lstrlenW(id) + 1) * 2);
    wsprintfW(key, L"Software\\Classes\\%s", id);
    RegSetKeyValueW(HKEY_CURRENT_USER, key, NULL, REG_SZ, L"probe file", 22);
}

int main(int argc, char **argv)
{
    HANDLE file;
    DWORD written;
    setvbuf(stdout, NULL, _IOFBF, 1 << 16);
    SetProcessDPIAware();
    g_main_thread = GetCurrentThreadId();
    g_done = CreateEventW(NULL, TRUE, FALSE, NULL);
    CreateThread(NULL, 0, give_up, NULL, 0, NULL);
    registered(L".lodt", L"lo2953.first");
    registered(L".lodx", L"lo2953.second");
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST | SHCNF_FLUSH, NULL, NULL);
    CreateDirectoryW(L"C:\\lo2953", NULL);
    file = CreateFileW(L"C:\\lo2953\\there.lodt", GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(file, "there", 5, &written, NULL);
    CloseHandle(file);
    CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
    if (argc > 1 && !strcmp(argv[1], "names"))
        names();
    else if (argc > 1 && !strcmp(argv[1], "open"))
        open_rounds();
    else if (argc > 1 && !strcmp(argv[1], "bar"))
        bar();
    else
        printf("lo2953 names | open | bar\n");
    CoUninitialize();
    fflush(stdout);
    return 0;
}
