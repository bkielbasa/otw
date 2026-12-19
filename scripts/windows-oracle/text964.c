/* What DrawText and an edit control do with a line that plain
 * ScriptStringAnalyse does not (#964), and how an edit control scrolls
 * and wraps its text (#965). DejaVu Sans (OTW's fonts/DejaVuSans.ttf,
 * loaded from the folder given) at 16 pixels, lfQuality 3. Run by the
 * windows-oracle workflow:
 *
 *     cl /nologo /W3 text964.c user32.lib gdi32.lib usp10.lib
 *     text964.exe REPO\fonts > text964.txt
 *
 * Lines, for each text of the #964 list:
 *   text "TEXT"
 *   items NAME POS:SCRIPT ...      ScriptItemize's items (NAME: plain
 *                                  with no SCRIPT_CONTROL and state, or
 *                                  merge: fMergeNeutralItems), each
 *                                  item's first character and eScript
 *   ssa NAME END X ...             ScriptStringAnalyse with the flags
 *                                  and SCRIPT_CONTROL NAME names: the
 *                                  trailing edge of the last character,
 *                                  then ScriptStringCPtoX(i, leading)
 *   calc END X ...                 DT_CALCRECT's width of the text, and
 *                                  of its first 1..n characters
 *   gcp END DX ...                 GetCharacterPlacementW(GCP_USEKERNING)
 *   edit END X ...                 a single-line edit's caret with the
 *                                  selection at the end, from its
 *                                  rectangle's left, then EM_POSFROMCHAR
 *                                  of each character from it
 *
 * For each single-line edit of the #965 list:
 *   scroll KIND WIDTH "TEXT" rect L,T,R,B
 *   up I:FIRST,CARET ...           EM_SETSEL(i, i) for i = 0..n: the
 *                                  first character's EM_POSFROMCHAR x
 *                                  (where the text starts) and
 *                                  GetCaretPos's x
 *   down I:FIRST,CARET ...         the same from n down to 0
 *   jump I:FIRST,CARET ...         to the end, then to each i from it
 *
 * For each multiline edit of the #965 list:
 *   wrap WIDTH "TEXT" rect L,T,R,B lines N START ...
 *                                  EM_GETLINECOUNT and EM_LINEINDEX of
 *                                  each line
 */
#include <windows.h>
#include <usp10.h>
#include <stdio.h>
#include <string.h>

static HWND top;
static HINSTANCE inst;
static HFONT font;

