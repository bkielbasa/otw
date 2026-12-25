// What Windows knows about its locales by name and by identifier (#2298):
// every locale EnumSystemLocalesEx lists with the identifier
// LocaleNameToLCID gives it, the name LCIDToLocaleName gives that back,
// what ResolveLocaleName makes of it and the GetLocaleInfoEx values that
// say which locale it is (section `table`); every identifier below
// 0x100000 that LCIDToLocaleName has a name for, with its names' rows as in
// `table` (section `lcids`); and what
// the functions answer for a name or identifier that is no locale's, a
// neutral one, a small buffer and the default locales (section `edge`).
//
//   cl /nologo /W3 /MT locale2298.c
//   locale2298 table|lcids|edge
//
// Text is printed as UTF-8.
#include <windows.h>
#include <stdio.h>
#include <string.h>

#ifndef LOCALE_ALLOW_NEUTRAL_NAMES
#define LOCALE_ALLOW_NEUTRAL_NAMES 0x08000000
#endif

static const char *u8(const WCHAR *text) {
    static char buffers[8][1024];
    static int next;
    char *out = buffers[next++ & 7];
    int n;
    if (!text) return "(null)";
    n = WideCharToMultiByte(CP_UTF8, 0, text, -1, out, 1023, NULL, NULL);
    if (n <= 0) out[0] = 0;
    return out;
}

// One GetLocaleInfoEx value: the text, or `!ERROR`.
static void value(const WCHAR *name, LCTYPE type) {
    WCHAR text[512];
    SetLastError(0xDEAD);
    if (GetLocaleInfoEx(name, type, text, 512)) printf("\t%s", u8(text));
    else printf("\t!%lu", GetLastError());
}

static const LCTYPE TYPES[] = {
    0x6D,   // LOCALE_SPARENT
    0x71,   // LOCALE_INEUTRAL
    0x01,   // LOCALE_ILANGUAGE
    0x1004, // LOCALE_IDEFAULTANSICODEPAGE
    0x0B,   // LOCALE_IDEFAULTCODEPAGE
    0x59,   // LOCALE_SISO639LANGNAME
    0x5A,   // LOCALE_SISO3166CTRYNAME
    0x67,   // LOCALE_SISO639LANGNAME2
    0x68,   // LOCALE_SISO3166CTRYNAME2
    0x03,   // LOCALE_SABBREVLANGNAME
    0x07,   // LOCALE_SABBREVCTRYNAME
    0x05,   // LOCALE_ICOUNTRY
    0x5B,   // LOCALE_IGEOID
    0x15,   // LOCALE_SINTLSYMBOL
    0x14,   // LOCALE_SCURRENCY
    0x6E,   // LOCALE_SSORTLOCALE
    0x1001, // LOCALE_SENGLISHLANGUAGENAME
    0x1002, // LOCALE_SENGLISHCOUNTRYNAME
    0x04,   // LOCALE_SNATIVELANGUAGENAME
    0x08,   // LOCALE_SNATIVECOUNTRYNAME
    0x72,   // LOCALE_SENGLISHDISPLAYNAME
    0x73,   // LOCALE_SNATIVEDISPLAYNAME
    0x02,   // LOCALE_SLOCALIZEDDISPLAYNAME
    0x06,   // LOCALE_SLOCALIZEDCOUNTRYNAME
    0x0E,   // LOCALE_SDECIMAL
    0x0F,   // LOCALE_STHOUSAND
    0x0C,   // LOCALE_SLIST
    0x1D,   // LOCALE_SDATE
    0x1E,   // LOCALE_STIME
    0x1F,   // LOCALE_SSHORTDATE
    0x20,   // LOCALE_SLONGDATE
    0x1003, // LOCALE_STIMEFORMAT
    0x0D,   // LOCALE_IMEASURE
    0x100C, // LOCALE_IFIRSTDAYOFWEEK
};

static BOOL CALLBACK row(LPWSTR name, DWORD flags, LPARAM section) {
    WCHAR back[LOCALE_NAME_MAX_LENGTH], neutral[LOCALE_NAME_MAX_LENGTH], resolved[LOCALE_NAME_MAX_LENGTH];
    LCID lcid = LocaleNameToLCID(name, 0);
    LCID allowed = LocaleNameToLCID(name, LOCALE_ALLOW_NEUTRAL_NAMES);
    int i;
    back[0] = neutral[0] = resolved[0] = 0;
    LCIDToLocaleName(lcid, back, LOCALE_NAME_MAX_LENGTH, 0);
    LCIDToLocaleName(allowed, neutral, LOCALE_NAME_MAX_LENGTH, LOCALE_ALLOW_NEUTRAL_NAMES);
    ResolveLocaleName(name, resolved, LOCALE_NAME_MAX_LENGTH);
    printf("%s\t%s\t%lX\t%lX\t%lX\t%s\t%s\t%s\t%d", (const char *)section, u8(name), flags, lcid, allowed, u8(back),
           u8(neutral), u8(resolved), IsValidLocaleName(name));
    for (i = 0; i < (int)(sizeof TYPES / sizeof TYPES[0]); i++) value(name, TYPES[i]);
    printf("\n");
    return TRUE;
}

