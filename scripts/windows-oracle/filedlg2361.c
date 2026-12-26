/* What the Explorer-style file dialog (GetOpenFileNameW with a hook) does
 * past its bars' places and sizes (#2361, #2359):
 *
 *   views   the folder view (SHELLDLL_DefView, id 0x461, and the list view
 *           in it): its styles, view, columns, image lists and items; the
 *           menu the toolbar's views button drops (its items as
 *           GetMenuItemInfoW reports them, where it drops); what each item
 *           does to the list view, and which is checked after it; what a
 *           WM_COMMAND of an item's id to the folder view does.
 *   tips    the tooltips of the toolbar and of the bar of places: what
 *           TTN_GETDISPINFOW to the bar and to the dialog answers for each
 *           button, TBN_GETINFOTIPW, the tooltip's tools, and the text of
 *           the tooltip shown with the pointer over a button.
 *   newdir  New Folder: the Edit its name is typed in, the list's item,
 *           what the hook hears; a name typed and Enter; Escape; a second
 *           and third new folder.
 *   places  each place that is no folder of the disk: Look in, the list,
 *           the bars' states, then Up until Up is greyed; Up from a
 *           drive's root and from a folder on the Desktop; CDM_GETFILEPATH
 *           with a name typed in This PC.
 *   short   the short OPENFILENAME (lStructSize 136) with the Read only
 *           box, with Help, for Save As and sizable (sized by 100 x 50).
 *   short2  OFN_EX_NOPLACESBAR with the Read only box, sizable, sized.
 *
 * Each round shows one dialog; a second thread waits for its window,
 * prints, and closes it with WM_CLOSE.
 *
 *   cl /nologo /W3 /MT filedlg2361.c user32.lib gdi32.lib ole32.lib uuid.lib comdlg32.lib shell32.lib comctl32.lib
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

#ifndef MN_GETHMENU
#define MN_GETHMENU 0x01E1
#endif

static HWND volatile g_dlg;
static HANDLE g_done;
static DWORD g_main_thread;
enum { VIEWS = 1, TIPS = 2, NEW_FOLDER = 4, PLACES = 8, CHILDREN = 16, SIZE_IT = 32 };
static int g_what;
static int g_log_hook;
static wchar_t g_desktop_sub[MAX_PATH];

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
    clean(text);
}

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
    g_log_hook = 1;
    printf("  WM_COMMAND %d (%s) to the dialog:\n", command, what);
    SendMessageTimeoutW(dlg, WM_COMMAND, MAKEWPARAM(command, BN_CLICKED), (LPARAM)tb, SMTO_ABORTIFHUNG, 4000, &answer);
    Sleep(900);
    g_log_hook = 0;
}

/* ── the folder view ───────────────────────────────────────────────────── */

