// What BackupRead, BackupSeek and BackupWrite answer (#2926): a file's
// streams read at once and in pieces, with its security and an alternate
// stream, an empty file and a folder, seeks, ending early, wrong arguments;
// streams written, whole and in pieces, on NTFS and on FAT32.
//
//   backup2926.exe NAME       (in the folder to work in; NAME starts lines)
//
// A context is only "0" or "some".
//
//   cl /MT backup2926.c advapi32.lib
#include <windows.h>
#include <stdio.h>
#include <string.h>

static const char *fs;
static BYTE buf[70000];

static HANDLE file(const wchar_t *name, DWORD access, DWORD how)
{
    return CreateFileW(name, access, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, how, FILE_FLAG_BACKUP_SEMANTICS, NULL);
}
static DWORD put(const wchar_t *name, const char *text)
{
    DWORD n = 0;
    HANDLE h = file(name, GENERIC_WRITE, CREATE_ALWAYS);
    if (h == INVALID_HANDLE_VALUE) return GetLastError();
    WriteFile(h, text, (DWORD)strlen(text), &n, NULL);
    CloseHandle(h);
    return 0;
}
static void hex(const BYTE *p, DWORD n)
{
    DWORD i;
    for (i = 0; i < n && i < 80; i++) printf("%02x", p[i]);
    if (n > 80) printf("...");
}
static DWORD position(HANDLE h) { return SetFilePointer(h, 0, NULL, FILE_CURRENT); }

static BOOL rd(const char *what, HANDLE h, DWORD ask, BOOL abort, BOOL security, void **ctx, int show)
{
    DWORD n = 0x7777, e;
    BOOL r;
    memset(buf, 0xcc, sizeof buf);
    SetLastError(0xabcd);
    r = BackupRead(h, buf, ask, &n, abort, security, ctx);
    e = GetLastError();
    printf("%s %s: ret %d err %lu n %lu ctx %s pos %ld", fs, what, r, e, n, *ctx ? "some" : "0", (long)position(h));
    if (show && r && n && n != 0x7777) { printf(" data "); hex(buf, n); }
    printf("\n");
    return r && n && n != 0x7777;
}
// (The context is not NULL after it: the program forgets it. Used again it
// only answers 0 bytes.)
static void done(HANDLE h, void **ctx) { rd("abort", h, 0, TRUE, FALSE, ctx, 0); *ctx = NULL; }

// Every stream's header, by an ordinary walk in pieces.
static void walk(const char *what, const wchar_t *name, BOOL security)
{
    HANDLE h = file(name, GENERIC_READ | READ_CONTROL, OPEN_EXISTING);
    void *ctx = NULL;
    int i;
    if (h == INVALID_HANDLE_VALUE) { printf("%s walk %s: open %lu\n", fs, what, GetLastError()); return; }
    for (i = 0; i < 8; i++) {
        WIN32_STREAM_ID id;
        DWORD n = 0, low = 0, high = 0, head = FIELD_OFFSET(WIN32_STREAM_ID, cStreamName);
        BOOL r;
        SetLastError(0);
        r = BackupRead(h, (BYTE *)&id, head, &n, FALSE, security, &ctx);
        printf("%s walk %s %d: ret %d err %lu n %lu", fs, what, i, r, GetLastError(), n);
        if (!r || n < head) { printf("\n"); break; }
        printf(" id %lu attr %lu size %s name %lu", id.dwStreamId, id.dwStreamAttributes, id.dwStreamId == BACKUP_SECURITY_DATA ? "some" : id.Size.QuadPart == 11 ? "11" : id.Size.QuadPart == 5 ? "5" : id.Size.QuadPart == 0 ? "0" : "other", id.dwStreamNameSize);
        if (id.dwStreamNameSize) {
            wchar_t text[100] = {0};
            r = BackupRead(h, (BYTE *)text, id.dwStreamNameSize, &n, FALSE, security, &ctx);
            printf(" [%d %lu %ls]", r, n, text);
        }
        SetLastError(0);
        r = BackupSeek(h, 0xffffffff, 0x7fffffff, &low, &high, &ctx);
        printf(" skip ret %d err %lu moved %s\n", r, GetLastError(), id.dwStreamId == BACKUP_SECURITY_DATA ? "-" : low == id.Size.LowPart && high == 0 ? "size" : low == 0 && high == 0 ? "0" : "other");
    }
    BackupRead(h, NULL, 0, NULL, TRUE, FALSE, &ctx);
    CloseHandle(h);
}

