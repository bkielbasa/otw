/* The attributes CreateFileW gives a file, measured for #1242: each
 * FILE_ATTRIBUTE_* alone and combined in dwFlagsAndAttributes of a file
 * CREATE_NEW, CREATE_ALWAYS and OPEN_ALWAYS make; what CREATE_ALWAYS,
 * TRUNCATE_EXISTING, OPEN_ALWAYS and OPEN_EXISTING answer and do to a
 * file that is there with each attribute; a template handle's
 * attributes; writing through a handle that made a read-only file.
 *
 * Each result is `ok` or `err N` (GetLastError); `error E` is
 * GetLastError after a call that succeeded; `handle A` is
 * GetFileInformationByHandle's dwFileAttributes of the open handle,
 * `name A` GetFileAttributesW of the name while it is open, `closed A`
 * after the close (`gone N`: not there), `size S` its size then. One call
 * per printf: the compiler evaluates a call's arguments right to left.
 *
 * cl /nologo /W3 attr1242.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <string.h>

#define DIR L"C:\\Attr1242Dir"
#define FILE0 DIR L"\\target.data"
#define FILE1 DIR L"\\other.data"
#define TEMPLATE DIR L"\\template.data"
#define ALL (FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
#define RW (GENERIC_READ | GENERIC_WRITE)

static const char *res(BOOL ok) {
    static char buf[16][32];
    static int at;
    char *b = buf[at++ & 15];
    if (ok)
        strcpy(b, "ok");
    else
        sprintf(b, "err %lu", GetLastError());
    return b;
}

static void wipe(const wchar_t *path) {
    SetFileAttributesW(path, FILE_ATTRIBUTE_NORMAL);
    DeleteFileW(path);
}

/* FILE0 made anew with 64 bytes, then given `attributes`. */
static void make(const wchar_t *path, DWORD attributes) {
    char data[64];
    DWORD n;
    HANDLE h;
    wipe(path);
    h = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_NEW, 0, NULL);
    memset(data, 'x', sizeof data);
    WriteFile(h, data, sizeof data, &n, NULL);
    CloseHandle(h);
    SetFileAttributesW(path, attributes);
}

static void name(const char *label, const wchar_t *path) {
    WIN32_FILE_ATTRIBUTE_DATA data;
    if (!GetFileAttributesExW(path, GetFileExInfoStandard, &data)) {
        printf(", %s gone %lu", label, GetLastError());
        return;
    }
    printf(", %s %#lx", label, data.dwFileAttributes);
    if (!strcmp(label, "closed"))
        printf(", size %lu", data.nFileSizeLow);
}

/* The result of an open, then what the handle and the name say, then the
 * name once the handle closed. */
static void report(HANDLE h, const wchar_t *path) {
    BY_HANDLE_FILE_INFORMATION info;
    BOOL ok = h != INVALID_HANDLE_VALUE;
    DWORD error = GetLastError();
    printf("%s", res(ok));
    if (ok) {
        printf(" (error %lu)", error);
        if (GetFileInformationByHandle(h, &info))
            printf(", handle %#lx", info.dwFileAttributes);
        else
            printf(", handle err %lu", GetLastError());
        name("name", path);
        CloseHandle(h);
    }
    name("closed", path);
    printf("\n");
}

static const char *disposition(DWORD d) {
    switch (d) {
    case CREATE_NEW: return "CREATE_NEW";
    case CREATE_ALWAYS: return "CREATE_ALWAYS";
    case OPEN_EXISTING: return "OPEN_EXISTING";
    case OPEN_ALWAYS: return "OPEN_ALWAYS";
    case TRUNCATE_EXISTING: return "TRUNCATE_EXISTING";
    }
    return "?";
}

/* Attributes for a new file: each alone, combined, the ones a program
 * cannot set this way, and with file flags. */
static const DWORD given[] = {
    0, 0x1, 0x2, 0x4, 0x20, 0x80, 0x100, 0x2000,
    0x3, 0x6, 0x81, 0x82, 0x180, 0x102, 0x2001, 0x127, 0x2127,
    0x10, 0x40, 0x200, 0x400, 0x800, 0x1000, 0x4000, 0x8000, 0x10000,
    0x20000, 0x40000, 0x400000,
    0x08000002, 0x10000101, 0x80000001,
};

/* Attributes of a file that is there, and the ones the open gives. */
static const DWORD before[] = {0x80, 0x20, 0x2, 0x4, 0x6, 0x1, 0x100, 0x2000, 0x23, 0x2106};
static const DWORD again[] = {0, 0x80, 0x2, 0x4, 0x6, 0x1, 0x100, 0x2000, 0x27};
static const DWORD existing[] = {CREATE_ALWAYS, TRUNCATE_EXISTING, OPEN_ALWAYS, OPEN_EXISTING};
static const DWORD creating[] = {CREATE_NEW, CREATE_ALWAYS, OPEN_ALWAYS};

static void templated(const char *label, DWORD access, DWORD d, DWORD attributes, BOOL there) {
    HANDLE t = CreateFileW(TEMPLATE, access, ALL, NULL, OPEN_EXISTING, 0, NULL);
    HANDLE h;
    printf("template %s %s %#lx%s: ", label, disposition(d), attributes, there ? " over a file" : "");
    if (t == INVALID_HANDLE_VALUE) {
        printf("template %s\n", res(FALSE));
        return;
    }
    if (there)
        make(FILE0, 0x80);
    else
        wipe(FILE0);
    h = CreateFileW(FILE0, RW, ALL, NULL, d, attributes, t);
    report(h, FILE0);
    CloseHandle(t);
    wipe(FILE0);
}

