/* What the Explorer-style file dialog (GetOpenFileNameW with a hook) does
 * that filedlg2361.c left open (#2408, #2360):
 *
 *   lookin  Look in's items in every place and folder the dialog walks
 *           through, each with where its picture starts (the dialog asked
 *           to draw the item into a bitmap with WM_DRAWITEM: its indent);
 *           what the hook hears on each step and which folder the dialog
 *           says it shows then; CDM_GETFILEPATH in each place with nothing
 *           and with a name typed; the bytes of each place's item ID list;
 *           Backspace in the folder view; the Date modified column of two
 *           files whose times the probe set.
 *   rename  New Folder renamed to a name that is there: the box that comes
 *           up (its windows, ids, buttons, default button), and what each
 *           answer does to the folders, the list and the focus.
 *   more    Up into folders the dialog has and has not shown before (what
 *           the hook hears in 2.5 s), and Backspace as a key.
 *   kept    the size and place a dialog closes with and the next one comes
 *           up with: Open and Save As, sizable or not, closed with a file
 *           chosen, with an owner, without the bar of places, the short
 *           OPENFILENAME (kept-again: the program started again).
 *
 * Each round shows one dialog; a second thread waits for its window,
 * prints, and closes it.
 *
 *   cl /nologo /W3 /MT filedlg2408.c user32.lib gdi32.lib ole32.lib uuid.lib comdlg32.lib shell32.lib comctl32.lib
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

static HWND volatile g_dlg;
static HANDLE g_done;
static DWORD g_main_thread;
enum { LOOKIN = 1, RENAME = 2, CHILDREN = 4, MOVE_IT = 8, CHOOSE = 16, MORE = 32 };
static int g_what;
static int g_log_hook;
/* What each box of a round is answered with: a button's id, 0 its
 * default button, -1 WM_CLOSE. */
static int g_answers[3];
static int g_move[4];
static const wchar_t *g_typed = L"mine";
static wchar_t g_dir[MAX_PATH];
static wchar_t g_desktop[MAX_PATH], g_desktop_sub[MAX_PATH], g_desktop_inner[MAX_PATH], g_documents_sub[MAX_PATH], g_documents_inner[MAX_PATH];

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
    if (depth < 1 && lstrcmpW(cls, L"SysHeader32"))
        printf("    child class=%ls id=%d visible=%d at %ld,%ld %ldx%ld style=%08lx text=\"%ls\"\n", cls, GetDlgCtrlID(h), IsWindowVisible(h), r.left, r.top,
               r.right - r.left, r.bottom - r.top, (unsigned long)GetWindowLongW(h, GWL_STYLE), text);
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
    printf("  %s: window %ld,%ld %ldx%ld client %ldx%ld style=%08lx min track %ldx%ld\n", what, w.left, w.top, w.right - w.left, w.bottom - w.top, c.right, c.bottom,
           (unsigned long)GetWindowLongW(h, GWL_STYLE), mm.ptMinTrackSize.x, mm.ptMinTrackSize.y);
}

/* The toolbar right of Look in: its id (0x440, stc1's) is also the hidden
 * Static's that marks its place, which GetDlgItem finds first. */
static HWND bar_of(HWND dlg)
{
    HWND h = NULL;
    while ((h = FindWindowExW(dlg, h, L"ToolbarWindow32", NULL)) != NULL)
        if (GetDlgCtrlID(h) == 0x440)
            return h;
    return NULL;
}

static HWND list_of(HWND dlg)
{
    HWND view = GetDlgItem(dlg, 0x461);
    return view ? FindWindowExW(view, NULL, L"SysListView32", NULL) : NULL;
}

static void item_text(HWND lv, int item, int column, wchar_t *text, int size)
{
    LVITEMW it;
    memset(&it, 0, sizeof it);
    it.iSubItem = column;
    it.pszText = text;
    it.cchTextMax = size;
    text[0] = 0;
    SendMessageTimeoutW(lv, LVM_GETITEMTEXTW, item, (LPARAM)&it, SMTO_ABORTIFHUNG, 1000, NULL);
}

static void folder_line(const char *what, HWND dlg)
{
    wchar_t path[MAX_PATH] = L"", shown[MAX_PATH] = L"", parsing[MAX_PATH] = L"";
    static BYTE pidl[4096];
    wchar_t *name = NULL;
    LRESULT n = SendMessageW(dlg, CDM_GETFOLDERPATH, MAX_PATH, (LPARAM)path);
    LRESULT m;
    int i;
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
    /* A place's list is short: its bytes. */
    if (m > 0 && m <= 64) {
        printf("  %s: the item ID list's bytes:", what);
        for (i = 0; i < m; i++)
            printf(" %02x", pidl[i]);
        printf("\n");
    }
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
    g_log_hook = 1;
    printf("  WM_COMMAND %d (%s) to the dialog:\n", command, what);
    SendMessageTimeoutW(dlg, WM_COMMAND, MAKEWPARAM(command, BN_CLICKED), (LPARAM)tb, SMTO_ABORTIFHUNG, 4000, &answer);
    Sleep(g_what & MORE ? 2500 : 900);
    g_log_hook = 0;
}

