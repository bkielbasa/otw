/* What a list view with LVS_OWNERDRAWFIXED sends its parent, when, and
 * with what: WM_MEASUREITEM (and the row height it makes), WM_DRAWITEM,
 * the custom draw stages and LVN_GETDISPINFO around them, in every view
 * (#2845).
 *
 * After each paint the pixels of the rows that are not the list's
 * background are counted: the parent draws nothing, so they are what the
 * list draws by itself.
 *
 * Built twice (lvod2845.yml): without a manifest (comctl32 version 5) and
 * with ctl2222v6.rc (version 6).
 */
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

static HWND parent, list;
static int log_on, measure_to, prepaint_answer, item_answer;

static const char *state_text(HDC dc)
{
    static char text[128];
    RECT clip = { 0, 0, 0, 0 };
    int kind = GetClipBox(dc, &clip);
    HFONT font = (HFONT)GetCurrentObject(dc, OBJ_FONT);
    sprintf(text, "text=%06lx bk=%06lx mode=%d font=%s clip=%d:%ld,%ld,%ld,%ld", GetTextColor(dc), GetBkColor(dc), GetBkMode(dc),
            font == (HFONT)SendMessageW(list, WM_GETFONT, 0, 0) ? "list" : font == GetStockObject(SYSTEM_FONT) ? "system" : "other",
            kind, clip.left, clip.top, clip.right, clip.bottom);
    return text;
}

static LRESULT CALLBACK proc(HWND h, UINT m, WPARAM w, LPARAM l)
{
    if (m == WM_MEASUREITEM) {
        MEASUREITEMSTRUCT *mi = (MEASUREITEMSTRUCT *)l;
        printf("  MEASUREITEM wparam=%u type=%u id=%u item=%d width=%u height=%u data=%lx\n", (UINT)w, mi->CtlType, mi->CtlID, (int)mi->itemID,
               mi->itemWidth, mi->itemHeight, (unsigned long)mi->itemData);
        if (measure_to) mi->itemHeight = measure_to;
        return TRUE;
    }
    if (m == WM_DRAWITEM) {
        DRAWITEMSTRUCT *d = (DRAWITEMSTRUCT *)l;
        if (log_on)
            printf("  DRAWITEM wparam=%u type=%u id=%u item=%d action=%x state=%x own=%d rect=%ld,%ld,%ld,%ld data=%lx %s\n", (UINT)w, d->CtlType,
                   d->CtlID, (int)d->itemID, d->itemAction, d->itemState, d->hwndItem == list, d->rcItem.left, d->rcItem.top, d->rcItem.right,
                   d->rcItem.bottom, (unsigned long)d->itemData, state_text(d->hDC));
        return TRUE;
    }
    if (m == WM_NOTIFY) {
        NMHDR *n = (NMHDR *)l;
        if (n->code == NM_CUSTOMDRAW && n->hwndFrom == list) {
            NMCUSTOMDRAW *c = (NMCUSTOMDRAW *)l;
            if (log_on)
                printf("  stage=%lx item=%d state=%x rect=%ld,%ld,%ld,%ld\n", c->dwDrawStage, (int)c->dwItemSpec, c->uItemState, c->rc.left,
                       c->rc.top, c->rc.right, c->rc.bottom);
            return c->dwDrawStage == CDDS_PREPAINT ? prepaint_answer : c->dwDrawStage == CDDS_ITEMPREPAINT ? item_answer : 0;
        }
        if (n->code == LVN_GETDISPINFOW || n->code == LVN_GETDISPINFOA) {
            LVITEMW *i = &((NMLVDISPINFOW *)l)->item;
            if (log_on) printf("  GETDISPINFO item=%d sub=%d mask=%x\n", i->iItem, i->iSubItem, i->mask);
            if ((i->mask & LVIF_TEXT) && i->cchTextMax) i->pszText[0] = 0;
            return 0;
        }
        if (n->code == LVN_ODCACHEHINT && log_on) printf("  CACHEHINT %d..%d\n", ((NMLVCACHEHINT *)l)->iFrom, ((NMLVCACHEHINT *)l)->iTo);
        return 0;
    }
    return DefWindowProcW(h, m, w, l);
}

