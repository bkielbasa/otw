/* font2466: what comdlg32's Font dialog (ChooseFontW/A) is and answers
 * (#2466): its controls at WM_INITDIALOG as a CF_ENABLEHOOK hook finds
 * them (ids, classes, styles, places, lists, selections), what each flag
 * does to them, the LOGFONT, iPointSize, nFontType, rgbColors and Flags a
 * choice leaves, the errors CommDlgExtendedError reports, the
 * WM_CHOOSEFONT_* messages, and what the hook is sent.
 *
 *   cl /nologo /W3 /MT font2466.c user32.lib gdi32.lib comdlg32.lib
 *   font2466.exe list          the cases' names
 *   font2466.exe CASE          one case (a process each)
 *
 * The dialog is driven by messages from its own thread (from a timer the
 * hook sets at WM_INITDIALOG), never by input. A message box the
 * dialog brings up is reported and closed by a watcher thread.
 */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <commdlg.h>
#include <dlgs.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>

#define DRIVE_TIMER 0x2466
#ifndef WM_CHOOSEFONT_GETLOGFONT
#define WM_CHOOSEFONT_GETLOGFONT (WM_USER + 1)
#endif
#ifndef WM_CHOOSEFONT_SETLOGFONT
#define WM_CHOOSEFONT_SETLOGFONT (WM_USER + 101)
#define WM_CHOOSEFONT_SETFLAGS (WM_USER + 102)
#endif

typedef void (*Drive)(HWND);
typedef void (*Setup)(void);

static CHOOSEFONTW g_cf;
static LOGFONTW g_lf;
static CHOOSEFONTA g_cfa;
static LOGFONTA g_lfa;
static wchar_t g_style[64];
static char g_style_a[64];
static HWND volatile g_dlg;
static HWND g_owner;
static DWORD g_main_thread;
static LONG volatile g_started;
static LONG volatile g_over;
static Drive g_drive;
static int g_ansi;
static int g_swallow;
static int g_log_cmd;
static UINT g_seen[400];
static int g_seen_count;
static UINT g_help_msg;
static const wchar_t *g_pick_face;
static int g_pick_style;
static const wchar_t *g_pick_size;
static int g_pick_typed;

static void esc(const wchar_t *s, char *out, int size)
{
    int n = 0;
    for (; *s && n < size - 8; s++) {
        if (*s >= 0x20 && *s < 0x7F)
            out[n++] = (char)*s;
        else
            n += sprintf(out + n, "\\u%04x", (unsigned)*s);
    }
    out[n] = 0;
}

static void say_lf(const char *what, const LOGFONTW *lf)
{
    char face[300];
    esc(lf->lfFaceName, face, sizeof face);
    printf("%s: h=%ld w=%ld esc=%ld ori=%ld weight=%ld it=%u ul=%u so=%u cs=%u op=%u cp=%u q=%u pf=%u face=[%s]\n", what, lf->lfHeight, lf->lfWidth,
           lf->lfEscapement, lf->lfOrientation, lf->lfWeight, lf->lfItalic, lf->lfUnderline, lf->lfStrikeOut, lf->lfCharSet, lf->lfOutPrecision,
           lf->lfClipPrecision, lf->lfQuality, lf->lfPitchAndFamily, face);
}

static void say_lf_a(const char *what, const LOGFONTA *lf)
{
    printf("%s: h=%ld w=%ld esc=%ld ori=%ld weight=%ld it=%u ul=%u so=%u cs=%u op=%u cp=%u q=%u pf=%u face=[%s]\n", what, lf->lfHeight, lf->lfWidth,
           lf->lfEscapement, lf->lfOrientation, lf->lfWeight, lf->lfItalic, lf->lfUnderline, lf->lfStrikeOut, lf->lfCharSet, lf->lfOutPrecision,
           lf->lfClipPrecision, lf->lfQuality, lf->lfPitchAndFamily, lf->lfFaceName);
}

static void text_of(HWND h, char *out, int size)
{
    wchar_t text[200] = L"";
    GetWindowTextW(h, text, 100);
    esc(text, out, size);
}

static void client_rect(HWND dlg, HWND h, RECT *rc)
{
    GetWindowRect(h, rc);
    MapWindowPoints(NULL, dlg, (POINT *)rc, 2);
}

/* A combo box: its items' count, the one selected, the text in its edit;
 * with `items` each item's text and data. */
static void say_combo(HWND dlg, int id, const char *what, int items)
{
    HWND combo = GetDlgItem(dlg, id);
    char text[900];
    int count, i;
    if (!combo) {
        printf("%s combo %x: none\n", what, id);
        return;
    }
    count = (int)SendMessageW(combo, CB_GETCOUNT, 0, 0);
    text_of(combo, text, sizeof text);
    printf("%s combo %x: count=%d cursel=%d text=[%s]\n", what, id, count, (int)SendMessageW(combo, CB_GETCURSEL, 0, 0), text);
    for (i = 0; items && i < count; i++) {
        wchar_t item[300] = L"";
        if (SendMessageW(combo, CB_GETLBTEXTLEN, i, 0) < 250)
            SendMessageW(combo, CB_GETLBTEXT, i, (LPARAM)item);
        esc(item, text, sizeof text);
        printf("%s combo %x item %d: data=%08lx [%s]\n", what, id, i, (unsigned long)SendMessageW(combo, CB_GETITEMDATA, i, 0), text);
    }
}

