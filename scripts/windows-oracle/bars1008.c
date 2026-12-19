/* What bars985.c left open (#1008): a toolbar's bitmap size (the default,
 * after TB_SETBITMAPSIZE 0 x 0, after the standard images) and its
 * buttons' size for labels with bitmaps of a given size; whether a status
 * bar takes SBARS_SIZEGRIP from a sizable parent.
 *
 *   cl /nologo /W3 bars1008.c user32.lib gdi32.lib comctl32.lib
 *   bars1008.exe > bars1008.txt
 *
 * No manifest: comctl32 version 5. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

static HWND top;

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void bitmap_size(HWND tb, const char *when) {
    /* There is no TB_GETBITMAPSIZE: the image list's size and
     * TB_GETBUTTONSIZE are what can be read. */
    HIMAGELIST il = (HIMAGELIST)SendMessageW(tb, TB_GETIMAGELIST, 0, 0);
    int cx = -1, cy = -1;
    if (il)
        ImageList_GetIconSize(il, &cx, &cy);
    DWORD size = (DWORD)SendMessageW(tb, TB_GETBUTTONSIZE, 0, 0);
    printf("    %s: image list %s %d x %d; TB_GETBUTTONSIZE %u x %u\n", when, il ? "yes" : "none", cx, cy, LOWORD(size), HIWORD(size));
}

/* bitmap: 0 leave it, else TB_SETBITMAPSIZE (w, h) first; std: add the
 * standard small images; labels: add "First", "Second", "Ab". */
