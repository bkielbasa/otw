/* Message-type named pipes (#1518): what reads, writes, PeekNamedPipe,
 * TransactNamedPipe, CallNamedPipe, SetNamedPipeHandleState,
 * GetNamedPipeHandleState and GetNamedPipeInfo do with PIPE_TYPE_MESSAGE
 * and PIPE_READMODE_MESSAGE, and the same calls on byte-type and anonymous
 * pipes.
 *
 * Each line: a case, then "ret=R gle=E" (gle 0 when ret is TRUE), then
 * what the call gave (n= bytes, data="...", avail= left= of a peek,
 * state= instances= of a handle state, flags= out= in= max= of the info).
 * A synchronous call that blocks is ended after 1.5 s by CancelSynchronousIo
 * from a watchdog thread: it fails with 995 (ERROR_OPERATION_ABORTED).
 *
 * cl /nologo /W3 /MT pipe1518.c
 */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#pragma comment(lib, "user32.lib")

static HANDLE g_main, g_arm, g_disarm;
static int g_serial;
static char buf[256];

static DWORD WINAPI watchdog(void *unused)
{
    (void)unused;
    for (;;) {
        WaitForSingleObject(g_arm, INFINITE);
        if (WaitForSingleObject(g_disarm, 1500) == WAIT_TIMEOUT) {
            CancelSynchronousIo(g_main);
            WaitForSingleObject(g_disarm, INFINITE);
        }
    }
}

#define ARM() SetEvent(g_arm)
#define DISARM() SetEvent(g_disarm)

static void data(const char *p, DWORD n)
{
    DWORD i;
    printf(" data=\"");
    for (i = 0; i < n && i < 40; i++)
        putchar(p[i] >= 32 && p[i] < 127 ? p[i] : '.');
    printf("\"");
}

static void res(const char *label, BOOL ret, DWORD gle)
{
    printf("%s ret=%d gle=%lu", label, ret ? 1 : 0, ret ? 0 : gle);
}

static void rd(const char *label, HANDLE h, DWORD len)
{
    DWORD n = 0xdead, gle;
    BOOL ret;
    memset(buf, '.', sizeof buf);
    SetLastError(0xdead);
    ARM();
    ret = ReadFile(h, buf, len, &n, NULL);
    gle = GetLastError();
    DISARM();
    res(label, ret, gle);
    printf(" n=%lu", n);
    if (n != 0xdead)
        data(buf, n);
    printf("\n");
}

static void wr(const char *label, HANDLE h, const char *p, DWORD len)
{
    DWORD n = 0xdead, gle;
    BOOL ret;
    SetLastError(0xdead);
    ARM();
    ret = WriteFile(h, p, len, &n, NULL);
    gle = GetLastError();
    DISARM();
    res(label, ret, gle);
    printf(" n=%lu\n", n);
}

static void pk(const char *label, HANDLE h, DWORD len)
{
    DWORD n = 0xdead, avail = 0xdead, left = 0xdead, gle;
    BOOL ret;
    memset(buf, '.', sizeof buf);
    SetLastError(0xdead);
    ret = PeekNamedPipe(h, len ? buf : NULL, len, &n, &avail, &left);
    gle = GetLastError();
    res(label, ret, gle);
    printf(" n=%lu avail=%lu left=%lu", n, avail, left);
    if (n != 0xdead)
        data(buf, n);
    printf("\n");
}

static void mode(const char *label, HANDLE h, DWORD m)
{
    BOOL ret;
    SetLastError(0xdead);
    ret = SetNamedPipeHandleState(h, &m, NULL, NULL);
    res(label, ret, GetLastError());
    printf("\n");
}

static void state(const char *label, HANDLE h)
{
    DWORD st = 0xdead, inst = 0xdead;
    BOOL ret;
    SetLastError(0xdead);
    ret = GetNamedPipeHandleState(h, &st, &inst, NULL, NULL, NULL, 0);
    res(label, ret, GetLastError());
    printf(" state=0x%lx instances=%lu\n", st, inst);
}

static void info(const char *label, HANDLE h)
{
    DWORD flags = 0xdead, out = 0xdead, in = 0xdead, max = 0xdead;
    BOOL ret;
    SetLastError(0xdead);
    ret = GetNamedPipeInfo(h, &flags, &out, &in, &max);
    res(label, ret, GetLastError());
    printf(" flags=0x%lx out=%lu in=%lu max=%lu\n", flags, out, in, max);
}

static void name(char *out)
{
    sprintf(out, "\\\\.\\pipe\\pipe1518-%lu-%d", GetCurrentProcessId(), ++g_serial);
}

/* A server end (instances 4, both sizes `size`) and a client end opened
 * to it; `open` adds to PIPE_ACCESS_DUPLEX, `cflags` are the client's. */
static BOOL pair(DWORD open, DWORD pmode, DWORD size, DWORD cflags, HANDLE *s, HANDLE *c)
{
    char n[MAX_PATH];
    name(n);
    *s = CreateNamedPipeA(n, PIPE_ACCESS_DUPLEX | open, pmode, 4, size, size, 0, NULL);
    if (*s == INVALID_HANDLE_VALUE) {
        printf("pair-failed gle=%lu\n", GetLastError());
        return FALSE;
    }
    *c = CreateFileA(n, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, cflags, NULL);
    if (*c == INVALID_HANDLE_VALUE) {
        printf("pair-client-failed gle=%lu\n", GetLastError());
        return FALSE;
    }
    return TRUE;
}

static void done(HANDLE s, HANDLE c)
{
    CloseHandle(c);
    CloseHandle(s);
}

#define MSG (PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE)

/* Synchronous reads and writes of a message pipe, both directions. */
static void sync_messages(void)
{
    HANDLE s, c;
    if (!pair(0, MSG, 512, 0, &s, &c))
        return;
    state("msg-server-state", s);
    state("msg-client-state", c);
    info("msg-server-info", s);
    info("msg-client-info", c);
    mode("msg-client-mode", c, PIPE_READMODE_MESSAGE);
    state("msg-client-state-after", c);

    wr("msg-write10", c, "0123456789", 10);
    pk("msg-peek-full", s, 64);
    pk("msg-peek-short", s, 3);
    pk("msg-peek-none", s, 0);
    rd("msg-read4", s, 4);
    pk("msg-peek-partial", s, 64);
    pk("msg-peek-partial-short", s, 2);
    rd("msg-read-rest", s, 64);

    wr("msg-write-ab", c, "ab", 2);
    wr("msg-write-cd", c, "cd", 2);
    pk("msg-peek-two", s, 64);
    rd("msg-read-ab", s, 64);
    rd("msg-read-cd", s, 64);

    wr("msg-write-empty", c, "", 0);
    pk("msg-peek-empty", s, 64);
    wr("msg-write-x", c, "x", 1);
    pk("msg-peek-empty-x", s, 64);
    rd("msg-read-empty", s, 64);
    rd("msg-read-x", s, 64);

    wr("msg-write-hello", c, "hello", 5);
    rd("msg-read-zero", s, 0);
    pk("msg-peek-after-zero", s, 64);
    rd("msg-read-hello", s, 64);

    /* The other way. */
    wr("msg-server-write", s, "server-msg", 10);
    rd("msg-client-read3", c, 3);
    rd("msg-client-read-rest", c, 64);

    /* Nothing there: the read blocks. */
    rd("msg-read-nothing", s, 64);

    /* A byte read mode on the message pipe. */
    mode("msg-server-bytemode", s, PIPE_READMODE_BYTE);
    state("msg-server-state-byte", s);
    wr("msg-write-ab2", c, "ab", 2);
    wr("msg-write-cd2", c, "cd", 2);
    pk("msg-bytemode-peek", s, 64);
    rd("msg-bytemode-read3", s, 3);
    rd("msg-bytemode-read-rest", s, 64);
    wr("msg-write-empty2", c, "", 0);
    wr("msg-write-y", c, "y", 1);
    rd("msg-bytemode-read-empty", s, 64);
    mode("msg-server-msgmode", s, PIPE_READMODE_MESSAGE);
    wr("msg-write-0123", c, "0123", 4);
    rd("msg-read2-switch", s, 2);
    mode("msg-server-bytemode2", s, PIPE_READMODE_BYTE);
    wr("msg-write-zz", c, "zz", 2);
    rd("msg-bytemode-after-partial", s, 64);
    mode("msg-server-bad-mode", s, 4);
    mode("msg-server-nowait", s, PIPE_READMODE_MESSAGE | PIPE_NOWAIT);
    state("msg-server-state-nowait", s);
    rd("msg-nowait-read-nothing", s, 64);
    mode("msg-server-wait", s, PIPE_READMODE_MESSAGE | PIPE_WAIT);
    done(s, c);
}

/* A byte-type pipe; one made with message read mode. */
static void byte_pipes(void)
{
    HANDLE s, c;
    char n[MAX_PATH];
    if (!pair(0, PIPE_TYPE_BYTE, 512, 0, &s, &c))
        return;
    state("byte-server-state", s);
    info("byte-server-info", s);
    info("byte-client-info", c);
    mode("byte-client-msgmode", c, PIPE_READMODE_MESSAGE);
    mode("byte-server-msgmode", s, PIPE_READMODE_MESSAGE);
    mode("byte-server-bytemode", s, PIPE_READMODE_BYTE);
    wr("byte-write-ab", c, "ab", 2);
    wr("byte-write-cd", c, "cd", 2);
    pk("byte-peek", s, 64);
    rd("byte-read3", s, 3);
    rd("byte-read-rest", s, 64);
    wr("byte-write-empty", c, "", 0);
    pk("byte-peek-empty", s, 64);
    rd("byte-read-after-empty", s, 64);
    done(s, c);

    name(n);
    SetLastError(0xdead);
    s = CreateNamedPipeA(n, PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE | PIPE_READMODE_MESSAGE, 4, 512, 512, 0, NULL);
    printf("byte-create-msgmode ok=%d gle=%lu\n", s != INVALID_HANDLE_VALUE, s != INVALID_HANDLE_VALUE ? 0 : GetLastError());
    if (s != INVALID_HANDLE_VALUE)
        CloseHandle(s);

    /* The read mode of a message pipe's client asked in CreateFile's
     * absence: the second instance's server in byte read mode. */
    name(n);
    s = CreateNamedPipeA(n, PIPE_ACCESS_DUPLEX, PIPE_TYPE_MESSAGE, 4, 512, 512, 0, NULL);
    state("msgtype-bytemode-state", s);
    info("msgtype-bytemode-info", s);
    CloseHandle(s);
}

/* Anonymous pipes. */
static void anonymous(void)
{
    HANDLE r, w;
    if (!CreatePipe(&r, &w, NULL, 0)) {
        printf("anon-failed gle=%lu\n", GetLastError());
        return;
    }
    info("anon-read-info", r);
    info("anon-write-info", w);
    state("anon-read-state", r);
    state("anon-write-state", w);
    mode("anon-msgmode", r, PIPE_READMODE_MESSAGE);
    mode("anon-bytemode", r, PIPE_READMODE_BYTE);
    wr("anon-write-ab", w, "ab", 2);
    wr("anon-write-cd", w, "cd", 2);
    pk("anon-peek", r, 64);
    rd("anon-read", r, 64);
    CloseHandle(r);
    CloseHandle(w);
}

/* Each end closing in the middle of a message. */
static void closing(void)
{
    HANDLE s, c;
    if (!pair(0, MSG, 512, 0, &s, &c))
        return;
    mode("close-client-mode", c, PIPE_READMODE_MESSAGE);
    wr("close-write10", c, "0123456789", 10);
    wr("close-write-ab", c, "ab", 2);
    CloseHandle(c);
    pk("close-writer-gone-peek", s, 64);
    rd("close-writer-gone-read4", s, 4);
    rd("close-writer-gone-rest", s, 64);
    rd("close-writer-gone-ab", s, 64);
    rd("close-writer-gone-after", s, 64);
    CloseHandle(s);

    if (!pair(0, MSG, 512, 0, &s, &c))
        return;
    mode("close2-client-mode", c, PIPE_READMODE_MESSAGE);
    wr("close2-server-write", s, "0123456789", 10);
    rd("close2-client-read4", c, 4);
    CloseHandle(c);
    wr("close2-write-reader-gone", s, "ab", 2);
    pk("close2-peek-reader-gone", s, 64);
    CloseHandle(s);

    /* The server's own end closed with a message unread by the client. */
    if (!pair(0, MSG, 512, 0, &s, &c))
        return;
    mode("close3-client-mode", c, PIPE_READMODE_MESSAGE);
    wr("close3-server-write", s, "abcdef", 6);
    CloseHandle(s);
    rd("close3-client-read2", c, 2);
    rd("close3-client-rest", c, 64);
    rd("close3-client-after", c, 64);
    CloseHandle(c);
}

struct writer {
    HANDLE h;
    DWORD len;
    BOOL ret;
    DWORD gle, n;
};

static DWORD WINAPI write_thread(void *p)
{
    static char big[100000];
    struct writer *w = p;
    memset(big, 'w', sizeof big);
    w->n = 0xdead;
    w->ret = WriteFile(w->h, big, w->len, &w->n, NULL);
    w->gle = GetLastError();
    return 0;
}

/* Writes larger than the pipe's buffer. */
static void big_writes(void)
{
    HANDLE s, c, t;
    struct writer w;
    static char big[1000];
    DWORD n, left;
    memset(big, 'b', sizeof big);
    if (!pair(0, MSG, 16, 0, &s, &c))
        return;
    info("big-info", s);
    mode("big-client-mode", c, PIPE_READMODE_MESSAGE);
    wr("big-write100", c, big, 100);
    pk("big-peek-after-blocked", s, 64);
    done(s, c);

    if (!pair(0, MSG, 16, 0, &s, &c))
        return;
    w.h = c;
    w.len = 100;
    t = CreateThread(NULL, 0, write_thread, &w, 0, NULL);
    Sleep(300);
    printf("big-thread-still-writing=%d\n", WaitForSingleObject(t, 0) == WAIT_TIMEOUT);
    pk("big-thread-peek", s, 8);
    rd("big-thread-read40", s, 40);
    rd("big-thread-read-rest", s, 100);
    WaitForSingleObject(t, 2000);
    res("big-thread-write", w.ret, w.gle);
    printf(" n=%lu\n", w.n);
    CloseHandle(t);
    done(s, c);

    /* Without waiting: message and byte pipes. */
    if (!pair(0, MSG | PIPE_NOWAIT, 16, 0, &s, &c))
        return;
    mode("nowait-client-mode", c, PIPE_READMODE_MESSAGE | PIPE_NOWAIT);
    wr("nowait-msg-write100", c, big, 100);
    pk("nowait-msg-peek", s, 64);
    wr("nowait-msg-write8", c, big, 8);
    wr("nowait-msg-write12", c, big, 12);
    pk("nowait-msg-peek2", s, 64);
    rd("nowait-msg-read", s, 64);
    rd("nowait-msg-read2", s, 64);
    rd("nowait-msg-read-nothing", s, 64);
    done(s, c);

    if (!pair(0, PIPE_TYPE_BYTE | PIPE_NOWAIT, 16, 0, &s, &c))
        return;
    mode("nowait-byte-client-mode", c, PIPE_READMODE_BYTE | PIPE_NOWAIT);
    wr("nowait-byte-write100", c, big, 100);
    pk("nowait-byte-peek", s, 64);
    wr("nowait-byte-write100-again", c, big, 100);
    rd("nowait-byte-read-nothing-client", c, 64);
    done(s, c);
    (void)n;
    (void)left;
}

