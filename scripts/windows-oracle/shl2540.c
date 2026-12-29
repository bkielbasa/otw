/* The SHLWAPI functions of #2540 that OTW lacked: PathRelativePathTo,
 * PathUnExpandEnvStrings and SHLoadIndirectString (A and W where both
 * exist). A part by its argument:
 *
 *   relative: PathRelativePathToA/W of directories, files and roots, the
 *     same path, different drives and shares, UNC paths, trailing
 *     backslashes, slashes, empty and long paths; the answer, the error and
 *     the text in a buffer of 2048 units (so a too long text is seen).
 *   unexpand: PathUnExpandEnvStringsA/W of paths under each variable of a
 *     list (the process's, and synthetic values the probe sets and puts
 *     back), pairs of variables with one value inside the other's, a
 *     buffer exactly the length needed and one unit short, zero, an empty
 *     path, a path under no variable, NULL arguments.
 *   indirect: SHLoadIndirectString of plain text, of resources of
 *     shell32.dll by an id that exists there (found by scan), by the
 *     positive and the negative form, through %SystemRoot%, missing ones,
 *     buffers too small, zero and NULL, a non-NULL reserved pointer.
 *
 * Every call is made under a structured exception guard, and the program
 * prints what it saw and goes on. Output is unbuffered.
 *
 *   cl /nologo /W3 /MT shl2540.c shlwapi.lib user32.lib
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <shlwapi.h>
#include <stdio.h>
#include <string.h>

#define BUF 2048
#define LONG_CHARS 1200
#define SCAN_IDS 4000

static WCHAR wbuf[BUF];
static char abuf[BUF];
static char af[LONG_CHARS];
static WCHAR wf[LONG_CHARS];
static char long_text[LONG_CHARS];

static void widen(const char *s, WCHAR *w, size_t n) {
    size_t i;
    for (i = 0; s[i] && i + 1 < n; i++) w[i] = (unsigned char)s[i];
    w[i] = 0;
}

static void show_w(const WCHAR *w, size_t n) {
    size_t i;
    for (i = 0; i < n && w[i]; i++) putchar(w[i] < 128 ? (int)w[i] : '?');
}

static size_t len_w(const WCHAR *w, size_t n) {
    size_t i = 0;
    while (i < n && w[i]) i++;
    return i;
}

static size_t len_a(const char *s, size_t n) {
    size_t i = 0;
    while (i < n && s[i]) i++;
    return i;
}

/* ---- relative ---------------------------------------------------------- */

static void rel_case(int id, const char *from, DWORD fa, const char *to, DWORD ta) {
    BOOL ra = 0, rw = 0;
    DWORD ea = 0, ew = 0;
    size_t n;
    static WCHAR wt[LONG_CHARS];
    strncpy(af, from, LONG_CHARS - 1);
    af[LONG_CHARS - 1] = 0;
    widen(from, wf, LONG_CHARS);
    widen(to, wt, LONG_CHARS);
    memset(abuf, 0, sizeof abuf);
    memset(wbuf, 0, sizeof wbuf);
    {
        char at[LONG_CHARS];
        strncpy(at, to, LONG_CHARS - 1);
        at[LONG_CHARS - 1] = 0;
        SetLastError(0);
        __try {
            ra = PathRelativePathToA(abuf, af, fa, at, ta);
            ea = GetLastError();
            n = len_a(abuf, BUF);
            printf("rel %02d A ret=%d err=%lu len=%u text=%.*s\n", id, ra, ea, (unsigned)n, (int)n, abuf);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            printf("rel %02d A exception\n", id);
        }
    }
    SetLastError(0);
    __try {
        rw = PathRelativePathToW(wbuf, wf, fa, wt, ta);
        ew = GetLastError();
        n = len_w(wbuf, BUF);
        printf("rel %02d W ret=%d err=%lu len=%u text=", id, rw, ew, (unsigned)n);
        show_w(wbuf, n);
        printf("\n");
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("rel %02d W exception\n", id);
    }
}