static void table(void) {
    int i;
    printf("# section\tname\tflags\tlcid\tlcid-neutral\tname-of-lcid\tname-of-neutral\tresolved\tvalid");
    for (i = 0; i < (int)(sizeof TYPES / sizeof TYPES[0]); i++) printf("\t%lX", TYPES[i]);
    printf("\n");
    EnumSystemLocalesEx(row, LOCALE_ALL, (LPARAM) "all", NULL);
    EnumSystemLocalesEx(row, LOCALE_ALTERNATE_SORTS, (LPARAM) "sort", NULL);
    row(L"", 0, (LPARAM) "invariant");
}

static void lcids(void) {
    LCID lcid;
    for (lcid = 0; lcid < 0x100000; lcid++) {
        WCHAR plain[LOCALE_NAME_MAX_LENGTH], neutral[LOCALE_NAME_MAX_LENGTH];
        int a = LCIDToLocaleName(lcid, plain, LOCALE_NAME_MAX_LENGTH, 0);
        int b = LCIDToLocaleName(lcid, neutral, LOCALE_NAME_MAX_LENGTH, LOCALE_ALLOW_NEUTRAL_NAMES);
        if (!a && !b) continue;
        printf("lcid\t%lX\t%s\t%s\t%d\t%d\n", lcid, a ? u8(plain) : "!", b ? u8(neutral) : "!", IsValidLocale(lcid, LCID_INSTALLED),
               IsValidLocale(lcid, LCID_SUPPORTED));
        // The names' own rows, as in `table` (a name EnumSystemLocalesEx
        // does not list has an identifier too: the pseudo-locales).
        if (a) row(plain, 0, (LPARAM) "id");
        if (b && (!a || wcscmp(plain, neutral))) row(neutral, 0, (LPARAM) "id");
    }
}

static void to_name(LCID lcid, int capacity, DWORD flags, int with_buffer) {
    WCHAR text[LOCALE_NAME_MAX_LENGTH + 1];
    int n;
    wcscpy(text, L"untouched");
    SetLastError(0xDEAD);
    n = LCIDToLocaleName(lcid, with_buffer ? text : NULL, capacity, flags);
    printf("edge LCIDToLocaleName %lX cap=%d flags=%lX buffer=%d: %d error %lu [%s]\n", lcid, capacity, flags, with_buffer, n,
           GetLastError(), u8(text));
}

static void to_lcid(const WCHAR *name, DWORD flags) {
    LCID lcid;
    SetLastError(0xDEAD);
    lcid = LocaleNameToLCID(name, flags);
    printf("edge LocaleNameToLCID [%s] flags=%lX: %lX error %lu\n", u8(name), flags, lcid, GetLastError());
}

static void resolve(const WCHAR *name, int capacity) {
    WCHAR text[LOCALE_NAME_MAX_LENGTH + 1];
    int n;
    wcscpy(text, L"untouched");
    SetLastError(0xDEAD);
    n = ResolveLocaleName(name, capacity < 0 ? NULL : text, capacity < 0 ? 0 : capacity);
    printf("edge ResolveLocaleName [%s] cap=%d: %d error %lu [%s]\n", u8(name), capacity, n, GetLastError(), u8(text));
}

static void valid_name(const WCHAR *name) {
    BOOL ok;
    SetLastError(0xDEAD);
    ok = IsValidLocaleName(name);
    printf("edge IsValidLocaleName [%s]: %d error %lu\n", u8(name), ok, GetLastError());
}

static void valid_lcid(LCID lcid, DWORD flags) {
    BOOL ok;
    SetLastError(0xDEAD);
    ok = IsValidLocale(lcid, flags);
    printf("edge IsValidLocale %lX flags=%lX: %d error %lu\n", lcid, flags, ok, GetLastError());
}

