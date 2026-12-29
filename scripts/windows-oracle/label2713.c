/* label2713.c: the colours LibreOffice takes in the dark app mode, question
 * by question, and what GetThemeColor does where a part has no such colour
 * (#2713; theme2713.c measured which theme opens).
 *
 *   label2713 APPS_LIGHT MODE
 *
 * As theme2713.c: APPS_LIGHT is written to the user's AppsUseLightTheme,
 * MODE is given to SetPreferredAppMode ("-": not called). A window that
 * AllowDarkModeForWindow allowed is asked what LibreOffice's
 * WinSalFrame::UpdateSettings asks, in its order: the class list, the
 * window's SetWindowTheme name, part, state, property, then the HRESULT
 * and the colour. The COLORREF holds 123456 before each question, so a
 * failure that writes nothing shows as 563412 (red first).
 *
 * Then the text colour (3803) of parts 1 to 8 in states 1 to 8 of the
 * classes with a dark theme: `-` an error that left the COLORREF alone,
 * `!` one that wrote it.
 */
#include <windows.h>
#include <uxtheme.h>
#include <stdio.h>
#include <stdlib.h>

#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")

#define BEFORE 0x123456

typedef int (WINAPI *Mode)(int);
typedef void (WINAPI *Plain)(void);
typedef BOOL (WINAPI *Allow)(HWND, BOOL);
typedef BOOL (WINAPI *Asks)(void);

static const struct {
    const wchar_t *list;
    int window;             /* 0: opened for no window */
    const wchar_t *name;    /* SetWindowTheme's, 0: NULL */
    int part, state, property;
} ASKED[] = {
    {L"ItemsView", 0, L"Explorer", 0, 0, 3802},
    {L"ItemsView", 0, L"Explorer", 0, 0, 3803},
    {L"ItemsView", 0, L"Explorer", 0, 0, 3815},
    {L"ItemsView", 0, L"Explorer", 0, 0, 1622},
    {L"Button", 1, L"Explorer", 1, 1, 3803},
    {L"Button", 1, L"Explorer", 3, 5, 3803},
    {L"Menu", 1, 0, 14, 1, 3803},
    {L"Toolbar", 1, 0, 0, 0, 3802},
    {L"Textstyle", 1, 0, 6, 1, 3803},
};

static const struct {
    const wchar_t *list, *name;
} SWEPT[] = {
    {L"Button", L"Explorer"}, {L"Button", 0}, {L"Edit", L"Explorer"}, {L"ListView", L"Explorer"}, {L"TreeView", L"Explorer"}, {L"ItemsView", 0}, {L"Toolbar", 0}, {L"Combobox", L"CFD"}, {L"Edit", L"CFD"},
};

int main(int argc, char **argv) {
    DWORD light;
    HKEY key;
    HMODULE ux;
    HWND w;
    if (argc < 3) return 2;
    setvbuf(stdout, 0, _IOFBF, 65536);
    light = atoi(argv[1]);
    RegCreateKeyExW(HKEY_CURRENT_USER, L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize", 0, 0, 0, KEY_SET_VALUE, 0, &key, 0);
    RegSetValueExW(key, L"AppsUseLightTheme", 0, REG_DWORD, (BYTE *)&light, 4);
    RegCloseKey(key);
    ux = LoadLibraryW(L"uxtheme.dll");
    if (argv[2][0] != '-') {
        ((Mode)GetProcAddress(ux, MAKEINTRESOURCEA(135)))(atoi(argv[2]));
        ((Plain)GetProcAddress(ux, MAKEINTRESOURCEA(104)))();
        ((Plain)GetProcAddress(ux, MAKEINTRESOURCEA(136)))();
    }
    printf("== apps light %lu mode %s: ShouldAppsUseDarkMode %d\n", light, argv[2], ((Asks)GetProcAddress(ux, MAKEINTRESOURCEA(132)))() & 1);
    w = CreateWindowExW(0, L"STATIC", L"label2713", WS_OVERLAPPEDWINDOW, 0, 0, 200, 100, 0, 0, GetModuleHandleW(0), 0);
    ((Allow)GetProcAddress(ux, MAKEINTRESOURCEA(133)))(w, TRUE);
    for (int i = 0; i < (int)(sizeof ASKED / sizeof *ASKED); i++) {
        COLORREF c = BEFORE;
        HRESULT got;
        HTHEME t;
        SetWindowTheme(w, ASKED[i].name, 0);
        t = OpenThemeData(ASKED[i].window ? w : 0, ASKED[i].list);
        got = GetThemeColor(t, ASKED[i].part, ASKED[i].state, ASKED[i].property, &c);
        printf("asked %ls %s %ls %d.%d %d: %08lx %02x%02x%02x\n", ASKED[i].list, ASKED[i].window ? "window" : "no-window", ASKED[i].name ? ASKED[i].name : L"-", ASKED[i].part, ASKED[i].state, ASKED[i].property,
               (unsigned long)got, GetRValue(c), GetGValue(c), GetBValue(c));
        if (t) CloseThemeData(t);
    }
    for (int i = 0; i < (int)(sizeof SWEPT / sizeof *SWEPT); i++) {
        HTHEME t;
        SetWindowTheme(w, SWEPT[i].name, 0);
        t = OpenThemeData(w, SWEPT[i].list);
        for (int part = 1; part < 9 && t; part++) {
            if (!IsThemePartDefined(t, part, 0)) continue;
            printf("text %ls %ls %d:", SWEPT[i].list, SWEPT[i].name ? SWEPT[i].name : L"-", part);
            for (int state = 1; state < 9; state++) {
                COLORREF c = BEFORE;
                HRESULT got = GetThemeColor(t, part, state, 3803, &c);
                if (got == S_OK) printf(" %02x%02x%02x", GetRValue(c), GetGValue(c), GetBValue(c));
                else printf(c == BEFORE ? " -" : " !");
            }
            printf("\n");
        }
        if (t) CloseThemeData(t);
    }
    fflush(stdout);
    return 0;
}
