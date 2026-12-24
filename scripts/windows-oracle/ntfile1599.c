/* ntfile1599.c (#1599): NtQueryInformationFile, NtQueryVolumeInformationFile,
 * NtFlushBuffersFile and NtSetInformationFile on the handles a program has:
 * a file, a directory, a named pipe's two ends, an anonymous pipe's two
 * ends, the console (CONIN$, CONOUT$), NUL; and what they answer for an
 * event, a handle that is none, a bad buffer, a length too small, a class
 * out of range. x64 and x86 (all through GetProcAddress of NTDLL).
 *
 * Lines (the temporary folder printed as <T>, without its drive; what
 * depends on the machine (times, ids, serials, free space) printed as
 * "set"/"0" or left out):
 *   q OBJ CLASS LEN: status S info I FIELDS
 *   v OBJ CLASS LEN: status S info I FIELDS     (volume classes)
 *   f OBJ: status S info I                      (NtFlushBuffersFile)
 *   s CASE: status S info I [after: ...]        (NtSetInformationFile)
 *   mode CASE: ...   access CASE: ...           (create options, access)
 *
 * cl /nologo /W3 /MT ntfile1599.c
 *
 * Rounds (an argument; at the end of the file): `sock1596` the same calls
 * and KERNEL32's on sockets (#1596), `link1657` hard links (#1657),
 * `link1680` symbolic links, junctions and links over UNC paths (#1680).
 */
#include <winsock2.h>
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

typedef struct { union { LONG Status; PVOID Pointer; } u; ULONG_PTR Information; } IOSB;
typedef struct { USHORT Length, MaximumLength; PWSTR Buffer; } USTR;
typedef struct { ULONG Length; HANDLE RootDirectory; USTR *ObjectName; ULONG Attributes; PVOID SecurityDescriptor, SecurityQualityOfService; } OBJATTR;

typedef LONG (NTAPI *query_t)(HANDLE, IOSB *, PVOID, ULONG, ULONG);
typedef LONG (NTAPI *flush_t)(HANDLE, IOSB *);
typedef LONG (NTAPI *open_t)(HANDLE *, ACCESS_MASK, OBJATTR *, IOSB *, ULONG, ULONG);

static query_t p_query, p_volume, p_set;
static flush_t p_flush;
static open_t p_open;

static WCHAR temp[MAX_PATH];     /* C:\...\Temp\ntf1599 (long names) */
static WCHAR temp_nodrive[MAX_PATH];
static unsigned char buf[4096];

static ULONG u32(const unsigned char *at) { ULONG v; memcpy(&v, at, 4); return v; }
static ULONGLONG u64(const unsigned char *at) { ULONGLONG v; memcpy(&v, at, 8); return v; }

/* A UTF-16 name of `bytes` bytes, the temporary folder as <T>. */
static void print_name(const unsigned char *at, ULONG bytes) {
    WCHAR name[1024];
    ULONG n = bytes / 2, i;
    size_t t = wcslen(temp_nodrive), d = wcslen(temp);
    if (n > 1000) n = 1000;
    memcpy(name, at, n * 2);
    name[n] = 0;
    printf(" name \"");
    i = 0;
    if (n >= t && _wcsnicmp(name, temp_nodrive, t) == 0) { printf("<T>"); i = (ULONG)t; }
    else if (n >= d && _wcsnicmp(name, temp, d) == 0) { printf("<T>"); i = (ULONG)d; }
    for (; i < n; i++) {
        if (name[i] >= 32 && name[i] < 127) putchar((char)name[i]); else printf("\\u%04x", name[i]);
    }
    printf("\"");
}

static int ptr8(void) { return sizeof(void *) == 8; }

/* The fields of `cls` that fit in `have` bytes. */
static void decode(ULONG cls, ULONG have) {
    const unsigned char *b = buf;
#define HAVE(n) (have >= (n))
    switch (cls) {
    case 4:
        if (HAVE(40)) printf(" times %s%s%s%s attributes %#lx", u64(b) ? "c" : "-", u64(b + 8) ? "a" : "-", u64(b + 16) ? "w" : "-", u64(b + 24) ? "h" : "-", u32(b + 32));
        break;
    case 5:
        if (HAVE(22)) printf(" alloc %llu eof %llu links %lu delete %u dir %u", u64(b), u64(b + 8), u32(b + 16), b[20], b[21]);
        break;
    case 6:
        if (HAVE(8)) printf(" index %s", u64(b) ? "set" : "0");
        break;
    case 7: case 8: case 16: case 17: case 43: case 71:
        if (HAVE(4)) printf(" value %#lx", u32(b));
        break;
    case 9: case 48:
        if (HAVE(4)) { printf(" length %lu", u32(b)); print_name(b + 4, min(u32(b), have - 4)); }
        break;
    case 14:
        if (HAVE(8)) printf(" offset %llu", u64(b));
        break;
    case 18:
        if (HAVE(40)) printf(" attributes %#lx", u32(b + 32));
        if (HAVE(64)) printf(" alloc %llu eof %llu links %lu delete %u dir %u", u64(b + 40), u64(b + 48), u32(b + 56), b[60], b[61]);
        if (HAVE(72)) printf(" index %s", u64(b + 64) ? "set" : "0");
        if (HAVE(80)) printf(" ea %#lx access %#lx", u32(b + 72), u32(b + 76));
        if (HAVE(88)) printf(" offset %llu", u64(b + 80));
        if (HAVE(96)) printf(" mode %#lx align %#lx", u32(b + 88), u32(b + 92));
        if (HAVE(100)) { printf(" length %lu", u32(b + 96)); print_name(b + 100, min(u32(b + 96), have - 100)); }
        break;
    case 22: {
        ULONG at = 0;
        while (at + 24 <= have) {
            printf(" [next %lu", u32(b + at));
            printf(" size %llu alloc %llu", u64(b + at + 8), u64(b + at + 16));
            print_name(b + at + 24, min(u32(b + at + 4), have - at - 24));
            printf("]");
            if (!u32(b + at)) break;
            at += u32(b + at);
        }
        break;
    }
    case 23:
        if (HAVE(8)) printf(" read %lu completion %lu", u32(b), u32(b + 4));
        break;
    case 24:
        if (HAVE(40)) printf(" type %lu config %lu max %lu cur %lu inq %lu avail %lu outq %lu wquota %lu state %lu end %lu",
            u32(b), u32(b + 4), u32(b + 8), u32(b + 12), u32(b + 16), u32(b + 20), u32(b + 24), u32(b + 28), u32(b + 32), u32(b + 36));
        break;
    case 34:
        if (HAVE(56)) printf(" times %s%s%s%s alloc %llu eof %llu attributes %#lx", u64(b) ? "c" : "-", u64(b + 8) ? "a" : "-", u64(b + 16) ? "w" : "-", u64(b + 24) ? "h" : "-", u64(b + 32), u64(b + 40), u32(b + 48));
        break;
    case 35:
        if (HAVE(8)) printf(" attributes %#lx tag %#lx", u32(b), u32(b + 4));
        break;
    case 47: {
        ULONG count = HAVE(4) ? u32(b) : 0, i, mine = 0;
        ULONG step = ptr8() ? 8 : 4, first = ptr8() ? 8 : 4;
        if (!HAVE(4)) break;
        for (i = 0; i < count && first + (i + 1) * step <= have; i++) {
            ULONGLONG pid = ptr8() ? u64(b + first + i * step) : u32(b + first + i * step);
            if (pid == GetCurrentProcessId()) mine++;
        }
        printf(" count %lu mine %lu", count, mine);
        break;
    }
    case 51:
        if (HAVE(1)) printf(" remote %u", b[0]);
        break;
    case 54:
        if (HAVE(10)) printf(" accessible %lu total %lu delete %u dir %u", u32(b), u32(b + 4), b[8], b[9]);
        break;
    case 59:
        if (HAVE(24)) printf(" serial %s id %s", u64(b) ? "set" : "0", (u64(b + 8) | u64(b + 16)) ? "set" : "0");
        break;
    case 68:
        if (HAVE(72)) printf(" id %s times %s%s%s%s alloc %llu eof %llu attributes %#lx tag %#lx links %lu access %#lx",
            u64(b) ? "set" : "0", u64(b + 8) ? "c" : "-", u64(b + 16) ? "a" : "-", u64(b + 24) ? "w" : "-", u64(b + 32) ? "h" : "-",
            u64(b + 40), u64(b + 48), u32(b + 56), u32(b + 60), u32(b + 64), u32(b + 68));
        break;
    /* Volume classes are offset by 1000. */
    case 1001:
        if (HAVE(18)) { printf(" time %s serial %s labellen %lu objects %u", u64(b) ? "set" : "0", u32(b + 8) ? "set" : "0", u32(b + 12), b[16]); }
        break;
    case 1003:
        if (HAVE(24)) printf(" total %s avail %s sectors %lu bytes %lu", u64(b) ? "set" : "0", u64(b + 8) ? "set" : "0", u32(b + 16), u32(b + 20));
        break;
    case 1004:
        if (HAVE(8)) printf(" type %#lx characteristics %#lx", u32(b), u32(b + 4));
        break;
    case 1005:
        if (HAVE(12)) { printf(" attributes %#lx maxname %lu length %lu", u32(b), u32(b + 4), u32(b + 8)); print_name(b + 12, min(u32(b + 8), have - 12)); }
        break;
    case 1007:
        if (HAVE(32)) printf(" total %s caller %s actual %s sectors %lu bytes %lu", u64(b) ? "set" : "0", u64(b + 8) ? "set" : "0", u64(b + 16) ? "set" : "0", u32(b + 24), u32(b + 28));
        break;
    case 1008:
        if (HAVE(64)) printf(" id %s", (u64(b) | u64(b + 8)) ? "set" : "0");
        break;
    case 1011:
        if (HAVE(28)) printf(" logical %lu atomic %lu perf %lu fsatomic %lu flags %#lx sector %lu partition %lu",
            u32(b), u32(b + 4), u32(b + 8), u32(b + 12), u32(b + 16), u32(b + 20), u32(b + 24));
        break;
    }
#undef HAVE
}

/* The bytes a call wrote: Information, or for an overflow the length. */
static ULONG written(LONG status, IOSB *io, ULONG len) {
    if (status < 0 && status != (LONG)0x80000005) return 0;
    return io->Information <= len ? (ULONG)io->Information : len;
}

static void query(const char *obj, HANDLE h, ULONG cls, ULONG len) {
    IOSB io;
    LONG s;
    memset(buf, 0xCC, sizeof buf);
    io.u.Status = 0x1111; io.Information = 0x2222;
    s = p_query(h, &io, buf, len, cls);
    printf("q %s %lu %lu: status %#lx io %#lx info %#llx", obj, cls, len, s, io.u.Status, (ULONGLONG)io.Information);
    if (s >= 0 || s == (LONG)0x80000005) decode(cls, written(s, &io, len));
    printf("\n");
}

static void volume(const char *obj, HANDLE h, ULONG cls, ULONG len) {
    IOSB io;
    LONG s;
    memset(buf, 0xCC, sizeof buf);
    io.u.Status = 0x1111; io.Information = 0x2222;
    s = p_volume(h, &io, buf, len, cls);
    printf("v %s %lu %lu: status %#lx io %#lx info %#llx", obj, cls, len, s, io.u.Status, (ULONGLONG)io.Information);
    if (s >= 0 || s == (LONG)0x80000005) decode(1000 + cls, written(s, &io, len));
    printf("\n");
}

/* A flush of a pipe end whose written bytes wait to be read waits for
 * them: on a thread of its own, given 2 s. */
static HANDLE flush_handle;
static IOSB flush_io;
static volatile LONG flush_status;

static DWORD WINAPI flush_thread(LPVOID unused) {
    (void)unused;
    flush_status = p_flush(flush_handle, &flush_io);
    return 0;
}

