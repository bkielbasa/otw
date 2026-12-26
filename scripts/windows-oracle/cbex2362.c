/* Which window of a ComboBoxEx32 gets and sends which message (#2362).
 *
 * A ComboBoxEx32 holds a ComboBox, and (CBS_DROPDOWN) an Edit inside
 * that. This program makes one of each of the three styles in a window of
 * its own, and for every step (making it, a font, an image list, items
 * with images, selecting through the control and through the inner
 * ComboBox, painting, the focus, typing, Return, the arrow keys, dropping
 * the list, a click in the list and on the button, the extended styles,
 * deleting, the plain CB_* messages sent to each window, a subclass of
 * the Edit or the ComboBox that swallows a message, disabling,
 * destroying) prints:
 *
 *   - the messages each of the windows was sent while the step ran, in
 *     order and nested as they were sent (WH_CALLWNDPROC and
 *     WH_CALLWNDPROCRET hooks: what a subclass of that window sees), with
 *     their answers; messages taken from the queue are marked "posted";
 *   - the windows (class, id, place in the control, styles), what
 *     GetComboBoxInfo answers for each, the selection, the texts.
 *
 * No address is printed: a window is named by its class ("comboex",
 * "combo", "edit", "list", "parent"), another large value is "big".
 *
 * Built without a manifest (comctl32 5.82) and with one (/DCP_V6,
 * version 6).
 *
 *   cl /nologo /W3 /MT cbex2362.c user32.lib gdi32.lib comctl32.lib
 */
#define UNICODE
#define _UNICODE
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

#ifdef CP_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

#define MAX_TRACE 3000

static HWND g_top, g_ex, g_combo, g_edit, g_list;
static int g_quiet = 1, g_depth;
static struct {
    int depth;
    char text[400];
} g_trace[MAX_TRACE];
static int g_count, g_sp;
static struct {
    int index;
    HWND hwnd;
    UINT message;
} g_stack[128];
static const char *volatile g_action = "start";
static UINT g_eat;
static WNDPROC g_old;

static const char *role(HWND h)
{
    static char other[4][80];
    static int next;
    wchar_t cls[64] = L"";
    if (!h)
        return "none";
    if (h == g_top)
        return "parent";
    if (!IsWindow(h))
        return "no window";
    GetClassNameW(h, cls, 64);
    if (!lstrcmpiW(cls, L"ComboBoxEx32"))
        return "comboex";
    if (!lstrcmpiW(cls, L"ComboBox"))
        return "combo";
    if (!lstrcmpiW(cls, L"Edit"))
        return "edit";
    if (!lstrcmpiW(cls, L"ComboLBox"))
        return "list";
    next = (next + 1) & 3;
    _snprintf(other[next], 79, "%ls", cls);
    return other[next];
}

static const char *value(LONG_PTR v)
{
    static char text[8][40];
    static int next;
    char *out;
    next = (next + 1) & 7;
    out = text[next];
    if (v >= -0x10000 && v <= 0x10000)
        sprintf(out, "%ld", (long)v);
    else if (IsWindow((HWND)v))
        strcpy(out, role((HWND)v));
    else
        strcpy(out, "big");
    return out;
}

static const struct {
    UINT message;
    const char *name;
} g_names[] = {
    {0x0001, "WM_CREATE"}, {0x0002, "WM_DESTROY"}, {0x0007, "WM_SETFOCUS"}, {0x0008, "WM_KILLFOCUS"}, {0x000A, "WM_ENABLE"},
    {0x000B, "WM_SETREDRAW"}, {0x000C, "WM_SETTEXT"}, {0x000D, "WM_GETTEXT"}, {0x000E, "WM_GETTEXTLENGTH"}, {0x000F, "WM_PAINT"},
    {0x0014, "WM_ERASEBKGND"}, {0x001F, "WM_CANCELMODE"}, {0x002B, "WM_DRAWITEM"}, {0x002C, "WM_MEASUREITEM"}, {0x002D, "WM_DELETEITEM"},
    {0x002E, "WM_VKEYTOITEM"}, {0x002F, "WM_CHARTOITEM"}, {0x0030, "WM_SETFONT"}, {0x0031, "WM_GETFONT"}, {0x0039, "WM_COMPAREITEM"},
    {0x004E, "WM_NOTIFY"}, {0x0100, "WM_KEYDOWN"}, {0x0101, "WM_KEYUP"}, {0x0102, "WM_CHAR"}, {0x0111, "WM_COMMAND"},
    {0x0132, "WM_CTLCOLORMSGBOX"}, {0x0133, "WM_CTLCOLOREDIT"}, {0x0134, "WM_CTLCOLORLISTBOX"}, {0x0135, "WM_CTLCOLORBTN"},
    {0x0136, "WM_CTLCOLORDLG"}, {0x0137, "WM_CTLCOLORSCROLLBAR"}, {0x0138, "WM_CTLCOLORSTATIC"}, {0x0201, "WM_LBUTTONDOWN"},
    {0x0202, "WM_LBUTTONUP"}, {0x0210, "WM_PARENTNOTIFY"}, {0x0215, "WM_CAPTURECHANGED"},
    {0x00B0, "EM_GETSEL"}, {0x00B1, "EM_SETSEL"}, {0x00B8, "EM_GETMODIFY"}, {0x00B9, "EM_SETMODIFY"}, {0x00C5, "EM_LIMITTEXT"},
    {0x0140, "CB_GETEDITSEL"}, {0x0141, "CB_LIMITTEXT"}, {0x0142, "CB_SETEDITSEL"}, {0x0143, "CB_ADDSTRING"}, {0x0144, "CB_DELETESTRING"},
    {0x0146, "CB_GETCOUNT"}, {0x0147, "CB_GETCURSEL"}, {0x0148, "CB_GETLBTEXT"}, {0x0149, "CB_GETLBTEXTLEN"}, {0x014A, "CB_INSERTSTRING"},
    {0x014B, "CB_RESETCONTENT"}, {0x014C, "CB_FINDSTRING"}, {0x014D, "CB_SELECTSTRING"}, {0x014E, "CB_SETCURSEL"},
    {0x014F, "CB_SHOWDROPDOWN"}, {0x0150, "CB_GETITEMDATA"}, {0x0151, "CB_SETITEMDATA"}, {0x0152, "CB_GETDROPPEDCONTROLRECT"},
    {0x0153, "CB_SETITEMHEIGHT"}, {0x0154, "CB_GETITEMHEIGHT"}, {0x0155, "CB_SETEXTENDEDUI"}, {0x0156, "CB_GETEXTENDEDUI"},
    {0x0157, "CB_GETDROPPEDSTATE"}, {0x0158, "CB_FINDSTRINGEXACT"}, {0x015F, "CB_GETDROPPEDWIDTH"}, {0x0160, "CB_SETDROPPEDWIDTH"},
    {0x0164, "CB_GETCOMBOBOXINFO"},
    {0x0401, "CBEM_INSERTITEMA"}, {0x0402, "CBEM_SETIMAGELIST"}, {0x0403, "CBEM_GETIMAGELIST"}, {0x0404, "CBEM_GETITEMA"},
    {0x0405, "CBEM_SETITEMA"}, {0x0406, "CBEM_GETCOMBOCONTROL"}, {0x0407, "CBEM_GETEDITCONTROL"}, {0x0408, "CBEM_SETEXSTYLE"},
    {0x0409, "CBEM_GETEXTENDEDSTYLE"}, {0x040A, "CBEM_HASEDITCHANGED"}, {0x040B, "CBEM_INSERTITEMW"}, {0x040C, "CBEM_SETITEMW"},
    {0x040D, "CBEM_GETITEMW"}, {0x040E, "CBEM_SETEXTENDEDSTYLE"},
};