static void rel_part(void) {
    static char long_to[LONG_CHARS];
    static char pad[300];
    int i;
    strcpy(long_text, "C:\\");
    for (i = 0; i < 50; i++) strcat(long_text, "abcdef\\");
    rel_case(1, "C:\\one\\two", FILE_ATTRIBUTE_DIRECTORY, "C:\\one\\three\\file.txt", 0x80);
    rel_case(2, "C:\\one\\two\\a.txt", 0x80, "C:\\one\\two\\b.txt", 0x80);
    rel_case(3, "C:\\one\\two", FILE_ATTRIBUTE_DIRECTORY, "C:\\one\\two", FILE_ATTRIBUTE_DIRECTORY);
    rel_case(4, "C:\\one\\two\\", FILE_ATTRIBUTE_DIRECTORY, "C:\\one\\two", FILE_ATTRIBUTE_DIRECTORY);
    rel_case(5, "C:\\one\\two", FILE_ATTRIBUTE_DIRECTORY, "C:\\one\\two\\", FILE_ATTRIBUTE_DIRECTORY);
    rel_case(6, "C:\\one\\two", FILE_ATTRIBUTE_DIRECTORY, "C:\\one\\two\\three\\four", FILE_ATTRIBUTE_DIRECTORY);
    rel_case(7, "C:\\one\\two\\three", FILE_ATTRIBUTE_DIRECTORY, "C:\\one", FILE_ATTRIBUTE_DIRECTORY);
    rel_case(8, "C:\\", FILE_ATTRIBUTE_DIRECTORY, "C:\\one\\two", FILE_ATTRIBUTE_DIRECTORY);
    rel_case(9, "C:\\one", FILE_ATTRIBUTE_DIRECTORY, "D:\\one", FILE_ATTRIBUTE_DIRECTORY);
    rel_case(10, "C:\\a.txt", 0x80, "D:\\b.txt", 0x80);
    rel_case(11, "\\\\srv\\sh\\a", FILE_ATTRIBUTE_DIRECTORY, "\\\\srv\\sh\\a\\b", FILE_ATTRIBUTE_DIRECTORY);
    rel_case(12, "\\\\srv\\sh1\\a", FILE_ATTRIBUTE_DIRECTORY, "\\\\srv\\sh2\\a", FILE_ATTRIBUTE_DIRECTORY);
    rel_case(13, "\\\\srv\\sh\\a", FILE_ATTRIBUTE_DIRECTORY, "C:\\a", FILE_ATTRIBUTE_DIRECTORY);
    rel_case(14, "C:\\one", FILE_ATTRIBUTE_DIRECTORY, "", 0);
    rel_case(15, "", 0, "C:\\one", FILE_ATTRIBUTE_DIRECTORY);
    rel_case(16, "", 0, "", 0);
    rel_case(17, "C:/one/two", FILE_ATTRIBUTE_DIRECTORY, "C:/one/three", 0x80);
    rel_case(18, "one\\two", FILE_ATTRIBUTE_DIRECTORY, "one\\three", 0x80);
    rel_case(19, "one\\two", FILE_ATTRIBUTE_DIRECTORY, "C:\\x", 0x80);
    rel_case(20, "C:\\one\\two", 0, "C:\\one\\three\\f", 0x80);
    rel_case(21, "C:\\a\\b", FILE_ATTRIBUTE_DIRECTORY, "C:\\a\\b\\..\\c", 0x80);
    rel_case(22, "C:\\a\\", FILE_ATTRIBUTE_DIRECTORY, "C:\\a", 0);
    rel_case(23, "C:\\a", FILE_ATTRIBUTE_DIRECTORY, "C:\\a\\", 0);
    rel_case(24, long_text, FILE_ATTRIBUTE_DIRECTORY, "C:\\zz.txt", 0x80);
    rel_case(25, "C:\\a\\", FILE_ATTRIBUTE_DIRECTORY, long_text, 0x80);
    /* Targets of 259 and of 300 characters from the root. */
    memset(pad, 'q', 299);
    pad[299] = 0;
    strcpy(long_to, "C:\\");
    strncat(long_to, pad, 256);
    rel_case(26, "C:\\", FILE_ATTRIBUTE_DIRECTORY, long_to, 0x80);
    strcpy(long_to, "C:\\");
    strncat(long_to, pad, 297);
    rel_case(27, "C:\\", FILE_ATTRIBUTE_DIRECTORY, long_to, 0x80);
    /* A result of over 260 units. */
    strcpy(long_to, "X:\\");
    for (i = 0; i < 40; i++) strcat(long_to, "ghijkl\\");
    strcat(long_to, "f.txt");
    rel_case(28, "C:\\a\\", FILE_ATTRIBUTE_DIRECTORY, long_to, 0x80);
    /* NULL arguments. */
    __try {
        BOOL r = PathRelativePathToA(NULL, "C:\\a", FILE_ATTRIBUTE_DIRECTORY, "C:\\b", 0x80);
        printf("rel 29 A NULL-out ret=%d err=%lu\n", r, GetLastError());
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("rel 29 A NULL-out exception\n");
    }
    __try {
        BOOL r = PathRelativePathToW(NULL, L"C:\\a", FILE_ATTRIBUTE_DIRECTORY, L"C:\\b", 0x80);
        printf("rel 30 W NULL-out ret=%d err=%lu\n", r, GetLastError());
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("rel 30 W NULL-out exception\n");
    }
    __try {
        BOOL r = PathRelativePathToA(abuf, NULL, FILE_ATTRIBUTE_DIRECTORY, "C:\\b", 0x80);
        printf("rel 31 A NULL-from ret=%d err=%lu\n", r, GetLastError());
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("rel 31 A NULL-from exception\n");
    }
    __try {
        BOOL r = PathRelativePathToW(wbuf, NULL, FILE_ATTRIBUTE_DIRECTORY, L"C:\\b", 0x80);
        printf("rel 32 W NULL-from ret=%d err=%lu\n", r, GetLastError());
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("rel 32 W NULL-from exception\n");
    }
    __try {
        BOOL r = PathRelativePathToA(abuf, "C:\\a", FILE_ATTRIBUTE_DIRECTORY, NULL, 0x80);
        printf("rel 33 A NULL-to ret=%d err=%lu\n", r, GetLastError());
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("rel 33 A NULL-to exception\n");
    }
    __try {
        BOOL r = PathRelativePathToW(wbuf, L"C:\\a", FILE_ATTRIBUTE_DIRECTORY, NULL, 0x80);
        printf("rel 34 W NULL-to ret=%d err=%lu\n", r, GetLastError());
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("rel 34 W NULL-to exception\n");
    }
}