static void flush(const char *obj, HANDLE h) {
    HANDLE t;
    flush_handle = h;
    flush_io.u.Status = 0x1111; flush_io.Information = 0x2222;
    t = CreateThread(NULL, 0, flush_thread, NULL, 0, NULL);
    if (WaitForSingleObject(t, 2000) != WAIT_OBJECT_0) {
        printf("f %s: waits\n", obj);
        TerminateThread(t, 0);
    } else {
        printf("f %s: status %#lx io %#lx info %#llx\n", obj, flush_status, flush_io.u.Status, (ULONGLONG)flush_io.Information);
    }
    CloseHandle(t);
}

static DWORD WINAPI watchdog(LPVOID unused) {
    (void)unused;
    Sleep(120000);
    printf("watchdog: stuck\n");
    fflush(stdout);
    ExitProcess(3);
}

static LONG set(const char *what, HANDLE h, void *info, ULONG len, ULONG cls) {
    IOSB io;
    LONG s;
    io.u.Status = 0x1111; io.Information = 0x2222;
    s = p_set(h, &io, info, len, cls);
    printf("s %s: status %#lx io %#lx info %#llx", what, s, io.u.Status, (ULONGLONG)io.Information);
    return s;
}

/* One query's fields, after a set, on the same line. */
static void after(HANDLE h, ULONG cls) {
    IOSB io;
    LONG s;
    memset(buf, 0xCC, sizeof buf);
    s = p_query(h, &io, buf, sizeof buf, cls);
    printf(" | %lu: %#lx", cls, s);
    if (s >= 0) decode(cls, (ULONG)io.Information);
}

static const ULONG CLASSES[] = { 4, 5, 6, 7, 8, 9, 14, 16, 17, 18, 22, 23, 24, 34, 35, 43, 47, 48, 51, 54, 59, 68, 71 };
#define NCLASSES (sizeof CLASSES / sizeof CLASSES[0])
static const ULONG VOLUMES[] = { 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11 };
#define NVOLUMES (sizeof VOLUMES / sizeof VOLUMES[0])

static void every(const char *obj, HANDLE h) {
    size_t i;
    for (i = 0; i < NCLASSES; i++) query(obj, h, CLASSES[i], sizeof buf);
    for (i = 0; i < NVOLUMES; i++) volume(obj, h, VOLUMES[i], sizeof buf);
    flush(obj, h);
}

static HANDLE file_at(const WCHAR *name, DWORD access, DWORD share, DWORD disposition, DWORD flags) {
    WCHAR path[MAX_PATH];
    swprintf(path, MAX_PATH, L"%s\\%s", temp, name);
    return CreateFileW(path, access, share, NULL, disposition, flags, NULL);
}

/* \??\<temp>\name in a static buffer: a FILE_RENAME/LINK_INFORMATION of
 * `cls`'s layout (ReplaceIfExists or Flags, RootDirectory, length, name). */
static ULONG rename_info(const WCHAR *name, ULONG flags_or_replace, int ex) {
    static WCHAR path[MAX_PATH];
    ULONG at = ptr8() ? 16 : 8, len;
    swprintf(path, MAX_PATH, L"\\??\\%s\\%s", temp, name);
    len = (ULONG)wcslen(path) * 2;
    memset(buf, 0, sizeof buf);
    if (ex) memcpy(buf, &flags_or_replace, 4); else buf[0] = (unsigned char)flags_or_replace;
    memcpy(buf + at, &len, 4);
    memcpy(buf + at + 4, path, len);
    return at + 4 + len;
}

static void sets(void) {
    HANDLE h, h2, port;
    LONGLONG v;
    ULONG u, len;
    char one;
    DWORD n;
    LONG s;
    /* Position (14) on a synchronous file: where reads go on. */
    h = file_at(L"s.txt", GENERIC_READ | GENERIC_WRITE | DELETE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, CREATE_ALWAYS, 0);
    WriteFile(h, "0123456789", 10, &n, NULL);
    v = 7;
    set("position 7", h, &v, 8, 14); after(h, 14);
    one = 0; ReadFile(h, &one, 1, &n, NULL);
    printf(" | read %c", one); after(h, 14); printf("\n");
    v = -1; set("position -1", h, &v, 8, 14); after(h, 14); printf("\n");
    v = 1LL << 40; set("position 2^40", h, &v, 8, 14); after(h, 14); printf("\n");
    v = 3; set("position len 7", h, &v, 7, 14); printf("\n");
    v = 3; set("position len 9", h, &v, 9, 14); after(h, 14); printf("\n");
    /* Mode (16). */
    u = 0x24; set("mode 0x24", h, &u, 4, 16); after(h, 16); printf("\n");
    u = 0x22; set("mode 0x22", h, &u, 4, 16); after(h, 16); printf("\n");
    u = 0x10; set("mode 0x10", h, &u, 4, 16); after(h, 16); printf("\n");
    u = 0x8; set("mode 0x8", h, &u, 4, 16); after(h, 16); printf("\n");
    u = 0x1000; set("mode 0x1000", h, &u, 4, 16); after(h, 16); printf("\n");
    u = 0x20; set("mode 0x20", h, &u, 4, 16); after(h, 16); printf("\n");
    /* End of file (20), allocation (19). */
    v = 5; set("eof 5", h, &v, 8, 20); after(h, 5); after(h, 14); printf("\n");
    v = 20; set("eof 20", h, &v, 8, 20); after(h, 5); printf("\n");
    v = 8192; set("alloc 8192", h, &v, 8, 19); after(h, 5); printf("\n");
    v = 3; set("alloc 3", h, &v, 8, 19); after(h, 5); printf("\n");
    v = 10; set("eof 10", h, &v, 8, 20); after(h, 5); printf("\n");
    /* Basic (4): attributes, a time of -1 and 0 (kept). */
    memset(buf + 512, 0, 40); u = FILE_ATTRIBUTE_HIDDEN; memcpy(buf + 512 + 32, &u, 4);
    set("basic hidden", h, buf + 512, 40, 4); after(h, 4); printf("\n");
    memset(buf + 512, 0, 40); u = FILE_ATTRIBUTE_NORMAL; memcpy(buf + 512 + 32, &u, 4);
    set("basic normal", h, buf + 512, 40, 4); after(h, 4); printf("\n");
    memset(buf + 512, 0, 40); u = FILE_ATTRIBUTE_DIRECTORY; memcpy(buf + 512 + 32, &u, 4);
    set("basic directory", h, buf + 512, 40, 4); after(h, 4); printf("\n");
    memset(buf + 512, 0, 40);
    set("basic len 36", h, buf + 512, 36, 4); printf("\n");
    /* Disposition (13) and its Ex (64). */
    one = 1; set("disposition 1", h, &one, 1, 13); after(h, 5); after(h, 54); printf("\n");
    one = 0; set("disposition 0", h, &one, 1, 13); after(h, 5); printf("\n");
    u = 1; set("dispositionex 1", h, &u, 4, 64); after(h, 5); printf("\n");
    u = 0; set("dispositionex 0", h, &u, 4, 64); after(h, 5); printf("\n");
    /* Link (11): a second name. */
    len = rename_info(L"s-link.txt", 0, 0); set("link", h, buf, len, 11); after(h, 5); after(h, 54); printf("\n");
    len = rename_info(L"s-link.txt", 0, 0); set("link again", h, buf, len, 11); printf("\n");
    len = rename_info(L"s-link.txt", 1, 0); set("link replace", h, buf, len, 11); after(h, 5); printf("\n");
    /* Rename (10), RenameEx (65). */
    len = rename_info(L"s2.txt", 0, 0); set("rename s2", h, buf, len, 10); after(h, 9); printf("\n");
    len = rename_info(L"s-link.txt", 0, 0); set("rename onto link", h, buf, len, 10); after(h, 9); printf("\n");
    len = rename_info(L"s-link.txt", 1, 0); set("rename onto link replace", h, buf, len, 10); after(h, 9); after(h, 5); printf("\n");
    len = rename_info(L"s3.txt", 0, 1); set("renameex s3", h, buf, len, 65); after(h, 9); printf("\n");
    len = rename_info(L"s3.txt", 0, 0); set("rename len 4", h, buf, 4, 10); printf("\n");
    /* Valid data length (39). */
    v = 4; set("vdl 4", h, &v, 8, 39); printf("\n");
    /* A query-only class, a class out of range. */
    set("standard", h, buf, 24, 5); printf("\n");
    set("class 0", h, buf, 24, 0); printf("\n");
    set("class 200", h, buf, 24, 200); printf("\n");
    /* Completion (30) and the notification modes (41) on an overlapped file. */
    h2 = file_at(L"o.txt", GENERIC_READ | GENERIC_WRITE, 7, CREATE_ALWAYS, FILE_FLAG_OVERLAPPED);
    port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 0);
    memset(buf + 512, 0, 16);
    memcpy(buf + 512, &port, sizeof port);
    v = 0x99; memcpy(buf + 512 + sizeof(void *), &v, sizeof(void *));
    set("completion", h2, buf + 512, 2 * sizeof(void *), 30); printf("\n");
    set("completion again", h2, buf + 512, 2 * sizeof(void *), 30); printf("\n");
    set("completion short", h2, buf + 512, 2 * sizeof(void *) - 1, 30); printf("\n");
    u = 1; set("iocn 1", h2, &u, 4, 41); after(h2, 41); printf("\n");
    u = 3; set("iocn 3", h2, &u, 4, 41); after(h2, 41); printf("\n");
    u = 8; set("iocn 8", h2, &u, 4, 41); printf("\n");
    u = 16; set("iocn 16", h2, &u, 4, 41); printf("\n");
    memset(buf + 512, 0, 16);
    set("completion of none", h, buf + 512, 2 * sizeof(void *), 30); printf("\n");
    /* Position on the overlapped file after a read at an offset. */
    {
        OVERLAPPED o;
        char bytes[4];
        memset(&o, 0, sizeof o);
        WriteFile(h2, "abcdefgh", 8, &n, &o);
        GetOverlappedResult(h2, &o, &n, TRUE);
        memset(&o, 0, sizeof o);
        o.Offset = 2;
        o.hEvent = CreateEventW(NULL, TRUE, FALSE, NULL);
        if (!ReadFile(h2, bytes, 3, &n, &o)) GetOverlappedResult(h2, &o, &n, TRUE);
        printf("s overlapped read 3 at 2: read %lu", n); after(h2, 14); printf("\n");
        v = 6; set("overlapped position 6", h2, &v, 8, 14); after(h2, 14); printf("\n");
    }
    CloseHandle(h2);
    /* Pipe (23). */
    {
        HANDLE srv = CreateNamedPipeW(L"\\\\.\\pipe\\ntf1599s", PIPE_ACCESS_DUPLEX, PIPE_TYPE_MESSAGE | PIPE_READMODE_BYTE | PIPE_WAIT, 2, 512, 512, 0, NULL);
        HANDLE cli = CreateFileW(L"\\\\.\\pipe\\ntf1599s", GENERIC_READ | GENERIC_WRITE | FILE_WRITE_ATTRIBUTES, 0, NULL, OPEN_EXISTING, 0, NULL);
        HANDLE r, w;
        ULONG pipe[2];
        pipe[0] = 1; pipe[1] = 0; set("pipe cli message", cli, pipe, 8, 23); after(cli, 23); printf("\n");
        pipe[0] = 0; pipe[1] = 1; set("pipe cli nowait", cli, pipe, 8, 23); after(cli, 23); printf("\n");
        pipe[0] = 1; pipe[1] = 1; set("pipe srv message nowait", srv, pipe, 8, 23); after(srv, 23); printf("\n");
        pipe[0] = 2; pipe[1] = 0; set("pipe srv mode 2", srv, pipe, 8, 23); printf("\n");
        pipe[0] = 0; pipe[1] = 0; set("pipe srv len 4", srv, pipe, 4, 23); printf("\n");
        CreatePipe(&r, &w, NULL, 0);
        pipe[0] = 1; pipe[1] = 0; set("pipe anon read message", r, pipe, 8, 23); after(r, 23); printf("\n");
        pipe[0] = 0; pipe[1] = 1; set("pipe anon read nowait", r, pipe, 8, 23); after(r, 23); printf("\n");
        pipe[0] = 0; pipe[1] = 0; set("pipe file", h, pipe, 8, 23); printf("\n");
        CloseHandle(r); CloseHandle(w); CloseHandle(cli); CloseHandle(srv);
    }
    CloseHandle(port);
    /* A read-only handle's sets. */
    h2 = file_at(L"s3.txt", GENERIC_READ, 7, OPEN_EXISTING, 0);
    v = 1; set("readonly eof", h2, &v, 8, 20); printf("\n");
    v = 1; set("readonly position", h2, &v, 8, 14); printf("\n");
    one = 1; set("readonly disposition", h2, &one, 1, 13); printf("\n");
    memset(buf + 512, 0, 40);
    set("readonly basic", h2, buf + 512, 40, 4); printf("\n");
    s = 0;
    CloseHandle(h2);
    /* The rest: DELETE_ON_CLOSE through disposition, then gone. */
    one = 1; set("disposition at end", h, &one, 1, 13); printf("\n");
    CloseHandle(h);
    {
        WCHAR path[MAX_PATH];
        swprintf(path, MAX_PATH, L"%s\\s3.txt", temp);
        printf("s after close: s3 exists %d\n", GetFileAttributesW(path) != INVALID_FILE_ATTRIBUTES);
    }
    (void)s;
}