static void dir_lines(const wchar_t *dir, const char *what)
{
    WIN32_FIND_DATAW fd;
    wchar_t pattern[MAX_PATH];
    HANDLE find;
    wsprintfW(pattern, L"%ls\\*", dir);
    find = FindFirstFileW(pattern, &fd);
    if (find != INVALID_HANDLE_VALUE) {
        do {
            if (fd.cFileName[0] != L'.') {
                clean(fd.cFileName);
                printf("    in %s: \"%ls\"%s\n", what, fd.cFileName, fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY ? " (a folder)" : "");
            }
        } while (FindNextFileW(find, &fd));
        FindClose(find);
    }
}

static HWND focus_line(const char *what, HWND dlg)
{
    GUITHREADINFO gui;
    HWND focus;
    wchar_t cls[64] = L"(none)", parent[64] = L"(none)", text[64] = L"";
    DWORD from = 0, to = 0;
    (void)dlg;
    memset(&gui, 0, sizeof gui);
    gui.cbSize = sizeof gui;
    GetGUIThreadInfo(g_main_thread, &gui);
    focus = gui.hwndFocus;
    if (focus) {
        GetClassNameW(focus, cls, 64);
        if (GetParent(focus))
            GetClassNameW(GetParent(focus), parent, 64);
        SendMessageTimeoutW(focus, WM_GETTEXT, 63, (LPARAM)text, SMTO_ABORTIFHUNG, 500, NULL);
        clean(text);
        if (!lstrcmpW(cls, L"Edit"))
            SendMessageTimeoutW(focus, EM_GETSEL, (WPARAM)&from, (LPARAM)&to, SMTO_ABORTIFHUNG, 500, NULL);
    }
    printf("  %s: the focus is in a %ls (parent %ls, id %d, style %08lx) text \"%ls\" selection %lu..%lu\n", what, cls, parent, focus ? GetDlgCtrlID(focus) : 0,
           focus ? (unsigned long)GetWindowLongW(focus, GWL_STYLE) : 0, text, (unsigned long)from, (unsigned long)to);
    return focus;
}

static void list_lines(const char *what, HWND dlg)
{
    HWND lv = list_of(dlg);
    int count = lv ? (int)SendMessageW(lv, LVM_GETITEMCOUNT, 0, 0) : 0, i;
    wchar_t spec[128] = L"";
    SendMessageW(dlg, CDM_GETSPEC, 127, (LPARAM)spec);
    clean(spec);
    printf("  %s: %d items in the list, File name \"%ls\"\n", what, count, spec);
    for (i = 0; i < count && i < 20; i++) {
        wchar_t text[64];
        item_text(lv, i, 0, text, 47);
        clean(text);
        printf("    item %d: \"%ls\" state %04lx\n", i, text, (unsigned long)SendMessageW(lv, LVM_GETITEMSTATE, i, LVIS_SELECTED | LVIS_FOCUSED));
    }
}

/* ── Look in ───────────────────────────────────────────────────────────── */

/* The first column of `r` in `dc` that is not all of the colour the
 * row's last column has (-1: none). */
static int left_of(HDC dc, const RECT *r)
{
    int x, y;
    for (x = r->left; x < r->right - 1 && x < r->left + 260; x++)
        for (y = r->top; y < r->bottom; y++)
            if (GetPixel(dc, x, y) != GetPixel(dc, r->right - 1, y))
                return x - r->left;
    return -1;
}

/* Look in is an owner-drawn combo box: the dialog draws its items. Ask
 * it to draw `item` into a bitmap; where the drawing starts. */
static int drawn_left(HWND dlg, HWND look, int item)
{
    HDC screen = GetDC(NULL), dc = CreateCompatibleDC(screen);
    HBITMAP bmp = CreateCompatibleBitmap(screen, 300, 48);
    HGDIOBJ old = SelectObject(dc, bmp);
    HBRUSH brush = CreateSolidBrush(RGB(255, 0, 255));
    DRAWITEMSTRUCT dis;
    RECT r = {0, 0, 300, 0};
    DWORD_PTR answer = 0;
    int left;
    r.bottom = (int)SendMessageW(look, CB_GETITEMHEIGHT, 0, 0);
    if (r.bottom <= 0 || r.bottom > 48)
        r.bottom = 16;
    FillRect(dc, &r, brush);
    DeleteObject(brush);
    memset(&dis, 0, sizeof dis);
    dis.CtlType = ODT_COMBOBOX;
    dis.CtlID = 0x471;
    dis.itemID = item;
    dis.itemAction = ODA_DRAWENTIRE;
    dis.hwndItem = look;
    dis.hDC = dc;
    dis.rcItem = r;
    dis.itemData = SendMessageW(look, CB_GETITEMDATA, item, 0);
    SendMessageTimeoutW(dlg, WM_DRAWITEM, 0x471, (LPARAM)&dis, SMTO_ABORTIFHUNG, 2000, &answer);
    GdiFlush();
    left = left_of(dc, &r);
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    ReleaseDC(NULL, screen);
    return left;
}

