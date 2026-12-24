/* paint1925: which built-in controls draw WM_PAINT into a DC given in
 * wParam (#1925), as the Delphi VCL paints a double-buffered control
 * (BeginPaint on it, WM_PAINT with its memory DC, a copy of that DC to
 * the window), and what each leaves of the window's update region and
 * its own surface; WM_PRINTCLIENT and WM_ERASEBKGND with the same DC for
 * comparison.
 *
 * Built twice: plain (common controls 5) and with /DV6 (a common
 * controls 6 manifest).
 *
 * Per control, one line:
 *   CLASS DESC vN paint-valid: mem=CHANGED/TOTAL surface=CHANGED/TOTAL
 *       upd-before=yes|no upd-after=yes|no[(rect)] ret=N
 *   paint-invalid: (the same after InvalidateRect(NULL, FALSE))
 *   printclient: mem=CHANGED diff-from-paint=N ret=N
 *   erase: mem=CHANGED ret=N surface=CHANGED
 * mem counts the memory DC's pixels that are no longer the marker
 * (0x123456); surface counts the window's own pixels (read back through
 * GetDC) that are no longer the magenta they were filled with just
 * before the message; diff-from-paint counts the pixels where
 * WM_PRINTCLIENT's picture differs from WM_PAINT's (valid case).
 */
#include <windows.h>
#include <commctrl.h>
#include <richedit.h>
#include <stdio.h>

#ifdef V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#define VERSION "v6"
#else
#define VERSION "v5"
#endif
#pragma comment(lib, "comctl32.lib")
#pragma comment(lib, "user32.lib")
#pragma comment(lib, "gdi32.lib")

#define W 120
#define H 60
#define MARKER 0x123456
#define MAGENTA 0xFF00FF

static HWND g_parent;

static HBITMAP dib32(int w, int h, DWORD **bits) {
    BITMAPINFO bi = {0};
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    return CreateDIBSection(NULL, &bi, DIB_RGB_COLORS, (void **)bits, NULL, 0);
}

static void pump(void) {
    MSG m;
    while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) {
        TranslateMessage(&m);
        DispatchMessageW(&m);
    }
}

/* A memory DC over a w x h DIB filled with the marker. */
typedef struct {
    HDC dc;
    HBITMAP bmp;
    HGDIOBJ old;
    DWORD *px;
    int w, h;
} Mem;

static void mem_open(Mem *m, int w, int h) {
    int i;
    m->w = w;
    m->h = h;
    m->dc = CreateCompatibleDC(NULL);
    m->bmp = dib32(w, h, &m->px);
    m->old = SelectObject(m->dc, m->bmp);
    for (i = 0; i < w * h; i++) m->px[i] = MARKER;
}

static int mem_changed(Mem *m) {
    int i, n = 0;
    GdiFlush();
    for (i = 0; i < m->w * m->h; i++)
        if ((m->px[i] & 0xFFFFFF) != MARKER) n++;
    return n;
}

static void mem_close(Mem *m) {
    SelectObject(m->dc, m->old);
    DeleteObject(m->bmp);
    DeleteDC(m->dc);
}

/* Fill the window's own client pixels with magenta (no invalidation). */
static void surface_fill(HWND h, int w, int hh) {
    HDC dc = GetDCEx(h, NULL, DCX_CACHE | DCX_CLIPSIBLINGS);
    HBRUSH b = CreateSolidBrush(RGB(0xFF, 0x00, 0xFF));
    RECT r = {0, 0, w, hh};
    FillRect(dc, &r, b);
    DeleteObject(b);
    GdiFlush();
    ReleaseDC(h, dc);
}

/* How many of the window's own client pixels are not magenta. */
static int surface_changed(HWND h, int w, int hh) {
    Mem m;
    HDC dc = GetDCEx(h, NULL, DCX_CACHE | DCX_CLIPSIBLINGS);
    int i, n = 0;
    mem_open(&m, w, hh);
    BitBlt(m.dc, 0, 0, w, hh, dc, 0, 0, SRCCOPY);
    GdiFlush();
    ReleaseDC(h, dc);
    for (i = 0; i < w * hh; i++)
        if ((m.px[i] & 0xFFFFFF) != MAGENTA) n++;
    mem_close(&m);
    return n;
}