static void info_ex(const WCHAR *name, LCTYPE type) {
    WCHAR text[512];
    int n;
    wcscpy(text, L"untouched");
    SetLastError(0xDEAD);
    n = GetLocaleInfoEx(name, type, text, 512);
    if (type & LOCALE_RETURN_NUMBER) printf("edge GetLocaleInfoEx [%s] %lX: %d error %lu number %lX\n", u8(name), type, n, GetLastError(), n ? *(DWORD *)text : 0);
    else printf("edge GetLocaleInfoEx [%s] %lX: %d error %lu [%s]\n", u8(name), type, n, GetLastError(), u8(text));
}

static void info_w(LCID lcid, LCTYPE type) {
    WCHAR text[512];
    int n;
    wcscpy(text, L"untouched");
    SetLastError(0xDEAD);
    n = GetLocaleInfoW(lcid, type, text, 512);
    if (type & LOCALE_RETURN_NUMBER) printf("edge GetLocaleInfoW %lX %lX: %d error %lu number %lX\n", lcid, type, n, GetLastError(), n ? *(DWORD *)text : 0);
    else printf("edge GetLocaleInfoW %lX %lX: %d error %lu [%s]\n", lcid, type, n, GetLastError(), u8(text));
}

typedef struct {
    USHORT Length, MaximumLength;
    WCHAR *Buffer;
} USTR;
typedef LONG(NTAPI *RtlLcidToLocaleName_t)(LCID, USTR *, ULONG, BOOLEAN);
typedef LONG(NTAPI *RtlLocaleNameToLcid_t)(const WCHAR *, LCID *, ULONG);

static void rtl_to_name(RtlLcidToLocaleName_t f, LCID lcid, ULONG flags) {
    WCHAR text[LOCALE_NAME_MAX_LENGTH + 1];
    USTR s;
    LONG status;
    wcscpy(text, L"untouched");
    s.Length = 0;
    s.MaximumLength = sizeof text;
    s.Buffer = text;
    status = f(lcid, &s, flags, FALSE);
    printf("edge RtlLcidToLocaleName %lX flags=%lX: %08lX %u [%s]\n", lcid, flags, status, s.Length, u8(text));
}

static void rtl_to_lcid(RtlLocaleNameToLcid_t f, const WCHAR *name, ULONG flags) {
    LCID lcid = 0xDEAD;
    LONG status = f(name, &lcid, flags);
    printf("edge RtlLocaleNameToLcid [%s] flags=%lX: %08lX %lX\n", u8(name), flags, status, lcid);
}