static void look_lines(const char *what, HWND dlg)
{
    HWND look = GetDlgItem(dlg, 0x471);
    wchar_t text[64] = L"";
    int count, i, selected;
    SendMessageTimeoutW(look, WM_GETTEXT, 63, (LPARAM)text, SMTO_ABORTIFHUNG, 500, NULL);
    clean(text);
    count = (int)SendMessageW(look, CB_GETCOUNT, 0, 0);
    selected = (int)SendMessageW(look, CB_GETCURSEL, 0, 0);
    printf("  %s: Look in \"%ls\", item %d of %d\n", what, text, selected, count);
    for (i = 0; i < count && i < 24; i++) {
        wchar_t item[128] = L"";
        if (SendMessageW(look, CB_GETLBTEXTLEN, i, 0) < 120)
            SendMessageW(look, CB_GETLBTEXT, i, (LPARAM)item);
        clean(item);
        printf("    Look in %d: \"%ls\" drawn from %d\n", i, item, drawn_left(dlg, look, i));
    }
}

static void place_lines(const char *what, HWND dlg)
{
    folder_line(what, dlg);
    look_lines(what, dlg);
    list_lines(what, dlg);
    states_line("places states", GetDlgItem(dlg, 0x4A0));
    states_line("toolbar states", bar_of(dlg));
}

/* CDM_GETFILEPATH with nothing typed and with a name typed. */
static void path_lines(const char *what, HWND h)
{
    wchar_t path[MAX_PATH] = L"";
    LRESULT n;
    SendMessageW(h, CDM_SETCONTROLTEXT, 0x47C, (LPARAM)L"");
    n = SendMessageW(h, CDM_GETFILEPATH, MAX_PATH, (LPARAM)path);
    clean(path);
    printf("  %s, nothing typed: CDM_GETFILEPATH=%ld \"%ls\"", what, (long)n, path);
    path[0] = 0;
    n = SendMessageW(h, CDM_GETSPEC, MAX_PATH, (LPARAM)path);
    clean(path);
    printf(" CDM_GETSPEC=%ld \"%ls\"\n", (long)n, path);
    SendMessageW(h, CDM_SETCONTROLTEXT, 0x47C, (LPARAM)L"x.txt");
    path[0] = 0;
    n = SendMessageW(h, CDM_GETFILEPATH, MAX_PATH, (LPARAM)path);
    clean(path);
    printf("  %s, x.txt typed: CDM_GETFILEPATH=%ld \"%ls\"", what, (long)n, path);
    path[0] = 0;
    n = SendMessageW(h, CDM_GETSPEC, MAX_PATH, (LPARAM)path);
    clean(path);
    printf(" CDM_GETSPEC=%ld \"%ls\"\n", (long)n, path);
    SendMessageW(h, CDM_SETCONTROLTEXT, 0x47C, (LPARAM)L"");
}

static void ups(HWND h)
{
    HWND tb = bar_of(h);
    int n;
    for (n = 0; n < 9; n++) {
        if (!(SendMessageW(tb, TB_GETSTATE, 40961, 0) & TBSTATE_ENABLED)) {
            printf("  Up is greyed\n");
            return;
        }
        click("Up", h, tb, 40961);
        place_lines("after Up", h);
    }
}

static void go_to(HWND h, const wchar_t *path)
{
    wchar_t shown[MAX_PATH];
    lstrcpynW(shown, path, MAX_PATH);
    clean(shown);
    SendMessageW(h, CDM_SETCONTROLTEXT, 0x47C, (LPARAM)path);
    g_log_hook = 1;
    printf("  File name %ls and IDOK:\n", shown);
    SendMessageTimeoutW(h, WM_COMMAND, MAKEWPARAM(IDOK, BN_CLICKED), (LPARAM)GetDlgItem(h, IDOK), SMTO_ABORTIFHUNG, 4000, NULL);
    Sleep(900);
    g_log_hook = 0;
    place_lines("after it", h);
}

/* The Date modified column of the files whose times the probe set. */
static void date_lines(HWND h)
{
    HWND lv = list_of(h);
    int count = lv ? (int)SendMessageW(lv, LVM_GETITEMCOUNT, 0, 0) : 0, i, k;
    wchar_t format[80] = L"";
    GetLocaleInfoW(LOCALE_USER_DEFAULT, LOCALE_SSHORTDATE, format, 79);
    clean(format);
    printf("  the user's short date \"%ls\"", format);
    format[0] = 0;
    GetLocaleInfoW(LOCALE_USER_DEFAULT, LOCALE_SSHORTTIME, format, 79);
    clean(format);
    printf(" short time \"%ls\"", format);
    format[0] = 0;
    GetLocaleInfoW(LOCALE_USER_DEFAULT, LOCALE_STIMEFORMAT, format, 79);
    clean(format);
    printf(" time \"%ls\"\n", format);
    for (i = 0; i < count && i < 8; i++) {
        wchar_t name[64], date[64], shown[64];
        item_text(lv, i, 0, name, 47);
        item_text(lv, i, 1, date, 63);
        clean(name);
        lstrcpynW(shown, date, 64);
        clean(shown);
        printf("    date of item %d \"%ls\": \"%ls\", units", i, name, shown);
        for (k = 0; date[k]; k++)
            printf(" %04x", date[k]);
        printf("\n");
    }
}

