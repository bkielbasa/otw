/* fontreg2803: how Windows names its own fonts in the registry (#2803).
 *
 * Qt's FreeType font database finds a font's file through
 * HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts: it takes
 * " (TrueType)" off each value's name, splits the rest at "&", and looks
 * for a face's full name (ENUMLOGFONTEX.elfFullName), else its family.
 *
 * Prints every value of the key ("value TYPE "NAME" = "DATA" there|gone",
 * whether the bare file name is a file of the fonts folder), then, for
 * each TrueType style EnumFontFamiliesEx gives at DEFAULT_CHARSET, the
 * value found that way ("face "FAMILY" "FULL": by full|family|none
 * "NAME" part N"). Built for x64 and x86: the 32-bit view of the key.
 *
 * cl /nologo /W3 fontreg2803.c user32.lib gdi32.lib advapi32.lib
 */
#define UNICODE
#define _UNICODE
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

#define MOST 4096

static WCHAR names[MOST][512];
static int count;
static WCHAR families[MOST][32];
static int family_count;
static WCHAR seen[MOST][64];
static int seen_count;

/* The value one of whose names (between "&"s) is `wanted`, and which. */
static int find(const WCHAR *wanted, int *part)
{
    int i;
    for (i = 0; i < count; i++) {
        WCHAR text[512], *at, *next, *end;
        wcscpy_s(text, 512, names[i]);
        at = wcsstr(text, L"(TrueType)");
        if (at)
            *at = 0;
        *part = 0;
        for (at = text; at; at = next, ++*part) {
            next = wcschr(at, L'&');
            if (next)
                *next++ = 0;
            while (*at == L' ')
                at++;
            for (end = at + wcslen(at); end > at && end[-1] == L' ';)
                *--end = 0;
            if (!wcscmp(at, wanted))
                return i;
        }
    }
    return -1;
}

static int CALLBACK family(const LOGFONTW *lf, const TEXTMETRICW *tm, DWORD type, LPARAM lparam)
{
    int i;
    if (!(type & TRUETYPE_FONTTYPE) || lf->lfFaceName[0] == L'@')
        return 1;
    for (i = 0; i < family_count; i++)
        if (!wcscmp(families[i], lf->lfFaceName))
            return 1;
    if (family_count < MOST)
        wcscpy_s(families[family_count++], 32, lf->lfFaceName);
    return 1;
}

static int CALLBACK style(const LOGFONTW *lf, const TEXTMETRICW *tm, DWORD type, LPARAM lparam)
{
    const WCHAR *full = ((const ENUMLOGFONTEXW *)lf)->elfFullName;
    int i, at, part;
    const char *by = "full";
    for (i = 0; i < seen_count; i++)
        if (!wcscmp(seen[i], full))
            return 1;
    if (seen_count < MOST)
        wcscpy_s(seen[seen_count++], 64, full);
    at = find(full, &part);
    if (at < 0) {
        by = "family";
        at = find(lf->lfFaceName, &part);
    }
    if (at < 0)
        printf("face \"%ls\" \"%ls\": by none\n", lf->lfFaceName, full);
    else
        printf("face \"%ls\" \"%ls\": by %s \"%ls\" part %d\n", lf->lfFaceName, full, by, names[at], part);
    return 1;
}

int main(void)
{
    HKEY key;
    LOGFONTW lf;
    HDC dc;
    DWORD i;
    WCHAR folder[MAX_PATH];
    LONG error = RegOpenKeyExW(HKEY_LOCAL_MACHINE, L"SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Fonts", 0, KEY_READ, &key);
    SetConsoleOutputCP(CP_UTF8);
    printf("%d-bit, open %ld\n", (int)sizeof(void *) * 8, error);
    if (error)
        return 1;
    GetWindowsDirectoryW(folder, MAX_PATH);
    for (i = 0; i < MOST; i++) {
        WCHAR data[512] = L"", path[1024];
        DWORD chars = 512, bytes = sizeof data - sizeof(WCHAR), type;
        if (RegEnumValueW(key, i, names[i], &chars, NULL, &type, (BYTE *)data, &bytes))
            break;
        count++;
        swprintf_s(path, 1024, L"%ls\\Fonts\\%ls", folder, data);
        printf("value %lu \"%ls\" = \"%ls\" %s\n", type, names[i], data, GetFileAttributesW(path) != INVALID_FILE_ATTRIBUTES ? "there" : "gone");
    }
    dc = GetDC(NULL);
    memset(&lf, 0, sizeof lf);
    lf.lfCharSet = DEFAULT_CHARSET;
    EnumFontFamiliesExW(dc, &lf, family, 0, 0);
    for (i = 0; i < (DWORD)family_count; i++) {
        wcscpy_s(lf.lfFaceName, 32, families[i]);
        EnumFontFamiliesExW(dc, &lf, style, 0, 0);
    }
    ReleaseDC(NULL, dc);
    printf("%d values, %d families, %d faces\n", count, family_count, seen_count);
    return 0;
}
