/* What the ComboBox inside a ComboBoxEx32 keeps for an item, and what the
 * ComboBoxEx32 does with WM_DRAWITEM, WM_MEASUREITEM, WM_DELETEITEM and
 * WM_CTLCOLOR* (#2423).
 *
 * Read-only observation of the inner ComboBox (CB_GETITEMDATA,
 * CB_GETLBTEXT, CB_GETLBTEXTLEN, WM_GETTEXT; nothing is set there: the
 * earlier probe, cbex2362.c, ended on CB_SETITEMDATA sent to it), a
 * subclass of the control and of its ComboBox that prints the owner-draw
 * messages they get, and WM_DRAWITEM sent to the control with a memory DC
 * whose pixels are then read: where the background, the highlight, the
 * image and the text ink are, for the states a combo box sends.
 *
 *   cl /nologo /W3 /MT cbex2423.c user32.lib gdi32.lib comctl32.lib
 *   cl /nologo /W3 /MT /DCP_V6 cbex2423.c ... /link /MANIFEST:EMBED
 */
#define UNICODE
#define _UNICODE
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

#ifdef CP_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

#define ITEMS 5
#define BMP_W 260
#define BMP_H 40
#define MAGENTA RGB(255, 0, 255)

static HWND g_top, g_ex, g_combo;
static WNDPROC g_ex_proc, g_combo_proc;
static HFONT g_font;
static HIMAGELIST g_images;
static int g_depth;
static BOOL g_keep; /* CBEN_GETDISPINFO answers with CBEIF_DI_SETITEM */
static BOOL g_quiet;
static BOOL g_dc_font; /* the control's font is in the DC, as a combo box has it when it paints */
static ULONG_PTR g_record[16];
static int g_records;
static const COLORREF g_image_colour[5] = {RGB(255, 0, 0), RGB(0, 255, 0), RGB(0, 0, 255), RGB(255, 255, 0), RGB(0, 255, 255)};
static const WCHAR *g_text[ITEMS] = {L"a", L"bcd", L"gamma", L"nine char", NULL};
static const LPARAM g_lparam[ITEMS] = {0x1111, 0x2222, 0x3333, 0, 0x5555};

static void say(const char *format, ...)
{
    va_list args;
    int i;
    for (i = 0; i < g_depth + 2; i++)
        printf("  ");
    va_start(args, format);
    vprintf(format, args);
    va_end(args);
    printf("\n");
    fflush(stdout);
}

static const char *who(HWND hwnd)
{
    if (hwnd == NULL)
        return "none";
    if (hwnd == g_ex)
        return "comboex";
    if (hwnd == g_combo)
        return "combo";
    if (hwnd == g_top)
        return "parent";
    return "another";
}

/* The records the ComboBox's items had when this was last called. */
static void snapshot(void)
{
    int i;
    g_records = (int)SendMessageW(g_combo, CB_GETCOUNT, 0, 0);
    if (g_records > 16)
        g_records = 16;
    for (i = 0; i < g_records; i++)
        g_record[i] = (ULONG_PTR)SendMessageW(g_combo, CB_GETITEMDATA, i, 0);
}

static void data_name(ULONG_PTR data, char *out)
{
    int i;
    if (data == 0) {
        strcpy(out, "0");
        return;
    }
    if (data == (ULONG_PTR)-1) {
        strcpy(out, "-1");
        return;
    }
    for (i = 0; i < g_records; i++) {
        if (g_record[i] == data) {
            sprintf(out, "what CB_GETITEMDATA %d of the combo was", i);
            return;
        }
    }
    for (i = 0; i < ITEMS; i++) {
        if (g_lparam[i] != 0 && (ULONG_PTR)g_lparam[i] == data) {
            sprintf(out, "the lParam %x", (unsigned)data);
            return;
        }
    }
    strcpy(out, "another");
}

static char colour_letter(COLORREF c)
{
    int i;
    static const struct {
        int index;
        char letter;
    } sys[] = {{COLOR_WINDOW, 'W'}, {COLOR_HIGHLIGHT, 'H'}, {COLOR_WINDOWTEXT, 'T'}, {COLOR_HIGHLIGHTTEXT, 't'}, {COLOR_GRAYTEXT, 'G'}, {COLOR_BTNFACE, 'B'}};
    if (c == MAGENTA)
        return 'M';
    for (i = 0; i < 5; i++)
        if (c == g_image_colour[i])
            return (char)('0' + i);
    for (i = 0; i < 6; i++)
        if (c == GetSysColor(sys[i].index))
            return sys[i].letter;
    return '?';
}

static const char *brush_name(HBRUSH brush)
{
    static char name[40];
    int i;
    if (brush == NULL)
        return "none";
    for (i = 0; i <= 30; i++) {
        if (brush == GetSysColorBrush(i)) {
            sprintf(name, "GetSysColorBrush(%d)", i);
            return name;
        }
    }
    if (brush == (HBRUSH)GetStockObject(NULL_BRUSH))
        return "the NULL_BRUSH";
    if (brush == (HBRUSH)GetStockObject(WHITE_BRUSH))
        return "the WHITE_BRUSH";
    return "another brush";
}

static const char *ctl_colour_name(UINT msg)
{
    switch (msg) {
    case WM_CTLCOLORMSGBOX: return "WM_CTLCOLORMSGBOX";
    case WM_CTLCOLOREDIT: return "WM_CTLCOLOREDIT";
    case WM_CTLCOLORLISTBOX: return "WM_CTLCOLORLISTBOX";
    case WM_CTLCOLORBTN: return "WM_CTLCOLORBTN";
    case WM_CTLCOLORDLG: return "WM_CTLCOLORDLG";
    case WM_CTLCOLORSCROLLBAR: return "WM_CTLCOLORSCROLLBAR";
    case WM_CTLCOLORSTATIC: return "WM_CTLCOLORSTATIC";
    }
    return NULL;
}