static void toolbar_case(const char *what, DWORD style, int set, int w, int h, int std, int labels) {
    HWND tb = CreateWindowExW(0, TOOLBARCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER | style, 10, 150, 300, 60, top, (HMENU)102, 0, 0);
    SendMessageW(tb, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
    printf("  toolbar, %s\n", what);
    bitmap_size(tb, "made");
    if (set) {
        SendMessageW(tb, TB_SETBITMAPSIZE, 0, MAKELONG(w, h));
        bitmap_size(tb, "after TB_SETBITMAPSIZE");
    }
    if (std) {
        TBADDBITMAP ab = {HINST_COMMCTRL, IDB_STD_SMALL_COLOR};
        SendMessageW(tb, TB_ADDBITMAP, 0, (LPARAM)&ab);
        bitmap_size(tb, "after TB_ADDBITMAP IDB_STD_SMALL_COLOR");
    }
    TBBUTTON buttons[3];
    memset(buttons, 0, sizeof buttons);
    static const WCHAR *const texts[] = {L"First", L"Second", L"Ab"};
    for (int i = 0; i < 3; i++) {
        buttons[i].iBitmap = std ? i : I_IMAGENONE;
        buttons[i].idCommand = 1 + i;
        buttons[i].fsState = TBSTATE_ENABLED;
        buttons[i].fsStyle = BTNS_BUTTON;
        buttons[i].iString = labels ? (INT_PTR)texts[i] : 0;
    }
    SendMessageW(tb, TB_ADDBUTTONSW, 3, (LPARAM)buttons);
    bitmap_size(tb, "after the buttons");
    if (set) {
        SendMessageW(tb, TB_SETBITMAPSIZE, 0, MAKELONG(w, h));
        bitmap_size(tb, "after TB_SETBITMAPSIZE again");
    }
    RECT r = {0};
    SendMessageW(tb, TB_GETITEMRECT, 2, (LPARAM)&r);
    printf("    button 2: %ld,%ld..%ld,%ld\n", r.left, r.top, r.right, r.bottom);
    DestroyWindow(tb);
}

static void toolbars(void) {
    printf("toolbars (CCS_NODIVIDER | CCS_NOPARENTALIGN | CCS_NORESIZE, three buttons without BTNS_AUTOSIZE)\n");
    toolbar_case("no labels", 0, 0, 0, 0, 0, 0);
    toolbar_case("labels", 0, 0, 0, 0, 0, 1);
    toolbar_case("TBSTYLE_LIST, labels", TBSTYLE_LIST, 0, 0, 0, 0, 1);
    toolbar_case("labels, standard images", 0, 0, 0, 0, 1, 1);
    toolbar_case("TBSTYLE_LIST, labels, standard images", TBSTYLE_LIST, 0, 0, 0, 1, 1);
    toolbar_case("no labels, standard images", 0, 0, 0, 0, 1, 0);
    toolbar_case("labels, bitmaps 0 x 0", 0, 1, 0, 0, 0, 1);
    toolbar_case("TBSTYLE_LIST, labels, bitmaps 0 x 0", TBSTYLE_LIST, 1, 0, 0, 0, 1);
    toolbar_case("no labels, bitmaps 0 x 0", 0, 1, 0, 0, 0, 0);
    toolbar_case("labels, bitmaps 16 x 15", 0, 1, 16, 15, 0, 1);
    toolbar_case("TBSTYLE_LIST, labels, bitmaps 16 x 15", TBSTYLE_LIST, 1, 16, 15, 0, 1);
    toolbar_case("labels, bitmaps 16 x 16", 0, 1, 16, 16, 0, 1);
    toolbar_case("labels, bitmaps 20 x 10", 0, 1, 20, 10, 0, 1);
    toolbar_case("TBSTYLE_LIST, labels, bitmaps 20 x 10", TBSTYLE_LIST, 1, 20, 10, 0, 1);
    toolbar_case("labels, bitmaps 20 x 30", 0, 1, 20, 30, 0, 1);
    toolbar_case("TBSTYLE_LIST, labels, bitmaps 20 x 30", TBSTYLE_LIST, 1, 20, 30, 0, 1);
    toolbar_case("no labels, bitmaps 20 x 10", 0, 1, 20, 10, 0, 0);
    toolbar_case("no labels, bitmaps 1 x 1", 0, 1, 1, 1, 0, 0);
}

static void status_case(const char *what, HWND parent, DWORD style) {
    HWND sb = CreateWindowExW(0, STATUSCLASSNAMEW, L"Ready", WS_CHILD | WS_VISIBLE | style, 0, 0, 0, 0, parent, (HMENU)104, 0, 0);
    RECT part = {0}, cr;
    SendMessageW(sb, SB_GETRECT, 0, (LPARAM)&part);
    GetClientRect(sb, &cr);
    printf("  status bar, %s: style %08lx; client %ld x %ld; SB_GETRECT 0 %ld %ld %ld %ld", what, (unsigned long)GetWindowLongW(sb, GWL_STYLE), cr.right, cr.bottom, part.left, part.top, part.right, part.bottom);
    int parts[2] = {100, -1};
    SendMessageW(sb, SB_SETPARTS, 2, (LPARAM)parts);
    SendMessageW(sb, SB_GETRECT, 1, (LPARAM)&part);
    printf("; two parts: SB_GETRECT 1 %ld %ld %ld %ld\n", part.left, part.top, part.right, part.bottom);
    DestroyWindow(sb);
}

static void statuses(void) {
    printf("status bars\n");
    HWND thick = CreateWindowExW(0, L"Bars1008", L"thick", WS_POPUP | WS_THICKFRAME | WS_VISIBLE, 150, 150, 300, 200, 0, 0, 0, 0);
    HWND caption = CreateWindowExW(0, L"Bars1008", L"caption", WS_POPUP | WS_CAPTION | WS_VISIBLE, 150, 150, 300, 200, 0, 0, 0, 0);
    HWND child = CreateWindowExW(0, L"Bars1008", L"child", WS_CHILD | WS_VISIBLE, 0, 0, 300, 200, top, 0, 0, 0);
    status_case("no grip in a WS_OVERLAPPEDWINDOW", top, 0);
    status_case("SBARS_SIZEGRIP in a WS_OVERLAPPEDWINDOW", top, SBARS_SIZEGRIP);
    status_case("no grip, CCS_TOP, in a WS_OVERLAPPEDWINDOW", top, CCS_TOP);
    status_case("no grip, CCS_NOPARENTALIGN, in a WS_OVERLAPPEDWINDOW", top, CCS_NOPARENTALIGN);
    status_case("no grip in a WS_POPUP | WS_THICKFRAME", thick, 0);
    status_case("no grip in a WS_POPUP | WS_CAPTION", caption, 0);
    status_case("no grip in a WS_CHILD of a WS_OVERLAPPEDWINDOW", child, 0);
    SetWindowLongW(top, GWL_STYLE, GetWindowLongW(top, GWL_STYLE) & ~WS_THICKFRAME);
    status_case("no grip in a WS_OVERLAPPEDWINDOW without WS_THICKFRAME", top, 0);
    HWND sb = CreateWindowExW(0, STATUSCLASSNAMEW, L"Ready", WS_CHILD | WS_VISIBLE, 0, 0, 0, 0, top, (HMENU)104, 0, 0);
    SetWindowLongW(top, GWL_STYLE, GetWindowLongW(top, GWL_STYLE) | WS_THICKFRAME);
    RECT part = {0};
    SendMessageW(sb, WM_SIZE, 0, 0);
    SendMessageW(sb, SB_GETRECT, 0, (LPARAM)&part);
    printf("  status bar made without WS_THICKFRAME, the parent sizable afterwards: style %08lx; SB_GETRECT 0 %ld %ld %ld %ld\n", (unsigned long)GetWindowLongW(sb, GWL_STYLE), part.left, part.top, part.right, part.bottom);
    DestroyWindow(sb);
    DestroyWindow(child);
    DestroyWindow(caption);
    DestroyWindow(thick);
}

int main(void) {
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_BAR_CLASSES | ICC_COOL_CLASSES};
    InitCommonControlsEx(&icc);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.lpszClassName = L"Bars1008";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"Bars1008", L"Bars1008", WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 420, 340, 0, 0, 0, 0);
    RECT r;
    GetClientRect(top, &r);
    printf("bars1008: comctl32 %s; a WS_OVERLAPPEDWINDOW 420 x 340, client %ld x %ld\n", GetProcAddress(GetModuleHandleW(L"comctl32.dll"), "TaskDialog") ? "6" : "5", r.right, r.bottom);
    toolbars();
    statuses();
    DestroyWindow(top);
    return 0;
}
