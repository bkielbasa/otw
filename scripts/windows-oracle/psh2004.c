/* How big a property sheet makes its pages (#2004: 7-Zip's Options sheet
 * has pages of different template sizes; OTW left the smaller ones at
 * their own size, the rest of the tab control's area another colour).
 * A modeless sheet with three pages: 0 is 220 x 150 dialog units, 1 is
 * 120 x 60, 2 is 300 x 40 (wider, lower). Each page is shown in turn and
 * the sheet's, the tab control's and the page's rectangles (in the sheet's
 * client coordinates) are printed, the tab control's display area
 * (TCM_ADJUSTRECT), and the colours of the page at its centre, at the
 * corners of its template's own size (inside and just past it) and at its
 * bottom right. A page's background is its WM_CTLCOLORDLG brush: the
 * dialog procedure answers nothing.
 *
 *   cl /nologo /W3 psh2004.c user32.lib gdi32.lib comctl32.lib
 *   psh2004.exe > psh2004.txt
 *
 * With /DV6, comctl32 version 6 (a manifest dependency, as 7-Zip has).
 */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <prsht.h>
#include <stdio.h>
#ifdef V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static INT_PTR CALLBACK page_proc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    return msg == WM_INITDIALOG;
}

/* A DLGTEMPLATE cx x cy with no controls, in MS Shell Dlg 8. */
static DLGTEMPLATE *page_template(WORD *buf, short cx, short cy) {
    DLGTEMPLATE *t = (DLGTEMPLATE *)buf;
    t->style = WS_CHILD | DS_SETFONT | WS_CAPTION;
    t->dwExtendedStyle = 0;
    t->cdit = 0;
    t->x = 0;
    t->y = 0;
    t->cx = cx;
    t->cy = cy;
    WORD *p = (WORD *)(t + 1);
    *p++ = 0; /* menu */
    *p++ = 0; /* class */
    *p++ = 0; /* title */
    *p++ = 8; /* point size */
    const wchar_t *face = L"MS Shell Dlg";
    while ((*p++ = *face++) != 0) {
    }
    return t;
}

static void rect_in(HWND sheet, HWND w, const char *name) {
    RECT r;
    GetWindowRect(w, &r);
    MapWindowPoints(NULL, sheet, (POINT *)&r, 2);
    printf("  %s %ld %ld %ld %ld (%ld x %ld)\n", name, r.left, r.top, r.right, r.bottom, r.right - r.left, r.bottom - r.top);
}

int main(void) {
    static WORD bufs[3][64];
    static const short sizes[3][2] = {{220, 150}, {120, 60}, {300, 40}};
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_TAB_CLASSES};
    InitCommonControlsEx(&icc);
    PROPSHEETPAGEW pages[3];
    static const wchar_t *titles[3] = {L"Big", L"Small", L"Wide"};
    for (int i = 0; i < 3; i++) {
        ZeroMemory(&pages[i], sizeof pages[i]);
        pages[i].dwSize = sizeof pages[i];
        pages[i].dwFlags = PSP_DLGINDIRECT | PSP_USETITLE;
        pages[i].pResource = page_template(bufs[i], sizes[i][0], sizes[i][1]);
        pages[i].pfnDlgProc = page_proc;
        pages[i].pszTitle = titles[i];
    }
    PROPSHEETHEADERW h;
    ZeroMemory(&h, sizeof h);
    h.dwSize = sizeof h;
    h.dwFlags = PSH_PROPSHEETPAGE | PSH_MODELESS | PSH_NOAPPLYNOW;
    h.pszCaption = L"psh2004";
    h.nPages = 3;
    h.ppsp = pages;
    HWND sheet = (HWND)PropertySheetW(&h);
    if (!sheet) {
        printf("PropertySheet failed %lu\n", GetLastError());
        return 1;
    }
    HWND tab = PropSheet_GetTabControl(sheet);
    RECT client;
    GetClientRect(sheet, &client);
    printf("sheet client %ld x %ld\n", client.right, client.bottom);
    rect_in(sheet, tab, "tab");
    RECT area;
    GetClientRect(tab, &area);
    SendMessageW(tab, TCM_ADJUSTRECT, FALSE, (LPARAM)&area);
    MapWindowPoints(tab, sheet, (POINT *)&area, 2);
    printf("  display area %ld %ld %ld %ld\n", area.left, area.top, area.right, area.bottom);
    for (int i = 0; i < 3; i++) {
        PropSheet_SetCurSel(sheet, NULL, i);
        MSG msg;
        while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE)) {
            if (!PropSheet_IsDialogMessage(sheet, &msg)) {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        HWND page = PropSheet_GetCurrentPageHwnd(sheet);
        printf("page %d (%d x %d units):\n", i, sizes[i][0], sizes[i][1]);
        rect_in(sheet, page, "page");
        RECT own = {0, 0, sizes[i][0], sizes[i][1]};
        MapDialogRect(page, &own);
        printf("  its template %ld x %ld pixels\n", own.right, own.bottom);
        RECT pc;
        GetClientRect(page, &pc);
        RedrawWindow(page, NULL, NULL, RDW_INVALIDATE | RDW_ERASE | RDW_UPDATENOW | RDW_ALLCHILDREN);
        HDC dc = GetDC(page);
        printf("  colours: centre %06lx, inside its own corner %06lx, past it %06lx, bottom right %06lx\n", (unsigned long)GetPixel(dc, pc.right / 2, pc.bottom / 2),
               (unsigned long)GetPixel(dc, own.right - 2, own.bottom - 2), (unsigned long)GetPixel(dc, own.right + 2 < pc.right ? own.right + 2 : pc.right - 1, own.bottom + 2 < pc.bottom ? own.bottom + 2 : pc.bottom - 1),
               (unsigned long)GetPixel(dc, pc.right - 2, pc.bottom - 2));
        ReleaseDC(page, dc);
        HDC sdc = GetDC(sheet);
        printf("  the sheet's colour in the display area's bottom right %06lx\n", (unsigned long)GetPixel(sdc, area.right - 3, area.bottom - 3));
        ReleaseDC(sheet, sdc);
    }
    DestroyWindow(sheet);
    return 0;
}
