/* When a narrow edit control keeps its TrueType font's margins (#986):
 * single-line edits (ES_AUTOHSCROLL) with no border, WS_BORDER and
 * WS_EX_CLIENTEDGE, every width from 2 to 90, in nine fonts (DejaVu Sans
 * loaded from OTW's fonts folder, and Windows' own) at six sizes.
 *
 *     cl /nologo /W3 margin987.c user32.lib gdi32.lib
 *     margin987.exe REPO\fonts > margin987.txt
 *
 * Lines:
 *   font FACE SIZE "GOT" tm H AVG PF cwi LSB RSB quoted Q apos A star S
 *        letters L margins L,R
 *                       the font as selected: GetTextFaceW, tmHeight,
 *                       tmAveCharWidth, tmPitchAndFamily, gdi32's
 *                       GetCharWidthInfo (least left and right side
 *                       bearings), GetTextExtentPoint32W of "'**'", of
 *                       "'" and "*", of a-zA-Z, and EM_GETMARGINS of an
 *                       edit 300 wide given the font
 *   set KIND FACE SIZE HEIGHT W:C,L,R,ML,MR ...
 *                       an edit W wide made and given the font
 *                       (WM_SETFONT): its client area's width C,
 *                       EM_GETRECT's left and right, EM_GETMARGINS
 *   use KIND FACE SIZE HEIGHT W:C,L,R,ML,MR ...
 *                       the same, then EM_SETMARGINS(EC_USEFONTINFO)
 *   shrunk KIND FACE SIZE HEIGHT W:C,L,R,ML,MR ...
 *                       one 300 wide given the font, made W wide, then
 *                       EM_SETMARGINS(EC_USEFONTINFO)
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>

static HWND top;
static HINSTANCE inst;

typedef struct {
    const char *name;
    DWORD ex_style, style;
} KIND;
static const KIND KINDS[] = {
    {"plain", 0, ES_AUTOHSCROLL},
    {"border", 0, ES_AUTOHSCROLL | WS_BORDER},
    {"clientedge", WS_EX_CLIENTEDGE, ES_AUTOHSCROLL},
};
static const WCHAR *FACES[] = {L"DejaVu Sans", L"Arial", L"Courier New", L"Consolas", L"Georgia", L"Tahoma", L"Segoe UI", L"Times New Roman", L"Verdana"};
static const int SIZES[] = {11, 13, 16, 20, 24, 32};

static HFONT make_font(const WCHAR *face, int size) {
    LOGFONTW lf;
    memset(&lf, 0, sizeof lf);
    lf.lfHeight = -size;
    lf.lfQuality = NONANTIALIASED_QUALITY;
    wcsncpy(lf.lfFaceName, face, LF_FACESIZE - 1);
    return CreateFontIndirectW(&lf);
}

static void spin(void) {
    MSG msg;
    while (PeekMessageW(&msg, 0, 0, 0, PM_REMOVE)) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

static void describe(const WCHAR *face, int size, HFONT font) {
    HDC dc = GetDC(top);
    HGDIOBJ old = SelectObject(dc, font);
    WCHAR got[LF_FACESIZE] = L"";
    GetTextFaceW(dc, LF_FACESIZE, got);
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    struct {
        INT lsb, rsb, unk;
    } cwi = {0, 0, 0};
    BOOL(WINAPI * width_info)(HDC, void *) = (BOOL(WINAPI *)(HDC, void *))GetProcAddress(GetModuleHandleW(L"gdi32.dll"), "GetCharWidthInfo");
    if (width_info)
        width_info(dc, &cwi);
    SIZE quoted = {0}, apos = {0}, star = {0}, letters = {0};
    GetTextExtentPoint32W(dc, L"'**'", 4, &quoted);
    GetTextExtentPoint32W(dc, L"'", 1, &apos);
    GetTextExtentPoint32W(dc, L"*", 1, &star);
    GetTextExtentPoint32W(dc, L"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ", 52, &letters);
    SelectObject(dc, old);
    ReleaseDC(top, dc);
    HWND e = CreateWindowExW(0, L"EDIT", L"abc", WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL, 10, 10, 300, 60, top, 0, inst, 0);
    SendMessageW(e, WM_SETFONT, (WPARAM)font, FALSE);
    LRESULT m = SendMessageW(e, EM_GETMARGINS, 0, 0);
    DestroyWindow(e);
    printf("font \"%ls\" %d \"%ls\" tm %ld %ld %02x cwi %d %d quoted %ld apos %ld star %ld letters %ld margins %d,%d\n", face, size, got, tm.tmHeight, tm.tmAveCharWidth,
           tm.tmPitchAndFamily, cwi.lsb, cwi.rsb, quoted.cx, apos.cx, star.cx, letters.cx, LOWORD(m), HIWORD(m));
}

static void report(HWND e) {
    RECT client, fmt = {0};
    GetClientRect(e, &client);
    SendMessageW(e, EM_GETRECT, 0, (LPARAM)&fmt);
    LRESULT m = SendMessageW(e, EM_GETMARGINS, 0, 0);
    printf(" %ld,%ld,%ld,%d,%d", client.right, fmt.left, fmt.right, LOWORD(m), HIWORD(m));
}

/* way: 0 set, 1 use, 2 shrunk */
static void row(int way, const KIND *kind, const WCHAR *face, int size, HFONT font) {
    static const char *WAYS[] = {"set", "use", "shrunk"};
    int height = size <= 16 ? 26 : 60;
    printf("%s %s \"%ls\" %d %d", WAYS[way], kind->name, face, size, height);
    for (int w = 2; w <= 90; w++) {
        HWND e = CreateWindowExW(kind->ex_style, L"EDIT", L"abc", WS_CHILD | WS_VISIBLE | kind->style, 10, 10, way == 2 ? 300 : w, height, top, 0, inst, 0);
        SendMessageW(e, WM_SETFONT, (WPARAM)font, FALSE);
        if (way == 2)
            MoveWindow(e, 10, 10, w, height, FALSE);
        if (way > 0)
            SendMessageW(e, EM_SETMARGINS, EC_LEFTMARGIN | EC_RIGHTMARGIN, MAKELONG(EC_USEFONTINFO, EC_USEFONTINFO));
        printf(" %d:", w);
        report(e);
        DestroyWindow(e);
    }
    printf("\n");
    spin();
}

