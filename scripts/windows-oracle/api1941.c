/* Small documented functions programs import (#1941): what Windows answers
 * where the documentation leaves it open (sizes, truncation, return values,
 * the desktop's AppPolicy values).
 *
 * Built: cl /nologo /W3 api1941.c shlwapi.lib shell32.lib advapi32.lib userenv.lib user32.lib
 * Prints one line per call: `FN ARGS -> ret=R err=E out="TEXT"`, TEXT
 * with \uXXXX for anything outside printable ASCII, `#` for a unit left
 * as it was (buffers are filled with '#' first).
 */
#include <windows.h>
#include <shlwapi.h>
#include <shlobj.h>
#include <shellapi.h>
#include <userenv.h>
#include <stdio.h>
#include <stdarg.h>

static void showw(const WCHAR *t, int n)
{
    int i;
    putchar('"');
    for (i = 0; i < n; i++) {
        WCHAR c = t[i];
        if (c >= 0x20 && c < 0x7F && c != '"' && c != '\\') putchar((char)c);
        else if (c == '\\') printf("\\\\");
        else printf("\\u%04X", c);
    }
    putchar('"');
}

static void showa(const char *t, int n)
{
    int i;
    putchar('"');
    for (i = 0; i < n; i++) {
        unsigned char c = (unsigned char)t[i];
        if (c >= 0x20 && c < 0x7F && c != '"' && c != '\\') putchar((char)c);
        else if (c == '\\') printf("\\\\");
        else printf("\\u%04X", c);
    }
    putchar('"');
}

static WCHAR wb[300];
static char ab[300];

static void fillw(void) { int i; for (i = 0; i < 300; i++) wb[i] = '#'; }
static void filla(void) { memset(ab, '#', sizeof ab); }

/* The first n units of the buffer, the NUL shown as \u0000. */
static void endw(long long ret, int n) { printf(" -> ret=%lld err=%lu out=", ret, GetLastError()); showw(wb, n); putchar('\n'); }
static void enda(long long ret, int n) { printf(" -> ret=%lld err=%lu out=", ret, GetLastError()); showa(ab, n); putchar('\n'); }

static int callw(int (WINAPI *fn)(LPWSTR, int, LPCWSTR, va_list), int cch, LPCWSTR fmt, ...)
{
    va_list ap; int r;
    va_start(ap, fmt); r = fn(wb, cch, fmt, ap); va_end(ap);
    return r;
}

static int calla(int (WINAPI *fn)(LPSTR, int, LPCSTR, va_list), int cch, LPCSTR fmt, ...)
{
    va_list ap; int r;
    va_start(ap, fmt); r = fn(ab, cch, fmt, ap); va_end(ap);
    return r;
}

static FARPROC k32(const char *name)
{
    FARPROC p = GetProcAddress(GetModuleHandleA("kernel32.dll"), name);
    if (!p) p = GetProcAddress(GetModuleHandleA("kernelbase.dll"), name);
    printf("proc %s %s\n", name, p ? "present" : "missing");
    return p;
}

static void printf_family(void)
{
    static const int sizes[] = { 0, 1, 2, 5, 6, 12, 13, 50 };
    int i;
    for (i = 0; i < 8; i++) {
        fillw(); SetLastError(0xdead);
        printf("wvnsprintfW cch=%d \"%%s-%%d\" hello,42", sizes[i]);
        endw(callw(wvnsprintfW, sizes[i], L"%s-%d", L"hello", 42), 14);
        filla(); SetLastError(0xdead);
        printf("wvnsprintfA cch=%d \"%%s-%%d\" hello,42", sizes[i]);
        enda(calla(wvnsprintfA, sizes[i], "%s-%d", "hello", 42), 14);
    }
    fillw(); SetLastError(0xdead);
    printf("wnsprintfW cch=6 \"%%s-%%d\" hello,42");
    endw(wnsprintfW(wb, 6, L"%s-%d", L"hello", 42), 8);
    filla(); SetLastError(0xdead);
    printf("wnsprintfA cch=50 \"%%s-%%d\" hello,42");
    enda(wnsprintfA(ab, 50, "%s-%d", "hello", 42), 10);
}

