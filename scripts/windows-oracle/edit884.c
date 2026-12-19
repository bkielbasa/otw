/* Where an edit control puts its characters (#884): EM_POSFROMCHAR,
 * EM_CHARFROMPOS, the caret, the selection and the ink of edits in
 * DejaVu Sans (OTW's fonts/DejaVuSans.ttf, loaded from the folder
 * given), against GetTextExtentPoint32W, DT_CALCRECT and Uniscribe's
 * ScriptStringCPtoX of the same text. Run by the windows-oracle
 * workflow:
 *
 *     cl /nologo /W3 edit884.c user32.lib gdi32.lib usp10.lib
 *     edit884.exe REPO\fonts > edit884.txt
 *
 * Lines, for each edit (KIND: single, center, right, multi, multicenter,
 * narrow) and text:
 *   edit KIND HEIGHT "TEXT" client W,H rect L,T,R,B margins L,R
 *   ext N ...        GetTextExtentPoint32W of the first 0..n characters
 *   calc N ...       DT_CALCRECT's width of the same
 *   ssa N ...        ScriptStringCPtoX(i, leading) of the whole text
 *                    (SSA_GLYPHS), then the trailing edge of the last
 *   ssak N ...       the same with SSA_GLYPHS | SSA_FALLBACK | SSA_LINK
 *   pos N ...        EM_POSFROMCHAR's x of characters 0..n (n: the end)
 *   posy N           EM_POSFROMCHAR's y of character 0
 *   hit X:I ...      EM_CHARFROMPOS along the first line: each x at
 *                    which the answer changes, and the answer
 *   caret N ...      GetCaretPos's x with the selection at 0..n
 *   carety N         its y
 *   sel A B L R      the first and last highlighted column with the
 *                    selection A..B
 *   ink L R          the first and last dark column of the client area
 *   drawn D T        whether the dark columns are DrawTextW's of the
 *                    text (kerned) and whether they are TextOutW's
 *   scrolled FIRST N ...   (narrow) after EM_SETSEL to the end and
 *                    EM_SCROLLCARET: EM_GETFIRSTVISIBLELINE and
 *                    EM_POSFROMCHAR of 0..n
 */
#include <windows.h>
#include <usp10.h>
#include <stdio.h>
#include <string.h>

static HWND top;
static HINSTANCE inst;

