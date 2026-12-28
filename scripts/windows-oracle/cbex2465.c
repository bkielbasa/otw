/* What a drop-down with an Edit shows round that Edit (#2465): every pixel
 * of a ComboBoxEx32 (CBS_DROPDOWN and CBS_DROPDOWNLIST) and of an
 * owner-drawn and a plain CBS_DROPDOWNLIST ComboBox, by rows, as they are on
 * the screen; empty, with a text, with an item, with the focus and without,
 * disabled. Pixels inside the Edit are not printed (E and how many).
 *
 *   cl /nologo /W3 /MT cbex2465.c user32.lib gdi32.lib comctl32.lib
 *   cl /nologo /W3 /MT /DCP_V6 cbex2465.c user32.lib gdi32.lib comctl32.lib
 *      /link /MANIFEST:EMBED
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

static HWND g_parent;

static void pump(int ms)
{
    MSG msg;
    DWORD start = GetTickCount();
    do {
        while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE))
            DispatchMessageW(&msg);
        Sleep(10);
    } while (GetTickCount() - start < (DWORD)ms);
}

static LRESULT CALLBACK parent_proc(HWND h, UINT m, WPARAM w, LPARAM l)
{
    if (m == WM_DRAWITEM || m == WM_MEASUREITEM)
        return TRUE; /* the owner-drawn ComboBox's field: nothing drawn */
    return DefWindowProcW(h, m, w, l);
}

/* The control's rows of pixels, equal rows after each other as one. */
static void pixels(HWND control, HWND edit)
{
    static char last[4096], line[4096];
    RECT r, e = {0};
    HDC screen, mem;
    HBITMAP bitmap;
    int x, y, w, h, from = 0;
    GetWindowRect(control, &r);
    w = r.right - r.left;
    h = r.bottom - r.top;
    if (edit) {
        GetWindowRect(edit, &e);
        OffsetRect(&e, -r.left, -r.top);
        printf("    the Edit at %ld,%ld %ldx%ld\n", e.left, e.top, e.right - e.left, e.bottom - e.top);
    }
    screen = GetDC(NULL);
    mem = CreateCompatibleDC(screen);
    bitmap = CreateCompatibleBitmap(screen, w, h);
    SelectObject(mem, bitmap);
    BitBlt(mem, 0, 0, w, h, screen, r.left, r.top, SRCCOPY);
    last[0] = 0;
    for (y = 0; y <= h; y++) {
        int at = 0;
        line[0] = 0;
        for (x = 0; y < h && x < w;) {
            int run = 1, inside = x >= e.left && x < e.right && y >= e.top && y < e.bottom;
            COLORREF c = GetPixel(mem, x, y);
            while (x + run < w) {
                int next = x + run >= e.left && x + run < e.right && y >= e.top && y < e.bottom;
                if (next != inside || (!inside && GetPixel(mem, x + run, y) != c))
                    break;
                run++;
            }
            if (at < 3900)
                at += inside ? sprintf(line + at, " E*%d", run) : sprintf(line + at, " %02x%02x%02x*%d", GetRValue(c), GetGValue(c), GetBValue(c), run);
            x += run;
        }
        if (y && strcmp(line, last)) {
            printf("    rows %d-%d:%s\n", from, y - 1, last);
            from = y;
        }
        strcpy(last, line);
    }
    DeleteObject(bitmap);
    DeleteDC(mem);
    ReleaseDC(NULL, screen);
}

static void state(const char *what, HWND control, HWND edit)
{
    wchar_t cls[32] = L"none";
    pump(900); /* version 6 fades from one state to the next */
    if (GetFocus())
        GetClassNameW(GetFocus(), cls, 32);
    printf("  %s (focus: %ls)\n", what, cls);
    pixels(control, edit);
}

static void add(HWND h, int ex, const wchar_t *text, int image)
{
    if (ex) {
        COMBOBOXEXITEMW item;
        memset(&item, 0, sizeof item);
        item.mask = CBEIF_TEXT | CBEIF_IMAGE | CBEIF_SELECTEDIMAGE;
        item.iItem = -1;
        item.pszText = (wchar_t *)text;
        item.iImage = item.iSelectedImage = image;
        SendMessageW(h, CBEM_INSERTITEMW, 0, (LPARAM)&item);
    } else
        SendMessageW(h, CB_ADDSTRING, 0, (LPARAM)text);
}