/* An owner-draw message as `name` got it; TRUE when it was one. */
static BOOL owner_draw(const char *name, UINT msg, WPARAM wparam, LPARAM lparam)
{
    char data[80];
    if (msg == WM_DRAWITEM) {
        DRAWITEMSTRUCT *d = (DRAWITEMSTRUCT *)lparam;
        data_name(d->itemData, data);
        say("%s WM_DRAWITEM wParam %d: CtlType %u CtlID %u itemID %d itemAction %u itemState %x from %s rcItem %d,%d %dx%d itemData %s", name, (int)wparam, d->CtlType, d->CtlID,
            (int)d->itemID, d->itemAction, d->itemState, who(d->hwndItem), d->rcItem.left, d->rcItem.top, d->rcItem.right - d->rcItem.left, d->rcItem.bottom - d->rcItem.top, data);
        return TRUE;
    }
    if (msg == WM_MEASUREITEM) {
        MEASUREITEMSTRUCT *m = (MEASUREITEMSTRUCT *)lparam;
        data_name(m->itemData, data);
        say("%s WM_MEASUREITEM wParam %d: CtlType %u CtlID %u itemID %d itemWidth %u itemHeight %u itemData %s", name, (int)wparam, m->CtlType, m->CtlID, (int)m->itemID, m->itemWidth,
            m->itemHeight, data);
        return TRUE;
    }
    if (msg == WM_DELETEITEM) {
        DELETEITEMSTRUCT *d = (DELETEITEMSTRUCT *)lparam;
        data_name(d->itemData, data);
        say("%s WM_DELETEITEM wParam %d: CtlType %u CtlID %u itemID %d from %s itemData %s", name, (int)wparam, d->CtlType, d->CtlID, (int)d->itemID, who(d->hwndItem), data);
        return TRUE;
    }
    if (msg == WM_COMPAREITEM) {
        say("%s WM_COMPAREITEM wParam %d", name, (int)wparam);
        return TRUE;
    }
    if (ctl_colour_name(msg) != NULL) {
        say("%s %s for %s", name, ctl_colour_name(msg), who((HWND)lparam));
        return TRUE;
    }
    return FALSE;
}

static void said(const char *name, UINT msg, LRESULT result, LPARAM lparam)
{
    if (msg == WM_MEASUREITEM) {
        MEASUREITEMSTRUCT *m = (MEASUREITEMSTRUCT *)lparam;
        say("%s answered %d: itemWidth %u itemHeight %u", name, (int)result, m->itemWidth, m->itemHeight);
    } else if (ctl_colour_name(msg) != NULL) {
        say("%s answered %s", name, brush_name((HBRUSH)result));
    } else {
        say("%s answered %d", name, (int)result);
    }
}

static LRESULT CALLBACK ex_proc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam)
{
    LRESULT result;
    /* (A message this program sent itself is not printed again.) */
    BOOL skip = g_quiet, ours;
    g_quiet = FALSE;
    ours = !skip && owner_draw("comboex", msg, wparam, lparam);
    g_depth++;
    result = CallWindowProcW(g_ex_proc, hwnd, msg, wparam, lparam);
    g_depth--;
    if (ours)
        said("comboex", msg, result, lparam);
    return result;
}

static LRESULT CALLBACK combo_proc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam)
{
    LRESULT result;
    BOOL ours = owner_draw("combo", msg, wparam, lparam);
    g_depth++;
    result = CallWindowProcW(g_combo_proc, hwnd, msg, wparam, lparam);
    g_depth--;
    if (ours)
        said("combo", msg, result, lparam);
    return result;
}

static LRESULT CALLBACK top_proc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam)
{
    if (owner_draw("parent", msg, wparam, lparam))
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    if (msg == WM_NOTIFY) {
        NMHDR *header = (NMHDR *)lparam;
        NMCOMBOBOXEXW *n = (NMCOMBOBOXEXW *)lparam;
        if (header->code == CBEN_GETDISPINFOW) {
            say("parent CBEN_GETDISPINFOW from %s: mask %x iItem %d pszText %s cchTextMax %d lParam %x, the comboex's CB_GETCOUNT %d", who(header->hwndFrom), n->ceItem.mask, (int)n->ceItem.iItem,
                n->ceItem.pszText == NULL ? "none" : "a buffer", n->ceItem.cchTextMax, (unsigned)n->ceItem.lParam, (int)SendMessageW(g_ex, CB_GETCOUNT, 0, 0));
            if ((n->ceItem.mask & CBEIF_TEXT) && n->ceItem.pszText != NULL && n->ceItem.cchTextMax > 8)
                lstrcpyW(n->ceItem.pszText, L"called");
            if (n->ceItem.mask & CBEIF_IMAGE)
                n->ceItem.iImage = 3;
            if (n->ceItem.mask & CBEIF_SELECTEDIMAGE)
                n->ceItem.iSelectedImage = 4;
            if (n->ceItem.mask & CBEIF_OVERLAY)
                n->ceItem.iOverlay = 0;
            if (n->ceItem.mask & CBEIF_INDENT)
                n->ceItem.iIndent = 1;
            if (g_keep)
                n->ceItem.mask |= CBEIF_DI_SETITEM;
            return 0;
        }
        if (header->code == CBEN_DELETEITEM) {
            say("parent CBEN_DELETEITEM from %s: mask %x iItem %d lParam %x, the comboex's CB_GETCOUNT %d the combo's %d", who(header->hwndFrom), n->ceItem.mask, (int)n->ceItem.iItem,
                (unsigned)n->ceItem.lParam, (int)SendMessageW(g_ex, CB_GETCOUNT, 0, 0), (int)SendMessageW(g_combo, CB_GETCOUNT, 0, 0));
            return 0;
        }
        if (header->code == CBEN_INSERTITEM)
            return 0;
        say("parent WM_NOTIFY code %d from %s", (int)header->code, who(header->hwndFrom));
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wparam, lparam);
}

