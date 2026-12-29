/* LOCALE_ICONSTRUCTEDLOCALE (0x7d, #2890): what GetLocaleInfoEx and
 * GetLocaleInfoW answer for it, by name and by identifier. wxWidgets asks
 * it before it takes a locale. cl /nologo /W3 /MT constructed2890.c */
#include <windows.h>
#include <stdio.h>

#define CONSTRUCTED 0x7d

static void show(const char *what, const char *label, int ret, DWORD value, DWORD error) {
    printf("%s %s ret=%d value=%lu error=%lu\n", what, label, ret, value, ret ? 0 : error);
}

int main(void) {
    static const struct { const char *label; const wchar_t *name; } names[] = {
        {"null", NULL}, {"empty", L""}, {"en", L"en"}, {"en-US", L"en-US"}, {"pl", L"pl"},
        {"pl-PL", L"pl-PL"}, {"xx-YY", L"xx-YY"}, {"en-PL", L"en-PL"}, {"pl-XX", L"pl-XX"},
        {"x-foo", L"x-foo"}, {"qps-ploc", L"qps-ploc"}, {"root", L"root"},
    };
    static const DWORD lcids[] = {0x0409, 0x0415, 0x0009, 0x007f, 0x0400, 0x1000, 0x1234};
    char label[32];
    size_t i;
    for (i = 0; i < sizeof names / sizeof names[0]; i++) {
        DWORD value = 0xdead;
        wchar_t text[16] = L"?";
        int ret;
        SetLastError(0);
        ret = GetLocaleInfoEx(names[i].name, CONSTRUCTED | LOCALE_RETURN_NUMBER, (LPWSTR)&value, 2);
        show("number", names[i].label, ret, value, GetLastError());
        SetLastError(0);
        ret = GetLocaleInfoEx(names[i].name, CONSTRUCTED, text, 16);
        show("text", names[i].label, ret, ret ? (DWORD)_wtoi(text) : 0xdead, GetLastError());
    }
    for (i = 0; i < sizeof lcids / sizeof lcids[0]; i++) {
        DWORD value = 0xdead;
        int ret;
        SetLastError(0);
        ret = GetLocaleInfoW(lcids[i], CONSTRUCTED | LOCALE_RETURN_NUMBER, (LPWSTR)&value, 2);
        sprintf(label, "%04lx", lcids[i]);
        show("lcid", label, ret, value, GetLastError());
    }
    return 0;
}
