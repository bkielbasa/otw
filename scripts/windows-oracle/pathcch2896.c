/* pathcch2896.c: the PathCch functions about extensions, backslashes and
   prefixes, and PathAllocCombine and PathAllocCanonicalize (#2896: Notepad3
   calls PathCchRemoveExtension as it starts).

   Build: cl /nologo /W3 /MT pathcch2896.c pathcch.lib
   Lines (numbers and paths of this file's own only):
     FUNCTION "path" [+"extension"] cch HRESULT "buffer after" [more]
   A buffer holds the path in front of 0x7F characters; `cch` is what the
   function is told it has. A pointer out is printed as an index into the
   buffer, `null`, or `same` for untouched. */
#include <windows.h>
#include <pathcch.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

#define ROOM 600
static wchar_t buffer[ROOM];
#define SAME ((wchar_t *)(ULONG_PTR)0x5A5A5A58)

static void put(const wchar_t *path) {
    int i;
    for (i = 0; i < ROOM; i++)
        buffer[i] = 0x7F;
    if (path)
        wcscpy(buffer, path);
}

static void quote(const wchar_t *s) {
    size_t n = wcsnlen(s, ROOM);
    if (n > 80) {
        printf("(%u)\"%.12ls...%ls\"", (unsigned)n, s, s + n - 12);
        return;
    }
    printf("\"%ls\"", s);
}

static void index_of(const wchar_t *p) {
    if (p == SAME)
        printf(" same");
    else if (!p)
        printf(" null");
    else
        printf(" %d", (int)(p - buffer));
}

/* The buffer behind the end the function wrote must be as it was. */
static void after(void) {
    printf(" ");
    quote(buffer);
}

static const wchar_t *PATHS[] = {
    L"", L"a", L"a.txt", L"C:\\dir\\file.txt", L"C:\\dir\\file", L"C:\\dir.old\\file", L"C:\\dir\\file.", L"C:\\dir\\file.tar.gz",
    L"C:\\dir\\.txt", L"C:\\dir\\file.t xt", L"C:\\dir\\file .txt", L"C:\\dir\\file.txt ", L"C:\\dir\\file.txt\\", L"C:/dir.old/file", L"C:/dir/file.txt",
    L".txt", L".", L"..", L"C:\\", L"C:", L"C:.txt", L"\\\\server\\share.x", L"\\\\server\\share\\f.txt", L"\\\\?\\C:\\dir\\f.txt",
    L"C:\\dir\\f.txt:stream", L"C:\\dir\\f:stream.txt", 0};
static const wchar_t *EXTENSIONS[] = {
    L"", L".", L".new", L"new", L"n", L".a.b", L"a.b", L"..x", L". x", L".x y", L"\\x", L".a\\b", L"a/b", L".x ", L" ", 0};

typedef HRESULT(APIENTRY *Two)(PWSTR, size_t);
typedef HRESULT(APIENTRY *Three)(PWSTR, size_t, PCWSTR);
typedef HRESULT(APIENTRY *Four)(PWSTR, size_t, PWSTR *, size_t *);

static void two(const char *name, Two f, const wchar_t *path, size_t cch) {
    HRESULT hr = 0;
    put(path);
    printf("%s ", name);
    quote(path);
    printf(" %u", (unsigned)cch);
    __try {
        hr = f(buffer, cch);
        printf(" %08lx", hr);
        after();
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf(" raises %08lx", GetExceptionCode());
    }
    printf("\n");
}

static void three(const char *name, Three f, const wchar_t *path, const wchar_t *ext, size_t cch) {
    HRESULT hr = 0;
    put(path);
    printf("%s ", name);
    quote(path);
    if (ext) {
        printf(" +");
        quote(ext);
    } else
        printf(" +null");
    printf(" %u", (unsigned)cch);
    __try {
        hr = f(buffer, cch, ext);
        printf(" %08lx", hr);
        after();
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf(" raises %08lx", GetExceptionCode());
    }
    printf("\n");
}