static int insert(int at, const WCHAR *text, int image, int selected, int indent, LPARAM lparam)
{
    COMBOBOXEXITEMW item;
    memset(&item, 0, sizeof item);
    item.mask = CBEIF_TEXT | CBEIF_IMAGE | CBEIF_SELECTEDIMAGE | CBEIF_INDENT | CBEIF_LPARAM;
    item.iItem = at;
    item.pszText = text != NULL ? (WCHAR *)text : LPSTR_TEXTCALLBACKW;
    item.iImage = image;
    item.iSelectedImage = selected;
    item.iIndent = indent;
    item.lParam = lparam;
    return (int)SendMessageW(g_ex, CBEM_INSERTITEMW, 0, (LPARAM)&item);
}

static void fill(void)
{
    insert(-1, g_text[0], 0, 1, 0, g_lparam[0]);
    insert(-1, g_text[1], 1, 1, 1, g_lparam[1]);
    insert(-1, g_text[2], 2, 0, 2, g_lparam[2]);
    insert(-1, g_text[3], 0, 2, 0, g_lparam[3]);
    insert(-1, NULL, I_IMAGECALLBACK, I_IMAGECALLBACK, I_INDENTCALLBACK, g_lparam[4]);
    snapshot();
}

static void make(DWORD style)
{
    g_ex = CreateWindowExW(0, WC_COMBOBOXEXW, L"", WS_CHILD | WS_VISIBLE | style, 10, 10, 246, 241, g_top, (HMENU)(INT_PTR)77, GetModuleHandleW(NULL), NULL);
    g_combo = (HWND)SendMessageW(g_ex, CBEM_GETCOMBOCONTROL, 0, 0);
    g_records = 0;
    g_ex_proc = (WNDPROC)SetWindowLongPtrW(g_ex, GWLP_WNDPROC, (LONG_PTR)ex_proc);
    g_combo_proc = (WNDPROC)SetWindowLongPtrW(g_combo, GWLP_WNDPROC, (LONG_PTR)combo_proc);
}

/* How many of `bytes` are not the 0xEE they were filled with, from the end. */
static int written(const BYTE *bytes, int size)
{
    while (size > 0 && bytes[size - 1] == 0xEE)
        size--;
    return size;
}

static void bytes_name(const BYTE *bytes, int size, ULONG_PTR data, char *out)
{
    int n = written(bytes, size), i;
    char *at = out;
    if (n == 0) {
        strcpy(out, "nothing written");
        return;
    }
    if (n == (int)sizeof(ULONG_PTR) && memcmp(bytes, &data, sizeof data) == 0) {
        strcpy(out, "the item's data, pointer-sized");
        return;
    }
    if (n == 4 && memcmp(bytes, &data, 4) == 0) {
        strcpy(out, "the low 4 bytes of the item's data");
        return;
    }
    at += sprintf(at, "%d bytes:", n);
    for (i = 0; i < n && i < 24; i++)
        at += sprintf(at, " %02x", bytes[i]);
}

/* What the ComboBox itself says of its items. */
static void records(const char *when)
{
    int i, j, count = (int)SendMessageW(g_combo, CB_GETCOUNT, 0, 0);
    BYTE buffer[64];
    char name[120];
    say("%s: the combo's CB_GETCOUNT %d, the comboex's %d", when, count, (int)SendMessageW(g_ex, CB_GETCOUNT, 0, 0));
    for (i = 0; i < count; i++) {
        ULONG_PTR data = (ULONG_PTR)SendMessageW(g_combo, CB_GETITEMDATA, i, 0);
        ULONG_PTR through = (ULONG_PTR)SendMessageW(g_ex, CB_GETITEMDATA, i, 0);
        MEMORY_BASIC_INFORMATION info;
        const char *kind = "a number";
        int same = 0, length, answer;
        memset(&info, 0, sizeof info);
        if (data > 0xFFFF && VirtualQuery((void *)data, &info, sizeof info) != 0 && info.State == MEM_COMMIT)
            kind = (info.Protect & (PAGE_READWRITE | PAGE_READONLY)) != 0 && info.Type == MEM_PRIVATE ? "a pointer to private memory it can read" : "a pointer to other memory";
        for (j = 0; j < i; j++)
            if ((ULONG_PTR)SendMessageW(g_combo, CB_GETITEMDATA, j, 0) == data)
                same++;
        say("item %d: the combo's CB_GETITEMDATA is %s%s%s, like %d of the items before it; the comboex's %x", i, kind, data == through ? ", the comboex's answer" : "",
            data == (ULONG_PTR)-1 ? ", -1" : data == 0 ? ", 0" : "", same, (unsigned)through);
        length = (int)SendMessageW(g_combo, CB_GETLBTEXTLEN, i, 0);
        memset(buffer, 0xEE, sizeof buffer);
        answer = (int)SendMessageW(g_combo, CB_GETLBTEXT, i, (LPARAM)buffer);
        bytes_name(buffer, sizeof buffer, data, name);
        say("item %d: the combo's CB_GETLBTEXTLEN (W) %d, CB_GETLBTEXT (W) %d, %s", i, length, answer, name);
        length = (int)SendMessageA(g_combo, CB_GETLBTEXTLEN, i, 0);
        memset(buffer, 0xEE, sizeof buffer);
        answer = (int)SendMessageA(g_combo, CB_GETLBTEXT, i, (LPARAM)buffer);
        bytes_name(buffer, sizeof buffer, data, name);
        say("item %d: the combo's CB_GETLBTEXTLEN (A) %d, CB_GETLBTEXT (A) %d, %s", i, length, answer, name);
        say("item %d: the comboex's CB_GETLBTEXTLEN %d", i, (int)SendMessageW(g_ex, CB_GETLBTEXTLEN, i, 0));
    }
}