static const char *name_of(UINT message)
{
    static char text[16];
    int i;
    for (i = 0; i < (int)(sizeof g_names / sizeof g_names[0]); i++)
        if (g_names[i].message == message)
            return g_names[i].name;
    sprintf(text, "0x%04x", message);
    return text;
}

/* Which messages of which windows are printed. */
static int allowed(HWND h, UINT m)
{
    const char *who = role(h);
    int owner = m == 0x004E || m == 0x0111 || (m >= 0x002B && m <= 0x002F) || m == 0x0039 || (m >= 0x0132 && m <= 0x0138) || m == 0x0210;
    int common = m == 0x0001 || m == 0x0002 || m == 0x0007 || m == 0x0008 || (m >= 0x000A && m <= 0x000F) || m == 0x0014 || m == 0x001F || m == 0x0030 ||
                 m == 0x0031 || (m >= 0x0100 && m <= 0x0102) || m == 0x0201 || m == 0x0202 || m == 0x0215;
    if (!strcmp(who, "parent"))
        return owner;
    if (!strcmp(who, "comboex"))
        return owner || common || (m >= 0x0140 && m <= 0x0165) || (m >= 0x0400 && m <= 0x0410) || (m >= 0x2000 && m <= 0x200B);
    if (!strcmp(who, "combo"))
        return owner || common || (m >= 0x0140 && m <= 0x0165);
    if (!strcmp(who, "edit"))
        return owner || common || m == 0x00B0 || m == 0x00B1 || m == 0x00C5;
    if (!strcmp(who, "list"))
        return owner || common;
    return 0;
}

static void describe(char *out, HWND h, UINT m, WPARAM wp, LPARAM lp)
{
    int n = _snprintf(out, 380, "%s %s ", role(h), name_of(m));
    char *at = out + n;
    int room = 380 - n;
    if (n < 0 || room < 10)
        return;
    if (m == WM_COMMAND) {
        _snprintf(at, room, "code %u id %u from %s", HIWORD(wp), LOWORD(wp), role((HWND)lp));
    } else if (m == WM_NOTIFY && lp) {
        NMHDR *hdr = (NMHDR *)lp;
        int code = (int)hdr->code;
        if (code == CBEN_ENDEDITW) {
            NMCBEENDEDITW *e = (NMCBEENDEDITW *)lp;
            _snprintf(at, room, "CBEN_ENDEDITW id %d from %s: fChanged %d iNewSelection %d text \"%ls\" iWhy %d", (int)hdr->idFrom, role(hdr->hwndFrom), e->fChanged,
                      e->iNewSelection, e->szText, e->iWhy);
        } else if (code == CBEN_ENDEDITA) {
            NMCBEENDEDITA *e = (NMCBEENDEDITA *)lp;
            _snprintf(at, room, "CBEN_ENDEDITA id %d from %s: fChanged %d iNewSelection %d text \"%s\" iWhy %d", (int)hdr->idFrom, role(hdr->hwndFrom), e->fChanged,
                      e->iNewSelection, e->szText, e->iWhy);
        } else if (code == CBEN_INSERTITEM || code == CBEN_DELETEITEM || code == CBEN_GETDISPINFOW) {
            NMCOMBOBOXEXW *e = (NMCOMBOBOXEXW *)lp;
            _snprintf(at, room, "%s id %d from %s: mask %x iItem %d iImage %d iSelectedImage %d iOverlay %d iIndent %d lParam %s",
                      code == CBEN_INSERTITEM ? "CBEN_INSERTITEM" : code == CBEN_DELETEITEM ? "CBEN_DELETEITEM" : "CBEN_GETDISPINFOW", (int)hdr->idFrom, role(hdr->hwndFrom),
                      e->ceItem.mask, (int)e->ceItem.iItem, e->ceItem.iImage, e->ceItem.iSelectedImage, e->ceItem.iOverlay, e->ceItem.iIndent, value(e->ceItem.lParam));
        } else {
            _snprintf(at, room, "%s id %d from %s", code == CBEN_BEGINEDIT ? "CBEN_BEGINEDIT" : code == CBEN_DRAGBEGINW ? "CBEN_DRAGBEGINW" : value(code), (int)hdr->idFrom,
                      role(hdr->hwndFrom));
        }
    } else if (m == WM_DRAWITEM && lp) {
        DRAWITEMSTRUCT *d = (DRAWITEMSTRUCT *)lp;
        _snprintf(at, room, "wParam %s: CtlType %u CtlID %u itemID %d itemAction %x itemState %x from %s rcItem %ld,%ld %ldx%ld itemData %s", value(wp), d->CtlType, d->CtlID,
                  (int)d->itemID, d->itemAction, d->itemState, role(d->hwndItem), d->rcItem.left, d->rcItem.top, d->rcItem.right - d->rcItem.left,
                  d->rcItem.bottom - d->rcItem.top, value(d->itemData));
    } else if (m == WM_MEASUREITEM && lp) {
        MEASUREITEMSTRUCT *d = (MEASUREITEMSTRUCT *)lp;
        _snprintf(at, room, "wParam %s: CtlType %u CtlID %u itemID %d %ux%u itemData %s", value(wp), d->CtlType, d->CtlID, (int)d->itemID, d->itemWidth, d->itemHeight,
                  value(d->itemData));
    } else if (m == WM_DELETEITEM && lp) {
        DELETEITEMSTRUCT *d = (DELETEITEMSTRUCT *)lp;
        _snprintf(at, room, "wParam %s: CtlType %u CtlID %u itemID %d from %s itemData %s", value(wp), d->CtlType, d->CtlID, (int)d->itemID, role(d->hwndItem),
                  value(d->itemData));
    } else if (m >= 0x0132 && m <= 0x0138) {
        _snprintf(at, room, "for %s", role((HWND)lp));
    } else if (m == WM_SETTEXT) {
        _snprintf(at, room, "\"%ls\"", lp ? (const wchar_t *)lp : L"(null)");
    } else if (m == WM_SETFONT) {
        _snprintf(at, room, "%s %s", wp ? "a font" : "0", value(lp));
    } else if (m == WM_SETFOCUS || m == WM_KILLFOCUS) {
        _snprintf(at, room, "%s", role((HWND)wp));
    } else if (m == WM_LBUTTONDOWN || m == WM_LBUTTONUP) {
        _snprintf(at, room, "%x at %d,%d", (unsigned)wp, (int)(short)LOWORD(lp), (int)(short)HIWORD(lp));
    } else if (m == WM_KEYDOWN || m == WM_KEYUP || m == WM_CHAR) {
        _snprintf(at, room, "0x%x", (unsigned)wp);
    } else if ((m == CBEM_INSERTITEMW || m == CBEM_SETITEMW || m == CBEM_GETITEMW) && lp) {
        COMBOBOXEXITEMW *e = (COMBOBOXEXITEMW *)lp;
        _snprintf(at, room, "mask %x iItem %d", e->mask, (int)e->iItem);
    } else if (m == WM_PAINT || m == WM_ERASEBKGND || m == WM_CREATE || m == CB_GETCOMBOBOXINFO || m == CB_GETDROPPEDCONTROLRECT) {
        at[-1] = 0;
    } else {
        _snprintf(at, room, "%s %s", value((LONG_PTR)wp), value(lp));
    }
}