static void view_lines(const char *what, HWND dlg, int items)
{
    HWND view = GetDlgItem(dlg, 0x461), lv = list_of(dlg), header;
    HIMAGELIST normal, lesser;
    int cx = 0, cy = 0, sx = 0, sy = 0, count, i, columns = 0;
    LRESULT spacing, small_spacing;
    if (!lv) {
        printf("  %s: no list view (folder view %s)\n", what, view ? "there" : "absent");
        return;
    }
    count = (int)SendMessageW(lv, LVM_GETITEMCOUNT, 0, 0);
    header = (HWND)SendMessageW(lv, LVM_GETHEADER, 0, 0);
    if (header)
        columns = (int)SendMessageW(header, HDM_GETITEMCOUNT, 0, 0);
    normal = (HIMAGELIST)SendMessageW(lv, LVM_GETIMAGELIST, LVSIL_NORMAL, 0);
    lesser = (HIMAGELIST)SendMessageW(lv, LVM_GETIMAGELIST, LVSIL_SMALL, 0);
    if (normal)
        ImageList_GetIconSize(normal, &cx, &cy);
    if (lesser)
        ImageList_GetIconSize(lesser, &sx, &sy);
    spacing = SendMessageW(lv, LVM_GETITEMSPACING, FALSE, 0);
    small_spacing = SendMessageW(lv, LVM_GETITEMSPACING, TRUE, 0);
    printf("  %s: list view style %08lx exstyle %08lx extended style %08lx LVM_GETVIEW %ld, %d items, header %s with %d columns, images %dx%d small %dx%d, spacing %dx%d small %dx%d\n",
           what, (unsigned long)GetWindowLongW(lv, GWL_STYLE), (unsigned long)GetWindowLongW(lv, GWL_EXSTYLE),
           (unsigned long)SendMessageW(lv, LVM_GETEXTENDEDLISTVIEWSTYLE, 0, 0), (long)SendMessageW(lv, LVM_GETVIEW, 0, 0), count,
           !header ? "none" : IsWindowVisible(header) ? "shown" : "hidden", columns, cx, cy, sx, sy, LOWORD(spacing), HIWORD(spacing), LOWORD(small_spacing),
           HIWORD(small_spacing));
    if (!items)
        return;
    for (i = 0; i < columns && i < 8; i++) {
        LVCOLUMNW col;
        wchar_t text[64] = L"";
        memset(&col, 0, sizeof col);
        col.mask = LVCF_TEXT | LVCF_WIDTH | LVCF_FMT | LVCF_SUBITEM;
        col.pszText = text;
        col.cchTextMax = 63;
        SendMessageTimeoutW(lv, LVM_GETCOLUMNW, i, (LPARAM)&col, SMTO_ABORTIFHUNG, 1000, NULL);
        clean(text);
        printf("    column %d: \"%ls\" width %d fmt %04x subitem %d\n", i, text, col.cx, col.fmt, col.iSubItem);
    }
    for (i = 0; i < count && i < 8; i++) {
        RECT bounds = {0}, icon = {0}, label = {0};
        wchar_t a[64], b[64], c[64], d[64];
        bounds.left = LVIR_BOUNDS;
        SendMessageW(lv, LVM_GETITEMRECT, i, (LPARAM)&bounds);
        icon.left = LVIR_ICON;
        SendMessageW(lv, LVM_GETITEMRECT, i, (LPARAM)&icon);
        label.left = LVIR_LABEL;
        SendMessageW(lv, LVM_GETITEMRECT, i, (LPARAM)&label);
        item_text(lv, i, 0, a, 63);
        item_text(lv, i, 1, b, 63);
        item_text(lv, i, 2, c, 63);
        item_text(lv, i, 3, d, 63);
        /* (The date is the day the probe ran: its length only.) */
        printf("    item %d: \"%ls\" | %d chars | \"%ls\" | \"%ls\" state %04lx bounds %ld,%ld %ldx%ld icon %ld,%ld %ldx%ld label %ld,%ld %ldx%ld\n", i, a, lstrlenW(b), c, d,
               (unsigned long)SendMessageW(lv, LVM_GETITEMSTATE, i, LVIS_SELECTED | LVIS_FOCUSED), bounds.left, bounds.top, bounds.right - bounds.left,
               bounds.bottom - bounds.top, icon.left, icon.top, icon.right - icon.left, icon.bottom - icon.top, label.left, label.top, label.right - label.left,
               label.bottom - label.top);
    }
}

static BOOL CALLBACK menu_cb(HWND h, LPARAM lp)
{
    wchar_t cls[64] = L"";
    GetClassNameW(h, cls, 64);
    if (IsWindowVisible(h) && !lstrcmpW(cls, L"#32768")) {
        *(HWND *)lp = h;
        return FALSE;
    }
    return TRUE;
}

static HWND menu_window(DWORD wait)
{
    DWORD start = GetTickCount();
    HWND found = NULL;
    while (!found && GetTickCount() - start < wait) {
        EnumThreadWindows(g_main_thread, menu_cb, (LPARAM)&found);
        if (!found)
            Sleep(50);
    }
    return found;
}

static NMTOOLBARW g_drop;

/* Press the views button: the menu's window, NULL when none came. */
static HWND open_menu(HWND dlg, int say)
{
    HWND tb = bar_of(dlg), menu;
    RECT r = {0};
    SendMessageW(tb, TB_GETITEMRECT, 3, (LPARAM)&r);
    /* (The button let go, if an earlier press was left down.) */
    PostMessageW(tb, WM_LBUTTONUP, 0, MAKELPARAM((r.left + r.right) / 2, (r.top + r.bottom) / 2));
    Sleep(150);
    PostMessageW(tb, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM((r.left + r.right) / 2, (r.top + r.bottom) / 2));
    menu = menu_window(2500);
    if (menu) {
        if (say)
            printf("  WM_LBUTTONDOWN on the views button: a menu\n");
        return menu;
    }
    /* No menu from the click: the notification itself. */
    memset(&g_drop, 0, sizeof g_drop);
    g_drop.hdr.hwndFrom = tb;
    g_drop.hdr.idFrom = 0x440;
    g_drop.hdr.code = TBN_DROPDOWN;
    g_drop.iItem = 40970;
    g_drop.rcButton = r;
    PostMessageW(dlg, WM_NOTIFY, 0x440, (LPARAM)&g_drop);
    menu = menu_window(2500);
    if (say)
        printf("  WM_LBUTTONDOWN on the views button: no menu; TBN_DROPDOWN posted to the dialog: %s\n", menu ? "a menu" : "no menu");
    return menu;
}