static void gor(const char *label, HANDLE h, OVERLAPPED *ov)
{
    DWORD n = 0xdead;
    BOOL ret;
    SetLastError(0xdead);
    ret = GetOverlappedResult(h, ov, &n, TRUE);
    res(label, ret, GetLastError());
    printf(" n=%lu internal=0x%llx event=%d", n, (unsigned long long)ov->Internal, WaitForSingleObject(ov->hEvent, 0) == WAIT_OBJECT_0);
    data(buf, n == 0xdead ? 0 : n);
    printf("\n");
}

static void ovread(const char *label, HANDLE h, DWORD len, OVERLAPPED *ov)
{
    DWORD n = 0xdead;
    BOOL ret;
    HANDLE e = ov->hEvent;
    memset(ov, 0, sizeof *ov);
    ov->hEvent = e;
    memset(buf, '.', sizeof buf);
    SetLastError(0xdead);
    ret = ReadFile(h, buf, len, &n, ov);
    res(label, ret, GetLastError());
    printf(" n=%lu internal=0x%llx\n", n, (unsigned long long)ov->Internal);
}

/* Overlapped reads; a completion port. */
static void overlapped(void)
{
    HANDLE s, c, port;
    OVERLAPPED ov, *got;
    DWORD n;
    ULONG_PTR key;
    BOOL ret;
    if (!pair(FILE_FLAG_OVERLAPPED, MSG, 512, 0, &s, &c))
        return;
    ov.hEvent = CreateEventA(NULL, TRUE, FALSE, NULL);
    wr("ov-write10", c, "0123456789", 10);
    ovread("ov-read4", s, 4, &ov);
    gor("ov-read4-result", s, &ov);
    ovread("ov-read-rest", s, 64, &ov);
    gor("ov-read-rest-result", s, &ov);

    ovread("ov-pending-read4", s, 4, &ov);
    wr("ov-pending-write8", c, "abcdefgh", 8);
    gor("ov-pending-result", s, &ov);
    ovread("ov-pending-rest", s, 64, &ov);
    gor("ov-pending-rest-result", s, &ov);

    wr("ov-write-hello", c, "hello", 5);
    ovread("ov-read-zero", s, 0, &ov);
    gor("ov-read-zero-result", s, &ov);
    ovread("ov-read-hello", s, 64, &ov);
    gor("ov-read-hello-result", s, &ov);

    wr("ov-write-empty", c, "", 0);
    ovread("ov-read-empty", s, 64, &ov);
    gor("ov-read-empty-result", s, &ov);

    port = CreateIoCompletionPort(s, NULL, 7, 0);
    wr("port-write10", c, "0123456789", 10);
    ovread("port-read4", s, 4, &ov);
    n = 0xdead;
    got = NULL;
    SetLastError(0xdead);
    ret = GetQueuedCompletionStatus(port, &n, &key, &got, 1000);
    res("port-read4-packet", ret, GetLastError());
    printf(" n=%lu key=%lu ov=%s\n", n, (unsigned long)key, got == &ov ? "same" : got ? "other" : "null");
    ovread("port-read-rest", s, 64, &ov);
    n = 0xdead;
    got = NULL;
    SetLastError(0xdead);
    ret = GetQueuedCompletionStatus(port, &n, &key, &got, 1000);
    res("port-read-rest-packet", ret, GetLastError());
    printf(" n=%lu key=%lu ov=%s\n", n, (unsigned long)key, got == &ov ? "same" : got ? "other" : "null");
    CloseHandle(ov.hEvent);
    done(s, c);
    CloseHandle(port);
}

struct echo {
    HANDLE h;
    BOOL connect;
};

/* The server's side of a transaction: one message read, "R:" and it
 * written back. */
static DWORD WINAPI echo_thread(void *p)
{
    struct echo *e = p;
    char in[64], out[70];
    DWORD n = 0, m;
    if (e->connect)
        ConnectNamedPipe(e->h, NULL);
    if (!ReadFile(e->h, in, sizeof in, &n, NULL) && GetLastError() != ERROR_MORE_DATA)
        return 1;
    out[0] = 'R';
    out[1] = ':';
    memcpy(out + 2, in, n);
    WriteFile(e->h, out, n + 2, &m, NULL);
    if (e->connect) {
        FlushFileBuffers(e->h);
        DisconnectNamedPipe(e->h);
    }
    return 0;
}

static void transact(const char *label, HANDLE c, DWORD outlen)
{
    DWORD n = 0xdead, gle;
    BOOL ret;
    memset(buf, '.', sizeof buf);
    SetLastError(0xdead);
    ARM();
    ret = TransactNamedPipe(c, "ping", 4, buf, outlen, &n, NULL);
    gle = GetLastError();
    DISARM();
    res(label, ret, gle);
    printf(" n=%lu", n);
    if (n != 0xdead)
        data(buf, n);
    printf("\n");
}

static void transactions(void)
{
    HANDLE s, c, t;
    struct echo e;
    char n[MAX_PATH], out[64];
    DWORD got;
    BOOL ret;
    if (!pair(0, MSG, 512, 0, &s, &c))
        return;
    e.h = s;
    e.connect = FALSE;
    transact("transact-bytemode", c, 64);
    mode("transact-client-mode", c, PIPE_READMODE_MESSAGE);
    pk("transact-bytemode-left", s, 64);
    rd("transact-bytemode-drain", s, 64);
    t = CreateThread(NULL, 0, echo_thread, &e, 0, NULL);
    transact("transact", c, 64);
    WaitForSingleObject(t, 2000);
    CloseHandle(t);
    t = CreateThread(NULL, 0, echo_thread, &e, 0, NULL);
    transact("transact-short", c, 2);
    WaitForSingleObject(t, 2000);
    CloseHandle(t);
    rd("transact-short-rest", c, 64);
    wr("transact-unread-write", s, "zz", 2);
    transact("transact-unread", c, 64);
    pk("transact-unread-server-peek", s, 64);
    rd("transact-unread-drain", c, 64);
    done(s, c);

    /* Overlapped. */
    if (!pair(0, MSG, 512, FILE_FLAG_OVERLAPPED, &s, &c))
        return;
    {
        OVERLAPPED ov;
        DWORD m = PIPE_READMODE_MESSAGE;
        SetNamedPipeHandleState(c, &m, NULL, NULL);
        memset(&ov, 0, sizeof ov);
        ov.hEvent = CreateEventA(NULL, TRUE, FALSE, NULL);
        got = 0xdead;
        SetLastError(0xdead);
        ret = TransactNamedPipe(c, "ping", 4, buf, 64, &got, &ov);
        res("transact-ov", ret, GetLastError());
        printf(" n=%lu internal=0x%llx\n", got, (unsigned long long)ov.Internal);
        rd("transact-ov-server-read", s, 64);
        wr("transact-ov-server-write", s, "R:pong!", 7);
        gor("transact-ov-result", c, &ov);
        memset(&ov.Internal, 0, sizeof ov.Internal);
        ResetEvent(ov.hEvent);
        got = 0xdead;
        SetLastError(0xdead);
        ret = TransactNamedPipe(c, "ping", 4, buf, 3, &got, &ov);
        res("transact-ov-short", ret, GetLastError());
        printf(" n=%lu internal=0x%llx\n", got, (unsigned long long)ov.Internal);
        rd("transact-ov-short-server-read", s, 64);
        wr("transact-ov-short-server-write", s, "R:pong!", 7);
        gor("transact-ov-short-result", c, &ov);
        CloseHandle(ov.hEvent);
    }
    done(s, c);

    if (!pair(0, PIPE_TYPE_BYTE, 512, 0, &s, &c))
        return;
    transact("transact-bytetype", c, 64);
    pk("transact-bytetype-left", s, 64);
    done(s, c);

    /* CallNamedPipe: message and byte pipes. */
    name(n);
    s = CreateNamedPipeA(n, PIPE_ACCESS_DUPLEX, MSG, 4, 512, 512, 0, NULL);
    e.h = s;
    e.connect = TRUE;
    t = CreateThread(NULL, 0, echo_thread, &e, 0, NULL);
    Sleep(100);
    got = 0xdead;
    SetLastError(0xdead);
    ret = CallNamedPipeA(n, "q", 1, out, sizeof out, &got, 2000);
    res("call", ret, GetLastError());
    printf(" n=%lu", got);
    data(out, got == 0xdead ? 0 : got);
    printf("\n");
    WaitForSingleObject(t, 2000);
    CloseHandle(t);
    t = CreateThread(NULL, 0, echo_thread, &e, 0, NULL);
    Sleep(100);
    got = 0xdead;
    SetLastError(0xdead);
    ret = CallNamedPipeA(n, "q", 1, out, 2, &got, 2000);
    res("call-short", ret, GetLastError());
    printf(" n=%lu", got);
    data(out, got == 0xdead ? 0 : got);
    printf("\n");
    WaitForSingleObject(t, 2000);
    CloseHandle(t);
    CloseHandle(s);

    name(n);
    s = CreateNamedPipeA(n, PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE, 4, 512, 512, 0, NULL);
    e.h = s;
    t = CreateThread(NULL, 0, echo_thread, &e, 0, NULL);
    Sleep(100);
    got = 0xdead;
    SetLastError(0xdead);
    ret = CallNamedPipeA(n, "q", 1, out, sizeof out, &got, 2000);
    res("call-bytetype", ret, GetLastError());
    printf(" n=%lu\n", got);
    /* (The echo thread waits on in a read or a connect: cancelled.) */
    CancelSynchronousIo(t);
    WaitForSingleObject(t, 500);
    CloseHandle(t);
    CloseHandle(s);
}

static void packet(const char *label, HANDLE port, OVERLAPPED *ov)
{
    DWORD n = 0xdead;
    ULONG_PTR key = 0;
    OVERLAPPED *got = NULL;
    BOOL ret;
    SetLastError(0xdead);
    ret = GetQueuedCompletionStatus(port, &n, &key, &got, 300);
    res(label, ret, GetLastError());
    printf(" n=%lu ov=%s\n", n, got == ov ? "same" : got ? "other" : "null");
}

/* Second round: sizes, quotas, instances, a read too long for its buffer
 * that posts no packet. */