static void modes(void) {
    static const struct { const char *name; DWORD flags; } M[] = {
        { "sync", 0 }, { "overlapped", FILE_FLAG_OVERLAPPED }, { "writethrough", FILE_FLAG_WRITE_THROUGH },
        { "sequential", FILE_FLAG_SEQUENTIAL_SCAN }, { "random", FILE_FLAG_RANDOM_ACCESS }, { "nobuffering", FILE_FLAG_NO_BUFFERING },
        { "deleteonclose", FILE_FLAG_DELETE_ON_CLOSE }, { "overlapped+writethrough", FILE_FLAG_OVERLAPPED | FILE_FLAG_WRITE_THROUGH },
    };
    static const struct { const char *name; DWORD access; } A[] = {
        { "0", 0 }, { "generic_read", GENERIC_READ }, { "generic_write", GENERIC_WRITE }, { "read_write", GENERIC_READ | GENERIC_WRITE },
        { "generic_all", GENERIC_ALL }, { "generic_execute", GENERIC_EXECUTE }, { "read_attributes", FILE_READ_ATTRIBUTES },
        { "read_data", FILE_READ_DATA }, { "delete_read_data", DELETE | FILE_READ_DATA }, { "maximum_allowed", MAXIMUM_ALLOWED },
        { "append_data", FILE_APPEND_DATA }, { "synchronize", SYNCHRONIZE },
    };
    size_t i;
    HANDLE h;
    IOSB io;
    for (i = 0; i < sizeof M / sizeof M[0]; i++) {
        h = file_at(L"m.txt", GENERIC_READ | GENERIC_WRITE, 7, OPEN_ALWAYS, M[i].flags);
        printf("mode %s:", M[i].name);
        after(h, 16); after(h, 8); printf("\n");
        CloseHandle(h);
    }
    for (i = 0; i < sizeof A / sizeof A[0]; i++) {
        h = file_at(L"m.txt", A[i].access, 7, OPEN_ALWAYS, 0);
        printf("access %s:", A[i].name);
        if (h == INVALID_HANDLE_VALUE) { printf(" error %lu\n", GetLastError()); continue; }
        after(h, 8); after(h, 16); printf("\n");
        CloseHandle(h);
    }
    /* NtOpenFile with each synchronous option. */
    {
        static const ULONG O[] = { 0, 0x10, 0x20, 0x20 | 0x4, 0x20 | 0x2, 0x10 | 0x8, 0x20 | 0x40 };
        WCHAR path[MAX_PATH];
        USTR name;
        OBJATTR oa;
        LONG s;
        swprintf(path, MAX_PATH, L"\\??\\%s\\m.txt", temp);
        name.Buffer = path; name.Length = (USHORT)(wcslen(path) * 2); name.MaximumLength = name.Length + 2;
        memset(&oa, 0, sizeof oa); oa.Length = sizeof oa; oa.ObjectName = &name; oa.Attributes = 0x40;
        for (i = 0; i < sizeof O / sizeof O[0]; i++) {
            s = p_open(&h, GENERIC_READ | SYNCHRONIZE, &oa, &io, 7, O[i]);
            printf("mode ntopen %#lx: %#lx", O[i], s);
            if (s >= 0) { after(h, 16); after(h, 8); CloseHandle(h); }
            printf("\n");
        }
        s = p_open(&h, FILE_READ_ATTRIBUTES, &oa, &io, 7, 0x20);
        printf("access ntopen read_attributes:");
        if (s >= 0) { after(h, 8); CloseHandle(h); }
        printf(" %#lx\n", s);
    }
}

static void sock1596(void);
static void link1657(void);
static void link1680(void);
void link1680u(void);
void link1680p(void);