static void conversions(void)
{
    static const int sizes[] = { 0, 1, 3, 5, 6, 50 };
    int i;
    for (i = 0; i < 6; i++) {
        int n = sizes[i];
        fillw(); SetLastError(0xdead); printf("SHAnsiToUnicode cch=%d hello", n); endw(SHAnsiToUnicode("hello", wb, n), 8);
        filla(); SetLastError(0xdead); printf("SHUnicodeToAnsi cch=%d hello", n); enda(SHUnicodeToAnsi(L"hello", ab, n), 8);
        filla(); SetLastError(0xdead); printf("SHAnsiToAnsi cch=%d hello", n); enda(SHAnsiToAnsi("hello", ab, n), 8);
        fillw(); SetLastError(0xdead); printf("SHUnicodeToUnicode cch=%d hello", n); endw(SHUnicodeToUnicode(L"hello", wb, n), 8);
    }
}

static void compares(void)
{
    static const WCHAR *pairs[][2] = { { L"a", L"b" }, { L"b", L"a" }, { L"A", L"a" }, { L"abc", L"abd" }, { L"abc", L"ab" },
                                       { L"_", L"a" }, { L"Z", L"a" }, { L"", L"x" }, { L"\x00E9", L"\x00C9" } };
    int i;
    for (i = 0; i < 9; i++) {
        char a0[8], a1[8];
        WideCharToMultiByte(1252, 0, pairs[i][0], -1, a0, 8, NULL, NULL);
        WideCharToMultiByte(1252, 0, pairs[i][1], -1, a1, 8, NULL, NULL);
        printf("cmp "); showw(pairs[i][0], lstrlenW(pairs[i][0])); putchar(' '); showw(pairs[i][1], lstrlenW(pairs[i][1]));
        printf(" -> StrCmpCW=%d StrCmpICW=%d StrCmpNCW2=%d StrCmpNICW2=%d StrCmpCA=%d StrCmpICA=%d ChrCmpIW=%d ChrCmpIA=%d StrIsIntlEqualW1=%d StrIsIntlEqualW0=%d\n",
               StrCmpCW(pairs[i][0], pairs[i][1]), StrCmpICW(pairs[i][0], pairs[i][1]), StrCmpNCW(pairs[i][0], pairs[i][1], 2),
               StrCmpNICW(pairs[i][0], pairs[i][1], 2), StrCmpCA(a0, a1), StrCmpICA(a0, a1),
               ChrCmpIW(pairs[i][0][0], pairs[i][1][0]), ChrCmpIA((WORD)(unsigned char)a0[0], (WORD)(unsigned char)a1[0]),
               StrIsIntlEqualW(TRUE, pairs[i][0], pairs[i][1], 2), StrIsIntlEqualW(FALSE, pairs[i][0], pairs[i][1], 2));
    }
    {
        static const WCHAR sp[] = { ' ', '\t', '\n', '\r', 0x0B, 0x0C, 0xA0, 0x3000, 0x2028, 0x200B, 'a', 0x85, 0 };
        for (i = 0; sp[i]; i++) printf("IsCharSpaceW %04X -> %d\n", sp[i], IsCharSpaceW(sp[i]));
        for (i = 0; i < 256; i += 1) if (IsCharSpaceA((CHAR)i)) printf("IsCharSpaceA %02X -> 1\n", i);
    }
}