static void close_menu(HWND dlg, HWND menu, int say)
{
    DWORD start = GetTickCount();
    if (!IsWindow(menu) || !IsWindowVisible(menu))
        return;
    PostMessageW(menu, WM_KEYDOWN, VK_ESCAPE, 0);
    while (IsWindow(menu) && IsWindowVisible(menu) && GetTickCount() - start < 2000)
        Sleep(50);
    if (IsWindow(menu) && IsWindowVisible(menu)) {
        PostMessageW(dlg, WM_CANCELMODE, 0, 0);
        Sleep(600);
        if (say)
            printf("  Escape did not close the menu; WM_CANCELMODE: %s\n", IsWindow(menu) && IsWindowVisible(menu) ? "still up" : "closed");
    } else if (say)
        printf("  Escape closed the menu\n");
}

/* The menu's items: how many, and their ids into `ids` (0 for a
 * separator). */
static int menu_lines(HWND dlg, HWND menu_wnd, int *ids, int most, int say)
{
    HMENU menu = (HMENU)SendMessageW(menu_wnd, MN_GETHMENU, 0, 0);
    HWND tb = bar_of(dlg);
    RECT r = {0}, b = {0};
    int count, i;
    if (!menu) {
        printf("  MN_GETHMENU: none\n");
        return 0;
    }
    count = GetMenuItemCount(menu);
    GetWindowRect(menu_wnd, &r);
    SendMessageW(tb, TB_GETITEMRECT, 3, (LPARAM)&b);
    MapWindowPoints(tb, NULL, (POINT *)&b, 2);
    if (say)
        printf("  the menu: %d items, its window %ldx%ld at %ld,%ld from the views button's left bottom, default item %d\n", count, r.right - r.left, r.bottom - r.top,
               r.left - b.left, r.top - b.bottom, (int)GetMenuDefaultItem(menu, FALSE, 0));
    for (i = 0; i < count && i < most; i++) {
        MENUITEMINFOW info;
        wchar_t text[64] = L"";
        memset(&info, 0, sizeof info);
        info.cbSize = sizeof info;
        info.fMask = MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_SUBMENU | MIIM_STRING;
        info.dwTypeData = text;
        info.cch = 63;
        GetMenuItemInfoW(menu, i, TRUE, &info);
        clean(text);
        ids[i] = info.fType & MFT_SEPARATOR ? 0 : (int)info.wID;
        printf("    menu item %d: id %u type %04x state %04x%s text \"%ls\"\n", i, info.wID, info.fType, info.fState, info.hSubMenu ? " submenu" : "", text);
    }
    return count < most ? count : most;
}

