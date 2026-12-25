/* What DefWindowProc does with WM_PRINT (#2217).
 *
 *   cl /nologo /W3 /MT print2217.c user32.lib gdi32.lib
 *
 * A window of the probe's own class (white class brush, WS_BORDER, a
 * visible child of the same class at 10,10, an owned popup) is sent
 * WM_PRINT through DefWindowProcW with a memory DC filled with magenta,
 * for each PRF_* combination; its procedure notes each message it gets
 * meanwhile (which window, wParam the DC or not, lParam, the DC's
 * viewport origin and clip box) and answers WM_ERASEBKGND by filling the
 * DC blue (answer 1), WM_PRINTCLIENT by filling a 4 x 4 square red at its
 * 0,0 (answer 0), WM_NCPAINT by DefWindowProc. Prints DefWindowProc's
 * answer and the colour of a few points of the memory DC: (1,1), the
 * client's 0,0 shifted by the border (1+1), the middle and the child's
 * place. Again with the window hidden (PRF_CHECKVISIBLE or not).
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>

static HWND g_top, g_child, g_owned;
static HDC g_dc;
static int g_log;

static const char *who(HWND h) {
    if (h == g_top) return "top";
    if (h == g_child) return "child";
    if (h == g_owned) return "owned";
    return "other";
}

static LRESULT CALLBACK proc(HWND h, UINT msg, WPARAM wp, LPARAM lp) {
    if (g_log && (msg == WM_ERASEBKGND || msg == WM_PRINTCLIENT || msg == WM_PRINT || msg == WM_NCPAINT || msg == WM_PAINT || msg == WM_CTLCOLORDLG)) {
        POINT vo = {0, 0};
        RECT clip = {0, 0, 0, 0};
        int same = (HDC)wp == g_dc;
        if (same || msg == WM_ERASEBKGND || msg == WM_PRINTCLIENT || msg == WM_PRINT) {
            GetViewportOrgEx((HDC)wp, &vo);
            GetClipBox((HDC)wp, &clip);
        }
        printf("  %s msg=%04x dc==target=%d lparam=%llx vporg=%ld,%ld clip=%ld,%ld,%ld,%ld\n", who(h), msg, same, (unsigned long long)lp, vo.x, vo.y, clip.left, clip.top, clip.right, clip.bottom);
    }
    if (msg == WM_ERASEBKGND) {
        RECT r;
        GetClientRect(h, &r);
        HBRUSH b = CreateSolidBrush(RGB(0, 0, 255));
        FillRect((HDC)wp, &r, b);
        DeleteObject(b);
        return 1;
    }
    if (msg == WM_PRINTCLIENT) {
        RECT r = {0, 0, 4, 4};
        HBRUSH b = CreateSolidBrush(RGB(255, 0, 0));
        FillRect((HDC)wp, &r, b);
        DeleteObject(b);
        return 0;
    }
    return DefWindowProcW(h, msg, wp, lp);
}

static void run(DWORD flags, const char *tag) {
    RECT wr;
    GetWindowRect(g_top, &wr);
    int w = wr.right - wr.left, h = wr.bottom - wr.top;
    HDC screen = GetDC(0);
    g_dc = CreateCompatibleDC(screen);
    HBITMAP bmp = CreateCompatibleBitmap(screen, w, h);
    HGDIOBJ old = SelectObject(g_dc, bmp);
    RECT all = {0, 0, w, h};
    HBRUSH m = CreateSolidBrush(RGB(255, 0, 255));
    FillRect(g_dc, &all, m);
    DeleteObject(m);
    printf("%s flags=%lx\n", tag, (unsigned long)flags);
    g_log = 1;
    LRESULT r = DefWindowProcW(g_top, WM_PRINT, (WPARAM)g_dc, flags);
    g_log = 0;
    POINT vo;
    GetViewportOrgEx(g_dc, &vo);
    printf("  ret=%lld vporg-after=%ld,%ld p(0,0)=%06lx p(1,1)=%06lx p(2,2)=%06lx p(5,5)=%06lx p(mid)=%06lx p(child)=%06lx p(child+5)=%06lx\n", (long long)r, vo.x, vo.y, (unsigned long)GetPixel(g_dc, 0, 0),
           (unsigned long)GetPixel(g_dc, 1, 1), (unsigned long)GetPixel(g_dc, 2, 2), (unsigned long)GetPixel(g_dc, 5, 5), (unsigned long)GetPixel(g_dc, w / 2, h / 2), (unsigned long)GetPixel(g_dc, 13, 13),
           (unsigned long)GetPixel(g_dc, 17, 17));
    SelectObject(g_dc, old);
    DeleteObject(bmp);
    DeleteDC(g_dc);
    ReleaseDC(0, screen);
}

int main(void) {
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.lpszClassName = L"print2217";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    g_top = CreateWindowExW(0, L"print2217", L"print2217", WS_POPUP | WS_BORDER | WS_VISIBLE, 50, 50, 120, 90, 0, 0, wc.hInstance, 0);
    g_child = CreateWindowExW(0, L"print2217", L"child", WS_CHILD | WS_VISIBLE, 10, 10, 30, 20, g_top, 0, wc.hInstance, 0);
    g_owned = CreateWindowExW(0, L"print2217", L"owned", WS_POPUP | WS_VISIBLE, 300, 50, 40, 40, g_top, 0, wc.hInstance, 0);
    UpdateWindow(g_top);
    MSG msg;
    while (PeekMessageW(&msg, 0, 0, 0, PM_REMOVE)) DispatchMessageW(&msg);
    static const DWORD flags[] = {0, PRF_CLIENT, PRF_ERASEBKGND, PRF_CLIENT | PRF_ERASEBKGND, PRF_NONCLIENT, PRF_NONCLIENT | PRF_CLIENT | PRF_ERASEBKGND, PRF_CHILDREN, PRF_CLIENT | PRF_CHILDREN,
                                  PRF_CLIENT | PRF_ERASEBKGND | PRF_CHILDREN, PRF_OWNED | PRF_CLIENT, PRF_CHECKVISIBLE | PRF_CLIENT | PRF_ERASEBKGND};
    for (int i = 0; i < (int)(sizeof flags / sizeof flags[0]); i++) run(flags[i], "visible");
    ShowWindow(g_top, SW_HIDE);
    run(PRF_CLIENT | PRF_ERASEBKGND, "hidden");
    run(PRF_CHECKVISIBLE | PRF_CLIENT | PRF_ERASEBKGND, "hidden");
    ShowWindow(g_top, SW_SHOWNA);
    /* SendMessage(WM_PRINT) to a window whose procedure is DefWindowProc
     * for it: the same, through the window's own procedure. */
    g_log = 0;
    printf("sendmessage\n");
    {
        RECT wr;
        GetWindowRect(g_top, &wr);
        HDC screen = GetDC(0);
        g_dc = CreateCompatibleDC(screen);
        HBITMAP bmp = CreateCompatibleBitmap(screen, wr.right - wr.left, wr.bottom - wr.top);
        HGDIOBJ old = SelectObject(g_dc, bmp);
        g_log = 1;
        LRESULT r = SendMessageW(g_top, WM_PRINT, (WPARAM)g_dc, PRF_CLIENT | PRF_ERASEBKGND);
        g_log = 0;
        printf("  ret=%lld\n", (long long)r);
        SelectObject(g_dc, old);
        DeleteObject(bmp);
        DeleteDC(g_dc);
        ReleaseDC(0, screen);
    }
    return 0;
}
