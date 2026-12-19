/* The visual style for a program WITHOUT comctl32 6 in its manifest
 * (#1080: LibreOffice's soffice.bin names no Common-Controls dependency
 * and still opens theme data): IsThemeActive, IsAppThemed,
 * GetThemeAppProperties; OpenThemeData with and without a window for a
 * list of classes, GetThemeColor's answers through the handles; and what
 * GetThemeColor does with a NULL handle (its result, and whether it
 * touches the COLORREF); GetCurrentThemeName.
 *
 * cl /nologo /W3 theme1080.c uxtheme.lib user32.lib gdi32.lib
 * cl /nologo /W3 /DV6 /Fetheme1080m.exe theme1080.c uxtheme.lib user32.lib gdi32.lib
 * (the second with comctl32 6 in its manifest, for comparison) */
#ifdef V6
#pragma comment(linker, "\"/manifestdependency:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif
#include <windows.h>
#include <uxtheme.h>
#include <stdio.h>

static void colors(HTHEME theme, const char *how) {
    static const int asks[][3] = {{0, 0, 3802}, {0, 0, 3803}, {1, 1, 3802}, {1, 1, 3803}, {1, 1, 3801}, {3, 5, 3803}, {14, 1, 3803}, {0, 0, 3815}, {0, 0, 1622}};
    printf("  %s", how);
    for (int i = 0; i < (int)(sizeof asks / sizeof asks[0]); i++) {
        COLORREF c = 0x00ABCDEF;
        HRESULT hr = GetThemeColor(theme, asks[i][0], asks[i][1], asks[i][2], &c);
        printf(" %d/%d/%d=%08lX:%06lX", asks[i][0], asks[i][1], asks[i][2], (unsigned long)hr, (unsigned long)c);
    }
    printf("\n");
}

int main(void) {
#ifdef V6
    printf("with comctl32 6\n");
#else
    printf("without comctl32 6\n");
#endif
    printf("IsThemeActive %d IsAppThemed %d GetThemeAppProperties %lu\n", IsThemeActive(), IsAppThemed(), GetThemeAppProperties());
    HWND w = CreateWindowExW(0, L"STATIC", L"", WS_POPUP, 0, 0, 100, 100, NULL, NULL, NULL, NULL);
    const wchar_t *names[] = {L"Button", L"Edit", L"Toolbar", L"Rebar", L"Tab", L"Menu", L"ListView", L"Window", L"TreeView", L"Progress", L"Spin",
                              L"Scrollbar", L"Combobox", L"Header", L"Status", L"Explorer::Button", L"DarkMode_Explorer::Button", L"Explorer::TreeView",
                              L"Button;Edit", L"ItemsView", L"NoSuchClass"};
    for (int i = 0; i < (int)(sizeof names / sizeof names[0]); i++) {
        SetLastError(0xDEAD);
        HTHEME a = OpenThemeData(NULL, names[i]);
        DWORD ea = GetLastError();
        SetLastError(0xDEAD);
        HTHEME b = OpenThemeData(w, names[i]);
        DWORD eb = GetLastError();
        printf("%ls: null-window %s (%lu) window %s (%lu)\n", names[i], a ? "opened" : "NULL", ea, b ? "opened" : "NULL", eb);
        if (b)
            colors(b, "colours");
        if (a)
            CloseThemeData(a);
        if (b)
            CloseThemeData(b);
    }
    colors(NULL, "NULL handle");
    {
        WCHAR file[MAX_PATH] = L"-", color[64] = L"-", size[64] = L"-";
        HRESULT hr = GetCurrentThemeName(file, MAX_PATH, color, 64, size, 64);
        printf("GetCurrentThemeName %08lX %ls %ls %ls\n", (unsigned long)hr, file, color, size);
    }
    printf("GetWindowTheme %s\n", GetWindowTheme(w) ? "set" : "NULL");
    return 0;
}