/* The ComboBox's own text with item `selected` selected (-1: none). */
static void combo_text(int selected)
{
    BYTE buffer[64];
    char name[120];
    int length, answer;
    ULONG_PTR data;
    SendMessageW(g_combo, CB_SETCURSEL, (WPARAM)selected, 0);
    data = selected < 0 ? 0 : (ULONG_PTR)SendMessageW(g_combo, CB_GETITEMDATA, selected, 0);
    length = (int)SendMessageW(g_combo, WM_GETTEXTLENGTH, 0, 0);
    memset(buffer, 0xEE, sizeof buffer);
    answer = (int)SendMessageW(g_combo, WM_GETTEXT, 30, (LPARAM)buffer);
    bytes_name(buffer, sizeof buffer, data, name);
    say("selected %d: the combo's WM_GETTEXTLENGTH (W) %d, WM_GETTEXT (W) 30 answers %d, %s", selected, length, answer, name);
    length = (int)SendMessageA(g_combo, WM_GETTEXTLENGTH, 0, 0);
    memset(buffer, 0xEE, sizeof buffer);
    answer = (int)SendMessageA(g_combo, WM_GETTEXT, 30, (LPARAM)buffer);
    bytes_name(buffer, sizeof buffer, data, name);
    say("selected %d: the combo's WM_GETTEXTLENGTH (A) %d, WM_GETTEXT (A) 30 answers %d, %s", selected, length, answer, name);
    memset(buffer, 0xEE, sizeof buffer);
    answer = (int)SendMessageW(g_combo, WM_GETTEXT, 2, (LPARAM)buffer);
    bytes_name(buffer, sizeof buffer, data, name);
    say("selected %d: the combo's WM_GETTEXT (W) 2 answers %d, %s", selected, answer, name);
}

static void measure(const char *when)
{
    MEASUREITEMSTRUCT m;
    int id;
    for (id = -1; id <= 0; id++) {
        LRESULT result;
        memset(&m, 0, sizeof m);
        m.CtlType = ODT_COMBOBOX;
        m.CtlID = 77;
        m.itemID = (UINT)id;
        m.itemWidth = 55;
        m.itemHeight = 99;
        g_quiet = TRUE;
        result = SendMessageW(g_ex, WM_MEASUREITEM, 77, (LPARAM)&m);
        g_quiet = FALSE;
        say("%s: WM_MEASUREITEM itemID %d, itemWidth 55 itemHeight 99, to the comboex answers %d: itemWidth %u itemHeight %u; CB_GETITEMHEIGHT %d is %d", when, id, (int)result, m.itemWidth,
            m.itemHeight, id, (int)SendMessageW(g_combo, CB_GETITEMHEIGHT, (WPARAM)id, 0));
    }
}

static void colours(void)
{
    static const UINT messages[] = {WM_CTLCOLORMSGBOX, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORBTN, WM_CTLCOLORDLG, WM_CTLCOLORSCROLLBAR, WM_CTLCOLORSTATIC};
    int i, to;
    for (to = 0; to < 2; to++) {
        for (i = 0; i < 7; i++) {
            HDC dc = CreateCompatibleDC(NULL), plain = CreateCompatibleDC(NULL);
            HBRUSH brush, def;
            SetTextColor(dc, RGB(1, 2, 3));
            SetBkColor(dc, RGB(4, 5, 6));
            SetTextColor(plain, RGB(1, 2, 3));
            SetBkColor(plain, RGB(4, 5, 6));
            say("%s to the %s for the combo:", ctl_colour_name(messages[i]), to == 0 ? "comboex" : "combo");
            g_depth++;
            brush = (HBRUSH)SendMessageW(to == 0 ? g_ex : g_combo, messages[i], (WPARAM)dc, (LPARAM)g_combo);
            g_depth--;
            def = (HBRUSH)DefWindowProcW(g_top, messages[i], (WPARAM)plain, (LPARAM)g_combo);
            say("its answer: %s; the DC's text colour %s, background colour %s; %s", brush_name(brush), GetTextColor(dc) == RGB(1, 2, 3) ? "left" : "set", GetBkColor(dc) == RGB(4, 5, 6) ? "left" : "set",
                brush == def && GetTextColor(dc) == GetTextColor(plain) && GetBkColor(dc) == GetBkColor(plain) ? "all as DefWindowProc's" : "not as DefWindowProc's");
            DeleteDC(dc);
            DeleteDC(plain);
        }
    }
}

struct box {
    int left, top, right, bottom, count;
};

/* A row of the bitmap as runs of colour letters, a pair of runs that
 * repeats written once. */