/* ---- unexpand ---------------------------------------------------------- */

/* A buffer filled with a sentinel tells what was written past the count
 * given: `last` is one past the last unit that is not the sentinel. */
static void unexpand_one(int id, const char *path, DWORD cch, int fill) {
    BOOL r = 0, rw = 0;
    DWORD e = 0, ew = 0;
    size_t n, i, last = 0;
    strncpy(af, path, LONG_CHARS - 1);
    af[LONG_CHARS - 1] = 0;
    widen(path, wf, LONG_CHARS);
    memset(abuf, 0, sizeof abuf);
    memset(wbuf, 0, sizeof wbuf);
    if (fill) {
        for (i = 0; i < BUF; i++) abuf[i] = (char)0xCC;
        for (i = 0; i < BUF; i++) wbuf[i] = 0xCCCC;
    }
    SetLastError(0);
    __try {
        r = PathUnExpandEnvStringsA(af, abuf, cch);
        e = GetLastError();
        n = len_a(abuf, BUF);
        if (fill) for (i = 0; i < BUF; i++) if ((unsigned char)abuf[i] != 0xCC) last = i + 1;
        printf("unexp %03d A ret=%d err=%lu cch=%lu len=%u last=%u text=%.*s\n", id, r, e, (unsigned long)cch, (unsigned)n, (unsigned)last, (int)(n < 200 ? n : 200), abuf);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("unexp %03d A exception\n", id);
    }
    last = 0;
    SetLastError(0);
    __try {
        rw = PathUnExpandEnvStringsW(wf, wbuf, cch);
        ew = GetLastError();
        n = len_w(wbuf, BUF);
        if (fill) for (i = 0; i < BUF; i++) if (wbuf[i] != 0xCCCC) last = i + 1;
        printf("unexp %03d W ret=%d err=%lu cch=%lu len=%u last=%u text=", id, rw, ew, (unsigned long)cch, (unsigned)n, (unsigned)last);
        show_w(wbuf, n < 200 ? n : 200);
        printf("\n");
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("unexp %03d W exception\n", id);
    }
}

