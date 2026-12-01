/* FONTS.EXE (64-bit): a sample of text in the fonts Windows programs ask
 * for by name (Calibri, Cambria, Segoe UI, Consolas, Symbol, Wingdings,
 * MS Gothic, SimSun, Malgun Gothic, Segoe UI Emoji...), each line in its
 * face, drawn as TrueType glyphs: CreateFontW, GetGlyphIndicesW (missing
 * characters marked) and ExtTextOutW with ETO_GLYPH_INDEX. On OTW the
 * fonts standing in for them draw (scripts/fonts.manifest); on Windows,
 * Windows' own. When its window is closed it ends with the number of
 * characters no font had a glyph for (0: every line drew). */
#include "win.h"

typedef unsigned short WCHAR;
typedef void *HFONT, *HGDIOBJ;
typedef const WCHAR *LPCWSTR;

#define ETO_GLYPH_INDEX 0x10
#define GGI_MARK_NONEXISTING_GLYPHS 1
#define TRANSPARENT 1
#define DEFAULT_CHARSET 1
#define SYMBOL_CHARSET 2
#define CLEARTYPE_QUALITY 5

IMPORT HFONT WINAPI CreateFontW(int, int, int, int, int, DWORD, DWORD, DWORD, DWORD, DWORD, DWORD, DWORD, DWORD,
                                LPCWSTR);
IMPORT HGDIOBJ WINAPI SelectObject(HDC, HGDIOBJ);
IMPORT BOOL WINAPI DeleteObject(HGDIOBJ);
IMPORT DWORD WINAPI GetGlyphIndicesW(HDC, LPCWSTR, int, WORD *, DWORD);
IMPORT BOOL WINAPI ExtTextOutW(HDC, int, int, UINT, const RECT *, const void *, UINT, const int *);
IMPORT int WINAPI SetBkMode(HDC, int);
IMPORT DWORD WINAPI SetTextColor(HDC, DWORD);
IMPORT HBRUSH WINAPI CreateSolidBrush(DWORD);
IMPORT int WINAPI FillRect(HDC, const RECT *, HBRUSH);

void *memset(void *d, int c, UINT_PTR n) {
    unsigned char *p = d;
    while (n--) *p++ = (unsigned char)c;
    return d;
}

void *memcpy(void *d, const void *s, UINT_PTR n) {
    unsigned char *p = d;
    const unsigned char *q = s;
    while (n--) *p++ = *q++;
    return d;
}

static int length(LPCWSTR s) {
    int n = 0;
    while (s[n]) n++;
    return n;
}

struct line {
    LPCWSTR face;
    int weight;
    DWORD charset;
    LPCWSTR text;
};