static int enter(HWND h, UINT m, WPARAM wp, LPARAM lp)
{
    if (g_count >= MAX_TRACE || g_sp >= 128)
        return 0;
    g_trace[g_count].depth = g_depth;
    memset(g_trace[g_count].text, 0, sizeof g_trace[g_count].text);
    describe(g_trace[g_count].text, h, m, wp, lp);
    g_stack[g_sp].index = g_count;
    g_stack[g_sp].hwnd = h;
    g_stack[g_sp].message = m;
    g_sp++;
    g_count++;
    g_depth++;
    return 1;
}

static void leave(HWND h, UINT m, LPARAM lp, const char *answer)
{
    char *text;
    size_t n;
    if (!g_sp || g_stack[g_sp - 1].hwnd != h || g_stack[g_sp - 1].message != m)
        return;
    g_sp--;
    g_depth--;
    text = g_trace[g_stack[g_sp].index].text;
    n = strlen(text);
    if (m == WM_MEASUREITEM && lp)
        _snprintf(text + n, 398 - n, " -> %ux%u: %s", ((MEASUREITEMSTRUCT *)lp)->itemWidth, ((MEASUREITEMSTRUCT *)lp)->itemHeight, answer);
    else
        _snprintf(text + n, 398 - n, ": %s", answer);
}

static LRESULT CALLBACK before(int code, WPARAM wp, LPARAM lp)
{
    if (code == HC_ACTION && !g_quiet) {
        CWPSTRUCT *c = (CWPSTRUCT *)lp;
        if (allowed(c->hwnd, c->message))
            enter(c->hwnd, c->message, c->wParam, c->lParam);
    }
    return CallNextHookEx(NULL, code, wp, lp);
}

static LRESULT CALLBACK after(int code, WPARAM wp, LPARAM lp)
{
    if (code == HC_ACTION && !g_quiet) {
        CWPRETSTRUCT *c = (CWPRETSTRUCT *)lp;
        leave(c->hwnd, c->message, c->lParam, (c->message >= 0x0132 && c->message <= 0x0138) ? (c->lResult ? "a brush" : "0") : value(c->lResult));
    }
    return CallNextHookEx(NULL, code, wp, lp);
}

static void pump(void)
{
    MSG m;
    while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) {
        int logged = !g_quiet && m.hwnd && allowed(m.hwnd, m.message) && enter(m.hwnd, m.message, m.wParam, m.lParam);
        DispatchMessageW(&m);
        if (logged)
            leave(m.hwnd, m.message, 0, "posted");
    }
}

static void begin(const char *action)
{
    g_action = action;
    g_count = 0;
    g_sp = 0;
    g_depth = 0;
    g_quiet = 0;
}

static void show(void)
{
    int i;
    pump();
    g_quiet = 1;
    printf("  %s:%s\n", g_action, g_count ? "" : " no message");
    for (i = 0; i < g_count; i++)
        printf("    %*s%s\n", g_trace[i].depth * 2, "", g_trace[i].text);
    if (g_count >= MAX_TRACE)
        printf("    (more)\n");
    g_count = 0;
    fflush(stdout);
}

static DWORD WINAPI give_up(void *param)
{
    (void)param;
    Sleep(180000);
    printf("stuck in: %s\n", g_action);
    fflush(stdout);
    ExitProcess(3);
}

