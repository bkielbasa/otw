/* Where PropertySheet places its sheet (#2135: 7-Zip File Manager's
 * Options sheet, PSH_PROPSHEETPAGE, no callback, its owner the main
 * window, opened at the top of the screen on OTW).
 *
 * For each case an owner window (WS_OVERLAPPEDWINDOW) is placed, then a
 * sheet of one or two pages (MS Shell Dlg 8 templates of the given size
 * in dialog units, no DS_CENTER of their own) is opened, modal or
 * modeless, and printed: the work area, the owner's window rectangle,
 * the sheet's template as PSCB_PRECREATE sees it (style, x, y, cx, cy),
 * the sheet's rectangle at PSCB_INITIALIZED and once it is shown, and
 * its window style. Cases: an owner in the middle of the screen; one
 * smaller than the sheet near the top; one partly past the bottom right;
 * no owner; a minimized owner; HPROPSHEETPAGE pages instead of
 * PSH_PROPSHEETPAGE; a PSCB_PRECREATE that puts x, y at 20, 30 and takes
 * DS_CENTER off; one that puts x, y at 20, 30 and leaves the style.
 *
 *   cl /nologo /W3 psh2135.c user32.lib gdi32.lib comctl32.lib
 *   psh2135.exe > psh2135.txt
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

/* What the current case's PSCB_PRECREATE does: 0 nothing, 1 x, y = 20,
 * 30 and DS_CENTER off, 2 x, y = 20, 30. */
static int g_precreate;
static RECT g_initialized;
static int g_measured;

static void print_rect(const char *name, const RECT *r) {
    printf("  %s %ld %ld %ld %ld (%ld x %ld)\n", name, r->left, r->top, r->right, r->bottom, r->right - r->left, r->bottom - r->top);
}

static void print_final(HWND sheet) {
    RECT r;
    GetWindowRect(sheet, &r);
    print_rect("shown", &r);
    printf("  style %08lx\n", (unsigned long)GetWindowLongW(sheet, GWL_STYLE));
}

/* DLGTEMPLATEEX's head (documented, in no header). */
#pragma pack(push, 1)
typedef struct {
    WORD dlgVer;
    WORD signature;
    DWORD helpID;
    DWORD exStyle;
    DWORD style;
    WORD cDlgItems;
    short x, y, cx, cy;
} TEMPLATE_EX;
#pragma pack(pop)

static int CALLBACK sheet_callback(HWND hwnd, UINT msg, LPARAM lparam) {
    if (msg == PSCB_PRECREATE) {
        DLGTEMPLATE *t = (DLGTEMPLATE *)lparam;
        TEMPLATE_EX *e = (TEMPLATE_EX *)lparam;
        BOOL ex = e->signature == 0xFFFF;
        DWORD style = ex ? e->style : t->style;
        short x = ex ? e->x : t->x, y = ex ? e->y : t->y, cx = ex ? e->cx : t->cx, cy = ex ? e->cy : t->cy;
        printf("  template style %08lx at %d %d size %d x %d%s\n", (unsigned long)style, x, y, cx, cy, ex ? " (DLGTEMPLATEEX)" : "");
        if (g_precreate) {
            DWORD old;
            /* The template is read only: let it be written. */
            VirtualProtect(t, 64, PAGE_READWRITE, &old);
            if (ex) {
                e->x = 20;
                e->y = 30;
                if (g_precreate == 1)
                    e->style &= ~DS_CENTER;
            } else {
                t->x = 20;
                t->y = 30;
                if (g_precreate == 1)
                    t->style &= ~DS_CENTER;
            }
        }
    } else if (msg == PSCB_INITIALIZED) {
        GetWindowRect(hwnd, &g_initialized);
    }
    return 0;
}

static INT_PTR CALLBACK page_proc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    if (msg == WM_INITDIALOG) {
        PostMessageW(hwnd, WM_APP + 1, 0, 0);
        return TRUE;
    }
    if (msg == WM_APP + 1 && !g_measured) {
        /* A modal sheet: shown and in its loop. */
        g_measured = 1;
        print_rect("initialized", &g_initialized);
        print_final(GetParent(hwnd));
        PostMessageW(GetParent(hwnd), PSM_PRESSBUTTON, PSBTN_CANCEL, 0);
        return TRUE;
    }
    return FALSE;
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

static LRESULT CALLBACK owner_proc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    return DefWindowProcW(hwnd, msg, wparam, lparam);
}

static void pump(void) {
    MSG msg;
    for (int i = 0; i < 4; i++) {
        while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Sleep(30);
    }
}