static void lookin_round(HWND h)
{
    static const int commands[4] = {41060, 41062, 41063, 41064};
    HWND places = GetDlgItem(h, 0x4A0), look = GetDlgItem(h, 0x471), lv;
    int i;
    printf("  Look in: style %08lx, item height %ld\n", (unsigned long)GetWindowLongW(look, GWL_STYLE), (long)SendMessageW(look, CB_GETITEMHEIGHT, 0, 0));
    place_lines("first", h);
    date_lines(h);
    for (i = 0; i < 4; i++) {
        click("a place", h, places, commands[i]);
        place_lines("after the place", h);
        path_lines("in the place", h);
        ups(h);
        go_to(h, L"C:\\fd2408\\a");
    }
    click("the Desktop place", h, places, 41061);
    place_lines("after the place", h);
    path_lines("in the place", h);
    go_to(h, L"C:\\");
    ups(h);
    go_to(h, g_desktop_inner);
    ups(h);
    go_to(h, g_desktop);
    click("Up", h, bar_of(h), 40961);
    place_lines("after Up", h);
    go_to(h, g_documents_sub);
    click("Up", h, bar_of(h), 40961);
    place_lines("after Up", h);
    click("Up", h, bar_of(h), 40961);
    place_lines("after Up", h);
    go_to(h, L"C:\\fd2408\\a\\deep");
    lv = list_of(h);
    g_log_hook = 1;
    printf("  Backspace (WM_KEYDOWN) posted to the list view:\n");
    PostMessageW(lv, WM_KEYDOWN, VK_BACK, 0);
    Sleep(1200);
    g_log_hook = 0;
    place_lines("after Backspace", h);
    click("Back", h, bar_of(h), 40971);
    place_lines("after Back", h);
}

/* ── New Folder renamed to a name that is there ────────────────────────── */

struct box_find {
    HWND dlg, found;
};

static BOOL CALLBACK box_cb(HWND h, LPARAM lp)
{
    struct box_find *find = (struct box_find *)lp;
    if (IsWindowVisible(h) && h != find->dlg && GetWindow(h, GW_OWNER) != NULL) {
        find->found = h;
        return FALSE;
    }
    return TRUE;
}

static HWND box_window(HWND dlg, DWORD wait)
{
    DWORD start = GetTickCount();
    struct box_find find;
    find.dlg = dlg;
    find.found = NULL;
    while (!find.found && GetTickCount() - start < wait) {
        EnumThreadWindows(g_main_thread, box_cb, (LPARAM)&find);
        if (!find.found)
            Sleep(50);
    }
    return find.found;
}

static BOOL CALLBACK box_child(HWND h, LPARAM lp)
{
    wchar_t cls[64] = L"", text[400] = L"";
    RECT r = {0};
    HWND box = (HWND)lp;
    DWORD style = (DWORD)GetWindowLongW(h, GWL_STYLE);
    GetClassNameW(h, cls, 64);
    SendMessageTimeoutW(h, WM_GETTEXT, 399, (LPARAM)text, SMTO_ABORTIFHUNG, 500, NULL);
    GetWindowRect(h, &r);
    MapWindowPoints(NULL, box, (POINT *)&r, 2);
    printf("    box child class=%ls id=%d visible=%d at %ld,%ld %ldx%ld style=%08lx text of %d characters", cls, GetDlgCtrlID(h), IsWindowVisible(h), r.left, r.top,
           r.right - r.left, r.bottom - r.top, (unsigned long)style, lstrlenW(text));
    clean(text);
    if (!lstrcmpW(cls, L"Static") && (style & SS_TYPEMASK) == SS_ICON) {
        HICON icon = (HICON)SendMessageW(h, STM_GETICON, 0, 0);
        printf(" icon %s\n", !icon                                     ? "none"
                             : icon == LoadIconW(NULL, IDI_WARNING)     ? "the warning sign"
                             : icon == LoadIconW(NULL, IDI_QUESTION)    ? "the question mark"
                             : icon == LoadIconW(NULL, IDI_ERROR)       ? "the error sign"
                             : icon == LoadIconW(NULL, IDI_INFORMATION) ? "the information sign"
                                                                        : "another");
    } else
        printf(" \"%ls\"\n", text);
    return TRUE;
}

static void box_lines(HWND box, HWND dlg)
{
    wchar_t cls[64] = L"", caption[128] = L"";
    RECT w = {0}, d = {0};
    LRESULT def = SendMessageW(box, DM_GETDEFID, 0, 0);
    GetClassNameW(box, cls, 64);
    GetWindowTextW(box, caption, 127);
    clean(caption);
    GetWindowRect(box, &w);
    GetWindowRect(dlg, &d);
    printf("  a box: class %ls caption \"%ls\" %ldx%ld at %ld,%ld from the dialog's corner, style=%08lx, its owner is %s, DM_GETDEFID %04lx id %d\n", cls, caption,
           w.right - w.left, w.bottom - w.top, w.left - d.left, w.top - d.top, (unsigned long)GetWindowLongW(box, GWL_STYLE),
           GetWindow(box, GW_OWNER) == dlg ? "the dialog" : "another window", (unsigned long)HIWORD(def), (int)LOWORD(def));
    EnumChildWindows(box, box_child, (LPARAM)box);
}