static void row_runs(const DWORD *pixels, int y, int from, int to, char *out)
{
    char letter[BMP_W];
    int length[BMP_W], runs = 0, x, i;
    char *at = out;
    for (x = from; x < to; x++) {
        char c = colour_letter(pixels[y * BMP_W + x]);
        if (runs > 0 && letter[runs - 1] == c) {
            length[runs - 1]++;
        } else {
            letter[runs] = c;
            length[runs] = 1;
            runs++;
        }
    }
    for (i = 0; i < runs && at - out < 400;) {
        int repeat = 1;
        while (i + 2 * repeat + 1 < runs && letter[i + 2 * repeat] == letter[i] && length[i + 2 * repeat] == length[i] && letter[i + 2 * repeat + 1] == letter[i + 1] &&
               length[i + 2 * repeat + 1] == length[i + 1])
            repeat++;
        if (repeat > 2) {
            at += sprintf(at, "(%c%d %c%d)x%d ", letter[i], length[i], letter[i + 1], length[i + 1], repeat);
            i += 2 * repeat;
        } else {
            at += sprintf(at, "%c%d ", letter[i], length[i]);
            i++;
        }
    }
    *at = 0;
}

/* WM_DRAWITEM sent to the control with a memory DC, all magenta before;
 * what was painted there. */
static void draw(int id, UINT action, UINT state, int left, int top, int width, int height)
{
    BITMAPINFO info;
    DWORD *pixels = NULL;
    HDC dc = CreateCompatibleDC(NULL);
    HBITMAP bitmap, old;
    HBRUSH magenta = CreateSolidBrush(MAGENTA);
    RECT all = {0, 0, BMP_W, BMP_H};
    DRAWITEMSTRUCT d;
    struct box boxes[128];
    static const char letters[] = "WHTtGB01234?";
    char line[700], *at = line;
    COLORREF text_before, back_before;
    int x, y, i, mode_before;
    HGDIOBJ font_before;
    LRESULT result;
    memset(&info, 0, sizeof info);
    info.bmiHeader.biSize = sizeof info.bmiHeader;
    info.bmiHeader.biWidth = BMP_W;
    info.bmiHeader.biHeight = -BMP_H;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, (void **)&pixels, NULL, 0);
    old = (HBITMAP)SelectObject(dc, bitmap);
    if (g_dc_font)
        SelectObject(dc, g_font);
    FillRect(dc, &all, magenta);
    SetTextColor(dc, RGB(1, 2, 3));
    SetBkColor(dc, RGB(4, 5, 6));
    text_before = GetTextColor(dc);
    back_before = GetBkColor(dc);
    mode_before = GetBkMode(dc);
    font_before = GetCurrentObject(dc, OBJ_FONT);
    memset(&d, 0, sizeof d);
    d.CtlType = ODT_COMBOBOX;
    d.CtlID = 77;
    d.itemID = (UINT)id;
    d.itemAction = action;
    d.itemState = state;
    d.hwndItem = g_combo;
    d.hDC = dc;
    SetRect(&d.rcItem, left, top, left + width, top + height);
    d.itemData = id < 0 ? (ULONG_PTR)-1 : (ULONG_PTR)SendMessageW(g_combo, CB_GETITEMDATA, id, 0);
    say("WM_DRAWITEM itemID %d itemAction %u itemState %x rcItem %d,%d %dx%d, the selection %d:", id, action, state, left, top, width, height, (int)SendMessageW(g_combo, CB_GETCURSEL, 0, 0));
    g_depth++;
    g_quiet = TRUE;
    result = SendMessageW(g_ex, WM_DRAWITEM, 77, (LPARAM)&d);
    g_quiet = FALSE;
    GdiFlush();
    memset(boxes, 0, sizeof boxes);
    for (y = 0; y < BMP_H; y++) {
        for (x = 0; x < BMP_W; x++) {
            COLORREF c = pixels[y * BMP_W + x] & 0xFFFFFF;
            char letter;
            struct box *b;
            c = RGB(GetBValue(c), GetGValue(c), GetRValue(c));
            pixels[y * BMP_W + x] = c;
            letter = colour_letter(c);
            if (letter == 'M')
                continue;
            for (i = 0; i < 2; i++) {
                b = &boxes[i == 0 ? 'A' : (int)letter];
                if (b->count == 0) {
                    b->left = x;
                    b->top = y;
                    b->right = x + 1;
                    b->bottom = y + 1;
                } else {
                    if (x < b->left) b->left = x;
                    if (x >= b->right) b->right = x + 1;
                    if (y >= b->bottom) b->bottom = y + 1;
                }
                b->count++;
            }
        }
    }
    if (boxes['A'].count == 0) {
        at += sprintf(at, "nothing painted");
    } else {
        struct box *b = &boxes['A'];
        at += sprintf(at, "painted %d,%d %dx%d", b->left, b->top, b->right - b->left, b->bottom - b->top);
        for (i = 0; letters[i] != 0; i++) {
            b = &boxes[(int)letters[i]];
            if (b->count != 0)
                at += sprintf(at, "; %c %d,%d %dx%d of %d", letters[i], b->left, b->top, b->right - b->left, b->bottom - b->top, b->count);
        }
    }
    say("answers %d: %s", (int)result, line);
    say("the DC after: text colour %s, background colour %s, background mode %s, font %s", GetTextColor(dc) == text_before ? "left" : "changed", GetBkColor(dc) == back_before ? "left" : "changed",
        GetBkMode(dc) == mode_before ? "left" : "changed", GetCurrentObject(dc, OBJ_FONT) == font_before ? "left" : "changed");
    if (boxes['A'].count != 0) {
        row_runs(pixels, top, 0, BMP_W, line);
        say("row %d: %s", top, line);
        row_runs(pixels, top + 1, 0, BMP_W, line);
        say("row %d: %s", top + 1, line);
        row_runs(pixels, top + height / 2, 0, BMP_W, line);
        say("row %d: %s", top + height / 2, line);
        row_runs(pixels, top + height - 1, 0, BMP_W, line);
        say("row %d: %s", top + height - 1, line);
    }
    g_depth--;
    SelectObject(dc, old);
    DeleteObject(bitmap);
    DeleteObject(magenta);
    DeleteDC(dc);
}