int main(void) {
    size_t i, j, k;
    HANDLE h;
    DWORD n;
    BOOL ok;
    CreateDirectoryW(DIR, NULL);
    wipe(FILE0);
    wipe(FILE1);
    wipe(TEMPLATE);

    printf("# a new file\n");
    for (i = 0; i < sizeof given / sizeof *given; i++)
        for (j = 0; j < sizeof creating / sizeof *creating; j++) {
            wipe(FILE0);
            printf("new %s %#lx: ", disposition(creating[j]), given[i]);
            h = CreateFileW(FILE0, RW, ALL, NULL, creating[j], given[i], NULL);
            report(h, FILE0);
            wipe(FILE0);
        }

    printf("# a file that is there (64 bytes)\n");
    for (i = 0; i < sizeof before / sizeof *before; i++)
        for (j = 0; j < sizeof existing / sizeof *existing; j++)
            for (k = 0; k < sizeof again / sizeof *again; k++) {
                make(FILE0, before[i]);
                printf("there %#lx %s %#lx: ", GetFileAttributesW(FILE0), disposition(existing[j]), again[k]);
                h = CreateFileW(FILE0, RW, ALL, NULL, existing[j], again[k], NULL);
                report(h, FILE0);
                wipe(FILE0);
            }

    printf("# the same, opened for reading only\n");
    for (i = 0; i < sizeof before / sizeof *before; i++) {
        make(FILE0, before[i]);
        printf("there %#lx read CREATE_ALWAYS 0x2: ", GetFileAttributesW(FILE0));
        h = CreateFileW(FILE0, GENERIC_READ, ALL, NULL, CREATE_ALWAYS, 0x2, NULL);
        report(h, FILE0);
        make(FILE0, before[i]);
        printf("there %#lx read TRUNCATE_EXISTING 0: ", GetFileAttributesW(FILE0));
        h = CreateFileW(FILE0, GENERIC_READ, ALL, NULL, TRUNCATE_EXISTING, 0, NULL);
        report(h, FILE0);
        wipe(FILE0);
    }

    printf("# a template handle (template.data: read-only, hidden, temporary, not content indexed)\n");
    make(TEMPLATE, 0x2103);
    printf("template is %#lx\n", GetFileAttributesW(TEMPLATE));
    templated("read", GENERIC_READ, CREATE_NEW, 0, FALSE);
    templated("read", GENERIC_READ, CREATE_NEW, 0x4, FALSE);
    templated("read", GENERIC_READ, CREATE_NEW, 0x80, FALSE);
    templated("read", GENERIC_READ, CREATE_ALWAYS, 0, FALSE);
    templated("read", GENERIC_READ, CREATE_ALWAYS, 0, TRUE);
    templated("read", GENERIC_READ, CREATE_ALWAYS, 0x4, TRUE);
    templated("read", GENERIC_READ, OPEN_ALWAYS, 0, FALSE);
    templated("read", GENERIC_READ, OPEN_ALWAYS, 0, TRUE);
    templated("read", GENERIC_READ, OPEN_EXISTING, 0, TRUE);
    templated("read", GENERIC_READ, TRUNCATE_EXISTING, 0, TRUE);
    templated("attributes", FILE_READ_ATTRIBUTES, CREATE_NEW, 0, FALSE);
    templated("none", 0, CREATE_NEW, 0, FALSE);
    templated("write", GENERIC_WRITE | FILE_READ_ATTRIBUTES, CREATE_NEW, 0, FALSE);
    wipe(FILE0);
    printf("template bad CREATE_NEW 0: ");
    h = CreateFileW(FILE0, RW, ALL, NULL, CREATE_NEW, 0, (HANDLE)(ULONG_PTR)0x1234);
    report(h, FILE0);
    wipe(FILE0);
    wipe(TEMPLATE);

    printf("# a read-only file made for writing\n");
    wipe(FILE0);
    h = CreateFileW(FILE0, RW, ALL, NULL, CREATE_NEW, FILE_ATTRIBUTE_READONLY, NULL);
    printf("create %s", res(h != INVALID_HANDLE_VALUE));
    ok = WriteFile(h, "abcd", 4, &n, NULL);
    printf(", write %s", res(ok));
    ok = SetEndOfFile(h);
    printf(", set end %s", res(ok));
    {
        HANDLE w = CreateFileW(FILE0, GENERIC_WRITE, ALL, NULL, OPEN_EXISTING, 0, NULL);
        printf(", another open for writing %s", res(w != INVALID_HANDLE_VALUE));
        CloseHandle(w);
    }
    ok = DeleteFileW(FILE0);
    printf(", DeleteFile %s", res(ok));
    CloseHandle(h);
    name("closed", FILE0);
    printf("\n");
    wipe(FILE0);

    printf("# SetFileAttributes on a file made plainly\n");
    for (i = 0; i < sizeof given / sizeof *given; i++) {
        make(FILE0, 0x80);
        ok = SetFileAttributesW(FILE0, given[i]);
        printf("set %#lx: %s", given[i], res(ok));
        name("closed", FILE0);
        printf("\n");
        wipe(FILE0);
    }
    RemoveDirectoryW(DIR);
    return 0;
}