static void views_round(HWND h)
{
    int ids[16], count, i;
    HWND menu, view = GetDlgItem(h, 0x461), lv = list_of(h);
    view_lines("first", h, 1);
    menu = open_menu(h, 1);
    if (!menu)
        return;
    memset(ids, 0, sizeof ids);
    count = menu_lines(h, menu, ids, 16, 1);
    close_menu(h, menu, 1);
    Sleep(300);
    for (i = 0; i < count; i++) {
        char what[64];
        int k, downs = 0, other[16];
        if (!ids[i])
            continue;
        menu = open_menu(h, 0);
        if (!menu) {
            printf("  no menu for item %d\n", i);
            break;
        }
        for (k = 0; k <= i; k++)
            if (ids[k])
                downs++;
        g_log_hook = 1;
        printf("  menu item %d (id %d) chosen with %d x Down and Enter:\n", i, ids[i], downs);
        for (k = 0; k < downs; k++)
            PostMessageW(menu, WM_KEYDOWN, VK_DOWN, 0);
        PostMessageW(menu, WM_KEYDOWN, VK_RETURN, 0);
        Sleep(1200);
        g_log_hook = 0;
        if (IsWindow(menu) && IsWindowVisible(menu)) {
            printf("  the menu is still up\n");
            close_menu(h, menu, 1);
        }
        sprintf(what, "after item %d", i);
        printf("  %s: the folder view is %s, the list view %s\n", what, GetDlgItem(h, 0x461) == view ? "the same window" : "another window",
               list_of(h) == lv ? "the same window" : "another window");
        view = GetDlgItem(h, 0x461);
        lv = list_of(h);
        view_lines(what, h, 1);
        menu = open_menu(h, 0);
        if (menu) {
            menu_lines(h, menu, other, 16, 0);
            close_menu(h, menu, 0);
            Sleep(300);
        }
    }
    /* The ids as commands to the folder view. */
    for (i = 0; i < count; i++) {
        if (!ids[i])
            continue;
        SendMessageTimeoutW(GetDlgItem(h, 0x461), WM_COMMAND, MAKEWPARAM(ids[i], 0), 0, SMTO_ABORTIFHUNG, 3000, NULL);
        Sleep(700);
        lv = list_of(h);
        printf("  WM_COMMAND %d to the folder view: list view style %08lx LVM_GETVIEW %ld\n", ids[i], lv ? (unsigned long)GetWindowLongW(lv, GWL_STYLE) : 0,
               lv ? (long)SendMessageW(lv, LVM_GETVIEW, 0, 0) : -1);
    }
    for (i = 0; i < count; i++) {
        if (!ids[i])
            continue;
        SendMessageTimeoutW(h, WM_COMMAND, MAKEWPARAM(ids[i], 0), 0, SMTO_ABORTIFHUNG, 3000, NULL);
        Sleep(700);
        lv = list_of(h);
        printf("  WM_COMMAND %d to the dialog: list view style %08lx LVM_GETVIEW %ld\n", ids[i], lv ? (unsigned long)GetWindowLongW(lv, GWL_STYLE) : 0,
               lv ? (long)SendMessageW(lv, LVM_GETVIEW, 0, 0) : -1);
    }
}

/* ── tooltips ──────────────────────────────────────────────────────────── */

static void tip_text(const NMTTDISPINFOW *di, wchar_t *out, int size)
{
    out[0] = 0;
    if (di->lpszText == NULL)
        lstrcpynW(out, L"(null)", size);
    else if (IS_INTRESOURCE(di->lpszText)) {
        wchar_t loaded[128] = L"";
        LoadStringW(di->hinst, (UINT)(UINT_PTR)di->lpszText, loaded, 127);
        wsprintfW(out, L"(string %u of %ls) %ls", (UINT)(UINT_PTR)di->lpszText, di->hinst ? L"a module" : L"no module", loaded);
    } else if (di->lpszText == di->szText)
        lstrcpynW(out, di->szText, size);
    else {
        __try {
            lstrcpynW(out, di->lpszText, size);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            lstrcpynW(out, L"(unreadable)", size);
        }
    }
    clean(out);
}