static void pump(void)
{
    MSG msg;
    while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE)) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

static void rows(const char *when)
{
    RECT bounds = { LVIR_BOUNDS, 0, 0, 0 };
    SendMessageW(list, LVM_GETITEMRECT, 0, (LPARAM)&bounds);
    printf("  rows %s: item0=%ld,%ld,%ld,%ld page=%d\n", when, bounds.left, bounds.top, bounds.right, bounds.bottom,
           (int)SendMessageW(list, LVM_GETCOUNTPERPAGE, 0, 0));
}

/* A list of four items (two columns), item 1 selected with the focus. */
static void make(const char *name, DWORD style, DWORD ex)
{
    LVCOLUMNW column;
    LVITEMW item;
    int i;
    printf("== %s style=%lx ex=%lx measure_to=%d\n", name, style, ex, measure_to);
    log_on = 0;
    list = CreateWindowExW(0, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | style, 0, 0, 200, 150, parent, (HMENU)77, GetModuleHandleW(NULL), NULL);
    SendMessageW(list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, ex);
    memset(&column, 0, sizeof column);
    column.mask = LVCF_TEXT | LVCF_WIDTH;
    column.cx = 60;
    column.pszText = L"One";
    SendMessageW(list, LVM_INSERTCOLUMNW, 0, (LPARAM)&column);
    column.cx = 50;
    column.pszText = L"Two";
    SendMessageW(list, LVM_INSERTCOLUMNW, 1, (LPARAM)&column);
    if (style & LVS_OWNERDATA) SendMessageW(list, LVM_SETITEMCOUNT, 4, 0);
    else for (i = 0; i < 4; i++) {
        memset(&item, 0, sizeof item);
        item.mask = LVIF_TEXT | LVIF_PARAM;
        item.iItem = i;
        item.lParam = 0x1000 + i;
        item.pszText = i == 2 ? LPSTR_TEXTCALLBACKW : L"Text";
        SendMessageW(list, LVM_INSERTITEMW, 0, (LPARAM)&item);
    }
    memset(&item, 0, sizeof item);
    item.stateMask = item.state = LVIS_SELECTED | LVIS_FOCUSED;
    SendMessageW(list, LVM_SETITEMSTATE, 1, (LPARAM)&item);
    rows("made");
}

static void paint(const char *when)
{
    HDC dc;
    RECT client;
    int x, y, other = 0, top;
    RECT bounds = { LVIR_BOUNDS, 0, 0, 0 };
    pump();
    printf(" paint %s\n", when);
    log_on = 1;
    RedrawWindow(list, NULL, NULL, RDW_INVALIDATE | RDW_ERASE | RDW_UPDATENOW);
    log_on = 0;
    GetClientRect(list, &client);
    SendMessageW(list, LVM_GETITEMRECT, 0, (LPARAM)&bounds);
    top = bounds.top < 0 ? 0 : bounds.top;
    dc = GetDC(list);
    for (y = top; y < client.bottom; y++)
        for (x = 0; x < client.right; x++)
            if (GetPixel(dc, x, y) != GetSysColor(COLOR_WINDOW)) other++;
    ReleaseDC(list, dc);
    printf("  drawn by the list itself: %d pixels\n", other);
}

static void end(void)
{
    DestroyWindow(list);
    pump();
    list = NULL;
}

