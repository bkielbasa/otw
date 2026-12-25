/* DisconnectNamedPipe of a connected pipe's CLIENT end (#1582), and of the
 * ends of an anonymous pipe, and QueryDosDevice(NULL) with every buffer
 * size from 0 to the whole list's (#1535: which names a short buffer gets).
 *
 * Each pipe line: a case, then "ret=R gle=E" (gle 0 when ret is TRUE) and
 * what the call gave. Nothing here blocks: a read is made only when a
 * peek found data.
 *
 * cl /nologo /W3 /MT pipe1582.c
 * pipe1582.exe: the pipe cases; pipe1582.exe dos: the QueryDosDevice sizes.
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>

static int serial;

static void res(const char *label, BOOL ret, DWORD gle)
{
    printf("%s: ret=%d gle=%lu", label, ret ? 1 : 0, ret ? 0UL : gle);
}

static void disc(const char *label, HANDLE h)
{
    BOOL ret;
    SetLastError(0xdead);
    ret = DisconnectNamedPipe(h);
    res(label, ret, GetLastError());
    printf("\n");
}

static void wr(const char *label, HANDLE h, const char *p, DWORD len)
{
    DWORD n = 0xdead;
    BOOL ret;
    SetLastError(0xdead);
    ret = WriteFile(h, p, len, &n, NULL);
    res(label, ret, GetLastError());
    printf(" n=%lu\n", n);
}

static void pk(const char *label, HANDLE h)
{
    DWORD n = 0xdead, avail = 0xdead, left = 0xdead;
    char b[64];
    BOOL ret;
    SetLastError(0xdead);
    ret = PeekNamedPipe(h, b, sizeof b, &n, &avail, &left);
    res(label, ret, GetLastError());
    printf(" n=%lu avail=%lu left=%lu\n", n, avail, left);
}

/* Reads only when a peek found something (else it would block). */
static void rd(const char *label, HANDLE h)
{
    DWORD n = 0xdead, avail = 0;
    char b[64];
    BOOL ret;
    SetLastError(0xdead);
    if (PeekNamedPipe(h, NULL, 0, NULL, &avail, NULL) && avail == 0) {
        printf("%s: skipped (nothing to read)\n", label);
        return;
    }
    SetLastError(0xdead);
    ret = ReadFile(h, b, sizeof b, &n, NULL);
    res(label, ret, GetLastError());
    printf(" n=%lu", n);
    if (ret && n) {
        DWORD i;
        printf(" data=\"");
        for (i = 0; i < n; i++) putchar(b[i] >= 32 && b[i] < 127 ? b[i] : '.');
        printf("\"");
    }
    printf("\n");
}

static void state(const char *label, HANDLE h)
{
    DWORD st = 0xdead, inst = 0xdead;
    BOOL ret;
    SetLastError(0xdead);
    ret = GetNamedPipeHandleStateA(h, &st, &inst, NULL, NULL, NULL, 0);
    res(label, ret, GetLastError());
    printf(" state=%lx instances=%lu\n", st, inst);
}

static void info(const char *label, HANDLE h)
{
    DWORD flags = 0xdead, out = 0xdead, in = 0xdead, max = 0xdead;
    BOOL ret;
    SetLastError(0xdead);
    ret = GetNamedPipeInfo(h, &flags, &out, &in, &max);
    res(label, ret, GetLastError());
    printf(" flags=%lx out=%lu in=%lu max=%lu\n", flags, out, in, max);
}

static void flush(const char *label, HANDLE h)
{
    BOOL ret;
    SetLastError(0xdead);
    ret = FlushFileBuffers(h);
    res(label, ret, GetLastError());
    printf("\n");
}

static void cn(const char *label, HANDLE s)
{
    BOOL ret;
    SetLastError(0xdead);
    ret = ConnectNamedPipe(s, NULL);
    res(label, ret, GetLastError());
    printf("\n");
}

static HANDLE mk(const char *label, char *nm, DWORD pmode, DWORD open, DWORD cflags)
{
    HANDLE s, c;
    sprintf(nm, "\\\\.\\pipe\\pipe1582-%lu-%d", GetCurrentProcessId(), ++serial);
    s = CreateNamedPipeA(nm, PIPE_ACCESS_DUPLEX | open, pmode, 4, 512, 512, 0, NULL);
    c = CreateFileA(nm, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, cflags, NULL);
    printf("%s-setup: server=%d client=%d\n", label, s != INVALID_HANDLE_VALUE, c != INVALID_HANDLE_VALUE);
    if (c == INVALID_HANDLE_VALUE) printf("%s-setup: gle=%lu\n", label, GetLastError());
    SetLastError(0);
    /* A client opened before ConnectNamedPipe is connected already. */
    cn(label, s);
    /* The client handle is returned through the name's last slot. */
    *(HANDLE *)(nm + 128) = c;
    return s;
}

