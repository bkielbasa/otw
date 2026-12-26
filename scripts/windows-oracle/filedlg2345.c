/* What the Explorer-style file dialog (GetOpenFileNameW / GetSaveFileNameW
 * with a hook) has beside its standard controls, and what a ComboBoxEx32
 * holds (#2345, #2343, #2346):
 *
 *   bars    the bar of places (ToolbarWindow32, id 0x4A0) and the toolbar
 *           right of Look in (id 0x440): their buttons (command, state,
 *           style, image, rectangle, text, tooltip), sizes, image lists
 *           and fonts; what a WM_COMMAND of each place and of Up and Back
 *           does to the folder and what the hook is told; the dialog with
 *           OFN_EX_NOPLACESBAR, with OFN_ENABLESIZING (the size grip, the
 *           controls after it is sized by 100 x 50), with a third row.
 *   newdir  what the toolbar's New Folder command leaves in the folder.
 *   cbex    a ComboBoxEx32 of the program's own: the ComboBox and the Edit
 *           inside it (class, id, style, place, parent), CBEM_GETCOMBOCONTROL
 *           and CBEM_GETEDITCONTROL, the heights with and without a font,
 *           after it is sized and after its id is changed. Built without a
 *           manifest (comctl32 5.82) and with one (/DCP_V6, version 6).
 *   look    which flags of GetOpenFileNameW without a hook give the item
 *           dialog's look, which the Explorer-style one, which the old one.
 *   keep    whether a GetOpenFileNameW dialog without a hook keeps its
 *           place and size as the item dialogs do, and shares it with them.
 *   sizes   what size an OFN_ENABLESIZING dialog comes up with after an
 *           earlier one of the program was sized (and the program started
 *           again: sizes-again).
 *   noplaces  the dialogs without the bar of places, a first sizable one.
 *   oldhook OFN_ENABLEHOOK without OFN_EXPLORER and with no hook.
 *
 * Each round shows one dialog; a second thread waits for its window,
 * prints, and closes it with WM_CLOSE.
 *
 *   cl /nologo /W3 /MT filedlg2345.c user32.lib gdi32.lib ole32.lib uuid.lib comdlg32.lib shell32.lib comctl32.lib
 */
#define COBJMACROS
#define UNICODE
#define _UNICODE
#include <windows.h>
#include <commctrl.h>
#include <commdlg.h>
#include <shlobj.h>
#include <shobjidl.h>
#include <stdio.h>
#include <string.h>

#ifdef CP_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static HWND volatile g_dlg;
static HANDLE g_done;
static DWORD g_main_thread;
/* What the second thread does with the dialog shown. */
enum { CHILDREN = 1, BARS = 2, CLICKS = 4, SIZE_IT = 8, NEW_FOLDER = 16, LOOK = 32, MOVE_IT = 64 };
static int g_what;
static int g_log_hook;

static void clean(wchar_t *text)
{
    int i;
    for (i = 0; text[i]; i++)
        if (text[i] < 32 || text[i] > 126)
            text[i] = L'?';
}

static BOOL CALLBACK child_line(HWND h, LPARAM lp)
{
    HWND dlg = (HWND)lp, p;
    wchar_t cls[64] = L"", text[48] = L"";
    RECT r = {0};
    int depth = 0;
    for (p = GetParent(h); p && p != dlg; p = GetParent(p))
        depth++;
    GetClassNameW(h, cls, 64);
    SendMessageTimeoutW(h, WM_GETTEXT, 47, (LPARAM)text, SMTO_ABORTIFHUNG, 500, NULL);
    clean(text);
    GetWindowRect(h, &r);
    MapWindowPoints(NULL, dlg, (POINT *)&r, 2);
    if (depth < 3 && lstrcmpW(cls, L"SysHeader32"))
        printf("    child depth=%d class=%ls id=%d visible=%d at %ld,%ld %ldx%ld style=%08lx exstyle=%08lx text=\"%ls\"\n", depth, cls, GetDlgCtrlID(h),
               IsWindowVisible(h), r.left, r.top, r.right - r.left, r.bottom - r.top, (unsigned long)GetWindowLongW(h, GWL_STYLE),
               (unsigned long)GetWindowLongW(h, GWL_EXSTYLE), text);
    return TRUE;
}

static void rect_line(const char *what, HWND h)
{
    RECT w = {0}, c = {0};
    MINMAXINFO mm;
    GetWindowRect(h, &w);
    GetClientRect(h, &c);
    memset(&mm, 0, sizeof mm);
    SendMessageTimeoutW(h, WM_GETMINMAXINFO, 0, (LPARAM)&mm, SMTO_ABORTIFHUNG, 500, NULL);
    printf("  %s: window %ld,%ld %ldx%ld client %ldx%ld visible=%d style=%08lx exstyle=%08lx min track %ldx%ld max track %ldx%ld\n", what, w.left, w.top,
           w.right - w.left, w.bottom - w.top, c.right, c.bottom, IsWindowVisible(h), (unsigned long)GetWindowLongW(h, GWL_STYLE),
           (unsigned long)GetWindowLongW(h, GWL_EXSTYLE), mm.ptMinTrackSize.x, mm.ptMinTrackSize.y, mm.ptMaxTrackSize.x, mm.ptMaxTrackSize.y);
}