static void rename_round(HWND h)
{
    HWND tb = bar_of(h), focus, box;
    wchar_t inner[MAX_PATH], shown[64];
    DWORD start;
    int n;
    wsprintfW(inner, L"%ls\\mine", g_dir);
    list_lines("first", h);
    g_log_hook = 1;
    printf("  WM_COMMAND 40962 (New Folder) posted to the dialog:\n");
    PostMessageW(h, WM_COMMAND, MAKEWPARAM(40962, BN_CLICKED), (LPARAM)tb);
    Sleep(1800);
    focus = focus_line("after it", h);
    if (!focus) {
        g_log_hook = 0;
        return;
    }
    lstrcpynW(shown, g_typed, 64);
    clean(shown);
    printf("  \"%ls\" typed in it and Enter:\n", shown);
    SendMessageTimeoutW(focus, WM_SETTEXT, 0, (LPARAM)g_typed, SMTO_ABORTIFHUNG, 1000, NULL);
    PostMessageW(focus, WM_KEYDOWN, VK_RETURN, 0);
    for (n = 0; n < 3; n++) {
        int id = g_answers[n];
        box = box_window(h, 2500);
        if (!box) {
            printf("  no box in 2.5 s\n");
            break;
        }
        Sleep(400);
        box_lines(box, h);
        focus_line("with the box up", h);
        dir_lines(g_dir, "the folder");
        list_lines("with the box up", h);
        if (id == 0)
            id = LOWORD(SendMessageW(box, DM_GETDEFID, 0, 0));
        if (id < 0) {
            printf("  WM_CLOSE posted to the box:\n");
            PostMessageW(box, WM_CLOSE, 0, 0);
        } else {
            printf("  the box's button %d pressed (WM_COMMAND posted to it):\n", id);
            PostMessageW(box, WM_COMMAND, MAKEWPARAM(id, BN_CLICKED), (LPARAM)GetDlgItem(box, id));
        }
        start = GetTickCount();
        while (IsWindow(box) && IsWindowVisible(box) && GetTickCount() - start < 3000)
            Sleep(50);
        printf("  the box is %s\n", IsWindow(box) && IsWindowVisible(box) ? "still up" : "gone");
        Sleep(1200);
    }
    g_log_hook = 0;
    printf("  the dialog is %s\n", IsWindow(h) && IsWindowVisible(h) ? "still up" : "gone");
    dir_lines(g_dir, "the folder");
    dir_lines(inner, "mine");
    focus = focus_line("after that", h);
    list_lines("after that", h);
    folder_line("after that", h);
    /* Still typing: let go of it. */
    if (focus) {
        wchar_t cls[64] = L"";
        GetClassNameW(focus, cls, 64);
        if (!lstrcmpW(cls, L"Edit") && GetParent(focus) == list_of(h)) {
            g_log_hook = 1;
            printf("  Escape in the Edit:\n");
            PostMessageW(focus, WM_KEYDOWN, VK_ESCAPE, 0);
            Sleep(1200);
            g_log_hook = 0;
            dir_lines(g_dir, "the folder");
            focus_line("after Escape", h);
            list_lines("after Escape", h);
        }
    }
}

/* ── what the first run left open ──────────────────────────────────────── */

/* Up into folders the dialog has not shown yet and into ones it has
 * (the hook listened to for 2.5 s each), and Backspace as a key. */
static void more_round(HWND h)
{
    HWND tb = bar_of(h), lv;
    DWORD me = GetCurrentThreadId();
    int n;
    go_to(h, L"C:\\fd2408\\b\\c\\d");
    for (n = 0; n < 4; n++) {
        click("Up", h, tb, 40961);
        folder_line("after Up", h);
    }
    go_to(h, L"C:\\fd2408\\b\\c\\d");
    for (n = 0; n < 2; n++) {
        click("Up", h, tb, 40961);
        folder_line("after Up", h);
    }
    go_to(h, g_documents_inner);
    for (n = 0; n < 3; n++) {
        click("Up", h, tb, 40961);
        folder_line("after Up", h);
    }
    go_to(h, g_desktop_inner);
    for (n = 0; n < 3; n++) {
        click("Up", h, tb, 40961);
        folder_line("after Up", h);
    }
    go_to(h, g_desktop_inner);
    for (n = 0; n < 2; n++) {
        click("Up", h, tb, 40961);
        folder_line("after Up", h);
    }
    go_to(h, L"C:\\fd2408\\a\\deep");
    lv = list_of(h);
    AttachThreadInput(me, g_main_thread, TRUE);
    SetForegroundWindow(h);
    SetFocus(lv);
    AttachThreadInput(me, g_main_thread, FALSE);
    Sleep(400);
    focus_line("before Backspace", h);
    printf("  the foreground window is %s\n", GetForegroundWindow() == h ? "the dialog" : "another window");
    g_log_hook = 1;
    printf("  Backspace pressed and let go (keybd_event):\n");
    keybd_event(VK_BACK, 0, 0, 0);
    keybd_event(VK_BACK, 0, KEYEVENTF_KEYUP, 0);
    Sleep(2000);
    g_log_hook = 0;
    folder_line("after Backspace", h);
    list_lines("after Backspace", h);
    lv = list_of(h);
    g_log_hook = 1;
    printf("  WM_KEYDOWN and WM_KEYUP of Backspace posted to the list view:\n");
    PostMessageW(lv, WM_KEYDOWN, VK_BACK, 0x000E0001);
    PostMessageW(lv, WM_KEYUP, VK_BACK, 0xC00E0001);
    Sleep(2000);
    g_log_hook = 0;
    folder_line("after it", h);
}