static void strings(void)
{
    static const int sizes[] = { 0, 1, 2, 3, 4, 8 };
    int i;
    for (i = 0; i < 6; i++) {
        int n = sizes[i];
        fillw(); lstrcpyW(wb, L"ab"); SetLastError(0xdead); printf("StrNCatW ab+cdef cch=%d", n); endw((long long)(StrNCatW(wb, L"cdef", n) - wb), 8);
        fillw(); lstrcpyW(wb, L"ab"); SetLastError(0xdead); printf("StrCatBuffW ab+cdef cch=%d", n); endw((long long)(StrCatBuffW(wb, L"cdef", n) - wb), 8);
        fillw(); SetLastError(0xdead); printf("StrCpyNW abcd cch=%d", n); endw((long long)(StrCpyNW(wb, L"abcd", n) - wb), 6);
        filla(); lstrcpyA(ab, "ab"); SetLastError(0xdead); printf("StrNCatA ab+cdef cch=%d", n); enda((long long)(StrNCatA(ab, "cdef", n) - ab), 8);
        filla(); lstrcpyA(ab, "ab"); SetLastError(0xdead); printf("StrCatBuffA ab+cdef cch=%d", n); enda((long long)(StrCatBuffA(ab, "cdef", n) - ab), 8);
    }
    {
        static const WCHAR *trims[] = { L"  ab  ", L"ab", L"", L"   ", L"xaxbx" };
        for (i = 0; i < 5; i++) {
            fillw(); lstrcpyW(wb, trims[i]); SetLastError(0xdead);
            printf("StrTrimW "); showw(trims[i], lstrlenW(trims[i])); printf(" set=\" x\""); endw(StrTrimW(wb, L" x"), lstrlenW(trims[i]) + 1);
        }
    }
    printf("StrSpnW abcde ab -> %d; StrSpnW xab ab -> %d; StrCSpnW abcde dc -> %d; StrCSpnW abc xy -> %d; StrCSpnIW abCde c -> %d; StrSpnA abcde ba -> %d; StrCSpnIA abCde c -> %d\n",
           StrSpnW(L"abcde", L"ab"), StrSpnW(L"xab", L"ab"), StrCSpnW(L"abcde", L"dc"), StrCSpnW(L"abc", L"xy"), StrCSpnIW(L"abCde", L"c"),
           StrSpnA("abcde", "ba"), StrCSpnIA("abCde", "c"));
}