static void tips_of(const char *what, HWND dlg, HWND tb)
{
    HWND tips;
    LRESULT count;
    int i, tools;
    if (!tb) {
        printf("  %s: absent\n", what);
        return;
    }
    tips = (HWND)SendMessageW(tb, TB_GETTOOLTIPS, 0, 0);
    count = SendMessageW(tb, TB_BUTTONCOUNT, 0, 0);
    tools = tips ? (int)SendMessageW(tips, TTM_GETTOOLCOUNT, 0, 0) : 0;
    printf("  %s: tooltip %s, style %08lx, %d tools, delays initial %ld autopop %ld reshow %ld, max width %ld\n", what, tips ? "yes" : "none",
           tips ? (unsigned long)GetWindowLongW(tips, GWL_STYLE) : 0, tools, tips ? (long)SendMessageW(tips, TTM_GETDELAYTIME, TTDT_INITIAL, 0) : 0,
           tips ? (long)SendMessageW(tips, TTM_GETDELAYTIME, TTDT_AUTOPOP, 0) : 0, tips ? (long)SendMessageW(tips, TTM_GETDELAYTIME, TTDT_RESHOW, 0) : 0,
           tips ? (long)SendMessageW(tips, TTM_GETMAXTIPWIDTH, 0, 0) : 0);
    for (i = 0; i < tools && i < 8; i++) {
        TOOLINFOW ti;
        wchar_t text[128] = L"";
        memset(&ti, 0, sizeof ti);
        ti.cbSize = sizeof ti;
        ti.lpszText = text;
        if (SendMessageW(tips, TTM_ENUMTOOLSW, i, (LPARAM)&ti))
            printf("    tool %d: flags %04x window %s id %ld rect %ld,%ld %ldx%ld text %s\n", i, ti.uFlags, ti.hwnd == tb ? "the bar" : ti.hwnd == dlg ? "the dialog" : "another",
                   (long)ti.uId, ti.rect.left, ti.rect.top, ti.rect.right - ti.rect.left, ti.rect.bottom - ti.rect.top,
                   ti.lpszText == LPSTR_TEXTCALLBACKW ? "a callback" : "its own");
    }
    for (i = 0; i < count && i < 8; i++) {
        TBBUTTON b;
        NMTTDISPINFOW di;
        NMTBGETINFOTIPW info;
        wchar_t out[160], buffer[128] = L"";
        RECT r = {0};
        POINT p;
        memset(&b, 0, sizeof b);
        SendMessageW(tb, TB_GETBUTTON, i, (LPARAM)&b);
        memset(&di, 0, sizeof di);
        di.hdr.hwndFrom = tips;
        di.hdr.idFrom = b.idCommand;
        di.hdr.code = TTN_GETDISPINFOW;
        di.lpszText = di.szText;
        SendMessageTimeoutW(tb, WM_NOTIFY, b.idCommand, (LPARAM)&di, SMTO_ABORTIFHUNG, 2000, NULL);
        tip_text(&di, out, 159);
        printf("    button %d (command %d): TTN_GETDISPINFOW to the bar: \"%ls\" flags %04x\n", i, b.idCommand, out, di.uFlags);
        memset(&di, 0, sizeof di);
        di.hdr.hwndFrom = tips;
        di.hdr.idFrom = b.idCommand;
        di.hdr.code = TTN_GETDISPINFOW;
        di.lpszText = di.szText;
        SendMessageTimeoutW(dlg, WM_NOTIFY, b.idCommand, (LPARAM)&di, SMTO_ABORTIFHUNG, 2000, NULL);
        tip_text(&di, out, 159);
        printf("    button %d (command %d): TTN_GETDISPINFOW to the dialog: \"%ls\" flags %04x\n", i, b.idCommand, out, di.uFlags);
        memset(&info, 0, sizeof info);
        info.hdr.hwndFrom = tb;
        info.hdr.idFrom = GetDlgCtrlID(tb);
        info.hdr.code = TBN_GETINFOTIPW;
        info.pszText = buffer;
        info.cchTextMax = 127;
        info.iItem = b.idCommand;
        SendMessageTimeoutW(dlg, WM_NOTIFY, info.hdr.idFrom, (LPARAM)&info, SMTO_ABORTIFHUNG, 2000, NULL);
        clean(buffer);
        printf("    button %d (command %d): TBN_GETINFOTIPW to the dialog: \"%ls\"\n", i, b.idCommand, buffer);
        /* The pointer over the button: the tooltip shown. */
        if (tips) {
            wchar_t shown[160] = L"";
            RECT t = {0}, s;
            DWORD start = GetTickCount();
            SendMessageW(tb, TB_GETITEMRECT, i, (LPARAM)&r);
            p.x = (r.left + r.right) / 2;
            p.y = (r.top + r.bottom) / 2;
            s = r;
            MapWindowPoints(tb, NULL, (POINT *)&s, 2);
            SetCursorPos((s.left + s.right) / 2, (s.top + s.bottom) / 2);
            PostMessageW(tb, WM_MOUSEMOVE, 0, MAKELPARAM(p.x, p.y));
            while (!IsWindowVisible(tips) && GetTickCount() - start < 2500) {
                Sleep(100);
                PostMessageW(tb, WM_MOUSEMOVE, 0, MAKELPARAM(p.x, p.y));
            }
            if (IsWindowVisible(tips)) {
                SendMessageTimeoutW(tips, WM_GETTEXT, 159, (LPARAM)shown, SMTO_ABORTIFHUNG, 1000, NULL);
                clean(shown);
                GetWindowRect(tips, &t);
                printf("    button %d (command %d): the tooltip shown after %lu ms: \"%ls\" %ldx%ld at %ld,%ld from the button's left bottom\n", i, b.idCommand,
                       (unsigned long)(GetTickCount() - start), shown, t.right - t.left, t.bottom - t.top, t.left - s.left, t.top - s.bottom);
            } else
                printf("    button %d (command %d): no tooltip shown in 2.5 s\n", i, b.idCommand);
            /* Away again, so that the next one starts anew. */
            SetCursorPos(900, 700);
            PostMessageW(tb, WM_MOUSEMOVE, 0, MAKELPARAM(500, 500));
            Sleep(700);
        }
    }
}

/* ── New Folder ────────────────────────────────────────────────────────── */