static void draws(BOOL list_kind)
{
    static const UINT states[] = {0, ODS_SELECTED, ODS_SELECTED | ODS_FOCUS, ODS_FOCUS, ODS_DISABLED};
    int i, item;
    say("rows, no item selected:");
    g_depth++;
    for (item = 0; item < ITEMS; item++) {
        if (item == 1 || item == 3)
            continue;
        for (i = 0; i < 5; i++)
            draw(item, ODA_DRAWENTIRE, states[i], 0, 16, 244, 16);
    }
    draw(1, ODA_SELECT, ODS_SELECTED, 0, 16, 244, 16);
    draw(1, ODA_SELECT, 0, 0, 16, 244, 16);
    draw(1, ODA_FOCUS, ODS_SELECTED | ODS_FOCUS, 0, 16, 244, 16);
    draw(1, ODA_FOCUS, ODS_SELECTED, 0, 16, 244, 16);
    draw(1, ODA_FOCUS, ODS_FOCUS, 0, 16, 244, 16);
    draw(-1, ODA_FOCUS, 0, 0, 16, 244, 16);
    draw(-1, ODA_FOCUS, ODS_FOCUS, 0, 16, 244, 16);
    draw(-1, ODA_DRAWENTIRE, 0, 0, 16, 244, 16);
    draw(2, ODA_DRAWENTIRE, 0, 7, 5, 100, 30);
    g_depth--;
    say("the field, no item selected:");
    g_depth++;
    draw(-1, ODA_DRAWENTIRE, ODS_COMBOBOXEDIT, 3, 3, 223, 16);
    draw(-1, ODA_DRAWENTIRE, ODS_COMBOBOXEDIT | ODS_SELECTED | ODS_FOCUS, 3, 3, 223, 16);
    draw(2, ODA_DRAWENTIRE, ODS_COMBOBOXEDIT, 3, 3, 223, 16);
    g_depth--;
    SendMessageW(g_combo, CB_SETCURSEL, 2, 0);
    say("item 2 selected (CB_SETCURSEL to the combo):");
    g_depth++;
    draw(2, ODA_DRAWENTIRE, 0, 0, 16, 244, 16);
    draw(2, ODA_DRAWENTIRE, ODS_SELECTED, 0, 16, 244, 16);
    draw(0, ODA_DRAWENTIRE, 0, 0, 16, 244, 16);
    draw(0, ODA_DRAWENTIRE, ODS_SELECTED, 0, 16, 244, 16);
    draw(2, ODA_DRAWENTIRE, ODS_COMBOBOXEDIT, 3, 3, 223, 16);
    draw(2, ODA_DRAWENTIRE, ODS_COMBOBOXEDIT | ODS_SELECTED, 3, 3, 223, 16);
    draw(2, ODA_DRAWENTIRE, ODS_COMBOBOXEDIT | ODS_SELECTED | ODS_FOCUS, 3, 3, 223, 16);
    draw(2, ODA_DRAWENTIRE, ODS_COMBOBOXEDIT | ODS_DISABLED, 3, 3, 223, 16);
    draw(0, ODA_DRAWENTIRE, ODS_COMBOBOXEDIT, 3, 3, 223, 16);
    draw(4, ODA_DRAWENTIRE, ODS_COMBOBOXEDIT, 3, 3, 223, 16);
    draw(-1, ODA_DRAWENTIRE, ODS_COMBOBOXEDIT, 3, 3, 223, 16);
    g_depth--;
    SendMessageW(g_ex, CBEM_SETEXTENDEDSTYLE, 0, CBES_EX_NOEDITIMAGE);
    say("CBES_EX_NOEDITIMAGE:");
    g_depth++;
    draw(2, ODA_DRAWENTIRE, ODS_COMBOBOXEDIT, 3, 3, 223, 16);
    draw(2, ODA_DRAWENTIRE, 0, 0, 16, 244, 16);
    g_depth--;
    SendMessageW(g_ex, CBEM_SETEXTENDEDSTYLE, 0, CBES_EX_NOEDITIMAGEINDENT);
    say("CBES_EX_NOEDITIMAGEINDENT:");
    g_depth++;
    draw(2, ODA_DRAWENTIRE, ODS_COMBOBOXEDIT, 3, 3, 223, 16);
    draw(2, ODA_DRAWENTIRE, 0, 0, 16, 244, 16);
    g_depth--;
    SendMessageW(g_ex, CBEM_SETEXTENDEDSTYLE, 0, 0);
    SendMessageW(g_ex, CBEM_SETIMAGELIST, 0, 0);
    say("no image list:");
    g_depth++;
    draw(2, ODA_DRAWENTIRE, ODS_COMBOBOXEDIT, 3, 3, 223, 16);
    draw(2, ODA_DRAWENTIRE, 0, 0, 16, 244, 16);
    draw(2, ODA_DRAWENTIRE, ODS_SELECTED, 0, 16, 244, 16);
    draw(4, ODA_DRAWENTIRE, 0, 0, 16, 244, 16);
    g_depth--;
    SendMessageW(g_ex, CBEM_SETIMAGELIST, 0, (LPARAM)g_images);
    EnableWindow(g_ex, FALSE);
    say("the comboex disabled:");
    g_depth++;
    draw(2, ODA_DRAWENTIRE, ODS_COMBOBOXEDIT, 3, 3, 223, 16);
    draw(2, ODA_DRAWENTIRE, 0, 0, 16, 244, 16);
    g_depth--;
    EnableWindow(g_ex, TRUE);
    SendMessageW(g_combo, CB_SETCURSEL, (WPARAM)-1, 0);
    (void)list_kind;
}