/* ── what the windows are ──────────────────────────────────────────────── */

static void find_windows(void)
{
    COMBOBOXINFO info;
    memset(&info, 0, sizeof info);
    info.cbSize = sizeof info;
    g_combo = (HWND)SendMessageW(g_ex, CBEM_GETCOMBOCONTROL, 0, 0);
    g_edit = (HWND)SendMessageW(g_ex, CBEM_GETEDITCONTROL, 0, 0);
    g_list = NULL;
    if (g_combo && GetComboBoxInfo(g_combo, &info))
        g_list = info.hwndList;
}

static void in_ex(HWND h, RECT *r)
{
    GetWindowRect(h, r);
    MapWindowPoints(NULL, g_ex, (POINT *)r, 2);
}

static void tree(const char *what, HWND h, int depth)
{
    HWND c;
    for (c = GetWindow(h, GW_CHILD); c; c = GetWindow(c, GW_HWNDNEXT)) {
        RECT r;
        wchar_t cls[64] = L"";
        GetClassNameW(c, cls, 64);
        in_ex(c, &r);
        printf("  %s: child depth %d %ls id %d at %ld,%ld %ldx%ld style %08lx exstyle %08lx%s%s%s\n", what, depth, cls, GetDlgCtrlID(c), r.left, r.top, r.right - r.left,
               r.bottom - r.top, (unsigned long)GetWindowLongW(c, GWL_STYLE), (unsigned long)GetWindowLongW(c, GWL_EXSTYLE), c == g_combo ? ", CBEM_GETCOMBOCONTROL" : "",
               c == g_edit ? ", CBEM_GETEDITCONTROL" : "", c == g_list ? ", the list" : "");
        tree(what, c, depth + 1);
    }
}

static void info_line(const char *what, const char *of, HWND h, int by_message)
{
    COMBOBOXINFO info;
    BOOL ok;
    DWORD error;
    if (!h)
        return;
    memset(&info, 0, sizeof info);
    info.cbSize = sizeof info;
    SetLastError(0);
    ok = by_message ? (BOOL)SendMessageW(h, CB_GETCOMBOBOXINFO, 0, (LPARAM)&info) : GetComboBoxInfo(h, &info);
    error = GetLastError();
    if (!ok) {
        printf("  %s: %s of the %s: fails, error %lu\n", what, by_message ? "CB_GETCOMBOBOXINFO" : "GetComboBoxInfo", of, error);
        return;
    }
    printf("  %s: %s of the %s: item %ld,%ld %ldx%ld button %ld,%ld %ldx%ld stateButton %lx hwndCombo %s hwndItem %s hwndList %s\n", what,
           by_message ? "CB_GETCOMBOBOXINFO" : "GetComboBoxInfo", of, info.rcItem.left, info.rcItem.top, info.rcItem.right - info.rcItem.left,
           info.rcItem.bottom - info.rcItem.top, info.rcButton.left, info.rcButton.top, info.rcButton.right - info.rcButton.left, info.rcButton.bottom - info.rcButton.top,
           info.stateButton, role(info.hwndCombo), !info.hwndItem ? "none" : info.hwndItem == g_edit ? "the CBEM_GETEDITCONTROL edit" : role(info.hwndItem),
           role(info.hwndList));
}

static void windows_lines(const char *what)
{
    RECT r, c;
    find_windows();
    GetWindowRect(g_ex, &r);
    MapWindowPoints(NULL, g_top, (POINT *)&r, 2);
    GetClientRect(g_ex, &c);
    printf("  %s: ComboBoxEx32 id %d at %ld,%ld %ldx%ld client %ldx%ld style %08lx exstyle %08lx, CBEM_GETCOMBOCONTROL %s, CBEM_GETEDITCONTROL %s\n", what, GetDlgCtrlID(g_ex),
           r.left, r.top, r.right - r.left, r.bottom - r.top, c.right, c.bottom, (unsigned long)GetWindowLongW(g_ex, GWL_STYLE), (unsigned long)GetWindowLongW(g_ex, GWL_EXSTYLE),
           role(g_combo), role(g_edit));
    tree(what, g_ex, 1);
    if (g_list && GetParent(g_list) != g_combo) {
        in_ex(g_list, &r);
        printf("  %s: the list ComboLBox id %d at %ld,%ld %ldx%ld style %08lx exstyle %08lx visible %d, GetParent %s, owner %s\n", what, GetDlgCtrlID(g_list), r.left, r.top,
               r.right - r.left, r.bottom - r.top, (unsigned long)GetWindowLongW(g_list, GWL_STYLE), (unsigned long)GetWindowLongW(g_list, GWL_EXSTYLE),
               IsWindowVisible(g_list), role(GetParent(g_list)), role(GetWindow(g_list, GW_OWNER)));
    }
    if (g_combo)
        printf("  %s: CB_GETITEMHEIGHT -1 comboex %ld combo %ld, 0 comboex %ld combo %ld\n", what, (long)SendMessageW(g_ex, CB_GETITEMHEIGHT, (WPARAM)-1, 0),
               (long)SendMessageW(g_combo, CB_GETITEMHEIGHT, (WPARAM)-1, 0), (long)SendMessageW(g_ex, CB_GETITEMHEIGHT, 0, 0), (long)SendMessageW(g_combo, CB_GETITEMHEIGHT, 0, 0));
    fflush(stdout);
}

static void infos(const char *what)
{
    info_line(what, "comboex", g_ex, 0);
    info_line(what, "comboex", g_ex, 1);
    info_line(what, "combo", g_combo, 0);
    info_line(what, "combo", g_combo, 1);
    info_line(what, "edit", g_edit, 0);
    fflush(stdout);
}

static const char *against(const wchar_t *text, const wchar_t *first)
{
    return !text[0] ? "empty" : !lstrcmpW(text, first) ? "the same" : "other";
}

