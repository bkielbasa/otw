/* MIXTEXT.EXE: lines that mix scripts — Polish letters, an emoji, Han
 * characters, a character no font has — drawn with TextOutW,
 * ExtTextOutW (its lpDx from GetCharacterPlacementW) and DrawTextW, in
 * the stock System font (a bitmap font, a window DC's own), in
 * "Segoe UI" (TrueType) and in "MS Shell Dlg" (DEFAULT_GUI_FONT's), each
 * framed by what GDI measured for it (#708). Font linking keeps a line
 * in its font for the characters the font has and takes the rest one by
 * one from linked fonts; what is measured must be what is drawn.
 *
 * A tabbed line ("Żółw\t😀 漢字\tx", tab stops at 90 and 180) goes
 * through TabbedTextOutW and GetTabbedTextExtentW: each piece measured
 * as GetTextExtentPoint32W measures it, not through the code page
 * (#719).
 *
 *   MIXTEXT.EXE test   measures every line on a memory DC and checks the
 *                      measures agree (GetTextExtentPoint32W,
 *                      GetTextExtentExPointW, GetCharacterPlacementW,
 *                      DrawTextW's DT_CALCRECT; the tabbed line's
 *                      GetTabbedTextExtentW and TabbedTextOutW against
 *                      its pieces' extents), printing ok / FAILED
 *   MIXTEXT.EXE        the window, to look at
 *
 * A program to run by hand (`otw-vm --run`, a VM). OTW's tests make the
 * same checks without it: mixtext_lines_measure_alike_in_every_text_function
 * in crates/otw-win32-dwrite/src/win32/usp10/gdi_tests.rs.
 */
#include <windows.h>
#include <stdio.h>

static const WCHAR *texts[] = {
    L"Plain ASCII: Hello",
    L"Żółw ąę \xD83D\xDE00 漢字",
    L"Żółw ąę.txt",
    L"box  here",
};
#define TEXTS (sizeof texts / sizeof texts[0])
static const char *names[] = {"System", "Segoe UI", "MS Shell Dlg"};
#define FONTS 3
static HFONT fonts[FONTS];
static int failures;