static void upd(HWND h, char *out) {
    RECT r;
    if (GetUpdateRect(h, &r, FALSE))
        sprintf(out, "yes(%ld,%ld,%ld,%ld)", r.left, r.top, r.right, r.bottom);
    else
        sprintf(out, "no");
}

static void measure(const char *cls, const char *desc, HWND h) {
    RECT c;
    Mem m, p;
    int w, hh, sv, si, mv, mi, i, diff = 0;
    char ub[64], ua[64], ib[64], ia[64];
    LRESULT rv, ri, rp, re;
    if (!h) {
        printf("%s %s %s create-failed %lu\n", cls, desc, VERSION, GetLastError());
        return;
    }
    pump();
    UpdateWindow(h);
    GetClientRect(h, &c);
    w = c.right;
    hh = c.bottom;
    if (w <= 0 || hh <= 0) {
        printf("%s %s %s empty-client %dx%d\n", cls, desc, VERSION, w, hh);
        return;
    }
    /* Valid window (as the VCL leaves it after its BeginPaint). */
    ValidateRect(h, NULL);
    surface_fill(h, w, hh);
    printf("%s %s %s readback-after-fill=%d\n", cls, desc, VERSION, surface_changed(h, w, hh));
    upd(h, ub);
    mem_open(&p, w, hh);
    rv = SendMessageW(h, WM_PAINT, (WPARAM)p.dc, 0);
    mv = mem_changed(&p);
    sv = surface_changed(h, w, hh);
    upd(h, ua);
    /* Invalid window. */
    ValidateRect(h, NULL);
    surface_fill(h, w, hh);
    InvalidateRect(h, NULL, FALSE);
    upd(h, ib);
    mem_open(&m, w, hh);
    ri = SendMessageW(h, WM_PAINT, (WPARAM)m.dc, 0);
    mi = mem_changed(&m);
    si = surface_changed(h, w, hh);
    upd(h, ia);
    mem_close(&m);
    printf("%s %s %s client=%dx%d paint-valid: mem=%d/%d surface=%d upd-before=%s upd-after=%s ret=%ld paint-invalid: mem=%d surface=%d upd-before=%s upd-after=%s ret=%ld",
           cls, desc, VERSION, w, hh, mv, w * hh, sv, ub, ua, (long)rv, mi, si, ib, ia, (long)ri);
    /* WM_PRINTCLIENT into a fresh marker DC, compared with WM_PAINT's. */
    ValidateRect(h, NULL);
    surface_fill(h, w, hh);
    mem_open(&m, w, hh);
    rp = SendMessageW(h, WM_PRINTCLIENT, (WPARAM)m.dc, PRF_CLIENT);
    GdiFlush();
    for (i = 0; i < w * hh; i++)
        if ((m.px[i] & 0xFFFFFF) != (p.px[i] & 0xFFFFFF)) diff++;
    printf(" printclient: mem=%d diff-from-paint=%d surface=%d ret=%ld", mem_changed(&m), diff, surface_changed(h, w, hh), (long)rp);
    mem_close(&m);
    mem_close(&p);
    /* WM_ERASEBKGND with a marker DC. */
    ValidateRect(h, NULL);
    surface_fill(h, w, hh);
    mem_open(&m, w, hh);
    re = SendMessageW(h, WM_ERASEBKGND, (WPARAM)m.dc, 0);
    printf(" erase: mem=%d surface=%d ret=%ld\n", mem_changed(&m), surface_changed(h, w, hh), (long)re);
    mem_close(&m);
}