static void spin(int ms) {
    DWORD until = GetTickCount() + ms;
    MSG msg;
    do {
        while (PeekMessageW(&msg, 0, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Sleep(5);
    } while ((int)(until - GetTickCount()) > 0);
}

static void quoted(const WCHAR *text, int n) {
    printf("\"");
    for (int i = 0; i < n; i++)
        if (text[i] >= 0x20 && text[i] < 0x7F)
            printf("%c", (char)text[i]);
        else
            printf("\\u%04x", text[i]);
    printf("\"");
}

typedef struct {
    const char *name;
    DWORD flags;
    int control; /* a bit of SCRIPT_CONTROL's second word, or -1 */
    int language;
} WAY;

/* SCRIPT_CONTROL: uDefaultLanguage (16 bits), then the flags from bit
 * 16: fContextDigits, fInvertPreBoundDir, fInvertPostBoundDir,
 * fLinkStringBefore, fLinkStringAfter, fNeutralOverride,
 * fNumericOverride, fLegacyBidiClass, fMergeNeutralItems,
 * fUseStandardBidi. */
static const WAY WAYS[] = {
    {"g", SSA_GLYPHS, -1, 0},
    {"gfl", SSA_GLYPHS | SSA_FALLBACK | SSA_LINK, -1, 0},
    {"g-merge", SSA_GLYPHS, 24, 0},
    {"gfl-merge", SSA_GLYPHS | SSA_FALLBACK | SSA_LINK, 24, 0},
    {"gfl-en", SSA_GLYPHS | SSA_FALLBACK | SSA_LINK, -1, 0x409},
    {"gfl-en-merge", SSA_GLYPHS | SSA_FALLBACK | SSA_LINK, 24, 0x409},
    {"gfl-context", SSA_GLYPHS | SSA_FALLBACK | SSA_LINK, 16, 0},
    {"gfl-neutral", SSA_GLYPHS | SSA_FALLBACK | SSA_LINK, 21, 0},
    {"gfl-numeric", SSA_GLYPHS | SSA_FALLBACK | SSA_LINK, 22, 0},
    {"gfl-legacy", SSA_GLYPHS | SSA_FALLBACK | SSA_LINK, 23, 0},
    {"gfl-standard", SSA_GLYPHS | SSA_FALLBACK | SSA_LINK, 25, 0},
    {"gfl-zero", SSA_GLYPHS | SSA_FALLBACK | SSA_LINK, 99, 0},
    {"gfl-tab", SSA_GLYPHS | SSA_FALLBACK | SSA_LINK | SSA_TAB, -1, 0},
    {"gfl-break", SSA_GLYPHS | SSA_FALLBACK | SSA_LINK | SSA_BREAK, -1, 0},
    {"gfl-hide", SSA_GLYPHS | SSA_FALLBACK | SSA_LINK | SSA_HIDEHOTKEY, -1, 0},
    {"gfl-hotkey", SSA_GLYPHS | SSA_FALLBACK | SSA_LINK | SSA_HOTKEY, -1, 0},
    {"gfl-dzwg", SSA_GLYPHS | SSA_FALLBACK | SSA_LINK | SSA_DZWG, -1, 0},
    {"gfl-gcp", SSA_GLYPHS | SSA_FALLBACK | SSA_LINK | SSA_GCP, -1, 0},
    {"gfl-ansi", SSA_GLYPHS | SSA_FALLBACK | SSA_LINK | SSA_LPKANSIFALLBACK, -1, 0},
    {"gfl-clip", SSA_GLYPHS | SSA_FALLBACK | SSA_LINK | SSA_CLIP, -1, 0},
    {"gfl-fit", SSA_GLYPHS | SSA_FALLBACK | SSA_LINK | SSA_FIT, -1, 0},
};

static const WCHAR *KERNED[] = {
    L"WAVE Toy fi ffl Ty.", L"Ty.", L"y.", L"Ty. Ty.", L"Ty.T", L"Ty.y", L"Ty,", L"Ty;", L"Ty:", L"Ty!", L"Ty?", L"(Ty)",
    L"Ty .", L"y.y", L"T.", L"F.", L"P.", L"Ty-", L"\"Ty\"", L"Ty...", L"y.1", L"1.y", L"Ty\x2019", L"Ty.\x05D0", L"y. ",
    L"r.", L"Y.", L"V,", L"AV.", L".T", L" .T", L"a.T", L"y\x00A0.",
};

static void items(const char *name, const WCHAR *text, int n, SCRIPT_CONTROL *control) {
    SCRIPT_ITEM list[64];
    SCRIPT_STATE state;
    int count = 0;
    memset(&state, 0, sizeof state);
    HRESULT hr = ScriptItemize(text, n, 63, control, control ? &state : NULL, list, &count);
    if (FAILED(hr)) {
        printf("items %s failed %08lx\n", name, (unsigned long)hr);
        return;
    }
    printf("items %s", name);
    for (int i = 0; i < count; i++)
        printf(" %d:%u", list[i].iCharPos, list[i].a.eScript);
    printf("\n");
}

static void kerned(HDC dc, HWND edit, const WCHAR *text) {
    int n = lstrlenW(text), values[80];
    printf("text ");
    quoted(text, n);
    printf("\n");
    items("plain", text, n, NULL);
    {
        SCRIPT_CONTROL control;
        memset(&control, 0, sizeof control);
        control.fMergeNeutralItems = 1;
        items("merge", text, n, &control);
    }
    for (int v = 0; v < (int)(sizeof WAYS / sizeof WAYS[0]); v++) {
        const WAY *way = &WAYS[v];
        SCRIPT_CONTROL control;
        SCRIPT_STATE state;
        memset(&control, 0, sizeof control);
        memset(&state, 0, sizeof state);
        DWORD *words = (DWORD *)&control;
        control.uDefaultLanguage = (WORD)way->language;
        if (way->control >= 0 && way->control < 32)
            words[0] |= 1u << way->control;
        int with = way->control >= 0 || way->language;
        SCRIPT_STRING_ANALYSIS ssa = 0;
        HRESULT hr = ScriptStringAnalyse(dc, text, n, n * 3 / 2 + 16, -1, way->flags, 1000, with ? &control : NULL, with ? &state : NULL, 0, 0, 0, &ssa);
        if (FAILED(hr)) {
            printf("ssa %s failed %08lx\n", way->name, (unsigned long)hr);
            continue;
        }
        int end = 0;
        ScriptStringCPtoX(ssa, n - 1, TRUE, &end);
        for (int i = 0; i < n; i++)
            ScriptStringCPtoX(ssa, i, FALSE, &values[i]);
        printf("ssa %s %d", way->name, end);
        for (int i = 0; i < n; i++)
            printf(" %d", values[i]);
        printf("\n");
        ScriptStringFree(&ssa);
    }
    printf("calc");
    for (int i = n; i >= 1; i--) {
        RECT rc = {0, 0, 0, 0};
        DrawTextW(dc, text, i, &rc, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        printf(" %ld", rc.right);
        if (i == n)
            printf(" |");
    }
    printf("\n");
    {
        GCP_RESULTSW gcp;
        int dx[80] = {0};
        memset(&gcp, 0, sizeof gcp);
        gcp.lStructSize = sizeof gcp;
        gcp.lpDx = dx;
        gcp.nGlyphs = n;
        DWORD size = GetCharacterPlacementW(dc, text, n, 0, &gcp, GCP_USEKERNING);
        printf("gcp %d", (int)LOWORD(size));
        for (int i = 0; i < n; i++)
            printf(" %d", dx[i]);
        printf("\n");
    }
    SetWindowTextW(edit, text);
    RECT rect = {0};
    SendMessageW(edit, EM_GETRECT, 0, (LPARAM)&rect);
    SendMessageW(edit, EM_SETSEL, n, n);
    POINT caret = {-9999, 0};
    GetCaretPos(&caret);
    printf("edit %ld", caret.x - rect.left);
    for (int i = 0; i < n; i++) {
        LRESULT at = SendMessageW(edit, EM_POSFROMCHAR, i, 0);
        printf(" %d", at == -1 ? -9999 : (short)LOWORD(at) - (int)rect.left);
    }
    printf("\n");
}

typedef struct {
    const char *name;
    DWORD style;
} KIND;
static const KIND SCROLLS[] = {
    {"single", ES_AUTOHSCROLL | WS_BORDER},
    {"plain", ES_AUTOHSCROLL},
    {"right", ES_AUTOHSCROLL | ES_RIGHT | WS_BORDER},
    {"center", ES_AUTOHSCROLL | ES_CENTER | WS_BORDER},
};
static const int SCROLL_WIDTHS[] = {24, 30, 36, 40, 45, 50, 55, 60, 66, 70, 76, 80, 90, 100, 111, 120, 150, 200};
static const WCHAR *SCROLL_TEXTS[] = {
    L"nnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnn",
    L"ninininininininininininininininininininininininininin",
    L"AVATAR To office WAVE Toy fi ffl Ty. AVATAR",
};

static void place(HWND edit, int i, int stop) {
    SendMessageW(edit, EM_SETSEL, i, i);
    POINT caret = {-9999, 0};
    GetCaretPos(&caret);
    LRESULT at = SendMessageW(edit, EM_POSFROMCHAR, 0, 0);
    printf(" %d:%d,%ld", i, at == -1 ? -9999 : (short)LOWORD(at), caret.x);
    (void)stop;
}

static void scroll(const KIND *kind, int width, const WCHAR *text) {
    int n = lstrlenW(text);
    HWND edit = CreateWindowExW(0, L"EDIT", text, WS_CHILD | WS_VISIBLE | ES_NOHIDESEL | kind->style, 10, 10, width, 26, top, 0, inst, 0);
    SendMessageW(edit, WM_SETFONT, (WPARAM)font, TRUE);
    SetFocus(edit);
    spin(10);
    RECT rect = {0};
    SendMessageW(edit, EM_GETRECT, 0, (LPARAM)&rect);
    printf("scroll %s %d ", kind->name, width);
    quoted(text, n);
    printf(" rect %ld,%ld,%ld,%ld\n", rect.left, rect.top, rect.right, rect.bottom);
    printf("up");
    for (int i = 0; i <= n; i++)
        place(edit, i, n);
    printf("\ndown");
    for (int i = n; i >= 0; i--)
        place(edit, i, n);
    printf("\njump");
    for (int i = n; i >= 0; i -= 3) {
        place(edit, n, n);
        place(edit, i, n);
    }
    printf("\n");
    DestroyWindow(edit);
}

static const WCHAR *WRAP_TEXTS[] = {
    L"AVATAR To office WAVE Toy fi ffl Ty. AVATAR To To To To To To To To",
    L"To To To To To To To To To To To To To To To To To To To To",
    L"AV AV AV AV AVAVAV AV AV AVAVAVAVAV AV AV AV AV",
    L"nnnnn mm nnnnnn nn nnnnnnnn nnn n nnnn nnnnnnn",
    L"WAVE Toy fi ffl Ty. WAVE Toy fi ffl Ty. WAVE Toy fi ffl Ty.",
};

static void wrap(int width, const WCHAR *text) {
    int n = lstrlenW(text);
    HWND edit = CreateWindowExW(0, L"EDIT", text, WS_CHILD | WS_VISIBLE | ES_MULTILINE | WS_BORDER, 10, 10, width, 200, top, 0, inst, 0);
    SendMessageW(edit, WM_SETFONT, (WPARAM)font, TRUE);
    RECT rect = {0};
    SendMessageW(edit, EM_GETRECT, 0, (LPARAM)&rect);
    int lines = (int)SendMessageW(edit, EM_GETLINECOUNT, 0, 0);
    printf("wrap %d ", width);
    quoted(text, n);
    printf(" rect %ld,%ld,%ld,%ld lines %d", rect.left, rect.top, rect.right, rect.bottom, lines);
    for (int i = 0; i < lines; i++)
        printf(" %d", (int)SendMessageW(edit, EM_LINEINDEX, i, 0));
    printf("\n");
    DestroyWindow(edit);
}

static DWORD WINAPI watchdog(void *arg) {
    (void)arg;
    Sleep(300000);
    printf("watchdog: no end after 300 s\n");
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
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = inst;
    wc.lpszClassName = L"Text964Top";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"Text964Top", L"text964", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 20, 20, 700, 300, 0, 0, inst, 0);
    SetForegroundWindow(top);
    spin(200);
    LOGFONTW lf;
    memset(&lf, 0, sizeof lf);
    lf.lfHeight = -16;
    lf.lfQuality = NONANTIALIASED_QUALITY;
    wcscpy(lf.lfFaceName, L"DejaVu Sans");
    font = CreateFontIndirectW(&lf);
    {
        HDC dc = GetDC(top);
        HGDIOBJ old = SelectObject(dc, font);
        WCHAR face[LF_FACESIZE] = L"";
        GetTextFaceW(dc, LF_FACESIZE, face);
        printf("font \"%ls\"\n", face);
        HWND edit = CreateWindowExW(0, L"EDIT", L"", WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL | WS_BORDER, 10, 10, 600, 26, top, 0, inst, 0);
        SendMessageW(edit, WM_SETFONT, (WPARAM)font, TRUE);
        SetFocus(edit);
        spin(20);
        for (int t = 0; t < (int)(sizeof KERNED / sizeof KERNED[0]); t++)
            kerned(dc, edit, KERNED[t]);
        DestroyWindow(edit);
        SelectObject(dc, old);
        ReleaseDC(top, dc);
    }
    for (int k = 0; k < (int)(sizeof SCROLLS / sizeof SCROLLS[0]); k++)
        for (int w = 0; w < (int)(sizeof SCROLL_WIDTHS / sizeof SCROLL_WIDTHS[0]); w++)
            for (int t = 0; t < (int)(sizeof SCROLL_TEXTS / sizeof SCROLL_TEXTS[0]); t++) {
                if (k >= 2 && (t > 0 || (SCROLL_WIDTHS[w] != 50 && SCROLL_WIDTHS[w] != 90)))
                    continue;
                scroll(&SCROLLS[k], SCROLL_WIDTHS[w], SCROLL_TEXTS[t]);
            }
    for (int t = 0; t < (int)(sizeof WRAP_TEXTS / sizeof WRAP_TEXTS[0]); t++)
        for (int width = 40; width <= 320; width += 3)
            wrap(width, WRAP_TEXTS[t]);
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