/* ── the rounds ────────────────────────────────────────────────────────── */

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
    if (g_what & CHILDREN)
        EnumChildWindows(h, child_line, (LPARAM)h);
    if (g_what & LOOKIN)
        lookin_round(h);
    if (g_what & RENAME)
        rename_round(h);
    if (g_what & MORE)
        more_round(h);
    if (g_what & MOVE_IT) {
        SetWindowPos(h, NULL, g_move[0], g_move[1], g_move[2], g_move[3], SWP_NOZORDER | SWP_NOACTIVATE);
        Sleep(500);
        rect_line("moved", h);
    }
    if (g_what & CHOOSE) {
        printf("  File name C:\\fd2408\\a\\one.txt and IDOK\n");
        SendMessageW(h, CDM_SETCONTROLTEXT, 0x47C, (LPARAM)L"C:\\fd2408\\a\\one.txt");
        PostMessageW(h, WM_COMMAND, MAKEWPARAM(IDOK, BN_CLICKED), (LPARAM)GetDlgItem(h, IDOK));
    } else
        PostMessageW(h, WM_CLOSE, 0, 0);
    if (WaitForSingleObject(g_done, 4000) != WAIT_OBJECT_0) {
        printf("  it did not close: WM_COMMAND IDCANCEL\n");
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
    Sleep(480000);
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
        if (g_log_hook) {
            wchar_t path[MAX_PATH] = L"", spec[128] = L"";
            LRESULT n = SendMessageW(GetParent(h), CDM_GETFOLDERPATH, MAX_PATH, (LPARAM)path);
            SendMessageW(GetParent(h), CDM_GETSPEC, 127, (LPARAM)spec);
            clean(path);
            clean(spec);
            printf("    the hook: WM_NOTIFY code %d, CDM_GETFOLDERPATH=%ld \"%ls\", File name \"%ls\"\n", (int)hdr->code, (long)n, path, spec);
        }
    } else if (g_log_hook && (message == WM_COMMAND || message >= WM_USER))
        printf("    the hook: message %04x wParam %08lx\n", message, (unsigned long)wp);
    return 0;
}