int main(int argc, char **argv) {
    HMODULE nt = GetModuleHandleW(L"ntdll.dll");
    HANDLE file, dir, srv, cli, ar, aw, conin, conout, nul, ev;
    WCHAR raw[MAX_PATH];
    DWORD n;
    char tmp[8];
    const char *console = "attached";
    size_t i;
    CloseHandle(CreateThread(NULL, 0, watchdog, NULL, 0, NULL));
    setvbuf(stdout, NULL, _IONBF, 0);
    p_query = (query_t)GetProcAddress(nt, "NtQueryInformationFile");
    p_volume = (query_t)GetProcAddress(nt, "NtQueryVolumeInformationFile");
    p_set = (query_t)GetProcAddress(nt, "NtSetInformationFile");
    p_flush = (flush_t)GetProcAddress(nt, "NtFlushBuffersFile");
    p_open = (open_t)GetProcAddress(nt, "NtOpenFile");
    printf("pointer %u, Zw same %d\n", (unsigned)sizeof(void *),
        GetProcAddress(nt, "ZwQueryInformationFile") == (FARPROC)p_query);
    GetTempPathW(MAX_PATH, raw);
    GetLongPathNameW(raw, temp, MAX_PATH);
    wcscat(temp, L"ntf1599");
    CreateDirectoryW(temp, NULL);
    wcscpy(temp_nodrive, temp + 2);
    if (argc > 1) {
        if (!strcmp(argv[1], "sock1596")) sock1596();
        if (!strcmp(argv[1], "link1657")) link1657();
        if (!strcmp(argv[1], "link1680")) link1680();
        if (!strcmp(argv[1], "link1680u")) link1680u();
        if (!strcmp(argv[1], "link1680p")) link1680p();
        return 0;
    }

    file = file_at(L"a.txt", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, CREATE_ALWAYS, 0);
    WriteFile(file, "0123456789", 10, &n, NULL);
    SetFilePointer(file, 0, NULL, FILE_BEGIN);
    ReadFile(file, tmp, 4, &n, NULL);
    dir = CreateFileW(temp, GENERIC_READ, 7, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
    srv = CreateNamedPipeW(L"\\\\.\\pipe\\ntf1599", PIPE_ACCESS_DUPLEX, PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT, 3, 4096, 2048, 0, NULL);
    cli = CreateFileW(L"\\\\.\\pipe\\ntf1599", GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    WriteFile(cli, "hello", 5, &n, NULL);
    CreatePipe(&ar, &aw, NULL, 0);
    WriteFile(aw, "abc", 3, &n, NULL);
    conin = CreateFileW(L"CONIN$", GENERIC_READ | GENERIC_WRITE, 3, NULL, OPEN_EXISTING, 0, NULL);
    if (conin == INVALID_HANDLE_VALUE) {
        console = AllocConsole() ? "allocated" : "none";
        conin = CreateFileW(L"CONIN$", GENERIC_READ | GENERIC_WRITE, 3, NULL, OPEN_EXISTING, 0, NULL);
    }
    conout = CreateFileW(L"CONOUT$", GENERIC_READ | GENERIC_WRITE, 3, NULL, OPEN_EXISTING, 0, NULL);
    printf("console %s\n", console);
    nul = CreateFileW(L"NUL", GENERIC_READ | GENERIC_WRITE, 3, NULL, OPEN_EXISTING, 0, NULL);
    ev = CreateEventW(NULL, TRUE, FALSE, NULL);

    every("file", file);
    every("dir", dir);
    every("npsrv", srv);
    every("npcli", cli);
    every("anonr", ar);
    every("anonw", aw);
    if (conin != INVALID_HANDLE_VALUE) every("conin", conin);
    if (conout != INVALID_HANDLE_VALUE) every("conout", conout);
    every("nul", nul);

    /* Errors. */
    query("event", ev, 5, 24); query("event", ev, 9, 512); query("event", ev, 0, 24);
    volume("event", ev, 1, 512); flush("event", ev);
    query("bad", (HANDLE)(ULONG_PTR)0x123454, 5, 24); volume("bad", (HANDLE)(ULONG_PTR)0x123454, 1, 512); flush("bad", (HANDLE)(ULONG_PTR)0x123454);
    query("null", NULL, 5, 24); volume("null", NULL, 4, 8); flush("null", NULL);
    query("pseudo", GetCurrentProcess(), 5, 24);
    query("file", file, 0, 24); query("file", file, 76, 24); query("file", file, 77, 24); query("file", file, 200, 24);
    query("file", file, 1, 512); query("file", file, 2, 512); query("file", file, 3, 512); query("file", file, 10, 512); query("file", file, 13, 512);
    query("file", file, 19, 512); query("file", file, 20, 512); query("file", file, 30, 512); query("file", file, 41, 512); query("file", file, 64, 512);
    query("file", file, 0, 0); query("file", file, 200, 0);
    {
        IOSB io;
        LONG s = p_query(file, &io, (void *)(ULONG_PTR)0x10, 24, 5);
        printf("q file badbuffer: status %#lx\n", s);
        s = p_query(file, &io, buf + 1, 24, 5);
        printf("q file misaligned: status %#lx\n", s);
        s = p_query(file, (IOSB *)(ULONG_PTR)0x10, buf, 24, 5);
        printf("q file badiosb: status %#lx\n", s);
        s = p_volume(file, &io, (void *)(ULONG_PTR)0x10, 24, 3);
        printf("v file badbuffer: status %#lx\n", s);
        s = p_query(file, &io, NULL, 0, 5);
        printf("q file null 0: status %#lx\n", s);
    }
    /* Lengths around each class's fixed part. */
    {
        static const ULONG SIZES[][2] = {
            {4, 40}, {5, 24}, {6, 8}, {7, 4}, {8, 4}, {9, 8}, {14, 8}, {16, 4}, {17, 4}, {18, 104}, {22, 32}, {34, 56}, {35, 8},
            {43, 4}, {47, 16}, {48, 8}, {51, 1}, {54, 12}, {59, 24}, {68, 72}, {71, 4},
        };
        for (i = 0; i < sizeof SIZES / sizeof SIZES[0]; i++) {
            query("file", file, SIZES[i][0], SIZES[i][1] - 1);
            query("file", file, SIZES[i][0], SIZES[i][1]);
        }
        query("file", file, 47, 8); query("file", file, 47, 4);
        query("file", file, 5, 22); query("file", file, 5, 23); query("file", file, 54, 10); query("file", file, 54, 11);
        query("file", file, 9, 4); query("file", file, 9, 5); query("file", file, 9, 6); query("file", file, 9, 7); query("file", file, 9, 0);
        query("file", file, 9, 12); query("file", file, 48, 12); query("file", file, 18, 100); query("file", file, 18, 108);
        query("file", file, 22, 24); query("file", file, 22, 25); query("file", file, 22, 26); query("file", file, 22, 40);
        query("npsrv", srv, 23, 7); query("npsrv", srv, 23, 8); query("npsrv", srv, 24, 39); query("npsrv", srv, 24, 40);
        query("npsrv", srv, 9, 8); query("npsrv", srv, 9, 4);
        static const ULONG VSIZES[][2] = { {1, 24}, {3, 24}, {4, 8}, {5, 16}, {7, 32}, {8, 64}, {11, 28} };
        for (i = 0; i < sizeof VSIZES / sizeof VSIZES[0]; i++) {
            volume("file", file, VSIZES[i][0], VSIZES[i][1] - 1);
            volume("file", file, VSIZES[i][0], VSIZES[i][1]);
        }
        volume("file", file, 1, 18); volume("file", file, 1, 20); volume("file", file, 5, 12); volume("file", file, 5, 14);
        volume("file", file, 0, 64); volume("file", file, 12, 64); volume("file", file, 13, 64); volume("file", file, 200, 64);
    }
    /* A read-only file's flush. */
    {
        HANDLE ro = file_at(L"a.txt", GENERIC_READ, 7, OPEN_EXISTING, 0);
        flush("readonly", ro);
        CloseHandle(ro);
        ro = file_at(L"a.txt", FILE_READ_ATTRIBUTES, 7, OPEN_EXISTING, 0);
        flush("readattributes", ro);
        query("readattributes", ro, 14, 8); query("readattributes", ro, 9, 512); query("readattributes", ro, 5, 24);
        CloseHandle(ro);
    }
    sets();
    modes();
    CloseHandle(file);
    return 0;
}

/* ---- Round sock1596 (#1596): sockets. ----
 * The query, volume and flush lines on a TCP socket (unconnected, made
 * with overlapped I/O and without), a listener, a connection's two ends
 * and a UDP socket; then KERNEL32's (`k OBJ ...`): GetFileType,
 * GetFileInformationByHandle(Ex), SetFileInformationByHandle,
 * SetFileCompletionNotificationModes; then NtSetInformationFile's
 * classes (`s OBJ CASE`). */
#pragma comment(lib, "ws2_32.lib")

static void k_result(const char *obj, const char *what, BOOL b, DWORD e) {
    printf("k %s %s: %d", obj, what, b);
    if (!b) printf(" gle %lu", e);
}

static void after41(HANDLE h) {
    IOSB io;
    LONG s;
    ULONG value = 0xCCCC;
    s = p_query(h, &io, &value, 4, 41);
    printf(" | 41: %#lx", s);
    if (s >= 0) printf(" value %#lx", value);
}

static void sock_round(const char *obj, HANDLE h) {
    /* GetFileInformationByHandleEx's classes 0 to 24 and one past, and
     * the NtQueryInformationFile class each decodes as. */
    static const int EX[] = { 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 99 };
    static const ULONG EXCLS[] = { 4, 5, 9, 0, 0, 0, 0, 22, 0, 35, 0, 0, 0, 0, 0, 0, 1011, 17, 59, 0, 0, 0, 0, 0, 0, 0 };
    HANDLE dup;
    IOSB io;
    LONG s;
    BY_HANDLE_FILE_INFORMATION bh;
    HANDLE port;
    char what[64];
    size_t i;
    DWORD e, t;
    BOOL b;
    ULONG u, pipe[2];
    LONGLONG v;
    ULONG len;
    for (i = 0; i < NCLASSES; i++) query(obj, h, CLASSES[i], sizeof buf);
    query(obj, h, 41, sizeof buf);
    printf("k %s iocn before:", obj); after41(h); printf("\n");
    for (i = 0; i < NVOLUMES; i++) volume(obj, h, VOLUMES[i], sizeof buf);
    flush(obj, h);
    SetLastError(0xbeef);
    t = GetFileType(h);
    e = GetLastError();
    printf("k %s type: %lu gle %#lx\n", obj, t, e);
    memset(&bh, 0xCC, sizeof bh);
    SetLastError(0xbeef);
    b = GetFileInformationByHandle(h, &bh);
    e = GetLastError();
    k_result(obj, "byhandle", b, e);
    if (b) printf(" attributes %#lx serial %s size %lu:%lu links %lu index %s", bh.dwFileAttributes, bh.dwVolumeSerialNumber ? "set" : "0", bh.nFileSizeHigh, bh.nFileSizeLow,
        bh.nNumberOfLinks, (bh.nFileIndexHigh | bh.nFileIndexLow) ? "set" : "0");
    printf("\n");
    for (i = 0; i < sizeof EX / sizeof EX[0]; i++) {
        memset(buf, 0xCC, sizeof buf);
        SetLastError(0xbeef);
        b = GetFileInformationByHandleEx(h, (FILE_INFO_BY_HANDLE_CLASS)EX[i], buf, 1024);
        e = GetLastError();
        sprintf(what, "ex %d", EX[i]);
        k_result(obj, what, b, e);
        if (b && EX[i] == 8) printf(" size %llu format %u", u64(buf), *(USHORT *)(buf + 8));
        else if (b && EX[i] == 13) printf(" version %u size %u protocol %#lx", *(USHORT *)buf, *(USHORT *)(buf + 2), u32(buf + 4));
        else if (b && EXCLS[i]) decode(EXCLS[i], 1024);
        printf("\n");
    }
    memset(buf + 512, 0, 64);
    SetLastError(0xbeef); b = SetFileInformationByHandle(h, FileBasicInfo, buf + 512, 40); e = GetLastError();
    k_result(obj, "setbasic", b, e); printf("\n");
    SetLastError(0xbeef); b = SetFileInformationByHandle(h, FileDispositionInfo, buf + 512, 1); e = GetLastError();
    k_result(obj, "setdisposition 0", b, e); printf("\n");
    SetLastError(0xbeef); b = SetFileInformationByHandle(h, FileEndOfFileInfo, buf + 512, 8); e = GetLastError();
    k_result(obj, "seteof 0", b, e); printf("\n");
    u = 2; memcpy(buf + 512, &u, 4);
    SetLastError(0xbeef); b = SetFileInformationByHandle(h, FileIoPriorityHintInfo, buf + 512, 4); e = GetLastError();
    k_result(obj, "setpriority 2", b, e); printf("\n");
    /* NtSetInformationFile. */
    memset(buf + 512, 0, 64);
    sprintf(what, "%s basic", obj); set(what, h, buf + 512, 40, 4); printf("\n");
    sprintf(what, "%s disposition 0", obj); set(what, h, buf + 512, 1, 13); printf("\n");
    v = 0; sprintf(what, "%s position 0", obj); set(what, h, &v, 8, 14); after(h, 14); printf("\n");
    v = 5; sprintf(what, "%s position 5", obj); set(what, h, &v, 8, 14); after(h, 14); printf("\n");
    u = 0; sprintf(what, "%s mode 0", obj); set(what, h, &u, 4, 16); after(h, 16); printf("\n");
    u = 0x20; sprintf(what, "%s mode 0x20", obj); set(what, h, &u, 4, 16); after(h, 16); printf("\n");
    u = 0x2; sprintf(what, "%s mode 0x2", obj); set(what, h, &u, 4, 16); after(h, 16); printf("\n");
    v = 0; sprintf(what, "%s alloc 0", obj); set(what, h, &v, 8, 19); printf("\n");
    v = 0; sprintf(what, "%s eof 0", obj); set(what, h, &v, 8, 20); printf("\n");
    pipe[0] = 0; pipe[1] = 0; sprintf(what, "%s pipe", obj); set(what, h, pipe, 8, 23); printf("\n");
    v = 0; sprintf(what, "%s vdl 0", obj); set(what, h, &v, 8, 39); printf("\n");
    len = rename_info(L"sock-link.txt", 0, 0); sprintf(what, "%s link", obj); set(what, h, buf, len, 11); printf("\n");
    len = rename_info(L"sock-ren.txt", 0, 0); sprintf(what, "%s rename", obj); set(what, h, buf, len, 10); printf("\n");
    /* Completion notification modes, then a port. */
    SetLastError(0xbeef); b = SetFileCompletionNotificationModes(h, 1); e = GetLastError();
    k_result(obj, "iocn 1", b, e); after41(h); printf("\n");
    SetLastError(0xbeef); b = SetFileCompletionNotificationModes(h, 3); e = GetLastError();
    k_result(obj, "iocn 3", b, e); after41(h); printf("\n");
    SetLastError(0xbeef); b = SetFileCompletionNotificationModes(h, 0); e = GetLastError();
    k_result(obj, "iocn 0", b, e); after41(h); printf("\n");
    SetLastError(0xbeef); b = SetFileCompletionNotificationModes(h, 8); e = GetLastError();
    k_result(obj, "iocn 8", b, e); after41(h); printf("\n");
    u = 2; sprintf(what, "%s iocn 2", obj); set(what, h, &u, 4, 41); after41(h); printf("\n");
    port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 0);
    memset(buf + 512, 0, 16);
    memcpy(buf + 512, &port, sizeof port);
    v = 0x99; memcpy(buf + 512 + sizeof(void *), &v, sizeof(void *));
    sprintf(what, "%s completion", obj); set(what, h, buf + 512, 2 * sizeof(void *), 30); printf("\n");
    sprintf(what, "%s completion again", obj); set(what, h, buf + 512, 2 * sizeof(void *), 30); printf("\n");
    SetLastError(0xbeef);
    printf("k %s port again: %d", obj, CreateIoCompletionPort(h, port, 1, 0) != NULL);
    printf(" gle %lu\n", GetLastError());
    CloseHandle(port);
    /* Lengths, a bad buffer, classes 12 and 13 of the volume. */
    query(obj, h, 8, 3); query(obj, h, 5, 23); query(obj, h, 14, 7); query(obj, h, 9, 4);
    s = p_query(h, &io, (void *)(ULONG_PTR)0x10, 24, 5);
    printf("q %s badbuffer 5: status %#lx\n", obj, s);
    s = p_query(h, &io, (void *)(ULONG_PTR)0x10, 4, 8);
    printf("q %s badbuffer 8: status %#lx\n", obj, s);
    volume(obj, h, 12, sizeof buf); volume(obj, h, 13, sizeof buf); volume(obj, h, 4, 7);
    /* More sets. */
    u = 0; sprintf(what, "%s dispositionex 0", obj); set(what, h, &u, 4, 64); printf("\n");
    len = rename_info(L"sock-ren.txt", 0, 1); sprintf(what, "%s renameex", obj); set(what, h, buf, len, 65); printf("\n");
    u = 2; sprintf(what, "%s priority 2", obj); set(what, h, &u, 4, 43); after(h, 43); printf("\n");
    u = 0; sprintf(what, "%s priority 0", obj); set(what, h, &u, 4, 43); after(h, 43); printf("\n");
    u = 8; sprintf(what, "%s iocn 8", obj); set(what, h, &u, 4, 41); after41(h); printf("\n");
    memset(buf + 512, 0, 64);
    sprintf(what, "%s basic len 39", obj); set(what, h, buf + 512, 39, 4); printf("\n");
    sprintf(what, "%s standard", obj); set(what, h, buf + 512, 24, 5); printf("\n");
    /* KERNEL32's sets of other classes. */
    len = rename_info(L"sock-ren2.txt", 0, 0);
    SetLastError(0xbeef); b = SetFileInformationByHandle(h, FileRenameInfo, buf, len); e = GetLastError();
    k_result(obj, "setrename", b, e); printf("\n");
    memset(buf + 512, 0, 64);
    SetLastError(0xbeef); b = SetFileInformationByHandle(h, FileAllocationInfo, buf + 512, 8); e = GetLastError();
    k_result(obj, "setalloc 0", b, e); printf("\n");
    SetLastError(0xbeef); b = SetFileInformationByHandle(h, (FILE_INFO_BY_HANDLE_CLASS)21, buf + 512, 4); e = GetLastError();
    k_result(obj, "setdispositionex 0", b, e); printf("\n");
    u = 5; memcpy(buf + 512, &u, 4);
    SetLastError(0xbeef); b = SetFileInformationByHandle(h, FileIoPriorityHintInfo, buf + 512, 4); e = GetLastError();
    k_result(obj, "setpriority 5", b, e); printf("\n");
    SetLastError(0xbeef); b = SetFileInformationByHandle(h, FileBasicInfo, buf + 512, 39); e = GetLastError();
    k_result(obj, "setbasic len 39", b, e); printf("\n");
    /* A copy of the socket. */
    if (DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &dup, 0, FALSE, DUPLICATE_SAME_ACCESS)) {
        sprintf(what, "%s-copy", obj);
        query(what, dup, 8, sizeof buf); query(what, dup, 16, sizeof buf); query(what, dup, 14, sizeof buf);
        printf("k %s iocn:", what); after41(dup); printf("\n");
        CloseHandle(dup);
    }
}