static HFONT make(int index) {
    if (index == 0)
        return (HFONT)GetStockObject(SYSTEM_FONT);
    if (index == 1)
        return CreateFontW(-16, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Segoe UI");
    return CreateFontW(-11, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"MS Shell Dlg");
}

/* The width of each measure of `text` on `dc`. */
typedef struct {
    int extent, height, ex_last, ex_fit, gcp_sum, gcp_width, calc_width, linked;
} Measures;

static Measures measure(HDC dc, const WCHAR *text, int *dx) {
    Measures m = {0};
    int n = lstrlenW(text);
    SIZE size;
    GetTextExtentPoint32W(dc, text, n, &size);
    m.extent = size.cx;
    m.height = size.cy;
    int extents[64] = {0};
    GetTextExtentExPointW(dc, text, n, 100000, &m.ex_fit, extents, &size);
    m.ex_last = n ? extents[n - 1] : 0;
    GCP_RESULTSW gcp = {sizeof gcp};
    gcp.lpDx = dx;
    gcp.nGlyphs = n;
    DWORD placed = GetCharacterPlacementW(dc, text, n, 0, &gcp, 0);
    m.gcp_width = LOWORD(placed);
    /* The characters the font lacks (drawn in linked fonts):
     * GetCharacterPlacementW gives those the blank glyph and no width
     * (Windows, #833; on a raster font too, #852: the System font's
     * "a zhe b" is glyphs 97 32 98, lpDx 8 0 8), so its width is less
     * than the extent. */
    WORD have[64];
    if (GetGlyphIndicesW(dc, text, n, have, GGI_MARK_NONEXISTING_GLYPHS) == (DWORD)n)
        for (int i = 0; i < n; i++)
            m.linked |= have[i] == 0xFFFF;
    for (int i = 0; i < n; i++)
        m.gcp_sum += dx[i];
    RECT r = {0, 0, 1000, 100};
    DrawTextW(dc, text, n, &r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
    m.calc_width = r.right - r.left;
    return m;
}

static const WCHAR *tabbed = L"Żółw\t\xD83D\xDE00 漢字\tx";
static const WCHAR *pieces[] = {L"Żółw", L"\xD83D\xDE00 漢字", L"x"};
static int stops[] = {90, 180};

/* The tabbed line's width from its pieces' extents: each piece after a
 * tab at the first stop past the end of the one before. */
static int tabbed_width(HDC dc) {
    int x = 0;
    for (int i = 0; i < 3; i++) {
        if (i > 0)
            x = x < stops[0] ? stops[0] : stops[1];
        SIZE size;
        GetTextExtentPoint32W(dc, pieces[i], lstrlenW(pieces[i]), &size);
        x += size.cx;
    }
    return x;
}

static void report_tabbed(HDC dc, const char *font) {
    int n = lstrlenW(tabbed);
    int want = tabbed_width(dc);
    DWORD extent = GetTabbedTextExtentW(dc, tabbed, n, 2, stops);
    LONG drawn = TabbedTextOutW(dc, 0, 0, tabbed, n, 2, stops, 0);
    SIZE size;
    GetTextExtentPoint32W(dc, L"X", 1, &size);
    int ok = LOWORD(extent) == want && HIWORD(extent) == size.cy && (DWORD)drawn == extent;
    printf("%s: %s tabbed: pieces %d, GetTabbedTextExtentW %d x %d, TabbedTextOutW %d x %d\n", ok ? "ok" : "FAILED", font, want,
           LOWORD(extent), HIWORD(extent), LOWORD(drawn), HIWORD(drawn));
    failures += !ok;
}

static void report(const char *font, int index, Measures m) {
    int gcp_ok = m.linked ? m.gcp_sum == m.gcp_width && m.gcp_width < m.extent : m.extent == m.gcp_sum && m.extent == m.gcp_width;
    int ok = m.extent == m.ex_last && gcp_ok && m.extent == m.calc_width && m.ex_fit == lstrlenW(texts[index]) && m.extent > 0;
    printf("%s: %s line %d: extent %d x %d, ex %d (fit %d), gcp %d / %d, calcrect %d\n", ok ? "ok" : "FAILED", font, index, m.extent,
           m.height, m.ex_last, m.ex_fit, m.gcp_sum, m.gcp_width, m.calc_width);
    failures += !ok;
}

static int test(void) {
    HDC dc = CreateCompatibleDC(NULL);
    HBITMAP bitmap = CreateCompatibleBitmap(dc, 64, 64);
    SelectObject(dc, bitmap);
    for (int f = 0; f < FONTS; f++) {
        SelectObject(dc, fonts[f]);
        for (unsigned i = 0; i < TEXTS; i++) {
            int dx[64] = {0};
            report(names[f], i, measure(dc, texts[i], dx));
        }
        report_tabbed(dc, names[f]);
    }
    DeleteDC(dc);
    printf("%d failed\n", failures);
    fflush(stdout);
    return failures;
}

static void frame(HDC dc, int left, int top, int width, int height, COLORREF color) {
    HBRUSH brush = CreateSolidBrush(color);
    RECT r = {left - 1, top - 1, left + width + 1, top + height + 1};
    FrameRect(dc, &r, brush);
    DeleteObject(brush);
}

static void paint(HDC dc) {
    SetBkMode(dc, TRANSPARENT);
    int y = 4;
    for (int f = 0; f < FONTS; f++) {
        SelectObject(dc, fonts[f]);
        for (unsigned i = 0; i < TEXTS; i++) {
            int dx[64] = {0};
            int n = lstrlenW(texts[i]);
            Measures m = measure(dc, texts[i], dx);
            /* TextOutW, framed by GetTextExtentPoint32W. */
            TextOutW(dc, 8, y, texts[i], n);
            frame(dc, 8, y, m.extent, m.height, RGB(255, 0, 0));
            /* ExtTextOutW with GetCharacterPlacementW's lpDx. */
            ExtTextOutW(dc, 268, y, 0, NULL, texts[i], n, dx);
            frame(dc, 268, y, m.gcp_sum, m.height, RGB(0, 0, 255));
            /* DrawTextW, framed by its DT_CALCRECT. */
            RECT r = {528, y, 528 + 250, y + 40};
            DrawTextW(dc, texts[i], n, &r, DT_SINGLELINE | DT_NOPREFIX);
            frame(dc, 528, y, m.calc_width, m.height, RGB(0, 160, 0));
            y += m.height + 6;
        }
        /* TabbedTextOutW, framed by GetTabbedTextExtentW. */
        DWORD extent = GetTabbedTextExtentW(dc, tabbed, lstrlenW(tabbed), 2, stops);
        TabbedTextOutW(dc, 8, y, tabbed, lstrlenW(tabbed), 2, stops, 0);
        frame(dc, 8, y, LOWORD(extent), HIWORD(extent), RGB(255, 0, 255));
        y += HIWORD(extent) + 6;
        y += 6;
    }
}

static LRESULT CALLBACK proc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
    switch (message) {
    case WM_PAINT: {
        PAINTSTRUCT ps;
        HDC dc = BeginPaint(hwnd, &ps);
        paint(dc);
        EndPaint(hwnd, &ps);
        return 0;
    }
    case WM_KEYDOWN:
        if (wparam == VK_ESCAPE)
            DestroyWindow(hwnd);
        return 0;
    case WM_DESTROY:
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcW(hwnd, message, wparam, lparam);
}

int main(int argc, char **argv) {
    for (int f = 0; f < FONTS; f++)
        fonts[f] = make(f);
    if (argc > 1 && strcmp(argv[1], "test") == 0)
        return test();
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    wc.hCursor = LoadCursorW(NULL, (LPCWSTR)IDC_ARROW);
    wc.lpszClassName = L"MixText";
    RegisterClassW(&wc);
    CreateWindowW(L"MixText", L"MIXTEXT: Żółw ąę \xD83D\xDE00 漢字", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 40, 40,
                  800, 520, NULL, NULL, wc.hInstance, NULL);
    MSG msg;
    while (GetMessageW(&msg, NULL, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    return 0;
}