static void state(const char *what)
{
    wchar_t a[64], b[64], c[64];
    memset(a, 0, sizeof a);
    memset(b, 0, sizeof b);
    memset(c, 0, sizeof c);
    SendMessageW(g_ex, WM_GETTEXT, 60, (LPARAM)a);
    if (g_combo)
        SendMessageW(g_combo, WM_GETTEXT, 60, (LPARAM)b);
    if (g_edit)
        SendMessageW(g_edit, WM_GETTEXT, 60, (LPARAM)c);
    printf("  %s: CB_GETCURSEL comboex %ld combo %ld, CB_GETCOUNT comboex %ld combo %ld, text comboex \"%ls\" combo %s edit %s, dropped comboex %ld combo %ld, focus %s, "
           "CBEM_HASEDITCHANGED %ld\n",
           what, (long)SendMessageW(g_ex, CB_GETCURSEL, 0, 0), g_combo ? (long)SendMessageW(g_combo, CB_GETCURSEL, 0, 0) : -9, (long)SendMessageW(g_ex, CB_GETCOUNT, 0, 0),
           g_combo ? (long)SendMessageW(g_combo, CB_GETCOUNT, 0, 0) : -9, a, against(b, a), g_edit ? against(c, a) : "none", (long)SendMessageW(g_ex, CB_GETDROPPEDSTATE, 0, 0),
           g_combo ? (long)SendMessageW(g_combo, CB_GETDROPPEDSTATE, 0, 0) : -9, role(GetFocus()), (long)SendMessageW(g_ex, CBEM_HASEDITCHANGED, 0, 0));
    fflush(stdout);
}

static void edit_line(const char *what)
{
    RECT r;
    if (!g_edit)
        return;
    in_ex(g_edit, &r);
    printf("  %s: edit at %ld,%ld %ldx%ld\n", what, r.left, r.top, r.right - r.left, r.bottom - r.top);
}

static LRESULT insert(int index, const wchar_t *text, int image, int selected, int overlay, int indent, LPARAM data)
{
    COMBOBOXEXITEMW item;
    memset(&item, 0, sizeof item);
    item.mask = CBEIF_TEXT | CBEIF_IMAGE | CBEIF_SELECTEDIMAGE | CBEIF_INDENT | CBEIF_LPARAM | (overlay ? CBEIF_OVERLAY : 0);
    item.iItem = index;
    item.pszText = (wchar_t *)text;
    item.iImage = image;
    item.iSelectedImage = selected;
    item.iOverlay = overlay;
    item.iIndent = indent;
    item.lParam = data;
    return SendMessageW(g_ex, CBEM_INSERTITEMW, 0, (LPARAM)&item);
}

/* One plain combo box message sent to the control, then to its ComboBox. */
static void both(const char *name, UINT message, WPARAM wp, LPARAM lp, int text_out)
{
    wchar_t a[64], b[64];
    LRESULT ra, rb = -9;
    char action[100];
    memset(a, 0, sizeof a);
    memset(b, 0, sizeof b);
    _snprintf(action, 99, "%s to the comboex", name);
    action[99] = 0;
    begin(action);
    ra = SendMessageW(g_ex, message, wp, text_out ? (LPARAM)a : lp);
    show();
    if (g_combo) {
        g_quiet = 1;
        rb = SendMessageW(g_combo, message, wp, text_out ? (LPARAM)b : lp);
    }
    if (text_out)
        printf("  %s: comboex %s \"%ls\", combo %s %s\n", name, value(ra), a, value(rb), against(b, a));
    else
        printf("  %s: comboex %s, combo %s\n", name, value(ra), value(rb));
    fflush(stdout);
}

static LRESULT CALLBACK eater(HWND h, UINT m, WPARAM wp, LPARAM lp)
{
    if (m == g_eat && (m != WM_KEYDOWN || wp == VK_RETURN))
        return 0;
    return CallWindowProcW(g_old, h, m, wp, lp);
}

static void eat(HWND h, UINT message)
{
    g_eat = message;
    g_old = (WNDPROC)SetWindowLongPtrW(h, GWLP_WNDPROC, (LONG_PTR)eater);
}

static void eat_no_more(HWND h)
{
    SetWindowLongPtrW(h, GWLP_WNDPROC, (LONG_PTR)g_old);
}

static void click(const char *what, HWND h, int x, int y)
{
    begin(what);
    SendMessageW(h, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(x, y));
    SendMessageW(h, WM_LBUTTONUP, 0, MAKELPARAM(x, y));
    show();
}