static void paths(void)
{
    static const WCHAR *ps[] = { L"C:\\a\\b.txt", L"C:\\", L"C:", L"C:a", L"\\\\srv\\share\\dir\\f", L"\\\\srv\\share", L"\\\\srv",
                                 L"\\\\srv\\", L"\\a\\b", L"\\", L"a\\b", L"file.txt", L"", L"\\\\?\\C:\\a", L"C:/a/b", L"a:b" };
    static const WCHAR *args[] = { L"\"a b\" c d", L"a b", L"a", L"a  b ", L"\"a b\"", L" a b", L"\"a\"b c" };
    static const WCHAR *blanks[] = { L"  a b  ", L"ab", L"   ", L"\t a \t" };
    static const WCHAR *prefixes[][2] = { { L"C:\\win\\desktop\\temp.txt", L"c:\\win\\tray\\sample.txt" }, { L"C:\\a", L"C:\\b" },
                                          { L"C:\\a\\b", L"C:\\a" }, { L"C:\\a", L"C:\\ab" }, { L"C:\\a\\", L"C:\\a\\b" },
                                          { L"\\\\s\\h\\a", L"\\\\s\\h\\b" }, { L"\\\\s\\h\\a", L"\\\\s\\x\\a" }, { L"a\\b", L"a\\c" },
                                          { L"C:\\a", L"D:\\a" }, { L"C:\\", L"C:\\" }, { L"", L"" }, { L"C:", L"C:\\x" } };
    int i;
    for (i = 0; i < 16; i++) {
        const WCHAR *p = ps[i], *r, *n;
        printf("path "); showw(p, lstrlenW(p));
        r = PathSkipRootW(p);
        n = PathFindNextComponentW(p);
        printf(" -> SkipRoot=%lld NextComponent=%lld IsUNCServer=%d IsUNCServerShare=%d IsFileSpec=%d IsRelative=%d IsUNC=%d IsRoot=%d DriveNumber=%d\n",
               r ? (long long)(r - p) : -1LL, n ? (long long)(n - p) : -1LL, PathIsUNCServerW(p), PathIsUNCServerShareW(p),
               PathIsFileSpecW(p), PathIsRelativeW(p), PathIsUNCW(p), PathIsRootW(p), PathGetDriveNumberW(p));
    }
    for (i = 0; i < 7; i++) {
        const WCHAR *a = PathGetArgsW(args[i]);
        printf("args "); showw(args[i], lstrlenW(args[i])); printf(" -> GetArgs=%lld", (long long)(a - args[i]));
        fillw(); lstrcpyW(wb, args[i]); SetLastError(0xdead); PathRemoveArgsW(wb); printf(" RemoveArgs"); endw(0, lstrlenW(args[i]) + 1);
    }
    for (i = 0; i < 4; i++) {
        fillw(); lstrcpyW(wb, blanks[i]); SetLastError(0xdead); PathRemoveBlanksW(wb);
        printf("RemoveBlanks "); showw(blanks[i], lstrlenW(blanks[i])); endw(0, lstrlenW(blanks[i]) + 1);
    }
    for (i = 0; i < 12; i++) {
        fillw(); SetLastError(0xdead);
        printf("prefix "); showw(prefixes[i][0], lstrlenW(prefixes[i][0])); putchar(' '); showw(prefixes[i][1], lstrlenW(prefixes[i][1]));
        printf(" IsPrefix=%d IsSameRoot=%d CommonPrefix", PathIsPrefixW(prefixes[i][0], prefixes[i][1]), PathIsSameRootW(prefixes[i][0], prefixes[i][1]));
        endw(PathCommonPrefixW(prefixes[i][0], prefixes[i][1], wb), 26);
    }
    for (i = -1; i <= 26; i += 27) {
        fillw(); SetLastError(0xdead); printf("PathBuildRootW %d", i); endw(PathBuildRootW(wb, i) == wb, 5);
    }
    fillw(); SetLastError(0xdead); printf("PathBuildRootW 2"); endw(PathBuildRootW(wb, 2) == wb, 5);
    {
        static const WCHAR *ren[][2] = { { L"C:\\a\\b.txt", L".doc" }, { L"C:\\a\\b", L".doc" }, { L"C:\\a.b\\c", L".x" }, { L"b.txt", L"doc" }, { L"b.tar.gz", L".z" } };
        for (i = 0; i < 5; i++) {
            fillw(); lstrcpyW(wb, ren[i][0]); SetLastError(0xdead);
            printf("PathRenameExtensionW "); showw(ren[i][0], lstrlenW(ren[i][0])); putchar(' '); showw(ren[i][1], lstrlenW(ren[i][1]));
            endw(PathRenameExtensionW(wb, ren[i][1]), 16);
            fillw(); lstrcpyW(wb, ren[i][0]); SetLastError(0xdead);
            printf("PathAddExtensionW "); showw(ren[i][0], lstrlenW(ren[i][0])); putchar(' '); showw(ren[i][1], lstrlenW(ren[i][1]));
            endw(PathAddExtensionW(wb, ren[i][1]), 16);
        }
        fillw(); lstrcpyW(wb, L"C:\\a\\b"); SetLastError(0xdead); printf("PathAddExtensionW C:\\\\a\\\\b NULL"); endw(PathAddExtensionW(wb, NULL), 12);
    }
    {
        WCHAR dir[MAX_PATH];
        GetWindowsDirectoryW(dir, MAX_PATH);
        SetLastError(0xdead); printf("PathIsDirectoryW windir -> %d err=%lu\n", PathIsDirectoryW(dir), GetLastError());
        SetLastError(0xdead); printf("PathIsDirectoryW nowhere -> %d err=%lu\n", PathIsDirectoryW(L"C:\\no\\such\\dir"), GetLastError());
        lstrcatW(dir, L"\\notepad.exe");
        SetLastError(0xdead); printf("PathIsDirectoryW file -> %d err=%lu\n", PathIsDirectoryW(dir), GetLastError());
        CreateDirectoryW(L"empty1941", NULL);
        SetLastError(0xdead); printf("PathIsDirectoryEmptyW empty -> %d err=%lu\n", PathIsDirectoryEmptyW(L"empty1941"), GetLastError());
        SetLastError(0xdead); printf("PathIsDirectoryEmptyW nowhere -> %d err=%lu\n", PathIsDirectoryEmptyW(L"C:\\no\\such\\dir"), GetLastError());
        SetLastError(0xdead); printf("PathIsDirectoryEmptyW windir -> %d err=%lu\n", PathIsDirectoryEmptyW(L"C:\\Windows"), GetLastError());
    }
}