static void round_of(const char *name, int ex, DWORD style)
{
    HWND h, other, edit;
    HIMAGELIST images;
    printf("round %s: style %08lx\n", name, (unsigned long)style);
    other = CreateWindowExW(0, L"BUTTON", L"", WS_CHILD | WS_VISIBLE, 10, 200, 60, 20, g_parent, (HMENU)5, GetModuleHandleW(NULL), NULL);
    h = CreateWindowExW(0, ex ? L"ComboBoxEx32" : L"COMBOBOX", L"", WS_CHILD | WS_VISIBLE | WS_TABSTOP | style, 10, 10, 246, 200, g_parent, (HMENU)77,
                        GetModuleHandleW(NULL), NULL);
    SendMessageW(h, WM_SETFONT, (WPARAM)GetStockObject(DEFAULT_GUI_FONT), 1);
    edit = ex ? (HWND)SendMessageW(h, CBEM_GETEDITCONTROL, 0, 0) : NULL;
    SetFocus(other);
    state("empty", h, edit);
    SetFocus(h);
    state("empty, the focus", h, edit);
    if (edit) {
        SetWindowTextW(edit, L"typed");
        state("a text, the focus", h, edit);
        SetFocus(other);
        state("a text", h, edit);
    } else
        SetFocus(other);
    add(h, ex, L"one", 0);
    add(h, ex, L"two", 1);
    if (edit) {
        SendMessageW(h, CB_SETCURSEL, 1, 0);
        state("an item, no images", h, edit);
        SetFocus(h);
        state("an item, no images, the focus", h, edit);
        SetFocus(other);
        images = ImageList_Create(16, 16, ILC_COLOR24, 2, 0);
        {
            HDC screen = GetDC(NULL), mem = CreateCompatibleDC(screen);
            HBITMAP b = CreateCompatibleBitmap(screen, 32, 16), old = SelectObject(mem, b);
            RECT all = {0, 0, 32, 16};
            HBRUSH green = CreateSolidBrush(RGB(0, 255, 0));
            FillRect(mem, &all, green);
            SelectObject(mem, old);
            ImageList_Add(images, b, NULL);
            DeleteObject(b);
            DeleteObject(green);
            DeleteDC(mem);
            ReleaseDC(NULL, screen);
        }
        SendMessageW(h, CBEM_SETIMAGELIST, 0, (LPARAM)images);
        state("an item, images", h, edit);
        SendMessageW(h, CB_SETCURSEL, (WPARAM)-1, 0);
        state("no item, images", h, edit);
        SendMessageW(h, CBEM_SETIMAGELIST, 0, 0);
    }
    EnableWindow(h, FALSE);
    state("disabled", h, edit);
    DestroyWindow(h);
    DestroyWindow(other);
}

int main(void)
{
    WNDCLASSW wc = {0};
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_USEREX_CLASSES | ICC_STANDARD_CLASSES};
    setvbuf(stdout, NULL, _IONBF, 0);
    InitCommonControlsEx(&icc);
    wc.lpfnWndProc = parent_proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"Parent2465";
    wc.hbrBackground = CreateSolidBrush(RGB(255, 0, 255));
    RegisterClassW(&wc);
    g_parent = CreateWindowExW(WS_EX_TOPMOST, L"Parent2465", L"", WS_POPUP | WS_VISIBLE, 100, 100, 300, 260, NULL, NULL, wc.hInstance, NULL);
    SetForegroundWindow(g_parent);
    SetCursorPos(5, 5);
    printf("window %06lx face %06lx highlight %06lx (COLORREF)\n", GetSysColor(COLOR_WINDOW), GetSysColor(COLOR_BTNFACE), GetSysColor(COLOR_HIGHLIGHT));
    round_of("comboex CBS_DROPDOWN | CBS_AUTOHSCROLL", 1, CBS_DROPDOWN | CBS_AUTOHSCROLL);
    round_of("comboex CBS_DROPDOWNLIST", 1, CBS_DROPDOWNLIST);
    round_of("combo CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS", 0, CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS);
    round_of("combo CBS_DROPDOWNLIST", 0, CBS_DROPDOWNLIST);
    round_of("combo CBS_DROPDOWN | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS", 0, CBS_DROPDOWN | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS);
    return 0;
}