static void round_of(const char *name, DWORD style, int height, HFONT font, HIMAGELIST images)
{
    HWND target;
    RECT r;
    COMBOBOXINFO info;
    int i;
    static const DWORD ex_styles[] = {CBES_EX_NOEDITIMAGE, CBES_EX_NOEDITIMAGEINDENT, CBES_EX_PATHWORDBREAKPROC, CBES_EX_NOSIZELIMIT, CBES_EX_CASESENSITIVE};
    static const char *ex_names[] = {"CBES_EX_NOEDITIMAGE", "CBES_EX_NOEDITIMAGEINDENT", "CBES_EX_PATHWORDBREAKPROC", "CBES_EX_NOSIZELIMIT", "CBES_EX_CASESENSITIVE"};

    printf("round %s: style %08lx, height %d\n", name, (unsigned long)(WS_CHILD | WS_VISIBLE | style), height);
    g_ex = g_combo = g_edit = g_list = NULL;
    begin("made");
    g_ex = CreateWindowExW(0, WC_COMBOBOXEXW, L"", WS_CHILD | WS_VISIBLE | style, 10, 10, 246, height, g_top, (HMENU)(INT_PTR)77, GetModuleHandleW(NULL), NULL);
    show();
    if (!g_ex) {
        printf("  no window: %lu\n", GetLastError());
        return;
    }
    windows_lines("made");
    begin("WM_SETFONT to the comboex");
    SendMessageW(g_ex, WM_SETFONT, (WPARAM)font, TRUE);
    show();
    windows_lines("with the font");
    infos("with the font");

    begin("CBEM_SETIMAGELIST");
    SendMessageW(g_ex, CBEM_SETIMAGELIST, 0, (LPARAM)images);
    show();
    windows_lines("with the images");
    begin("CBEM_INSERTITEMW alpha, image 0, selected image 1");
    insert(-1, L"alpha", 0, 1, 0, 0, 0);
    show();
    g_quiet = 1;
    printf("  inserting: beta %ld, gamma %ld, delta at 0 %ld\n", (long)insert(-1, L"beta", 1, 1, 0, 1, 0), (long)insert(-1, L"gamma", 2, 2, 1, 2, 0x1234),
           (long)insert(0, L"delta", 0, 0, 0, 0, 0x55));
    state("with four items");

    /* The plain messages, of the control and of its ComboBox. */
    both("CB_GETCOUNT", CB_GETCOUNT, 0, 0, 0);
    both("CB_GETLBTEXTLEN 2", CB_GETLBTEXTLEN, 2, 0, 0);
    both("CB_GETLBTEXT 2", CB_GETLBTEXT, 2, 0, 1);
    both("CB_GETITEMDATA 3", CB_GETITEMDATA, 3, 0, 0);
    both("CB_GETITEMDATA 1", CB_GETITEMDATA, 1, 0, 0);
    both("CB_FINDSTRINGEXACT beta", CB_FINDSTRINGEXACT, (WPARAM)-1, (LPARAM)L"beta", 0);
    both("CB_FINDSTRINGEXACT BETA", CB_FINDSTRINGEXACT, (WPARAM)-1, (LPARAM)L"BETA", 0);
    both("CB_FINDSTRING ga", CB_FINDSTRING, (WPARAM)-1, (LPARAM)L"ga", 0);
    both("CB_GETDROPPEDSTATE", CB_GETDROPPEDSTATE, 0, 0, 0);
    both("CB_GETEDITSEL", CB_GETEDITSEL, 0, 0, 0);
    both("CB_LIMITTEXT 5", CB_LIMITTEXT, 5, 0, 0);
    if (g_edit)
        printf("  the edit's EM_GETLIMITTEXT: %ld\n", (long)SendMessageW(g_edit, EM_GETLIMITTEXT, 0, 0));
    both("CB_LIMITTEXT 0", CB_LIMITTEXT, 0, 0, 0);
    both("WM_GETTEXTLENGTH", WM_GETTEXTLENGTH, 0, 0, 0);
    both("WM_GETFONT", WM_GETFONT, 0, 0, 0);

    /* Selecting. */
    begin("CB_SETCURSEL 2 to the comboex");
    SendMessageW(g_ex, CB_SETCURSEL, 2, 0);
    show();
    state("after it");
    edit_line("after it");
    begin("CB_SETCURSEL 3 to the combo");
    if (g_combo)
        SendMessageW(g_combo, CB_SETCURSEL, 3, 0);
    show();
    state("after it");
    edit_line("after it");
    begin("WM_SETTEXT typed to the comboex");
    printf("  its answer: %ld\n", (long)SendMessageW(g_ex, WM_SETTEXT, 0, (LPARAM)L"typed"));
    show();
    state("after it");
    begin("WM_SETTEXT direct to the combo");
    if (g_combo)
        printf("  its answer: %ld\n", (long)SendMessageW(g_combo, WM_SETTEXT, 0, (LPARAM)L"direct"));
    show();
    state("after it");
    begin("CB_SELECTSTRING gamma to the comboex");
    printf("  its answer: %ld\n", (long)SendMessageW(g_ex, CB_SELECTSTRING, (WPARAM)-1, (LPARAM)L"gamma"));
    show();
    state("after it");

    /* Painting. */
    begin("the comboex painted whole");
    RedrawWindow(g_ex, NULL, NULL, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW);
    show();

    /* The focus and the keys. */
    begin("SetFocus(comboex)");
    SetFocus(g_ex);
    show();
    state("after it");
    begin("SetFocus(parent)");
    SetFocus(g_top);
    show();
    begin("SetFocus(combo)");
    SetFocus(g_combo);
    show();
    state("after it");
    target = g_edit ? g_edit : g_combo;
    begin("SetFocus(edit, or the combo without one)");
    SetFocus(target);
    show();
    state("after it");
    begin("WM_CHAR b to the focus");
    SendMessageW(GetFocus(), WM_CHAR, 'b', 0);
    show();
    state("after it");
    begin("WM_CHAR e to the focus");
    SendMessageW(GetFocus(), WM_CHAR, 'e', 0);
    show();
    state("after it");
    begin("WM_KEYDOWN VK_RETURN to the focus");
    SendMessageW(GetFocus(), WM_KEYDOWN, VK_RETURN, 0);
    show();
    state("after it");
    if (g_edit) {
        begin("WM_SETTEXT beta to the edit");
        SendMessageW(g_edit, WM_SETTEXT, 0, (LPARAM)L"beta");
        show();
        state("after it");
        begin("WM_KEYDOWN VK_RETURN to the focus again");
        SendMessageW(GetFocus(), WM_KEYDOWN, VK_RETURN, 0);
        show();
        state("after it");
    }
    begin("WM_KEYDOWN VK_DOWN to the focus");
    SendMessageW(GetFocus(), WM_KEYDOWN, VK_DOWN, 0);
    show();
    state("after it");
    begin("WM_CHAR x to the focus");
    SendMessageW(GetFocus(), WM_CHAR, 'x', 0);
    show();
    begin("WM_KEYDOWN VK_ESCAPE to the focus");
    SendMessageW(GetFocus(), WM_KEYDOWN, VK_ESCAPE, 0);
    show();
    state("after it");
    begin("WM_CHAR y to the focus, then SetFocus(parent)");
    SendMessageW(GetFocus(), WM_CHAR, 'y', 0);
    SetFocus(g_top);
    show();
    state("after it");

    /* A subclass that swallows a message. */
    if (g_edit) {
        SetFocus(g_edit);
        SendMessageW(g_edit, WM_CHAR, 'q', 0);
        eat(g_edit, WM_KEYDOWN);
        begin("VK_RETURN to the edit whose subclass swallows it");
        SendMessageW(g_edit, WM_KEYDOWN, VK_RETURN, 0);
        show();
        eat_no_more(g_edit);
        state("after it");
        eat(g_combo, WM_COMMAND);
        begin("WM_CHAR z to the edit, the combo's subclass swallowing WM_COMMAND");
        SendMessageW(g_edit, WM_CHAR, 'z', 0);
        show();
        eat_no_more(g_combo);
        state("after it");
        eat(g_ex, WM_COMMAND);
        begin("WM_CHAR z to the edit, the comboex's subclass swallowing WM_COMMAND");
        SendMessageW(g_edit, WM_CHAR, 'z', 0);
        show();
        eat_no_more(g_ex);
        state("after it");
        SendMessageW(g_edit, WM_KEYDOWN, VK_RETURN, 0);
    }
    eat(g_ex, WM_DRAWITEM);
    begin("painted, the comboex's subclass swallowing WM_DRAWITEM");
    RedrawWindow(g_ex, NULL, NULL, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW);
    show();
    eat_no_more(g_ex);

    /* The list. */
    SetFocus(target);
    begin("CB_SHOWDROPDOWN 1 to the comboex");
    SendMessageW(g_ex, CB_SHOWDROPDOWN, 1, 0);
    show();
    state("after it");
    windows_lines("dropped");
    memset(&r, 0, sizeof r);
    SendMessageW(g_ex, CB_GETDROPPEDCONTROLRECT, 0, (LPARAM)&r);
    MapWindowPoints(NULL, g_ex, (POINT *)&r, 2);
    printf("  CB_GETDROPPEDCONTROLRECT of the comboex: %ld,%ld %ldx%ld\n", r.left, r.top, r.right - r.left, r.bottom - r.top);
    if (g_combo) {
        memset(&r, 0, sizeof r);
        SendMessageW(g_combo, CB_GETDROPPEDCONTROLRECT, 0, (LPARAM)&r);
        MapWindowPoints(NULL, g_ex, (POINT *)&r, 2);
        printf("  CB_GETDROPPEDCONTROLRECT of the combo: %ld,%ld %ldx%ld\n", r.left, r.top, r.right - r.left, r.bottom - r.top);
    }
    if (g_list) {
        begin("the list painted whole");
        RedrawWindow(g_list, NULL, NULL, RDW_INVALIDATE | RDW_ERASE | RDW_UPDATENOW);
        show();
        memset(&r, 0, sizeof r);
        SendMessageW(g_list, LB_GETITEMRECT, 1, (LPARAM)&r);
        printf("  the list's item 1: %ld,%ld %ldx%ld\n", r.left, r.top, r.right - r.left, r.bottom - r.top);
        click("a click on the list's item 1", g_list, (r.left + r.right) / 2, (r.top + r.bottom) / 2);
        state("after it");
    }
    begin("CB_SHOWDROPDOWN 1 to the combo");
    if (g_combo)
        SendMessageW(g_combo, CB_SHOWDROPDOWN, 1, 0);
    show();
    state("after it");
    begin("WM_KEYDOWN VK_DOWN to the focus, the list dropped");
    SendMessageW(GetFocus(), WM_KEYDOWN, VK_DOWN, 0);
    show();
    state("after it");
    begin("CB_SHOWDROPDOWN 0 to the combo");
    if (g_combo)
        SendMessageW(g_combo, CB_SHOWDROPDOWN, 0, 0);
    show();
    state("after it");
    memset(&info, 0, sizeof info);
    info.cbSize = sizeof info;
    if (g_combo && GetComboBoxInfo(g_combo, &info) && info.rcButton.right > info.rcButton.left) {
        click("a click on the combo's button", g_combo, (info.rcButton.left + info.rcButton.right) / 2, (info.rcButton.top + info.rcButton.bottom) / 2);
        state("after it");
        begin("WM_KEYDOWN VK_ESCAPE to the focus, the list dropped");
        SendMessageW(GetFocus(), WM_KEYDOWN, VK_ESCAPE, 0);
        show();
        state("after it");
        begin("CB_SHOWDROPDOWN 0 to the comboex");
        SendMessageW(g_ex, CB_SHOWDROPDOWN, 0, 0);
        show();
        state("after it");
    }

    /* The extended styles. */
    for (i = 0; i < 5; i++) {
        LRESULT before_it = SendMessageW(g_ex, CBEM_SETEXTENDEDSTYLE, 0, ex_styles[i]);
        printf("  CBEM_SETEXTENDEDSTYLE 0 %s: answers %lx, CBEM_GETEXTENDEDSTYLE %lx\n", ex_names[i], (unsigned long)before_it,
               (unsigned long)SendMessageW(g_ex, CBEM_GETEXTENDEDSTYLE, 0, 0));
        edit_line(ex_names[i]);
    }
    printf("  CBEM_SETEXTENDEDSTYLE mask CBES_EX_NOEDITIMAGE, 0: answers %lx, CBEM_GETEXTENDEDSTYLE %lx\n",
           (unsigned long)SendMessageW(g_ex, CBEM_SETEXTENDEDSTYLE, CBES_EX_NOEDITIMAGE, 0), (unsigned long)SendMessageW(g_ex, CBEM_GETEXTENDEDSTYLE, 0, 0));
    SendMessageW(g_ex, CBEM_SETEXTENDEDSTYLE, 0, 0);
    edit_line("no extended style");

    /* Adding and deleting. */
    /* (Not to the combo: its items' data are the control's own, and the
     * program ends in the control with another value there.) */
    begin("CB_SETITEMDATA 1 77 to the comboex");
    printf("  its answer: %ld\n", (long)SendMessageW(g_ex, CB_SETITEMDATA, 1, 77));
    show();
    both("CB_GETITEMDATA 1", CB_GETITEMDATA, 1, 0, 0);
    begin("CBEM_DELETEITEM 0");
    printf("  its answer: %ld\n", (long)SendMessageW(g_ex, CBEM_DELETEITEM, 0, 0));
    show();
    state("after it");
    both("CB_GETLBTEXT 1", CB_GETLBTEXT, 1, 0, 1);
    begin("CB_RESETCONTENT to the comboex");
    SendMessageW(g_ex, CB_RESETCONTENT, 0, 0);
    show();
    state("after it");
    g_quiet = 1;
    insert(-1, L"last", 0, 0, 0, 0, 9);

    begin("EnableWindow(comboex, FALSE)");
    EnableWindow(g_ex, FALSE);
    show();
    printf("  enabled: comboex %d combo %d edit %d\n", IsWindowEnabled(g_ex), g_combo ? IsWindowEnabled(g_combo) : -9, g_edit ? IsWindowEnabled(g_edit) : -9);
    begin("DestroyWindow(comboex)");
    DestroyWindow(g_ex);
    show();
    g_ex = g_combo = g_edit = g_list = NULL;
}