/* The control's font (its cell 13 high) in the DC: where the text is in
 * rows of several heights, and a text wider than its row. */
static void font_draws(void)
{
    g_dc_font = TRUE;
    say("the control's font in the DC, no item selected:");
    g_depth++;
    draw(2, ODA_DRAWENTIRE, 0, 0, 16, 244, 16);
    draw(2, ODA_DRAWENTIRE, ODS_SELECTED, 0, 16, 244, 16);
    draw(2, ODA_DRAWENTIRE, ODS_SELECTED | ODS_FOCUS, 0, 16, 244, 16);
    draw(3, ODA_DRAWENTIRE, 0, 0, 16, 244, 16);
    draw(2, ODA_DRAWENTIRE, 0, 0, 16, 244, 17);
    draw(2, ODA_DRAWENTIRE, 0, 0, 16, 244, 20);
    draw(2, ODA_DRAWENTIRE, 0, 0, 16, 244, 13);
    draw(2, ODA_DRAWENTIRE, 0, 0, 16, 244, 10);
    draw(3, ODA_DRAWENTIRE, 0, 0, 16, 50, 16);
    draw(3, ODA_DRAWENTIRE, ODS_SELECTED | ODS_FOCUS, 0, 16, 50, 16);
    draw(3, ODA_FOCUS, ODS_FOCUS, 0, 16, 50, 16);
    draw(2, ODA_DRAWENTIRE, ODS_COMBOBOXEDIT, 3, 3, 223, 16);
    draw(2, ODA_DRAWENTIRE, ODS_COMBOBOXEDIT | ODS_SELECTED | ODS_FOCUS, 3, 3, 223, 16);
    draw(3, ODA_DRAWENTIRE, ODS_COMBOBOXEDIT | ODS_SELECTED | ODS_FOCUS, 3, 3, 40, 16);
    draw(2, ODA_DRAWENTIRE, ODS_COMBOBOXEDIT, 3, 3, 223, 19);
    g_depth--;
    g_dc_font = FALSE;
}

/* The callback item (4) asked for through the control. */
static void callbacks(void)
{
    COMBOBOXEXITEMW item;
    WCHAR text[40];
    int round;
    for (round = 0; round < 3; round++) {
        g_keep = round == 1;
        say("%s:", round == 0 ? "the parent's answers not kept" : round == 1 ? "the parent's answers with CBEIF_DI_SETITEM" : "after that");
        g_depth++;
        say("CB_GETLBTEXTLEN 4 to the comboex:");
        g_depth++;
        say("its answer: %d", (int)SendMessageW(g_ex, CB_GETLBTEXTLEN, 4, 0));
        g_depth--;
        memset(text, 0, sizeof text);
        say("CB_GETLBTEXT 4 to the comboex:");
        g_depth++;
        say("its answer: %d \"%ls\"", (int)SendMessageW(g_ex, CB_GETLBTEXT, 4, (LPARAM)text), text);
        g_depth--;
        memset(&item, 0, sizeof item);
        memset(text, 0, sizeof text);
        item.mask = CBEIF_TEXT;
        item.iItem = 4;
        item.pszText = text;
        item.cchTextMax = 40;
        say("CBEM_GETITEMW 4, CBEIF_TEXT:");
        g_depth++;
        say("its answer: %d \"%ls\"%s", (int)SendMessageW(g_ex, CBEM_GETITEMW, 0, (LPARAM)&item), item.pszText == text ? text : L"", item.pszText == text ? "" : " pszText changed");
        g_depth--;
        say("CB_FINDSTRINGEXACT called to the comboex:");
        g_depth++;
        say("its answer: %d", (int)SendMessageW(g_ex, CB_FINDSTRINGEXACT, (WPARAM)-1, (LPARAM)L"called"));
        g_depth--;
        draw(4, ODA_DRAWENTIRE, 0, 0, 16, 244, 16);
        g_depth--;
    }
    g_keep = FALSE;
}

static void deletes(void)
{
    say("CBEM_DELETEITEM 1:");
    g_depth++;
    say("its answer: %d", (int)SendMessageW(g_ex, CBEM_DELETEITEM, 1, 0));
    g_depth--;
    records("after it");
    snapshot();
    say("CB_DELETESTRING 0 to the combo:");
    g_depth++;
    say("its answer: %d", (int)SendMessageW(g_combo, CB_DELETESTRING, 0, 0));
    g_depth--;
    say("after it: the comboex's CB_GETCOUNT %d, its item 0's lParam %x", (int)SendMessageW(g_ex, CB_GETCOUNT, 0, 0), (unsigned)SendMessageW(g_ex, CB_GETITEMDATA, 0, 0));
    snapshot();
    say("CB_DELETESTRING 9 to the comboex:");
    g_depth++;
    say("its answer: %d", (int)SendMessageW(g_ex, CB_DELETESTRING, 9, 0));
    g_depth--;
    say("CB_RESETCONTENT to the comboex:");
    g_depth++;
    say("its answer: %d", (int)SendMessageW(g_ex, CB_RESETCONTENT, 0, 0));
    g_depth--;
    fill();
    SendMessageW(g_ex, CB_SETCURSEL, 1, 0);
    say("DestroyWindow(comboex), five items, item 1 selected:");
    g_depth++;
    DestroyWindow(g_ex);
    g_depth--;
}