static void edge(void) {
    static const LCID IDS[] = {0, 0x400, 0x800, 0x7F, 0x1000, 0xC00, 0x1400, 0x2000, 0x409, 0x415, 0x15, 0x09, 0x12345, 0x10407,
                               0x20409, 0x809, 0x7C04, 0x04, 0x1A, 0x7C1A, 0x501, 0x40A, 0xC0A, 0x10000, 0x7FF, 0x3C09};
    static const WCHAR *NAMES[] = {NULL, L"", L"en-US", L"EN-us", L"pl", L"PL", L"pl-PL", L"xx-YY", L"xx", L"pl-XX", L"en-PL",
                                   L"zh-CN", L"zh-Hans", L"zh-Hans-CN", L"zh", L"sr", L"sr-Latn", L"de-DE_phoneb", L"de-DE_PHONEB",
                                   L"x-foo", L"!x-sys-default-locale", L"pl_PL", L"pl-PL-x-foo", L"en-US-posix", L"pl-", L" pl-PL",
                                   L"en-001", L"es-419", L"qps-ploc", L"no", L"nb", L"iw", L"he", L"und", L"root", L"C",
                                   L"en-Latn-US", L"pl-Latn-PL", L"e", L"english", L"plk"};
    WCHAR text[LOCALE_NAME_MAX_LENGTH + 1];
    HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
    RtlLcidToLocaleName_t rtl_name = (RtlLcidToLocaleName_t)GetProcAddress(ntdll, "RtlLcidToLocaleName");
    RtlLocaleNameToLcid_t rtl_lcid = (RtlLocaleNameToLcid_t)GetProcAddress(ntdll, "RtlLocaleNameToLcid");
    int i, n;

    printf("edge defaults: user %lX system %lX thread %lX ui %X\n", GetUserDefaultLCID(), GetSystemDefaultLCID(), GetThreadLocale(),
           GetUserDefaultUILanguage());
    for (i = 0; i < (int)(sizeof IDS / sizeof IDS[0]); i++) {
        to_name(IDS[i], LOCALE_NAME_MAX_LENGTH, 0, 1);
        to_name(IDS[i], LOCALE_NAME_MAX_LENGTH, LOCALE_ALLOW_NEUTRAL_NAMES, 1);
        valid_lcid(IDS[i], LCID_INSTALLED);
        valid_lcid(IDS[i], LCID_SUPPORTED);
        info_w(IDS[i], LOCALE_SNAME);
        info_w(IDS[i], LOCALE_ILANGUAGE | LOCALE_RETURN_NUMBER);
        if (rtl_name) {
            rtl_to_name(rtl_name, IDS[i], 0);
            rtl_to_name(rtl_name, IDS[i], 2);
        }
    }
    to_name(0x415, 0, 0, 1);
    to_name(0x415, 0, 0, 0);
    to_name(0x415, 10, 0, 0);
    to_name(0x415, 5, 0, 1);
    to_name(0x415, 6, 0, 1);
    to_name(0x415, -1, 0, 1);
    to_name(0x415, LOCALE_NAME_MAX_LENGTH, 1, 1);
    to_name(0x415, LOCALE_NAME_MAX_LENGTH, 0x80000000, 1);
    to_name(0x12345, 0, 0, 0);
    valid_lcid(0x415, 0);
    valid_lcid(0x415, 3);
    valid_lcid(0x415, 4);

    for (i = 0; i < (int)(sizeof NAMES / sizeof NAMES[0]); i++) {
        to_lcid(NAMES[i], 0);
        to_lcid(NAMES[i], LOCALE_ALLOW_NEUTRAL_NAMES);
        resolve(NAMES[i], LOCALE_NAME_MAX_LENGTH);
        valid_name(NAMES[i]);
        info_ex(NAMES[i], LOCALE_SNAME);
        info_ex(NAMES[i], LOCALE_SPARENT);
        info_ex(NAMES[i], LOCALE_ILANGUAGE | LOCALE_RETURN_NUMBER);
        if (rtl_lcid && NAMES[i]) {
            rtl_to_lcid(rtl_lcid, NAMES[i], 0);
            rtl_to_lcid(rtl_lcid, NAMES[i], 2);
        }
    }
    to_lcid(L"pl-PL", 1);
    to_lcid(L"pl-PL", 0x80000000);
    resolve(L"pl", -1);
    resolve(L"pl", 0);
    resolve(L"pl", 5);
    resolve(L"pl", 6);
    resolve(L"xx-YY", -1);
    info_ex(L"pl-PL", LOCALE_SNAME | LOCALE_RETURN_NUMBER);
    info_ex(L"pl-PL", 0x7FFF);
    info_ex(L"pl", LOCALE_INEUTRAL | LOCALE_RETURN_NUMBER);
    info_ex(L"pl-PL", LOCALE_IDEFAULTANSICODEPAGE | LOCALE_RETURN_NUMBER);

    wcscpy(text, L"untouched");
    SetLastError(0xDEAD);
    n = GetUserDefaultLocaleName(text, LOCALE_NAME_MAX_LENGTH);
    printf("edge GetUserDefaultLocaleName: %d error %lu [%s]\n", n, GetLastError(), u8(text));
    wcscpy(text, L"untouched");
    SetLastError(0xDEAD);
    n = GetUserDefaultLocaleName(text, 5);
    printf("edge GetUserDefaultLocaleName cap=5: %d error %lu [%s]\n", n, GetLastError(), u8(text));
    SetLastError(0xDEAD);
    n = GetUserDefaultLocaleName(NULL, 0);
    printf("edge GetUserDefaultLocaleName null: %d error %lu\n", n, GetLastError());
    wcscpy(text, L"untouched");
    SetLastError(0xDEAD);
    n = GetSystemDefaultLocaleName(text, LOCALE_NAME_MAX_LENGTH);
    printf("edge GetSystemDefaultLocaleName: %d error %lu [%s]\n", n, GetLastError(), u8(text));
    wcscpy(text, L"untouched");
    SetLastError(0xDEAD);
    n = GetSystemDefaultLocaleName(text, 5);
    printf("edge GetSystemDefaultLocaleName cap=5: %d error %lu [%s]\n", n, GetLastError(), u8(text));
}

int wmain(int argc, WCHAR **argv) {
    const WCHAR *section = argc > 1 ? argv[1] : L"";
    if (!wcscmp(section, L"table")) table();
    else if (!wcscmp(section, L"lcids")) lcids();
    else if (!wcscmp(section, L"edge")) edge();
    else {
        printf("usage: locale2298 table|lcids|edge\n");
        return 2;
    }
    fflush(stdout);
    return 0;
}