static void reads(void)
{
    HANDLE h;
    void *ctx = NULL;
    DWORD low, high, n;
    BOOL r;
    put(L"plain.txt", "hello 12345");
    put(L"empty.txt", "");
    CreateDirectoryW(L"folder", NULL);
    printf("%s put a named stream: %lu\n", fs, (put(L"named.txt", "hello 12345"), put(L"named.txt:extra", "abcde")));

    h = file(L"plain.txt", GENERIC_READ, OPEN_EXISTING);
    rd("whole", h, 1000, FALSE, FALSE, &ctx, 1);
    rd("whole again", h, 1000, FALSE, FALSE, &ctx, 1);
    rd("whole thrice", h, 1000, FALSE, FALSE, &ctx, 1);
    rd("abort kept", h, 0, TRUE, FALSE, &ctx, 0);
    rd("after the abort", h, 1000, FALSE, FALSE, &ctx, 1);
    ctx = NULL;
    done(h, &ctx);
    CloseHandle(h);

    h = file(L"plain.txt", GENERIC_READ, OPEN_EXISTING);
    SetFilePointer(h, 6, NULL, FILE_BEGIN);
    rd("moved first", h, 1000, FALSE, FALSE, &ctx, 1);
    done(h, &ctx);
    SetFilePointer(h, 0, NULL, FILE_BEGIN);
    rd("pieces 7", h, 7, FALSE, FALSE, &ctx, 1);
    rd("pieces 13", h, 13, FALSE, FALSE, &ctx, 1);
    rd("pieces 0", h, 0, FALSE, FALSE, &ctx, 1);
    rd("pieces 4", h, 4, FALSE, FALSE, &ctx, 1);
    rd("pieces 4 more", h, 4, FALSE, FALSE, &ctx, 1);
    rd("pieces 4 last", h, 4, FALSE, FALSE, &ctx, 1);
    rd("pieces end", h, 4, FALSE, FALSE, &ctx, 1);
    done(h, &ctx);
    SetFilePointer(h, 0, NULL, FILE_BEGIN);
    rd("across 25", h, 25, FALSE, FALSE, &ctx, 1);
    rd("across the rest", h, 25, FALSE, FALSE, &ctx, 1);
    done(h, &ctx);
    CloseHandle(h);

    h = file(L"empty.txt", GENERIC_READ, OPEN_EXISTING);
    rd("empty", h, 1000, FALSE, FALSE, &ctx, 1);
    done(h, &ctx);
    CloseHandle(h);
    h = file(L"folder", GENERIC_READ, OPEN_EXISTING);
    rd("folder", h, 1000, FALSE, FALSE, &ctx, 1);
    done(h, &ctx);
    CloseHandle(h);
    h = file(L"named.txt", GENERIC_READ, OPEN_EXISTING);
    rd("named", h, 1000, FALSE, FALSE, &ctx, 1);
    rd("named again", h, 1000, FALSE, FALSE, &ctx, 1);
    done(h, &ctx);
    CloseHandle(h);

    walk("plain", L"plain.txt", FALSE);
    walk("plain security", L"plain.txt", TRUE);
    walk("empty security", L"empty.txt", TRUE);
    walk("named", L"named.txt", FALSE);
    walk("folder", L"folder", FALSE);
    walk("folder security", L"folder", TRUE);

    // Seeks.
    h = file(L"plain.txt", GENERIC_READ, OPEN_EXISTING);
#define SEEK(what, by) low = high = 0x7777; SetLastError(0xabcd); r = BackupSeek(h, by, 0, &low, &high, &ctx); \
    printf("%s seek %s: ret %d err %lu low %lu high %lu ctx %s\n", fs, what, r, GetLastError(), low, high, ctx ? "some" : "0")
    SEEK("without a read", 4);
    rd("seek header", h, 20, FALSE, FALSE, &ctx, 1);
    SEEK("4", 4);
    rd("seek 3 bytes", h, 3, FALSE, FALSE, &ctx, 1);
    SEEK("4 to the end", 4);
    SEEK("1 at the end", 1);
    rd("seek end", h, 20, FALSE, FALSE, &ctx, 1);
    done(h, &ctx);
    SetFilePointer(h, 0, NULL, FILE_BEGIN);
    rd("seek 7 of the header", h, 7, FALSE, FALSE, &ctx, 1);
    SEEK("in the header", 5);
    rd("seek after it", h, 40, FALSE, FALSE, &ctx, 1);
    done(h, &ctx);
    CloseHandle(h);

    // Wrong arguments.
    ctx = NULL; n = 0x7777; SetLastError(0xabcd);
    r = BackupRead(INVALID_HANDLE_VALUE, buf, 100, &n, FALSE, FALSE, &ctx);
    printf("%s no handle: ret %d err %lu n %lu ctx %s\n", fs, r, GetLastError(), n, ctx ? "some" : "0");
    ctx = NULL; n = 0x7777; SetLastError(0xabcd);
    r = BackupRead((HANDLE)0x1234, buf, 100, &n, FALSE, FALSE, &ctx);
    printf("%s bad handle: ret %d err %lu n %lu ctx %s\n", fs, r, GetLastError(), n, ctx ? "some" : "0");
    // (Without a place for the context it is an access violation.)
    h = file(L"plain.txt", GENERIC_WRITE, OPEN_EXISTING);
    ctx = NULL;
    rd("a handle without read", h, 100, FALSE, FALSE, &ctx, 1);
    done(h, &ctx);
    CloseHandle(h);
}