static void find(const wchar_t *path, size_t cch) {
    PCWSTR ext = SAME;
    HRESULT hr;
    put(path);
    printf("PathCchFindExtension ");
    quote(path);
    printf(" %u", (unsigned)cch);
    hr = PathCchFindExtension(buffer, cch, &ext);
    printf(" %08lx", hr);
    index_of(ext);
    printf("\n");
}

static void four(const char *name, Four f, const wchar_t *path, size_t cch, int outs) {
    PWSTR end = SAME;
    size_t left = 0x5A5A;
    HRESULT hr;
    put(path);
    printf("%s ", name);
    quote(path);
    printf(" %u", (unsigned)cch);
    hr = f(buffer, cch, outs ? &end : NULL, outs ? &left : NULL);
    printf(" %08lx", hr);
    after();
    if (outs) {
        index_of(end);
        printf(" %u", (unsigned)left);
    }
    printf("\n");
}

static void canonical(const wchar_t *path, ULONG flags) {
    PWSTR out = SAME;
    HRESULT hr = PathAllocCanonicalize(path, flags, &out);
    printf("PathAllocCanonicalize ");
    quote(path);
    printf(" %lx %08lx ", flags, hr);
    if (SUCCEEDED(hr)) {
        quote(out);
        LocalFree(out);
    } else
        printf(out == SAME ? "same" : out ? "set" : "null");
    printf("\n");
}

static void combine(const wchar_t *a, const wchar_t *b, ULONG flags) {
    PWSTR out = SAME;
    HRESULT hr = PathAllocCombine(a, b, flags, &out);
    printf("PathAllocCombine ");
    if (a) quote(a); else printf("null");
    printf(" ");
    if (b) quote(b); else printf("null");
    printf(" %lx %08lx ", flags, hr);
    if (SUCCEEDED(hr)) {
        quote(out);
        LocalFree(out);
    } else
        printf(out == SAME ? "same" : out ? "set" : "null");
    printf("\n");
}