typedef struct {
    DWORD size, major, minor, build, platform;
} VERSION_OF_DLL;

/* One message that might end the program, in a run of its own: a
 * CBS_DROPDOWN control with two items, the message, then what it holds. */
static void risk(const wchar_t *which, HFONT font)
{
    wchar_t text[64];
    LRESULT answer = -9;
    int i, count;
    printf("risk %ls\n", which);
    fflush(stdout);
    g_ex = CreateWindowExW(0, WC_COMBOBOXEXW, L"", WS_CHILD | WS_VISIBLE | CBS_DROPDOWN | CBS_AUTOHSCROLL, 10, 10, 246, 241, g_top, (HMENU)(INT_PTR)77,
                           GetModuleHandleW(NULL), NULL);
    SendMessageW(g_ex, WM_SETFONT, (WPARAM)font, TRUE);
    find_windows();
    insert(-1, L"alpha", 0, 0, 0, 0, 0x11);
    insert(-1, L"beta", 0, 0, 0, 0, 0x22);
    begin("the message");
    if (!lstrcmpW(which, L"addstring-comboex"))
        answer = SendMessageW(g_ex, CB_ADDSTRING, 0, (LPARAM)L"plain");
    else if (!lstrcmpW(which, L"insertstring-comboex"))
        answer = SendMessageW(g_ex, CB_INSERTSTRING, 0, (LPARAM)L"plain");
    else if (!lstrcmpW(which, L"deletestring-combo"))
        answer = SendMessageW(g_combo, CB_DELETESTRING, 0, 0);
    else if (!lstrcmpW(which, L"resetcontent-combo"))
        answer = SendMessageW(g_combo, CB_RESETCONTENT, 0, 0);
    else if (!lstrcmpW(which, L"addstring-combo"))
        answer = SendMessageW(g_combo, CB_ADDSTRING, 0, (LPARAM)L"plain");
    else if (!lstrcmpW(which, L"setitemdata-combo"))
        answer = SendMessageW(g_combo, CB_SETITEMDATA, 1, 77);
    show();
    printf("  its answer: %s\n", value(answer));
    fflush(stdout);
    state("after it");
    count = (int)SendMessageW(g_ex, CB_GETCOUNT, 0, 0);
    for (i = 0; i < count && i < 4; i++) {
        memset(text, 0, sizeof text);
        answer = SendMessageW(g_ex, CB_GETLBTEXT, i, (LPARAM)text);
        printf("  item %d: CB_GETLBTEXT of the comboex %s \"%ls\", CB_GETITEMDATA %s\n", i, value(answer), answer > 0 && answer < 60 ? text : L"", value(SendMessageW(g_ex, CB_GETITEMDATA, i, 0)));
        fflush(stdout);
    }
    RedrawWindow(g_ex, NULL, NULL, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW);
    SendMessageW(g_ex, CB_SETCURSEL, count - 1, 0);
    state("the last item selected");
    DestroyWindow(g_ex);
    printf("  survived\n");
}