static void show(const char *what, const wchar_t *name)
{
    HANDLE h = file(name, GENERIC_READ, OPEN_EXISTING);
    DWORD n = 0;
    if (h == INVALID_HANDLE_VALUE) { printf("%s %s holds: open %lu\n", fs, what, GetLastError()); return; }
    ReadFile(h, buf, 200, &n, NULL);
    printf("%s %s holds: %lu [%.*s]\n", fs, what, n, (int)n, buf);
    CloseHandle(h);
}
static BOOL wr(const char *what, HANDLE h, const void *p, DWORD size, BOOL abort, void **ctx)
{
    DWORD n = 0x7777, e;
    BOOL r;
    SetLastError(0xabcd);
    r = BackupWrite(h, (BYTE *)p, size, &n, abort, FALSE, ctx);
    e = GetLastError();
    printf("%s write %s: ret %d err %lu n %lu ctx %s pos %ld\n", fs, what, r, e, n, *ctx ? "some" : "0", (long)position(h));
    if (abort) *ctx = NULL;
    return r;
}
static DWORD stream(BYTE *at, DWORD id, const wchar_t *name, const char *text, DWORD said)
{
    WIN32_STREAM_ID s = {0};
    DWORD head = FIELD_OFFSET(WIN32_STREAM_ID, cStreamName), named = name ? (DWORD)wcslen(name) * 2 : 0;
    s.dwStreamId = id;
    s.dwStreamAttributes = 0;
    s.Size.QuadPart = said;
    s.dwStreamNameSize = named;
    memcpy(at, &s, head);
    if (named) memcpy(at + head, name, named);
    memcpy(at + head + named, text, strlen(text));
    return head + named + (DWORD)strlen(text);
}
static void writes(void)
{
    HANDLE h;
    void *ctx = NULL;
    BYTE s[400];
    DWORD n;

    h = file(L"w1.txt", GENERIC_READ | GENERIC_WRITE, CREATE_ALWAYS);
    n = stream(s, BACKUP_DATA, NULL, "written", 7);
    wr("whole", h, s, n, FALSE, &ctx);
    wr("abort", h, NULL, 0, TRUE, &ctx);
    CloseHandle(h);
    show("w1", L"w1.txt");

    h = file(L"w1.txt", GENERIC_READ | GENERIC_WRITE, OPEN_EXISTING);
    n = stream(s, BACKUP_DATA, NULL, "abc", 3);
    wr("a shorter one", h, s, n, FALSE, &ctx);
    wr("abort", h, NULL, 0, TRUE, &ctx);
    CloseHandle(h);
    show("w1 after the shorter one", L"w1.txt");

    h = file(L"w2.txt", GENERIC_READ | GENERIC_WRITE, CREATE_ALWAYS);
    n = stream(s, BACKUP_DATA, NULL, "in pieces", 9);
    wr("pieces 7", h, s, 7, FALSE, &ctx);
    wr("pieces 16", h, s + 7, 16, FALSE, &ctx);
    wr("pieces rest", h, s + 23, n - 23, FALSE, &ctx);
    n = stream(s, BACKUP_ALTERNATE_DATA, L":extra:$DATA", "stream", 6);
    wr("a named stream", h, s, n, FALSE, &ctx);
    wr("abort", h, NULL, 0, TRUE, &ctx);
    CloseHandle(h);
    show("w2", L"w2.txt");
    show("w2 extra", L"w2.txt:extra");

    h = file(L"w3.txt", GENERIC_READ | GENERIC_WRITE, CREATE_ALWAYS);
    n = stream(s, 77, NULL, "unknown", 7);
    wr("an unknown stream", h, s, n, FALSE, &ctx);
    wr("abort", h, NULL, 0, TRUE, &ctx);
    n = stream(s, BACKUP_PROPERTY_DATA, NULL, "", 0);
    n += stream(s + n, BACKUP_DATA, NULL, "after", 5);
    wr("an empty stream and data", h, s, n, FALSE, &ctx);
    wr("abort", h, NULL, 0, TRUE, &ctx);
    CloseHandle(h);
    show("w3", L"w3.txt");

    h = file(L"w1.txt", GENERIC_READ, OPEN_EXISTING);
    n = stream(s, BACKUP_DATA, NULL, "no", 2);
    wr("without write", h, s, n, FALSE, &ctx);
    wr("abort", h, NULL, 0, TRUE, &ctx);
    CloseHandle(h);
    ctx = NULL;
    wr("bad handle", (HANDLE)0x1234, s, n, FALSE, &ctx);
    ctx = NULL;
    wr("bad handle abort", (HANDLE)0x1234, NULL, 0, TRUE, &ctx);
}

int main(int argc, char **argv)
{
    setvbuf(stdout, NULL, _IONBF, 0);
    fs = argc > 1 ? argv[1] : "?";
    reads();
    writes();
    printf("%s done\n", fs);
    return 0;
}