static void round_of(const char *name, int save, HWND owner, DWORD flags, DWORD flags_ex, const wchar_t *initial_dir, int what, DWORD struct_size)
{
    OPENFILENAMEW ofn;
    wchar_t file[MAX_PATH] = L"";
    HANDLE thread;
    BOOL chosen;
    printf("round %s: %s, flags %08lx, FlagsEx %08lx, lStructSize %lu", name, save ? "GetSaveFileNameW" : "GetOpenFileNameW", (unsigned long)flags,
           (unsigned long)flags_ex, (unsigned long)struct_size);
    if (owner) {
        RECT w = {0};
        POINT corner = {0, 0};
        GetWindowRect(owner, &w);
        ClientToScreen(owner, &corner);
        printf(", an owner at %ld,%ld %ldx%ld whose client area is at %ld,%ld\n", w.left, w.top, w.right - w.left, w.bottom - w.top, corner.x, corner.y);
    } else
        printf(", no owner\n");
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
    if (flags & OFN_ENABLEHOOK)
        ofn.lpfnHook = hook;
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

static void move_to(int x, int y, int w, int h)
{
    g_move[0] = x;
    g_move[1] = y;
    g_move[2] = w;
    g_move[3] = h;
}

static void put_file(const wchar_t *path, int size, int year, int month, int day, int hour, int minute)
{
    HANDLE f = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    static char bytes[4096];
    DWORD n;
    if (f != INVALID_HANDLE_VALUE) {
        memset(bytes, 'x', sizeof bytes);
        WriteFile(f, bytes, size, &n, NULL);
        if (year) {
            SYSTEMTIME local, utc;
            FILETIME ft;
            memset(&local, 0, sizeof local);
            local.wYear = (WORD)year;
            local.wMonth = (WORD)month;
            local.wDay = (WORD)day;
            local.wHour = (WORD)hour;
            local.wMinute = (WORD)minute;
            local.wSecond = 9;
            if (TzSpecificLocalTimeToSystemTime(NULL, &local, &utc) && SystemTimeToFileTime(&utc, &ft))
                SetFileTime(f, NULL, NULL, &ft);
        }
        CloseHandle(f);
    }
}

/* A folder for a round of group rename: "mine" (holding a file) and a
 * file are there already. */
static void rename_folder(const wchar_t *name)
{
    wchar_t path[MAX_PATH];
    wsprintfW(g_dir, L"C:\\fd2408\\%ls", name);
    CreateDirectoryW(g_dir, NULL);
    wsprintfW(path, L"%ls\\mine", g_dir);
    CreateDirectoryW(path, NULL);
    wsprintfW(path, L"%ls\\mine\\inner.txt", g_dir);
    put_file(path, 1, 0, 0, 0, 0, 0);
    wsprintfW(path, L"%ls\\taken.txt", g_dir);
    put_file(path, 1, 0, 0, 0, 0, 0);
}

int wmain(int argc, wchar_t **argv)
{
    const wchar_t *group = argc > 1 ? argv[1] : L"lookin";
    const DWORD hooked = OFN_EXPLORER | OFN_ENABLEHOOK | OFN_HIDEREADONLY;
    const DWORD sizable = hooked | OFN_ENABLESIZING;
    const DWORD whole = sizeof(OPENFILENAMEW);
    const DWORD shorter = OPENFILENAME_SIZE_VERSION_400W;
    const wchar_t *a = L"C:\\fd2408\\a";
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_USEREX_CLASSES | ICC_BAR_CLASSES | ICC_WIN95_CLASSES};
    wchar_t documents[MAX_PATH] = L"";
    TIME_ZONE_INFORMATION zone;
    setvbuf(stdout, NULL, _IONBF, 0);
    InitCommonControlsEx(&icc);
    CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
    g_done = CreateEventW(NULL, TRUE, FALSE, NULL);
    g_main_thread = GetCurrentThreadId();
    CloseHandle(CreateThread(NULL, 0, give_up, NULL, 0, NULL));
    CreateDirectoryW(L"C:\\fd2408", NULL);
    CreateDirectoryW(a, NULL);
    CreateDirectoryW(L"C:\\fd2408\\a\\deep", NULL);
    CreateDirectoryW(L"C:\\fd2408\\a\\other", NULL);
    put_file(L"C:\\fd2408\\a\\one.txt", 1, 2024, 3, 5, 14, 7);
    put_file(L"C:\\fd2408\\a\\two.txt", 10, 2023, 11, 30, 9, 5);
    put_file(L"C:\\fd2408\\a\\noon.txt", 10, 2025, 1, 2, 12, 0);
    put_file(L"C:\\fd2408\\a\\night.txt", 10, 2025, 12, 31, 0, 30);
    SHGetFolderPathW(NULL, CSIDL_DESKTOPDIRECTORY, NULL, 0, g_desktop);
    wsprintfW(g_desktop_sub, L"%ls\\fd2408sub", g_desktop);
    CreateDirectoryW(g_desktop_sub, NULL);
    wsprintfW(g_desktop_inner, L"%ls\\inner", g_desktop_sub);
    CreateDirectoryW(g_desktop_inner, NULL);
    SHGetFolderPathW(NULL, CSIDL_PERSONAL, NULL, 0, documents);
    wsprintfW(g_documents_sub, L"%ls\\fd2408doc", documents);
    CreateDirectoryW(g_documents_sub, NULL);
    wsprintfW(g_documents_inner, L"%ls\\x", g_documents_sub);
    CreateDirectoryW(g_documents_inner, NULL);
    CreateDirectoryW(L"C:\\fd2408\\b", NULL);
    CreateDirectoryW(L"C:\\fd2408\\b\\c", NULL);
    CreateDirectoryW(L"C:\\fd2408\\b\\c\\d", NULL);
    memset(&zone, 0, sizeof zone);
    GetTimeZoneInformation(&zone);
    printf("group %ls: screen %dx%d, DPI %d, pointer %d bytes, time zone bias %ld minutes\n", group, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN),
           GetDeviceCaps(GetDC(NULL), LOGPIXELSX), (int)sizeof(void *), (long)zone.Bias);

    if (!lstrcmpW(group, L"lookin")) {
        round_of("l1 open", 0, NULL, hooked, 0, a, LOOKIN, whole);
    } else if (!lstrcmpW(group, L"rename")) {
        rename_folder(L"r1");
        g_answers[0] = g_answers[1] = g_answers[2] = IDYES;
        round_of("r1 a folder's name, Yes", 0, NULL, hooked, 0, g_dir, RENAME, whole);
        rename_folder(L"r2");
        g_answers[0] = g_answers[1] = g_answers[2] = IDCANCEL;
        round_of("r2 a folder's name, No", 0, NULL, hooked, 0, g_dir, RENAME, whole);
        rename_folder(L"r3");
        g_answers[0] = g_answers[1] = g_answers[2] = -1;
        round_of("r3 a folder's name, the box closed", 0, NULL, hooked, 0, g_dir, RENAME, whole);
        rename_folder(L"r4");
        g_answers[0] = 0;
        g_answers[1] = g_answers[2] = IDCANCEL;
        g_typed = L"taken.txt";
        round_of("r4 a file's name, the box's default button, then its other one", 0, NULL, hooked, 0, g_dir, RENAME, whole);
        rename_folder(L"r5");
        g_typed = L"MINE";
        g_answers[0] = g_answers[1] = g_answers[2] = IDYES;
        round_of("r5 a folder's name in other case, Yes", 0, NULL, hooked, 0, g_dir, RENAME, whole);
        rename_folder(L"r6");
        g_typed = L"a?b";
        g_answers[0] = g_answers[1] = g_answers[2] = 0;
        round_of("r6 a name with a character no name has", 0, NULL, hooked, 0, g_dir, RENAME, whole);
    } else if (!lstrcmpW(group, L"more")) {
        round_of("m1 open", 0, NULL, hooked, 0, a, MORE, whole);
    } else if (!lstrcmpW(group, L"kept")) {
        HWND owner;
        round_of("k0 open, OFN_ENABLESIZING, the first", 0, NULL, sizable, 0, a, CHILDREN, whole);
        move_to(40, 50, 640, 460);
        round_of("k1 open, OFN_ENABLESIZING, moved to 40,50 640x460", 0, NULL, sizable, 0, a, MOVE_IT, whole);
        round_of("k2 save, OFN_ENABLESIZING, after it", 1, NULL, sizable, 0, a, CHILDREN, whole);
        round_of("k3 open, not sizable, after it", 0, NULL, hooked, 0, a, 0, whole);
        round_of("k4 open, OFN_ENABLESIZING, after it", 0, NULL, sizable, 0, a, 0, whole);
        round_of("k5 open, OFN_ENABLESIZING, moved to 40,50 640x460, a file chosen", 0, NULL, sizable, 0, a, MOVE_IT | CHOOSE, whole);
        round_of("k6 open, OFN_ENABLESIZING, after it", 0, NULL, sizable, 0, a, 0, whole);
        move_to(100, 120, 571, 424);
        round_of("k7 open, not sizable, moved to 100,120", 0, NULL, hooked, 0, a, MOVE_IT, whole);
        round_of("k8 open, OFN_ENABLESIZING, after it", 0, NULL, sizable, 0, a, 0, whole);
        round_of("k9 open, not sizable, after it", 0, NULL, hooked, 0, a, 0, whole);
        move_to(40, 50, 640, 460);
        round_of("k10 save, OFN_ENABLESIZING, moved to 40,50 640x460", 1, NULL, sizable, 0, a, MOVE_IT, whole);
        round_of("k11 open, OFN_ENABLESIZING, after it", 0, NULL, sizable, 0, a, 0, whole);
        owner = CreateWindowExW(0, L"Static", L"fd2408 owner", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 200, 100, 400, 300, NULL, NULL, GetModuleHandleW(NULL), NULL);
        pump();
        round_of("k12 open, OFN_ENABLESIZING, with an owner, after it", 0, owner, sizable, 0, a, 0, whole);
        move_to(300, 200, 620, 440);
        round_of("k13 open, OFN_ENABLESIZING, with an owner, moved to 300,200 620x440", 0, owner, sizable, 0, a, MOVE_IT, whole);
        round_of("k14 open, OFN_ENABLESIZING, with the owner, after it", 0, owner, sizable, 0, a, 0, whole);
        round_of("k15 open, OFN_ENABLESIZING, no owner, after it", 0, NULL, sizable, 0, a, 0, whole);
        SetWindowPos(owner, NULL, 250, 150, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        pump();
        round_of("k16 open, OFN_ENABLESIZING, the owner moved to 250,150, after it", 0, owner, sizable, 0, a, 0, whole);
        round_of("k17 open, not sizable, with the owner, after it", 0, owner, hooked, 0, a, 0, whole);
        DestroyWindow(owner);
        pump();
        round_of("k18 open, OFN_ENABLESIZING, OFN_EX_NOPLACESBAR, after it", 0, NULL, sizable, OFN_EX_NOPLACESBAR, a, CHILDREN, whole);
        move_to(60, 70, 500, 400);
        round_of("k19 open, OFN_ENABLESIZING, OFN_EX_NOPLACESBAR, moved to 60,70 500x400", 0, NULL, sizable, OFN_EX_NOPLACESBAR, a, MOVE_IT, whole);
        round_of("k20 open, OFN_ENABLESIZING, after it", 0, NULL, sizable, 0, a, 0, whole);
        round_of("k21 open, OFN_EX_NOPLACESBAR, no hook, after it", 0, NULL, OFN_EXPLORER | OFN_HIDEREADONLY, OFN_EX_NOPLACESBAR, a, 0, whole);
        round_of("k22 open, OFN_ENABLESIZING, the short OPENFILENAME, after it", 0, NULL, sizable, 0, a, 0, shorter);
        round_of("k23 open, OFN_EX_NOPLACESBAR, not sizable, after it", 0, NULL, hooked, OFN_EX_NOPLACESBAR, a, 0, whole);
        move_to(10, 20, 900, 650);
        round_of("k24 open, OFN_ENABLESIZING, moved to 10,20 900x650", 0, NULL, sizable, 0, a, MOVE_IT, whole);
    } else if (!lstrcmpW(group, L"kept-again")) {
        round_of("a1 open, OFN_ENABLESIZING, the program started again", 0, NULL, sizable, 0, a, 0, whole);
        round_of("a2 save, OFN_ENABLESIZING, OFN_EX_NOPLACESBAR, after it", 1, NULL, sizable, OFN_EX_NOPLACESBAR, a, 0, whole);
    }
    printf("end of group %ls\n", group);
    return 0;
}