/* The name, then a sample in the face. */
static const struct line lines[] = {
    {L"Arial", 400, DEFAULT_CHARSET, L"Arial: The quick brown fox jumps over the lazy dog"},
    {L"Times New Roman", 400, DEFAULT_CHARSET, L"Times New Roman: The quick brown fox jumps over"},
    {L"Courier New", 400, DEFAULT_CHARSET, L"Courier New: The quick brown fox jumps"},
    {L"Calibri", 400, DEFAULT_CHARSET, L"Calibri: The quick brown fox jumps over the lazy dog"},
    {L"Calibri", 700, DEFAULT_CHARSET, L"Calibri Bold: The quick brown fox jumps over"},
    {L"Cambria", 400, DEFAULT_CHARSET, L"Cambria: The quick brown fox jumps over the lazy dog"},
    {L"Georgia", 400, DEFAULT_CHARSET, L"Georgia: The quick brown fox jumps over the lazy dog"},
    {L"Segoe UI", 400, DEFAULT_CHARSET, L"Segoe UI: The quick brown fox jumps over the lazy dog"},
    {L"Segoe UI Semibold", 400, DEFAULT_CHARSET, L"Segoe UI Semibold: The quick brown fox jumps over"},
    {L"Segoe UI Light", 400, DEFAULT_CHARSET, L"Segoe UI Light: The quick brown fox jumps over"},
    {L"Tahoma", 400, DEFAULT_CHARSET, L"Tahoma: The quick brown fox jumps over the lazy dog"},
    {L"MS Shell Dlg 2", 400, DEFAULT_CHARSET, L"MS Shell Dlg 2: OK  Cancel  Apply  Help"},
    {L"Verdana", 400, DEFAULT_CHARSET, L"Verdana: The quick brown fox jumps over"},
    {L"Consolas", 400, DEFAULT_CHARSET, L"Consolas: for (int i = 0; i < 10; i++) {}"},
    {L"Lucida Console", 400, DEFAULT_CHARSET, L"Lucida Console: C:\\WINDOWS\\FONTS> dir"},
    {L"Symbol", 400, SYMBOL_CHARSET, L"abgdepqSW \xA5 \xB3 \xB9"}, /* alpha beta gamma ..., infinity, >=, != */
    {L"Wingdings", 400, SYMBOL_CHARSET, L"\xFC \xFE \x6C \x6E \xA7 \xD8 \xE0 \xE8"}, /* check marks, bullets, arrows */
    {L"MS Gothic", 400, DEFAULT_CHARSET, L"\x65E5\x672C\x8A9E\x306E\x30C6\x30AD\x30B9\x30C8"},
    {L"SimSun", 400, DEFAULT_CHARSET, L"\x4E2D\x6587\x6587\x672C"},
    {L"Malgun Gothic", 400, DEFAULT_CHARSET, L"\xD55C\xAD6D\xC5B4 \xD14D\xC2A4\xD2B8"},
    {L"Segoe UI Emoji", 400, DEFAULT_CHARSET, L"\x263A\x2600\x2665\x2708\x260E\x26A1\x2615\x231B"},
    {L"DejaVu Sans", 400, DEFAULT_CHARSET, L"DejaVu Sans: \x0391\x03B8\x03BD\x03B1 \x041C\x043E\x0441\x043A\x0432\x0430 \x05E9\x05DC\x05D5\x05DD \x2211\x221A\x221E"},
};

#define LINES (int)(sizeof lines / sizeof lines[0])

static int missing = -1;

static void draw(HWND h) {
    HDC dc = GetDC(h);
    RECT r;
    GetClientRect(h, &r);
    HBRUSH white = CreateSolidBrush(0xFFFFFF);
    FillRect(dc, &r, white);
    DeleteObject(white);
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, 0x000000);
    int count = 0;
    for (int i = 0; i < LINES; i++) {
        HFONT font = CreateFontW(-20, 0, 0, 0, lines[i].weight, 0, 0, 0, lines[i].charset, 0, 0, CLEARTYPE_QUALITY, 0,
                                 lines[i].face);
        HGDIOBJ old = SelectObject(dc, font);
        WORD glyphs[128];
        int n = length(lines[i].text);
        if (n > 128) n = 128;
        GetGlyphIndicesW(dc, lines[i].text, n, glyphs, GGI_MARK_NONEXISTING_GLYPHS);
        for (int g = 0; g < n; g++) {
            if (glyphs[g] == 0xFFFF) count++;
        }
        ExtTextOutW(dc, 12, 8 + i * 28, ETO_GLYPH_INDEX, 0, glyphs, (UINT)n, 0);
        SelectObject(dc, old);
        DeleteObject(font);
    }
    missing = count;
}

static LRESULT WINAPI proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_PAINT) {
        ValidateRect(h, 0);
        draw(h);
        return 0;
    }
    if (m == WM_DESTROY) {
        PostQuitMessage(missing);
        return 0;
    }
    return DefWindowProcA(h, m, w, l);
}

void start(void) {
    WNDCLASSA wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(0);
    wc.lpszClassName = "FONTS";
    RegisterClassA(&wc);
    HWND window = CreateWindowExA(0, "FONTS", "Fonts", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 20, 20, 760, 680, 0, 0,
                                  wc.hInstance, 0);
    draw(window);
    MSG msg;
    while (GetMessageA(&msg, 0, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageA(&msg);
    }
    ExitProcess((UINT)msg.wParam);
}
