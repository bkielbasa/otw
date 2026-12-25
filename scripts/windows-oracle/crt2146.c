/* What the UCRT (ucrtbase.dll, /MD) and ADVAPI32 answer for the calls
 * GIMP 3 makes that OTW lacked (#2146):
 *
 * - isw-C / isw-user: iswctype(c, mask) for each class bit alone (_UPPER
 *   1, _LOWER 2, _DIGIT 4, _SPACE 8, _PUNCT 0x10, _CONTROL 0x20, _BLANK
 *   0x40, _HEX 0x80, _ALPHA 0x100) OR-ed into one class per character,
 *   for chosen characters, in the "C" locale and after
 *   setlocale(LC_ALL, ""); then the answer for mixed masks and mask 0.
 * - iswrun: the whole BMP's classes in the "C" locale as runs
 *   (`FIRST-LAST CLASS`), for comparing; not kept whole.
 * - dupenv: _dupenv_s of a set, an empty, a missing variable, NULL
 *   arguments.
 * - drive / getcwd: _getdrive, _getcwd with a buffer, too small a
 *   buffer, NULL and a size, NULL and 0, after _chdir.
 * - mbr: mbrtowc and wcrtomb in the "C" locale and in ".UTF-8": the
 *   answers, what is written, errno, and sequences cut short.
 * - wfopen_s: a file opened, a missing one, NULL arguments.
 * - chmod: _chmod of a file to read-only and back, a missing one.
 * - mui: RegLoadMUIStringW of a plain REG_SZ value, a REG_EXPAND_SZ, a
 *   DWORD, a missing value, too small a buffer, with and without
 *   REG_MUI_STRING_TRUNCATE; then "@FILE,-101" strings naming this
 *   program, whose string 101 `crt2146.rc` makes: whole, cut, a missing
 *   id, an id without its minus, a comment, a relative file with and
 *   without a folder, %VARIABLES% in REG_EXPAND_SZ and REG_SZ, no comma,
 *   and RegLoadMUIStringA.
 *
 * rc /nologo crt2146.rc
 * cl /nologo /W3 /MD crt2146.c crt2146.res advapi32.lib
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <direct.h>
#include <errno.h>
#include <io.h>
#include <locale.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <wchar.h>
#include <wctype.h>

#ifndef REG_MUI_STRING_TRUNCATE
#define REG_MUI_STRING_TRUNCATE 1
#endif

static const unsigned short bits[] = {1, 2, 4, 8, 0x10, 0x20, 0x40, 0x80, 0x100};

static unsigned class_of(wint_t c) {
    unsigned class = 0, i;
    for (i = 0; i < sizeof bits / sizeof bits[0]; i++)
        if (iswctype(c, bits[i]))
            class |= bits[i];
    return class;
}

static const wint_t chosen[] = {
    0x00, 0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x1F, 0x20, 0x21, 0x2F, 0x30, 0x39, 0x3A, 0x40, 0x41, 0x46,
    0x47, 0x5A, 0x5B, 0x5F, 0x60, 0x61, 0x66, 0x67, 0x7A, 0x7E, 0x7F, 0x80, 0x85, 0x9F, 0xA0, 0xA1, 0xAA,
    0xAD, 0xB2, 0xB5, 0xBA, 0xBC, 0xC0, 0xD7, 0xDF, 0xE9, 0xF7, 0xFF, 0x100, 0x101, 0x130, 0x131, 0x17F,
    0x1C5, 0x2B0, 0x300, 0x370, 0x391, 0x3B1, 0x3C2, 0x400, 0x430, 0x5D0, 0x627, 0x660, 0x669, 0x6F0,
    0x966, 0xE01, 0xE50, 0x1680, 0x2000, 0x2007, 0x200A, 0x200B, 0x2028, 0x2029, 0x202F, 0x205F, 0x2160,
    0x2170, 0x24B6, 0x24D0, 0x3000, 0x3005, 0x3041, 0x4E00, 0xAC00, 0xD800, 0xDC00, 0xE000, 0xF900,
    0xFEFF, 0xFF10, 0xFF21, 0xFF41, 0xFFFD, 0xFFFE, 0xFFFF,
};

static void isw(const char *tag) {
    size_t i;
    for (i = 0; i < sizeof chosen / sizeof chosen[0]; i++)
        printf("isw-%s %04X %03X\n", tag, (unsigned)chosen[i], class_of(chosen[i]));
    printf("isw-%s mixed A:0x103=%d 5:0x103=%d space:0x48=%d tab:0x40=%d A:0=%d e9:0x8000=%d\n", tag,
           iswctype(L'A', 0x103), iswctype(L'5', 0x103), iswctype(L' ', 0x48), iswctype(L'\t', 0x40),
           iswctype(L'A', 0), iswctype(0xE9, 0x8000));
}

static void iswrun(void) {
    unsigned c, start = 0, last = class_of(0);
    for (c = 1; c <= 0x10000; c++) {
        unsigned now = c < 0x10000 ? class_of((wint_t)c) : 0xFFFFFFFF;
        if (now != last) {
            printf("iswrun %04X-%04X %03X\n", start, c - 1, last);
            start = c;
            last = now;
        }
    }
}

static void dupenv(void) {
    char *value = (char *)1;
    size_t length = 77;
    errno_t e;
    wchar_t *wvalue = (wchar_t *)1;
    _putenv("OTW2146=hello there");
    _putenv("OTW2146E=");
    e = _dupenv_s(&value, &length, "OTW2146");
    printf("dupenv set ret=%d len=%u value=%s\n", e, (unsigned)length, value ? value : "(null)");
    free(value);
    value = (char *)1;
    length = 77;
    e = _dupenv_s(&value, &length, "otw2146");
    printf("dupenv lowercase ret=%d len=%u value=%s\n", e, (unsigned)length, value && value != (char *)1 ? value : value ? "(untouched)" : "(null)");
    free(value == (char *)1 ? NULL : value);
    value = (char *)1;
    length = 77;
    e = _dupenv_s(&value, &length, "OTW2146E");
    printf("dupenv empty ret=%d len=%u value=%s\n", e, (unsigned)length, value == (char *)1 ? "(untouched)" : value ? "(set)" : "(null)");
    value = (char *)1;
    length = 77;
    e = _dupenv_s(&value, &length, "OTW2146_MISSING");
    printf("dupenv missing ret=%d len=%u value=%s\n", e, (unsigned)length, value == (char *)1 ? "(untouched)" : value ? "(set)" : "(null)");
    value = (char *)1;
    e = _dupenv_s(&value, NULL, "OTW2146");
    printf("dupenv nolength ret=%d value=%s\n", e, value == (char *)1 ? "(untouched)" : value ? value : "(null)");
    errno = 0;
    e = _dupenv_s(NULL, &length, "OTW2146");
    printf("dupenv nobuffer ret=%d errno=%d\n", e, errno);
    value = (char *)1;
    length = 77;
    errno = 0;
    e = _dupenv_s(&value, &length, NULL);
    printf("dupenv noname ret=%d errno=%d len=%u value=%s\n", e, errno, (unsigned)length, value == (char *)1 ? "(untouched)" : value ? "(set)" : "(null)");
    length = 77;
    e = _wdupenv_s(&wvalue, &length, L"OTW2146");
    printf("wdupenv set ret=%d len=%u value=%ls\n", e, (unsigned)length, wvalue ? wvalue : L"(null)");
    free(wvalue);
}

static void cwd(void) {
    char buffer[300], start[300], *got;
    int drive = _getdrive();
    _getcwd(start, sizeof start);
    printf("drive start=%d\n", drive);
    _chdir("C:\\Windows");
    printf("drive after-chdir-c=%d\n", _getdrive());
    memset(buffer, '#', sizeof buffer);
    got = _getcwd(buffer, sizeof buffer);
    printf("getcwd buffer same=%d text=%s\n", got == buffer, got ? got : "(null)");
    memset(buffer, '#', sizeof buffer);
    errno = 0;
    got = _getcwd(buffer, 5);
    printf("getcwd small ret=%s errno=%d buffer0=%02X\n", got ? "set" : "null", errno, (unsigned char)buffer[0]);
    memset(buffer, '#', sizeof buffer);
    errno = 0;
    got = _getcwd(buffer, 11);
    printf("getcwd exact11 ret=%s errno=%d\n", got ? got : "null", errno);
    got = _getcwd(buffer, 10);
    printf("getcwd exact10 ret=%s errno=%d\n", got ? got : "null", errno);
    got = _getcwd(NULL, 0);
    printf("getcwd null0 text=%s size=%u\n", got ? got : "(null)", got ? (unsigned)_msize(got) : 0);
    free(got);
    got = _getcwd(NULL, 100);
    printf("getcwd null100 text=%s size=%u\n", got ? got : "(null)", got ? (unsigned)_msize(got) : 0);
    free(got);
    errno = 0;
    got = _getcwd(NULL, 3);
    printf("getcwd null3 ret=%s errno=%d\n", got ? got : "null", errno);
    free(got);
    errno = 0;
    got = _getcwd(buffer, 0);
    printf("getcwd buffer0 ret=%s errno=%d\n", got ? got : "null", errno);
    _chdir("C:\\");
    got = _getcwd(buffer, sizeof buffer);
    printf("getcwd root text=%s drive=%d\n", got ? got : "(null)", _getdrive());
    _chdir(start);
}

static void show_bytes(const char *bytes, int count) {
    int i;
    for (i = 0; i < count; i++)
        printf("%02X", (unsigned char)bytes[i]);
}

static void mbr(const char *tag) {
    static const char *inputs[] = {"A", "\xE9", "\xC3\xA9", "\xE2\x82\xAC", "\xF0\x9F\x98\x80", "\x80", "\xC3", "\xE2\x82", "\xFF", ""};
    size_t i;
    for (i = 0; i < sizeof inputs / sizeof inputs[0]; i++) {
        mbstate_t state;
        wchar_t out = 0x1234;
        size_t n = strlen(inputs[i]) ? strlen(inputs[i]) : 1, ret;
        memset(&state, 0, sizeof state);
        errno = 0;
        ret = mbrtowc(&out, inputs[i], n, &state);
        printf("mbr-%s mbrtowc ", tag);
        show_bytes(inputs[i], (int)n);
        printf(" n=%u ret=%d out=%04X errno=%d sinit=%d\n", (unsigned)n, (int)ret, (unsigned)out, errno, mbsinit(&state));
    }
    {
        mbstate_t state;
        wchar_t out = 0x1234;
        size_t a, b;
        memset(&state, 0, sizeof state);
        a = mbrtowc(&out, "\xC3", 1, &state);
        b = mbrtowc(&out, "\xA9", 1, &state);
        printf("mbr-%s split C3|A9 first=%d second=%d out=%04X\n", tag, (int)a, (int)b, (unsigned)out);
        memset(&state, 0, sizeof state);
        out = 0x1234;
        a = mbrtowc(&out, "\xE2\x82", 2, &state);
        b = mbrtowc(&out, "\xAC", 1, &state);
        printf("mbr-%s split E282|AC first=%d second=%d out=%04X\n", tag, (int)a, (int)b, (unsigned)out);
        memset(&state, 0, sizeof state);
        a = mbrtowc(NULL, "A", 1, &state);
        b = mbrtowc(&out, NULL, 5, &state);
        printf("mbr-%s nulls dst=%d src=%d\n", tag, (int)a, (int)b);
        out = 0x1234;
        a = mbrtowc(&out, "AB", 0, &state);
        printf("mbr-%s zero-n ret=%d out=%04X\n", tag, (int)a, (unsigned)out);
        out = 0x1234;
        a = mbrtowc(&out, "AB", 2, NULL);
        printf("mbr-%s nostate ret=%d out=%04X\n", tag, (int)a, (unsigned)out);
    }
    {
        static const wchar_t wide[] = {L'A', 0xE9, 0x20AC, 0x100, 0xD83D, 0};
        size_t i;
        for (i = 0; i < sizeof wide / sizeof wide[0]; i++) {
            mbstate_t state;
            char out[8];
            size_t ret;
            memset(&state, 0, sizeof state);
            memset(out, '#', sizeof out);
            errno = 0;
            ret = wcrtomb(out, wide[i], &state);
            printf("mbr-%s wcrtomb %04X ret=%d out=", tag, (unsigned)wide[i], (int)ret);
            show_bytes(out, 5);
            printf(" errno=%d\n", errno);
        }
        {
            mbstate_t state;
            size_t ret;
            memset(&state, 0, sizeof state);
            ret = wcrtomb(NULL, L'A', &state);
            printf("mbr-%s wcrtomb nulldst ret=%d\n", tag, (int)ret);
        }
    }
}

static void wfopen(void) {
    FILE *file = (FILE *)1;
    errno_t e;
    e = _wfopen_s(&file, L"otw2146.txt", L"w");
    printf("wfopen_s create ret=%d file=%s\n", e, file == (FILE *)1 ? "untouched" : file ? "set" : "null");
    if (file && file != (FILE *)1) {
        fputs("x", file);
        fclose(file);
    }
    file = (FILE *)1;
    e = _wfopen_s(&file, L"otw2146-missing.txt", L"r");
    printf("wfopen_s missing ret=%d file=%s errno=%d\n", e, file == (FILE *)1 ? "untouched" : file ? "set" : "null", errno);
    file = (FILE *)1;
    errno = 0;
    e = _wfopen_s(&file, NULL, L"r");
    printf("wfopen_s noname ret=%d file=%s errno=%d\n", e, file == (FILE *)1 ? "untouched" : file ? "set" : "null", errno);
    file = (FILE *)1;
    errno = 0;
    e = _wfopen_s(&file, L"otw2146.txt", L"q");
    printf("wfopen_s badmode ret=%d file=%s errno=%d\n", e, file == (FILE *)1 ? "untouched" : file ? "set" : "null", errno);
    errno = 0;
    e = _wfopen_s(NULL, L"otw2146.txt", L"r");
    printf("wfopen_s nofile ret=%d errno=%d\n", e, errno);
}

static void chmod_round(void) {
    int ret;
    errno = 0;
    ret = _chmod("otw2146.txt", _S_IREAD);
    printf("chmod read ret=%d errno=%d attrs=%08lX\n", ret, errno, GetFileAttributesA("otw2146.txt"));
    ret = _chmod("otw2146.txt", _S_IREAD | _S_IWRITE);
    printf("chmod readwrite ret=%d attrs=%08lX\n", ret, GetFileAttributesA("otw2146.txt"));
    ret = _chmod("otw2146.txt", 0);
    printf("chmod zero ret=%d attrs=%08lX\n", ret, GetFileAttributesA("otw2146.txt"));
    _chmod("otw2146.txt", _S_IWRITE);
    errno = 0;
    ret = _chmod("otw2146-missing.txt", _S_IREAD);
    printf("chmod missing ret=%d errno=%d doserrno=%lu\n", ret, errno, _doserrno);
    _mkdir("otw2146dir");
    ret = _chmod("otw2146dir", _S_IREAD);
    printf("chmod dir ret=%d attrs=%08lX\n", ret, GetFileAttributesA("otw2146dir"));
    _chmod("otw2146dir", _S_IWRITE);
    _rmdir("otw2146dir");
    remove("otw2146.txt");
}

static void mui_at(HKEY key, const wchar_t *name, DWORD size, DWORD flags, int with_used, const wchar_t *directory) {
    wchar_t buffer[64];
    DWORD used = 0xDEAD;
    LSTATUS status;
    wmemset(buffer, L'#', 64);
    status = RegLoadMUIStringW(key, name, size ? buffer : NULL, size, with_used ? &used : NULL, flags, directory);
    printf("mui %ls size=%lu flags=%lu used-ptr=%d dir=%d ret=%ld used=%lu text=", name ? name : L"(null)", size, flags, with_used, directory != NULL, status, used);
    {
        int i;
        for (i = 0; i < 20; i++)
            printf("%c", buffer[i] >= 32 && buffer[i] < 127 ? (char)buffer[i] : '.');
    }
    printf("\n");
}

static void mui_one(HKEY key, const wchar_t *name, DWORD size, DWORD flags) {
    mui_at(key, name, size, flags, 1, NULL);
}

/* "@FILE,-101": the string crt2146.rc puts in this program. */
static void mui_own(HKEY key) {
    wchar_t path[MAX_PATH], folder[MAX_PATH], text[MAX_PATH + 40], *slash;
    DWORD bytes;
    GetModuleFileNameW(NULL, path, MAX_PATH);
    wcscpy(folder, path);
    slash = wcsrchr(folder, L'\\');
    *slash = 0;
    SetEnvironmentVariableW(L"OTW2146DIR", folder);
#define SET(NAME, KIND, ...) \
    swprintf(text, MAX_PATH + 40, __VA_ARGS__); \
    bytes = (DWORD)(wcslen(text) + 1) * 2; \
    RegSetValueExW(key, NAME, 0, KIND, (const BYTE *)text, bytes)
    SET(L"own", REG_SZ, L"@%ls,-101", path);
    SET(L"ownplus", REG_SZ, L"@%ls,101", path);
    SET(L"ownmissing", REG_SZ, L"@%ls,-999", path);
    SET(L"owncomment", REG_SZ, L"@%ls,-101;a comment", path);
    SET(L"ownrelative", REG_SZ, L"@crt2146.exe,-101");
    SET(L"ownexpand", REG_EXPAND_SZ, L"@%%OTW2146DIR%%\\crt2146.exe,-101");
    SET(L"ownexpandsz", REG_SZ, L"@%%OTW2146DIR%%\\crt2146.exe,-101");
    SET(L"ownnocomma", REG_SZ, L"@%ls", path);
#undef SET
    /* "Probe text 2146" is 15 characters: 32 bytes with its terminator. */
    mui_one(key, L"own", 128, 0);
    mui_one(key, L"own", 32, 0);
    mui_one(key, L"own", 30, 0);
    mui_one(key, L"own", 8, 0);
    mui_one(key, L"own", 0, 0);
    mui_at(key, L"own", 8, 1, 0, NULL);
    mui_at(key, L"own", 128, 1, 0, NULL);
    mui_at(key, L"own", 128, 0, 0, NULL);
    mui_at(key, L"own", 8, 0, 0, NULL);
    mui_one(key, L"ownplus", 128, 0);
    mui_one(key, L"ownmissing", 128, 0);
    mui_one(key, L"owncomment", 128, 0);
    mui_one(key, L"ownrelative", 128, 0);
    mui_at(key, L"ownrelative", 128, 0, 1, folder);
    mui_one(key, L"ownexpand", 128, 0);
    mui_one(key, L"ownexpandsz", 128, 0);
    mui_one(key, L"ownnocomma", 128, 0);
    {
        char narrow[64];
        DWORD used = 0xDEAD;
        LSTATUS status = RegLoadMUIStringA(key, "own", narrow, sizeof narrow, &used, 0, NULL);
        printf("muiA own ret=%ld used=%lu\n", status, used);
    }
}

