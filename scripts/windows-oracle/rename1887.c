/* SetFileInformationByHandle(FileRenameInfo / FileRenameInfoEx), measured
 * for #1887: Qt's QSaveFile writes a temporary opened as
 * CreateFileW(GENERIC_READ | GENERIC_WRITE | DELETE, no sharing,
 * CREATE_NEW) and commits it by a rename of that open handle onto the
 * target (ReplaceIfExists TRUE, no root directory, the full path, the
 * buffer one WCHAR longer than the name). Cases: with and without
 * ReplaceIfExists, onto a free, a taken, a read-only name, a directory, a
 * file open elsewhere with and without FILE_SHARE_DELETE; the buffer's and
 * FileNameLength's sizes; a relative name, a root directory handle, the
 * \\?\ and \??\ forms; a handle without DELETE, a second handle to the
 * moved file; the Ex class with each flag; MoveFileExW of a file its own
 * program holds open without sharing.
 *
 * Each line: the case, the call's result (`ok` or `err N`, GetLastError)
 * and what is at the moved name and the new name after it (`S`, `T`, `dir`
 * or `-`; S the moved file's bytes, T the one there before). Run with no
 * argument in a fresh folder under %TEMP%; with an argument (a folder, on
 * another file system) there.
 *
 * cl /nologo /W3 rename1887.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <stddef.h>

#ifndef FileRenameInfoEx
#define FileRenameInfoEx ((FILE_INFO_BY_HANDLE_CLASS)22)
#endif

static wchar_t root[MAX_PATH];
static wchar_t from[MAX_PATH], to[MAX_PATH], other[MAX_PATH];
static BYTE buf[4096];

#define ALL (FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)

static void write_file(const wchar_t *path, const char *s) {
    DWORD n;
    HANDLE h = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(h, s, (DWORD)strlen(s), &n, NULL);
    CloseHandle(h);
}

static const char *what(const wchar_t *path) {
    static char out[4][64];
    static int k;
    char *o = out[k++ & 3];
    DWORD a = GetFileAttributesW(path), n = 0;
    HANDLE h;
    if (a == INVALID_FILE_ATTRIBUTES)
        return "-";
    if (a & FILE_ATTRIBUTE_DIRECTORY)
        return "dir";
    h = CreateFileW(path, GENERIC_READ, ALL, NULL, OPEN_EXISTING, 0, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        sprintf(o, "?%lu", GetLastError());
        return o;
    }
    ReadFile(h, o, 60, &n, NULL);
    o[n] = 0;
    CloseHandle(h);
    return o;
}

static void clear(void) {
    SetFileAttributesW(to, FILE_ATTRIBUTE_NORMAL);
    DeleteFileW(from);
    DeleteFileW(to);
    RemoveDirectoryW(to);
    DeleteFileW(other);
}

/* The moved file as Qt opens it: "S" in it. */
static HANDLE open_from(DWORD access, DWORD share) {
    DWORD n;
    HANDLE h = CreateFileW(from, access, share, NULL, CREATE_NEW, FILE_ATTRIBUTE_NORMAL, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        printf("  (open of the moved file: err %lu)\n", GetLastError());
        return h;
    }
    WriteFile(h, "S", 1, &n, NULL);
    FlushFileBuffers(h);
    return h;
}

/* A FILE_RENAME_INFO in buf: `first` its first DWORD (ReplaceIfExists in
 * the low byte, or the Ex class's Flags), the name, and the size Qt
 * passes (the name and a WCHAR more). */
static DWORD fill(DWORD first, HANDLE dir, const wchar_t *name) {
    FILE_RENAME_INFO *r = (FILE_RENAME_INFO *)buf;
    DWORD len = (DWORD)(wcslen(name) * sizeof(wchar_t));
    memset(buf, 0, sizeof buf);
    *(DWORD *)buf = first;
    r->RootDirectory = dir;
    r->FileNameLength = len;
    memcpy(r->FileName, name, len);
    return (DWORD)(offsetof(FILE_RENAME_INFO, FileName) + len + sizeof(wchar_t));
}

static void line(const char *label, BOOL ok, DWORD err) {
    if (ok)
        printf("%s: ok from=%s to=%s\n", label, what(from), what(to));
    else
        printf("%s: err %lu from=%s to=%s\n", label, err, what(from), what(to));
}