/* owner: 0 none, 1 placed at x, y, w, h, 2 that and minimized. */
static void run_case(const char *name, int owner_kind, int x, int y, int w, int h, short cx, short cy, BOOL modeless, BOOL handles, int precreate) {
    static WORD bufs[2][64];
    printf("case %s: %s, %s, pages %d x %d%s\n", name, modeless ? "modeless" : "modal", handles ? "HPROPSHEETPAGE" : "PSH_PROPSHEETPAGE", cx, cy, precreate == 1 ? ", PSCB_PRECREATE at 20 30 without DS_CENTER" : precreate == 2 ? ", PSCB_PRECREATE at 20 30" : "");
    RECT work;
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &work, 0);
    print_rect("work area", &work);
    HWND owner = NULL;
    if (owner_kind) {
        owner = CreateWindowExW(0, L"psh2135owner", L"owner", WS_OVERLAPPEDWINDOW, x, y, w, h, NULL, NULL, GetModuleHandleW(NULL), NULL);
        ShowWindow(owner, owner_kind == 2 ? SW_MINIMIZE : SW_SHOWNORMAL);
        pump();
        RECT r;
        GetWindowRect(owner, &r);
        print_rect("owner", &r);
    } else {
        printf("  owner none\n");
    }
    PROPSHEETPAGEW pages[2];
    HPROPSHEETPAGE made[2];
    static const wchar_t *titles[2] = {L"One", L"Two"};
    for (int i = 0; i < 2; i++) {
        ZeroMemory(&pages[i], sizeof pages[i]);
        pages[i].dwSize = sizeof pages[i];
        pages[i].dwFlags = PSP_DLGINDIRECT | PSP_USETITLE;
        pages[i].pResource = page_template(bufs[i], cx, cy);
        pages[i].pfnDlgProc = page_proc;
        pages[i].pszTitle = titles[i];
        made[i] = handles ? CreatePropertySheetPageW(&pages[i]) : NULL;
    }
    PROPSHEETHEADERW sh;
    ZeroMemory(&sh, sizeof sh);
    sh.dwSize = sizeof sh;
    sh.dwFlags = PSH_USECALLBACK | (handles ? 0 : PSH_PROPSHEETPAGE) | (modeless ? PSH_MODELESS : 0);
    sh.hwndParent = owner;
    sh.hInstance = GetModuleHandleW(NULL);
    sh.pszCaption = L"psh2135";
    sh.nPages = 2;
    if (handles)
        sh.phpage = made;
    else
        sh.ppsp = pages;
    sh.pfnCallback = sheet_callback;
    g_precreate = precreate;
    g_measured = 0;
    SetRectEmpty(&g_initialized);
    INT_PTR result = PropertySheetW(&sh);
    if (modeless) {
        HWND sheet = (HWND)result;
        if (!sheet) {
            printf("  PropertySheet failed %lu\n", GetLastError());
        } else {
            g_measured = 1;
            pump();
            print_rect("initialized", &g_initialized);
            print_final(sheet);
            DestroyWindow(sheet);
        }
    } else if (!g_measured) {
        printf("  modal sheet never measured (%ld)\n", (long)result);
    }
    if (owner)
        DestroyWindow(owner);
    pump();
}

int main(void) {
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_TAB_CLASSES};
    InitCommonControlsEx(&icc);
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = owner_proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"psh2135owner";
    wc.hCursor = LoadCursorW(NULL, (LPCWSTR)IDC_ARROW);
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    RegisterClassW(&wc);
    printf("screen %d x %d\n", GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    for (int modeless = 0; modeless < 2; modeless++) {
        run_case("middle", 1, 200, 150, 600, 400, 200, 120, modeless, FALSE, 0);
        run_case("middle big", 1, 200, 150, 600, 400, 260, 230, modeless, FALSE, 0);
        run_case("small near top", 1, 100, 20, 300, 120, 260, 230, modeless, FALSE, 0);
        run_case("past bottom right", 1, 700, 550, 500, 400, 200, 120, modeless, FALSE, 0);
        run_case("past top left", 1, -200, -100, 400, 300, 200, 120, modeless, FALSE, 0);
        run_case("no owner", 0, 0, 0, 0, 0, 200, 120, modeless, FALSE, 0);
        run_case("minimized", 2, 200, 150, 600, 400, 200, 120, modeless, FALSE, 0);
        run_case("handles", 1, 200, 150, 600, 400, 200, 120, modeless, TRUE, 0);
        run_case("precreate no center", 1, 200, 150, 600, 400, 200, 120, modeless, FALSE, 1);
        run_case("precreate", 1, 200, 150, 600, 400, 200, 120, modeless, FALSE, 2);
    }
    return 0;
}