static void sock1596(void) {
    WSADATA wsa;
    SOCKET tcp, tsync, lst, cli, acc, udp;
    struct sockaddr_in a, self;
    int al = sizeof a;
    WSAStartup(MAKEWORD(2, 2), &wsa);
    tcp = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    tsync = WSASocketW(AF_INET, SOCK_STREAM, IPPROTO_TCP, NULL, 0, 0);
    lst = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    memset(&a, 0, sizeof a);
    a.sin_family = AF_INET;
    a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    bind(lst, (struct sockaddr *)&a, sizeof a);
    listen(lst, 4);
    getsockname(lst, (struct sockaddr *)&a, &al);
    cli = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    connect(cli, (struct sockaddr *)&a, sizeof a);
    acc = accept(lst, NULL, NULL);
    send(cli, "hello", 5, 0);
    udp = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
    memset(&self, 0, sizeof self);
    self.sin_family = AF_INET;
    self.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    bind(udp, (struct sockaddr *)&self, sizeof self);
    al = sizeof self;
    getsockname(udp, (struct sockaddr *)&self, &al);
    sendto(udp, "abc", 3, 0, (struct sockaddr *)&self, sizeof self);
    Sleep(200);
    printf("sockets %d %d %d %d %d %d\n", tcp != INVALID_SOCKET, tsync != INVALID_SOCKET, lst != INVALID_SOCKET, cli != INVALID_SOCKET, acc != INVALID_SOCKET,
        udp != INVALID_SOCKET);
    sock_round("tcp", (HANDLE)tcp);
    sock_round("tcpsync", (HANDLE)tsync);
    sock_round("listen", (HANDLE)lst);
    sock_round("conn", (HANDLE)cli);
    sock_round("accepted", (HANDLE)acc);
    sock_round("udp", (HANDLE)udp);
    closesocket(tcp); closesocket(tsync); closesocket(lst); closesocket(cli); closesocket(acc); closesocket(udp);
    WSACleanup();
}

/* ---- Round link1657 (#1657): hard links. ----
 * CreateHardLinkW/A (`l CASE: result [gle]`) and NtSetInformationFile's
 * FileLinkInformation (11) and FileLinkInformationEx (72) (`s CASE`),
 * each with the links GetFileInformationByHandle counts (`| links N`),
 * the file's text through a name (`| "text"`) and whether names are
 * there. R: is a FAT32 volume and S: an NTFS one the workflow attaches
 * (a line says when one is not there). */

static void lpath(WCHAR *out, const WCHAR *name) {
    swprintf(out, MAX_PATH, L"%s\\%s", temp, name);
}

static void lresult(const char *what, BOOL b) {
    DWORD e = GetLastError();
    printf("l %s: %d", what, b);
    if (!b) printf(" gle %lu", e);
}

static void links_of(HANDLE h) {
    BY_HANDLE_FILE_INFORMATION bh;
    if (GetFileInformationByHandle(h, &bh)) printf(" | links %lu", bh.nNumberOfLinks);
    else printf(" | byhandle gle %lu", GetLastError());
}

static void content(const WCHAR *path) {
    HANDLE r = CreateFileW(path, GENERIC_READ, 7, NULL, OPEN_EXISTING, 0, NULL);
    char t[32];
    DWORD n = 0;
    if (r == INVALID_HANDLE_VALUE) {
        printf(" | open gle %lu", GetLastError());
        return;
    }
    memset(t, 0, sizeof t);
    ReadFile(r, t, 31, &n, NULL);
    printf(" | \"%s\"", t);
    CloseHandle(r);
}

static int exists(const WCHAR *path) {
    return GetFileAttributesW(path) != INVALID_FILE_ATTRIBUTES;
}

/* rename_info's layout naming `\??\full`. */
static ULONG link_info_at(const WCHAR *full, ULONG flags_or_replace, int ex) {
    static WCHAR path[MAX_PATH];
    ULONG at = ptr8() ? 16 : 8, len;
    swprintf(path, MAX_PATH, L"\\??\\%s", full);
    len = (ULONG)wcslen(path) * 2;
    memset(buf, 0, sizeof buf);
    if (ex) memcpy(buf, &flags_or_replace, 4); else buf[0] = (unsigned char)flags_or_replace;
    memcpy(buf + at, &len, 4);
    memcpy(buf + at + 4, path, len);
    return at + 4 + len;
}

static HANDLE made(const WCHAR *path, const char *text) {
    HANDLE h = CreateFileW(path, GENERIC_READ | GENERIC_WRITE, 7, NULL, CREATE_ALWAYS, 0, NULL);
    DWORD n;
    WriteFile(h, text, (DWORD)strlen(text), &n, NULL);
    return h;
}