/* One rename of a fresh moved file opened as Qt does, then closed. */
static void qt_case(const char *label, int cls, DWORD first, int target, DWORD target_share) {
    HANDLE h, t = INVALID_HANDLE_VALUE;
    DWORD size;
    BOOL ok;
    clear();
    if (target == 1)
        write_file(to, "T");
    if (target == 2) {
        write_file(to, "T");
        SetFileAttributesW(to, FILE_ATTRIBUTE_READONLY);
    }
    if (target == 3)
        CreateDirectoryW(to, NULL);
    if (target_share != (DWORD)-1)
        t = CreateFileW(to, GENERIC_READ, target_share, NULL, OPEN_EXISTING, 0, NULL);
    h = open_from(GENERIC_READ | GENERIC_WRITE | DELETE, 0);
    size = fill(first, NULL, to);
    ok = SetFileInformationByHandle(h, cls == 22 ? FileRenameInfoEx : FileRenameInfo, buf, size);
    line(label, ok, GetLastError());
    if (t != INVALID_HANDLE_VALUE) {
        DWORD n = 0;
        char c = 0;
        SetFilePointer(t, 0, NULL, FILE_BEGIN);
        printf("  (the other handle on the new name reads %s: %c)\n", ReadFile(t, &c, 1, &n, NULL) && n ? "ok" : "nothing", n ? c : '-');
        CloseHandle(t);
    }
    CloseHandle(h);
    printf("  after close: from=%s to=%s\n", what(from), what(to));
}

static void sizes(void) {
    static const struct { const char *label; int delta; DWORD name_length; } c[] = {
        {"size name+0 (no terminator)", 0, 0}, {"size name-2", -2, 0}, {"size fixed part only", -1000, 0},
        {"size sizeof(FILE_RENAME_INFO)", -2000, 0}, {"size fixed-1", -3000, 0},
        {"FileNameLength 0", 2, 1}, {"FileNameLength odd", 2, 2}, {"FileNameLength past the buffer", 2, 3},
    };
    size_t i;
    for (i = 0; i < sizeof c / sizeof c[0]; i++) {
        HANDLE h;
        DWORD size, base = (DWORD)offsetof(FILE_RENAME_INFO, FileName);
        FILE_RENAME_INFO *r = (FILE_RENAME_INFO *)buf;
        BOOL ok;
        clear();
        write_file(to, "T");
        h = open_from(GENERIC_READ | GENERIC_WRITE | DELETE, 0);
        size = fill(1, NULL, to) - 2;
        if (c[i].delta == -1000)
            size = base;
        else if (c[i].delta == -2000)
            size = sizeof(FILE_RENAME_INFO);
        else if (c[i].delta == -3000)
            size = base - 1;
        else
            size += c[i].delta;
        if (c[i].name_length == 1)
            r->FileNameLength = 0;
        if (c[i].name_length == 2)
            r->FileNameLength -= 1;
        if (c[i].name_length == 3)
            r->FileNameLength += 64;
        ok = SetFileInformationByHandle(h, FileRenameInfo, buf, size);
        line(c[i].label, ok, GetLastError());
        CloseHandle(h);
    }
}