static const char *const variables[] = {
    "USERPROFILE", "ALLUSERSPROFILE", "PROGRAMDATA", "ProgramFiles", "ProgramFiles(x86)",
    "ProgramW6432", "CommonProgramFiles", "CommonProgramW6432", "CommonProgramFiles(x86)",
    "SystemRoot", "WINDIR", "SystemDrive", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP", "PUBLIC",
    "HOMEDRIVE", "HOMEPATH", "USERNAME", "COMPUTERNAME", "OneDrive", "ComSpec", "OTW2540A",
};

/* Sets `name` to `value` and returns what it was ("" with `had` 0). */
static void set_var(const char *name, const char *value, char *saved, size_t n, int *had) {
    DWORD got = GetEnvironmentVariableA(name, saved, (DWORD)n);
    *had = got != 0 && got < n;
    if (!*had) saved[0] = 0;
    SetEnvironmentVariableA(name, value);
}

static void put_back(const char *name, const char *saved, int had) {
    SetEnvironmentVariableA(name, had ? saved : NULL);
}

static void unexpand_var(int k, const char *name) {
    static char saved[LONG_CHARS], path[LONG_CHARS], value[LONG_CHARS];
    int had;
    char tag[64];
    sprintf(tag, "D:\\o2540\\v%02d", k);
    set_var(name, tag, saved, sizeof saved, &had);
    strcpy(path, tag);
    strcat(path, "\\x2540.txt");
    printf("unexp var %s\n", name);
    unexpand_one(100 + k * 2, path, BUF, 1);
    GetEnvironmentVariableA(name, value, sizeof value);
    put_back(name, saved, had);
    (void)value;
}

/* Two variables, the one's value inside the other's: the answer names the
 * one that wins, with both orders of setting them. */
static void unexpand_pair(const char *first, const char *second, int id) {
    static char saved1[LONG_CHARS], saved2[LONG_CHARS], path[LONG_CHARS];
    int had1, had2;
    set_var(first, "D:\\o2540\\pair\\long", saved1, sizeof saved1, &had1);
    set_var(second, "D:\\o2540\\pair", saved2, sizeof saved2, &had2);
    strcpy(path, "D:\\o2540\\pair\\long\\x2540.txt");
    printf("unexp pair %s(long) %s(short)\n", first, second);
    unexpand_one(id, path, BUF, 1);
    set_var(first, "D:\\o2540\\pair", saved1, sizeof saved1, &had1);
    set_var(second, "D:\\o2540\\pair\\long", saved2, sizeof saved2, &had2);
    printf("unexp pair %s(short) %s(long)\n", first, second);
    unexpand_one(id + 1, path, BUF, 1);
    put_back(first, saved1, had1);
    put_back(second, saved2, had2);
}