static LRESULT CALLBACK top_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_ERASEBKGND) {
        RECT rc;
        GetClientRect(hwnd, &rc);
        FillRect((HDC)wp, &rc, (HBRUSH)GetStockObject(WHITE_BRUSH));
        return 1;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void spin(int ms) {
    DWORD until = GetTickCount() + ms;
    MSG msg;
    do {
        while (PeekMessageW(&msg, 0, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Sleep(10);
    } while ((int)(until - GetTickCount()) > 0);
}

#define CW 600
#define CH 80
static DWORD *bits;
static HDC mem;

/* The window's client area as it is on the screen. */
static void grab(HWND hwnd, int *w, int *h) {
    RECT rc;
    GetClientRect(hwnd, &rc);
    *w = rc.right > CW ? CW : rc.right;
    *h = rc.bottom > CH ? CH : rc.bottom;
    for (int i = 0; i < CW * CH; i++)
        bits[i] = 0x00FFFFFF;
    UpdateWindow(hwnd);
    HDC dc = GetDC(hwnd);
    BitBlt(mem, 0, 0, *w, *h, dc, 0, 0, SRCCOPY);
    GdiFlush();
    ReleaseDC(hwnd, dc);
}

static int dark(DWORD c) {
    return (((c >> 16) & 0xFF) * 2 + ((c >> 8) & 0xFF) * 5 + (c & 0xFF)) / 8 < 0x70;
}

/* Which columns have a dark pixel. */
static void columns(int w, int h, char *out) {
    for (int x = 0; x < w; x++) {
        out[x] = '0';
        for (int y = 0; y < h; y++)
            if (dark(bits[y * CW + x]))
                out[x] = '1';
    }
    out[w] = 0;
}

static void span(const char *cols, int *left, int *right) {
    *left = *right = -1;
    for (int x = 0; cols[x]; x++)
        if (cols[x] == '1') {
            if (*left < 0)
                *left = x;
            *right = x;
        }
}

static int same_ink(const char *a, const char *b) {
    int al, ar, bl, br;
    span(a, &al, &ar);
    span(b, &bl, &br);
    if (al < 0 || bl < 0 || ar - al != br - bl)
        return 0;
    return memcmp(a + al, b + bl, ar - al + 1) == 0;
}

typedef struct {
    const char *name;
    DWORD style;
    int width, height;
} KIND;
static const KIND KINDS[] = {
    {"single", ES_AUTOHSCROLL | WS_BORDER, 300, 26},
    {"plain", ES_AUTOHSCROLL, 300, 22},
    {"center", ES_AUTOHSCROLL | ES_CENTER | WS_BORDER, 300, 26},
    {"right", ES_AUTOHSCROLL | ES_RIGHT | WS_BORDER, 300, 26},
    {"multi", ES_MULTILINE | WS_BORDER, 300, 60},
    {"multicenter", ES_MULTILINE | ES_CENTER | WS_BORDER, 300, 60},
    {"narrow", ES_AUTOHSCROLL | WS_BORDER, 90, 26},
};
static const WCHAR *TEXTS[] = {L"AVATAR To office", L"nnnnn mm nnnnnn", L"WAVE Toy fi ffl Ty.", L"To", L"A\x0301VA\x0142\x00F3 T\x00F6"};

static void list(const char *tag, const int *values, int count) {
    printf("%s", tag);
    for (int i = 0; i < count; i++)
        printf(" %d", values[i]);
    printf("\n");
}

static void measure(HFONT font, int height, const KIND *kind, const WCHAR *text) {
    int n = lstrlenW(text), values[80];
    HWND edit = CreateWindowExW(0, L"EDIT", text, WS_CHILD | WS_VISIBLE | ES_NOHIDESEL | kind->style, 10, 10, kind->width, kind->height, top, 0, inst, 0);
    SendMessageW(edit, WM_SETFONT, (WPARAM)font, TRUE);
    spin(50);
    RECT client, rect = {0};
    GetClientRect(edit, &client);
    SendMessageW(edit, EM_GETRECT, 0, (LPARAM)&rect);
    DWORD margins = (DWORD)SendMessageW(edit, EM_GETMARGINS, 0, 0);
    printf("edit %s %d \"", kind->name, height);
    for (int i = 0; i < n; i++)
        if (text[i] < 0x7F)
            printf("%c", (char)text[i]);
        else
            printf("\\u%04x", text[i]);
    printf("\" client %ld,%ld rect %ld,%ld,%ld,%ld margins %d,%d\n", client.right, client.bottom, rect.left, rect.top, rect.right, rect.bottom, (int)LOWORD(margins), (int)HIWORD(margins));

    HDC dc = GetDC(edit);
    HGDIOBJ old = SelectObject(dc, font);
    for (int i = 0; i <= n; i++) {
        SIZE size = {0};
        GetTextExtentPoint32W(dc, text, i, &size);
        values[i] = size.cx;
    }
    list("ext", values, n + 1);
    for (int i = 0; i <= n; i++) {
        RECT rc = {0, 0, 0, 0};
        if (i)
            DrawTextW(dc, text, i, &rc, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        values[i] = rc.right;
    }
    list("calc", values, n + 1);
    for (int pass = 0; pass < 2; pass++) {
        SCRIPT_STRING_ANALYSIS ssa = 0;
        HRESULT hr = ScriptStringAnalyse(dc, text, n, n * 3 / 2 + 16, -1, SSA_GLYPHS | (pass ? SSA_FALLBACK | SSA_LINK : 0), 0, 0, 0, 0, 0, 0, &ssa);
        if (FAILED(hr)) {
            printf("%s failed %08lx\n", pass ? "ssak" : "ssa", (unsigned long)hr);
            continue;
        }
        for (int i = 0; i < n; i++)
            ScriptStringCPtoX(ssa, i, FALSE, &values[i]);
        ScriptStringCPtoX(ssa, n - 1, TRUE, &values[n]);
        list(pass ? "ssak" : "ssa", values, n + 1);
        ScriptStringFree(&ssa);
    }
    SelectObject(dc, old);
    ReleaseDC(edit, dc);

    for (int i = 0; i <= n; i++) {
        LRESULT at = SendMessageW(edit, EM_POSFROMCHAR, i, 0);
        values[i] = at == -1 ? -9999 : (short)LOWORD(at);
    }
    list("pos", values, n + 1);
    printf("posy %d\n", (int)(short)HIWORD(SendMessageW(edit, EM_POSFROMCHAR, 0, 0)));
    {
        int y = (short)HIWORD(SendMessageW(edit, EM_POSFROMCHAR, 0, 0)) + 4, last = -2;
        printf("hit");
        for (int x = 0; x < client.right; x++) {
            int at = (int)LOWORD(SendMessageW(edit, EM_CHARFROMPOS, 0, MAKELPARAM(x, y)));
            if (at != last)
                printf(" %d:%d", x, at);
            last = at;
        }
        printf("\n");
    }
    SetFocus(edit);
    spin(20);
    POINT caret = {-1, -1};
    for (int i = 0; i <= n; i++) {
        SendMessageW(edit, EM_SETSEL, i, i);
        caret.x = -9999;
        GetCaretPos(&caret);
        values[i] = caret.x;
    }
    list("caret", values, n + 1);
    printf("carety %ld (focus %d)\n", caret.y, GetFocus() == edit);

    int w, h, l, r;
    char cols[CW + 1], draw[CW + 1], out[CW + 1];
    SendMessageW(edit, EM_SETSEL, 0, 0);
    HideCaret(edit);
    InvalidateRect(edit, 0, TRUE);
    grab(edit, &w, &h);
    columns(w, h, cols);
    span(cols, &l, &r);
    printf("ink %d %d\n", l, r);
    {
        /* The same text by DrawTextW and by TextOutW. */
        HGDIOBJ was = SelectObject(mem, font);
        SetBkMode(mem, TRANSPARENT);
        SetTextColor(mem, 0);
        for (int i = 0; i < CW * CH; i++)
            bits[i] = 0x00FFFFFF;
        RECT rc = {20, 4, CW, CH};
        DrawTextW(mem, text, n, &rc, DT_SINGLELINE | DT_NOPREFIX | DT_NOCLIP);
        GdiFlush();
        columns(CW - 1, CH, draw);
        for (int i = 0; i < CW * CH; i++)
            bits[i] = 0x00FFFFFF;
        TextOutW(mem, 20, 4, text, n);
        GdiFlush();
        columns(CW - 1, CH, out);
        SelectObject(mem, was);
        int dl, dr, ol, or_;
        span(draw, &dl, &dr);
        span(out, &ol, &or_);
        printf("drawn %d %d (DrawTextW's ink %d wide, TextOutW's %d, the edit's %d)\n", same_ink(cols, draw), same_ink(cols, out), dr - dl + 1, or_ - ol + 1, r - l + 1);
    }
    {
        static const int SELS[][2] = {{0, 1}, {0, 3}, {2, 5}, {1, 2}, {3, 100}, {0, 100}};
        DWORD high = GetSysColor(COLOR_HIGHLIGHT);
        DWORD want = (GetRValue(high) << 16) | (GetGValue(high) << 8) | GetBValue(high);
        for (int s = 0; s < 6; s++) {
            int a = SELS[s][0], b = SELS[s][1] > n ? n : SELS[s][1];
            if (a >= b)
                continue;
            SendMessageW(edit, EM_SETSEL, a, b);
            InvalidateRect(edit, 0, TRUE);
            grab(edit, &w, &h);
            int left = -1, right = -1;
            for (int x = 0; x < w; x++)
                for (int y = 0; y < h; y++)
                    if ((bits[y * CW + x] & 0xFFFFFF) == want) {
                        if (left < 0)
                            left = x;
                        right = x;
                        break;
                    }
            printf("sel %d %d %d %d\n", a, b, left, right);
        }
    }
    if (!strcmp(kind->name, "narrow")) {
        SendMessageW(edit, EM_SETSEL, n, n);
        SendMessageW(edit, EM_SCROLLCARET, 0, 0);
        printf("scrolled %d", (int)SendMessageW(edit, EM_GETFIRSTVISIBLELINE, 0, 0));
        for (int i = 0; i <= n; i++) {
            LRESULT at = SendMessageW(edit, EM_POSFROMCHAR, i, 0);
            printf(" %d", at == -1 ? -9999 : (short)LOWORD(at));
        }
        GetCaretPos(&caret);
        printf(" caret %ld\n", caret.x);
        SendMessageW(edit, EM_SETSEL, 3, 3);
        SendMessageW(edit, EM_SCROLLCARET, 0, 0);
        printf("scrolled back %d", (int)SendMessageW(edit, EM_GETFIRSTVISIBLELINE, 0, 0));
        for (int i = 0; i <= n; i++) {
            LRESULT at = SendMessageW(edit, EM_POSFROMCHAR, i, 0);
            printf(" %d", at == -1 ? -9999 : (short)LOWORD(at));
        }
        GetCaretPos(&caret);
        printf(" caret %ld\n", caret.x);
    }
    DestroyWindow(edit);
    spin(20);
}

static DWORD WINAPI watchdog(void *arg) {
    (void)arg;
    Sleep(120000);
    printf("watchdog: no end after 120 s\n");
    fflush(stdout);
    ExitProcess(3);
}

int main(int argc, char **argv) {
    setvbuf(stdout, NULL, _IONBF, 0);
    CloseHandle(CreateThread(0, 0, watchdog, 0, 0, 0));
    if (argc > 1) {
        char path[MAX_PATH];
        snprintf(path, sizeof path, "%s\\DejaVuSans.ttf", argv[1]);
        printf("fonts added %d\n", AddFontResourceExA(path, FR_PRIVATE, 0));
    }
    inst = GetModuleHandleW(0);
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = top_proc;
    wc.hInstance = inst;
    wc.lpszClassName = L"Edit884Top";
    wc.hCursor = LoadCursorW(0, (LPCWSTR)IDC_ARROW);
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"Edit884Top", L"edit884", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 20, 20, 700, 300, 0, 0, inst, 0);
    SetForegroundWindow(top);
    spin(300);
    BITMAPINFO bi = {0};
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = CW;
    bi.bmiHeader.biHeight = -CH;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    mem = CreateCompatibleDC(0);
    SelectObject(mem, CreateDIBSection(mem, &bi, DIB_RGB_COLORS, (void **)&bits, 0, 0));
    printf("foreground %d\n", GetForegroundWindow() == top);
    static const int HEIGHTS[] = {-16, -11, -24};
    for (int s = 0; s < 3; s++) {
        LOGFONTW lf;
        memset(&lf, 0, sizeof lf);
        lf.lfHeight = HEIGHTS[s];
        lf.lfQuality = NONANTIALIASED_QUALITY;
        wcscpy(lf.lfFaceName, L"DejaVu Sans");
        HFONT font = CreateFontIndirectW(&lf);
        {
            WCHAR face[LF_FACESIZE] = L"";
            HGDIOBJ old = SelectObject(mem, font);
            GetTextFaceW(mem, LF_FACESIZE, face);
            DWORD pairs = GetKerningPairsW(mem, 0, 0);
            SelectObject(mem, old);
            printf("font %d \"%ls\" kerning pairs %lu\n", HEIGHTS[s], face, pairs);
        }
        for (int k = 0; k < (int)(sizeof KINDS / sizeof KINDS[0]); k++)
            for (int t = 0; t < (int)(sizeof TEXTS / sizeof TEXTS[0]); t++) {
                if (s > 0 && (k > 0 && k != 4) )
                    continue;
                measure(font, HEIGHTS[s], &KINDS[k], TEXTS[t]);
            }
        DeleteObject(font);
    }
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