static HWND make(const wchar_t *cls, const wchar_t *text, DWORD style, DWORD ex) {
    HWND h = CreateWindowExW(ex, cls, text, WS_CHILD | WS_VISIBLE | style, 10, 10, W, H, g_parent, (HMENU)100, GetModuleHandleW(NULL), NULL);
    if (h) SendMessageW(h, WM_SETFONT, (WPARAM)GetStockObject(DEFAULT_GUI_FONT), 0);
    return h;
}

static void run(const char *name, const char *desc, HWND h) {
    measure(name, desc, h);
    if (h) DestroyWindow(h);
    pump();
}

int main(void) {
    WNDCLASSW wc = {0};
    INITCOMMONCONTROLSEX icc = {sizeof icc, 0xFFFF};
    HWND h;
    int i;
    InitCommonControlsEx(&icc);
    LoadLibraryW(L"riched20.dll");
    LoadLibraryW(L"msftedit.dll");
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.hbrBackground = (HBRUSH)(COLOR_BTNFACE + 1);
    wc.lpszClassName = L"Paint1925";
    RegisterClassW(&wc);
    g_parent = CreateWindowExW(0, L"Paint1925", L"paint1925", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 50, 50, 400, 300, NULL, NULL, wc.hInstance, NULL);
    pump();

    run("BUTTON", "push", make(L"BUTTON", L"Push", BS_PUSHBUTTON, 0));
    run("BUTTON", "check", make(L"BUTTON", L"Check", BS_AUTOCHECKBOX, 0));
    run("BUTTON", "radio", make(L"BUTTON", L"Radio", BS_AUTORADIOBUTTON, 0));
    run("BUTTON", "groupbox", make(L"BUTTON", L"Group", BS_GROUPBOX, 0));
    run("STATIC", "text", make(L"STATIC", L"Static text", SS_LEFT, 0));
    h = make(L"STATIC", NULL, SS_ICON, 0);
    SendMessageW(h, STM_SETICON, (WPARAM)LoadIconW(NULL, (LPCWSTR)IDI_APPLICATION), 0);
    run("STATIC", "icon", h);
    h = make(L"STATIC", NULL, SS_BITMAP, 0);
    {
        HDC s = GetDC(NULL);
        HBITMAP b = CreateCompatibleBitmap(s, 24, 24);
        HDC d = CreateCompatibleDC(s);
        HGDIOBJ o = SelectObject(d, b);
        RECT r = {0, 0, 24, 24};
        FillRect(d, &r, (HBRUSH)GetStockObject(BLACK_BRUSH));
        SelectObject(d, o);
        DeleteDC(d);
        ReleaseDC(NULL, s);
        SendMessageW(h, STM_SETIMAGE, IMAGE_BITMAP, (LPARAM)b);
    }
    run("STATIC", "bitmap", h);
    run("EDIT", "single", make(L"EDIT", L"Edit text", ES_LEFT | ES_AUTOHSCROLL, WS_EX_CLIENTEDGE));
    run("EDIT", "multi", make(L"EDIT", L"Edit text\r\nline 2", ES_MULTILINE | ES_AUTOVSCROLL, WS_EX_CLIENTEDGE));
    h = make(L"LISTBOX", NULL, LBS_NOTIFY | WS_VSCROLL, WS_EX_CLIENTEDGE);
    for (i = 0; i < 8; i++) SendMessageW(h, LB_ADDSTRING, 0, (LPARAM)L"List item");
    run("LISTBOX", "items", h);
    h = CreateWindowExW(0, L"COMBOBOX", NULL, WS_CHILD | WS_VISIBLE | CBS_DROPDOWNLIST, 10, 10, W, 200, g_parent, (HMENU)100, NULL, NULL);
    SendMessageW(h, WM_SETFONT, (WPARAM)GetStockObject(DEFAULT_GUI_FONT), 0);
    SendMessageW(h, CB_ADDSTRING, 0, (LPARAM)L"Combo item");
    SendMessageW(h, CB_SETCURSEL, 0, 0);
    measure("COMBOBOX", "dropdownlist", h);
    {
        COMBOBOXINFO ci = {sizeof ci};
        GetComboBoxInfo(h, &ci);
        measure("ComboLBox", "dropdown-hidden", ci.hwndList);
    }
    DestroyWindow(h);
    h = CreateWindowExW(0, L"COMBOBOX", NULL, WS_CHILD | WS_VISIBLE | CBS_DROPDOWN, 10, 10, W, 200, g_parent, (HMENU)100, NULL, NULL);
    SendMessageW(h, WM_SETFONT, (WPARAM)GetStockObject(DEFAULT_GUI_FONT), 0);
    SendMessageW(h, CB_ADDSTRING, 0, (LPARAM)L"Combo item");
    SendMessageW(h, CB_SETCURSEL, 0, 0);
    run("COMBOBOX", "dropdown", h);
    h = CreateWindowExW(0, L"COMBOBOX", NULL, WS_CHILD | WS_VISIBLE | CBS_SIMPLE, 10, 10, W, 120, g_parent, (HMENU)100, NULL, NULL);
    SendMessageW(h, WM_SETFONT, (WPARAM)GetStockObject(DEFAULT_GUI_FONT), 0);
    for (i = 0; i < 6; i++) SendMessageW(h, CB_ADDSTRING, 0, (LPARAM)L"Combo item");
    measure("COMBOBOX", "simple", h);
    {
        COMBOBOXINFO ci = {sizeof ci};
        GetComboBoxInfo(h, &ci);
        measure("ComboLBox", "simple", ci.hwndList);
    }
    DestroyWindow(h);
    run("SCROLLBAR", "horz", make(L"SCROLLBAR", NULL, SBS_HORZ, 0));
    run("SCROLLBAR", "vert", make(L"SCROLLBAR", NULL, SBS_VERT, 0));

    h = make(WC_LISTVIEWW, NULL, LVS_REPORT, WS_EX_CLIENTEDGE);
    {
        LVCOLUMNW col = {LVCF_TEXT | LVCF_WIDTH, 0, 100, (LPWSTR)L"Name"};
        LVITEMW it = {LVIF_TEXT};
        SendMessageW(h, LVM_INSERTCOLUMNW, 0, (LPARAM)&col);
        for (i = 0; i < 4; i++) {
            it.iItem = i;
            it.pszText = (LPWSTR)L"Row";
            SendMessageW(h, LVM_INSERTITEMW, 0, (LPARAM)&it);
        }
    }
    run("SysListView32", "report", h);
    h = make(WC_TREEVIEWW, NULL, TVS_HASLINES | TVS_HASBUTTONS | TVS_LINESATROOT, WS_EX_CLIENTEDGE);
    {
        TVINSERTSTRUCTW is = {0};
        HTREEITEM root;
        is.hInsertAfter = TVI_LAST;
        is.item.mask = TVIF_TEXT;
        is.item.pszText = (LPWSTR)L"Root";
        root = (HTREEITEM)SendMessageW(h, TVM_INSERTITEMW, 0, (LPARAM)&is);
        is.hParent = root;
        is.item.pszText = (LPWSTR)L"Child";
        SendMessageW(h, TVM_INSERTITEMW, 0, (LPARAM)&is);
        SendMessageW(h, TVM_EXPAND, TVE_EXPAND, (LPARAM)root);
    }
    run("SysTreeView32", "items", h);
    h = make(WC_HEADERW, NULL, HDS_BUTTONS, 0);
    {
        HDITEMW hi = {HDI_TEXT | HDI_WIDTH, 60};
        hi.pszText = (LPWSTR)L"Head";
        SendMessageW(h, HDM_INSERTITEMW, 0, (LPARAM)&hi);
        SendMessageW(h, HDM_INSERTITEMW, 1, (LPARAM)&hi);
    }
    run("SysHeader32", "items", h);
    h = make(WC_TABCONTROLW, NULL, 0, 0);
    {
        TCITEMW ti = {TCIF_TEXT};
        ti.pszText = (LPWSTR)L"Tab";
        SendMessageW(h, TCM_INSERTITEMW, 0, (LPARAM)&ti);
        SendMessageW(h, TCM_INSERTITEMW, 1, (LPARAM)&ti);
    }
    run("SysTabControl32", "items", h);
    h = make(TOOLBARCLASSNAMEW, NULL, CCS_NORESIZE | CCS_NODIVIDER | TBSTYLE_LIST, 0);
    {
        TBBUTTON b[2] = {{I_IMAGENONE, 1, TBSTATE_ENABLED, BTNS_BUTTON | BTNS_AUTOSIZE, {0}, 0, (INT_PTR)L"One"},
                         {I_IMAGENONE, 2, TBSTATE_ENABLED, BTNS_BUTTON | BTNS_AUTOSIZE, {0}, 0, (INT_PTR)L"Two"}};
        SendMessageW(h, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
        SendMessageW(h, TB_ADDBUTTONSW, 2, (LPARAM)b);
    }
    run("ToolbarWindow32", "buttons", h);
    h = make(STATUSCLASSNAMEW, L"Status text", CCS_NORESIZE | CCS_NOPARENTALIGN, 0);
    run("msctls_statusbar32", "text", h);
    h = make(REBARCLASSNAMEW, NULL, CCS_NORESIZE | CCS_NOPARENTALIGN | RBS_BANDBORDERS, 0);
    {
        REBARBANDINFOW rb = {sizeof rb};
        rb.fMask = RBBIM_TEXT | RBBIM_STYLE | RBBIM_SIZE;
        rb.fStyle = RBBS_GRIPPERALWAYS;
        rb.lpText = (LPWSTR)L"Band";
        rb.cx = 100;
        SendMessageW(h, RB_INSERTBANDW, (WPARAM)-1, (LPARAM)&rb);
    }
    run("ReBarWindow32", "band", h);
    h = make(PROGRESS_CLASSW, NULL, 0, 0);
    SendMessageW(h, PBM_SETPOS, 50, 0);
    run("msctls_progress32", "half", h);
    h = make(TRACKBAR_CLASSW, NULL, TBS_AUTOTICKS, 0);
    SendMessageW(h, TBM_SETPOS, TRUE, 30);
    run("msctls_trackbar32", "ticks", h);
    run("msctls_updown32", "plain", make(UPDOWN_CLASSW, NULL, 0, 0));
    h = CreateWindowExW(0, MONTHCAL_CLASSW, NULL, WS_CHILD | WS_VISIBLE, 10, 10, 240, 180, g_parent, (HMENU)100, NULL, NULL);
    run("SysMonthCal32", "plain", h);
    run("SysDateTimePick32", "plain", make(DATETIMEPICK_CLASSW, NULL, 0, 0));
    run("SysLink", "text", make(WC_LINK, L"Go <a>there</a> now", 0, 0));
    run("SysAnimate32", "empty", make(ANIMATE_CLASSW, NULL, 0, 0));
    h = make(WC_COMBOBOXEXW, NULL, CBS_DROPDOWNLIST, 0);
    if (h) {
        COMBOBOXEXITEMW ce = {CBEIF_TEXT, 0};
        ce.pszText = (LPWSTR)L"Ex item";
        SendMessageW(h, CBEM_INSERTITEMW, 0, (LPARAM)&ce);
        SendMessageW(h, CB_SETCURSEL, 0, 0);
    }
    run("ComboBoxEx32", "dropdownlist", h);
    h = make(WC_IPADDRESSW, NULL, 0, 0);
    SendMessageW(h, IPM_SETADDRESS, 0, MAKEIPADDRESS(10, 0, 0, 1));
    run("SysIPAddress32", "address", h);
    run("RichEdit20W", "multi", make(L"RichEdit20W", L"Rich text", ES_MULTILINE, WS_EX_CLIENTEDGE));
    run("RICHEDIT50W", "multi", make(L"RICHEDIT50W", L"Rich text", ES_MULTILINE, WS_EX_CLIENTEDGE));
    DestroyWindow(g_parent);
    return 0;
}