static void link1657(void) {
    static const WCHAR *NAMES[] = { L"l-a.txt", L"l-b.txt", L"l-c.txt", L"l-d.txt", L"l-e.txt", L"l-ca.txt", L"l-other.txt", L"l-x.txt", L"l-y.txt", L"l-z.txt",
        L"l-ro.txt", L"l-ra.txt", L"l-dirlink" };
    WCHAR a[MAX_PATH], b[MAX_PATH], c[MAX_PATH], d[MAX_PATH], e[MAX_PATH], other[MAX_PATH], dirp[MAX_PATH], t[MAX_PATH], x[MAX_PATH], y[MAX_PATH];
    char aa[MAX_PATH], ca[MAX_PATH], text[16];
    HANDLE h, h2, hd;
    DWORD n;
    BOOL r;
    ULONG len;
    size_t i;
    for (i = 0; i < sizeof NAMES / sizeof NAMES[0]; i++) {
        lpath(t, NAMES[i]);
        DeleteFileW(t);
    }
    lpath(a, L"l-a.txt"); lpath(b, L"l-b.txt"); lpath(c, L"l-c.txt"); lpath(d, L"l-d.txt"); lpath(e, L"l-e.txt");
    lpath(other, L"l-other.txt"); lpath(dirp, L"l-dir"); lpath(x, L"l-x.txt"); lpath(y, L"l-y.txt");
    RemoveDirectoryW(dirp);
    h = made(a, "first");
    printf("l before:"); links_of(h); after(h, 5); after(h, 54); printf("\n");
    SetLastError(0xbeef);
    r = CreateHardLinkW(b, a, NULL); lresult("create", r); links_of(h); after(h, 5); after(h, 54); content(b); printf("\n");
    /* Written through one name, read through the other. */
    h2 = CreateFileW(b, GENERIC_READ | GENERIC_WRITE, 7, NULL, OPEN_EXISTING, 0, NULL);
    WriteFile(h2, "SECOND", 6, &n, NULL);
    printf("l written through b:"); links_of(h2); content(a);
    memset(text, 0, sizeof text);
    SetFilePointer(h, 0, NULL, FILE_BEGIN);
    ReadFile(h, text, 15, &n, NULL);
    printf(" | read through a \"%s\"", text); after(h, 5); printf("\n");
    CloseHandle(h2);
    r = CreateHardLinkW(b, a, NULL); lresult("create again", r); printf("\n");
    lpath(t, L"L-B.TXT"); r = CreateHardLinkW(t, a, NULL); lresult("create other case", r); printf("\n");
    lpath(t, L"l-missing.txt"); r = CreateHardLinkW(c, t, NULL); lresult("create of missing", r); printf(" | c exists %d\n", exists(c));
    lpath(t, L"nofolder\\l-c.txt"); r = CreateHardLinkW(t, a, NULL); lresult("create in missing folder", r); printf("\n");
    CreateDirectoryW(dirp, NULL);
    r = CreateHardLinkW(c, dirp, NULL); lresult("create of folder", r); printf(" | c exists %d\n", exists(c));
    r = CreateHardLinkW(dirp, a, NULL); lresult("create onto folder", r); printf("\n");
    r = CreateHardLinkW(a, a, NULL); lresult("create onto itself", r); links_of(h); printf("\n");
    WideCharToMultiByte(CP_ACP, 0, a, -1, aa, MAX_PATH, NULL, NULL);
    lpath(t, L"l-ca.txt");
    WideCharToMultiByte(CP_ACP, 0, t, -1, ca, MAX_PATH, NULL, NULL);
    r = CreateHardLinkA(ca, aa, NULL); lresult("create a", r); links_of(h); printf("\n");
    /* One name deleted: the others stay. */
    r = DeleteFileW(b); lresult("delete b", r); links_of(h); after(h, 5); printf(" | b exists %d", exists(b)); content(a); printf("\n");
    /* FileLinkInformation. */
    len = link_info_at(d, 0, 0); set("link d", h, buf, len, 11); links_of(h); content(d); printf("\n");
    len = link_info_at(d, 0, 0); set("link d again", h, buf, len, 11); printf("\n");
    len = link_info_at(d, 1, 0); set("link d replace", h, buf, len, 11); links_of(h); printf("\n");
    len = link_info_at(a, 0, 0); set("link onto own name", h, buf, len, 11); links_of(h); printf("\n");
    len = link_info_at(a, 1, 0); set("link onto own name replace", h, buf, len, 11); links_of(h); printf("\n");
    h2 = made(other, "other");
    len = link_info_at(other, 0, 0); set("link onto other", h, buf, len, 11); printf("\n");
    len = link_info_at(other, 1, 0); set("link onto other replace open", h, buf, len, 11); links_of(h); links_of(h2); content(other); printf("\n");
    CloseHandle(h2);
    len = link_info_at(other, 1, 0); set("link onto other replace", h, buf, len, 11); links_of(h); content(other); printf("\n");
    len = link_info_at(dirp, 1, 0); set("link onto folder replace", h, buf, len, 11); printf(" | folder %d\n", (GetFileAttributesW(dirp) & FILE_ATTRIBUTE_DIRECTORY) != 0);
    lpath(t, L"nofolder\\l-c.txt"); len = link_info_at(t, 0, 0); set("link into missing folder", h, buf, len, 11); printf("\n");
    len = link_info_at(e, 0, 0); set("link len short", h, buf, len - 2, 11); printf(" | e exists %d\n", exists(e));
    /* FileLinkInformationEx (72): Flags 1 replaces. */
    len = link_info_at(e, 0, 1); set("linkex e", h, buf, len, 72); links_of(h); printf("\n");
    len = link_info_at(e, 0, 1); set("linkex e again", h, buf, len, 72); printf("\n");
    len = link_info_at(e, 1, 1); set("linkex e replace", h, buf, len, 72); links_of(h); printf("\n");
    /* A folder's handle. */
    hd = CreateFileW(dirp, GENERIC_READ, 7, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
    lpath(t, L"l-dirlink"); len = link_info_at(t, 0, 0); set("link of folder", hd, buf, len, 11); printf(" | exists %d\n", exists(t));
    CloseHandle(hd);
    /* Handles without the right to write. */
    h2 = CreateFileW(a, GENERIC_READ, 7, NULL, OPEN_EXISTING, 0, NULL);
    lpath(t, L"l-ro.txt"); len = link_info_at(t, 0, 0); set("link readonly handle", h2, buf, len, 11); printf(" | exists %d\n", exists(t));
    CloseHandle(h2);
    h2 = CreateFileW(a, FILE_READ_ATTRIBUTES, 7, NULL, OPEN_EXISTING, 0, NULL);
    lpath(t, L"l-ra.txt"); len = link_info_at(t, 0, 0); set("link readattributes handle", h2, buf, len, 11); printf(" | exists %d\n", exists(t));
    CloseHandle(h2);
    /* A file open without sharing, and with read sharing only. */
    h2 = CreateFileW(x, GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    r = CreateHardLinkW(y, x, NULL); lresult("create of unshared", r); printf(" | y exists %d\n", exists(y));
    CloseHandle(h2);
    DeleteFileW(y);
    h2 = CreateFileW(x, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    r = CreateHardLinkW(y, x, NULL); lresult("create of read shared", r); printf(" | y exists %d\n", exists(y));
    CloseHandle(h2);
    /* Other volumes: S: NTFS, R: FAT32. */
    if (exists(L"S:\\")) {
        r = CreateHardLinkW(L"S:\\l-a.txt", a, NULL); lresult("create onto ntfs volume", r); printf(" | exists %d\n", exists(L"S:\\l-a.txt"));
        len = link_info_at(L"S:\\l-a2.txt", 0, 0); set("link onto ntfs volume", h, buf, len, 11); printf("\n");
    } else {
        printf("l ntfs volume: absent\n");
    }
    if (exists(L"R:\\")) {
        WCHAR fs[32] = L"";
        GetVolumeInformationW(L"R:\\", NULL, 0, NULL, NULL, NULL, fs, 32);
        printf("l fat volume: %ls\n", fs);
        h2 = made(L"R:\\f.txt", "fat");
        r = CreateHardLinkW(L"R:\\g.txt", L"R:\\f.txt", NULL); lresult("create on fat", r); printf(" | exists %d\n", exists(L"R:\\g.txt"));
        len = link_info_at(L"R:\\g2.txt", 0, 0); set("link on fat", h2, buf, len, 11); printf(" | exists %d\n", exists(L"R:\\g2.txt"));
        len = link_info_at(L"R:\\f.txt", 0, 0); set("link on fat onto own name", h2, buf, len, 11); printf("\n");
        r = CreateHardLinkW(L"R:\\h.txt", a, NULL); lresult("create onto fat volume", r); printf("\n");
        len = link_info_at(L"R:\\h2.txt", 0, 0); set("link onto fat volume", h, buf, len, 11); printf("\n");
        r = CreateHardLinkW(c, L"R:\\f.txt", NULL); lresult("create from fat volume", r); printf("\n");
        CloseHandle(h2);
    } else {
        printf("l fat volume: absent\n");
    }
    /* The first name deleted while the file is open by it. */
    r = DeleteFileW(a); lresult("delete a while open", r); links_of(h); after(h, 5); after(h, 54); printf(" | a exists %d\n", exists(a));
    CloseHandle(h);
    lpath(t, L"l-ca.txt");
    printf("l after close: a exists %d ca exists %d d exists %d", exists(a), exists(t), exists(d)); content(t);
    h = CreateFileW(t, GENERIC_READ, 7, NULL, OPEN_EXISTING, 0, NULL);
    links_of(h); printf("\n");
    CloseHandle(h);
}

/* Round link1680 (#1680): symbolic links and junctions on a local drive,
 * on FAT32 (R:), and over UNC paths (`\\localhost\C$` and a server that
 * is not there); with the token's SeCreateSymbolicLinkPrivilege, then
 * without it. Three processes (each its own watchdog): `link1680`
 * (local), `link1680u` (UNC), `link1680p` (the privilege removed).
 * Lines: `y CASE: R gle E` CreateSymbolicLink, `d CASE: ...` what
 * GetFileAttributes(Ex), FindFirstFile and a handle (followed, and with
 * FILE_FLAG_OPEN_REPARSE_POINT: `own`) say of a name, `j CASE: R gle E n
 * N` FSCTL_SET/DELETE_REPARSE_POINT, `| get R gle E n N tag ...`
 * FSCTL_GET_REPARSE_POINT, `l`/`s` as in link1657, `p` the privilege. */
#pragma comment(lib, "advapi32.lib")

static unsigned char rp[16384];

/* A wide string, the temporary folder (without its drive) as <T>. */
static void pw(const WCHAR *s, size_t n) {
    size_t t = wcslen(temp_nodrive), i = 0;
    putchar('"');
    while (i < n) {
        if (n - i >= t && _wcsnicmp(s + i, temp_nodrive, t) == 0) { printf("<T>"); i += t; continue; }
        if (s[i] >= 32 && s[i] < 127) putchar((char)s[i]); else printf("\\u%04x", s[i]);
        i++;
    }
    putchar('"');
}

static USHORT u16(const unsigned char *at) { USHORT v; memcpy(&v, at, 2); return v; }

static void decode_reparse(const unsigned char *b, DWORD n) {
    ULONG tag, at, i;
    USHORT so, sl, po, pl;
    WCHAR name[2048];
    if (n < 8) return;
    tag = u32(b);
    printf(" tag %#lx len %u res %u", tag, u16(b + 4), u16(b + 6));
    if ((tag == 0xA0000003 || tag == 0xA000000C) && n >= 16) {
        so = u16(b + 8); sl = u16(b + 10); po = u16(b + 12); pl = u16(b + 14);
        at = 16;
        if (tag == 0xA000000C && n >= 20) { printf(" flags %lu", u32(b + 16)); at = 20; }
        printf(" sub %u+%u print %u+%u", so, sl, po, pl);
        if (at + so + sl <= n && sl < sizeof name) { memcpy(name, b + at + so, sl); printf(" s "); pw(name, sl / 2); }
        if (at + po + pl <= n && pl < sizeof name) { memcpy(name, b + at + po, pl); printf(" p "); pw(name, pl / 2); }
        if (tag == 0xA0000003 && at + so + sl + 2 <= n) printf(" nul %u", u16(b + at + so + sl));
    } else {
        printf(" bytes");
        for (i = 8; i < n && i < 40; i++) printf(" %02x", b[i]);
    }
}

static void get_reparse(const char *what, HANDLE h, DWORD size) {
    DWORD n = 0xdead, e;
    BOOL r;
    memset(rp, 0xCC, sizeof rp);
    SetLastError(0xbeef);
    r = DeviceIoControl(h, FSCTL_GET_REPARSE_POINT, NULL, 0, rp, size, &n, NULL);
    e = r ? 0 : GetLastError();
    printf(" | %s %d gle %lu n %#lx", what, r, e, n);
    if (r || e == ERROR_MORE_DATA) decode_reparse(rp, r ? n : size);
}

static void opened(HANDLE h) {
    BY_HANDLE_FILE_INFORMATION bh;
    WCHAR fin[1024];
    DWORD n;
    if (h == INVALID_HANDLE_VALUE) { printf(" open gle %lu\n", GetLastError()); return; }
    if (GetFileInformationByHandle(h, &bh)) printf(" attrs %#lx size %lu links %lu", bh.dwFileAttributes, bh.nFileSizeLow, bh.nNumberOfLinks);
    else printf(" byhandle gle %lu", GetLastError());
    after(h, 35);
    n = GetFinalPathNameByHandleW(h, fin, 1024, 0);
    if (n && n < 1024) { printf(" | final "); pw(fin, n); } else printf(" | final gle %lu", GetLastError());
    n = GetFinalPathNameByHandleW(h, fin, 1024, FILE_NAME_OPENED);
    if (n && n < 1024) { printf(" | opened "); pw(fin, n); } else printf(" | opened gle %lu", GetLastError());
    get_reparse("get", h, sizeof rp);
    printf("\n");
    CloseHandle(h);
}

/* What the calls a program makes say of `path`. */
static void describe(const char *what, const WCHAR *path) {
    WIN32_FILE_ATTRIBUTE_DATA fa;
    WIN32_FIND_DATAW fd;
    HANDLE f;
    printf("d %s: attrs %#lx", what, GetFileAttributesW(path));
    if (GetFileAttributesExW(path, GetFileExInfoStandard, &fa)) printf(" ex %#lx size %lu", fa.dwFileAttributes, fa.nFileSizeLow);
    else printf(" ex gle %lu", GetLastError());
    f = FindFirstFileW(path, &fd);
    if (f != INVALID_HANDLE_VALUE) {
        printf(" | find %#lx r0 %#lx r1 %#lx size %lu ", fd.dwFileAttributes, fd.dwReserved0, fd.dwReserved1, fd.nFileSizeLow);
        pw(fd.cFileName, wcslen(fd.cFileName));
        FindClose(f);
    } else {
        printf(" | find gle %lu", GetLastError());
    }
    printf("\n");
    printf("d %s followed:", what);
    opened(CreateFileW(path, GENERIC_READ, 7, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL));
    printf("d %s own:", what);
    opened(CreateFileW(path, GENERIC_READ, 7, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, NULL));
}

static void sym(const char *what, const WCHAR *link, const WCHAR *target, DWORD flags) {
    BOOLEAN r;
    SetLastError(0xbeef);
    r = CreateSymbolicLinkW(link, target, flags);
    printf("y %s: %d gle %lu", what, r, GetLastError());
    printf(" | after %#lx\n", GetFileAttributesW(link));
}

/* A call's result and last error (taken before anything else runs). */
static void xr(const char *what, BOOL r) {
    DWORD e = GetLastError();
    printf("x %s: %d gle %lu", what, r, e);
}

static ULONG mount_data(unsigned char *b, ULONG tag, const WCHAR *sub, const WCHAR *print, ULONG flags) {
    USHORT sl = (USHORT)(wcslen(sub) * 2), pl = (USHORT)(wcslen(print) * 2), len, so = 0, po, z = 0;
    ULONG at = tag == 0xA000000C ? 20 : 16;
    po = (USHORT)(sl + 2);
    len = (USHORT)(at - 8 + sl + 2 + pl + 2);
    memset(b, 0, at + sl + pl + 8);
    memcpy(b, &tag, 4); memcpy(b + 4, &len, 2); memcpy(b + 6, &z, 2);
    memcpy(b + 8, &so, 2); memcpy(b + 10, &sl, 2); memcpy(b + 12, &po, 2); memcpy(b + 14, &pl, 2);
    if (at == 20) memcpy(b + 16, &flags, 4);
    memcpy(b + at, sub, sl);
    memcpy(b + at + po, print, pl);
    return 8 + len;
}

static void set_reparse(const char *what, HANDLE h, const unsigned char *b, ULONG n) {
    DWORD out = 0xdead;
    BOOL r;
    SetLastError(0xbeef);
    r = DeviceIoControl(h, FSCTL_SET_REPARSE_POINT, (void *)b, n, NULL, 0, &out, NULL);
    printf("j %s: %d gle %lu n %#lx", what, r, r ? 0 : GetLastError(), out);
}

static void del_reparse(const char *what, HANDLE h, ULONG tag, ULONG n) {
    unsigned char b[32];
    DWORD out = 0xdead;
    BOOL r;
    memset(b, 0, sizeof b);
    memcpy(b, &tag, 4);
    SetLastError(0xbeef);
    r = DeviceIoControl(h, FSCTL_DELETE_REPARSE_POINT, b, n, NULL, 0, &out, NULL);
    printf("j %s: %d gle %lu n %#lx", what, r, r ? 0 : GetLastError(), out);
}

static HANDLE own_dir(const WCHAR *path, DWORD access) {
    return CreateFileW(path, access, 7, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, NULL);
}

static const WCHAR *L80[] = { L"s-file", L"s-dir", L"s-file2", L"s-dir2", L"s-bad4", L"s-badff", L"s-rel", L"s-up", L"s-fwd", L"s-dangle",
    L"s-ftod", L"s-dtof", L"s-root", L"s-nt", L"s-dos", L"s-a", L"s-empty", L"s-keep", L"s-keepdir", L"s-unc", L"s-uncrel", L"s-tounc",
    L"s-nosuch", L"s-np0", L"s-np1", L"s-np2", L"s-np3", L"s-dis", L"j-dir", L"j-full", L"j-file", L"j-rel", L"j-sym", L"j-ro", L"j-unc",
    L"j-np", L"h-u1.txt", L"h-u2.txt", L"h-u3.txt", L"h-u4.txt", L"h-u5.txt", L"h-u6.txt", L"h-u7.txt", L"h-u8.txt", L"c-copy.txt" };

static void l80_setup(void) {
    WCHAR t[MAX_PATH];
    HANDLE h;
    size_t i;
    for (i = 0; i < sizeof L80 / sizeof L80[0]; i++) {
        lpath(t, L80[i]);
        SetFileAttributesW(t, FILE_ATTRIBUTE_NORMAL);
        if (!RemoveDirectoryW(t)) DeleteFileW(t);
    }
    lpath(t, L"j-full\\x.txt"); DeleteFileW(t);
    lpath(t, L"j-full"); RemoveDirectoryW(t);
    lpath(t, L"t-file.txt"); CloseHandle(made(t, "target"));
    lpath(t, L"t-dir"); CreateDirectoryW(t, NULL);
    lpath(t, L"t-dir\\in.txt"); CloseHandle(made(t, "inside"));
    h = NULL; (void)h;
}

static void privilege(const char *what) {
    HANDLE tok;
    LUID l;
    DWORD n, i;
    unsigned char tb[4096];
    TOKEN_PRIVILEGES *tp = (TOKEN_PRIVILEGES *)tb;
    TOKEN_ELEVATION_TYPE et = 0;
    int found = 0;
    OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &tok);
    LookupPrivilegeValueW(NULL, L"SeCreateSymbolicLinkPrivilege", &l);
    GetTokenInformation(tok, TokenElevationType, &et, sizeof et, &n);
    printf("p %s: elevation type %d", what, (int)et);
    if (GetTokenInformation(tok, TokenPrivileges, tb, sizeof tb, &n)) {
        for (i = 0; i < tp->PrivilegeCount; i++) {
            if (tp->Privileges[i].Luid.LowPart == l.LowPart && tp->Privileges[i].Luid.HighPart == l.HighPart) {
                printf(" symlink privilege attributes %#lx", tp->Privileges[i].Attributes);
                found = 1;
            }
        }
    }
    if (!found) printf(" symlink privilege absent");
    printf("\n");
    CloseHandle(tok);
}

static void adjust(const char *what, DWORD attributes) {
    HANDLE tok;
    TOKEN_PRIVILEGES tp;
    BOOL r;
    OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_ADJUST_PRIVILEGES, &tok);
    tp.PrivilegeCount = 1;
    LookupPrivilegeValueW(NULL, L"SeCreateSymbolicLinkPrivilege", &tp.Privileges[0].Luid);
    tp.Privileges[0].Attributes = attributes;
    SetLastError(0xbeef);
    r = AdjustTokenPrivileges(tok, FALSE, &tp, 0, NULL, NULL);
    printf("p %s: %d gle %lu\n", what, r, GetLastError());
    CloseHandle(tok);
}

static void l80_local(void) {
    WCHAR tf[MAX_PATH], td[MAX_PATH], t[MAX_PATH], t2[MAX_PATH];
    char la[MAX_PATH], ta[MAX_PATH];
    HANDLE h;
    WIN32_FIND_DATAW fd;
    int count;
    ULONG n;
    lpath(tf, L"t-file.txt"); lpath(td, L"t-dir");
    privilege("start");
    describe("target file", tf);
    describe("target dir", td);
    /* Absolute file and folder links. */
    lpath(t, L"s-file"); sym("file", t, tf, 0); describe("file", t); printf("c file:"); content(t); printf("\n");
    lpath(t, L"s-dir"); sym("dir", t, td, 1); describe("dir", t);
    lpath(t, L"s-dir\\in.txt"); printf("c dir in:"); content(t); describe("dir in", t);
    lpath(t, L"s-dir\\*"); count = 0; h = FindFirstFileW(t, &fd);
    if (h != INVALID_HANDLE_VALUE) { do count++; while (FindNextFileW(h, &fd)); FindClose(h); }
    printf(" | listed %d\n", count);
    lpath(t, L"s-file"); sym("again", t, tf, 0);
    lpath(t, L"s-dir"); sym("again onto dir", t, tf, 0);
    lpath(t, L"nofolder\\s-x"); sym("missing folder", t, tf, 0);
    lpath(t, L"s-file2"); sym("unprivileged flag", t, tf, 2); describe("file2", t);
    lpath(t, L"s-dir2"); sym("dir unprivileged flag", t, td, 3); describe("dir2", t);
    lpath(t, L"s-bad4"); sym("flag 4", t, tf, 4);
    lpath(t, L"s-badff"); sym("flags ff", t, tf, 0xFFFFFFFF);
    /* Relative, up and forward-slash targets. */
    lpath(t, L"s-rel"); sym("relative", t, L"t-file.txt", 0); describe("relative", t); printf("c relative:"); content(t); printf("\n");
    lpath(t, L"s-up"); sym("up", t, L"..\\ntf1599\\t-file.txt", 0); describe("up", t);
    lpath(t, L"s-fwd"); sym("forward", t, L"t-dir/in.txt", 0); describe("forward", t); printf("c forward:"); content(t); printf("\n");
    swprintf(t2, MAX_PATH, L"%s\\t-file.txt", temp_nodrive);
    lpath(t, L"s-root"); sym("root relative", t, t2, 0); describe("root relative", t);
    swprintf(t2, MAX_PATH, L"\\??\\%s", tf);
    lpath(t, L"s-nt"); sym("nt target", t, t2, 0); describe("nt target", t);
    swprintf(t2, MAX_PATH, L"\\\\?\\%s", tf);
    lpath(t, L"s-dos"); sym("long target", t, t2, 0); describe("long target", t);
    lpath(t, L"s-empty"); sym("empty target", t, L"", 0);
    sym("empty link", L"", tf, 0);
    /* Dangling, and file and folder kinds crossed. */
    lpath(t, L"s-dangle"); lpath(t2, L"missing.txt"); sym("dangling", t, t2, 0); describe("dangling", t);
    lpath(t, L"s-ftod"); sym("file to dir", t, td, 0); describe("file to dir", t);
    lpath(t, L"s-dtof"); sym("dir to file", t, tf, 1); describe("dir to file", t);
    /* CreateSymbolicLinkA. */
    lpath(t, L"s-a");
    WideCharToMultiByte(CP_ACP, 0, t, -1, la, MAX_PATH, NULL, NULL);
    WideCharToMultiByte(CP_ACP, 0, tf, -1, ta, MAX_PATH, NULL, NULL);
    SetLastError(0xbeef);
    xr("a", CreateSymbolicLinkA(la, ta, 0)); printf("\n");
    describe("a", t);
    /* A link written through, copied. */
    lpath(t, L"s-file"); h = CreateFileW(t, GENERIC_WRITE, 7, NULL, OPEN_EXISTING, 0, NULL);
    WriteFile(h, "TARGET", 6, &n, NULL); CloseHandle(h);
    printf("c written through:"); content(tf); printf("\n");
    lpath(t2, L"c-copy.txt"); SetLastError(0xbeef); xr("copy", CopyFileW(t, t2, FALSE)); printf("\n"); describe("copy", t2);
    /* Deleting links. */
    lpath(t, L"s-file"); SetLastError(0xbeef); xr("delete file link", DeleteFileW(t)); printf(" | link %#lx target %#lx\n", GetFileAttributesW(t), GetFileAttributesW(tf));
    lpath(t, L"s-dir"); SetLastError(0xbeef); xr("delete dir link", DeleteFileW(t)); printf(" | link %#lx\n", GetFileAttributesW(t));
    SetLastError(0xbeef); xr("remove dir link", RemoveDirectoryW(t)); lpath(t2, L"t-dir\\in.txt"); printf(" | link %#lx target in %#lx\n", GetFileAttributesW(t), GetFileAttributesW(t2));
    lpath(t, L"s-file2"); SetLastError(0xbeef); xr("remove file link", RemoveDirectoryW(t)); printf(" | link %#lx\n", GetFileAttributesW(t));
    lpath(t, L"s-dangle"); SetLastError(0xbeef); xr("delete dangling", DeleteFileW(t)); printf(" | link %#lx\n", GetFileAttributesW(t));
    lpath(t, L"s-dtof"); SetLastError(0xbeef); xr("remove dir to file", RemoveDirectoryW(t)); printf(" | link %#lx\n", GetFileAttributesW(t));
    lpath(t, L"s-ftod"); SetLastError(0xbeef); xr("delete file to dir", DeleteFileW(t)); printf(" | link %#lx\n", GetFileAttributesW(t));
    lpath(t, L"s-rel"); SetFileAttributesW(t, FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_REPARSE_POINT);
    printf("x readonly link: link %#lx target %#lx\n", GetFileAttributesW(t), GetFileAttributesW(tf));
    SetLastError(0xbeef); xr("readonly link delete", DeleteFileW(t)); printf("\n");
    SetFileAttributesW(t, FILE_ATTRIBUTE_NORMAL);
    SetFileAttributesW(tf, FILE_ATTRIBUTE_NORMAL);
    /* Junctions (FSCTL_SET_REPARSE_POINT on an empty folder). */
    swprintf(t2, MAX_PATH, L"\\??\\%s", td);
    lpath(t, L"j-dir"); CreateDirectoryW(t, NULL);
    h = own_dir(t, GENERIC_WRITE);
    n = mount_data(rp, 0xA0000003, t2, td, 0);
    set_reparse("junction", h, rp, n); printf(" | after %#lx\n", GetFileAttributesW(t));
    set_reparse("junction again", h, rp, n); printf("\n");
    get_reparse("small 8", h, 8); printf("\n");
    get_reparse("small 16", h, 16); printf("\n");
    get_reparse("small 20", h, 20); printf("\n");
    get_reparse("small one short", h, n - 1); printf("\n");
    get_reparse("exact", h, n); printf("\n");
    CloseHandle(h);
    describe("junction", t);
    lpath(t, L"j-dir\\in.txt"); printf("c junction in:"); content(t); describe("junction in", t);
    lpath(t, L"j-dir"); h = own_dir(t, GENERIC_WRITE);
    del_reparse("delete symlink tag", h, 0xA000000C, 8); printf("\n");
    del_reparse("delete short", h, 0xA0000003, 4); printf("\n");
    del_reparse("delete", h, 0xA0000003, 8); printf(" | after %#lx\n", GetFileAttributesW(t));
    del_reparse("delete again", h, 0xA0000003, 8); printf("\n");
    n = mount_data(rp, 0xA0000003, t2, td, 0); set_reparse("junction for delete long", h, rp, n); printf("\n");
    del_reparse("delete long", h, 0xA0000003, 24); printf(" | after %#lx\n", GetFileAttributesW(t));
    get_reparse("get plain dir", h, sizeof rp); printf("\n");
    CloseHandle(h);
    describe("junction deleted", t);
    lpath(t, L"j-full"); CreateDirectoryW(t, NULL); lpath(t2, L"j-full\\x.txt"); CloseHandle(made(t2, "x"));
    lpath(t, L"j-full"); h = own_dir(t, GENERIC_WRITE);
    swprintf(t2, MAX_PATH, L"\\??\\%s", td); n = mount_data(rp, 0xA0000003, t2, td, 0);
    set_reparse("junction on full dir", h, rp, n); printf("\n");
    CloseHandle(h);
    lpath(t, L"j-file"); CloseHandle(made(t, "f")); h = CreateFileW(t, GENERIC_WRITE, 7, NULL, OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT, NULL);
    set_reparse("junction on file", h, rp, n); printf(" | after %#lx\n", GetFileAttributesW(t));
    get_reparse("get plain file", h, sizeof rp); printf("\n");
    CloseHandle(h);
    lpath(t, L"j-rel"); CreateDirectoryW(t, NULL); h = own_dir(t, GENERIC_WRITE);
    n = mount_data(rp, 0xA0000003, L"t-dir", L"t-dir", 0); set_reparse("junction relative", h, rp, n); printf("\n");
    swprintf(t2, MAX_PATH, L"\\??\\%s", td);
    n = mount_data(rp, 0xA0000003, t2, td, 0); set_reparse("junction length short", h, rp, n - 4); printf("\n");
    rp[4] = 0xFF; set_reparse("junction bad data length", h, rp, n); printf("\n");
    n = mount_data(rp, 0xA0000003, t2, td, 0); set_reparse("junction header only", h, rp, 8); printf("\n");
    CloseHandle(h);
    describe("junction relative", t);
    lpath(t, L"j-ro"); CreateDirectoryW(t, NULL); h = own_dir(t, GENERIC_READ);
    set_reparse("junction read handle", h, rp, n); printf("\n");
    CloseHandle(h);
    h = own_dir(t, FILE_WRITE_ATTRIBUTES);
    set_reparse("junction write attributes handle", h, rp, n); printf("\n");
    CloseHandle(h);
    lpath(t, L"j-sym"); CreateDirectoryW(t, NULL); h = own_dir(t, GENERIC_WRITE);
    n = mount_data(rp, 0xA000000C, t2, td, 0); set_reparse("symlink by fsctl", h, rp, n); printf("\n");
    CloseHandle(h);
    describe("symlink by fsctl", t);
    lpath(t, L"j-dir"); h = own_dir(t, GENERIC_WRITE);
    n = mount_data(rp, 0xA0000003, t2, td, 0); set_reparse("junction made again", h, rp, n); printf("\n");
    CloseHandle(h);
    SetLastError(0xbeef); xr("delete junction", DeleteFileW(t)); printf("\n");
    SetLastError(0xbeef); xr("remove junction", RemoveDirectoryW(t)); lpath(t2, L"t-dir\\in.txt"); printf(" | junction %#lx target in %#lx\n", GetFileAttributesW(t), GetFileAttributesW(t2));
    /* Links kept for link1680u. */
    lpath(t, L"s-keep"); sym("keep", t, tf, 0);
    lpath(t, L"s-keepdir"); sym("keep dir", t, td, 1);
    /* FAT32 (R:). */
    if (exists(L"R:\\")) {
        CloseHandle(made(L"R:\\y.txt", "fat"));
        DeleteFileW(L"R:\\ys.txt");
        sym("fat", L"R:\\ys.txt", L"R:\\y.txt", 0);
        sym("fat unprivileged", L"R:\\ys.txt", L"R:\\y.txt", 2);
        sym("fat to c", L"R:\\ys.txt", tf, 0);
        lpath(t, L"s-tofat"); DeleteFileW(t); sym("c to fat", t, L"R:\\y.txt", 0); printf("c to fat:"); content(t); printf("\n"); DeleteFileW(t);
        CreateDirectoryW(L"R:\\yj", NULL);
        h = own_dir(L"R:\\yj", GENERIC_WRITE);
        n = mount_data(rp, 0xA0000003, L"\\??\\R:\\", L"R:\\", 0); set_reparse("fat junction", h, rp, n); printf("\n");
        get_reparse("fat get", h, sizeof rp); printf("\n");
        CloseHandle(h);
        RemoveDirectoryW(L"R:\\yj");
    } else {
        printf("y fat volume: absent\n");
    }
}

/* `\??\UNC\localhost\C$<T>\name`, or the server's. */
static ULONG link_info_raw(const WCHAR *nt, ULONG flags_or_replace, int ex) {
    ULONG at = ptr8() ? 16 : 8, len = (ULONG)wcslen(nt) * 2;
    memset(buf, 0, sizeof buf);
    if (ex) memcpy(buf, &flags_or_replace, 4); else buf[0] = (unsigned char)flags_or_replace;
    memcpy(buf + at, &len, 4);
    memcpy(buf + at + 4, nt, len);
    return at + 4 + len;
}

static void l80_unc(void) {
    WCHAR U[MAX_PATH], tf[MAX_PATH], td[MAX_PATH], t[MAX_PATH], t2[MAX_PATH], nt[MAX_PATH], fin[1024];
    const WCHAR *N = L"\\\\nosuch1680.invalid\\share";
    HANDLE h, hu;
    BOOL r;
    DWORD n;
    ULONG len;
    lpath(tf, L"t-file.txt"); lpath(td, L"t-dir");
    swprintf(U, MAX_PATH, L"\\\\localhost\\C$%s", temp_nodrive);
    n = GetFileAttributesW(U);
    printf("u share: %#lx gle %lu\n", n, n == INVALID_FILE_ATTRIBUTES ? GetLastError() : 0);
    swprintf(t, MAX_PATH, L"%s\\s-unc", U); sym("unc link", t, tf, 0);
    lpath(t, L"s-unc"); describe("unc link seen locally", t);
    swprintf(t, MAX_PATH, L"%s\\s-unc", U); describe("unc link", t);
    swprintf(t, MAX_PATH, L"%s\\s-uncrel", U); sym("unc link relative", t, L"t-file.txt", 0); printf("c unc link relative:"); content(t); printf("\n");
    lpath(t, L"s-uncrel"); describe("unc link relative seen locally", t);
    swprintf(t2, MAX_PATH, L"%s\\t-file.txt", U);
    lpath(t, L"s-tounc"); sym("unc target", t, t2, 0); describe("unc target", t); printf("c unc target:"); content(t); printf("\n");
    /* Local links reached over the share. */
    swprintf(t, MAX_PATH, L"%s\\s-keep", U); describe("keep over unc", t); printf("c keep over unc:"); content(t); printf("\n");
    swprintf(t, MAX_PATH, L"%s\\s-keepdir\\in.txt", U); printf("c keep dir over unc:"); content(t); printf("\n");
    swprintf(t, MAX_PATH, L"%s\\s-rel", U); printf("c relative over unc:"); content(t); printf("\n");
    /* Hard links. */
    swprintf(t, MAX_PATH, L"%s\\h-u1.txt", U); r = CreateHardLinkW(t, t2, NULL); lresult("unc to unc", r); printf(" | exists %d\n", exists(t));
    swprintf(t, MAX_PATH, L"%s\\h-u2.txt", U); r = CreateHardLinkW(t, tf, NULL); lresult("unc to local", r); printf(" | exists %d\n", exists(t));
    lpath(t, L"h-u3.txt"); r = CreateHardLinkW(t, t2, NULL); lresult("local to unc", r); printf(" | exists %d\n", exists(t));
    h = CreateFileW(tf, GENERIC_READ, 7, NULL, OPEN_EXISTING, 0, NULL);
    swprintf(nt, MAX_PATH, L"\\??\\UNC\\localhost\\C$%s\\h-u4.txt", temp_nodrive);
    len = link_info_raw(nt, 0, 0); set("link local handle to unc", h, buf, len, 11); lpath(t, L"h-u4.txt"); printf(" | exists %d\n", exists(t));
    hu = CreateFileW(t2, GENERIC_READ, 7, NULL, OPEN_EXISTING, 0, NULL);
    if (hu == INVALID_HANDLE_VALUE) printf("u open over unc: gle %lu\n", GetLastError());
    n = GetFinalPathNameByHandleW(hu, fin, 1024, 0);
    printf("u final:"); if (n && n < 1024) pw(fin, n); else printf(" gle %lu", GetLastError());
    n = GetFinalPathNameByHandleW(hu, fin, 1024, FILE_NAME_OPENED);
    printf(" | opened "); if (n && n < 1024) pw(fin, n); else printf(" gle %lu", GetLastError());
    links_of(hu); printf("\n");
    swprintf(nt, MAX_PATH, L"\\??\\UNC\\localhost\\C$%s\\h-u5.txt", temp_nodrive);
    len = link_info_raw(nt, 0, 0); set("link unc handle to unc", hu, buf, len, 11); lpath(t, L"h-u5.txt"); printf(" | exists %d\n", exists(t));
    swprintf(nt, MAX_PATH, L"\\??\\UNC\\localhost\\C$%s\\h-u7.txt", temp_nodrive);
    len = link_info_raw(nt, 0, 1); set("linkex unc handle to unc", hu, buf, len, 72); lpath(t, L"h-u7.txt"); printf(" | exists %d\n", exists(t));
    lpath(t, L"h-u6.txt"); swprintf(nt, MAX_PATH, L"\\??\\%s", t);
    len = link_info_raw(nt, 0, 0); set("link unc handle to local", hu, buf, len, 11); printf(" | exists %d\n", exists(t));
    len = link_info_raw(L"h-u8.txt", 0, 0); set("link unc handle to bare name", hu, buf, len, 11); printf("\n");
    swprintf(nt, MAX_PATH, L"\\??\\UNC\\nosuch1680.invalid\\share\\h.txt");
    len = link_info_raw(nt, 0, 0); set("link local handle to no server", h, buf, len, 11); printf("\n");
    CloseHandle(hu);
    CloseHandle(h);
    /* A junction and FSCTL_GET_REPARSE_POINT over the share. */
    swprintf(t, MAX_PATH, L"%s\\j-unc", U); CreateDirectoryW(t, NULL); h = own_dir(t, GENERIC_WRITE);
    if (h == INVALID_HANDLE_VALUE) printf("u junction open: gle %lu\n", GetLastError());
    swprintf(t2, MAX_PATH, L"\\??\\%s", td); len = mount_data(rp, 0xA0000003, t2, td, 0); set_reparse("junction over unc", h, rp, len); printf("\n");
    CloseHandle(h);
    lpath(t, L"j-unc"); describe("junction over unc seen locally", t);
    /* A server that is not there. */
    swprintf(t, MAX_PATH, L"%s\\s.txt", N); sym("no server link", t, tf, 0);
    swprintf(t2, MAX_PATH, L"%s\\t.txt", N); lpath(t, L"s-nosuch"); sym("no server target", t, t2, 0); describe("no server target", t);
    swprintf(t, MAX_PATH, L"%s\\h.txt", N); r = CreateHardLinkW(t, tf, NULL); lresult("no server hard link", r); printf("\n");
    r = CreateHardLinkW(tf, t, NULL); lresult("hard link from no server", r); printf("\n");
}

static void l80_unprivileged(void) {
    WCHAR tf[MAX_PATH], td[MAX_PATH], t[MAX_PATH], t2[MAX_PATH], dev[64];
    DWORD v = 0xdead, size = sizeof v;
    LONG e;
    HANDLE h;
    ULONG n;
    lpath(tf, L"t-file.txt"); lpath(td, L"t-dir");
    e = RegGetValueW(HKEY_LOCAL_MACHINE, L"SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\AppModelUnlock", L"AllowDevelopmentWithoutDevLicense", RRF_RT_REG_DWORD, NULL, &v, &size);
    printf("p developer mode: %ld value %#lx\n", e, v);
    (void)dev;
    l80_setup();
    lpath(t, L"s-keep"); sym("keep", t, tf, 0);
    lpath(t, L"s-keepdir"); sym("keep dir", t, td, 1);
    privilege("start");
    adjust("disable", 0);
    privilege("disabled");
    lpath(t, L"s-dis"); sym("privilege disabled", t, tf, 0);
    adjust("remove", SE_PRIVILEGE_REMOVED);
    privilege("removed");
    lpath(t, L"s-np0"); sym("no privilege", t, tf, 0);
    lpath(t, L"s-np1"); sym("no privilege dir", t, td, 1);
    lpath(t, L"s-np2"); sym("no privilege unprivileged flag", t, tf, 2); describe("no privilege unprivileged flag", t);
    lpath(t, L"s-np3"); sym("no privilege dir unprivileged flag", t, td, 3);
    lpath(t, L"s-np0"); sym("no privilege flag 4", t, tf, 4);
    lpath(t, L"nofolder\\s-x"); sym("no privilege missing folder", t, tf, 0);
    lpath(t, L"s-keep"); sym("no privilege name taken", t, tf, 0);
    lpath(t, L"j-np"); CreateDirectoryW(t, NULL); h = own_dir(t, GENERIC_WRITE);
    swprintf(t2, MAX_PATH, L"\\??\\%s", td);
    n = mount_data(rp, 0xA000000C, t2, td, 0); set_reparse("no privilege symlink by fsctl", h, rp, n); printf("\n");
    n = mount_data(rp, 0xA0000003, t2, td, 0); set_reparse("no privilege junction", h, rp, n); printf("\n");
    CloseHandle(h);
    describe("no privilege junction", t);
    lpath(t, L"s-keep"); SetLastError(0xbeef); xr("no privilege delete link", DeleteFileW(t)); printf("\n");
    printf("c no privilege through link:"); lpath(t, L"s-keepdir\\in.txt"); content(t); printf("\n");
}

static void link1680(void) {
    l80_setup();
    l80_local();
}

void link1680u(void) { l80_unc(); }
void link1680p(void) { l80_unprivileged(); }