static void environment(void)
{
    static const int sizes[] = { 5, 12, 300 };
    int i;
    SetEnvironmentVariableW(L"X1941", L"abc");
    for (i = 0; i < 3; i++) {
        DWORD r;
        fillw(); lstrcpyW(wb, L"<%X1941%>"); SetLastError(0xdead);
        r = DoEnvironmentSubstW(wb, sizes[i]);
        printf("DoEnvironmentSubstW cch=%d lo=%u hi=%u", sizes[i], LOWORD(r), HIWORD(r)); endw(0, 12);
        filla(); lstrcpyA(ab, "<%X1941%>"); SetLastError(0xdead);
        r = DoEnvironmentSubstA(ab, sizes[i]);
        printf("DoEnvironmentSubstA cch=%d lo=%u hi=%u", sizes[i], LOWORD(r), HIWORD(r)); enda(0, 12);
    }
    fillw(); lstrcpyW(wb, L"<%NO_SUCH_1941%>"); SetLastError(0xdead);
    { DWORD r = DoEnvironmentSubstW(wb, 300); printf("DoEnvironmentSubstW unknown lo=%u hi=%u", LOWORD(r), HIWORD(r)); endw(0, 18); }
}

static void profiles(void)
{
    BOOL (WINAPI *fns[3])(LPWSTR, LPDWORD) = { GetProfilesDirectoryW, GetAllUsersProfileDirectoryW, GetDefaultUserProfileDirectoryW };
    static const char *names[3] = { "GetProfilesDirectoryW", "GetAllUsersProfileDirectoryW", "GetDefaultUserProfileDirectoryW" };
    int i;
    for (i = 0; i < 3; i++) {
        DWORD size = 0; BOOL r;
        SetLastError(0xdead); r = fns[i](NULL, &size); printf("%s NULL,0 -> ret=%d err=%lu size=%lu\n", names[i], r, GetLastError(), size);
        size = 3; fillw(); SetLastError(0xdead); r = fns[i](wb, &size); printf("%s 3 size=%lu", names[i], size); endw(r, 4);
        size = 300; fillw(); SetLastError(0xdead); r = fns[i](wb, &size); printf("%s 300 size=%lu", names[i], size); endw(r, 26);
    }
    {
        DWORD t = 77; BOOL r; SetLastError(0xdead); r = GetProfileType(&t); printf("GetProfileType -> ret=%d err=%lu type=%lu\n", r, GetLastError(), t);
    }
}