static void dir_lines(const wchar_t *pattern)
{
    WIN32_FIND_DATAW fd;
    HANDLE find = FindFirstFileW(pattern, &fd);
    if (find != INVALID_HANDLE_VALUE) {
        do {
            if (fd.cFileName[0] != L'.') {
                clean(fd.cFileName);
                printf("    in the folder: \"%ls\"%s\n", fd.cFileName, fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY ? " (a folder)" : "");
            }
        } while (FindNextFileW(find, &fd));
        FindClose(find);
    }
}

static HWND focus_line(const char *what, HWND dlg)
{
    GUITHREADINFO gui;
    HWND focus, lv = list_of(dlg);
    wchar_t cls[64] = L"(none)", parent[64] = L"(none)", text[64] = L"";
    RECT r = {0};
    DWORD from = 0, to = 0;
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
        GetWindowRect(focus, &r);
        if (lv)
            MapWindowPoints(NULL, lv, (POINT *)&r, 2);
        SendMessageTimeoutW(focus, EM_GETSEL, (WPARAM)&from, (LPARAM)&to, SMTO_ABORTIFHUNG, 500, NULL);
    }
    printf("  %s: the focus is in a %ls (parent %ls, id %d, style %08lx) text \"%ls\" selection %lu..%lu at %ld,%ld %ldx%ld in the list view\n", what, cls, parent,
           focus ? GetDlgCtrlID(focus) : 0, focus ? (unsigned long)GetWindowLongW(focus, GWL_STYLE) : 0, text, (unsigned long)from, (unsigned long)to, r.left, r.top,
           r.right - r.left, r.bottom - r.top);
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
    for (i = 0; i < count && i < 12; i++) {
        wchar_t text[64];
        item_text(lv, i, 0, text, 47);
        printf("    item %d: \"%ls\" state %04lx\n", i, text, (unsigned long)SendMessageW(lv, LVM_GETITEMSTATE, i, LVIS_SELECTED | LVIS_FOCUSED));
    }
}

static void new_folder_round(HWND h)
{
    HWND tb = bar_of(h), focus;
    int round;
    folder_line("first", h);
    list_lines("first", h);
    for (round = 1; round <= 3; round++) {
        g_log_hook = 1;
        printf("  WM_COMMAND 40962 (New Folder, %d) posted to the dialog:\n", round);
        PostMessageW(h, WM_COMMAND, MAKEWPARAM(40962, BN_CLICKED), (LPARAM)tb);
        Sleep(1800);
        g_log_hook = 0;
        dir_lines(L"C:\\fd2361\\new\\*");
        focus = focus_line("after it", h);
        list_lines("after it", h);
        if (!focus)
            continue;
        g_log_hook = 1;
        if (round == 1) {
            printf("  \"mine\" typed in it and Enter:\n");
            SendMessageTimeoutW(focus, WM_SETTEXT, 0, (LPARAM)L"mine", SMTO_ABORTIFHUNG, 1000, NULL);
            PostMessageW(focus, WM_KEYDOWN, VK_RETURN, 0);
        } else if (round == 2) {
            printf("  Escape in it:\n");
            PostMessageW(focus, WM_KEYDOWN, VK_ESCAPE, 0);
        } else {
            printf("  \"mine\" (a name that is there) typed in it and Enter:\n");
            SendMessageTimeoutW(focus, WM_SETTEXT, 0, (LPARAM)L"mine", SMTO_ABORTIFHUNG, 1000, NULL);
            PostMessageW(focus, WM_KEYDOWN, VK_RETURN, 0);
        }
        Sleep(1800);
        g_log_hook = 0;
        printf("  the dialog is %s\n", IsWindow(h) && IsWindowVisible(h) ? "still up" : "gone");
        dir_lines(L"C:\\fd2361\\new\\*");
        focus = focus_line("after that", h);
        list_lines("after that", h);
        if (round == 3) {
            /* A message box may be up: say so and end it. */
            HWND box = GetForegroundWindow();
            wchar_t cls[64] = L"";
            if (box)
                GetClassNameW(box, cls, 64);
            printf("  the foreground window is %s (class %ls)\n", box == h ? "the dialog" : "another window", cls);
            if (box && box != h && GetWindowThreadProcessId(box, NULL) == g_main_thread) {
                PostMessageW(box, WM_CLOSE, 0, 0);
                Sleep(800);
                focus = focus_line("after its WM_CLOSE", h);
                if (focus)
                    PostMessageW(focus, WM_KEYDOWN, VK_ESCAPE, 0);
                Sleep(800);
                dir_lines(L"C:\\fd2361\\new\\*");
            }
        }
    }
}

/* ── the places ────────────────────────────────────────────────────────── */