static void round_of(const char *name, DWORD style, BOOL list_kind)
{
    HFONT large;
    printf("round %s: style %08lx\n", name, (unsigned long)style);
    make(style);
    measure("made");
    SendMessageW(g_ex, WM_SETFONT, (WPARAM)g_font, TRUE);
    measure("with the font");
    SendMessageW(g_ex, CBEM_SETIMAGELIST, 0, (LPARAM)g_images);
    measure("with the images");
    fill();
    records("with five items");
    insert(0, L"first", 0, 0, 0, 0x7777);
    say("an item inserted at 0: item 1's CB_GETITEMDATA of the combo is %s, the last one's %s", (ULONG_PTR)SendMessageW(g_combo, CB_GETITEMDATA, 1, 0) == g_record[0] ? "what item 0's was" : "another",
        (ULONG_PTR)SendMessageW(g_combo, CB_GETITEMDATA, 5, 0) == g_record[4] ? "what item 4's was" : "another");
    {
        COMBOBOXEXITEMW item;
        ULONG_PTR before = (ULONG_PTR)SendMessageW(g_combo, CB_GETITEMDATA, 1, 0);
        memset(&item, 0, sizeof item);
        item.mask = CBEIF_TEXT | CBEIF_LPARAM;
        item.iItem = 1;
        item.pszText = L"a much longer text than before";
        item.lParam = 0x1112;
        SendMessageW(g_ex, CBEM_SETITEMW, 0, (LPARAM)&item);
        say("CBEM_SETITEMW of item 1's text and lParam: its CB_GETITEMDATA of the combo is %s, its CB_GETLBTEXTLEN of the combo %d", (ULONG_PTR)SendMessageW(g_combo, CB_GETITEMDATA, 1, 0) == before ? "what it was" : "another",
            (int)SendMessageW(g_combo, CB_GETLBTEXTLEN, 1, 0));
        item.pszText = (WCHAR *)g_text[0];
        item.lParam = g_lparam[0];
        SendMessageW(g_ex, CBEM_SETITEMW, 0, (LPARAM)&item);
    }
    SendMessageW(g_ex, CBEM_DELETEITEM, 0, 0);
    snapshot();
    combo_text(-1);
    combo_text(2);
    combo_text(3);
    SendMessageW(g_combo, CB_SETCURSEL, (WPARAM)-1, 0);
    colours();
    draws(list_kind);
    font_draws();
    callbacks();
    large = CreateFontW(-27, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, NONANTIALIASED_QUALITY, 0, L"MS Shell Dlg");
    SendMessageW(g_ex, WM_SETFONT, (WPARAM)large, TRUE);
    measure("with a font of 27 pixels");
    SendMessageW(g_ex, WM_SETFONT, (WPARAM)g_font, TRUE);
    deletes();
    DeleteObject(large);
}

int main(void)
{
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_USEREX_CLASSES | ICC_STANDARD_CLASSES};
    WNDCLASSW wc;
    HDC screen;
    TEXTMETRICW metrics;
    HGDIOBJ old;
    int i;
    InitCommonControlsEx(&icc);
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = top_proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"cb2423top";
    RegisterClassW(&wc);
    g_top = CreateWindowExW(0, L"cb2423top", L"", WS_POPUP | WS_VISIBLE, 0, 0, 400, 300, NULL, NULL, wc.hInstance, NULL);
    g_font = CreateFontW(-11, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, NONANTIALIASED_QUALITY, 0, L"MS Shell Dlg");
    screen = GetDC(NULL);
    old = SelectObject(screen, g_font);
    GetTextMetricsW(screen, &metrics);
    SelectObject(screen, old);
#ifdef CP_V6
    printf("program cbex2423: comctl32 6, pointer %d bytes, DPI %d, the font's cell %ld high\n", (int)sizeof(void *), GetDeviceCaps(screen, LOGPIXELSY), metrics.tmHeight);
#else
    printf("program cbex2423: comctl32 5.82, pointer %d bytes, DPI %d, the font's cell %ld high\n", (int)sizeof(void *), GetDeviceCaps(screen, LOGPIXELSY), metrics.tmHeight);
#endif
    printf("colours: W window %06lx, H highlight %06lx, T window text %06lx, t highlight text %06lx, G gray text %06lx, B button face %06lx; images 0 to 4 red, green, blue, yellow, cyan; ? any other\n",
           (unsigned long)GetSysColor(COLOR_WINDOW), (unsigned long)GetSysColor(COLOR_HIGHLIGHT), (unsigned long)GetSysColor(COLOR_WINDOWTEXT), (unsigned long)GetSysColor(COLOR_HIGHLIGHTTEXT),
           (unsigned long)GetSysColor(COLOR_GRAYTEXT), (unsigned long)GetSysColor(COLOR_BTNFACE));
    g_images = ImageList_Create(16, 16, ILC_COLOR24, 5, 0);
    for (i = 0; i < 5; i++) {
        HDC dc = CreateCompatibleDC(screen);
        HBITMAP bitmap = CreateCompatibleBitmap(screen, 16, 16);
        HGDIOBJ before = SelectObject(dc, bitmap);
        HBRUSH brush = CreateSolidBrush(g_image_colour[i]);
        RECT all = {0, 0, 16, 16};
        FillRect(dc, &all, brush);
        SelectObject(dc, before);
        ImageList_Add(g_images, bitmap, NULL);
        DeleteObject(brush);
        DeleteObject(bitmap);
        DeleteDC(dc);
    }
    ReleaseDC(NULL, screen);
    round_of("l CBS_DROPDOWNLIST", CBS_DROPDOWNLIST, TRUE);
    round_of("d CBS_DROPDOWN | CBS_AUTOHSCROLL", CBS_DROPDOWN | CBS_AUTOHSCROLL, FALSE);
    printf("done\n");
    return 0;
}
