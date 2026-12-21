/* MoveFile, MoveFileEx and MoveFileWithProgress onto a name that is taken,
 * measured for #1199: with and without MOVEFILE_REPLACE_EXISTING, onto a
 * file, a read-only file, a hidden file, a directory, a file open with
 * several share modes; the moved file itself open; a directory moved; a
 * file moved onto its own name.
 *
 * Each case is set up afresh for each call: the moved name holds "S", a
 * file there holds "T". A line is the call's result (`ok` or `err N`,
 * GetLastError) and what is there after it: the moved name and the new
 * name, each `S`, `T`, `dir` or `-` (nothing).
 *
 * cl /nologo /W3 move1199.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <string.h>

#define DIR L"C:\\Move1199Dir"
#define FROM DIR L"\\from.data"
#define TO DIR L"\\to.data"
#define FROM_UPPER DIR L"\\FROM.DATA"
#define INNER TO L"\\inner.data"
#define FROMDIR DIR L"\\fromdir"
#define ALL (FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
#define RW (FILE_SHARE_READ | FILE_SHARE_WRITE)

enum target { NONE, FILE_T, READ_ONLY, HIDDEN, EMPTY_DIR, FULL_DIR };
enum source { SRC_FILE, SRC_DIR };

static void write_file(const wchar_t *path, char c) {
    DWORD n;
    HANDLE h = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(h, &c, 1, &n, NULL);
    CloseHandle(h);
}

static void clear(void) {
    /* (A directory moved to the new name keeps its file.) */
    const wchar_t *files[] = {FROM, INNER, TO L"\\x.data", TO, FROMDIR L"\\x.data"};
    size_t i;
    for (i = 0; i < sizeof files / sizeof files[0]; i++) {
        SetFileAttributesW(files[i], FILE_ATTRIBUTE_NORMAL);
        DeleteFileW(files[i]);
    }
    RemoveDirectoryW(TO);
    RemoveDirectoryW(FROMDIR);
    RemoveDirectoryW(FROM);
}

static void what(const wchar_t *path, char *out) {
    DWORD a = GetFileAttributesW(path), n = 0;
    char c = '?';
    HANDLE h;
    if (a == INVALID_FILE_ATTRIBUTES) {
        strcpy(out, "-");
        return;
    }
    if (a & FILE_ATTRIBUTE_DIRECTORY) {
        strcpy(out, "dir");
        return;
    }
    h = CreateFileW(path, GENERIC_READ, ALL, NULL, OPEN_EXISTING, 0, NULL);
    if (h != INVALID_HANDLE_VALUE) {
        ReadFile(h, &c, 1, &n, NULL);
        CloseHandle(h);
    }
    out[0] = c;
    out[1] = 0;
    if (a & FILE_ATTRIBUTE_READONLY)
        strcat(out, "(ro)");
}

static void setup(enum source s, enum target t) {
    clear();
    if (s == SRC_FILE)
        write_file(FROM, 'S');
    else {
        CreateDirectoryW(FROMDIR, NULL);
        write_file(FROMDIR L"\\x.data", 'S');
    }
    switch (t) {
    case NONE:
        break;
    case FILE_T:
        write_file(TO, 'T');
        break;
    case READ_ONLY:
        write_file(TO, 'T');
        SetFileAttributesW(TO, FILE_ATTRIBUTE_READONLY);
        break;
    case HIDDEN:
        write_file(TO, 'T');
        SetFileAttributesW(TO, FILE_ATTRIBUTE_HIDDEN);
        break;
    case EMPTY_DIR:
        CreateDirectoryW(TO, NULL);
        break;
    case FULL_DIR:
        CreateDirectoryW(TO, NULL);
        write_file(INNER, 'T');
        break;
    }
}

struct holder {
    int on_target; /* 0: none, 1: the new name, 2: the moved name */
    DWORD access, share;
};

static const struct {
    const char *name;
    int api; /* 0 MoveFile, 1 MoveFileEx, 2 MoveFileWithProgress */
    DWORD flags;
} calls[] = {
    {"MoveFile", 0, 0},
    {"MoveFileEx 0", 1, 0},
    {"MoveFileEx REPLACE", 1, MOVEFILE_REPLACE_EXISTING},
    {"MoveFileEx COPY", 1, MOVEFILE_COPY_ALLOWED},
    {"MoveFileWithProgress 0", 2, 0},
    {"MoveFileWithProgress REPLACE", 2, MOVEFILE_REPLACE_EXISTING},
};