static void place_lines(const char *what, HWND dlg)
{
    HWND look = GetDlgItem(dlg, 0x471);
    wchar_t text[64] = L"";
    int count, i, selected;
    folder_line(what, dlg);
    SendMessageTimeoutW(look, WM_GETTEXT, 63, (LPARAM)text, SMTO_ABORTIFHUNG, 500, NULL);
    clean(text);
    count = (int)SendMessageW(look, CB_GETCOUNT, 0, 0);
    selected = (int)SendMessageW(look, CB_GETCURSEL, 0, 0);
    printf("  %s: Look in \"%ls\", item %d of %d\n", what, text, selected, count);
    for (i = 0; i < count && i < 16; i++) {
        wchar_t item[128] = L"";
        if (SendMessageW(look, CB_GETLBTEXTLEN, i, 0) < 120)
            SendMessageW(look, CB_GETLBTEXT, i, (LPARAM)item);
        clean(item);
        printf("    Look in %d: \"%ls\"\n", i, item);
    }
    list_lines(what, dlg);
    states_line("places states", GetDlgItem(dlg, 0x4A0));
    states_line("toolbar states", bar_of(dlg));
}

static void ups(HWND h)
{
    HWND tb = bar_of(h);
    int n;
    for (n = 0; n < 5; n++) {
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

static void places_round(HWND h)
{
    static const int commands[4] = {41060, 41062, 41063, 41064};
    HWND places = GetDlgItem(h, 0x4A0);
    wchar_t path[MAX_PATH] = L"";
    LRESULT n;
    int i;
    place_lines("first", h);
    for (i = 0; i < 4; i++) {
        click("a place", h, places, commands[i]);
        place_lines("after the place", h);
        ups(h);
        go_to(h, L"C:\\fd2361\\a");
    }
    go_to(h, L"C:\\");
    ups(h);
    go_to(h, g_desktop_sub);
    ups(h);
    go_to(h, L"C:\\fd2361\\a\\deep");
    click("Up", h, bar_of(h), 40961);
    place_lines("after Up", h);
    click("Back", h, bar_of(h), 40971);
    place_lines("after Back", h);
    /* A name typed where there is no folder of the disk. */
    click("This PC", h, places, 41063);
    SendMessageW(h, CDM_SETCONTROLTEXT, 0x47C, (LPARAM)L"x.txt");
    n = SendMessageW(h, CDM_GETFILEPATH, MAX_PATH, (LPARAM)path);
    clean(path);
    printf("  x.txt typed in This PC: CDM_GETFILEPATH=%ld \"%ls\"", (long)n, path);
    path[0] = 0;
    n = SendMessageW(h, CDM_GETSPEC, MAX_PATH, (LPARAM)path);
    clean(path);
    printf(" CDM_GETSPEC=%ld \"%ls\"\n", (long)n, path);
    SendMessageW(h, CDM_SETCONTROLTEXT, 0x47C, (LPARAM)L"");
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
    Sleep(1500);
    rect_line("shown", h);
    if (g_what & CHILDREN)
        EnumChildWindows(h, child_line, (LPARAM)h);
    if (g_what & VIEWS)
        views_round(h);
    if (g_what & TIPS) {
        tips_of("toolbar", h, bar_of(h));
        tips_of("places", h, GetDlgItem(h, 0x4A0));
    }
    if (g_what & NEW_FOLDER)
        new_folder_round(h);
    if (g_what & PLACES)
        places_round(h);
    if (g_what & SIZE_IT) {
        RECT w;
        GetWindowRect(h, &w);
        SetWindowPos(h, NULL, 0, 0, w.right - w.left + 100, w.bottom - w.top + 50, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        Sleep(500);
        rect_line("sized by 100 x 50", h);
        EnumChildWindows(h, child_line, (LPARAM)h);
        SetWindowPos(h, NULL, 0, 0, 100, 100, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        Sleep(400);
        rect_line("sized to 100 x 100", h);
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

static void round_of(const char *name, int save, DWORD flags, DWORD flags_ex, const wchar_t *initial_dir, int what, DWORD struct_size)
{
    OPENFILENAMEW ofn;
    wchar_t file[MAX_PATH] = L"";
    HANDLE thread;
    BOOL chosen;
    printf("round %s: %s, flags %08lx, FlagsEx %08lx, lStructSize %lu\n", name, save ? "GetSaveFileNameW" : "GetOpenFileNameW", (unsigned long)flags,
           (unsigned long)flags_ex, (unsigned long)struct_size);
    memset(&ofn, 0, sizeof ofn);
    ofn.lStructSize = struct_size;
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

static void put_file(const wchar_t *path, int size)
{
    HANDLE f = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    static char bytes[4096];
    DWORD n;
    if (f != INVALID_HANDLE_VALUE) {
        memset(bytes, 'x', sizeof bytes);
        WriteFile(f, bytes, size, &n, NULL);
        CloseHandle(f);
    }
}

int wmain(int argc, wchar_t **argv)
{
    const wchar_t *group = argc > 1 ? argv[1] : L"views";
    const DWORD hooked = OFN_EXPLORER | OFN_ENABLEHOOK | OFN_HIDEREADONLY;
    const DWORD whole = sizeof(OPENFILENAMEW);
    const DWORD shorter = OPENFILENAME_SIZE_VERSION_400W;
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_USEREX_CLASSES | ICC_BAR_CLASSES | ICC_WIN95_CLASSES};
    wchar_t desktop[MAX_PATH] = L"";
    setvbuf(stdout, NULL, _IONBF, 0);
    InitCommonControlsEx(&icc);
    CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
    g_done = CreateEventW(NULL, TRUE, FALSE, NULL);
    g_main_thread = GetCurrentThreadId();
    CloseHandle(CreateThread(NULL, 0, give_up, NULL, 0, NULL));
    CreateDirectoryW(L"C:\\fd2361", NULL);
    CreateDirectoryW(L"C:\\fd2361\\a", NULL);
    CreateDirectoryW(L"C:\\fd2361\\a\\deep", NULL);
    CreateDirectoryW(L"C:\\fd2361\\a\\other", NULL);
    CreateDirectoryW(L"C:\\fd2361\\new", NULL);
    put_file(L"C:\\fd2361\\a\\one.txt", 1);
    put_file(L"C:\\fd2361\\a\\two.txt", 10);
    put_file(L"C:\\fd2361\\a\\big.txt", 3000);
    SHGetFolderPathW(NULL, CSIDL_DESKTOPDIRECTORY, NULL, 0, desktop);
    wsprintfW(g_desktop_sub, L"%ls\\fd2361sub", desktop);
    CreateDirectoryW(g_desktop_sub, NULL);
    printf("group %ls: screen %dx%d, DPI %d, pointer %d bytes\n", group, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN),
           GetDeviceCaps(GetDC(NULL), LOGPIXELSX), (int)sizeof(void *));

    if (!lstrcmpW(group, L"views")) {
        round_of("v1 open", 0, hooked, 0, L"C:\\fd2361\\a", VIEWS, whole);
        round_of("v2 open after it", 0, hooked, 0, L"C:\\fd2361\\a", VIEWS, whole);
    } else if (!lstrcmpW(group, L"tips")) {
        round_of("t1 open", 0, hooked, 0, L"C:\\fd2361\\a", TIPS, whole);
    } else if (!lstrcmpW(group, L"newdir")) {
        round_of("n1 open", 0, hooked, 0, L"C:\\fd2361\\new", NEW_FOLDER, whole);
    } else if (!lstrcmpW(group, L"places")) {
        round_of("p1 open", 0, hooked, 0, L"C:\\fd2361\\a", PLACES, whole);
    } else if (!lstrcmpW(group, L"short")) {
        round_of("h1 open with the Read only box, the short OPENFILENAME", 0, OFN_EXPLORER | OFN_ENABLEHOOK, 0, L"C:\\fd2361\\a", CHILDREN, shorter);
        round_of("h2 open with Help, the short OPENFILENAME", 0, hooked | OFN_SHOWHELP, 0, L"C:\\fd2361\\a", CHILDREN, shorter);
        round_of("h3 save, the short OPENFILENAME", 1, hooked, 0, L"C:\\fd2361\\a", CHILDREN, shorter);
        round_of("h4 open, OFN_ENABLESIZING, the short OPENFILENAME", 0, hooked | OFN_ENABLESIZING, 0, L"C:\\fd2361\\a", CHILDREN | SIZE_IT, shorter);
    } else if (!lstrcmpW(group, L"short2")) {
        round_of("h5 open with the Read only box, OFN_ENABLESIZING, OFN_EX_NOPLACESBAR", 0, OFN_EXPLORER | OFN_ENABLEHOOK | OFN_ENABLESIZING, OFN_EX_NOPLACESBAR,
                 L"C:\\fd2361\\a", CHILDREN | SIZE_IT, whole);
    }
    printf("end of group %ls\n", group);
    return 0;
}