int main(void)
{
    static const struct { const char *name; DWORD style, ex; } kinds[] = {
        { "report", LVS_REPORT, 0 },
        { "report-fullrow-grid", LVS_REPORT, LVS_EX_FULLROWSELECT | LVS_EX_GRIDLINES },
        { "report-showsel", LVS_REPORT | LVS_SHOWSELALWAYS, 0 },
        { "report-checks", LVS_REPORT, LVS_EX_CHECKBOXES },
        { "report-ownerdata", LVS_REPORT | LVS_OWNERDATA, 0 },
        { "report-buffered", LVS_REPORT, LVS_EX_DOUBLEBUFFER },
        { "icon", LVS_ICON, 0 },
        { "small", LVS_SMALLICON, 0 },
        { "list", LVS_LIST, 0 },
    };
    INITCOMMONCONTROLSEX init = { sizeof init, ICC_LISTVIEW_CLASSES };
    WNDCLASSW wc;
    HFONT font;
    int i;

    setvbuf(stdout, NULL, _IONBF, 0);
    InitCommonControlsEx(&init);
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"lvod2845";
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    RegisterClassW(&wc);
    parent = CreateWindowExW(WS_EX_TOPMOST, L"lvod2845", L"", WS_POPUP | WS_VISIBLE, 50, 50, 300, 260, NULL, NULL, wc.hInstance, NULL);
    SetForegroundWindow(parent);
    font = CreateFontW(-24, 0, 0, 0, 400, 0, 0, 0, 0, 0, 0, 0, 0, L"Tahoma");

    /* When the parent is asked for the height, and what it does. */
    for (i = 0; i < 3; i++) {
        static const int heights[] = { 0, 30, 5 };
        measure_to = heights[i];
        make("measure", LVS_REPORT | LVS_OWNERDRAWFIXED, 0);
        printf(" WM_SETFONT\n");
        SendMessageW(list, WM_SETFONT, (WPARAM)font, 0);
        rows("font");
        printf(" small images 40 high\n");
        SendMessageW(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)ImageList_Create(16, 40, ILC_COLOR24, 1, 1));
        rows("images");
        printf(" to the icon view and back\n");
        SetWindowLongW(list, GWL_STYLE, (GetWindowLongW(list, GWL_STYLE) & ~LVS_TYPEMASK) | LVS_ICON);
        SetWindowLongW(list, GWL_STYLE, (GetWindowLongW(list, GWL_STYLE) & ~LVS_TYPEMASK) | LVS_REPORT);
        rows("back");
        printf(" WM_SIZE\n");
        SetWindowPos(list, NULL, 0, 0, 180, 140, SWP_NOZORDER);
        rows("size");
        end();
    }
    measure_to = 30;
    make("measure, the style given later", LVS_REPORT, 0);
    printf(" style\n");
    SetWindowLongW(list, GWL_STYLE, GetWindowLongW(list, GWL_STYLE) | LVS_OWNERDRAWFIXED);
    rows("style");
    paint("style given");
    printf(" WM_SETFONT\n");
    SendMessageW(list, WM_SETFONT, (WPARAM)font, 0);
    rows("font");
    end();

    measure_to = 0;
    for (i = 0; i < (int)(sizeof kinds / sizeof kinds[0]); i++) {
        prepaint_answer = 0;
        make(kinds[i].name, kinds[i].style | LVS_OWNERDRAWFIXED, kinds[i].ex);
        SetFocus(parent);
        paint("no focus");
        SetFocus(list);
        paint("focus");
        if (i == 0) {
            prepaint_answer = CDRF_NOTIFYITEMDRAW;
            item_answer = CDRF_NOTIFYSUBITEMDRAW | CDRF_NOTIFYPOSTPAINT;
            paint("NOTIFYITEMDRAW, then NOTIFYSUBITEMDRAW and NOTIFYPOSTPAINT");
            item_answer = CDRF_SKIPDEFAULT;
            paint("NOTIFYITEMDRAW, then SKIPDEFAULT");
            prepaint_answer = CDRF_SKIPDEFAULT;
            paint("SKIPDEFAULT");
            prepaint_answer = CDRF_NOTIFYPOSTPAINT;
            paint("NOTIFYPOSTPAINT");
            prepaint_answer = 0;
            SendMessageW(list, LVM_SETCOLUMNWIDTH, 0, 300);
            SendMessageW(list, LVM_SCROLL, 20, 0);
            paint("a column of 300, scrolled by 20");
            SendMessageW(list, LVM_SETTEXTCOLOR, 0, RGB(1, 2, 3));
            SendMessageW(list, LVM_SETTEXTBKCOLOR, 0, RGB(4, 5, 6));
            paint("colours set");
            EnableWindow(list, FALSE);
            paint("disabled");
        }
        end();
    }
    return 0;
}