static void process(void)
{
    FARPROC p;
    typedef LONG (WINAPI *policy_fn)(HANDLE, int *);
    static const char *policies[] = { "AppPolicyGetProcessTerminationMethod", "AppPolicyGetThreadInitializationType", "AppPolicyGetWindowingModel",
                                      "AppPolicyGetShowDeveloperDiagnostic", "AppPolicyGetCreateFileAccess", "AppPolicyGetMediaFoundationCodecLoading",
                                      "AppPolicyGetClrCompat", "AppPolicyGetLifecycleManagement" };
    int i;
    for (i = 0; i < 8; i++) {
        p = k32(policies[i]);
        if (p) {
            int v = 77; LONG r;
            SetLastError(0xdead); r = ((policy_fn)p)((HANDLE)(LONG_PTR)-6, &v);
            printf("%s token=-6 -> ret=%ld err=%lu value=%d\n", policies[i], r, GetLastError(), v);
            v = 77; SetLastError(0xdead); r = ((policy_fn)p)(GetCurrentProcess(), &v);
            printf("%s token=process -> ret=%ld err=%lu value=%d\n", policies[i], r, GetLastError(), v);
        }
    }
    p = k32("GetPackageFamilyName");
    if (p) {
        UINT32 len = 0; LONG r; SetLastError(0xdead);
        r = ((LONG (WINAPI *)(HANDLE, UINT32 *, PWSTR))p)(GetCurrentProcess(), &len, NULL);
        printf("GetPackageFamilyName -> ret=%ld err=%lu len=%u\n", r, GetLastError(), len);
    }
    p = k32("GetPackageFullName");
    if (p) {
        UINT32 len = 0; LONG r; SetLastError(0xdead);
        r = ((LONG (WINAPI *)(HANDLE, UINT32 *, PWSTR))p)(GetCurrentProcess(), &len, NULL);
        printf("GetPackageFullName -> ret=%ld err=%lu len=%u\n", r, GetLastError(), len);
    }
    p = k32("GetApplicationUserModelId");
    if (p) {
        UINT32 len = 0; LONG r; SetLastError(0xdead);
        r = ((LONG (WINAPI *)(HANDLE, UINT32 *, PWSTR))p)(GetCurrentProcess(), &len, NULL);
        printf("GetApplicationUserModelId -> ret=%ld err=%lu len=%u\n", r, GetLastError(), len);
    }
    p = k32("SetSearchPathMode");
    if (p) {
        static const DWORD modes[] = { 0, 1, 0x10000, 0x10001, 0x8000, 0x10, 0x8001, 1, 0x10000, 0x18000 };
        for (i = 0; i < 10; i++) {
            BOOL r; SetLastError(0xdead); r = ((BOOL (WINAPI *)(DWORD))p)(modes[i]);
            printf("SetSearchPathMode %lX -> ret=%d err=%lu\n", modes[i], r, GetLastError());
        }
    }
    p = k32("GetThreadErrorMode");
    if (p) {
        DWORD old = 99;
        printf("GetThreadErrorMode first -> %lu\n", ((DWORD (WINAPI *)(void))p)());
        SetThreadErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX, &old);
        printf("SetThreadErrorMode 3 old=%lu; GetThreadErrorMode -> %lu; GetErrorMode -> %u\n", old, ((DWORD (WINAPI *)(void))p)(), GetErrorMode());
        SetLastError(0xdead);
        printf("SetThreadErrorMode 4 -> %d err=%lu\n", SetThreadErrorMode(4, &old), GetLastError());
    }
    {
        BOOL b = 77, r;
        SetLastError(0xdead); r = GetProcessPriorityBoost(GetCurrentProcess(), &b); printf("GetProcessPriorityBoost -> ret=%d err=%lu disabled=%d\n", r, GetLastError(), b);
        SetProcessPriorityBoost(GetCurrentProcess(), TRUE); b = 77; GetProcessPriorityBoost(GetCurrentProcess(), &b); printf("after SetProcessPriorityBoost TRUE -> disabled=%d\n", b);
        b = 77; SetLastError(0xdead); r = GetThreadPriorityBoost(GetCurrentThread(), &b); printf("GetThreadPriorityBoost -> ret=%d err=%lu disabled=%d\n", r, GetLastError(), b);
        SetThreadPriorityBoost(GetCurrentThread(), FALSE); b = 77; GetThreadPriorityBoost(GetCurrentThread(), &b); printf("after SetThreadPriorityBoost FALSE -> disabled=%d\n", b);
        SetProcessPriorityBoost(GetCurrentProcess(), FALSE); b = 77; GetProcessPriorityBoost(GetCurrentProcess(), &b); printf("after SetProcessPriorityBoost FALSE -> disabled=%d\n", b);
        SetLastError(0xdead); r = SetProcessPriorityBoost(GetCurrentProcess(), 5); b = 77; GetProcessPriorityBoost(GetCurrentProcess(), &b); printf("SetProcessPriorityBoost 5 -> ret=%d err=%lu disabled=%d\n", r, GetLastError(), b);
        SetProcessPriorityBoost(GetCurrentProcess(), FALSE);
    }
    {
        static const DWORD lcids[] = { 0, 0x400, 0x800, 0x9, 0x409, 0xC, 0x7F, 0x10409, 0x4, 0x1234 };
        for (i = 0; i < 10; i++) printf("ConvertDefaultLocale %lX -> %lX\n", lcids[i], ConvertDefaultLocale(lcids[i]));
    }
    {
        static const int sizes[] = { 0, 3, 300 };
        for (i = 0; i < 3; i++) {
            DWORD r; fillw(); SetLastError(0xdead); r = GetDllDirectoryW(sizes[i], sizes[i] ? wb : NULL); printf("GetDllDirectoryW unset %d", sizes[i]); endw(r, 6);
        }
        SetDllDirectoryW(L"C:\\abc");
        for (i = 0; i < 3; i++) {
            DWORD r; fillw(); SetLastError(0xdead); r = GetDllDirectoryW(sizes[i], sizes[i] ? wb : NULL); printf("GetDllDirectoryW C:\\\\abc %d", sizes[i]); endw(r, 8);
            filla(); SetLastError(0xdead); r = GetDllDirectoryA(sizes[i], sizes[i] ? ab : NULL); printf("GetDllDirectoryA C:\\\\abc %d", sizes[i]); enda(r, 8);
        }
        SetDllDirectoryW(L"");
        { DWORD r; fillw(); SetLastError(0xdead); r = GetDllDirectoryW(300, wb); printf("GetDllDirectoryW empty 300"); endw(r, 4); }
        SetDllDirectoryW(NULL);
    }
    {
        ULONGLONG kb = 0; BOOL r; SetLastError(0xdead); r = GetPhysicallyInstalledSystemMemory(&kb);
        MEMORYSTATUSEX ms; ms.dwLength = sizeof ms; GlobalMemoryStatusEx(&ms);
        printf("GetPhysicallyInstalledSystemMemory -> ret=%d err=%lu kb>=total/1024: %d\n", r, GetLastError(), kb >= ms.ullTotalPhys / 1024);
        SetLastError(0xdead); r = GetPhysicallyInstalledSystemMemory(NULL); printf("GetPhysicallyInstalledSystemMemory NULL -> ret=%d err=%lu\n", r, GetLastError());
    }
    {
        BOOL crit = 77, r; SetLastError(0xdead); r = IsProcessCritical(GetCurrentProcess(), &crit); printf("IsProcessCritical -> ret=%d err=%lu crit=%d\n", r, GetLastError(), crit);
        p = k32("GetFirmwareType");
        if (p) { int t = 77; SetLastError(0xdead); r = ((BOOL (WINAPI *)(int *))p)(&t); printf("GetFirmwareType -> ret=%d err=%lu type=%d\n", r, GetLastError(), t); }
        printf("GetMaximumProcessorGroupCount -> %u\n", GetMaximumProcessorGroupCount());
        { UCHAR n = 77; SetLastError(0xdead); r = GetNumaProximityNode(0, &n); printf("GetNumaProximityNode 0 -> ret=%d err=%lu node=%u\n", r, GetLastError(), n); }
        { UCHAR n = 77; SetLastError(0xdead); r = GetNumaProximityNode(5, &n); printf("GetNumaProximityNode 5 -> ret=%d err=%lu node=%u\n", r, GetLastError(), n); }
        { USHORT n = 77; SetLastError(0xdead); r = GetNumaNodeNumberFromHandle(GetCurrentProcess(), &n); printf("GetNumaNodeNumberFromHandle process -> ret=%d err=%lu node=%u\n", r, GetLastError(), n); }
        { ULONGLONG b = 77; SetLastError(0xdead); r = GetNumaAvailableMemoryNode(0, &b); printf("GetNumaAvailableMemoryNode 0 -> ret=%d err=%lu nonzero=%d\n", r, GetLastError(), b != 0); }
        { ULONGLONG b = 77; SetLastError(0xdead); r = GetNumaAvailableMemoryNode(5, &b); printf("GetNumaAvailableMemoryNode 5 -> ret=%d err=%lu value=%llu\n", r, GetLastError(), b); }
        { GROUP_AFFINITY g; memset(&g, 0x77, sizeof g); SetLastError(0xdead); r = GetNumaNodeProcessorMaskEx(0, &g); printf("GetNumaNodeProcessorMaskEx 0 -> ret=%d err=%lu group=%u reserved=%u,%u,%u\n", r, GetLastError(), g.Group, g.Reserved[0], g.Reserved[1], g.Reserved[2]); }
        { GROUP_AFFINITY g; memset(&g, 0x77, sizeof g); SetLastError(0xdead); r = GetNumaNodeProcessorMaskEx(5, &g); printf("GetNumaNodeProcessorMaskEx 5 -> ret=%d err=%lu mask=%llu\n", r, GetLastError(), (ULONGLONG)g.Mask); }
        k32("TlsGetValue2");
        printf("WTSGetActiveConsoleSessionId -> nonzero=%d\n", WTSGetActiveConsoleSessionId() != 0);
    }
}