static void client_end(const char *tag, DWORD pmode, DWORD open, DWORD cflags)
{
    char nm[256], l[64];
    HANDLE s, c, s2, c2;
    memset(nm, 0, sizeof nm);
    s = mk(tag, nm, pmode, open, cflags);
    c = *(HANDLE *)(nm + 128);
    sprintf(l, "%s-server-write", tag); wr(l, s, "hello", 5);
    sprintf(l, "%s-client-write", tag); wr(l, c, "abc", 3);
    sprintf(l, "%s-client-disconnect", tag); disc(l, c);
    sprintf(l, "%s-client-peek", tag); pk(l, c);
    sprintf(l, "%s-client-read", tag); rd(l, c);
    sprintf(l, "%s-client-write-after", tag); wr(l, c, "x", 1);
    sprintf(l, "%s-client-state", tag); state(l, c);
    sprintf(l, "%s-client-info", tag); info(l, c);
    sprintf(l, "%s-server-peek", tag); pk(l, s);
    sprintf(l, "%s-server-read", tag); rd(l, s);
    sprintf(l, "%s-server-read-2", tag); rd(l, s);
    sprintf(l, "%s-server-write-after", tag); wr(l, s, "y", 1);
    sprintf(l, "%s-client-flush", tag); flush(l, c);
    sprintf(l, "%s-client-disconnect-again", tag); disc(l, c);
    sprintf(l, "%s-server-state", tag); state(l, s);
    sprintf(l, "%s-server-connect-again", tag); cn(l, s);
    sprintf(l, "%s-server-disconnect", tag); disc(l, s);
    sprintf(l, "%s-client-after-server-disconnect", tag); disc(l, c);
    sprintf(l, "%s-client-write-after-server-disconnect", tag); wr(l, c, "z", 1);
    CloseHandle(c);
    CloseHandle(s);

    /* A client end with nothing in flight, then the server's end. */
    memset(nm, 0, sizeof nm);
    s2 = mk(tag, nm, pmode, open, cflags);
    c2 = *(HANDLE *)(nm + 128);
    sprintf(l, "%s-quiet-client-disconnect", tag); disc(l, c2);
    sprintf(l, "%s-quiet-server-write", tag); wr(l, s2, "q", 1);
    sprintf(l, "%s-quiet-client-peek", tag); pk(l, c2);
    sprintf(l, "%s-quiet-server-peek", tag); pk(l, s2);
    sprintf(l, "%s-quiet-client-close", tag); { BOOL ok = CloseHandle(c2); res(l, ok, GetLastError()); printf("\n"); }
    sprintf(l, "%s-quiet-server-write-after-close", tag); wr(l, s2, "r", 1);
    sprintf(l, "%s-quiet-server-peek-after-close", tag); pk(l, s2);
    sprintf(l, "%s-quiet-server-disconnect", tag); disc(l, s2);
    CloseHandle(s2);
}

/* Handles of a CreatePipe pipe, and of a file and a console-less event. */
static void other_handles(void)
{
    HANDLE r, w, f;
    char tmp[MAX_PATH];
    CreatePipe(&r, &w, NULL, 0);
    disc("anon-write-end-first-disconnect", w);
    disc("anon-write-end-first-disconnect-again", w);
    wr("anon-write-after-own-disconnect", w, "a", 1);
    CloseHandle(r);
    CloseHandle(w);
    CreatePipe(&r, &w, NULL, 0);
    disc("anon-read-end-disconnect", r);
    disc("anon-write-end-disconnect", w);
    CloseHandle(r);
    CloseHandle(w);
    f = CreateEventA(NULL, FALSE, FALSE, NULL);
    disc("event-disconnect", f);
    CloseHandle(f);
    GetTempPathA(sizeof tmp, tmp);
    strcat(tmp, "pipe1582.tmp");
    f = CreateFileA(tmp, GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_FLAG_DELETE_ON_CLOSE, NULL);
    disc("file-disconnect", f);
    CloseHandle(f);
    disc("invalid-disconnect", INVALID_HANDLE_VALUE);
    disc("null-disconnect", NULL);
}

/* QueryDosDeviceW/A(NULL, buffer, size) for every size to the whole list's:
 * where what is stored changes. The names stay on the runner; only their
 * lengths are printed. */
static wchar_t full[65536], part[65536];
static char afull[65536], apart[65536];