static void unexpand_part(void) {
    static char saved[LONG_CHARS];
    int had, k;
    size_t j;
    /* Each variable's own value under it (a value no other one has). */
    for (k = 0; k < (int)(sizeof variables / sizeof variables[0]); k++) unexpand_var(k, variables[k]);
    /* Pairs: a value inside another's, each way round. */
    unexpand_pair("USERPROFILE", "APPDATA", 300);
    unexpand_pair("APPDATA", "USERPROFILE", 302);
    unexpand_pair("SystemDrive", "ProgramFiles", 304);
    unexpand_pair("ProgramFiles", "SystemDrive", 306);
    unexpand_pair("SystemRoot", "SystemDrive", 308);
    unexpand_pair("SystemDrive", "SystemRoot", 310);
    unexpand_pair("TEMP", "USERPROFILE", 312);
    unexpand_pair("USERPROFILE", "TEMP", 314);
    unexpand_pair("ProgramFiles", "CommonProgramFiles", 316);
    unexpand_pair("CommonProgramFiles", "ProgramFiles", 318);
    /* Case, a trailing backslash in a value, and a value with a longer
     * name in another's place. */
    set_var("USERPROFILE", "D:\\o2540\\case", saved, sizeof saved, &had);
    unexpand_one(320, "d:\\O2540\\CASE\\f.txt", BUF, 1);
    put_back("USERPROFILE", saved, had);
    set_var("USERPROFILE", "D:\\o2540\\slash\\", saved, sizeof saved, &had);
    unexpand_one(321, "D:\\o2540\\slash\\x.txt", BUF, 1);
    unexpand_one(322, "D:\\o2540\\slash", BUF, 1);
    put_back("USERPROFILE", saved, had);
    set_var("USERPROFILE", "D:\\o2540\\pfx", saved, sizeof saved, &had);
    unexpand_one(323, "D:\\o2540\\pfxtra\\f.txt", BUF, 1);
    put_back("USERPROFILE", saved, had);
    /* Exact fits: the answer is 40 characters long with its NUL 41 units. */
    unexpand_one(330, "C:\\o2540\\alpha\\beta\\gamma.txt", 41, 1);
    unexpand_one(331, "C:\\o2540\\alpha\\beta\\gamma.txt", 40, 1);
    unexpand_one(332, "C:\\o2540\\alpha\\beta\\gamma.txt", 13, 1);
    unexpand_one(333, "C:\\o2540\\alpha\\beta\\gamma.txt", 1, 1);
    /* Paths under no variable, with room and without. */
    unexpand_one(340, "E:\\nothing\\here.txt", BUF, 1);
    unexpand_one(341, "E:\\nothing\\here.txt", 4, 1);
    unexpand_one(342, "nothing\\here.txt", BUF, 1);
    unexpand_one(343, "", BUF, 1);
    unexpand_one(344, "", 0, 1);
    unexpand_one(345, "C:\\o2540", 5, 1);
    unexpand_one(346, "C:\\o2540", 0, 1);
    /* NULL arguments. */
    __try {
        BOOL r = PathUnExpandEnvStringsA(NULL, abuf, BUF);
        printf("unexp 350 A NULL-path ret=%d err=%lu\n", r, GetLastError());
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("unexp 350 A NULL-path exception\n");
    }
    __try {
        BOOL r = PathUnExpandEnvStringsW(NULL, wbuf, BUF);
        printf("unexp 351 W NULL-path ret=%d err=%lu\n", r, GetLastError());
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("unexp 351 W NULL-path exception\n");
    }
    __try {
        BOOL r = PathUnExpandEnvStringsA("C:\\o2540\\alpha\\f", NULL, BUF);
        printf("unexp 352 A NULL-buf ret=%d err=%lu\n", r, GetLastError());
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("unexp 352 A NULL-buf exception\n");
    }
    __try {
        BOOL r = PathUnExpandEnvStringsW(L"C:\\o2540\\alpha\\f", NULL, BUF);
        printf("unexp 353 W NULL-buf ret=%d err=%lu\n", r, GetLastError());
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("unexp 353 W NULL-buf exception\n");
    }
    (void)j;
}

/* ---- indirect ---------------------------------------------------------- */

static void indirect_one(int id, const WCHAR *source, UINT cch, int nobuf, int reserved) {
    HRESULT hr;
    size_t n;
    void *extra = NULL;
    memset(wbuf, 0, sizeof wbuf);
    SetLastError(0);
    if (nobuf) {
        __try {
            hr = SHLoadIndirectString(source, NULL, cch, NULL);
            printf("indirect %03d hr=0x%08lX nobuf\n", id, (unsigned long)hr);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            printf("indirect %03d nobuf exception\n", id);
        }
        return;
    }
    __try {
        hr = SHLoadIndirectString(source, wbuf, cch, reserved ? &extra : NULL);
        n = len_w(wbuf, BUF);
        printf("indirect %03d hr=0x%08lX cch=%lu len=%u text=", id, (unsigned long)hr, (unsigned long)cch, (unsigned)n);
        show_w(wbuf, n < 200 ? n : 200);
        printf("\n");
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("indirect %03d exception\n", id);
    }
}

/* The first and last ids of shell32.dll's strings up to SCAN_IDS, and their
 * count; the lengths of the first one's string. */