int main(int argc, char **argv) {
    HANDLE h, h2, dir;
    DWORD n, size;
    BOOL ok;
    wchar_t name[MAX_PATH], cwd[MAX_PATH];
    char c;
    wchar_t fs[64] = L"", vol[8];

    if (argc > 1) {
        MultiByteToWideChar(CP_ACP, 0, argv[1], -1, root, MAX_PATH);
    } else {
        GetTempPathW(MAX_PATH, root);
        wcscat(root, L"rename1887");
    }
    CreateDirectoryW(root, NULL);
    swprintf(from, MAX_PATH, L"%s\\from.ini.Ab1234", root);
    swprintf(to, MAX_PATH, L"%s\\to.ini", root);
    swprintf(other, MAX_PATH, L"%s\\other.ini", root);
    lstrcpynW(vol, root, 4);
    GetVolumeInformationW(vol, NULL, 0, NULL, NULL, NULL, fs, 64);
    printf("ptr=%u offsetof(FileName)=%u sizeof=%u fs=%ls\n", (unsigned)sizeof(void *),
           (unsigned)offsetof(FILE_RENAME_INFO, FileName), (unsigned)sizeof(FILE_RENAME_INFO), fs);

    /* Qt's own call, and its neighbours. */
    qt_case("qt replace=1 onto a file", 3, 1, 1, (DWORD)-1);
    qt_case("replace=1 onto a free name", 3, 1, 0, (DWORD)-1);
    qt_case("replace=0 onto a file", 3, 0, 1, (DWORD)-1);
    qt_case("replace=0 onto a free name", 3, 0, 0, (DWORD)-1);
    qt_case("replace=2 onto a file", 3, 2, 1, (DWORD)-1);
    qt_case("first dword 0x100 onto a file", 3, 0x100, 1, (DWORD)-1);
    qt_case("replace=1 onto a read-only file", 3, 1, 2, (DWORD)-1);
    qt_case("replace=1 onto a directory", 3, 1, 3, (DWORD)-1);
    qt_case("replace=1 onto a file open sharing all", 3, 1, 1, ALL);
    qt_case("replace=1 onto a file open sharing read+write", 3, 1, 1, FILE_SHARE_READ | FILE_SHARE_WRITE);

    /* The Ex class's flags. */
    qt_case("ex 0 onto a file", 22, 0, 1, (DWORD)-1);
    qt_case("ex REPLACE onto a file", 22, 1, 1, (DWORD)-1);
    qt_case("ex REPLACE|POSIX onto a file", 22, 3, 1, (DWORD)-1);
    qt_case("ex POSIX onto a file", 22, 2, 1, (DWORD)-1);
    qt_case("ex POSIX onto a free name", 22, 2, 0, (DWORD)-1);
    qt_case("ex REPLACE|POSIX onto a file open sharing all", 22, 3, 1, ALL);
    qt_case("ex REPLACE|POSIX onto a file open sharing read+write", 22, 3, 1, FILE_SHARE_READ | FILE_SHARE_WRITE);
    qt_case("ex REPLACE onto a file open sharing all", 22, 1, 1, ALL);
    qt_case("ex REPLACE onto a read-only file", 22, 1, 2, (DWORD)-1);
    qt_case("ex REPLACE|IGNORE_READONLY onto a read-only file", 22, 0x41, 2, (DWORD)-1);
    qt_case("ex REPLACE|POSIX onto a directory", 22, 3, 3, (DWORD)-1);
    qt_case("ex REPLACE|0x4", 22, 0x5, 1, (DWORD)-1);
    qt_case("ex REPLACE|0x8", 22, 0x9, 1, (DWORD)-1);
    qt_case("ex REPLACE|0x10", 22, 0x11, 1, (DWORD)-1);
    qt_case("ex REPLACE|0x20", 22, 0x21, 1, (DWORD)-1);
    qt_case("ex REPLACE|0x80", 22, 0x81, 1, (DWORD)-1);
    qt_case("ex REPLACE|0x100", 22, 0x101, 1, (DWORD)-1);
    qt_case("ex REPLACE|0x200", 22, 0x201, 1, (DWORD)-1);
    qt_case("ex REPLACE|0x80000000", 22, 0x80000001, 1, (DWORD)-1);

    sizes();

    /* The names. */
    {
        static const struct { const char *label; const wchar_t *prefix; int relative; } names[] = {
            {"name \\\\?\\ full path", L"\\\\?\\", 0}, {"name \\??\\ full path", L"\\??\\", 0},
            {"name with forward slashes", L"/", 0}, {"name relative to.ini, cwd elsewhere", L"", 1},
            {"name relative sub\\to.ini", L"", 2}, {"name ..\\rename1887\\to.ini", L"", 3},
        };
        size_t i;
        GetCurrentDirectoryW(MAX_PATH, cwd);
        for (i = 0; i < sizeof names / sizeof names[0]; i++) {
            wchar_t elsewhere[MAX_PATH], sub[MAX_PATH];
            clear();
            write_file(to, "T");
            swprintf(sub, MAX_PATH, L"%s\\sub", root);
            CreateDirectoryW(sub, NULL);
            h = open_from(GENERIC_READ | GENERIC_WRITE | DELETE, 0);
            if (names[i].relative == 1)
                wcscpy(name, L"to.ini");
            else if (names[i].relative == 2)
                wcscpy(name, L"sub\\to.ini");
            else if (names[i].relative == 3)
                wcscpy(name, L"..\\rename1887\\to.ini");
            else if (names[i].prefix[0] == L'/') {
                size_t k;
                wcscpy(name, to);
                for (k = 0; name[k]; k++)
                    if (name[k] == L'\\')
                        name[k] = L'/';
            } else
                swprintf(name, MAX_PATH, L"%s%s", names[i].prefix, to);
            /* The current folder: the temp folder's parent, not root. */
            swprintf(elsewhere, MAX_PATH, L"%s\\..", root);
            SetCurrentDirectoryW(elsewhere);
            size = fill(1, NULL, name);
            ok = SetFileInformationByHandle(h, FileRenameInfo, buf, size);
            line(names[i].label, ok, GetLastError());
            swprintf(elsewhere, MAX_PATH, L"%s\\..\\to.ini", root);
            swprintf(sub, MAX_PATH, L"%s\\sub\\to.ini", root);
            printf("  (in the current folder: %s; in root\\sub: %s)\n", what(elsewhere), what(sub));
            DeleteFileW(elsewhere);
            DeleteFileW(sub);
            swprintf(sub, MAX_PATH, L"%s\\sub", root);
            RemoveDirectoryW(sub);
            SetCurrentDirectoryW(cwd);
            CloseHandle(h);
        }
    }

    /* A root directory handle. */
    clear();
    write_file(to, "T");
    dir = CreateFileW(root, FILE_LIST_DIRECTORY | FILE_TRAVERSE, ALL, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
    h = open_from(GENERIC_READ | GENERIC_WRITE | DELETE, 0);
    size = fill(1, dir, L"to.ini");
    ok = SetFileInformationByHandle(h, FileRenameInfo, buf, size);
    line("root directory + relative name", ok, GetLastError());
    CloseHandle(h);
    clear();
    write_file(to, "T");
    h = open_from(GENERIC_READ | GENERIC_WRITE | DELETE, 0);
    size = fill(1, dir, to);
    ok = SetFileInformationByHandle(h, FileRenameInfo, buf, size);
    line("root directory + full path", ok, GetLastError());
    CloseHandle(h);
    CloseHandle(dir);

    /* A handle without DELETE. */
    clear();
    write_file(to, "T");
    h = open_from(GENERIC_READ | GENERIC_WRITE, 0);
    size = fill(1, NULL, to);
    ok = SetFileInformationByHandle(h, FileRenameInfo, buf, size);
    line("handle without DELETE", ok, GetLastError());
    CloseHandle(h);

    /* A second handle to the moved file (both sharing everything). */
    clear();
    write_file(to, "T");
    h = open_from(GENERIC_READ | GENERIC_WRITE | DELETE, ALL);
    h2 = CreateFileW(from, GENERIC_READ, ALL, NULL, OPEN_EXISTING, 0, NULL);
    size = fill(1, NULL, to);
    ok = SetFileInformationByHandle(h, FileRenameInfo, buf, size);
    line("second handle open sharing all", ok, GetLastError());
    n = 0;
    c = 0;
    printf("  (the second handle reads %s: %c)\n", ReadFile(h2, &c, 1, &n, NULL) && n ? "ok" : "nothing", n ? c : '-');
    CloseHandle(h2);
    CloseHandle(h);
    /* A second handle sharing no delete. */
    clear();
    write_file(to, "T");
    h = open_from(GENERIC_READ | GENERIC_WRITE | DELETE, ALL);
    h2 = CreateFileW(from, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
    if (h2 == INVALID_HANDLE_VALUE)
        printf("  (second handle without FILE_SHARE_DELETE: err %lu)\n", GetLastError());
    size = fill(1, NULL, to);
    ok = SetFileInformationByHandle(h, FileRenameInfo, buf, size);
    line("second handle sharing read+write", ok, GetLastError());
    CloseHandle(h2);
    CloseHandle(h);

    /* After the rename: the handle's name, a write through it, a second
     * rename, a delete of it. */
    clear();
    write_file(to, "T");
    h = open_from(GENERIC_READ | GENERIC_WRITE | DELETE, 0);
    size = fill(1, NULL, to);
    ok = SetFileInformationByHandle(h, FileRenameInfo, buf, size);
    line("rename then use", ok, GetLastError());
    name[0] = 0;
    GetFinalPathNameByHandleW(h, name, MAX_PATH, 0);
    printf("  (final path ends %ls)\n", wcsrchr(name, L'\\') ? wcsrchr(name, L'\\') : L"?");
    ok = WriteFile(h, "2", 1, &n, NULL);
    printf("  (write after: %s)\n", ok ? "ok" : "err");
    size = fill(1, NULL, other);
    ok = SetFileInformationByHandle(h, FileRenameInfo, buf, size);
    printf("  second rename: %s %lu to=%s other=%s\n", ok ? "ok" : "err", ok ? 0 : GetLastError(), what(to), what(other));
    {
        FILE_DISPOSITION_INFO d = {TRUE};
        ok = SetFileInformationByHandle(h, FileDispositionInfo, &d, sizeof d);
        printf("  disposition: %s\n", ok ? "ok" : "err");
    }
    CloseHandle(h);
    printf("  after close: from=%s to=%s other=%s\n", what(from), what(to), what(other));

    /* MoveFileExW of the file its program holds open, no sharing (Qt's
     * older commit). */
    clear();
    write_file(to, "T");
    h = open_from(GENERIC_READ | GENERIC_WRITE | DELETE, 0);
    ok = MoveFileExW(from, to, MOVEFILE_REPLACE_EXISTING);
    line("MoveFileExW REPLACE_EXISTING of the open file", ok, GetLastError());
    CloseHandle(h);
    ok = MoveFileExW(from, to, MOVEFILE_REPLACE_EXISTING);
    line("MoveFileExW REPLACE_EXISTING after close", ok, GetLastError());

    clear();
    RemoveDirectoryW(root);
    return 0;
}