static void dos_sizes(void)
{
    DWORD n, size, prev = 0xffffffff, shown;
    int i, count = 0, lens[2048];
    wchar_t *p;
    SetLastError(0);
    n = QueryDosDeviceW(NULL, full, 65536);
    printf("dos full=%lu err=%lu\n", n, GetLastError());
    for (p = full; *p && count < 2048; p += wcslen(p) + 1) lens[count++] = (int)wcslen(p);
    printf("dos names=%d lengths:", count);
    for (i = 0; i < count; i++) printf(" %d", lens[i]);
    printf("\n");
    printf("dos w written by size (a size where the stored length changes: size=chars ret/err):\n");
    for (size = 0; size <= n + 2; size++) {
        int w;
        DWORD r, e;
        wmemset(part, 0x2A2A, 65536);
        SetLastError(0);
        r = QueryDosDeviceW(NULL, part, size);
        e = GetLastError();
        w = 65536;
        while (w > 0 && part[w - 1] == 0x2A2A) w--;
        shown = (DWORD)w * 4 + (r ? 2 : 0) + (e == 122 ? 1 : 0);
        if (shown != prev) {
            printf("  w %lu=%d %s/%lu\n", size, w, r ? "ok" : "0", e);
            prev = shown;
        }
    }
    prev = 0xffffffff;
    SetLastError(0);
    n = QueryDosDeviceA(NULL, afull, 65536);
    printf("dos a full=%lu err=%lu\n", n, GetLastError());
    for (size = 0; size <= n + 2; size++) {
        int w;
        DWORD r, e;
        memset(apart, 0x2A, 65536);
        SetLastError(0);
        r = QueryDosDeviceA(NULL, apart, size);
        e = GetLastError();
        w = 65536;
        while (w > 0 && apart[w - 1] == 0x2A) w--;
        shown = (DWORD)w * 4 + (r ? 2 : 0) + (e == 122 ? 1 : 0);
        if (shown != prev) {
            printf("  a %lu=%d %s/%lu\n", size, w, r ? "ok" : "0", e);
            prev = shown;
        }
    }
}

typedef struct { USHORT Length, MaximumLength; PWSTR Buffer; } USTR;
typedef struct { USTR Name, TypeName; } DIRINFO;
typedef struct { ULONG Length; PVOID Root; USTR *Name; ULONG Attr; PVOID Sd, Qos; } OBJATTR;
typedef LONG (NTAPI *OpenDir)(HANDLE *, ULONG, OBJATTR *);
typedef LONG (NTAPI *QueryDir)(HANDLE, PVOID, ULONG, BOOLEAN, BOOLEAN, ULONG *, ULONG *);

/* How many entries each NtQueryDirectoryObject call of "\\??" returns for
 * a buffer of several sizes (only counts are printed). */
static void nt_sizes(void)
{
    static char buf[1 << 20];
    HMODULE nt = GetModuleHandleA("ntdll.dll");
    OpenDir open = (OpenDir)GetProcAddress(nt, "NtOpenDirectoryObject");
    QueryDir query = (QueryDir)GetProcAddress(nt, "NtQueryDirectoryObject");
    static wchar_t path[] = L"\\??";
    USTR us = {6, 8, path};
    OBJATTR oa = {sizeof oa, NULL, &us, 0x40, NULL, NULL};
    HANDLE dir = NULL;
    LONG st = open(&dir, 1, &oa);
    printf("nt open status=%lx\n", (ULONG)st);
    {
        ULONG sizes[] = {104, 200, 512, 1024, 2048, 4096, 8192, 9000, 16384, 65536};
        static wchar_t gpath[] = L"\\GLOBAL??";
        USTR gus = {18, 20, gpath};
        OBJATTR goa = {sizeof goa, NULL, &gus, 0x40, NULL, NULL};
        HANDLE gdir = NULL;
        for (int which = 0; which < 2; which++) {
            HANDLE h;
            if (which) printf("nt open global status=%lx\n", (ULONG)open(&gdir, 1, &goa));
            h = which ? gdir : dir;
            for (int single = 0; single < 2; single++)
                for (int i = which ? 0 : 9; i < 10; i++) {
                    ULONG ctx = 0, ret = 0, calls = 0, total = 0;
                    BOOLEAN restart = TRUE;
                    printf("nt dir=%s single=%d buffer=%lu counts(bytes):", which ? "global" : "session", single, sizes[i]);
                    for (;;) {
                        ULONG k = 0;
                        DIRINFO *d = (DIRINFO *)buf;
                        memset(buf, 0, sizes[i]);
                        st = query(h, buf, sizes[i], (BOOLEAN)single, restart, &ctx, &ret);
                        restart = FALSE;
                        if (st < 0 && st != 0x105) break;
                        while (d[k].Name.Buffer) k++;
                        if (calls < 12) printf(" %lu(%lu,%lx)", k, ret, (ULONG)st);
                        total += k;
                        if (st == 0 || ++calls > 400) break;
                    }
                    printf(" calls=%lu total=%lu last-status=%lx\n", calls + 1, total, (ULONG)st);
                }
        }
    }
}

int main(int argc, char **argv)
{
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("pipe1582 start\n");
    if (argc > 1 && argv[1][0] == 'n') {
        nt_sizes();
    } else if (argc > 1 && argv[1][0] == 'd') {
        dos_sizes();
    } else {
        client_end("byte", PIPE_TYPE_BYTE, 0, 0);
        client_end("msg", PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE, 0, 0);
        other_handles();
    }
    printf("end\n");
    return 0;
}
