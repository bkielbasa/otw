/* SHCreateDirectoryExW, SHCreateDirectoryExA and SHCreateDirectory
 * (ordinal 165) (#1863; KeePass 2.62's ShInstUtil.exe imports the first):
 * what each answers and what it leaves as the last error for a new path
 * of several missing folders, one that is there, a file, a path through a
 * file, a relative path, slashes, a trailing backslash, `..`, a drive
 * that is not there, an empty path, a bad name, a long path, a root; and
 * whether the folder is there afterwards. Paths are under C:\shdir1863
 * and printed relative to it (`~`).
 *
 *   cl /nologo /W3 /MT shdir1863.c shell32.lib
 */
#include <windows.h>
#include <shlobj.h>
#include <stdio.h>
#include <wchar.h>

#define BASE L"C:\\shdir1863"

typedef int(WINAPI *CreateDir)(HWND, LPCWSTR);

static const wchar_t *rel(const wchar_t *path) {
    size_t n = wcslen(BASE);
    return wcsncmp(path, BASE, n) == 0 ? path + n : path;
}

static void after(int ret, DWORD err, const wchar_t *path) {
    DWORD attr = path ? GetFileAttributesW(path) : INVALID_FILE_ATTRIBUTES;
    printf(" ret=%d err=%lu attr=%s\n", ret, err,
           attr == INVALID_FILE_ATTRIBUTES ? "none" : (attr & FILE_ATTRIBUTE_DIRECTORY) ? "dir" : "file");
}

static void w(const char *name, const wchar_t *path) {
    int ret;
    DWORD err;
    SetLastError(0xDEAD);
    ret = SHCreateDirectoryExW(NULL, path, NULL);
    err = GetLastError();
    printf("exw %s \"%ls\"", name, path ? rel(path) : L"(null)");
    after(ret, err, path);
}

static void ord(CreateDir fn, const char *name, const wchar_t *path) {
    int ret;
    DWORD err;
    SetLastError(0xDEAD);
    ret = fn(NULL, path);
    err = GetLastError();
    printf("ord165 %s \"%ls\"", name, path ? rel(path) : L"(null)");
    after(ret, err, path);
}

static void a(const char *name, const char *path) {
    int ret;
    DWORD err;
    wchar_t wide[MAX_PATH * 2];
    SetLastError(0xDEAD);
    ret = SHCreateDirectoryExA(NULL, path, NULL);
    err = GetLastError();
    MultiByteToWideChar(CP_ACP, 0, path, -1, wide, MAX_PATH * 2);
    printf("exa %s \"%ls\"", name, rel(wide));
    after(ret, err, wide);
}

static void cases(const char *kind, CreateDir fn) {
    wchar_t p[1024];
    wchar_t sub[16];
    HANDLE file;
    int i;
#define RUN(n, path) (fn ? ord(fn, n, path) : w(n, path))
    swprintf(sub, 16, L"\\%hs", kind);
    swprintf(p, 1024, BASE L"%ls", sub);
    CreateDirectoryW(p, NULL);
    swprintf(p, 1024, BASE L"%ls\\a\\b\\c", sub); RUN("new-three", p);
    RUN("again", p);
    swprintf(p, 1024, BASE L"%ls\\a\\d", sub); RUN("parent-there", p);
    swprintf(p, 1024, BASE L"%ls\\a", sub); RUN("parent-itself", p);
    swprintf(p, 1024, BASE L"%ls\\file.txt", sub);
    file = CreateFileW(p, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    CloseHandle(file);
    RUN("is-file", p);
    swprintf(p, 1024, BASE L"%ls\\file.txt\\x\\y", sub); RUN("through-file", p);
    RUN("relative", L"shdir1863-rel\\x");
    RUN("relative-dot", L".\\shdir1863-rel2");
    RUN("drive-relative", L"C:shdir1863-rel3");
    RUN("rooted-no-drive", L"\\shdir1863\\rooted\\x");
    swprintf(p, 1024, BASE L"%ls/fs/x", sub); RUN("slashes", p);
    swprintf(p, 1024, BASE L"%ls\\trail\\x\\", sub); RUN("trailing", p);
    swprintf(p, 1024, BASE L"%ls\\dbl\\\\x", sub); RUN("double-sep", p);
    swprintf(p, 1024, BASE L"%ls\\a\\..\\up\\x", sub); RUN("dotdot", p);
    swprintf(p, 1024, BASE L"%ls\\a\\.\\dot\\x", sub); RUN("dot", p);
    RUN("no-drive", L"Q:\\shdir1863\\x");
    RUN("empty", L"");
    swprintf(p, 1024, BASE L"%ls\\bad?name\\x", sub); RUN("bad-char", p);
    swprintf(p, 1024, BASE L"%ls\\bad:name", sub); RUN("bad-colon", p);
    swprintf(p, 1024, BASE L"%ls\\long", sub);
    for (i = 0; i < 25; i++) wcscat(p, L"\\abcdefghij");
    RUN("long-275", p);
    swprintf(p, 1024, BASE L"%ls\\l2", sub);
    for (i = 0; i < 22; i++) wcscat(p, L"\\abcdefghij");
    printf("len %d\n", (int)wcslen(p));
    RUN("long-250", p);
    for (i = 244; i <= 262; i++) {
        /* A path of exactly i characters: one new folder, its name
         * filling up to the length, in a folder that is there. */
        char label[16];
        int n;
        swprintf(p, 1024, BASE L"%ls\\n%d\\", sub, i);
        CreateDirectoryW(p, NULL);
        n = (int)wcslen(p);
        while (n < i) p[n++] = L'q';
        p[n] = 0;
        sprintf(label, "len-%d", i);
        RUN(label, p);
    }
    RUN("root", L"C:\\");
    RUN("drive-only", L"C:");
    swprintf(p, 1024, BASE L"%ls\\Sp ace \\x", sub); RUN("space-end", p);
    swprintf(p, 1024, BASE L"%ls\\dotend.\\x", sub); RUN("dot-end", p);
    swprintf(p, 1024, L"\\\\?\\" BASE L"%ls\\prefix\\x", sub); RUN("long-prefix", p);
#undef RUN
}

int main(void) {
    HMODULE shell = LoadLibraryW(L"shell32.dll");
    CreateDir ord165 = (CreateDir)GetProcAddress(shell, (LPCSTR)165);
    printf("pointer=%d ord165=%s\n", (int)sizeof(void *), ord165 ? "yes" : "no");
    CreateDirectoryW(BASE, NULL);
    /* Relative paths land in the probe's own folder. */
    SetCurrentDirectoryW(BASE);
    cases("w", NULL);
    if (ord165) cases("o", ord165);
    CreateDirectoryW(BASE L"\\a", NULL);
    a("new-three", "C:\\shdir1863\\a\\n\\m");
    a("again", "C:\\shdir1863\\a\\n\\m");
    a("relative", "shdir1863-rela\\x");
    a("empty", "");
    a("no-drive", "Q:\\x");
    return 0;
}