int main(void) {
    int i, j;
    static wchar_t longer[ROOM];
    static const wchar_t *some[] = {L"C:\\dir\\file.txt", L"C:\\dir\\file", L"C:\\", L"", L"a.", L"a ", L"dir\\", 0};
    for (i = 0; PATHS[i]; i++) {
        size_t n = wcslen(PATHS[i]) + 1;
        find(PATHS[i], ROOM);
        two("PathCchRemoveExtension", PathCchRemoveExtension, PATHS[i], ROOM);
        two("PathCchRemoveExtension", PathCchRemoveExtension, PATHS[i], n);
        three("PathCchRenameExtension", PathCchRenameExtension, PATHS[i], L".new", ROOM);
        three("PathCchAddExtension", PathCchAddExtension, PATHS[i], L".new", ROOM);
    }
    for (i = 0; some[i]; i++)
        for (j = 0; EXTENSIONS[j]; j++) {
            three("PathCchRenameExtension", PathCchRenameExtension, some[i], EXTENSIONS[j], ROOM);
            three("PathCchAddExtension", PathCchAddExtension, some[i], EXTENSIONS[j], ROOM);
        }
    three("PathCchRenameExtension", PathCchRenameExtension, L"a.txt", NULL, ROOM);
    three("PathCchAddExtension", PathCchAddExtension, L"a", NULL, ROOM);
    /* Sizes: none, not enough for the path, for the result, just enough, too large. */
    for (i = 0; i <= 11; i++) {
        find(L"ab.txt", i);
        two("PathCchRemoveExtension", PathCchRemoveExtension, L"ab.txt", i);
        two("PathCchRemoveExtension", PathCchRemoveExtension, L"ab", i);
        three("PathCchRenameExtension", PathCchRenameExtension, L"ab.txt", L".longer", i);
        three("PathCchAddExtension", PathCchAddExtension, L"ab", L".longer", i);
        three("PathCchAddExtension", PathCchAddExtension, L"ab.txt", L".longer", i);
    }
    for (i = 0; i < 2; i++) {
        size_t cch = i ? 0x8001 : 0x8000;
        find(L"ab.txt", cch);
        two("PathCchRemoveExtension", PathCchRemoveExtension, L"ab.txt", cch);
        three("PathCchRenameExtension", PathCchRenameExtension, L"ab.txt", L".x", cch);
        three("PathCchAddExtension", PathCchAddExtension, L"ab", L".x", cch);
        two("PathCchStripPrefix", PathCchStripPrefix, L"\\\\?\\C:\\a", cch);
        four("PathCchAddBackslashEx", PathCchAddBackslashEx, L"ab", cch, 1);
        four("PathCchRemoveBackslashEx", PathCchRemoveBackslashEx, L"ab\\", cch, 1);
    }
    /* Extensions of 254 to 257 characters, the dot included; results past MAX_PATH. */
    for (i = 254; i <= 257; i++) {
        for (j = 0; j < i; j++)
            longer[j] = j ? L'e' : L'.';
        longer[i] = 0;
        three("PathCchAddExtension", PathCchAddExtension, L"a", longer, ROOM);
        three("PathCchRenameExtension", PathCchRenameExtension, L"a.b", longer, ROOM);
    }
    for (j = 0; j < 300; j++)
        longer[j] = L'p';
    longer[300] = 0;
    three("PathCchAddExtension", PathCchAddExtension, longer, L".x", ROOM);
    three("PathCchRenameExtension", PathCchRenameExtension, longer, L".x", ROOM);
    /* How long a path each takes: LENGTH characters, the last two `.x` for
       the ones that look for an extension. */
    {
        static const int lengths[] = {256, 257, 258, 259, 260, 261, 0};
        for (i = 0; lengths[i]; i++) {
            for (j = 0; j < lengths[i]; j++)
                longer[j] = L'p';
            longer[lengths[i]] = 0;
            three("PathCchAddExtension", PathCchAddExtension, longer, L"", ROOM);
            three("PathCchAddExtension", PathCchAddExtension, longer, L"x", ROOM);
            three("PathCchRenameExtension", PathCchRenameExtension, longer, L"x", ROOM);
            four("PathCchAddBackslashEx", PathCchAddBackslashEx, longer, ROOM, 1);
            longer[lengths[i] - 2] = L'.';
            find(longer, ROOM);
            two("PathCchRemoveExtension", PathCchRemoveExtension, longer, ROOM);
            three("PathCchRenameExtension", PathCchRenameExtension, longer, L"y", ROOM);
            three("PathCchRenameExtension", PathCchRenameExtension, longer, L"yyy", ROOM);
        }
        for (j = 0; j < 300; j++)
            longer[j] = j == 298 ? L'.' : L'p';
        longer[300] = 0;
        find(longer, ROOM);
        two("PathCchRemoveExtension", PathCchRemoveExtension, longer, ROOM);
        longer[299] = L'\\';
        four("PathCchRemoveBackslashEx", PathCchRemoveBackslashEx, longer, ROOM, 1);
        three("PathCchAddExtension", PathCchAddExtension, L"a", L"b", 0x7FFF);
    }
    {
        static const wchar_t *roots[] = {L"", L"a", L"a\\", L"\\", L"\\\\", L"C:\\", L"C:\\\\", L"\\\\\\", L"\\\\server\\", L"\\\\server\\share\\", L"\\\\server\\share\\\\", L"\\\\?\\UNC\\",
                                         L"\\\\?\\UNC\\s\\", L"\\\\?\\UNC\\s\\t\\", L"\\\\?\\a\\", L"\\\\.\\", L"\\\\.\\C:\\", L"\\\\?\\Volume{0}\\", L"\\a\\", 0};
        for (i = 0; roots[i]; i++) {
            four("PathCchRemoveBackslashEx", PathCchRemoveBackslashEx, roots[i], ROOM, 1);
            two("PathCchRemoveBackslash", PathCchRemoveBackslash, roots[i], ROOM);
            two("PathCchAddBackslash", PathCchAddBackslash, roots[i], ROOM);
        }
        for (i = 0; i < 5; i++) {
            two("PathCchAddBackslash", PathCchAddBackslash, L"ab", i);
            four("PathCchAddBackslashEx", PathCchAddBackslashEx, L"ab", i, 1);
            four("PathCchRemoveBackslashEx", PathCchRemoveBackslashEx, L"ab\\", i, 1);
            two("PathCchRemoveBackslash", PathCchRemoveBackslash, L"ab\\", i);
            two("PathCchStripPrefix", PathCchStripPrefix, L"C:\\a", i);
        }
        for (i = 5; i < 9; i++) {
            two("PathCchStripPrefix", PathCchStripPrefix, L"\\\\?\\C:\\a", i);
            two("PathCchStripPrefix", PathCchStripPrefix, L"\\\\?\\UNC\\s\\t", i);
        }
    }
    {
        static const wchar_t *slashes[] = {L"", L"a", L"a\\", L"a\\\\", L"a/", L"C:", L"C:\\", L"C:\\dir\\", L"\\", L"\\\\", L"\\\\server\\share\\", L"\\\\?\\C:\\", L"\\\\?\\", 0};
        for (i = 0; slashes[i]; i++) {
            size_t n = wcslen(slashes[i]) + 1;
            four("PathCchAddBackslashEx", PathCchAddBackslashEx, slashes[i], ROOM, 1);
            four("PathCchAddBackslashEx", PathCchAddBackslashEx, slashes[i], n, 1);
            four("PathCchAddBackslashEx", PathCchAddBackslashEx, slashes[i], ROOM, 0);
            four("PathCchRemoveBackslashEx", PathCchRemoveBackslashEx, slashes[i], ROOM, 1);
            four("PathCchRemoveBackslashEx", PathCchRemoveBackslashEx, slashes[i], ROOM, 0);
        }
    }
    {
        static const wchar_t *prefixed[] = {L"", L"C:\\a", L"\\\\?\\C:\\a", L"\\\\?\\C:", L"\\\\?\\a", L"\\\\?\\", L"\\\\?\\UNC\\server\\share", L"\\\\?\\unc\\s\\t",
                                            L"\\\\?\\UNC\\", L"\\\\?\\UNC", L"\\\\server\\share", L"\\\\?\\Volume{0}\\", L"\\\\.\\C:\\a", 0};
        for (i = 0; prefixed[i]; i++) {
            two("PathCchStripPrefix", PathCchStripPrefix, prefixed[i], ROOM);
            two("PathCchStripPrefix", PathCchStripPrefix, prefixed[i], wcslen(prefixed[i]) + 1);
        }
        two("PathCchStripPrefix", PathCchStripPrefix, L"\\\\?\\C:\\a", 4);
        two("PathCchStripPrefix", PathCchStripPrefix, L"\\\\?\\C:\\a", 0);
    }
    {
        static const wchar_t *plain[] = {L"", L"C:\\a\\.\\b\\..\\c", L"C:\\a\\..\\..", L"a\\..", L"C:", L"C:\\dir\\", L"C:\\a.", L"C:\\a...", L"\\\\?\\C:\\a\\..\\b", 0};
        static const ULONG flags[] = {0, 1, 0x20};
        for (i = 0; plain[i]; i++)
            for (j = 0; j < 3; j++)
                canonical(plain[i], flags[j]);
        for (j = 0; j < 300; j++)
            longer[j] = j == 0 ? L'C' : j == 1 ? L':' : j == 2 || j == 100 || j == 200 ? L'\\' : L'p';
        longer[300] = 0;
        for (j = 0; j < 3; j++)
            canonical(longer, flags[j]);
        for (j = 0; j < 3; j++) {
            combine(L"C:\\a", L"b", flags[j]);
            combine(L"C:\\a", L"..\\b", flags[j]);
            combine(L"C:\\a", L"D:\\b", flags[j]);
            combine(L"C:\\a", L"\\b", flags[j]);
            combine(L"C:\\a", L"", flags[j]);
            combine(L"C:\\a", NULL, flags[j]);
            combine(NULL, L"b", flags[j]);
            combine(NULL, NULL, flags[j]);
            combine(longer, L"b", flags[j]);
        }
    }
    return 0;
}