/* A toolbar's measures and its buttons. */
static void toolbar_lines(const char *what, HWND tb)
{
    LRESULT count, size, padding;
    HIMAGELIST images;
    HWND tips;
    HFONT font;
    LOGFONTW lf;
    SIZE max = {0};
    int i, cx = 0, cy = 0;
    if (!tb) {
        printf("  %s: absent\n", what);
        return;
    }
    count = SendMessageW(tb, TB_BUTTONCOUNT, 0, 0);
    size = SendMessageW(tb, TB_GETBUTTONSIZE, 0, 0);
    padding = SendMessageW(tb, TB_GETPADDING, 0, 0);
    images = (HIMAGELIST)SendMessageW(tb, TB_GETIMAGELIST, 0, 0);
    if (images)
        ImageList_GetIconSize(images, &cx, &cy);
    SendMessageW(tb, TB_GETMAXSIZE, 0, (LPARAM)&max);
    printf("  %s: %ld buttons, button size %dx%d, padding %dx%d, TB_GETSTYLE %08lx, extended style %08lx, rows %ld, max size %ldx%ld, image list %s %dx%d of %d, bitmap size %08lx\n",
           what, (long)count, LOWORD(size), HIWORD(size), LOWORD(padding), HIWORD(padding), (unsigned long)SendMessageW(tb, TB_GETSTYLE, 0, 0),
           (unsigned long)SendMessageW(tb, TB_GETEXTENDEDSTYLE, 0, 0), (long)SendMessageW(tb, TB_GETROWS, 0, 0), max.cx, max.cy, images ? "yes" : "none", cx, cy,
           images ? ImageList_GetImageCount(images) : 0, (unsigned long)SendMessageW(tb, TB_GETBITMAPFLAGS, 0, 0));
    font = (HFONT)SendMessageW(tb, WM_GETFONT, 0, 0);
    memset(&lf, 0, sizeof lf);
    if (font && GetObjectW(font, sizeof lf, &lf))
        printf("  %s: font %ls %ld weight %ld\n", what, lf.lfFaceName, lf.lfHeight, lf.lfWeight);
    else
        printf("  %s: font none\n", what);
    tips = (HWND)SendMessageW(tb, TB_GETTOOLTIPS, 0, 0);
    for (i = 0; i < count && i < 16; i++) {
        TBBUTTON b;
        RECT r = {0};
        wchar_t text[128] = L"", tip[128] = L"";
        memset(&b, 0, sizeof b);
        SendMessageW(tb, TB_GETBUTTON, i, (LPARAM)&b);
        SendMessageW(tb, TB_GETITEMRECT, i, (LPARAM)&r);
        SendMessageW(tb, TB_GETBUTTONTEXTW, b.idCommand, (LPARAM)text);
        clean(text);
        if (tips) {
            TOOLINFOW ti;
            memset(&ti, 0, sizeof ti);
            ti.cbSize = sizeof ti;
            ti.hwnd = tb;
            ti.uId = b.idCommand;
            ti.lpszText = tip;
            SendMessageTimeoutW(tips, TTM_GETTEXTW, 127, (LPARAM)&ti, SMTO_ABORTIFHUNG, 1000, NULL);
            clean(tip);
        }
        printf("    button %d: command %d state %02x style %02x image %d string %ld at %ld,%ld %ldx%ld text=\"%ls\" tip=\"%ls\"\n", i, b.idCommand, b.fsState, b.fsStyle,
               b.iBitmap, (long)b.iString, r.left, r.top, r.right - r.left, r.bottom - r.top, text, tip);
    }
}

/* The folder the dialog shows: its path, and its names from its ID list. */
static void folder_line(const char *what, HWND dlg)
{
    wchar_t path[MAX_PATH] = L"", shown[MAX_PATH] = L"", parsing[MAX_PATH] = L"";
    static BYTE pidl[4096];
    wchar_t *name = NULL;
    LRESULT n = SendMessageW(dlg, CDM_GETFOLDERPATH, MAX_PATH, (LPARAM)path);
    LRESULT m;
    memset(pidl, 0, sizeof pidl);
    m = SendMessageW(dlg, CDM_GETFOLDERIDLIST, sizeof pidl, (LPARAM)pidl);
    if (m > 0 && SUCCEEDED(SHGetNameFromIDList((PCIDLIST_ABSOLUTE)pidl, SIGDN_NORMALDISPLAY, &name)) && name) {
        lstrcpynW(shown, name, MAX_PATH);
        CoTaskMemFree(name);
    }
    name = NULL;
    if (m > 0 && SUCCEEDED(SHGetNameFromIDList((PCIDLIST_ABSOLUTE)pidl, SIGDN_DESKTOPABSOLUTEPARSING, &name)) && name) {
        lstrcpynW(parsing, name, MAX_PATH);
        CoTaskMemFree(name);
    }
    clean(path);
    clean(shown);
    clean(parsing);
    printf("  %s: CDM_GETFOLDERPATH=%ld \"%ls\" CDM_GETFOLDERIDLIST=%ld shown as \"%ls\" parsing name \"%ls\"\n", what, (long)n, path, (long)m, shown, parsing);
}

static void states_line(const char *what, HWND tb)
{
    LRESULT count = SendMessageW(tb, TB_BUTTONCOUNT, 0, 0);
    int i;
    printf("  %s:", what);
    for (i = 0; i < count && i < 16; i++) {
        TBBUTTON b;
        memset(&b, 0, sizeof b);
        SendMessageW(tb, TB_GETBUTTON, i, (LPARAM)&b);
        if (!(b.fsStyle & BTNS_SEP))
            printf(" %d=%02x", b.idCommand, b.fsState);
    }
    printf("\n");
}