static void say_dialog(HWND dlg)
{
    RECT rc, base = {0, 0, 4, 8}, unit = {0, 0, 100, 100};
    char text[900], cls[80];
    LOGFONTW lf;
    HFONT font = (HFONT)SendMessageW(dlg, WM_GETFONT, 0, 0);
    HWND child, focus = GetFocus();
    HDC dc = GetDC(NULL);
    printf("screen: dpi=%d %dx%d\n", GetDeviceCaps(dc, LOGPIXELSY), GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    ReleaseDC(NULL, dc);
    GetClassNameA(dlg, cls, sizeof cls);
    text_of(dlg, text, sizeof text);
    GetWindowRect(dlg, &rc);
    printf("dialog: class=%s style=%08lx ex=%08lx size=%ldx%ld unicode=%d text=[%s]\n", cls, (unsigned long)GetWindowLongW(dlg, GWL_STYLE),
           (unsigned long)GetWindowLongW(dlg, GWL_EXSTYLE), rc.right - rc.left, rc.bottom - rc.top, IsWindowUnicode(dlg), text);
    GetClientRect(dlg, &rc);
    MapDialogRect(dlg, &base);
    MapDialogRect(dlg, &unit);
    printf("dialog: client=%ldx%ld base=%ldx%ld units100=%ldx%ld\n", rc.right, rc.bottom, base.right, base.bottom, unit.right, unit.bottom);
    memset(&lf, 0, sizeof lf);
    if (font && GetObjectW(font, sizeof lf, &lf))
        say_lf("dialog font", &lf);
    else
        printf("dialog font: none\n");
    printf("dialog: focus=%x defid=%08lx owner=%d\n", focus ? GetDlgCtrlID(focus) : 0, (unsigned long)SendMessageW(dlg, DM_GETDEFID, 0, 0),
           GetWindow(dlg, GW_OWNER) != NULL);
    for (child = GetWindow(dlg, GW_CHILD); child; child = GetWindow(child, GW_HWNDNEXT)) {
        GetClassNameA(child, cls, sizeof cls);
        text_of(child, text, sizeof text);
        client_rect(dlg, child, &rc);
        printf("control %x: class=%s style=%08lx ex=%08lx at=%ld,%ld size=%ldx%ld enabled=%d text=[%s]\n", GetDlgCtrlID(child) & 0xFFFF, cls,
               (unsigned long)GetWindowLongW(child, GWL_STYLE), (unsigned long)GetWindowLongW(child, GWL_EXSTYLE), rc.left, rc.top, rc.right - rc.left,
               rc.bottom - rc.top, IsWindowEnabled(child), text);
        if (!lstrcmpiA(cls, "ComboBox")) {
            COMBOBOXINFO info;
            RECT drop;
            memset(&info, 0, sizeof info);
            info.cbSize = sizeof info;
            GetComboBoxInfo(child, &info);
            SendMessageW(child, CB_GETDROPPEDCONTROLRECT, 0, (LPARAM)&drop);
            printf("control %x combo: item=%ld,%ld,%ld,%ld edit=%d list=%d height=%ld field=%ld dropped=%ldx%ld\n", GetDlgCtrlID(child) & 0xFFFF,
                   info.rcItem.left, info.rcItem.top, info.rcItem.right, info.rcItem.bottom, info.hwndItem != NULL, info.hwndList != NULL,
                   (long)SendMessageW(child, CB_GETITEMHEIGHT, 0, 0), (long)SendMessageW(child, CB_GETITEMHEIGHT, (WPARAM)-1, 0), drop.right - drop.left,
                   drop.bottom - drop.top);
        }
        if (!lstrcmpiA(cls, "Button"))
            printf("control %x button: check=%ld\n", GetDlgCtrlID(child) & 0xFFFF, (long)SendMessageW(child, BM_GETCHECK, 0, 0));
    }
}

static void say_seen(void)
{
    int i;
    printf("hook saw %d:", g_seen_count);
    for (i = 0; i < g_seen_count; i++) {
        int run = 1;
        while (i + 1 < g_seen_count && g_seen[i + 1] == g_seen[i]) {
            run++;
            i++;
        }
        if (run > 1)
            printf(" %04x*%d", g_seen[i], run);
        else
            printf(" %04x", g_seen[i]);
    }
    printf("\n");
}

static void notify(HWND dlg, int id, int code)
{
    SendMessageW(dlg, WM_COMMAND, MAKEWPARAM(id, code), (LPARAM)GetDlgItem(dlg, id));
}

static void select_item(HWND dlg, int id, int index)
{
    SendMessageW(GetDlgItem(dlg, id), CB_SETCURSEL, index, 0);
    notify(dlg, id, CBN_SELCHANGE);
}

static int select_text(HWND dlg, int id, const wchar_t *text)
{
    int index = (int)SendMessageW(GetDlgItem(dlg, id), CB_FINDSTRINGEXACT, (WPARAM)-1, (LPARAM)text);
    if (index >= 0)
        select_item(dlg, id, index);
    return index;
}

static void type_text(HWND dlg, int id, const wchar_t *text)
{
    SetWindowTextW(GetDlgItem(dlg, id), text);
    notify(dlg, id, CBN_EDITUPDATE);
    notify(dlg, id, CBN_EDITCHANGE);
}

static void press(HWND dlg, int id)
{
    notify(dlg, id, BN_CLICKED);
}

/* WM_CHOOSEFONT_GETLOGFONT into a buffer of 0xEE bytes: the answer, how
 * much of the buffer was written, and the LOGFONT as the dialog's kind
 * has it. */
static void get_logfont(HWND dlg, const char *what)
{
    union {
        LOGFONTW w;
        LOGFONTA a;
        BYTE bytes[200];
    } buffer;
    int i, last = -1;
    LRESULT answer;
    memset(&buffer, 0xEE, sizeof buffer);
    answer = SendMessageW(dlg, WM_CHOOSEFONT_GETLOGFONT, 0, (LPARAM)&buffer);
    for (i = 0; i < (int)sizeof buffer; i++)
        if (buffer.bytes[i] != 0xEE)
            last = i;
    printf("%s getlogfont: answer=%ld written-to=%d\n", what, (long)answer, last);
    if (g_ansi && buffer.bytes[29] != 0)
        say_lf_a(what, &buffer.a);
    else
        say_lf(what, &buffer.w);
}

static void say_combos(HWND dlg, const char *what, int items)
{
    say_combo(dlg, cmb1, what, 0);
    say_combo(dlg, cmb2, what, items);
    say_combo(dlg, cmb3, what, items);
    say_combo(dlg, cmb5, what, items);
}

/* Whether the dialog is still up: EndDialog hides it at once (the window
 * itself goes when the dialog's loop ends). */
static int up(HWND dlg)
{
    return IsWindow(dlg) && IsWindowVisible(dlg) && !g_over;
}

static void say_up(HWND dlg, const char *what)
{
    printf("%s: dialog up=%d\n", what, up(dlg));
}

/* ── The cases' drivers ─────────────────────────────────────────────── */

static void d_ok(HWND dlg)
{
    say_dialog(dlg);
    say_combos(dlg, "init", 0);
    say_combo(dlg, cmb4, "init", 0);
    get_logfont(dlg, "init");
    press(dlg, IDOK);
    say_up(dlg, "after ok");
    if (up(dlg))
        press(dlg, IDCANCEL);
}

static void d_cancel(HWND dlg)
{
    say_combos(dlg, "init", 0);
    press(dlg, IDCANCEL);
}

static void d_screen(HWND dlg)
{
    static const wchar_t *faces[] = {L"Arial", L"Courier New", L"Segoe UI", L"Times New Roman", L"MS Sans Serif", L"Courier", L"System", L"Symbol",
                                     L"Terminal", L"Fixedsys", L"Consolas", L"Tahoma"};
    int i, count;
    say_dialog(dlg);
    say_seen();
    say_combo(dlg, cmb1, "init", 1);
    say_combos(dlg, "init", 1);
    say_combo(dlg, cmb4, "init", 1);
    get_logfont(dlg, "init");
    for (i = 0; i < (int)(sizeof faces / sizeof faces[0]); i++) {
        char name[100];
        esc(faces[i], name, sizeof name);
        printf("face [%s]: index=%d\n", name, select_text(dlg, cmb1, faces[i]));
        say_combos(dlg, name, 1);
        get_logfont(dlg, name);
    }
    select_text(dlg, cmb1, L"Arial");
    count = (int)SendMessageW(GetDlgItem(dlg, cmb2), CB_GETCOUNT, 0, 0);
    for (i = 0; i < count; i++) {
        select_item(dlg, cmb2, i);
        printf("style %d\n", i);
        get_logfont(dlg, "style");
    }
    select_item(dlg, cmb2, 0);
    count = (int)SendMessageW(GetDlgItem(dlg, cmb3), CB_GETCOUNT, 0, 0);
    for (i = 0; i < count; i++) {
        select_item(dlg, cmb3, i);
        printf("size %d\n", i);
        get_logfont(dlg, "size");
    }
    g_log_cmd = 1;
    select_text(dlg, cmb3, L"10");
    g_log_cmd = 0;
    say_combos(dlg, "before ok", 0);
    press(dlg, IDOK);
}

static void d_pick(HWND dlg)
{
    char name[100];
    esc(g_pick_face, name, sizeof name);
    printf("pick face [%s]: index=%d\n", name, select_text(dlg, cmb1, g_pick_face));
    if (g_pick_style >= 0)
        select_item(dlg, cmb2, g_pick_style);
    if (g_pick_size) {
        if (g_pick_typed)
            type_text(dlg, cmb3, g_pick_size);
        else
            printf("pick size: index=%d\n", select_text(dlg, cmb3, g_pick_size));
    }
    say_combos(dlg, "picked", 0);
    get_logfont(dlg, "picked");
    press(dlg, IDOK);
    say_up(dlg, "after ok");
    if (up(dlg))
        press(dlg, IDCANCEL);
}

static void d_effects(HWND dlg)
{
    say_dialog(dlg);
    say_combo(dlg, cmb4, "init", 1);
    get_logfont(dlg, "init");
    select_item(dlg, cmb4, 3);
    SendMessageW(GetDlgItem(dlg, chx1), BM_SETCHECK, 0, 0);
    press(dlg, chx1);
    printf("effects: chx1=%ld chx2=%ld\n", (long)SendMessageW(GetDlgItem(dlg, chx1), BM_GETCHECK, 0, 0),
           (long)SendMessageW(GetDlgItem(dlg, chx2), BM_GETCHECK, 0, 0));
    get_logfont(dlg, "changed");
    printf("effects: rgbColors while up=%06lx\n", (unsigned long)(g_ansi ? g_cfa.rgbColors : g_cf.rgbColors));
    press(dlg, IDOK);
}

static void d_limit(HWND dlg)
{
    say_combos(dlg, "init", 1);
    type_text(dlg, cmb3, L"20");
    press(dlg, IDOK);
    say_up(dlg, "after ok of 20");
    if (!up(dlg))
        return;
    type_text(dlg, cmb3, L"9");
    press(dlg, IDOK);
    say_up(dlg, "after ok of 9");
    if (!up(dlg))
        return;
    printf("limit: 12 index=%d\n", select_text(dlg, cmb3, L"12"));
    press(dlg, IDOK);
}

static void d_lists(HWND dlg)
{
    say_combo(dlg, cmb1, "list", 1);
    say_combos(dlg, "list", 1);
    press(dlg, IDCANCEL);
}

static void d_unknown(HWND dlg)
{
    type_text(dlg, cmb1, L"Nosuchface");
    say_combos(dlg, "typed", 0);
    get_logfont(dlg, "typed");
    press(dlg, IDOK);
    say_up(dlg, "after ok");
    if (up(dlg))
        press(dlg, IDCANCEL);
}

static void d_nosel(HWND dlg)
{
    say_combos(dlg, "init", 0);
    get_logfont(dlg, "init");
    press(dlg, IDOK);
    say_up(dlg, "after ok");
    if (!up(dlg))
        return;
    select_text(dlg, cmb1, L"Arial");
    printf("nosel: flags after face=%08lx\n", (unsigned long)g_cf.Flags);
    say_combos(dlg, "face picked", 0);
    press(dlg, IDOK);
    say_up(dlg, "after ok 2");
    if (!up(dlg))
        return;
    select_item(dlg, cmb2, 0);
    printf("nosel: flags after style=%08lx\n", (unsigned long)g_cf.Flags);
    press(dlg, IDOK);
    say_up(dlg, "after ok 3");
    if (!up(dlg))
        return;
    select_text(dlg, cmb3, L"12");
    printf("nosel: flags after size=%08lx\n", (unsigned long)g_cf.Flags);
    press(dlg, IDOK);
    say_up(dlg, "after ok 4");
    if (up(dlg))
        press(dlg, IDCANCEL);
}

static void d_usestyle(HWND dlg)
{
    say_combos(dlg, "init", 1);
    get_logfont(dlg, "init");
    select_item(dlg, cmb2, 1);
    press(dlg, IDOK);
}

static void d_apply(HWND dlg)
{
    say_dialog(dlg);
    g_log_cmd = 1;
    select_text(dlg, cmb1, L"Courier New");
    press(dlg, psh3);
    say_up(dlg, "after apply");
    say_lf("lf after apply", &g_lf);
    printf("apply: iPointSize=%d nFontType=%04x\n", g_cf.iPointSize, g_cf.nFontType);
    press(dlg, IDCANCEL);
}

static void d_help(HWND dlg)
{
    say_dialog(dlg);
    g_log_cmd = 1;
    press(dlg, pshHelp);
    say_up(dlg, "after help");
    press(dlg, IDCANCEL);
}

static void d_msgs(HWND dlg)
{
    LOGFONTW lf;
    LRESULT answer;
    say_combos(dlg, "init", 0);
    get_logfont(dlg, "init");
    memset(&lf, 0, sizeof lf);
    lf.lfHeight = -24;
    lf.lfWeight = 400;
    lf.lfItalic = 0;
    lstrcpyW(lf.lfFaceName, L"Courier New");
    answer = SendMessageW(dlg, WM_CHOOSEFONT_SETLOGFONT, 0, (LPARAM)&lf);
    printf("setlogfont: answer=%ld\n", (long)answer);
    say_combos(dlg, "after setlogfont", 0);
    get_logfont(dlg, "after setlogfont");
    say_lf("lpLogFont after setlogfont", &g_lf);
    lf.lfHeight = 20;
    lf.lfWeight = 400;
    lf.lfItalic = 0;
    lstrcpyW(lf.lfFaceName, L"Nosuchface");
    answer = SendMessageW(dlg, WM_CHOOSEFONT_SETLOGFONT, 0, (LPARAM)&lf);
    printf("setlogfont unknown: answer=%ld\n", (long)answer);
    say_combos(dlg, "after setlogfont unknown", 0);
    get_logfont(dlg, "after setlogfont unknown");
    say_lf("lpLogFont after setlogfont unknown", &g_lf);
    lf.lfHeight = -32;
    lf.lfWeight = 400;
    lf.lfItalic = 0;
    lf.lfUnderline = 1;
    lf.lfCharSet = 161;
    lstrcpyW(lf.lfFaceName, L"Times New Roman");
    answer = SendMessageW(dlg, WM_CHOOSEFONT_SETLOGFONT, 0, (LPARAM)&lf);
    printf("setlogfont times: answer=%ld\n", (long)answer);
    say_combos(dlg, "after setlogfont times", 0);
    get_logfont(dlg, "after setlogfont times");
    say_lf("lpLogFont after setlogfont times", &g_lf);
    press(dlg, IDOK);
    say_up(dlg, "after ok");
    if (up(dlg))
        press(dlg, IDCANCEL);
}

/* WM_CHOOSEFONT_SETFLAGS: lParam as the flags themselves (round 1 sent
 * a CHOOSEFONT's address and Flags became the address's low half). */
static void d_setflags(HWND dlg)
{
    LRESULT answer;
    say_combos(dlg, "init", 0);
    answer = SendMessageW(dlg, WM_CHOOSEFONT_SETFLAGS, 0, (LPARAM)(CF_SCREENFONTS | CF_ENABLEHOOK | CF_EFFECTS | CF_TTONLY | CF_APPLY | CF_SHOWHELP));
    printf("setflags: answer=%ld flags=%08lx\n", (long)answer, (unsigned long)g_cf.Flags);
    say_combos(dlg, "after setflags", 0);
    say_combo(dlg, cmb4, "after setflags", 0);
    printf("after setflags: chx1 style=%08lx psh3 style=%08lx help style=%08lx\n", (unsigned long)GetWindowLongW(GetDlgItem(dlg, chx1), GWL_STYLE),
           (unsigned long)GetWindowLongW(GetDlgItem(dlg, psh3), GWL_STYLE), (unsigned long)GetWindowLongW(GetDlgItem(dlg, pshHelp), GWL_STYLE));
    answer = SendMessageW(dlg, WM_CHOOSEFONT_SETFLAGS, 0, (LPARAM)(CF_SCREENFONTS | CF_ENABLEHOOK | CF_INITTOLOGFONTSTRUCT | CF_FIXEDPITCHONLY));
    printf("setflags fixed: answer=%ld flags=%08lx\n", (long)answer, (unsigned long)g_cf.Flags);
    say_combos(dlg, "after setflags fixed", 0);
    get_logfont(dlg, "after setflags fixed");
    select_item(dlg, cmb1, 0);
    say_combos(dlg, "first face", 0);
    press(dlg, IDOK);
    say_up(dlg, "after ok");
    if (up(dlg))
        press(dlg, IDCANCEL);
}

/* What stays as the face changes: the style, the size, the script. */
static void d_keep(HWND dlg)
{
    static const wchar_t *faces[] = {L"Courier New", L"Tahoma", L"System", L"Courier", L"Symbol", L"Arial"};
    int i;
    say_dialog(dlg);
    say_combos(dlg, "init", 0);
    for (i = 0; i < (int)(sizeof faces / sizeof faces[0]); i++) {
        char name[100];
        esc(faces[i], name, sizeof name);
        select_text(dlg, cmb1, faces[i]);
        say_combos(dlg, name, 0);
        get_logfont(dlg, name);
    }
    select_item(dlg, cmb5, 3);
    say_combos(dlg, "script 3", 0);
    get_logfont(dlg, "script 3");
    select_text(dlg, cmb1, L"Times New Roman");
    say_combos(dlg, "then Times New Roman", 0);
    get_logfont(dlg, "then Times New Roman");
    select_text(dlg, cmb1, L"Symbol");
    select_text(dlg, cmb1, L"Arial");
    say_combos(dlg, "then Symbol, Arial", 0);
    press(dlg, IDOK);
    say_up(dlg, "after ok");
    if (up(dlg))
        press(dlg, IDCANCEL);
}

static void d_swallow(HWND dlg)
{
    g_log_cmd = 1;
    g_swallow = 1;
    press(dlg, IDOK);
    say_up(dlg, "after swallowed ok");
    g_swallow = 0;
    press(dlg, IDCANCEL);
}

/* ── Setups ─────────────────────────────────────────────────────────── */

static void init_lf(const wchar_t *face, int height, int weight, int italic)
{
    memset(&g_lf, 0, sizeof g_lf);
    g_lf.lfHeight = height;
    g_lf.lfWeight = weight;
    g_lf.lfItalic = (BYTE)italic;
    lstrcpyW(g_lf.lfFaceName, face);
}

static void s_none(void) {}
static void s_arial(void) { init_lf(L"Arial", -16, 700, 1); }
static void s_arial_cell(void) { init_lf(L"Arial", 20, 400, 0); }
static void s_unknown_init(void) { init_lf(L"Nosuchface", -16, 400, 0); }
static void s_zero(void) { memset(&g_lf, 0, sizeof g_lf); }
static void s_greek(void)
{
    init_lf(L"Arial", -16, 400, 0);
    g_lf.lfCharSet = 161;
}
static void s_h0(void) { init_lf(L"Arial", 0, 400, 0); }
static void s_light(void) { init_lf(L"Tahoma", -16, 300, 1); }
static void s_effects(void)
{
    init_lf(L"Arial", -16, 400, 0);
    g_lf.lfUnderline = 1;
    g_lf.lfStrikeOut = 1;
    g_cf.rgbColors = RGB(255, 0, 0);
}
static void s_effects_odd(void)
{
    init_lf(L"Arial", -16, 400, 0);
    g_cf.rgbColors = RGB(1, 2, 3);
}
static void s_limit(void)
{
    init_lf(L"Arial", -16, 400, 0);
    g_cf.nSizeMin = 10;
    g_cf.nSizeMax = 14;
}
static void s_limit_out(void)
{
    init_lf(L"Arial", -40, 400, 0);
    g_cf.nSizeMin = 10;
    g_cf.nSizeMax = 14;
}
static void s_maxless(void)
{
    g_cf.nSizeMin = 20;
    g_cf.nSizeMax = 10;
}
static void s_usestyle(void)
{
    init_lf(L"Arial", -16, 400, 0);
    lstrcpyW(g_style, L"Bold Italic");
}
static void s_usestyle_odd(void)
{
    init_lf(L"Arial", -16, 700, 0);
    lstrcpyW(g_style, L"Nosuchstyle");
}
static void s_owner(void)
{
    init_lf(L"Arial", -16, 700, 1);
    g_cf.hwndOwner = g_owner;
}
static void s_nohook(void) { g_cf.lpfnHook = NULL; }
static void s_template(void) { g_cf.lpTemplateName = L"NOSUCH"; }
static void s_symbol(void) { g_lf.lfCharSet = SYMBOL_CHARSET; }
static void s_size0(void) { g_cf.lStructSize = 0; }
static void s_p0(void) { g_pick_face = L"Arial", g_pick_style = 0, g_pick_size = L"12"; }
static void s_p1(void) { g_pick_face = L"Arial", g_pick_style = 1, g_pick_size = L"12"; }
static void s_p2(void) { g_pick_face = L"Arial", g_pick_style = 2, g_pick_size = L"12"; }
static void s_p3(void) { g_pick_face = L"Arial", g_pick_style = 3, g_pick_size = L"12"; }
static void s_pcn(void) { g_pick_face = L"Courier New", g_pick_style = 0, g_pick_size = L"10"; }
static void s_pms(void) { g_pick_face = L"MS Sans Serif", g_pick_style = 0, g_pick_size = L"8"; }
static void s_pmsb(void) { g_pick_face = L"MS Sans Serif", g_pick_style = 2, g_pick_size = L"10"; }
static void s_psym(void) { g_pick_face = L"Symbol", g_pick_style = 0, g_pick_size = L"12"; }
static void s_pseg(void) { g_pick_face = L"Segoe UI", g_pick_style = 2, g_pick_size = L"9"; }
static void s_pt13(void) { g_pick_face = L"Arial", g_pick_style = 0, g_pick_size = L"13", g_pick_typed = 1; }
static void s_ptfrac(void) { g_pick_face = L"Arial", g_pick_style = 0, g_pick_size = L"10.5", g_pick_typed = 1; }
static void s_ptbad(void) { g_pick_face = L"Arial", g_pick_style = 0, g_pick_size = L"abc", g_pick_typed = 1; }
static void s_ptnone(void) { g_pick_face = L"Arial", g_pick_style = 0, g_pick_size = L"", g_pick_typed = 1; }
static void s_ptbig(void) { g_pick_face = L"Arial", g_pick_style = 0, g_pick_size = L"2000", g_pick_typed = 1; }
static void s_ptzero(void) { g_pick_face = L"Arial", g_pick_style = 0, g_pick_size = L"0", g_pick_typed = 1; }

#define HOOK CF_ENABLEHOOK
#define INIT (CF_SCREENFONTS | CF_INITTOLOGFONTSTRUCT | CF_ENABLEHOOK)

static const struct Case {
    const char *name;
    DWORD flags;
    Setup setup;
    Drive drive;
    int ansi;
} CASES[] = {
    {"noflags", 0, s_none, d_ok, 0},
    {"hookonly", HOOK, s_none, d_ok, 0},
    {"structsize", CF_SCREENFONTS | HOOK, s_size0, d_ok, 0},
    {"nohook", CF_SCREENFONTS | HOOK, s_nohook, d_ok, 0},
    {"template", CF_SCREENFONTS | HOOK | CF_ENABLETEMPLATE, s_template, d_ok, 0},
    {"templatehandle", CF_SCREENFONTS | HOOK | CF_ENABLETEMPLATEHANDLE, s_none, d_ok, 0},
    {"printer", CF_PRINTERFONTS | HOOK, s_none, d_ok, 0},
    {"both", CF_BOTH | HOOK, s_none, d_ok, 0},
    {"wysiwyg", CF_SCREENFONTS | CF_WYSIWYG | HOOK, s_none, d_ok, 0},
    {"maxlessmin", CF_SCREENFONTS | CF_LIMITSIZE | HOOK, s_maxless, d_ok, 0},
    {"maxlessmin-nolimit", CF_SCREENFONTS | HOOK, s_maxless, d_cancel, 0},
    {"screen", CF_SCREENFONTS | HOOK, s_none, d_screen, 0},
    {"screen-ok", CF_SCREENFONTS | HOOK, s_none, d_ok, 0},
    {"cancel", INIT, s_arial, d_cancel, 0},
    {"init", INIT, s_arial, d_ok, 0},
    {"init-cell", INIT, s_arial_cell, d_ok, 0},
    {"init-unknown", INIT, s_unknown_init, d_ok, 0},
    {"init-zero", INIT, s_zero, d_ok, 0},
    {"effects", INIT | CF_EFFECTS, s_effects, d_effects, 0},
    {"effects-odd", INIT | CF_EFFECTS, s_effects_odd, d_ok, 0},
    {"limit", INIT | CF_LIMITSIZE, s_limit, d_limit, 0},
    {"limit-out", INIT | CF_LIMITSIZE, s_limit_out, d_ok, 0},
    {"fixed", CF_SCREENFONTS | CF_FIXEDPITCHONLY | HOOK, s_none, d_lists, 0},
    {"ttonly", CF_SCREENFONTS | CF_TTONLY | HOOK, s_none, d_lists, 0},
    {"novert", CF_SCREENFONTS | CF_NOVERTFONTS | HOOK, s_none, d_lists, 0},
    {"scalable", CF_SCREENFONTS | CF_SCALABLEONLY | HOOK, s_none, d_lists, 0},
    {"novector", CF_SCREENFONTS | CF_NOVECTORFONTS | HOOK, s_none, d_lists, 0},
    {"scriptsonly", CF_SCREENFONTS | CF_SCRIPTSONLY | HOOK, s_none, d_lists, 0},
    {"noscriptsel", INIT | CF_NOSCRIPTSEL, s_arial, d_ok, 0},
    {"selectscript", INIT | CF_SELECTSCRIPT, s_symbol, d_lists, 0},
    {"nosimulations", INIT | CF_NOSIMULATIONS, s_arial, d_lists, 0},
    {"force", INIT | CF_FORCEFONTEXIST, s_arial, d_unknown, 0},
    {"noforce", INIT, s_arial, d_unknown, 0},
    {"nofacesel", INIT | CF_NOFACESEL, s_arial, d_nosel, 0},
    {"nostylesel", INIT | CF_NOSTYLESEL, s_arial, d_nosel, 0},
    {"nosizesel", INIT | CF_NOSIZESEL, s_arial, d_nosel, 0},
    {"noallsel", INIT | CF_NOFACESEL | CF_NOSTYLESEL | CF_NOSIZESEL, s_arial, d_nosel, 0},
    {"usestyle", INIT | CF_USESTYLE, s_usestyle, d_usestyle, 0},
    {"usestyle-odd", INIT | CF_USESTYLE, s_usestyle_odd, d_ok, 0},
    {"usestyle-noinit", CF_SCREENFONTS | HOOK | CF_USESTYLE, s_usestyle, d_ok, 0},
    {"apply", INIT | CF_APPLY, s_arial, d_apply, 0},
    {"help", INIT | CF_SHOWHELP, s_owner, d_help, 0},
    {"help-noowner", INIT | CF_SHOWHELP, s_arial, d_help, 0},
    {"owner", INIT, s_owner, d_ok, 0},
    {"msgs", INIT, s_arial, d_msgs, 0},
    {"msgs-noinit", CF_SCREENFONTS | HOOK, s_none, d_msgs, 0},
    {"setflags", INIT, s_arial, d_setflags, 0},
    {"keep", INIT, s_arial, d_keep, 0},
    {"init-greek", INIT, s_greek, d_ok, 0},
    {"init-h0", INIT, s_h0, d_ok, 0},
    {"init-light", INIT, s_light, d_ok, 0},
    {"swallow", INIT, s_arial, d_swallow, 0},
    {"pick-regular", CF_SCREENFONTS | HOOK, s_p0, d_pick, 0},
    {"pick-italic", CF_SCREENFONTS | HOOK, s_p1, d_pick, 0},
    {"pick-bold", CF_SCREENFONTS | HOOK, s_p2, d_pick, 0},
    {"pick-bolditalic", CF_SCREENFONTS | HOOK, s_p3, d_pick, 0},
    {"pick-couriernew", CF_SCREENFONTS | HOOK, s_pcn, d_pick, 0},
    {"pick-raster", CF_SCREENFONTS | HOOK, s_pms, d_pick, 0},
    {"pick-raster-bold", CF_SCREENFONTS | HOOK, s_pmsb, d_pick, 0},
    {"pick-symbol", CF_SCREENFONTS | HOOK, s_psym, d_pick, 0},
    {"pick-segoe", CF_SCREENFONTS | HOOK, s_pseg, d_pick, 0},
    {"pick-typed13", CF_SCREENFONTS | HOOK, s_pt13, d_pick, 0},
    {"pick-typedfrac", CF_SCREENFONTS | HOOK, s_ptfrac, d_pick, 0},
    {"pick-typedbad", CF_SCREENFONTS | HOOK, s_ptbad, d_pick, 0},
    {"pick-typednone", CF_SCREENFONTS | HOOK, s_ptnone, d_pick, 0},
    {"pick-typedbig", CF_SCREENFONTS | HOOK, s_ptbig, d_pick, 0},
    {"pick-typedzero", CF_SCREENFONTS | HOOK, s_ptzero, d_pick, 0},
    {"ansi", INIT | CF_EFFECTS | CF_USESTYLE, s_effects, d_effects, 1},
    {"ansi-screen", CF_SCREENFONTS | HOOK, s_none, d_ok, 1},
};

/* ── The hook, the watcher, the owner ───────────────────────────────── */

static DWORD WINAPI late_driver(void *param)
{
    HWND dlg = (HWND)param;
    Sleep(3000);
    if (!InterlockedExchange(&g_started, 1)) {
        printf("the posted message did not come: driven from another thread\n");
        g_drive(dlg);
    }
    return 0;
}

static UINT_PTR CALLBACK hook(HWND dlg, UINT message, WPARAM wp, LPARAM lp)
{
    if (!g_started && g_seen_count < 400)
        g_seen[g_seen_count++] = message;
    if (message == WM_INITDIALOG) {
        void *mine = g_ansi ? (void *)&g_cfa : (void *)&g_cf;
        g_dlg = dlg;
        printf("hook WM_INITDIALOG: wparam is control %x, lparam is the CHOOSEFONT=%d\n", wp ? GetDlgCtrlID((HWND)wp) : 0, (void *)lp == mine);
        CreateThread(NULL, 0, late_driver, dlg, 0, NULL);
        /* (A timer, not a posted message: the dialog is shown when its
         * queue is first empty, and a posted message comes before.) */
        SetTimer(dlg, DRIVE_TIMER, 100, NULL);
        return 0;
    }
    if (message == WM_TIMER && wp == DRIVE_TIMER) {
        KillTimer(dlg, DRIVE_TIMER);
        if (!InterlockedExchange(&g_started, 1))
            g_drive(dlg);
        return 1;
    }
    if (message == WM_COMMAND && g_log_cmd) {
        printf("hook WM_COMMAND: id=%x code=%x from control=%d\n", LOWORD(wp), HIWORD(wp), lp != 0);
        if (LOWORD(wp) == psh3)
            get_logfont(dlg, "in apply");
        if (g_swallow && LOWORD(wp) == IDOK)
            return 1;
    }
    return 0;
}

static BOOL CALLBACK box_child(HWND h, LPARAM lp)
{
    char cls[80];
    wchar_t text[300] = L"";
    (void)lp;
    GetClassNameA(h, cls, sizeof cls);
    GetWindowTextW(h, text, 290);
    printf("box control %x: class=%s style=%08lx text-length=%d\n", GetDlgCtrlID(h) & 0xFFFF, cls, (unsigned long)GetWindowLongW(h, GWL_STYLE),
           lstrlenW(text));
    return TRUE;
}

static BOOL CALLBACK find_box(HWND h, LPARAM lp)
{
    if (h != g_dlg && h != g_owner && IsWindowVisible(h) && GetWindow(h, GW_OWNER) == g_dlg) {
        *(HWND *)lp = h;
        return FALSE;
    }
    return TRUE;
}

static BOOL CALLBACK find_dialog(HWND h, LPARAM lp)
{
    char cls[80];
    GetClassNameA(h, cls, sizeof cls);
    if (h != g_owner && IsWindowVisible(h) && !strcmp(cls, "#32770")) {
        *(HWND *)lp = h;
        return FALSE;
    }
    return TRUE;
}

static DWORD WINAPI watcher(void *param)
{
    int waited = 0;
    (void)param;
    for (;;) {
        HWND box = NULL;
        Sleep(50);
        waited += 50;
        if (waited > 60000) {
            printf("GAVE UP after 60 s\n");
            fflush(stdout);
            ExitProcess(3);
        }
        if (!g_dlg) {
            /* A dialog with no hook (no CF_ENABLEHOOK): reported and
             * cancelled from here. */
            HWND shown = NULL;
            if (waited < 4000)
                continue;
            EnumThreadWindows(g_main_thread, find_dialog, (LPARAM)&shown);
            if (shown) {
                printf("no hook: a dialog is up, faces=%ld sizes=%ld\n", (long)SendMessageW(GetDlgItem(shown, cmb1), CB_GETCOUNT, 0, 0),
                       (long)SendMessageW(GetDlgItem(shown, cmb3), CB_GETCOUNT, 0, 0));
                PostMessageW(shown, WM_COMMAND, IDCANCEL, 0);
                Sleep(1000);
            }
            continue;
        }
        EnumThreadWindows(g_main_thread, find_box, (LPARAM)&box);
        if (box) {
            char cls[80], text[300];
            GetClassNameA(box, cls, sizeof cls);
            text_of(box, text, sizeof text);
            printf("box: class=%s style=%08lx caption=[%s] dialog enabled=%d\n", cls, (unsigned long)GetWindowLongW(box, GWL_STYLE), text,
                   IsWindowEnabled(g_dlg));
            EnumChildWindows(box, box_child, 0);
            PostMessageW(box, WM_COMMAND, IDOK, 0);
            Sleep(300);
            if (IsWindow(box) && IsWindowVisible(box)) {
                printf("box: still up, closing\n");
                PostMessageW(box, WM_CLOSE, 0, 0);
                Sleep(300);
            }
        }
    }
}

static LRESULT CALLBACK owner_proc(HWND h, UINT message, WPARAM wp, LPARAM lp)
{
    if (g_help_msg && message == g_help_msg)
        printf("owner: the help message, wparam is the dialog=%d lparam is the CHOOSEFONT=%d\n", (HWND)wp == g_dlg, (void *)lp == (void *)&g_cf);
    if (message == WM_COMMAND)
        printf("owner WM_COMMAND: id=%x code=%x\n", LOWORD(wp), HIWORD(wp));
    return DefWindowProcW(h, message, wp, lp);
}

static void say_layout(void)
{
    printf("layout: pointer=%d CHOOSEFONTW=%d CHOOSEFONTA=%d LOGFONTW=%d LOGFONTA=%d\n", (int)sizeof(void *), (int)sizeof(CHOOSEFONTW),
           (int)sizeof(CHOOSEFONTA), (int)sizeof(LOGFONTW), (int)sizeof(LOGFONTA));
    printf("layout: hwndOwner=%d hDC=%d lpLogFont=%d iPointSize=%d Flags=%d rgbColors=%d lCustData=%d lpfnHook=%d lpTemplateName=%d hInstance=%d "
           "lpszStyle=%d nFontType=%d nSizeMin=%d nSizeMax=%d\n",
           (int)offsetof(CHOOSEFONTW, hwndOwner), (int)offsetof(CHOOSEFONTW, hDC), (int)offsetof(CHOOSEFONTW, lpLogFont),
           (int)offsetof(CHOOSEFONTW, iPointSize), (int)offsetof(CHOOSEFONTW, Flags), (int)offsetof(CHOOSEFONTW, rgbColors),
           (int)offsetof(CHOOSEFONTW, lCustData), (int)offsetof(CHOOSEFONTW, lpfnHook), (int)offsetof(CHOOSEFONTW, lpTemplateName),
           (int)offsetof(CHOOSEFONTW, hInstance), (int)offsetof(CHOOSEFONTW, lpszStyle), (int)offsetof(CHOOSEFONTW, nFontType),
           (int)offsetof(CHOOSEFONTW, nSizeMin), (int)offsetof(CHOOSEFONTW, nSizeMax));
}

int main(int argc, char **argv)
{
    const struct Case *c = NULL;
    WNDCLASSW wc;
    BOOL ret;
    DWORD err;
    int i;
    setvbuf(stdout, NULL, _IONBF, 0);
    if (argc < 2)
        return 2;
    if (!strcmp(argv[1], "list")) {
        for (i = 0; i < (int)(sizeof CASES / sizeof CASES[0]); i++)
            printf("%s\n", CASES[i].name);
        return 0;
    }
    if (!strcmp(argv[1], "layout")) {
        say_layout();
        return 0;
    }
    for (i = 0; i < (int)(sizeof CASES / sizeof CASES[0]); i++)
        if (!strcmp(argv[1], CASES[i].name))
            c = &CASES[i];
    if (!c)
        return 2;
    g_main_thread = GetCurrentThreadId();
    g_help_msg = RegisterWindowMessageW(HELPMSGSTRINGW);
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = owner_proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"font2466owner";
    RegisterClassW(&wc);
    g_owner = CreateWindowExW(0, wc.lpszClassName, L"owner", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 500, 400, NULL, NULL, wc.hInstance, NULL);

    memset(&g_cf, 0, sizeof g_cf);
    g_cf.lStructSize = sizeof g_cf;
    g_cf.lpLogFont = &g_lf;
    g_cf.Flags = c->flags;
    g_cf.lpfnHook = hook;
    g_cf.lpszStyle = g_style;
    g_cf.rgbColors = 0x00123456;
    g_cf.iPointSize = -7;
    g_cf.nFontType = 0x7777;
    memset(&g_lf, 0, sizeof g_lf);
    g_lf.lfHeight = -999;
    g_lf.lfWeight = 123;
    lstrcpyW(g_lf.lfFaceName, L"Sentinel");
    g_pick_style = -1;
    c->setup();
    g_drive = c->drive;
    g_ansi = c->ansi;
    printf("case %s: flags=%08lx ansi=%d\n", c->name, (unsigned long)g_cf.Flags, g_ansi);
    CreateThread(NULL, 0, watcher, NULL, 0, NULL);
    SetLastError(0);
    if (g_ansi) {
        memcpy(&g_cfa, &g_cf, sizeof g_cfa);
        memcpy(&g_lfa, &g_lf, sizeof g_lfa);
        WideCharToMultiByte(CP_ACP, 0, g_lf.lfFaceName, -1, g_lfa.lfFaceName, LF_FACESIZE, NULL, NULL);
        WideCharToMultiByte(CP_ACP, 0, g_style, -1, g_style_a, sizeof g_style_a, NULL, NULL);
        g_cfa.lpLogFont = &g_lfa;
        g_cfa.lpszStyle = g_style_a;
        ret = ChooseFontA(&g_cfa);
    } else {
        ret = ChooseFontW(&g_cf);
    }
    err = CommDlgExtendedError();
    g_over = 1;
    printf("returned %d error=%04lx\n", ret, (unsigned long)err);
    if (g_ansi) {
        say_lf_a("lf", &g_lfa);
        printf("out: iPointSize=%d nFontType=%04x rgbColors=%06lx flags=%08lx style=[%s]\n", g_cfa.iPointSize, g_cfa.nFontType,
               (unsigned long)g_cfa.rgbColors, (unsigned long)g_cfa.Flags, g_style_a);
    } else {
        char style[300];
        esc(g_style, style, sizeof style);
        say_lf("lf", &g_lf);
        printf("out: iPointSize=%d nFontType=%04x rgbColors=%06lx flags=%08lx style=[%s]\n", g_cf.iPointSize, g_cf.nFontType,
               (unsigned long)g_cf.rgbColors, (unsigned long)g_cf.Flags, style);
    }
    return 0;
}