static void one(const char *title, enum source s, enum target t, struct holder hold, const wchar_t *to_override) {
    size_t i;
    printf("%s\n", title);
    for (i = 0; i < sizeof calls / sizeof calls[0]; i++) {
        const wchar_t *from = s == SRC_FILE ? FROM : FROMDIR;
        const wchar_t *to = to_override ? to_override : TO;
        HANDLE h = INVALID_HANDLE_VALUE;
        BOOL ok;
        DWORD err;
        char a[16], b[16];
        setup(s, t);
        if (hold.on_target)
            h = CreateFileW(hold.on_target == 1 ? TO : FROM, hold.access, hold.share, NULL, OPEN_EXISTING, 0, NULL);
        if (hold.on_target && h == INVALID_HANDLE_VALUE)
            printf("  (holder not open: %lu)\n", GetLastError());
        SetLastError(0);
        if (calls[i].api == 0)
            ok = MoveFileW(from, to);
        else if (calls[i].api == 1)
            ok = MoveFileExW(from, to, calls[i].flags);
        else
            ok = MoveFileWithProgressW(from, to, NULL, NULL, calls[i].flags);
        err = GetLastError();
        if (h != INVALID_HANDLE_VALUE)
            CloseHandle(h);
        what(from, a);
        what(to_override ? to_override : TO, b);
        if (ok)
            printf("  %s: ok; from %s, to %s\n", calls[i].name, a, b);
        else
            printf("  %s: err %lu; from %s, to %s\n", calls[i].name, err, a, b);
    }
}

int main(void) {
    OSVERSIONINFOW v = {sizeof v};
    struct holder none = {0, 0, 0};
    struct holder to_rw = {1, GENERIC_READ, RW};
    struct holder to_all = {1, GENERIC_READ, ALL};
    struct holder to_delete_all = {1, DELETE, ALL};
    struct holder to_attr = {1, FILE_READ_ATTRIBUTES, 0};
    struct holder from_rw = {2, GENERIC_READ, RW};
    struct holder from_all = {2, GENERIC_READ, ALL};
#pragma warning(suppress : 4996)
    GetVersionExW(&v);
    setvbuf(stdout, NULL, _IONBF, 0);
    /* (Without a manifest GetVersionEx says 6.2.9200; the run names the
     * Windows.) */
    printf("Windows %lu.%lu.%lu\n", v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber);
    CreateDirectoryW(DIR, NULL);

    one("a file onto a free name", SRC_FILE, NONE, none, NULL);
    one("a file onto a file", SRC_FILE, FILE_T, none, NULL);
    one("a file onto a read-only file", SRC_FILE, READ_ONLY, none, NULL);
    one("a file onto a hidden file", SRC_FILE, HIDDEN, none, NULL);
    one("a file onto an empty directory", SRC_FILE, EMPTY_DIR, none, NULL);
    one("a file onto a directory with a file in it", SRC_FILE, FULL_DIR, none, NULL);
    one("a file onto a file open for read, sharing read and write", SRC_FILE, FILE_T, to_rw, NULL);
    one("a file onto a file open for read, sharing everything", SRC_FILE, FILE_T, to_all, NULL);
    one("a file onto a file open for delete, sharing everything", SRC_FILE, FILE_T, to_delete_all, NULL);
    one("a file onto a file open for attributes only, sharing nothing", SRC_FILE, FILE_T, to_attr, NULL);
    one("a file open for read, sharing read and write, onto a free name", SRC_FILE, NONE, from_rw, NULL);
    one("a file open for read, sharing read and write, onto a file", SRC_FILE, FILE_T, from_rw, NULL);
    one("a file open for read, sharing everything, onto a file", SRC_FILE, FILE_T, from_all, NULL);
    one("a directory onto a free name", SRC_DIR, NONE, none, NULL);
    one("a directory onto a file", SRC_DIR, FILE_T, none, NULL);
    one("a directory onto an empty directory", SRC_DIR, EMPTY_DIR, none, NULL);
    one("a file onto its own name", SRC_FILE, NONE, none, FROM);
    one("a file onto its own name in capitals", SRC_FILE, NONE, none, FROM_UPPER);

    clear();
    RemoveDirectoryW(DIR);
    return 0;
}