static int scan_first(void) {
    HMODULE module = GetModuleHandleW(L"shell32.dll");
    int id, first = 0, count = 0, last = 0;
    WCHAR text[512];
    if (module == NULL) return 0;
    for (id = 1; id < SCAN_IDS; id++) {
        int got = LoadStringW(module, id, text, 512);
        if (got > 0) {
            if (first == 0) first = id;
            last = id;
            count++;
        }
    }
    printf("scan shell32 first=%d last=%d count=%d\n", first, last, count);
    return first;
}

static void indirect_part(void) {
    WCHAR src[LONG_CHARS];
    WCHAR spec[LONG_CHARS];
    WCHAR text[512];
    int id = 1, found, len, k;
    found = scan_first();
    len = found ? LoadStringW(GetModuleHandleW(L"shell32.dll"), found, text, 512) : 0;
    printf("scan first length=%d\n", len);
    wcscpy(src, L"plain text");
    indirect_one(id++, src, BUF, 0, 0);
    indirect_one(id++, L"", BUF, 0, 0);
    indirect_one(id++, L"  leading spaces", BUF, 0, 0);
    indirect_one(id++, L"a@b", BUF, 0, 0);
    indirect_one(id++, L"plain text", BUF, 0, 1);
    indirect_one(id++, L"plain text", 4, 0, 0);
    indirect_one(id++, L"plain text", 1, 0, 0);
    indirect_one(id++, L"plain text", 0, 0, 0);
    indirect_one(id++, L"plain text", BUF, 1, 0);
    indirect_one(id++, L"@", BUF, 0, 0);
    indirect_one(id++, L"@shell32.dll", BUF, 0, 0);
    indirect_one(id++, L"@shell32.dll,", BUF, 0, 0);
    indirect_one(id++, L"@shell32.dll,x", BUF, 0, 0);
    indirect_one(id++, L"@otw2540-missing.dll,-1", BUF, 0, 0);
    indirect_one(id++, L"@{Microsoft.OtwProbe_1.0_x64__0000000000000?ms-resource://x/y}", BUF, 0, 0);
    indirect_one(id++, L"@shell32.dll,-99999", BUF, 0, 0);
    indirect_one(id++, L"@shell32.dll,0", BUF, 0, 0);
    indirect_one(id++, L"@shell32.dll,-0", BUF, 0, 0);
    if (found) {
        for (k = 0; k < 1; k++) {
            swprintf(spec, LONG_CHARS, L"@shell32.dll,-%d", found);
            indirect_one(id++, spec, BUF, 0, 0);
            indirect_one(id++, spec, (UINT)(len + 1), 0, 0);
            indirect_one(id++, spec, (UINT)len, 0, 0);
            indirect_one(id++, spec, 1, 0, 0);
            indirect_one(id++, spec, 0, 0, 0);
            indirect_one(id++, spec, BUF, 0, 1);
            swprintf(spec, LONG_CHARS, L"@shell32.dll,%d", found);
            indirect_one(id++, spec, BUF, 0, 0);
            swprintf(spec, LONG_CHARS, L"@%%SystemRoot%%\\system32\\shell32.dll,-%d", found);
            indirect_one(id++, spec, BUF, 0, 0);
            swprintf(spec, LONG_CHARS, L"@shell32.dll,-%d ", found);
            indirect_one(id++, spec, BUF, 0, 0);
            swprintf(spec, LONG_CHARS, L"@ shell32.dll,-%d", found);
            indirect_one(id++, spec, BUF, 0, 0);
        }
    }
    /* NULL source. */
    __try {
        HRESULT hr = SHLoadIndirectString(NULL, wbuf, BUF, NULL);
        printf("indirect %03d NULL-source hr=0x%08lX\n", id++, (unsigned long)hr);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("indirect %03d NULL-source exception\n", id++);
    }
}

int main(int argc, char **argv) {
    const char *part = argc > 1 ? argv[1] : "all";
    setvbuf(stdout, NULL, _IONBF, 0);
    if (strcmp(part, "relative") == 0 || strcmp(part, "all") == 0) rel_part();
    if (strcmp(part, "unexpand") == 0 || strcmp(part, "all") == 0) unexpand_part();
    if (strcmp(part, "indirect") == 0 || strcmp(part, "all") == 0) indirect_part();
    return 0;
}
