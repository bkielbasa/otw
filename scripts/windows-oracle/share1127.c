/* Share modes, byte-range locks and the file's index through the other
 * names of one file (#1127): a hard link and a path through a symbolic
 * link to the file's folder. A holder opens the file by its own path with
 * one access and share mode; then, through each name: CreateFile to read,
 * to write, for attributes only and to delete (all sharing everything),
 * MoveFile and DeleteFile of a second hard link made for the try and of
 * the name the holder opened. Then a lock taken
 * through the file's path and tried through each name, and what
 * GetFileInformationByHandle says of each name (volume, index, links)
 * compared with the file's own.
 *
 * Each result is `ok` or `err N` (GetLastError).
 *
 * cl /nologo /W3 share1127.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <string.h>

#define DIR L"C:\\Share1127Dir"
#define VIA L"C:\\Share1127Via"
#define FILE0 DIR L"\\target.data"
#define LINK DIR L"\\hardlink.data"
#define SPARE DIR L"\\spare.data"
#define MOVED DIR L"\\moved.data"
#define OTHER DIR L"\\other.data"
#define ALL (FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)

static const char *res(BOOL ok) {
    static char buf[8][32];
    static int at;
    char *b = buf[at++ & 7];
    if (ok)
        strcpy(b, "ok");
    else
        sprintf(b, "err %lu", GetLastError());
    return b;
}

static const char *try_open(const wchar_t *path, DWORD access) {
    HANDLE h = CreateFileW(path, access, ALL, NULL, OPEN_EXISTING, 0, NULL);
    const char *r = res(h != INVALID_HANDLE_VALUE);
    if (h != INVALID_HANDLE_VALUE)
        CloseHandle(h);
    return r;
}

static void make(const wchar_t *path) {
    char zero[4096] = {0};
    DWORD n;
    HANDLE h = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(h, zero, sizeof zero, &n, NULL);
    CloseHandle(h);
}

struct name {
    const char *what;
    const wchar_t *path;
};

static const struct name names[] = {
    {"same-path", FILE0},
    {"hard-link", LINK},
    {"symlinked-folder", VIA L"\\target.data"},
    {"hard-link-in-symlinked-folder", VIA L"\\hardlink.data"},
    {"other-file", OTHER},
};
#define NAMES (sizeof names / sizeof names[0])

static void info(const char *what, const wchar_t *path, const BY_HANDLE_FILE_INFORMATION *own) {
    BY_HANDLE_FILE_INFORMATION i;
    HANDLE h = CreateFileW(path, GENERIC_READ, ALL, NULL, OPEN_EXISTING, 0, NULL);
    BOOL ok = GetFileInformationByHandle(h, &i);
    printf("%s: %s", what, res(ok));
    if (ok)
        printf(", volume %s, index %s, links %lu", i.dwVolumeSerialNumber == own->dwVolumeSerialNumber ? "same" : "other",
               i.nFileIndexHigh == own->nFileIndexHigh && i.nFileIndexLow == own->nFileIndexLow ? "same" : "other",
               i.nNumberOfLinks);
    printf("\n");
    CloseHandle(h);
}

int main(void) {
    static const struct {
        const char *what;
        DWORD access, share;
    } holders[] = {
        {"read, sharing nothing", GENERIC_READ, 0},
        {"read and write, sharing read", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ},
        {"read, sharing read and write (not delete)", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE},
        {"read, sharing everything", GENERIC_READ, ALL},
        {"attributes only, sharing nothing", 0, 0},
    };
    OSVERSIONINFOW v = {sizeof v};
    BY_HANDLE_FILE_INFORMATION own;
    HANDLE holder, h;
    size_t i, j;
    BOOL moved, deleted;
#pragma warning(suppress : 4996)
    GetVersionExW(&v);
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("Windows %lu.%lu.%lu\n", v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber);
    CreateDirectoryW(DIR, NULL);
    make(FILE0);
    make(OTHER);
    printf("hard link: %s\n", res(CreateHardLinkW(LINK, FILE0, NULL)));
    /* SYMBOLIC_LINK_FLAG_DIRECTORY | SYMBOLIC_LINK_FLAG_ALLOW_UNPRIVILEGED_CREATE */
    printf("symbolic link to the folder: %s\n", res(CreateSymbolicLinkW(VIA, DIR, 1 | 2)));

    for (i = 0; i < sizeof holders / sizeof holders[0]; i++) {
        printf("\n== holder opens the file to %s\n", holders[i].what);
        holder = CreateFileW(FILE0, holders[i].access, holders[i].share, NULL, OPEN_EXISTING, 0, NULL);
        printf("holder: open %s\n", res(holder != INVALID_HANDLE_VALUE));
        for (j = 0; j < NAMES; j++)
            printf("%s: read %s, write %s, attributes %s, delete-access %s\n", names[j].what,
                   try_open(names[j].path, GENERIC_READ), try_open(names[j].path, GENERIC_WRITE), try_open(names[j].path, 0),
                   try_open(names[j].path, DELETE));
        /* A second hard link, moved and deleted while the holder has the
         * file open by its own name. */
        printf("spare hard link: make %s", res(CreateHardLinkW(SPARE, FILE0, NULL)));
        printf(", move %s", res(MoveFileW(SPARE, MOVED)));
        printf(", delete %s", res(DeleteFileW(MOVED)));
        printf(", delete unmoved %s\n", res(DeleteFileW(SPARE)));
        DeleteFileW(MOVED);
        DeleteFileW(SPARE);
        /* The name the holder opened, moved (and moved back) and deleted. */
        moved = MoveFileW(FILE0, MOVED);
        printf("own name: move %s", res(moved));
        if (moved)
            printf(", move back %s", res(MoveFileW(MOVED, FILE0)));
        deleted = DeleteFileW(FILE0);
        printf(", delete %s\n", res(deleted));
        CloseHandle(holder);
        if (deleted) {
            /* (Gone when the holder closed: the file again, as it was.) */
            DeleteFileW(LINK);
            make(FILE0);
            printf("made again: hard link %s\n", res(CreateHardLinkW(LINK, FILE0, NULL)));
        }
    }

    printf("\n== an exclusive lock on bytes 0-15 through the file's path\n");
    holder = CreateFileW(FILE0, GENERIC_READ | GENERIC_WRITE, ALL, NULL, OPEN_EXISTING, 0, NULL);
    printf("holder: lock %s\n", res(LockFile(holder, 0, 0, 16, 0)));
    for (j = 0; j < NAMES; j++) {
        OVERLAPPED o = {0};
        char b[4];
        DWORD n = 0;
        BOOL locked, read;
        h = CreateFileW(names[j].path, GENERIC_READ | GENERIC_WRITE, ALL, NULL, OPEN_EXISTING, 0, NULL);
        locked = LockFile(h, 0, 0, 16, 0);
        printf("%s: lock %s", names[j].what, res(locked));
        if (locked)
            UnlockFile(h, 0, 0, 16, 0);
        o.Offset = 4;
        read = ReadFile(h, b, 4, &n, &o);
        printf(", read %s\n", res(read));
        CloseHandle(h);
    }
    CloseHandle(holder);

    printf("\n== GetFileInformationByHandle, against the file's own\n");
    h = CreateFileW(FILE0, GENERIC_READ, ALL, NULL, OPEN_EXISTING, 0, NULL);
    printf("own: %s", res(GetFileInformationByHandle(h, &own)));
    printf(", links %lu\n", own.nNumberOfLinks);
    for (j = 0; j < NAMES; j++)
        info(names[j].what, names[j].path, &own);
    info("second handle while the first is open", FILE0, &own);
    CloseHandle(h);
    printf("delete the hard link: %s\n", res(DeleteFileW(LINK)));
    info("same-path after the link is deleted", FILE0, &own);

    RemoveDirectoryW(VIA);
    DeleteFileW(FILE0);
    DeleteFileW(OTHER);
    RemoveDirectoryW(DIR);
    return 0;
}