static void mui(void) {
    HKEY key;
    DWORD number = 5;
    if (RegCreateKeyExW(HKEY_CURRENT_USER, L"Software\\otw2146", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &key, NULL)) {
        printf("mui no key\n");
        return;
    }
    RegSetValueExW(key, L"plain", 0, REG_SZ, (const BYTE *)L"Hello", 12);
    RegSetValueExW(key, L"expand", 0, REG_EXPAND_SZ, (const BYTE *)L"%OS%x", 12);
    RegSetValueExW(key, L"number", 0, REG_DWORD, (const BYTE *)&number, 4);
    RegSetValueExW(key, L"at", 0, REG_SZ, (const BYTE *)L"@nosuch2146.dll,-5", 38);
    RegSetValueExW(key, L"multi", 0, REG_MULTI_SZ, (const BYTE *)L"ab\0cd\0", 14);
    RegSetValueExW(key, NULL, 0, REG_SZ, (const BYTE *)L"Default", 16);
    mui_one(key, L"plain", 64 * 2, 0);
    mui_one(key, L"plain", 6, 0);
    mui_one(key, L"plain", 6, REG_MUI_STRING_TRUNCATE);
    mui_one(key, L"plain", 0, 0);
    mui_one(key, L"plain", 12, 0);
    mui_one(key, L"plain", 10, 0);
    mui_one(key, L"plain", 7, 0);
    mui_one(key, L"expand", 64 * 2, 0);
    mui_one(key, L"number", 64 * 2, 0);
    mui_one(key, L"at", 64 * 2, 0);
    mui_one(key, L"multi", 64 * 2, 0);
    mui_one(key, L"missing", 64 * 2, 0);
    mui_one(key, NULL, 64 * 2, 0);
    mui_one(key, L"plain", 64 * 2, 2);
    mui_own(key);
    RegCloseKey(key);
    RegDeleteKeyW(HKEY_CURRENT_USER, L"Software\\otw2146");
}

/* A NULL argument calls the invalid parameter handler, which ends the
 * process by default: this one returns, so the call answers. */
static void ignore(const wchar_t *e, const wchar_t *f, const wchar_t *file, unsigned line, uintptr_t r) {
    (void)e, (void)f, (void)file, (void)line, (void)r;
}

int main(int argc, char **argv) {
    _set_invalid_parameter_handler(ignore);
    setvbuf(stdout, NULL, _IONBF, 0);
    if (argc > 1 && !strcmp(argv[1], "runs")) {
        iswrun();
        return 0;
    }
    printf("ptr %u\n", (unsigned)sizeof(void *));
    isw("C");
    mbr("C");
    dupenv();
    cwd();
    wfopen();
    chmod_round();
    mui();
    printf("locale %s\n", setlocale(LC_ALL, ""));
    isw("user");
    mbr("user");
    printf("locale %s\n", setlocale(LC_ALL, ".UTF-8"));
    isw("utf8");
    mbr("utf8");
    return 0;
}