int wmain(int argc, wchar_t **argv)
{
    WNDCLASSW wc;
    INITCOMMONCONTROLSEX icc;
    HFONT font = CreateFontW(-11, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"MS Shell Dlg");
    HIMAGELIST images;
    HBITMAP bitmap;
    HRESULT(WINAPI * version)(VERSION_OF_DLL *);
    VERSION_OF_DLL v;
    int i;

    icc.dwSize = sizeof icc;
    icc.dwICC = ICC_USEREX_CLASSES | ICC_STANDARD_CLASSES;
    InitCommonControlsEx(&icc);
    memset(&v, 0, sizeof v);
    v.size = sizeof v;
    version = (HRESULT(WINAPI *)(VERSION_OF_DLL *))GetProcAddress(GetModuleHandleW(L"comctl32.dll"), "DllGetVersion");
    if (version)
        version(&v);
    printf("program cbex2362: comctl32 %lu.%lu, pointer %d bytes, DPI %d\n", v.major, v.minor, (int)sizeof(void *), GetDeviceCaps(GetDC(NULL), LOGPIXELSX));
    CreateThread(NULL, 0, give_up, NULL, 0, NULL);

    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"cb2362top";
    wc.hbrBackground = (HBRUSH)(COLOR_BTNFACE + 1);
    RegisterClassW(&wc);
    g_top = CreateWindowExW(0, L"cb2362top", L"", WS_POPUP | WS_VISIBLE, 0, 0, 400, 300, NULL, NULL, wc.hInstance, NULL);
    SetForegroundWindow(g_top);
    images = ImageList_Create(16, 16, ILC_COLOR32, 3, 0);
    for (i = 0; i < 3; i++) {
        bitmap = CreateBitmap(16, 16, 1, 32, NULL);
        ImageList_Add(images, bitmap, NULL);
        DeleteObject(bitmap);
    }
    ImageList_SetOverlayImage(images, 2, 1);
    SetWindowsHookExW(WH_CALLWNDPROC, before, NULL, GetCurrentThreadId());
    SetWindowsHookExW(WH_CALLWNDPROCRET, after, NULL, GetCurrentThreadId());
    pump();

    if (argc > 1) {
        risk(argv[1], font);
        return 0;
    }
    round_of("d CBS_DROPDOWN | CBS_AUTOHSCROLL", CBS_DROPDOWN | CBS_AUTOHSCROLL, 241, font, images);
    round_of("l CBS_DROPDOWNLIST", CBS_DROPDOWNLIST, 241, font, images);
    round_of("s CBS_SIMPLE", CBS_SIMPLE, 120, font, images);
    printf("end of cbex2362\n");
    return 0;
}