static void misc(void)
{
    HWND w = CreateWindowExW(0, L"STATIC", L"x", 0, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
    ATOM atom = (ATOM)GetClassLongW(w, GCW_ATOM);
    SetLastError(0xdead);
    printf("GetClassWord GCW_ATOM same=%d err=%lu\n", GetClassWord(w, GCW_ATOM) == atom, GetLastError());
    SetLastError(0xdead);
    printf("GetClassWord 0 -> %u err=%lu\n", GetClassWord(w, 0), GetLastError());
    SetLastError(0xdead);
    printf("GetClassWord -4 -> %u err=%lu\n", GetClassWord(w, -4), GetLastError());
    fillw(); SetLastError(0xdead); printf("RealGetWindowClassW static 300"); endw(RealGetWindowClassW(w, wb, 300), 8);
    fillw(); SetLastError(0xdead); printf("RealGetWindowClassW static 3"); endw(RealGetWindowClassW(w, wb, 3), 4);
    fillw(); SetLastError(0xdead); printf("GetWindowModuleFileNameW 3"); endw(GetWindowModuleFileNameW(w, wb, 3), 4);
    DestroyWindow(w);
    {
        IStream *s = SHCreateMemStream((const BYTE *)"abcdef", 6), *e = SHCreateMemStream(NULL, 0);
        ULARGE_INTEGER size; char buf[16]; HRESULT hr; ULONG got = 0; LARGE_INTEGER zero; ULARGE_INTEGER pos;
        zero.QuadPart = 0;
        printf("SHCreateMemStream abcdef -> %d; NULL,0 -> %d\n", s != NULL, e != NULL);
        size.QuadPart = 77; hr = IStream_Size(s, &size); printf("IStream_Size -> hr=%lX size=%llu\n", hr, size.QuadPart);
        s->lpVtbl->Seek(s, zero, STREAM_SEEK_CUR, &pos); printf("position at start -> %llu\n", pos.QuadPart);
        memset(buf, '#', 16); hr = IStream_Read(s, buf, 4); printf("IStream_Read 4 -> hr=%lX", hr); showa(buf, 6); putchar('\n');
        memset(buf, '#', 16); hr = IStream_Read(s, buf, 4); printf("IStream_Read 4 more -> hr=%lX", hr); showa(buf, 6);
        s->lpVtbl->Seek(s, zero, STREAM_SEEK_CUR, &pos); printf(" pos=%llu\n", pos.QuadPart);
        hr = IStream_Reset(s); s->lpVtbl->Seek(s, zero, STREAM_SEEK_CUR, &pos); printf("IStream_Reset -> hr=%lX pos=%llu\n", hr, pos.QuadPart);
        hr = IStream_Write(e, "xyz", 3); size.QuadPart = 77; IStream_Size(e, &size); printf("IStream_Write 3 -> hr=%lX size=%llu\n", hr, size.QuadPart);
        s->lpVtbl->Release(s); e->lpVtbl->Release(e);
    }
    {
        BYTE sid[64]; SID_IDENTIFIER_AUTHORITY nt = SECURITY_NT_AUTHORITY; BOOL r;
        printf("GetSidLengthRequired 0 -> %lu; 2 -> %lu; 15 -> %lu\n", GetSidLengthRequired(0), GetSidLengthRequired(2), GetSidLengthRequired(15));
        memset(sid, 0x77, sizeof sid); SetLastError(0xdead); r = InitializeSid(sid, &nt, 2);
        printf("InitializeSid 2 -> ret=%d err=%lu bytes=", r, GetLastError());
        for (int i = 0; i < 16; i++) printf("%02X", sid[i]);
        putchar('\n');
        SetLastError(0xdead); r = InitializeSid(sid, &nt, 16); printf("InitializeSid 16 -> ret=%d err=%lu\n", r, GetLastError());
    }
    {
        WCHAR name[64]; DWORD cch; LUID luid; BOOL r;
        LookupPrivilegeValueW(NULL, L"SeDebugPrivilege", &luid);
        cch = 64; SetLastError(0xdead); r = LookupPrivilegeNameW(NULL, &luid, name, &cch); printf("LookupPrivilegeNameW debug 64 -> ret=%d err=%lu cch=%lu ", r, GetLastError(), cch); showw(name, cch); putchar('\n');
        cch = 3; SetLastError(0xdead); r = LookupPrivilegeNameW(NULL, &luid, name, &cch); printf("LookupPrivilegeNameW debug 3 -> ret=%d err=%lu cch=%lu\n", r, GetLastError(), cch);
        luid.LowPart = 999; luid.HighPart = 0; cch = 64; SetLastError(0xdead); r = LookupPrivilegeNameW(NULL, &luid, name, &cch); printf("LookupPrivilegeNameW 999 -> ret=%d err=%lu cch=%lu\n", r, GetLastError(), cch);
    }
}

int main(void)
{
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("pointer=%d\n", (int)sizeof(void *) * 8);
    printf_family();
    conversions();
    compares();
    strings();
    paths();
    environment();
    profiles();
    process();
    misc();
    printf("done\n");
    return 0;
}