static DWORD WINAPI watchdog(void *arg) {
    (void)arg;
    Sleep(600000);
    printf("watchdog: no end after 600 s\n");
    fflush(stdout);
    ExitProcess(3);
}

int main(int argc, char **argv) {
    setvbuf(stdout, NULL, _IOFBF, 1 << 16);
    CloseHandle(CreateThread(0, 0, watchdog, 0, 0, 0));
    if (argc > 1) {
        char path[MAX_PATH];
        snprintf(path, sizeof path, "%s\\DejaVuSans.ttf", argv[1]);
        printf("fonts added %d\n", AddFontResourceExA(path, FR_PRIVATE, 0));
    }
    inst = GetModuleHandleW(0);
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = inst;
    wc.lpszClassName = L"Margin987Top";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"Margin987Top", L"margin987", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 20, 20, 700, 300, 0, 0, inst, 0);
    spin();
    for (int f = 0; f < (int)(sizeof FACES / sizeof FACES[0]); f++)
        for (int s = 0; s < (int)(sizeof SIZES / sizeof SIZES[0]); s++) {
            HFONT font = make_font(FACES[f], SIZES[s]);
            describe(FACES[f], SIZES[s], font);
            for (int k = 0; k < (int)(sizeof KINDS / sizeof KINDS[0]); k++)
                for (int way = 0; way < 3; way++)
                    row(way, &KINDS[k], FACES[f], SIZES[s], font);
            DeleteObject(font);
            fflush(stdout);
        }
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