static void round2(void)
{
    HANDLE s, c, s2, s3, r, w, port;
    static char big[70000];
    char n[MAX_PATH];
    OVERLAPPED ov;
    memset(big, 'q', sizeof big);

    if (!pair(0, MSG | PIPE_NOWAIT, 0, 0, &s, &c))
        return;
    info("size0-info", s);
    mode("size0-client-mode", c, PIPE_READMODE_MESSAGE | PIPE_NOWAIT);
    state("size0-client-state", c);
    wr("size0-write1", c, big, 1);
    wr("size0-write1000", c, big, 1000);
    wr("size0-write5000", c, big, 5000);
    wr("size0-write70000", c, big, 70000);
    pk("size0-peek", s, 0);
    wr("size0-server-write1", s, big, 1);
    wr("size0-server-write5000", s, big, 5000);
    pk("size0-client-peek", c, 0);
    done(s, c);

    if (!pair(0, MSG | PIPE_NOWAIT, 16, 0, &s, &c))
        return;
    mode("quota-client-mode", c, PIPE_READMODE_MESSAGE | PIPE_NOWAIT);
    wr("quota-msg-write16", c, big, 16);
    wr("quota-msg-write1", c, big, 1);
    wr("quota-msg-write0", c, big, 0);
    pk("quota-msg-peek", s, 0);
    done(s, c);
    if (!pair(0, PIPE_TYPE_BYTE | PIPE_NOWAIT, 16, 0, &s, &c))
        return;
    mode("quota-byte-client-mode", c, PIPE_NOWAIT);
    wr("quota-byte-write10", c, big, 10);
    wr("quota-byte-write10-again", c, big, 10);
    wr("quota-byte-write6", c, big, 6);
    pk("quota-byte-peek", s, 0);
    done(s, c);

    /* Three instances, one client. */
    name(n);
    s = CreateNamedPipeA(n, PIPE_ACCESS_DUPLEX, MSG, 5, 512, 512, 0, NULL);
    s2 = CreateNamedPipeA(n, PIPE_ACCESS_DUPLEX, MSG, 5, 256, 256, 0, NULL);
    s3 = CreateNamedPipeA(n, PIPE_ACCESS_DUPLEX, MSG, 5, 512, 512, 0, NULL);
    c = CreateFileA(n, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    state("inst3-server1", s);
    state("inst3-server2", s2);
    state("inst3-client", c);
    info("inst3-server2-info", s2);
    info("inst3-client-info", c);
    CloseHandle(s3);
    state("inst2-server1", s);
    CloseHandle(c);
    CloseHandle(s2);
    CloseHandle(s);

    if (CreatePipe(&r, &w, NULL, 100)) {
        info("anon100-read-info", r);
        info("anon100-write-info", w);
        CloseHandle(r);
        CloseHandle(w);
    }
    if (CreatePipe(&r, &w, NULL, 100000)) {
        info("anon100000-read-info", r);
        CloseHandle(r);
        CloseHandle(w);
    }

    /* A read too long for its buffer on a port-bound end: with the event's
     * low bit (no packet), with FILE_SKIP_COMPLETION_PORT_ON_SUCCESS. */
    if (!pair(FILE_FLAG_OVERLAPPED, MSG, 512, 0, &s, &c))
        return;
    port = CreateIoCompletionPort(s, NULL, 7, 0);
    ov.hEvent = (HANDLE)((ULONG_PTR)CreateEventA(NULL, TRUE, FALSE, NULL) | 1);
    wr("lowbit-write10", c, "0123456789", 10);
    ovread("lowbit-read4", s, 4, &ov);
    packet("lowbit-packet", port, &ov);
    ovread("lowbit-read-rest", s, 64, &ov);
    packet("lowbit-rest-packet", port, &ov);
    CloseHandle((HANDLE)((ULONG_PTR)ov.hEvent & ~(ULONG_PTR)1));
    ov.hEvent = NULL;
    SetFileCompletionNotificationModes(s, FILE_SKIP_COMPLETION_PORT_ON_SUCCESS);
    wr("skip-write10", c, "0123456789", 10);
    ovread("skip-read4", s, 4, &ov);
    packet("skip-packet", port, &ov);
    ovread("skip-read-rest", s, 64, &ov);
    packet("skip-rest-packet", port, &ov);
    done(s, c);
    CloseHandle(port);
}

/* Round q1542 (#1542, #1543): when a write larger than the room left in
 * the reader's buffer returns, in what pieces the reader sees it, how it
 * ends when the reader closes or it is cancelled, overlapped; and
 * ConnectNamedPipe of a PIPE_NOWAIT server end. */
static char bigbuf[200000];

static void rdbig(const char *label, HANDLE h, DWORD len)
{
    DWORD n = 0xdead, gle;
    BOOL ret;
    SetLastError(0xdead);
    ARM();
    ret = ReadFile(h, bigbuf, len, &n, NULL);
    gle = GetLastError();
    DISARM();
    res(label, ret, gle);
    printf(" n=%lu\n", n);
}

static void avail(const char *label, HANDLE h)
{
    DWORD a = 0xdead;
    BOOL ret;
    SetLastError(0xdead);
    ret = PeekNamedPipe(h, NULL, 0, NULL, &a, NULL);
    res(label, ret, GetLastError());
    printf(" avail=%lu\n", a);
}

static HANDLE writer_start(struct writer *w, HANDLE h, DWORD len)
{
    w->h = h;
    w->len = len;
    w->ret = 0;
    w->gle = 0xdead;
    return CreateThread(NULL, 0, write_thread, w, 0, NULL);
}

static void still(const char *label, HANDLE t)
{
    Sleep(200);
    printf("%s still-writing=%d\n", label, WaitForSingleObject(t, 0) == WAIT_TIMEOUT);
}

static void writer_end(const char *label, HANDLE t, struct writer *w)
{
    printf("%s ended=%d", label, WaitForSingleObject(t, 3000) == WAIT_OBJECT_0);
    printf(" ret=%d gle=%lu n=%lu\n", w->ret ? 1 : 0, w->ret ? 0 : w->gle, w->n);
    CloseHandle(t);
}

static void ovwrite(const char *label, HANDLE h, DWORD len, OVERLAPPED *ov)
{
    DWORD n = 0xdead;
    BOOL ret;
    HANDLE e = ov->hEvent;
    memset(ov, 0, sizeof *ov);
    ov->hEvent = e;
    memset(bigbuf, 'o', len);
    SetLastError(0xdead);
    ret = WriteFile(h, bigbuf, len, &n, ov);
    res(label, ret, GetLastError());
    printf(" n=%lu internal=0x%llx\n", n, (unsigned long long)ov->Internal);
}

static void ovstate(const char *label, OVERLAPPED *ov)
{
    printf("%s internal=0x%llx high=%llu event=%d\n", label, (unsigned long long)ov->Internal, (unsigned long long)ov->InternalHigh,
           WaitForSingleObject(ov->hEvent, 0) == WAIT_OBJECT_0);
}

/* GetOverlappedResult without waiting. */
static void gor0(const char *label, HANDLE h, OVERLAPPED *ov)
{
    DWORD n = 0xdead;
    BOOL ret;
    SetLastError(0xdead);
    ret = GetOverlappedResult(h, ov, &n, FALSE);
    res(label, ret, GetLastError());
    printf(" n=%lu\n", n);
}

static void cn(const char *label, HANDLE s, OVERLAPPED *ov)
{
    BOOL ret;
    DWORD gle;
    if (ov) {
        HANDLE e = ov->hEvent;
        memset(ov, 0, sizeof *ov);
        ov->hEvent = e;
    }
    SetLastError(0xdead);
    ARM();
    ret = ConnectNamedPipe(s, ov);
    gle = GetLastError();
    DISARM();
    res(label, ret, gle);
    if (ov)
        printf(" internal=0x%llx", (unsigned long long)ov->Internal);
    printf("\n");
}

/* A writer thread of `len` bytes into a pipe whose reader has `quota`:
 * read so that the room left is one short, then exactly enough. */
static void quota_steps(const char *p, HANDLE s, HANDLE c, DWORD len, DWORD quota)
{
    struct writer w;
    HANDLE t;
    char l[64];
    t = writer_start(&w, c, len);
    sprintf(l, "%s-start", p);
    still(l, t);
    sprintf(l, "%s-avail", p);
    avail(l, s);
    sprintf(l, "%s-read-short", p);
    rdbig(l, s, len - quota - 1);
    sprintf(l, "%s-after-short", p);
    still(l, t);
    sprintf(l, "%s-read1", p);
    rdbig(l, s, 1);
    sprintf(l, "%s-after-read1", p);
    still(l, t);
    sprintf(l, "%s-read-rest", p);
    rdbig(l, s, sizeof bigbuf);
    sprintf(l, "%s-write", p);
    writer_end(l, t, &w);
}

static void round1542(void)
{
    HANDLE s, c, r, wh, t, t2, port;
    struct writer w, w2;
    OVERLAPPED ov, *got;
    DWORD n;
    ULONG_PTR key;
    BOOL ret;
    char nm[MAX_PATH];
    memset(&ov, 0, sizeof ov);
    ov.hEvent = CreateEventA(NULL, TRUE, FALSE, NULL);

    /* Named, wait mode, 16 bytes: byte and message pipes. */
    if (!pair(0, PIPE_TYPE_BYTE, 16, 0, &s, &c))
        return;
    quota_steps("q-byte16", s, c, 100, 16);
    done(s, c);
    if (!pair(0, MSG, 16, 0, &s, &c))
        return;
    mode("q-msg16-client-mode", c, PIPE_READMODE_MESSAGE);
    quota_steps("q-msg16", s, c, 100, 16);
    done(s, c);
    /* Size 0. */
    if (!pair(0, PIPE_TYPE_BYTE, 0, 0, &s, &c))
        return;
    wr("q-size0-write0", c, "", 0);
    t = writer_start(&w, c, 5);
    still("q-size0-start", t);
    avail("q-size0-avail", s);
    rdbig("q-size0-read2", s, 2);
    still("q-size0-after-read2", t);
    rdbig("q-size0-read3", s, 3);
    still("q-size0-after-read3", t);
    writer_end("q-size0-write", t, &w);
    done(s, c);

    /* Anonymous, CreatePipe(0): 4096. */
    CreatePipe(&r, &wh, NULL, 0);
    wr("q-anon-write4096", wh, bigbuf, 4096);
    rdbig("q-anon-read4096", r, sizeof bigbuf);
    wr("q-anon-write4097", wh, bigbuf, 4097);
    avail("q-anon-avail-after-4097", r);
    rdbig("q-anon-drain-4097", r, sizeof bigbuf);
    quota_steps("q-anon10000", r, wh, 10000, 4096);
    /* Room in use by a write done before. */
    wr("q-anon-write4000", wh, bigbuf, 4000);
    t = writer_start(&w, wh, 200);
    still("q-anon-more200-start", t);
    avail("q-anon-more200-avail", r);
    rdbig("q-anon-more200-read103", r, 103);
    still("q-anon-more200-after-103", t);
    rdbig("q-anon-more200-read1", r, 1);
    still("q-anon-more200-after-104", t);
    rdbig("q-anon-more200-rest", r, sizeof bigbuf);
    writer_end("q-anon-more200-write", t, &w);
    /* In what pieces a big write is read. */
    t = writer_start(&w, wh, 100000);
    still("q-anon-100000-start", t);
    avail("q-anon-100000-avail", r);
    rdbig("q-anon-100000-read1", r, sizeof bigbuf);
    rdbig("q-anon-100000-read2", r, sizeof bigbuf);
    still("q-anon-100000-after", t);
    writer_end("q-anon-100000-write", t, &w);
    /* Two writers blocked. */
    t = writer_start(&w, wh, 5000);
    Sleep(100);
    t2 = writer_start(&w2, wh, 5000);
    still("q-anon-two-start", t2);
    avail("q-anon-two-avail", r);
    rdbig("q-anon-two-read5000", r, 5000);
    still("q-anon-two-after-5000-first", t);
    still("q-anon-two-after-5000-second", t2);
    rdbig("q-anon-two-read-rest", r, sizeof bigbuf);
    writer_end("q-anon-two-first", t, &w);
    writer_end("q-anon-two-second", t2, &w2);
    /* Cancelled after a part was read: CancelSynchronousIo, CancelIoEx,
     * TerminateThread. */
    t = writer_start(&w, wh, 10000);
    Sleep(200);
    rdbig("q-anon-cancel-read3000", r, 3000);
    ret = CancelSynchronousIo(t);
    printf("q-anon-cancel ret=%d gle=%lu\n", ret ? 1 : 0, ret ? 0 : GetLastError());
    writer_end("q-anon-cancel-write", t, &w);
    avail("q-anon-cancel-avail", r);
    rdbig("q-anon-cancel-drain", r, sizeof bigbuf);
    t = writer_start(&w, wh, 10000);
    Sleep(200);
    SetLastError(0xdead);
    ret = CancelIoEx(wh, NULL);
    printf("q-anon-cancelioex ret=%d gle=%lu\n", ret ? 1 : 0, ret ? 0 : GetLastError());
    writer_end("q-anon-cancelioex-write", t, &w);
    avail("q-anon-cancelioex-avail", r);
    rdbig("q-anon-cancelioex-drain", r, sizeof bigbuf);
    t = writer_start(&w, wh, 10000);
    Sleep(200);
    TerminateThread(t, 7);
    WaitForSingleObject(t, 2000);
    CloseHandle(t);
    avail("q-anon-terminated-avail", r);
    rdbig("q-anon-terminated-drain", r, sizeof bigbuf);
    /* The reader closes. */
    t = writer_start(&w, wh, 10000);
    Sleep(200);
    rdbig("q-anon-close-read100", r, 100);
    CloseHandle(r);
    writer_end("q-anon-close-write", t, &w);
    CloseHandle(wh);

    /* Named byte pipe, the reader closes. */
    if (!pair(0, PIPE_TYPE_BYTE, 16, 0, &s, &c))
        return;
    t = writer_start(&w, c, 100);
    Sleep(200);
    CloseHandle(s);
    writer_end("q-named-close-write", t, &w);
    CloseHandle(c);

    /* Overlapped writes, the server's end bound to a port. */
    if (!pair(FILE_FLAG_OVERLAPPED, PIPE_TYPE_BYTE, 16, 0, &s, &c))
        return;
    port = CreateIoCompletionPort(s, NULL, 9, 0);
    ovwrite("q-ov-write100", s, 100, &ov);
    ovstate("q-ov-write100-state", &ov);
    avail("q-ov-avail", c);
    rdbig("q-ov-read83", c, 83);
    Sleep(100);
    ovstate("q-ov-after-83", &ov);
    rdbig("q-ov-read1", c, 1);
    Sleep(100);
    ovstate("q-ov-after-84", &ov);
    rdbig("q-ov-read-rest", c, sizeof bigbuf);
    got = NULL;
    n = 0xdead;
    SetLastError(0xdead);
    ret = GetQueuedCompletionStatus(port, &n, &key, &got, 300);
    printf("q-ov-packet ret=%d gle=%lu n=%lu key=%lu ov=%s\n", ret ? 1 : 0, ret ? 0 : GetLastError(), n, (unsigned long)key, got == &ov ? "same" : got ? "other" : "null");
    ovwrite("q-ov-write10", s, 10, &ov);
    ovwrite("q-ov-write10-again", s, 10, &ov);
    rdbig("q-ov-read4", c, 4);
    Sleep(100);
    ovstate("q-ov-after-read4", &ov);
    rdbig("q-ov-read-rest2", c, sizeof bigbuf);
    while (GetQueuedCompletionStatus(port, &n, &key, &got, 100))
        printf("q-ov-packet2 n=%lu\n", n);
    /* Cancelled, the reader gone, the writer's own handle closed. */
    ovwrite("q-ovc-write100", s, 100, &ov);
    SetLastError(0xdead);
    ret = CancelIoEx(s, &ov);
    printf("q-ovc-cancel ret=%d gle=%lu\n", ret ? 1 : 0, ret ? 0 : GetLastError());
    WaitForSingleObject(ov.hEvent, 1000);
    ovstate("q-ovc-state", &ov);
    gor0("q-ovc-result", s, &ov);
    avail("q-ovc-avail", c);
    got = NULL;
    ret = GetQueuedCompletionStatus(port, &n, &key, &got, 300);
    printf("q-ovc-packet ret=%d gle=%lu n=%lu ov=%s\n", ret ? 1 : 0, ret ? 0 : GetLastError(), n, got == &ov ? "same" : got ? "other" : "null");
    ovwrite("q-ovr-write100", s, 100, &ov);
    CloseHandle(c);
    WaitForSingleObject(ov.hEvent, 1000);
    ovstate("q-ovr-state", &ov);
    gor0("q-ovr-result", s, &ov);
    CloseHandle(s);
    CloseHandle(port);
    if (!pair(FILE_FLAG_OVERLAPPED, PIPE_TYPE_BYTE, 16, 0, &s, &c))
        return;
    ovwrite("q-ovw-write100", s, 100, &ov);
    CloseHandle(s);
    WaitForSingleObject(ov.hEvent, 1000);
    ovstate("q-ovw-state", &ov);
    avail("q-ovw-avail", c);
    rdbig("q-ovw-read", c, sizeof bigbuf);
    CloseHandle(c);

    /* ConnectNamedPipe of a PIPE_NOWAIT server end (#1543). */
    name(nm);
    s = CreateNamedPipeA(nm, PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE | PIPE_NOWAIT, 2, 512, 512, 0, NULL);
    cn("cn-nowait-none", s, NULL);
    cn("cn-nowait-none-again", s, NULL);
    rd("cn-nowait-none-read", s, 64);
    wr("cn-nowait-none-write", s, "ab", 2);
    pk("cn-nowait-none-peek", s, 64);
    c = CreateFileA(nm, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    cn("cn-nowait-connected", s, NULL);
    wr("cn-nowait-client-write", c, "xy", 2);
    CloseHandle(c);
    cn("cn-nowait-closed", s, NULL);
    rd("cn-nowait-closed-read", s, 64);
    rd("cn-nowait-closed-read2", s, 64);
    cn("cn-nowait-closed-again", s, NULL);
    SetLastError(0xdead);
    ret = DisconnectNamedPipe(s);
    res("cn-nowait-disconnect", ret, GetLastError());
    printf("\n");
    cn("cn-nowait-after-disconnect", s, NULL);
    CloseHandle(s);
    /* Made in wait mode, then set to PIPE_NOWAIT; and back. */
    s = CreateNamedPipeA(nm, PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE, 2, 512, 512, 0, NULL);
    mode("cn-set-nowait", s, PIPE_NOWAIT);
    cn("cn-set-nowait-none", s, NULL);
    mode("cn-set-wait", s, PIPE_WAIT);
    c = CreateFileA(nm, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    cn("cn-wait-connected", s, NULL);
    CloseHandle(c);
    cn("cn-wait-closed", s, NULL);
    CloseHandle(s);
    /* Overlapped. */
    s = CreateNamedPipeA(nm, PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, PIPE_TYPE_BYTE | PIPE_NOWAIT, 2, 512, 512, 0, NULL);
    cn("cn-ov-nowait-none", s, &ov);
    printf("cn-ov-nowait-none-event=%d\n", WaitForSingleObject(ov.hEvent, 0) == WAIT_OBJECT_0);
    c = CreateFileA(nm, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    cn("cn-ov-nowait-connected", s, &ov);
    CloseHandle(c);
    cn("cn-ov-nowait-closed", s, &ov);
    CloseHandle(s);
    CloseHandle(ov.hEvent);
}

/* Round d1571 (#1571): DisconnectNamedPipe while the client end is still
 * open (what the client's and the server's calls give after it, what
 * happens to unread data, to a client blocked in a read or a write, to
 * pending overlapped operations, and ConnectNamedPipe after it), and
 * CancelSynchronousIo / CancelIoEx(handle, NULL) of a thread blocked in a
 * pipe ReadFile, ConnectNamedPipe or TransactNamedPipe. */
enum { OP_READ, OP_WRITE, OP_CONNECT, OP_TRANSACT, OP_DISCONNECT };

struct op {
    int kind;
    HANDLE h;
    DWORD len;
    BOOL ret;
    DWORD gle, n;
    char got[64];
};

static DWORD WINAPI op_thread(void *p)
{
    static char out[100000];
    struct op *o = p;
    memset(out, 'w', sizeof out);
    o->n = 0xdead;
    SetLastError(0xdead);
    switch (o->kind) {
    case OP_READ:
        o->ret = ReadFile(o->h, o->got, o->len, &o->n, NULL);
        break;
    case OP_WRITE:
        o->ret = WriteFile(o->h, out, o->len, &o->n, NULL);
        break;
    case OP_CONNECT:
        o->ret = ConnectNamedPipe(o->h, NULL);
        break;
    case OP_DISCONNECT:
        o->ret = DisconnectNamedPipe(o->h);
        break;
    default:
        o->ret = TransactNamedPipe(o->h, "tx", 2, o->got, o->len, &o->n, NULL);
        break;
    }
    o->gle = GetLastError();
    return 0;
}

/* A thread making call `kind` of `h`; 200 ms later it is in it. */
static HANDLE op_start(struct op *o, int kind, HANDLE h, DWORD len)
{
    HANDLE t;
    memset(o, 0, sizeof *o);
    o->kind = kind;
    o->h = h;
    o->len = len;
    o->gle = 0xdead;
    t = CreateThread(NULL, 0, op_thread, o, 0, NULL);
    Sleep(200);
    return t;
}

static void op_end(const char *label, HANDLE t, struct op *o)
{
    printf("%s ended=%d", label, WaitForSingleObject(t, 3000) == WAIT_OBJECT_0);
    printf(" ret=%d gle=%lu n=%lu", o->ret ? 1 : 0, o->gle, o->n);
    if ((o->kind == OP_READ || o->kind == OP_TRANSACT) && o->n != 0xdead)
        data(o->got, o->n);
    printf("\n");
    CloseHandle(t);
}

static HANDLE server(char *nm, DWORD open, DWORD pmode, DWORD size)
{
    name(nm);
    return CreateNamedPipeA(nm, PIPE_ACCESS_DUPLEX | open, pmode, 4, size, size, 0, NULL);
}

static HANDLE client(const char *label, const char *nm, DWORD flags)
{
    HANDLE c;
    SetLastError(0xdead);
    c = CreateFileA(nm, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, flags, NULL);
    res(label, c != INVALID_HANDLE_VALUE, GetLastError());
    printf("\n");
    return c;
}

static void disc(const char *label, HANDLE s)
{
    BOOL ret;
    SetLastError(0xdead);
    ret = DisconnectNamedPipe(s);
    res(label, ret, GetLastError());
    printf("\n");
}

static void flush(const char *label, HANDLE h)
{
    BOOL ret;
    SetLastError(0xdead);
    ARM();
    ret = FlushFileBuffers(h);
    DISARM();
    res(label, ret, GetLastError());
    printf("\n");
}

static void wnp(const char *label, const char *nm, DWORD ms)
{
    BOOL ret;
    SetLastError(0xdead);
    ret = WaitNamedPipeA(nm, ms);
    res(label, ret, GetLastError());
    printf("\n");
}

static void csi(const char *label, HANDLE t)
{
    BOOL ret;
    SetLastError(0xdead);
    ret = CancelSynchronousIo(t);
    res(label, ret, GetLastError());
    printf("\n");
}

static void cix(const char *label, HANDLE h)
{
    BOOL ret;
    SetLastError(0xdead);
    ret = CancelIoEx(h, NULL);
    res(label, ret, GetLastError());
    printf("\n");
}

static void closed(const char *label, HANDLE h)
{
    BOOL ret;
    SetLastError(0xdead);
    ret = CloseHandle(h);
    res(label, ret, GetLastError());
    printf("\n");
}

static DWORD WINAPI wait_thread(void *e)
{
    WaitForSingleObject(e, INFINITE);
    return 0;
}

static void round1571(void)
{
    HANDLE s, c, c2, t, t2, r, w, e;
    struct op o, o2;
    OVERLAPPED ov, ov2;
    char nm[MAX_PATH];
    memset(&ov, 0, sizeof ov);
    memset(&ov2, 0, sizeof ov2);
    ov.hEvent = CreateEventA(NULL, TRUE, FALSE, NULL);
    ov2.hEvent = CreateEventA(NULL, TRUE, FALSE, NULL);

    /* Byte pipe, wait mode, data unread both ways. */
    s = server(nm, 0, PIPE_TYPE_BYTE, 512);
    c = client("d-byte-open", nm, 0);
    wr("d-byte-server-write", s, "hello", 5);
    wr("d-byte-client-write", c, "abc", 3);
    disc("d-byte-disconnect", s);
    pk("d-byte-client-peek", c, 64);
    rd("d-byte-client-read", c, 64);
    wr("d-byte-client-write-after", c, "x", 1);
    flush("d-byte-client-flush", c);
    state("d-byte-client-state", c);
    info("d-byte-client-info", c);
    pk("d-byte-server-peek", s, 64);
    rd("d-byte-server-read", s, 64);
    wr("d-byte-server-write-after", s, "y", 1);
    flush("d-byte-server-flush", s);
    disc("d-byte-disconnect-again", s);
    wnp("d-byte-wait100", nm, 100);
    c2 = client("d-byte-open-before-connect", nm, 0);
    if (c2 != INVALID_HANDLE_VALUE) {
        cn("d-byte-connect-after-open", s, NULL);
    } else {
        t = op_start(&o, OP_CONNECT, s, 0);
        c2 = client("d-byte-open-while-connecting", nm, 0);
        op_end("d-byte-connect", t, &o);
    }
    pk("d-byte-new-server-peek", s, 64);
    pk("d-byte-new-client-peek", c2, 64);
    wr("d-byte-new-client-write", c2, "new", 3);
    rd("d-byte-new-server-read", s, 64);
    wr("d-byte-new-server-write", s, "srv", 3);
    rd("d-byte-new-client-read", c2, 64);
    rd("d-byte-old-client-read", c, 64);
    wr("d-byte-old-client-write", c, "z", 1);
    pk("d-byte-old-client-peek", c, 64);
    closed("d-byte-old-client-close", c);
    pk("d-byte-new-after-old-close", s, 64);
    wr("d-byte-new-server-write2", s, "ok", 2);
    rd("d-byte-new-client-read2", c2, 64);
    done(s, c2);

    /* The client closes after the disconnect, then a new one connects. */
    s = server(nm, 0, PIPE_TYPE_BYTE, 512);
    c = client("d-close-open", nm, 0);
    disc("d-close-disconnect", s);
    closed("d-close-client-close", c);
    cn("d-close-connect", s, NULL);
    CloseHandle(s);

    /* Message pipe. */
    s = server(nm, 0, MSG, 512);
    c = client("d-msg-open", nm, 0);
    mode("d-msg-client-mode", c, PIPE_READMODE_MESSAGE);
    wr("d-msg-server-write", s, "m1", 2);
    wr("d-msg-client-write", c, "m2", 2);
    disc("d-msg-disconnect", s);
    pk("d-msg-client-peek", c, 64);
    rd("d-msg-client-read", c, 64);
    wr("d-msg-client-write-after", c, "x", 1);
    rd("d-msg-server-read", s, 64);
    state("d-msg-client-state", c);
    done(s, c);

    /* A client blocked in a read, in a write; a server thread blocked in
     * a read of its own end. */
    s = server(nm, 0, PIPE_TYPE_BYTE, 16);
    c = client("d-blocked-read-open", nm, 0);
    t = op_start(&o, OP_READ, c, 64);
    disc("d-blocked-read-disconnect", s);
    op_end("d-blocked-read", t, &o);
    done(s, c);
    s = server(nm, 0, PIPE_TYPE_BYTE, 16);
    c = client("d-blocked-write-open", nm, 0);
    t = op_start(&o, OP_WRITE, c, 100);
    disc("d-blocked-write-disconnect", s);
    op_end("d-blocked-write", t, &o);
    done(s, c);
    s = server(nm, 0, PIPE_TYPE_BYTE, 16);
    c = client("d-server-blocked-open", nm, 0);
    /* (A synchronous handle's calls wait for one another: the disconnect
     * is made by a third thread, the read then cancelled.) */
    t = op_start(&o, OP_READ, s, 64);
    t2 = op_start(&o2, OP_DISCONNECT, s, 0);
    still("d-server-blocked-disconnect", t2);
    csi("d-server-blocked-cancel", t);
    op_end("d-server-blocked-read", t, &o);
    op_end("d-server-blocked-disconnect", t2, &o2);
    rd("d-server-blocked-client-read", c, 64);
    done(s, c);

    /* Overlapped operations pending on the client (a read, a write) and
     * on the server (a read, a connect). */
    s = server(nm, FILE_FLAG_OVERLAPPED, PIPE_TYPE_BYTE, 16);
    c = client("d-ov-open", nm, FILE_FLAG_OVERLAPPED);
    ovread("d-ov-client-read", c, 64, &ov);
    ovwrite("d-ov-client-write", c, 100, &ov2);
    disc("d-ov-disconnect", s);
    WaitForSingleObject(ov.hEvent, 1000);
    WaitForSingleObject(ov2.hEvent, 1000);
    ovstate("d-ov-client-read-state", &ov);
    gor0("d-ov-client-read-result", c, &ov);
    ovstate("d-ov-client-write-state", &ov2);
    gor0("d-ov-client-write-result", c, &ov2);
    done(s, c);
    s = server(nm, FILE_FLAG_OVERLAPPED, PIPE_TYPE_BYTE, 16);
    c = client("d-ovs-open", nm, FILE_FLAG_OVERLAPPED);
    ovread("d-ovs-server-read", s, 64, &ov);
    disc("d-ovs-disconnect", s);
    WaitForSingleObject(ov.hEvent, 1000);
    ovstate("d-ovs-server-read-state", &ov);
    gor0("d-ovs-server-read-result", s, &ov);
    done(s, c);
    s = server(nm, FILE_FLAG_OVERLAPPED, PIPE_TYPE_BYTE, 16);
    cn("d-ovc-connect", s, &ov);
    disc("d-ovc-disconnect", s);
    WaitForSingleObject(ov.hEvent, 1000);
    ovstate("d-ovc-connect-state", &ov);
    gor0("d-ovc-connect-result", s, &ov);
    CloseHandle(s);

    /* DisconnectNamedPipe of a server end no client came to, of a client
     * end, of an anonymous pipe's ends. */
    s = server(nm, 0, PIPE_TYPE_BYTE, 16);
    disc("d-listening", s);
    c = client("d-listening-open-after", nm, 0);
    disc("d-client-end", c);
    done(s, c);
    CreatePipe(&r, &w, NULL, 0);
    disc("d-anon-read-end", r);
    disc("d-anon-write-end", w);
    CloseHandle(r);
    CloseHandle(w);

    /* CancelSynchronousIo of a thread blocked in a read: byte, message,
     * anonymous; nothing is lost. */
    s = server(nm, 0, PIPE_TYPE_BYTE, 512);
    c = client("c-byte-open", nm, 0);
    t = op_start(&o, OP_READ, c, 64);
    csi("c-byte-cancel", t);
    op_end("c-byte-read", t, &o);
    wr("c-byte-server-write", s, "after", 5);
    rd("c-byte-client-read", c, 64);
    /* CancelIoEx(handle, NULL) from another thread; nothing to cancel. */
    t = op_start(&o, OP_READ, s, 64);
    cix("c-byte-cancelioex", s);
    op_end("c-byte-cancelioex-read", t, &o);
    cix("c-byte-cancelioex-none", c);
    done(s, c);
    s = server(nm, 0, MSG, 512);
    c = client("c-msg-open", nm, 0);
    mode("c-msg-client-mode", c, PIPE_READMODE_MESSAGE);
    t = op_start(&o, OP_READ, c, 64);
    csi("c-msg-cancel", t);
    op_end("c-msg-read", t, &o);
    wr("c-msg-server-write", s, "msg", 3);
    rd("c-msg-client-read", c, 64);
    t = op_start(&o, OP_TRANSACT, c, 64);
    csi("c-transact-cancel", t);
    op_end("c-transact", t, &o);
    pk("c-transact-server-peek", s, 64);
    done(s, c);
    CreatePipe(&r, &w, NULL, 0);
    t = op_start(&o, OP_READ, r, 64);
    csi("c-anon-cancel", t);
    op_end("c-anon-read", t, &o);
    wr("c-anon-write", w, "anon", 4);
    rd("c-anon-read-after", r, 64);
    CloseHandle(r);
    CloseHandle(w);

    /* A thread blocked in ConnectNamedPipe. */
    s = server(nm, 0, PIPE_TYPE_BYTE, 512);
    t = op_start(&o, OP_CONNECT, s, 0);
    csi("c-connect-cancel", t);
    op_end("c-connect", t, &o);
    c = client("c-connect-open-after", nm, 0);
    cn("c-connect-after", s, NULL);
    done(s, c);
    s = server(nm, 0, PIPE_TYPE_BYTE, 512);
    t = op_start(&o, OP_CONNECT, s, 0);
    cix("c-connect-cancelioex", s);
    op_end("c-connect-cancelioex-connect", t, &o);
    CloseHandle(s);

    /* Nothing to cancel: a thread in a wait, the calling thread. */
    e = CreateEventA(NULL, TRUE, FALSE, NULL);
    t = CreateThread(NULL, 0, wait_thread, e, 0, NULL);
    Sleep(200);
    csi("c-not-in-io", t);
    SetEvent(e);
    WaitForSingleObject(t, 2000);
    CloseHandle(t);
    CloseHandle(e);
    csi("c-self", GetCurrentThread());

    CloseHandle(ov.hEvent);
    CloseHandle(ov2.hEvent);
}

/* Round w1577 (#1577, #1578): WaitNamedPipe of a pipe whose instances are
 * busy, disconnected or closing, and what ends its wait; and which calls
 * on a synchronous handle wait for the one another thread has under way.
 * Every call that may wait is made on a thread of its own (`q_start`) and
 * cancelled (CancelSynchronousIo) when it has not ended a second later. */
enum { Q_READ, Q_WRITE, Q_PEEK, Q_FLUSH, Q_STATE, Q_INFO, Q_SETSTATE, Q_CLOSE, Q_DISCONNECT, Q_CONNECT, Q_WAIT };

struct q {
    int kind;
    HANDLE h;
    const char *nm;
    DWORD len, ms, expect;
    BOOL ret;
    DWORD gle, n, a, took;
    char got[128];
};

static char wbuf[20000];

static DWORD WINAPI q_thread(void *p)
{
    struct q *o = p;
    DWORD mode = PIPE_READMODE_BYTE, t0;
    o->n = 0xdead;
    o->a = 0xdead;
    SetLastError(0xdead);
    t0 = GetTickCount();
    switch (o->kind) {
    case Q_READ:
        o->ret = ReadFile(o->h, o->got, o->len, &o->n, NULL);
        break;
    case Q_WRITE:
        o->ret = WriteFile(o->h, wbuf, o->len, &o->n, NULL);
        break;
    case Q_PEEK:
        o->ret = PeekNamedPipe(o->h, o->got, sizeof o->got, &o->n, &o->a, NULL);
        break;
    case Q_FLUSH:
        o->ret = FlushFileBuffers(o->h);
        break;
    case Q_STATE:
        o->ret = GetNamedPipeHandleStateA(o->h, &o->a, &o->n, NULL, NULL, NULL, 0);
        break;
    case Q_INFO:
        o->ret = GetNamedPipeInfo(o->h, &o->a, &o->n, NULL, NULL);
        break;
    case Q_SETSTATE:
        o->ret = SetNamedPipeHandleState(o->h, &mode, NULL, NULL);
        break;
    case Q_CLOSE:
        o->ret = CloseHandle(o->h);
        break;
    case Q_DISCONNECT:
        o->ret = DisconnectNamedPipe(o->h);
        break;
    case Q_CONNECT:
        o->ret = ConnectNamedPipe(o->h, NULL);
        break;
    default:
        o->ret = WaitNamedPipeA(o->nm, o->ms);
        break;
    }
    o->gle = GetLastError();
    o->took = GetTickCount() - t0;
    return 0;
}

/* Call `kind` of `h` on a thread of its own; 200 ms later. */
static HANDLE q_start(struct q **out, int kind, HANDLE h, DWORD len)
{
    struct q *o = calloc(1, sizeof *o);
    HANDLE t;
    o->kind = kind;
    o->h = h;
    o->len = len;
    o->gle = 0xdead;
    t = CreateThread(NULL, 0, q_thread, o, 0, NULL);
    Sleep(200);
    *out = o;
    return t;
}

/* WaitNamedPipe(nm, ms) on a thread of its own; `expect` the time it
 * should wait out when it times out. */
static HANDLE q_wait(struct q **out, const char *nm, DWORD ms, DWORD expect)
{
    struct q *o = calloc(1, sizeof *o);
    HANDLE t;
    o->kind = Q_WAIT;
    o->nm = nm;
    o->ms = ms;
    o->expect = expect;
    o->gle = 0xdead;
    t = CreateThread(NULL, 0, q_thread, o, 0, NULL);
    Sleep(200);
    *out = o;
    return t;
}

static void q_still(const char *label, HANDLE t)
{
    printf("%s waits=%d\n", label, WaitForSingleObject(t, 0) == WAIT_TIMEOUT);
}

/* How long a WaitNamedPipe took: none (under 20 ms), its timeout
 * (`expect`, 20 ms early at most), or some time in between. */
static const char *took(DWORD ms, DWORD expect)
{
    if (ms + 20 >= expect)
        return ms < expect + 1500 ? "timeout" : "long";
    return ms < 20 ? "none" : "some";
}

static void q_end(const char *label, HANDLE t, struct q *o, DWORD patience)
{
    DWORD w = WaitForSingleObject(t, patience);
    int cancelled = 0;
    if (w != WAIT_OBJECT_0) {
        cancelled = CancelSynchronousIo(t) ? 1 : 2;
        w = WaitForSingleObject(t, 2000);
    }
    printf("%s ended=%d cancelled=%d", label, w == WAIT_OBJECT_0, cancelled);
    if (w != WAIT_OBJECT_0) {
        printf("\n");
        return; /* (left to it, and its struct) */
    }
    printf(" ret=%d gle=%lu", o->ret ? 1 : 0, o->ret ? 0 : o->gle);
    switch (o->kind) {
    case Q_READ:
    case Q_WRITE:
        printf(" n=%lu", o->n);
        if (o->kind == Q_READ && o->n != 0xdead)
            data(o->got, o->n);
        break;
    case Q_PEEK:
        printf(" n=%lu avail=%lu", o->n, o->a);
        break;
    case Q_STATE:
        printf(" state=%#lx instances=%lu", o->a, o->n);
        break;
    case Q_INFO:
        printf(" flags=%#lx out=%lu", o->a, o->n);
        break;
    case Q_WAIT:
        printf(" took=%s", took(o->took, o->expect));
        break;
    }
    printf("\n");
    CloseHandle(t);
    free(o);
}

static void wnpt(const char *label, const char *nm, DWORD ms, DWORD expect)
{
    BOOL ret;
    DWORD t0, gle;
    SetLastError(0xdead);
    t0 = GetTickCount();
    ret = WaitNamedPipeA(nm, ms);
    gle = GetLastError();
    res(label, ret, gle);
    printf(" took=%s\n", took(GetTickCount() - t0, expect));
}

static const char *const q_names[] = { "read", "write", "peek", "flush", "state", "info", "setstate", "close", "disconnect", "connect" };

/* A thread blocked in ReadFile of a synchronous end (the server's, or the
 * client's when `client`); call `kind` of the same end (of a duplicate of
 * its handle when `dup`) from another; the other end then writes "go". */
static void s_case(const char *p, int kind, BOOL on_client, BOOL dup)
{
    char nm[MAX_PATH], l[64];
    HANDLE s, c, h, d = NULL, t, t2;
    struct q *o, *o2;
    s = server(nm, 0, PIPE_TYPE_BYTE, 512);
    sprintf(l, "%s-open", p);
    c = client(l, nm, 0);
    h = on_client ? c : s;
    if (dup)
        DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &d, 0, FALSE, DUPLICATE_SAME_ACCESS);
    t = q_start(&o, Q_READ, h, 64);
    t2 = q_start(&o2, kind, dup ? d : h, 2);
    sprintf(l, "%s-%s", p, q_names[kind]);
    q_still(l, t2);
    sprintf(l, "%s-go", p);
    wr(l, on_client ? s : c, "go", 2);
    sprintf(l, "%s-read", p);
    q_end(l, t, o, 1000);
    sprintf(l, "%s-%s-end", p, q_names[kind]);
    q_end(l, t2, o2, 1000);
    sprintf(l, "%s-after", p);
    pk(l, on_client ? s : c, 64);
    if (d && kind != Q_CLOSE)
        CloseHandle(d);
    if (dup || kind != Q_CLOSE)
        CloseHandle(h);
    CloseHandle(on_client ? s : c);
}

/* A thread blocked in ReadFile of an anonymous pipe's read end; call
 * `kind` of it from another; its write end then writes "go". */
static void a_case(const char *p, int kind)
{
    char l[64];
    HANDLE r, w, t, t2;
    struct q *o, *o2;
    CreatePipe(&r, &w, NULL, 0);
    t = q_start(&o, Q_READ, r, 64);
    t2 = q_start(&o2, kind, r, 2);
    sprintf(l, "%s-%s", p, q_names[kind]);
    q_still(l, t2);
    sprintf(l, "%s-go", p);
    wr(l, w, "go", 2);
    sprintf(l, "%s-read", p);
    q_end(l, t, o, 1000);
    sprintf(l, "%s-%s-end", p, q_names[kind]);
    q_end(l, t2, o2, 1000);
    if (kind != Q_CLOSE)
        CloseHandle(r);
    CloseHandle(w);
}

/* A thread blocked in ConnectNamedPipe; call `kind` of the same end from
 * another; then a client opens. */
static void c_case(const char *p, int kind)
{
    char nm[MAX_PATH], l[64];
    HANDLE s, c, t, t2;
    struct q *o, *o2;
    s = server(nm, 0, PIPE_TYPE_BYTE, 512);
    t = q_start(&o, Q_CONNECT, s, 0);
    t2 = q_start(&o2, kind, s, 2);
    sprintf(l, "%s-%s", p, q_names[kind]);
    q_still(l, t2);
    sprintf(l, "%s-open", p);
    c = client(l, nm, 0);
    sprintf(l, "%s-connect", p);
    q_end(l, t, o, 1000);
    sprintf(l, "%s-%s-end", p, q_names[kind]);
    q_end(l, t2, o2, 1000);
    if (c != INVALID_HANDLE_VALUE)
        CloseHandle(c);
    if (kind != Q_CLOSE)
        CloseHandle(s);
}

static void round1577(void)
{
    char nm[MAX_PATH];
    HANDLE s, s2, c, c2, r, w, t, t2;
    struct q *o, *o2;
    memset(wbuf, 'w', sizeof wbuf);

    /* WaitNamedPipe: no such pipe; an instance listening; all busy. */
    name(nm);
    wnpt("w-none", nm, 100, 100);
    s = server(nm, 0, PIPE_TYPE_BYTE, 512);
    wnpt("w-listening", nm, 100, 100);
    c = client("w-busy-open", nm, 0);
    wnpt("w-busy-100", nm, 100, 100);
    wnpt("w-busy-default", nm, NMPWAIT_USE_DEFAULT_WAIT, 50);
    /* A new instance comes while it waits. */
    t = q_wait(&o, nm, 5000, 5000);
    q_still("w-new-waits", t);
    s2 = CreateNamedPipeA(nm, PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE, 4, 512, 512, 0, NULL);
    q_end("w-new", t, o, 4000);
    c2 = client("w-new-open", nm, 0);
    CloseHandle(c2);
    CloseHandle(s2);
    /* The instance disconnected; ConnectNamedPipe on another thread. */
    disc("w-disc", s);
    wnpt("w-disc-100", nm, 100, 100);
    t = q_wait(&o, nm, NMPWAIT_WAIT_FOREVER, 0xFFFFFFFF);
    q_still("w-forever-waits", t);
    t2 = q_start(&o2, Q_CONNECT, s, 0);
    q_end("w-forever", t, o, 4000);
    c2 = client("w-forever-open", nm, 0);
    q_end("w-forever-connect", t2, o2, 1000);
    CloseHandle(c2);
    CloseHandle(c);
    CloseHandle(s);
    /* The default timeout CreateNamedPipe gave (300 ms). */
    name(nm);
    s = CreateNamedPipeA(nm, PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE, 4, 512, 512, 300, NULL);
    c = client("w-300-open", nm, 0);
    wnpt("w-300-default", nm, NMPWAIT_USE_DEFAULT_WAIT, 300);
    wnpt("w-300-given", nm, 100, 100);
    /* The pipe goes while it waits. */
    t = q_wait(&o, nm, 3000, 3000);
    q_still("w-gone-waits", t);
    CloseHandle(c);
    CloseHandle(s);
    q_end("w-gone", t, o, 4000);
    wnpt("w-gone-after", nm, 100, 100);
    /* The client closed, the server end not yet disconnected. */
    name(nm);
    s = server(nm, 0, PIPE_TYPE_BYTE, 512);
    c = client("w-closing-open", nm, 0);
    CloseHandle(c);
    wnpt("w-closing-100", nm, 100, 100);
    c = client("w-closing-open-again", nm, 0);
    if (c != INVALID_HANDLE_VALUE)
        CloseHandle(c);
    disc("w-closing-disc", s);
    t = q_wait(&o, nm, 3000, 3000);
    t2 = q_start(&o2, Q_CONNECT, s, 0);
    q_end("w-closing-connect-wait", t, o, 4000);
    c = client("w-closing-reopen", nm, 0);
    q_end("w-closing-connect", t2, o2, 1000);
    CloseHandle(c);
    CloseHandle(s);

    /* Calls on a synchronous end another thread is reading. */
    s_case("s-read", Q_READ, FALSE, FALSE);
    s_case("s-write", Q_WRITE, FALSE, FALSE);
    s_case("s-peek", Q_PEEK, FALSE, FALSE);
    s_case("s-flush", Q_FLUSH, FALSE, FALSE);
    s_case("s-state", Q_STATE, FALSE, FALSE);
    s_case("s-info", Q_INFO, FALSE, FALSE);
    s_case("s-setstate", Q_SETSTATE, FALSE, FALSE);
    s_case("s-connect", Q_CONNECT, FALSE, FALSE);
    s_case("s-disconnect", Q_DISCONNECT, FALSE, FALSE);
    s_case("s-close", Q_CLOSE, FALSE, FALSE);
    s_case("s-client-write", Q_WRITE, TRUE, FALSE);
    s_case("s-client-peek", Q_PEEK, TRUE, FALSE);
    s_case("s-client-close", Q_CLOSE, TRUE, FALSE);
    s_case("s-dup-write", Q_WRITE, FALSE, TRUE);
    s_case("s-dup-close", Q_CLOSE, FALSE, TRUE);
    a_case("a-read", Q_READ);
    a_case("a-peek", Q_PEEK);
    a_case("a-close", Q_CLOSE);
    c_case("s-conn-state", Q_STATE);
    c_case("s-conn-write", Q_WRITE);
    c_case("s-conn-close", Q_CLOSE);

    /* A write waiting for room (16 bytes) on a client end; a read of the
     * same end from another thread; the server then writes, then reads. */
    name(nm);
    s = CreateNamedPipeA(nm, PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE, 4, 16, 16, 0, NULL);
    c = client("s-full-open", nm, 0);
    t = q_start(&o, Q_WRITE, c, 100);
    t2 = q_start(&o2, Q_READ, c, 64);
    q_still("s-full-read", t2);
    wr("s-full-server-write", s, "rr", 2);
    q_still("s-full-read-after-write", t2);
    rdbig("s-full-server-read", s, 100);
    q_end("s-full-write", t, o, 1000);
    q_end("s-full-read-end", t2, o2, 1000);
    CloseHandle(c);
    CloseHandle(s);
    /* An anonymous pipe's write end waiting for room, closed meanwhile. */
    CreatePipe(&r, &w, NULL, 0);
    t = q_start(&o, Q_WRITE, w, 10000);
    t2 = q_start(&o2, Q_CLOSE, w, 0);
    q_still("a-full-close", t2);
    rdbig("a-full-drain", r, 20000);
    q_end("a-full-write", t, o, 1000);
    q_end("a-full-close-end", t2, o2, 1000);
    rdbig("a-full-drain-after", r, 20000);
    CloseHandle(r);
}

/* Round k1604 (#1604): a thread queued for its turn on a synchronous end
 * (behind another thread's blocking ReadFile, ConnectNamedPipe or a
 * WriteFile waiting for room) cancelled by CancelSynchronousIo, by
 * CancelIoEx(handle, NULL) from a third thread (through the holder's
 * handle or the queued call's duplicate), or its duplicate closed
 * meanwhile. Then the holder's call is let end and both are reported. */
enum { H_READ, H_CONNECT, H_WRITE };
enum { K_CSI, K_CIX, K_CIX_DUP, K_CLOSE_DUP, K_CSI_HOLDER };
static const char *const h_names[] = { "read", "connect", "write" };
static const char *const k_hows[] = { "csi", "cix", "cixdup", "closedup", "csiholder" };

static void k_case(int holder, int kind, int how)
{
    char nm[MAX_PATH], p[64], l[96];
    HANDLE s, c = INVALID_HANDLE_VALUE, h, other, d = NULL, t, t2;
    struct q *o, *o2;
    sprintf(p, "k-%s-%s-%s", h_names[holder], q_names[kind], k_hows[how]);
    if (holder == H_WRITE) {
        name(nm);
        s = CreateNamedPipeA(nm, PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE, 4, 16, 16, 0, NULL);
    } else {
        s = server(nm, 0, PIPE_TYPE_BYTE, 512);
    }
    if (holder != H_CONNECT) {
        sprintf(l, "%s-open", p);
        c = client(l, nm, 0);
    }
    h = holder == H_WRITE ? c : s;
    other = holder == H_WRITE ? s : c;
    if (how == K_CIX_DUP || how == K_CLOSE_DUP)
        DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &d, 0, FALSE, DUPLICATE_SAME_ACCESS);
    t = q_start(&o, holder == H_READ ? Q_READ : holder == H_CONNECT ? Q_CONNECT : Q_WRITE, h, holder == H_WRITE ? 100 : 64);
    t2 = q_start(&o2, kind, d ? d : h, 2);
    sprintf(l, "%s-queued", p);
    q_still(l, t2);
    sprintf(l, "%s-%s", p, k_hows[how]);
    switch (how) {
    case K_CSI:
        csi(l, t2);
        break;
    case K_CIX:
        cix(l, h);
        break;
    case K_CIX_DUP:
        cix(l, d);
        break;
    case K_CLOSE_DUP:
        closed(l, d);
        break;
    default:
        csi(l, t);
        break;
    }
    Sleep(300);
    sprintf(l, "%s-holder-after", p);
    q_still(l, t);
    sprintf(l, "%s-queued-after", p);
    q_still(l, t2);
    sprintf(l, "%s-go", p);
    if (holder == H_READ)
        wr(l, c, "go", 2);
    else if (holder == H_CONNECT)
        c = other = client(l, nm, 0);
    else
        rdbig(l, s, 100);
    sprintf(l, "%s-holder", p);
    q_end(l, t, o, 1000);
    sprintf(l, "%s-end", p);
    q_end(l, t2, o2, 1000);
    if (other != INVALID_HANDLE_VALUE) {
        sprintf(l, "%s-other-peek", p);
        pk(l, other, 64);
    }
    if (kind == Q_CLOSE) {
        sprintf(l, "%s-close-again", p);
        closed(l, d ? d : h);
    } else if (d && how != K_CLOSE_DUP) {
        CloseHandle(d);
    }
    if (kind != Q_CLOSE || d)
        CloseHandle(h);
    if (other != INVALID_HANDLE_VALUE)
        CloseHandle(other);
}

static void round1604(void)
{
    static const int kinds[] = { Q_READ, Q_WRITE, Q_PEEK, Q_STATE, Q_CONNECT, Q_DISCONNECT, Q_CLOSE };
    int i;
    for (i = 0; i < (int)(sizeof kinds / sizeof kinds[0]); i++)
        k_case(H_READ, kinds[i], K_CSI);
    k_case(H_READ, Q_READ, K_CIX);
    k_case(H_READ, Q_WRITE, K_CIX);
    k_case(H_READ, Q_CLOSE, K_CIX);
    k_case(H_READ, Q_READ, K_CIX_DUP);
    k_case(H_READ, Q_WRITE, K_CIX_DUP);
    k_case(H_READ, Q_READ, K_CLOSE_DUP);
    k_case(H_READ, Q_WRITE, K_CLOSE_DUP);
    k_case(H_READ, Q_WRITE, K_CSI_HOLDER);
    k_case(H_CONNECT, Q_STATE, K_CSI);
    k_case(H_CONNECT, Q_WRITE, K_CSI);
    k_case(H_CONNECT, Q_STATE, K_CIX);
    k_case(H_WRITE, Q_READ, K_CSI);
    k_case(H_WRITE, Q_WRITE, K_CSI);
    k_case(H_WRITE, Q_READ, K_CIX);
}

/* Round x1579 (#1579, #1544, #1584): CancelSynchronousIo and
 * CancelIoEx(handle, NULL) of a blocking console read (ReadFile,
 * ReadConsoleW, ReadConsoleA, ReadConsoleInputW of CONIN$, line and raw
 * mode, with half a line typed) and of a WaitNamedPipe; the
 * OVERLAPPED_ENTRY GetQueuedCompletionStatusEx gives for pipe operations
 * (connect, a message longer than the buffer, its rest, two at once, a
 * pending read, a write, a cancel, a disconnect, a broken pipe), a file
 * read at its end and PostQueuedCompletionStatus packets; and the
 * OVERLAPPED of ReadFileEx and WriteFileEx while under way (Internal,
 * InternalHigh and hEvent set to 0x1111, 0x2222, 0x3330 before).
 * Each blocking call runs on a thread of its own (`x_start`, 200 ms);
 * `-end ended=0` when it did not end within a second of the cancel, then
 * it is ended (a line typed, an instance made) and `-then` says how. */
enum { X_READFILE, X_READCONSOLEW, X_READCONSOLEA, X_READINPUT, X_WAIT };
static const char *const x_names[] = { "readfile", "readconsolew", "readconsolea", "readinput", "wait" };

struct x {
    int kind;
    HANDLE h;
    const char *nm;
    DWORD len, ms;
    BOOL ret;
    DWORD gle, n;
    WCHAR wgot[64];
    char got[128];
};

static HANDLE g_xin = INVALID_HANDLE_VALUE;

static DWORD WINAPI x_thread(void *p)
{
    struct x *o = p;
    INPUT_RECORD r;
    o->n = 0xdead;
    SetLastError(0xdead);
    switch (o->kind) {
    case X_READFILE:
        o->ret = ReadFile(o->h, o->got, o->len, &o->n, NULL);
        break;
    case X_READCONSOLEW:
        o->ret = ReadConsoleW(o->h, o->wgot, o->len, &o->n, NULL);
        break;
    case X_READCONSOLEA:
        o->ret = ReadConsoleA(o->h, o->got, o->len, &o->n, NULL);
        break;
    case X_READINPUT:
        o->ret = ReadConsoleInputW(o->h, &r, 1, &o->n);
        break;
    default:
        o->ret = WaitNamedPipeA(o->nm, o->ms);
        break;
    }
    o->gle = GetLastError();
    return 0;
}

static HANDLE x_start(struct x **out, int kind, HANDLE h, const char *nm, DWORD len)
{
    struct x *o = calloc(1, sizeof *o);
    HANDLE t;
    o->kind = kind;
    o->h = h;
    o->nm = nm;
    o->len = len;
    o->ms = len;
    o->gle = 0xdead;
    t = CreateThread(NULL, 0, x_thread, o, 0, NULL);
    Sleep(200);
    *out = o;
    return t;
}

/* Key presses of `s` ('\r' is Enter) into console input `in`. */
static void x_type(HANDLE in, const char *s)
{
    INPUT_RECORD r[64];
    DWORD n = 0, w;
    ZeroMemory(r, sizeof r);
    for (; *s && n < 62; s++) {
        r[n].EventType = KEY_EVENT;
        r[n].Event.KeyEvent.bKeyDown = TRUE;
        r[n].Event.KeyEvent.wRepeatCount = 1;
        r[n].Event.KeyEvent.wVirtualKeyCode = *s == '\r' ? VK_RETURN : (WORD)(VkKeyScanA(*s) & 0xff);
        r[n].Event.KeyEvent.uChar.UnicodeChar = (WCHAR)(unsigned char)*s;
        r[n + 1] = r[n];
        r[n + 1].Event.KeyEvent.bKeyDown = FALSE;
        n += 2;
    }
    WriteConsoleInputW(in, r, n, &w);
}

static void x_result(struct x *o)
{
    DWORD i;
    printf(" ret=%d gle=%lu n=%lu", o->ret ? 1 : 0, o->gle, o->n);
    if ((o->kind == X_READFILE || o->kind == X_READCONSOLEA) && o->n <= sizeof o->got)
        data(o->got, o->n);
    if (o->kind == X_READCONSOLEW && o->n <= 64) {
        printf(" data=\"");
        for (i = 0; i < o->n; i++)
            putchar(o->wgot[i] >= 32 && o->wgot[i] < 127 ? (char)o->wgot[i] : '.');
        printf("\"");
    }
}

static void x_end(const char *label, HANDLE t, struct x *o)
{
    DWORD w = WaitForSingleObject(t, 1000);
    HANDLE extra = INVALID_HANDLE_VALUE;
    printf("%s ended=%d", label, w == WAIT_OBJECT_0);
    if (w == WAIT_OBJECT_0) {
        x_result(o);
        printf("\n");
        CloseHandle(t);
        free(o);
        return;
    }
    printf("\n");
    if (o->kind == X_WAIT)
        extra = CreateNamedPipeA(o->nm, PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE, 4, 512, 512, 0, NULL);
    else
        x_type(g_xin, "z\r");
    w = WaitForSingleObject(t, 2000);
    printf("%s-then ended=%d", label, w == WAIT_OBJECT_0);
    if (w == WAIT_OBJECT_0)
        x_result(o);
    printf("\n");
    if (extra != INVALID_HANDLE_VALUE)
        CloseHandle(extra);
    if (w == WAIT_OBJECT_0) {
        CloseHandle(t);
        free(o);
    }
}

static void x_events(const char *label, HANDLE in)
{
    DWORD n = 0xdead;
    BOOL ret = GetNumberOfConsoleInputEvents(in, &n);
    printf("%s ret=%d events=%lu\n", label, ret ? 1 : 0, n);
}

/* One console case in a child of its own with a console of its own
 * (`pipe1518 xcon RAW KIND HOW`: a read the console host still holds for
 * a cancelled call would take the next case's keys): HOW `control` (a
 * line typed), `csi`, `cix` or `half` ("ab" typed, then CancelSynchronousIo);
 * then a line typed ("next" or "c") and a ReadFile of it. */
static int x_console_child(int raw, int kind, const char *how)
{
    char p[96], l[128];
    HANDLE t;
    struct x *o;
    g_xin = CreateFileA("CONIN$", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
    sprintf(p, "x-con-%s-%s-%s", raw ? "raw" : "line", x_names[kind], how);
    if (g_xin == INVALID_HANDLE_VALUE) {
        printf("%s open=0 gle=%lu\n", p, GetLastError());
        return 1;
    }
    SetConsoleMode(g_xin, raw ? 0 : ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT);
    FlushConsoleInputBuffer(g_xin);
    if (!strcmp(how, "control") && kind == X_READFILE) {
        sprintf(l, "%s-cix-idle", p);
        cix(l, g_xin);
    }
    t = x_start(&o, kind, g_xin, NULL, 64);
    sprintf(l, "%s-waits", p);
    q_still(l, t);
    if (!strcmp(how, "control")) {
        x_type(g_xin, raw ? "o" : "ok\r");
    } else if (!strcmp(how, "cix")) {
        cix(p, g_xin);
    } else {
        if (!strcmp(how, "half")) {
            x_type(g_xin, "ab");
            Sleep(200);
            sprintf(l, "%s-typed", p);
            q_still(l, t);
        }
        csi(p, t);
    }
    sprintf(l, "%s-end", p);
    x_end(l, t, o);
    sprintf(l, "%s-events", p);
    x_events(l, g_xin);
    x_type(g_xin, strcmp(how, "half") ? (raw ? "n" : "next\r") : (raw ? "c" : "c\r"));
    sprintf(l, "%s-next", p);
    t = x_start(&o, X_READFILE, g_xin, NULL, 64);
    x_end(l, t, o);
    sprintf(l, "%s-next-events", p);
    x_events(l, g_xin);
    ExitProcess(0);
    return 0;
}

static void x_console(void)
{
    static const int kinds[] = { X_READFILE, X_READCONSOLEW, X_READCONSOLEA, X_READINPUT };
    static const char *const hows[] = { "control", "csi", "cix", "half" };
    char cmd[MAX_PATH + 64], self[MAX_PATH];
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    int raw, k, i;
    GetModuleFileNameA(NULL, self, sizeof self);
    SetHandleInformation(GetStdHandle(STD_OUTPUT_HANDLE), HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
    for (raw = 0; raw < 2; raw++)
        for (k = 0; k < 4; k++)
            for (i = 0; i < 4; i++) {
                if (kinds[k] == X_READINPUT && i == 3)
                    continue;
                sprintf(cmd, "\"%s\" xcon %d %d %s", self, raw, kinds[k], hows[i]);
                ZeroMemory(&si, sizeof si);
                si.cb = sizeof si;
                si.dwFlags = STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW;
                si.wShowWindow = SW_HIDE;
                si.hStdInput = NULL;
                si.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
                si.hStdError = GetStdHandle(STD_OUTPUT_HANDLE);
                if (!CreateProcessA(NULL, cmd, NULL, NULL, TRUE, CREATE_NEW_CONSOLE, NULL, NULL, &si, &pi)) {
                    printf("x-con-spawn gle=%lu\n", GetLastError());
                    return;
                }
                if (WaitForSingleObject(pi.hProcess, 20000) != WAIT_OBJECT_0) {
                    printf("x-con-child-hung\n");
                    TerminateProcess(pi.hProcess, 9);
                }
                CloseHandle(pi.hProcess);
                CloseHandle(pi.hThread);
            }
}

static void x_waits(void)
{
    char nm[MAX_PATH];
    HANDLE s, c, t;
    struct x *o;
    s = server(nm, 0, PIPE_TYPE_BYTE, 512);
    c = client("x-wait-open", nm, 0);
    t = x_start(&o, X_WAIT, NULL, nm, NMPWAIT_WAIT_FOREVER);
    q_still("x-wait-forever-csi-waits", t);
    csi("x-wait-forever-csi", t);
    x_end("x-wait-forever-csi-end", t, o);
    t = x_start(&o, X_WAIT, NULL, nm, 5000);
    q_still("x-wait-5000-csi-waits", t);
    csi("x-wait-5000-csi", t);
    x_end("x-wait-5000-csi-end", t, o);
    t = x_start(&o, X_WAIT, NULL, nm, NMPWAIT_WAIT_FOREVER);
    cix("x-wait-forever-cixserver", s);
    cix("x-wait-forever-cixclient", c);
    x_end("x-wait-forever-cix-end", t, o);
    wnp("x-wait-after", nm, 100);
    CloseHandle(c);
    CloseHandle(s);
}

static void x_ov(OVERLAPPED *ov)
{
    ZeroMemory(ov, sizeof *ov);
}

static void x_rd(const char *label, HANDLE h, DWORD len, OVERLAPPED *ov)
{
    BOOL ret;
    SetLastError(0xdead);
    ret = ReadFile(h, buf, len, NULL, ov);
    res(label, ret, GetLastError());
    printf(" internal=%#lx high=%lu\n", (unsigned long)ov->Internal, (unsigned long)ov->InternalHigh);
}

/* GetQueuedCompletionStatusEx of up to four entries within a second. */
static void x_entries(const char *label, HANDLE port, OVERLAPPED *one, OVERLAPPED *two)
{
    OVERLAPPED_ENTRY e[4];
    ULONG n = 0xdead, i;
    BOOL ret;
    memset(e, 0xcc, sizeof e);
    SetLastError(0xdead);
    ret = GetQueuedCompletionStatusEx(port, e, 4, &n, 1000, FALSE);
    res(label, ret, GetLastError());
    printf(" count=%lu", ret ? n : 0);
    for (i = 0; ret && i < n && i < 4; i++) {
        printf(" [key=%lu ov=%s internal=%#lx bytes=%lu", (unsigned long)e[i].lpCompletionKey,
               e[i].lpOverlapped == one ? "one" : e[i].lpOverlapped == two && two ? "two" : e[i].lpOverlapped ? "other" : "null",
               (unsigned long)e[i].Internal, e[i].dwNumberOfBytesTransferred);
        if (e[i].lpOverlapped)
            printf(" ov.internal=%#lx ov.high=%lu", (unsigned long)e[i].lpOverlapped->Internal, (unsigned long)e[i].lpOverlapped->InternalHigh);
        printf("]");
    }
    printf("\n");
}

static void x_ports(void)
{
    char nm[MAX_PATH];
    HANDLE s, c, port, f;
    OVERLAPPED ov, ov2;
    DWORD n;
    BOOL ret;
    s = server(nm, FILE_FLAG_OVERLAPPED, PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE, 512);
    port = CreateIoCompletionPort(s, NULL, 5, 0);
    x_ov(&ov);
    SetLastError(0xdead);
    ret = ConnectNamedPipe(s, &ov);
    res("x-port-connect-call", ret, GetLastError());
    printf("\n");
    c = client("x-port-open", nm, 0);
    x_entries("x-port-connect", port, &ov, NULL);
    WriteFile(c, "0123456789", 10, &n, NULL);
    x_ov(&ov);
    x_rd("x-port-more-read", s, 4, &ov);
    x_entries("x-port-more", port, &ov, NULL);
    x_ov(&ov);
    x_rd("x-port-rest-read", s, 64, &ov);
    x_entries("x-port-rest", port, &ov, NULL);
    WriteFile(c, "abcdef", 6, &n, NULL);
    WriteFile(c, "xy", 2, &n, NULL);
    x_ov(&ov);
    x_rd("x-port-two-a-read", s, 3, &ov);
    x_ov(&ov2);
    x_rd("x-port-two-b-read", s, 64, &ov2);
    x_entries("x-port-two", port, &ov, &ov2);
    x_ov(&ov);
    x_rd("x-port-two-c-read", s, 64, &ov);
    x_entries("x-port-two-c", port, &ov, NULL);
    x_ov(&ov);
    x_rd("x-port-pend-read", s, 64, &ov);
    WriteFile(c, "late", 4, &n, NULL);
    x_entries("x-port-pend", port, &ov, NULL);
    x_ov(&ov);
    SetLastError(0xdead);
    ret = WriteFile(s, "back", 4, NULL, &ov);
    res("x-port-write-call", ret, GetLastError());
    printf("\n");
    x_entries("x-port-write", port, &ov, NULL);
    ReadFile(c, buf, 64, &n, NULL);
    x_ov(&ov);
    x_rd("x-port-cancel-read", s, 64, &ov);
    CancelIoEx(s, &ov);
    x_entries("x-port-cancel", port, &ov, NULL);
    x_ov(&ov);
    x_rd("x-port-broken-read", s, 64, &ov);
    CloseHandle(c);
    x_entries("x-port-broken", port, &ov, NULL);
    x_ov(&ov);
    x_rd("x-port-after-read", s, 64, &ov);
    x_entries("x-port-after", port, &ov, NULL);
    DisconnectNamedPipe(s);
    x_ov(&ov);
    SetLastError(0xdead);
    ret = ConnectNamedPipe(s, &ov);
    res("x-port-reconnect-call", ret, GetLastError());
    printf("\n");
    c = client("x-port-reopen", nm, 0);
    x_entries("x-port-reconnect", port, &ov, NULL);
    x_ov(&ov);
    x_rd("x-port-disc-read", s, 64, &ov);
    disc("x-port-disc", s);
    x_entries("x-port-disc", port, &ov, NULL);
    CloseHandle(c);
    x_ov(&ov);
    ov.Internal = 0x1111;
    ov.InternalHigh = 0x2222;
    SetLastError(0xdead);
    ret = PostQueuedCompletionStatus(port, 7, 9, &ov);
    res("x-port-post-call", ret, GetLastError());
    printf("\n");
    x_entries("x-port-post", port, &ov, NULL);
    PostQueuedCompletionStatus(port, 0, 0, NULL);
    x_entries("x-port-post-null", port, &ov, NULL);
    CloseHandle(s);
    f = CreateFileA("x1579.bin", GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_FLAG_OVERLAPPED | FILE_FLAG_DELETE_ON_CLOSE, NULL);
    CreateIoCompletionPort(f, port, 6, 0);
    x_ov(&ov);
    SetLastError(0xdead);
    ret = WriteFile(f, "file", 4, NULL, &ov);
    res("x-port-file-write-call", ret, GetLastError());
    printf("\n");
    x_entries("x-port-file-write", port, &ov, NULL);
    x_ov(&ov);
    ov.Offset = 4;
    x_rd("x-port-file-eof-read", f, 64, &ov);
    x_entries("x-port-file-eof", port, &ov, NULL);
    x_ov(&ov);
    x_rd("x-port-file-read", f, 64, &ov);
    x_entries("x-port-file", port, &ov, NULL);
    CloseHandle(f);
    CloseHandle(port);
}

static void CALLBACK x_routine(DWORD err, DWORD n, OVERLAPPED *ov)
{
    printf(" routine err=%lu n=%lu internal=%#lx high=%lu event=%#lx", err, n, (unsigned long)ov->Internal, (unsigned long)ov->InternalHigh, (unsigned long)(ULONG_PTR)ov->hEvent);
}

static void x_preset(OVERLAPPED *ov)
{
    ZeroMemory(ov, sizeof *ov);
    ov->Internal = 0x1111;
    ov->InternalHigh = 0x2222;
    ov->hEvent = (HANDLE)(ULONG_PTR)0x3330;
}

static void x_fields(const char *label, OVERLAPPED *ov)
{
    printf("%s internal=%#lx high=%lu event=%#lx\n", label, (unsigned long)ov->Internal, (unsigned long)ov->InternalHigh, (unsigned long)(ULONG_PTR)ov->hEvent);
}

static void x_alert(const char *label)
{
    DWORD r;
    printf("%s", label);
    r = SleepEx(1000, TRUE);
    printf(" sleep=%lu\n", r);
}

/* ReadFileEx or WriteFileEx of `h` (`write`: `len` bytes), the OVERLAPPED
 * looked at under way, after `then` ended it, after the routine ran. */
static void x_ex(const char *p, HANDLE h, BOOL write, DWORD len, int then, HANDLE other)
{
    static char big[200];
    OVERLAPPED ov;
    char l[96];
    DWORD n;
    BOOL ret;
    x_preset(&ov);
    SetLastError(0xdead);
    ret = write ? WriteFileEx(h, big, len, &ov, x_routine) : ReadFileEx(h, buf, len, &ov, x_routine);
    res(p, ret, GetLastError());
    printf("\n");
    sprintf(l, "%s-pending", p);
    x_fields(l, &ov);
    Sleep(100);
    sprintf(l, "%s-later", p);
    x_fields(l, &ov);
    switch (then) {
    case 0:
        if (write)
            ReadFile(other, big, sizeof big, &n, NULL);
        else
            WriteFile(other, "hello", 5, &n, NULL);
        break;
    case 1:
        CancelIoEx(h, &ov);
        break;
    default:
        CloseHandle(other);
        break;
    }
    Sleep(200);
    sprintf(l, "%s-ended", p);
    x_fields(l, &ov);
    sprintf(l, "%s-alert", p);
    x_alert(l);
    sprintf(l, "%s-after", p);
    x_fields(l, &ov);
}

static void x_routines(void)
{
    char nm[MAX_PATH];
    HANDLE s, c;
    s = server(nm, FILE_FLAG_OVERLAPPED, PIPE_TYPE_BYTE, 16);
    c = client("x-ex-open", nm, 0);
    x_ex("x-ex-read", s, FALSE, 64, 0, c);
    x_ex("x-ex-read-cancel", s, FALSE, 64, 1, c);
    x_ex("x-ex-write", s, TRUE, 100, 0, c);
    x_ex("x-ex-read-broken", s, FALSE, 64, 2, c);
    CloseHandle(s);
}

static DWORD WINAPI x_watchdog(void *unused)
{
    (void)unused;
    Sleep(180000);
    printf("x-watchdog\n");
    ExitProcess(8);
    return 0;
}

static void round1579(void)
{
    CloseHandle(CreateThread(NULL, 0, x_watchdog, NULL, 0, NULL));
    x_console();
    x_waits();
    x_ports();
    x_routines();
    printf("x-done\n");
}

/* Round n1838 (#1838, `pipe1518 n1838` alone): SetNamedPipeHandleState,
 * GetNamedPipeHandleState and GetNamedPipeInfo of handles that are no
 * pipe (INVALID_HANDLE_VALUE, as SumatraPDF's installer passes after a
 * CreateFile of a pipe no one serves; NULL; a file; an event), and of
 * anonymous and named pipes with each read and wait mode, NULL modes and
 * the collection arguments; what PIPE_NOWAIT then does to a read. */
static void n_set(const char *label, HANDLE h, int has_mode, DWORD m, int collect)
{
    DWORD count = 7, timeout = 9;
    BOOL ret;
    SetLastError(0xdead);
    ret = SetNamedPipeHandleState(h, has_mode ? &m : NULL, collect ? &count : NULL, collect ? &timeout : NULL);
    res(label, ret, GetLastError());
    printf(" count=%lu timeout=%lu\n", count, timeout);
}

static void n_state(const char *label, HANDLE h, int collect)
{
    DWORD st = 0xdead, inst = 0xdead, count = 0xdead, timeout = 0xdead;
    BOOL ret;
    SetLastError(0xdead);
    ret = GetNamedPipeHandleState(h, &st, &inst, collect ? &count : NULL, collect ? &timeout : NULL, NULL, 0);
    res(label, ret, GetLastError());
    printf(" state=0x%lx instances=%lu count=0x%lx timeout=0x%lx\n", st, inst, count, timeout);
}

static void n_handle(const char *p, HANDLE h)
{
    char l[96];
    DWORD modes[] = { 0, 1, 2, 3 };
    int i;
    for (i = 0; i < 4; i++) {
        sprintf(l, "%s-set%lu", p, modes[i]);
        n_set(l, h, 1, modes[i], 0);
    }
    sprintf(l, "%s-setnull", p);
    n_set(l, h, 0, 0, 0);
    sprintf(l, "%s-setcollect", p);
    n_set(l, h, 0, 0, 1);
    sprintf(l, "%s-state", p);
    n_state(l, h, 0);
    sprintf(l, "%s-info", p);
    info(l, h);
}

/* Every mode on one pipe end, then the state it was left in. */
static void n_end(const char *p, HANDLE h)
{
    char l[96];
    DWORD modes[] = { 0, 1, 2, 3, 4, 8 };
    int i;
    for (i = 0; i < 6; i++) {
        sprintf(l, "%s-set%lu", p, modes[i]);
        n_set(l, h, 1, modes[i], 0);
        sprintf(l, "%s-set%lu-state", p, modes[i]);
        n_state(l, h, 0);
    }
    sprintf(l, "%s-setnull", p);
    n_set(l, h, 0, 0, 0);
    sprintf(l, "%s-setcollect", p);
    n_set(l, h, 0, 0, 1);
    sprintf(l, "%s-set1-collect", p);
    n_set(l, h, 1, 1, 1);
    sprintf(l, "%s-state-collect", p);
    n_state(l, h, 1);
    sprintf(l, "%s-set0", p);
    n_set(l, h, 1, 0, 0);
}

static void round1838(void)
{
    char nm[MAX_PATH], path[MAX_PATH];
    HANDLE f, e, r, w, s, c;
    SetLastError(0xdead);
    f = CreateFileA("\\\\.\\pipe\\LOCAL\\n1838-no-one", GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    res("n-open-unserved", f != INVALID_HANDLE_VALUE, GetLastError());
    printf(" invalid=%d\n", f == INVALID_HANDLE_VALUE);
    n_handle("n-invalid", INVALID_HANDLE_VALUE);
    n_handle("n-null", NULL);
    GetTempPathA(MAX_PATH, path);
    strcat(path, "n1838.tmp");
    f = CreateFileA(path, GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_FLAG_DELETE_ON_CLOSE, NULL);
    n_handle("n-file", f);
    CloseHandle(f);
    e = CreateEventA(NULL, TRUE, FALSE, NULL);
    n_handle("n-event", e);
    CloseHandle(e);
    if (!CreatePipe(&r, &w, NULL, 0)) {
        printf("n-anon-failed gle=%lu\n", GetLastError());
        return;
    }
    n_end("n-anon-read", r);
    n_end("n-anon-write", w);
    n_set("n-anon-read-nowait", r, 1, PIPE_NOWAIT, 0);
    rd("n-anon-read-nowait-empty", r, 16);
    wr("n-anon-write-ab", w, "ab", 2);
    rd("n-anon-read-nowait-ab", r, 16);
    n_set("n-anon-write-nowait", w, 1, PIPE_NOWAIT, 0);
    wr("n-anon-write-nowait-cd", w, "cd", 2);
    rd("n-anon-read-nowait-cd", r, 16);
    n_set("n-anon-read-wait", r, 1, PIPE_WAIT, 0);
    n_state("n-anon-read-wait-state", r, 0);
    CloseHandle(w);
    rd("n-anon-read-broken", r, 16);
    CloseHandle(r);
    s = server(nm, 0, PIPE_TYPE_BYTE, 16);
    n_set("n-byte-server-unconnected-nowait", s, 1, PIPE_NOWAIT, 0);
    rd("n-byte-server-unconnected-read", s, 16);
    n_set("n-byte-server-unconnected-wait", s, 1, PIPE_WAIT, 0);
    c = client("n-byte-client-open", nm, 0);
    n_end("n-byte-server", s);
    n_end("n-byte-client", c);
    n_set("n-byte-client-nowait", c, 1, PIPE_NOWAIT, 0);
    rd("n-byte-client-nowait-empty", c, 16);
    done(s, c);
    s = server(nm, 0, PIPE_TYPE_MESSAGE | PIPE_READMODE_BYTE, 16);
    c = client("n-msg-client-open", nm, 0);
    n_end("n-msg-server", s);
    n_end("n-msg-client", c);
    n_set("n-msg-client-msgnowait", c, 1, PIPE_READMODE_MESSAGE | PIPE_NOWAIT, 0);
    n_state("n-msg-client-msgnowait-state", c, 0);
    info("n-msg-client-info", c);
    rd("n-msg-client-msgnowait-empty", c, 16);
    done(s, c);
    printf("n-done\n");
}

/* Round x1851 (#1851): the pipe calls given a handle that is no pipe:
 * INVALID_HANDLE_VALUE (also the process's pseudo handle), NULL, a closed
 * handle, a disk file, a folder, an event, the console's input and output
 * (CONIN$, CONOUT$) and the thread's pseudo handle. Each line
 * `nb-KIND-CALL ret=R gle=E` and the outputs, preset to 0xcdcdcdcd
 * (printed as cd when untouched). */
#define NB_UNSET 0xcdcdcdcdu

static void nb_out(const char *name, DWORD v)
{
    if (v == NB_UNSET)
        printf(" %s=cd", name);
    else
        printf(" %s=%lu", name, v);
}

static void nb_calls(const char *kind, HANDLE h, int queries)
{
    char label[64], out[16];
    DWORD a, b, c, d, n, mode;
    BOOL ret;
    DWORD gle;

    sprintf(label, "nb-%s-peek", kind);
    a = b = c = NB_UNSET;
    memset(out, '.', sizeof out);
    SetLastError(0xdead);
    ret = PeekNamedPipe(h, out, 8, &a, &b, &c);
    gle = GetLastError();
    res(label, ret, gle);
    nb_out("read", a); nb_out("avail", b); nb_out("left", c);
    printf(" buf=%s\n", out[0] == '.' ? "untouched" : "written");

    sprintf(label, "nb-%s-peekavail", kind);
    b = NB_UNSET;
    SetLastError(0xdead);
    ret = PeekNamedPipe(h, NULL, 0, NULL, &b, NULL);
    gle = GetLastError();
    res(label, ret, gle);
    nb_out("avail", b);
    printf("\n");

    /* (Round n1838 measured these three for INVALID_HANDLE_VALUE, NULL,
     * a file and an event.) */
    if (!queries)
        goto connect;

    sprintf(label, "nb-%s-info", kind);
    a = b = c = d = NB_UNSET;
    SetLastError(0xdead);
    ret = GetNamedPipeInfo(h, &a, &b, &c, &d);
    gle = GetLastError();
    res(label, ret, gle);
    nb_out("flags", a); nb_out("out", b); nb_out("in", c); nb_out("max", d);
    printf("\n");

    sprintf(label, "nb-%s-statew", kind);
    a = b = NB_UNSET;
    SetLastError(0xdead);
    ret = GetNamedPipeHandleStateW(h, &a, &b, NULL, NULL, NULL, 0);
    gle = GetLastError();
    res(label, ret, gle);
    nb_out("state", a); nb_out("instances", b);
    printf("\n");

    sprintf(label, "nb-%s-statea", kind);
    a = b = NB_UNSET;
    SetLastError(0xdead);
    ret = GetNamedPipeHandleStateA(h, &a, &b, NULL, NULL, NULL, 0);
    gle = GetLastError();
    res(label, ret, gle);
    nb_out("state", a); nb_out("instances", b);
    printf("\n");

    sprintf(label, "nb-%s-setstate", kind);
    mode = PIPE_READMODE_BYTE | PIPE_WAIT;
    SetLastError(0xdead);
    ret = SetNamedPipeHandleState(h, &mode, NULL, NULL);
    gle = GetLastError();
    res(label, ret, gle);
    printf("\n");

connect:
    sprintf(label, "nb-%s-connect", kind);
    ARM();
    SetLastError(0xdead);
    ret = ConnectNamedPipe(h, NULL);
    gle = GetLastError();
    DISARM();
    res(label, ret, gle);
    printf("\n");

    sprintf(label, "nb-%s-disconnect", kind);
    SetLastError(0xdead);
    ret = DisconnectNamedPipe(h);
    gle = GetLastError();
    res(label, ret, gle);
    printf("\n");

    sprintf(label, "nb-%s-transact", kind);
    n = NB_UNSET;
    memset(out, '.', sizeof out);
    ARM();
    SetLastError(0xdead);
    ret = TransactNamedPipe(h, "hi", 2, out, 8, &n, NULL);
    gle = GetLastError();
    DISARM();
    res(label, ret, gle);
    nb_out("n", n);
    printf(" buf=%s\n", out[0] == '.' ? "untouched" : "written");
}

/* (Round 3: CancelIo and CancelIoEx, with no OVERLAPPED and with one
 * that is not under way, of each kind, nothing under way on any.) */
static void nb_cancel(const char *kind, HANDLE h)
{
    char label[64];
    OVERLAPPED ov;
    BOOL ret;
    DWORD gle;
    ZeroMemory(&ov, sizeof ov);
    sprintf(label, "nb3-%s-cancelio", kind);
    SetLastError(0xdead);
    ret = CancelIo(h);
    gle = GetLastError();
    printf("%s ret=%d gle=%lu\n", label, ret ? 1 : 0, gle);
    sprintf(label, "nb3-%s-cancelioex", kind);
    SetLastError(0xdead);
    ret = CancelIoEx(h, NULL);
    gle = GetLastError();
    printf("%s ret=%d gle=%lu\n", label, ret ? 1 : 0, gle);
    sprintf(label, "nb3-%s-cancelioex-ov", kind);
    SetLastError(0xdead);
    ret = CancelIoEx(h, &ov);
    gle = GetLastError();
    printf("%s ret=%d gle=%lu\n", label, ret ? 1 : 0, gle);
}

static void round1851(void)
{
    HANDLE closed, file, filer, dir, dirw, event, conin, conout;
    char path[MAX_PATH];
    GetTempPathA(sizeof path, path);
    strcat(path, "nb1851.txt");
    file = CreateFileA(path, GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ, NULL, CREATE_ALWAYS, FILE_FLAG_DELETE_ON_CLOSE, NULL);
    printf("nb-open-file %s\n", file == INVALID_HANDLE_VALUE ? "failed" : "ok");
    /* (Round 2: the same file opened for reading only, a folder opened
     * for writing too, and the closed handle made after every other one,
     * so no handle made later takes its value: in round 1 the file did.) */
    filer = CreateFileA(path, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, OPEN_EXISTING, 0, NULL);
    printf("nb-open-filer %s\n", filer == INVALID_HANDLE_VALUE ? "failed" : "ok");
    dir = CreateFileA(".", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
    printf("nb-open-dir %s\n", dir == INVALID_HANDLE_VALUE ? "failed" : "ok");
    dirw = CreateFileA(".", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
    printf("nb-open-dirw %s\n", dirw == INVALID_HANDLE_VALUE ? "failed" : "ok");
    event = CreateEventA(NULL, TRUE, FALSE, NULL);
    conin = CreateFileA("CONIN$", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
    printf("nb-open-conin %s\n", conin == INVALID_HANDLE_VALUE ? "failed" : "ok");
    conout = CreateFileA("CONOUT$", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
    printf("nb-open-conout %s\n", conout == INVALID_HANDLE_VALUE ? "failed" : "ok");
    closed = CreateEventA(NULL, TRUE, FALSE, NULL);
    CloseHandle(closed);
    nb_calls("invalid", INVALID_HANDLE_VALUE, 0);
    nb_calls("null", NULL, 0);
    nb_calls("closed", closed, 1);
    nb_calls("file", file, 0);
    if (filer != INVALID_HANDLE_VALUE)
        nb_calls("filer", filer, 1);
    nb_calls("dir", dir, 1);
    if (dirw != INVALID_HANDLE_VALUE)
        nb_calls("dirw", dirw, 1);
    nb_calls("event", event, 0);
    if (conin != INVALID_HANDLE_VALUE)
        nb_calls("conin", conin, 1);
    if (conout != INVALID_HANDLE_VALUE)
        nb_calls("conout", conout, 1);
    nb_calls("thread", GetCurrentThread(), 1);
    nb_cancel("invalid", INVALID_HANDLE_VALUE);
    nb_cancel("null", NULL);
    nb_cancel("closed", closed);
    nb_cancel("file", file);
    if (filer != INVALID_HANDLE_VALUE)
        nb_cancel("filer", filer);
    nb_cancel("dir", dir);
    nb_cancel("event", event);
    if (conin != INVALID_HANDLE_VALUE)
        nb_cancel("conin", conin);
    nb_cancel("thread", GetCurrentThread());
    printf("nb-done\n");
}

int main(int argc, char **argv)
{
    DuplicateHandle(GetCurrentProcess(), GetCurrentThread(), GetCurrentProcess(), &g_main, 0, FALSE, DUPLICATE_SAME_ACCESS);
    g_arm = CreateEventA(NULL, FALSE, FALSE, NULL);
    g_disarm = CreateEventA(NULL, FALSE, FALSE, NULL);
    CloseHandle(CreateThread(NULL, 0, watchdog, NULL, 0, NULL));
    setvbuf(stdout, NULL, _IONBF, 0);
    /* (`pipe1518 x1579`: that round alone.) */
    if (argc > 4 && !strcmp(argv[1], "xcon"))
        return x_console_child(atoi(argv[2]), atoi(argv[3]), argv[4]);
    if (argc > 1 && !strcmp(argv[1], "x1579")) {
        printf("ptr=%u\n", (unsigned)sizeof(void *));
        round1579();
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "n1838")) {
        printf("ptr=%u\n", (unsigned)sizeof(void *));
        round1838();
        return 0;
    }
    /* (`pipe1518 x1851`: the calls given no pipe, #1851.) */
    if (argc > 1 && !strcmp(argv[1], "x1851")) {
        printf("ptr=%u\n", (unsigned)sizeof(void *));
        round1851();
        return 0;
    }
    sync_messages();
    byte_pipes();
    anonymous();
    closing();
    big_writes();
    overlapped();
    transactions();
    round2();
    round1542();
    round1571();
    round1577();
    round1604();
    round1579();
    printf("end\n");
    return 0;
}
