/* pipezero2210.c: what a WriteFile of no bytes does to a read that waits
 * (#2210). The MSYS2 runtime ends its pty forwarding thread, which waits
 * in an overlapped ReadFile, with one: mintty's window stayed after bash's
 * `exit` until it did. (`pipe1518.c byte-write-empty` wrote first and read
 * after: nothing was there to read.)
 *
 * cl /nologo /W3 /MT pipezero2210.c
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>

static int serial;

/* A connected pair: `s` the server's end, `c` the client's. */
static void pair(DWORD mode, DWORD flags, HANDLE *s, HANDLE *c)
{
    char name[64];
    sprintf(name, "\\\\.\\pipe\\otw-zero2210-%lu-%d", GetCurrentProcessId(), ++serial);
    *s = CreateNamedPipeA(name, PIPE_ACCESS_DUPLEX | flags, mode, 1, 512, 512, 0, NULL);
    *c = CreateFileA(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, flags, NULL);
}

struct read {
    OVERLAPPED ov;
    HANDLE h;
    char buf[16];
};

static void start(const char *label, struct read *r, HANDLE h, DWORD len)
{
    DWORD n = 77;
    BOOL ret;
    memset(r, 0, sizeof *r);
    r->h = h;
    r->ov.hEvent = CreateEventA(NULL, TRUE, FALSE, NULL);
    SetLastError(0xdead);
    ret = ReadFile(h, r->buf, len, &n, &r->ov);
    printf("%s read ret=%d gle=%lu n=%lu\n", label, ret, GetLastError(), n);
}

static void look(const char *label, struct read *r)
{
    DWORD n = 77, event = WaitForSingleObject(r->ov.hEvent, 0);
    BOOL ret;
    SetLastError(0xdead);
    ret = GetOverlappedResult(r->h, &r->ov, &n, FALSE);
    printf("%s event=%lu ret=%d gle=%lu n=%lu internal=0x%lx data=\"%.*s\"\n", label, event, ret, GetLastError(), n, (unsigned long)r->ov.Internal, ret ? (int)n : 0, r->buf);
}

static void put(const char *label, HANDLE h, const char *text)
{
    DWORD n = 77;
    BOOL ret;
    OVERLAPPED ov;
    memset(&ov, 0, sizeof ov);
    SetLastError(0xdead);
    ret = WriteFile(h, text, (DWORD)strlen(text), &n, &ov);
    printf("%s write %d ret=%d gle=%lu n=%lu\n", label, (int)strlen(text), ret, GetLastError(), n);
}

/* One read waits; no bytes, then two. */
static void one(const char *p, DWORD mode, BOOL client_reads, DWORD len)
{
    char l[64];
    HANDLE s, c;
    struct read a, b;
    pair(mode, FILE_FLAG_OVERLAPPED, &s, &c);
    sprintf(l, "%s-first", p);
    start(l, &a, client_reads ? c : s, len);
    put(l, client_reads ? s : c, "");
    look(l, &a);
    sprintf(l, "%s-second", p);
    start(l, &b, client_reads ? c : s, 16);
    put(l, client_reads ? s : c, "go");
    look(l, &b);
    sprintf(l, "%s-first-after", p);
    look(l, &a);
    CloseHandle(c);
    CloseHandle(s);
}

/* Two reads wait: which of them the empty write ends. */
static void two(const char *p, DWORD mode)
{
    char l[64];
    HANDLE s, c;
    struct read a, b;
    pair(mode, FILE_FLAG_OVERLAPPED, &s, &c);
    sprintf(l, "%s-a", p);
    start(l, &a, s, 16);
    sprintf(l, "%s-b", p);
    start(l, &b, s, 16);
    put(p, c, "");
    sprintf(l, "%s-a", p);
    look(l, &a);
    sprintf(l, "%s-b", p);
    look(l, &b);
    put(p, c, "go");
    sprintf(l, "%s-a-after", p);
    look(l, &a);
    sprintf(l, "%s-b-after", p);
    look(l, &b);
    CloseHandle(c);
    CloseHandle(s);
}

/* A thread blocked in ReadFile of a synchronous end. */
struct blocked {
    HANDLE h;
    BOOL ret;
    DWORD gle, n;
    char buf[16];
};

static DWORD WINAPI block(LPVOID arg)
{
    struct blocked *b = arg;
    b->n = 77;
    SetLastError(0xdead);
    b->ret = ReadFile(b->h, b->buf, sizeof b->buf, &b->n, NULL);
    b->gle = GetLastError();
    return 0;
}

static void sync_read(const char *p, HANDLE r, HANDLE w)
{
    struct blocked b;
    DWORD n = 77, wait;
    BOOL ret;
    HANDLE t;
    memset(&b, 0, sizeof b);
    b.h = r;
    t = CreateThread(NULL, 0, block, &b, 0, NULL);
    printf("%s waits=%lu\n", p, WaitForSingleObject(t, 200));
    SetLastError(0xdead);
    ret = WriteFile(w, "", 0, &n, NULL);
    printf("%s write ret=%d gle=%lu n=%lu\n", p, ret, GetLastError(), n);
    wait = WaitForSingleObject(t, 1000);
    printf("%s read-over=%lu", p, wait);
    if (wait != WAIT_OBJECT_0) {
        WriteFile(w, "go", 2, &n, NULL);
        WaitForSingleObject(t, INFINITE);
    }
    printf(" ret=%d gle=%lu n=%lu\n", b.ret, b.gle, b.n);
    CloseHandle(t);
    CloseHandle(w);
    CloseHandle(r);
}

int main(void)
{
    HANDLE s, c;
    setvbuf(stdout, NULL, _IONBF, 0);
    one("byte-server", PIPE_TYPE_BYTE, FALSE, 16);
    one("byte-client", PIPE_TYPE_BYTE, TRUE, 16);
    one("byte-read0", PIPE_TYPE_BYTE, FALSE, 0);
    one("message", PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE, FALSE, 16);
    one("message-as-bytes", PIPE_TYPE_MESSAGE, FALSE, 16);
    two("byte-two", PIPE_TYPE_BYTE);
    two("message-two", PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE);
    pair(PIPE_TYPE_BYTE, 0, &s, &c);
    sync_read("sync-byte", s, c);
    pair(PIPE_TYPE_MESSAGE, 0, &s, &c);
    sync_read("sync-message-as-bytes", s, c);
    CreatePipe(&s, &c, NULL, 0);
    sync_read("anonymous", s, c);
    return 0;
}