static void click(const char *what, HWND dlg, HWND tb, int command)
{
    DWORD_PTR answer = 0;
    char line[96];
    g_log_hook = 1;
    printf("  WM_COMMAND %d (%s) to the dialog:\n", command, what);
    SendMessageTimeoutW(dlg, WM_COMMAND, MAKEWPARAM(command, BN_CLICKED), (LPARAM)tb, SMTO_ABORTIFHUNG, 4000, &answer);
    Sleep(700);
    g_log_hook = 0;
    sprintf(line, "after %d", command);
    folder_line(line, dlg);
}

/* The toolbar right of Look in: its id (0x440, stc1's) is also the
 * hidden Static's that marks its place, which GetDlgItem finds first. */
static HWND bar_of(HWND dlg)
{
    HWND h = NULL;
    while ((h = FindWindowExW(dlg, h, L"ToolbarWindow32", NULL)) != NULL)
        if (GetDlgCtrlID(h) == 0x440)
            return h;
    return NULL;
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

static BOOL CALLBACK look_cb(HWND h, LPARAM lp)
{
    wchar_t cls[64] = L"";
    int *look = (int *)lp;
    GetClassNameW(h, cls, 64);
    if (!lstrcmpW(cls, L"DUIViewWndClassName"))
        *look |= 1;
    if (!lstrcmpW(cls, L"ToolbarWindow32") && GetDlgCtrlID(h) == 0x4A0)
        *look |= 2;
    if (!lstrcmpW(cls, L"ToolbarWindow32") && GetDlgCtrlID(h) == 0x440)
        *look |= 4;
    if (!lstrcmpW(cls, L"ListBox") && GetDlgCtrlID(h) == 0x461)
        *look |= 8;
    if (!lstrcmpW(cls, L"ScrollBar") && (GetWindowLongW(h, GWL_STYLE) & SBS_SIZEGRIP))
        *look |= 16;
    return TRUE;
}

static void look_line(HWND h)
{
    int look = 0;
    EnumChildWindows(h, look_cb, (LPARAM)&look);
    printf("  look: %s%s%s%s%s\n", look & 1 ? "item dialog" : look & 8 ? "old style (lst2 a list box)" : look & 6 ? "Explorer style" : "unknown",
           look & 2 ? ", bar of places" : "", look & 4 ? ", toolbar" : "", look & 16 ? ", size grip" : "", GetDlgItem(h, 0x47C) ? ", cmb13" : "");
}

static struct {
    int x, y, w, h;
} g_move;

static DWORD WINAPI watcher(void *param)
{
    DWORD start = GetTickCount();
    HWND h, found = NULL;
    (void)param;
    while (!g_dlg && GetTickCount() - start < 10000) {
        Sleep(50);
        if (GetTickCount() - start > 2500) {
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
    if (g_what & LOOK)
        look_line(h);
    if (g_what & CHILDREN)
        EnumChildWindows(h, child_line, (LPARAM)h);
    if (g_what & BARS) {
        toolbar_lines("places", GetDlgItem(h, 0x4A0));
        toolbar_lines("toolbar", bar_of(h));
    }
    if (g_what & CLICKS) {
        HWND places = GetDlgItem(h, 0x4A0), tb = bar_of(h);
        LRESULT count = SendMessageW(places, TB_BUTTONCOUNT, 0, 0);
        int i;
        folder_line("first", h);
        states_line("toolbar states", tb);
        for (i = 0; i < count && i < 8; i++) {
            TBBUTTON b;
            memset(&b, 0, sizeof b);
            SendMessageW(places, TB_GETBUTTON, i, (LPARAM)&b);
            click("a place", h, places, b.idCommand);
            states_line("places states", places);
            states_line("toolbar states", tb);
        }
        /* Back to a folder of the disk, then Up twice, then Back. */
        SendMessageW(h, CDM_SETCONTROLTEXT, 0x47C, (LPARAM)L"C:\\fd2345\\a\\deep");
        g_log_hook = 1;
        printf("  File name C:\\fd2345\\a\\deep and IDOK:\n");
        SendMessageTimeoutW(h, WM_COMMAND, MAKEWPARAM(IDOK, BN_CLICKED), (LPARAM)GetDlgItem(h, IDOK), SMTO_ABORTIFHUNG, 4000, NULL);
        Sleep(700);
        g_log_hook = 0;
        folder_line("after it", h);
        states_line("toolbar states", tb);
        count = SendMessageW(tb, TB_BUTTONCOUNT, 0, 0);
        for (i = 0; i < count && i < 8; i++) {
            TBBUTTON b;
            memset(&b, 0, sizeof b);
            SendMessageW(tb, TB_GETBUTTON, i, (LPARAM)&b);
            /* Up is the second button, Back the first. */
            if (i == 1) {
                click("the toolbar's second button", h, tb, b.idCommand);
                states_line("toolbar states", tb);
                click("the toolbar's second button again", h, tb, b.idCommand);
                states_line("toolbar states", tb);
            }
        }
        for (i = 0; i < count && i < 8; i++) {
            TBBUTTON b;
            memset(&b, 0, sizeof b);
            SendMessageW(tb, TB_GETBUTTON, i, (LPARAM)&b);
            if (i == 0) {
                click("the toolbar's first button", h, tb, b.idCommand);
                states_line("toolbar states", tb);
                click("the toolbar's first button again", h, tb, b.idCommand);
                states_line("toolbar states", tb);
            }
        }
    }
    if (g_what & NEW_FOLDER) {
        HWND tb = bar_of(h);
        TBBUTTON b;
        WIN32_FIND_DATAW fd;
        HANDLE find;
        HWND focus;
        GUITHREADINFO gui;
        wchar_t cls[64] = L"";
        memset(&b, 0, sizeof b);
        SendMessageW(tb, TB_GETBUTTON, 2, (LPARAM)&b);
        folder_line("first", h);
        printf("  WM_COMMAND %d (the toolbar's third button) posted to the dialog\n", b.idCommand);
        PostMessageW(h, WM_COMMAND, MAKEWPARAM(b.idCommand, BN_CLICKED), (LPARAM)tb);
        Sleep(1500);
        find = FindFirstFileW(L"C:\\fd2345\\new\\*", &fd);
        if (find != INVALID_HANDLE_VALUE) {
            do {
                if (fd.cFileName[0] != L'.') {
                    clean(fd.cFileName);
                    printf("  in the folder: \"%ls\"%s\n", fd.cFileName, fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY ? " (a folder)" : "");
                }
            } while (FindNextFileW(find, &fd));
            FindClose(find);
        }
        memset(&gui, 0, sizeof gui);
        gui.cbSize = sizeof gui;
        GetGUIThreadInfo(g_main_thread, &gui);
        focus = gui.hwndFocus;
        if (focus)
            GetClassNameW(focus, cls, 64);
        printf("  the focus is in a %ls\n", focus ? cls : L"(none)");
        /* End the rename, if one is on. */
        if (focus)
            PostMessageW(focus, WM_KEYDOWN, VK_ESCAPE, 0);
        Sleep(500);
    }
    if (g_what & SIZE_IT) {
        RECT w;
        GetWindowRect(h, &w);
        SetWindowPos(h, NULL, 0, 0, w.right - w.left + 100, w.bottom - w.top + 50, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        Sleep(500);
        rect_line("sized by 100 x 50", h);
        EnumChildWindows(h, child_line, (LPARAM)h);
        toolbar_lines("places", GetDlgItem(h, 0x4A0));
        SetWindowPos(h, NULL, 0, 0, 100, 100, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        Sleep(400);
        rect_line("sized to 100 x 100", h);
    }
    if (g_what & MOVE_IT) {
        SetWindowPos(h, NULL, g_move.x, g_move.y, g_move.w, g_move.h, SWP_NOZORDER | SWP_NOACTIVATE);
        Sleep(400);
        rect_line("after SetWindowPos", h);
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
    Sleep(300000);
    printf("out of time: ending\n");
    fflush(stdout);
    ExitProcess(9);
}

static void pump(void)
{
    MSG msg;
    while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE)) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

static UINT_PTR CALLBACK hook(HWND h, UINT message, WPARAM wp, LPARAM lp)
{
    if (message == WM_NOTIFY) {
        NMHDR *hdr = (NMHDR *)lp;
        if (hdr->code == CDN_INITDONE)
            g_dlg = GetParent(h);
        if (g_log_hook)
            printf("    the hook: WM_NOTIFY code %d from id %d\n", (int)hdr->code, (int)hdr->idFrom);
    } else if (g_log_hook && (message == WM_COMMAND || message >= WM_USER))
        printf("    the hook: message %04x wParam %08lx\n", message, (unsigned long)wp);
    return 0;
}

static UINT_PTR CALLBACK old_hook(HWND h, UINT message, WPARAM wp, LPARAM lp)
{
    (void)wp;
    (void)lp;
    if (message == WM_INITDIALOG)
        g_dlg = h;
    return 0;
}

/* An empty child dialog, for OFN_ENABLETEMPLATEHANDLE. */
static struct {
    DLGTEMPLATE t;
    WORD menu, cls, title;
} g_template = {{WS_CHILD | WS_CLIPSIBLINGS | DS_3DLOOK | DS_CONTROL, 0, 0, 0, 0, 0, 0}, 0, 0, 0};

static void round_of(const char *name, int save, HWND owner, DWORD flags, DWORD flags_ex, const wchar_t *initial_dir, int what, DWORD struct_size, int null_hook)
{
    OPENFILENAMEW ofn;
    wchar_t file[MAX_PATH] = L"";
    HANDLE thread;
    BOOL chosen;
    printf("round %s: %s, %s, flags %08lx, FlagsEx %08lx, lStructSize %lu%s\n", name, save ? "GetSaveFileNameW" : "GetOpenFileNameW", owner ? "owner" : "no owner",
           (unsigned long)flags, (unsigned long)flags_ex, (unsigned long)struct_size, null_hook ? ", lpfnHook NULL" : "");
    memset(&ofn, 0, sizeof ofn);
    ofn.lStructSize = struct_size;
    ofn.hwndOwner = owner;
    ofn.lpstrFilter = L"Text (*.txt)\0*.txt\0All files (*.*)\0*.*\0";
    ofn.lpstrFile = file;
    ofn.nMaxFile = MAX_PATH;
    ofn.lpstrInitialDir = initial_dir;
    ofn.Flags = flags;
    if (struct_size == sizeof ofn)
        ofn.FlagsEx = flags_ex;
    if (flags & OFN_ENABLEHOOK && !null_hook)
        ofn.lpfnHook = flags & OFN_EXPLORER ? hook : old_hook;
    if (flags & OFN_ENABLETEMPLATEHANDLE)
        ofn.hInstance = (HINSTANCE)&g_template;
    g_dlg = NULL;
    g_what = what;
    ResetEvent(g_done);
    thread = CreateThread(NULL, 0, watcher, NULL, 0, NULL);
    chosen = save ? GetSaveFileNameW(&ofn) : GetOpenFileNameW(&ofn);
    SetEvent(g_done);
    WaitForSingleObject(thread, INFINITE);
    CloseHandle(thread);
    printf("  answer=%d CommDlgExtendedError=%lx\n", chosen, CommDlgExtendedError());
    pump();
    fflush(stdout);
}

static void item_round(const char *name, int save, int what)
{
    IFileDialog *fd = NULL;
    HANDLE thread;
    HRESULT hr;
    COMDLG_FILTERSPEC types[1] = {{L"Text", L"*.txt"}};
    printf("round %s: %s\n", name, save ? "IFileSaveDialog" : "IFileOpenDialog");
    hr = CoCreateInstance(save ? &CLSID_FileSaveDialog : &CLSID_FileOpenDialog, NULL, CLSCTX_INPROC_SERVER, save ? &IID_IFileSaveDialog : &IID_IFileOpenDialog,
                          (void **)&fd);
    if (FAILED(hr)) {
        printf("  CoCreateInstance: %08lx\n", (unsigned long)hr);
        return;
    }
    IFileDialog_SetFileTypes(fd, 1, types);
    g_dlg = NULL;
    g_what = what;
    ResetEvent(g_done);
    thread = CreateThread(NULL, 0, watcher, NULL, 0, NULL);
    hr = IFileDialog_Show(fd, NULL);
    SetEvent(g_done);
    WaitForSingleObject(thread, INFINITE);
    CloseHandle(thread);
    printf("  Show: %08lx\n", (unsigned long)hr);
    IFileDialog_Release(fd);
    pump();
    fflush(stdout);
}

static void move_to(int x, int y, int w, int h)
{
    g_move.x = x;
    g_move.y = y;
    g_move.w = w;
    g_move.h = h;
}

/* ── a ComboBoxEx32 of the program's own ───────────────────────────────── */

static void in_parent(HWND h, HWND top, RECT *r)
{
    GetWindowRect(h, r);
    MapWindowPoints(NULL, top, (POINT *)r, 2);
}

static void cbex_lines(const char *what, HWND top, HWND ex)
{
    HWND combo = (HWND)SendMessageW(ex, CBEM_GETCOMBOCONTROL, 0, 0), edit = (HWND)SendMessageW(ex, CBEM_GETEDITCONTROL, 0, 0);
    HWND first = GetWindow(ex, GW_CHILD), inner = first ? GetWindow(first, GW_CHILD) : NULL;
    wchar_t cls[64] = L"", cls2[64] = L"";
    RECT r = {0}, c = {0}, dropped = {0};
    COMBOBOXINFO info;
    in_parent(ex, top, &r);
    GetClientRect(ex, &c);
    printf("  %s: ComboBoxEx32 id %d at %ld,%ld %ldx%ld client %ldx%ld style %08lx exstyle %08lx, CBEM_GETCOMBOCONTROL %s, CBEM_GETEDITCONTROL %s\n", what, GetDlgCtrlID(ex),
           r.left, r.top, r.right - r.left, r.bottom - r.top, c.right, c.bottom, (unsigned long)GetWindowLongW(ex, GWL_STYLE),
           (unsigned long)GetWindowLongW(ex, GWL_EXSTYLE), !combo ? "none" : combo == first ? "its child" : "another window",
           !edit ? "none" : edit == inner ? "its child's child" : GetParent(edit) == ex ? "its own child" : "another window");
    printf("  %s: GetDlgItem(comboex, id) %s, GetDlgItem(combo, id) %s, next child of the comboex %s, next child of the combo %s\n", what,
           GetDlgItem(ex, GetDlgCtrlID(ex)) == combo && combo ? "the combo" : "not the combo", combo && GetDlgItem(combo, GetDlgCtrlID(ex)) == edit && edit ? "the edit" : "not the edit",
           first && GetWindow(first, GW_HWNDNEXT) ? "yes" : "none", inner && GetWindow(inner, GW_HWNDNEXT) ? "yes" : "none");
    if (combo) {
        GetClassNameW(combo, cls, 64);
        in_parent(combo, ex, &r);
        SendMessageW(combo, CB_GETDROPPEDCONTROLRECT, 0, (LPARAM)&dropped);
        printf("  %s: combo class %ls id %d at %ld,%ld %ldx%ld style %08lx exstyle %08lx field height %ld item height %ld dropped %ldx%ld\n", what, cls, GetDlgCtrlID(combo),
               r.left, r.top, r.right - r.left, r.bottom - r.top, (unsigned long)GetWindowLongW(combo, GWL_STYLE), (unsigned long)GetWindowLongW(combo, GWL_EXSTYLE),
               (long)SendMessageW(combo, CB_GETITEMHEIGHT, (WPARAM)-1, 0), (long)SendMessageW(combo, CB_GETITEMHEIGHT, 0, 0), dropped.right - dropped.left,
               dropped.bottom - dropped.top);
        memset(&info, 0, sizeof info);
        info.cbSize = sizeof info;
        if (GetComboBoxInfo(combo, &info)) {
            cls[0] = 0;
            if (info.hwndList)
                GetClassNameW(info.hwndList, cls, 64);
            printf("  %s: combo info item %ld,%ld %ldx%ld button %ld,%ld %ldx%ld hwndItem %s hwndList %ls id %d\n", what, info.rcItem.left, info.rcItem.top,
                   info.rcItem.right - info.rcItem.left, info.rcItem.bottom - info.rcItem.top, info.rcButton.left, info.rcButton.top,
                   info.rcButton.right - info.rcButton.left, info.rcButton.bottom - info.rcButton.top, !info.hwndItem ? "none" : info.hwndItem == edit ? "the edit" : "another",
                   cls, info.hwndList ? GetDlgCtrlID(info.hwndList) : 0);
        }
    }
    if (edit) {
        GetClassNameW(edit, cls, 64);
        GetClassNameW(GetParent(edit), cls2, 64);
        in_parent(edit, ex, &r);
        printf("  %s: edit class %ls id %d parent %ls at %ld,%ld %ldx%ld style %08lx exstyle %08lx\n", what, cls, GetDlgCtrlID(edit), cls2, r.left, r.top, r.right - r.left,
               r.bottom - r.top, (unsigned long)GetWindowLongW(edit, GWL_STYLE), (unsigned long)GetWindowLongW(edit, GWL_EXSTYLE));
    }
}

static void cbex_round(HWND top, const char *name, DWORD style, int height, HFONT font)
{
    char what[64];
    HWND ex = CreateWindowExW(0, WC_COMBOBOXEXW, L"", WS_CHILD | WS_VISIBLE | style, 10, 10, 246, height, top, (HMENU)(INT_PTR)77, GetModuleHandleW(NULL), NULL);
    printf("round %s: style %08lx, height %d, %s\n", name, (unsigned long)(WS_CHILD | WS_VISIBLE | style), height, font ? "WM_SETFONT MS Shell Dlg -11" : "no font given");
    if (!ex) {
        printf("  no window: %lu\n", GetLastError());
        return;
    }
    cbex_lines("made", top, ex);
    if (font) {
        SendMessageW(ex, WM_SETFONT, (WPARAM)font, TRUE);
        cbex_lines("with the font", top, ex);
    }
    MoveWindow(ex, 10, 10, 296, height, TRUE);
    cbex_lines("50 wider", top, ex);
    SetWindowLongPtrW(ex, GWLP_ID, 99);
    cbex_lines("id 99", top, ex);
    SendMessageW(ex, CB_SETITEMHEIGHT, (WPARAM)-1, 20);
    cbex_lines("CB_SETITEMHEIGHT -1 20", top, ex);
    DestroyWindow(ex);
    fflush(stdout);
}

static void put_file(const wchar_t *path)
{
    HANDLE f = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    DWORD n;
    if (f != INVALID_HANDLE_VALUE) {
        WriteFile(f, "x", 1, &n, NULL);
        CloseHandle(f);
    }
}

int wmain(int argc, wchar_t **argv)
{
    const wchar_t *group = argc > 1 ? argv[1] : L"bars";
    const DWORD hooked = OFN_EXPLORER | OFN_ENABLEHOOK | OFN_HIDEREADONLY;
    const DWORD whole = sizeof(OPENFILENAMEW);
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_USEREX_CLASSES | ICC_BAR_CLASSES | ICC_WIN95_CLASSES};
    setvbuf(stdout, NULL, _IONBF, 0);
    InitCommonControlsEx(&icc);
    CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
    g_done = CreateEventW(NULL, TRUE, FALSE, NULL);
    g_main_thread = GetCurrentThreadId();
    CloseHandle(CreateThread(NULL, 0, give_up, NULL, 0, NULL));
    CreateDirectoryW(L"C:\\fd2345", NULL);
    CreateDirectoryW(L"C:\\fd2345\\a", NULL);
    CreateDirectoryW(L"C:\\fd2345\\a\\deep", NULL);
    CreateDirectoryW(L"C:\\fd2345\\new", NULL);
    put_file(L"C:\\fd2345\\a\\one.txt");
    printf("group %ls: screen %dx%d, DPI %d, pointer %d bytes, sizeof(TBBUTTON) %d\n", group, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN),
           GetDeviceCaps(GetDC(NULL), LOGPIXELSX), (int)sizeof(void *), (int)sizeof(TBBUTTON));

    if (!lstrcmpW(group, L"bars")) {
        round_of("b1 open", 0, NULL, hooked, 0, L"C:\\fd2345\\a", CHILDREN | BARS | CLICKS, whole, 0);
        round_of("b2 open, OFN_EX_NOPLACESBAR", 0, NULL, hooked, OFN_EX_NOPLACESBAR, L"C:\\fd2345\\a", CHILDREN | BARS, whole, 0);
        round_of("b3 open, OFN_ENABLESIZING", 0, NULL, hooked | OFN_ENABLESIZING, 0, L"C:\\fd2345\\a", CHILDREN | SIZE_IT, whole, 0);
        round_of("b4 open, OFN_ENABLESIZING, OFN_EX_NOPLACESBAR", 0, NULL, hooked | OFN_ENABLESIZING, OFN_EX_NOPLACESBAR, L"C:\\fd2345\\a", CHILDREN | SIZE_IT, whole, 0);
        round_of("b5 open with the Read only box, OFN_ENABLESIZING", 0, NULL, OFN_EXPLORER | OFN_ENABLEHOOK | OFN_ENABLESIZING, 0, L"C:\\fd2345\\a", CHILDREN | SIZE_IT,
                 whole, 0);
        round_of("b6 save", 1, NULL, hooked, 0, L"C:\\fd2345\\a", CHILDREN | BARS, whole, 0);
        round_of("b7 open, the short OPENFILENAME", 0, NULL, hooked, 0, L"C:\\fd2345\\a", CHILDREN, OPENFILENAME_SIZE_VERSION_400W, 0);
        round_of("b8 open, OFN_ALLOWMULTISELECT, OFN_SHOWHELP", 0, NULL, hooked | OFN_ALLOWMULTISELECT | OFN_SHOWHELP, 0, L"C:\\fd2345\\a", CHILDREN, whole, 0);
    } else if (!lstrcmpW(group, L"newdir")) {
        round_of("n1 open", 0, NULL, hooked, 0, L"C:\\fd2345\\new", NEW_FOLDER, whole, 0);
    } else if (!lstrcmpW(group, L"look")) {
        round_of("l1 OFN_EXPLORER | OFN_HIDEREADONLY", 0, NULL, OFN_EXPLORER | OFN_HIDEREADONLY, 0, L"C:\\fd2345\\a", LOOK, whole, 0);
        round_of("l2 no flags", 0, NULL, 0, 0, L"C:\\fd2345\\a", LOOK, whole, 0);
        round_of("l3 OFN_EXPLORER", 0, NULL, OFN_EXPLORER, 0, L"C:\\fd2345\\a", LOOK, whole, 0);
        round_of("l4 OFN_EXPLORER | OFN_ENABLESIZING", 0, NULL, OFN_EXPLORER | OFN_ENABLESIZING, 0, L"C:\\fd2345\\a", LOOK, whole, 0);
        round_of("l5 OFN_EXPLORER | OFN_ENABLEHOOK", 0, NULL, OFN_EXPLORER | OFN_ENABLEHOOK, 0, L"C:\\fd2345\\a", LOOK, whole, 1);
        round_of("l6 OFN_ENABLEHOOK", 0, NULL, OFN_ENABLEHOOK, 0, L"C:\\fd2345\\a", LOOK | CHILDREN, whole, 0);
        round_of("l7 OFN_EXPLORER | OFN_ENABLETEMPLATEHANDLE", 0, NULL, OFN_EXPLORER | OFN_ENABLETEMPLATEHANDLE, 0, L"C:\\fd2345\\a", LOOK, whole, 0);
        round_of("l8 OFN_EXPLORER | OFN_SHOWHELP", 0, NULL, OFN_EXPLORER | OFN_SHOWHELP, 0, L"C:\\fd2345\\a", LOOK, whole, 0);
        round_of("l9 OFN_EXPLORER | OFN_ALLOWMULTISELECT", 0, NULL, OFN_EXPLORER | OFN_ALLOWMULTISELECT, 0, L"C:\\fd2345\\a", LOOK, whole, 0);
        round_of("l10 OFN_ALLOWMULTISELECT", 0, NULL, OFN_ALLOWMULTISELECT, 0, L"C:\\fd2345\\a", LOOK, whole, 0);
        round_of("l11 OFN_EXPLORER, OFN_EX_NOPLACESBAR", 0, NULL, OFN_EXPLORER, OFN_EX_NOPLACESBAR, L"C:\\fd2345\\a", LOOK, whole, 0);
        round_of("l12 OFN_EXPLORER, the short OPENFILENAME", 0, NULL, OFN_EXPLORER, 0, L"C:\\fd2345\\a", LOOK, OPENFILENAME_SIZE_VERSION_400W, 0);
        round_of("l13 save, OFN_EXPLORER | OFN_OVERWRITEPROMPT", 1, NULL, OFN_EXPLORER | OFN_OVERWRITEPROMPT, 0, L"C:\\fd2345\\a", LOOK, whole, 0);
        round_of("l14 save, no flags", 1, NULL, 0, 0, L"C:\\fd2345\\a", LOOK, whole, 0);
        round_of("l16 OFN_EXPLORER | OFN_NODEREFERENCELINKS | OFN_NOCHANGEDIR | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_CREATEPROMPT", 0, NULL,
                 OFN_EXPLORER | OFN_NODEREFERENCELINKS | OFN_NOCHANGEDIR | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_CREATEPROMPT, 0, L"C:\\fd2345\\a", LOOK, whole, 0);
    } else if (!lstrcmpW(group, L"keep")) {
        move_to(30, 40, 700, 500);
        round_of("k1 open, moved to 30,40 700x500", 0, NULL, OFN_EXPLORER | OFN_HIDEREADONLY, 0, L"C:\\fd2345\\a", LOOK | MOVE_IT, whole, 0);
        round_of("k2 open after it", 0, NULL, OFN_EXPLORER | OFN_HIDEREADONLY, 0, L"C:\\fd2345\\a", LOOK, whole, 0);
        round_of("k3 save after it", 1, NULL, OFN_EXPLORER | OFN_HIDEREADONLY, 0, L"C:\\fd2345\\a", LOOK, whole, 0);
        item_round("k4 an item dialog after it", 0, LOOK);
        move_to(60, 70, 800, 520);
        item_round("k5 an item dialog moved to 60,70 800x520", 0, LOOK | MOVE_IT);
        round_of("k6 open after it", 0, NULL, OFN_EXPLORER | OFN_HIDEREADONLY, 0, L"C:\\fd2345\\a", LOOK, whole, 0);
        round_of("k7 open with a hook after it", 0, NULL, hooked, 0, L"C:\\fd2345\\a", LOOK, whole, 0);
        round_of("k8 open, no flags, after it", 0, NULL, 0, 0, L"C:\\fd2345\\a", LOOK, whole, 0);
    } else if (!lstrcmpW(group, L"sizes")) {
        const DWORD sizable = hooked | OFN_ENABLESIZING;
        move_to(0, 0, 700, 500);
        round_of("s1 open, OFN_ENABLESIZING, sized to 700x500", 0, NULL, sizable, 0, L"C:\\fd2345\\a", MOVE_IT, whole, 0);
        round_of("s2 open, OFN_ENABLESIZING, after it", 0, NULL, sizable, 0, L"C:\\fd2345\\a", CHILDREN, whole, 0);
        round_of("s3 open, not sizable, after it", 0, NULL, hooked, 0, L"C:\\fd2345\\a", 0, whole, 0);
        round_of("s4 save, OFN_ENABLESIZING, after it", 1, NULL, sizable, 0, L"C:\\fd2345\\a", 0, whole, 0);
        round_of("s5 open with the Read only box, OFN_ENABLESIZING, after it", 0, NULL, OFN_EXPLORER | OFN_ENABLEHOOK | OFN_ENABLESIZING, 0, L"C:\\fd2345\\a", 0, whole,
                 0);
        move_to(20, 30, 600, 430);
        round_of("s6 open, OFN_ENABLESIZING, moved to 20,30 600x430", 0, NULL, sizable, 0, L"C:\\fd2345\\a", MOVE_IT, whole, 0);
        round_of("s7 open, OFN_ENABLESIZING, after it", 0, NULL, sizable, 0, L"C:\\fd2345\\a", 0, whole, 0);
        round_of("s8 open, OFN_ENABLESIZING, OFN_EX_NOPLACESBAR, after it", 0, NULL, sizable, OFN_EX_NOPLACESBAR, L"C:\\fd2345\\a", 0, whole, 0);
    } else if (!lstrcmpW(group, L"sizes-again")) {
        round_of("t1 open, OFN_ENABLESIZING, the program started again", 0, NULL, hooked | OFN_ENABLESIZING, 0, L"C:\\fd2345\\a", 0, whole, 0);
    } else if (!lstrcmpW(group, L"noplaces")) {
        /* A first sizable dialog without the bar of places. */
        round_of("p1 open, OFN_ENABLESIZING, OFN_EX_NOPLACESBAR", 0, NULL, hooked | OFN_ENABLESIZING, OFN_EX_NOPLACESBAR, L"C:\\fd2345\\a", CHILDREN, whole, 0);
        round_of("p2 open, OFN_EX_NOPLACESBAR, no hook", 0, NULL, OFN_EXPLORER | OFN_HIDEREADONLY, OFN_EX_NOPLACESBAR, L"C:\\fd2345\\a", LOOK | CHILDREN, whole, 0);
        round_of("p3 save, OFN_EX_NOPLACESBAR", 1, NULL, hooked, OFN_EX_NOPLACESBAR, L"C:\\fd2345\\a", CHILDREN, whole, 0);
        round_of("p4 open with the Read only box and Help, OFN_EX_NOPLACESBAR", 0, NULL, OFN_EXPLORER | OFN_ENABLEHOOK | OFN_SHOWHELP, OFN_EX_NOPLACESBAR,
                 L"C:\\fd2345\\a", CHILDREN, whole, 0);
        round_of("p5 open with Help, OFN_EX_NOPLACESBAR", 0, NULL, hooked | OFN_SHOWHELP, OFN_EX_NOPLACESBAR, L"C:\\fd2345\\a", CHILDREN, whole, 0);
    } else if (!lstrcmpW(group, L"oldhook")) {
        round_of("o1 OFN_ENABLEHOOK, lpfnHook NULL", 0, NULL, OFN_ENABLEHOOK, 0, L"C:\\fd2345\\a", LOOK, whole, 1);
    } else if (!lstrcmpW(group, L"keep-again")) {
        round_of("a1 open, the program started again", 0, NULL, OFN_EXPLORER | OFN_HIDEREADONLY, 0, L"C:\\fd2345\\a", LOOK, whole, 0);
    } else if (!lstrcmpW(group, L"cbex")) {
        WNDCLASSW wc;
        HWND top;
        HFONT font = CreateFontW(-11, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"MS Shell Dlg");
        memset(&wc, 0, sizeof wc);
        wc.lpfnWndProc = DefWindowProcW;
        wc.hInstance = GetModuleHandleW(NULL);
        wc.lpszClassName = L"fd2345top";
        RegisterClassW(&wc);
        top = CreateWindowExW(0, L"fd2345top", L"", WS_POPUP | WS_VISIBLE, 0, 0, 400, 300, NULL, NULL, wc.hInstance, NULL);
        cbex_round(top, "c1 CBS_DROPDOWN | CBS_AUTOHSCROLL", CBS_DROPDOWN | CBS_AUTOHSCROLL, 241, NULL);
        cbex_round(top, "c2 CBS_DROPDOWN | CBS_AUTOHSCROLL with a font", CBS_DROPDOWN | CBS_AUTOHSCROLL | WS_TABSTOP, 241, font);
        cbex_round(top, "c3 CBS_DROPDOWNLIST with a font", CBS_DROPDOWNLIST, 241, font);
        cbex_round(top, "c4 CBS_SIMPLE with a font", CBS_SIMPLE, 120, font);
        cbex_round(top, "c5 CBS_DROPDOWN, 22 high, with a font", CBS_DROPDOWN, 22, font);
        cbex_round(top, "c6 CBS_DROPDOWN | WS_BORDER | WS_VSCROLL | CBS_SORT with a font", CBS_DROPDOWN | WS_BORDER | WS_VSCROLL | CBS_SORT, 241, font);
        DestroyWindow(top);
    }
    printf("end of group %ls\n", group);
    return 0;
}
