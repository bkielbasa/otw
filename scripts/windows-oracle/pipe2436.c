/* pipe2436.c: what a write to a named pipe does when it is larger than
 * the room in its reader's buffer, with and without a read waiting for it
 * (#2436): pipes whose buffer sizes are 0, 16 or one of each, byte and
 * message type, either end writing; overlapped and blocking reads and
 * writes in either order; PeekNamedPipe, GetNamedPipeInfo and
 * FILE_PIPE_LOCAL_INFORMATION meanwhile; PIPE_NOWAIT writes; an end
 * closing while the other waits; a write of no bytes behind one that
 * waits and GetOverlappedResultEx of a write that waits. Numbers only.
 *
 * cl /nologo /W3 /MT pipe2436.c
 * pipe2436.exe info|ov|blk|nowait|close|more
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    const char *kind;
    DWORD type, out, in;
    int s2c;
} Cfg;

static int serial;
static char pre[96];

static void begin(const Cfg *c, const char *what)
{
    sprintf(pre, "%s-%lux%lu-%s %s", c->kind, c->out, c->in, c->s2c ? "s2c" : "c2s", what);
}

static void say(const char *what, const char *format, ...)
{
    va_list args;
    printf("%s %s: ", pre, what);
    va_start(args, format);
    vprintf(format, args);
    va_end(args);
    printf("\n");
}

/* A connected pair: `r` the end that reads, `w` the one that writes. */
static void open_pair(const Cfg *c, DWORD rflags, DWORD wflags, HANDLE *r, HANDLE *w)
{
    char name[64];
    HANDLE s, cl;
    DWORD mode = c->type & PIPE_READMODE_MESSAGE;
    sprintf(name, "\\\\.\\pipe\\otw-2436-%lu-%d", GetCurrentProcessId(), ++serial);
    s = CreateNamedPipeA(name, PIPE_ACCESS_DUPLEX | (c->s2c ? wflags : rflags), c->type, 1, c->out, c->in, 0, NULL);
    cl = CreateFileA(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, c->s2c ? rflags : wflags, NULL);
    if (s == INVALID_HANDLE_VALUE || cl == INVALID_HANDLE_VALUE) {
        printf("%s no pair %lu\n", pre, GetLastError());
        exit(2);
    }
    if (mode)
        SetNamedPipeHandleState(cl, &mode, NULL, NULL);
    *r = c->s2c ? cl : s;
    *w = c->s2c ? s : cl;
}

/* An overlapped call. */
typedef struct {
    OVERLAPPED ov;
    HANDLE h;
    char buf[256];
} Op;

static Op *op_new(HANDLE h)
{
    Op *o = calloc(1, sizeof *o);
    o->h = h;
    o->ov.hEvent = CreateEventA(NULL, TRUE, FALSE, NULL);
    memset(o->buf, 'w', sizeof o->buf);
    return o;
}

static Op *rd(const char *what, HANDLE h, DWORD len)
{
    Op *o = op_new(h);
    DWORD n = 77;
    BOOL ret;
    SetLastError(0xdead);
    ret = ReadFile(h, o->buf, len, &n, &o->ov);
    say(what, "read %lu ret=%d gle=%lu n=%lu internal=0x%lx", len, ret, GetLastError(), n, (unsigned long)o->ov.Internal);
    return o;
}

static Op *wr(const char *what, HANDLE h, DWORD len)
{
    Op *o = op_new(h);
    DWORD n = 77;
    BOOL ret;
    SetLastError(0xdead);
    ret = WriteFile(h, o->buf, len, &n, &o->ov);
    say(what, "write %lu ret=%d gle=%lu n=%lu internal=0x%lx", len, ret, GetLastError(), n, (unsigned long)o->ov.Internal);
    return o;
}

static void look(const char *what, Op *o)
{
    DWORD n = 77, event = WaitForSingleObject(o->ov.hEvent, 0);
    BOOL ret;
    SetLastError(0xdead);
    ret = GetOverlappedResult(o->h, &o->ov, &n, FALSE);
    say(what, "event=%lu ret=%d gle=%lu n=%lu internal=0x%lx", event, ret, GetLastError(), n, (unsigned long)o->ov.Internal);
}

static DWORD peek(const char *what, HANDLE h)
{
    DWORD got = 77, avail = 77, left = 77;
    BOOL ret;
    SetLastError(0xdead);
    ret = PeekNamedPipe(h, NULL, 0, &got, &avail, &left);
    if (what)
        say(what, "peek ret=%d gle=%lu avail=%lu left=%lu", ret, GetLastError(), avail, left);
    return ret ? avail : 0;
}

typedef struct {
    ULONG type, configuration, most, instances, in_quota, readable, out_quota, write_quota, state, end;
} Local;

typedef LONG (WINAPI *Query)(HANDLE, void *, void *, ULONG, int);

static void local(const char *what, HANDLE h)
{
    static Query query;
    ULONG_PTR iosb[2] = { 0, 0 };
    Local l;
    LONG status;
    if (!query)
        query = (Query)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtQueryInformationFile");
    memset(&l, 0xAA, sizeof l);
    status = query(h, iosb, &l, sizeof l, 24);
    say(what, "local status=0x%lx in_quota=%lu readable=%lu out_quota=%lu write_quota=%lu state=%lu end=%lu", (unsigned long)status, l.in_quota, l.readable, l.out_quota, l.write_quota, l.state, l.end);
}

static void info(const char *what, HANDLE h)
{
    DWORD flags = 77, out = 77, in = 77, most = 77;
    BOOL ret;
    SetLastError(0xdead);
    ret = GetNamedPipeInfo(h, &flags, &out, &in, &most);
    say(what, "info ret=%d gle=%lu flags=%lu out=%lu in=%lu most=%lu", ret, GetLastError(), flags, out, in, most);
}

/* A blocking call on a thread of its own. */
typedef struct {
    HANDLE h, t;
    DWORD len, gle, n;
    BOOL write, ret;
    char buf[256];
} Blk;

static DWORD WINAPI blk_run(LPVOID arg)
{
    Blk *b = arg;
    b->n = 77;
    SetLastError(0xdead);
    b->ret = b->write ? WriteFile(b->h, b->buf, b->len, &b->n, NULL) : ReadFile(b->h, b->buf, b->len, &b->n, NULL);
    b->gle = GetLastError();
    return 0;
}

static Blk *blk(HANDLE h, DWORD len, BOOL write)
{
    Blk *b = calloc(1, sizeof *b);
    b->h = h;
    b->len = len;
    b->write = write;
    memset(b->buf, 'w', sizeof b->buf);
    b->t = CreateThread(NULL, 0, blk_run, b, 0, NULL);
    return b;
}

/* Whether it came back within `ms`, and with what. */
static BOOL over(const char *what, Blk *b, DWORD ms)
{
    if (WaitForSingleObject(b->t, ms) != WAIT_OBJECT_0) {
        say(what, "%s %lu over=0", b->write ? "write" : "read", b->len);
        return FALSE;
    }
    say(what, "%s %lu over=1 ret=%d gle=%lu n=%lu", b->write ? "write" : "read", b->len, b->ret, b->gle, b->n);
    return TRUE;
}

#define SHORT 300
#define LONG_MS 3000

/* Read all that waits for overlapped end `r`, the empty messages too;
 * the read that finds nothing is cancelled (and every other one of this
 * thread's on the end with it). */
static void drain(HANDLE r)
{
    int i;
    for (i = 0; i < 40; i++) {
        Op *o = op_new(r);
        DWORD n;
        if (ReadFile(r, o->buf, sizeof o->buf, &n, &o->ov))
            continue;
        if (GetLastError() == ERROR_MORE_DATA)
            continue;
        if (GetLastError() == ERROR_IO_PENDING) {
            CancelIo(r);
            GetOverlappedResult(r, &o->ov, &n, TRUE);
        }
        break;
    }
}

static void shut(HANDLE r, HANDLE w)
{
    CloseHandle(w);
    CloseHandle(r);
}

/* ---- info ---- */

static void s_info(const Cfg *c)
{
    HANDLE r, w;
    begin(c, "fresh");
    open_pair(c, FILE_FLAG_OVERLAPPED, FILE_FLAG_OVERLAPPED, &r, &w);
    info("reader", r);
    info("writer", w);
    local("reader", r);
    local("writer", w);
    shut(r, w);
}

/* ---- ov: overlapped reads and writes ---- */

/* A read of `want` waits; then a write of `len`. */
static void read_first(const Cfg *c, DWORD want, DWORD len)
{
    char what[32];
    HANDLE r, w;
    Op *a, *b;
    sprintf(what, "rf%lu-%lu", want, len);
    begin(c, what);
    open_pair(c, FILE_FLAG_OVERLAPPED, FILE_FLAG_OVERLAPPED, &r, &w);
    a = rd("a", r, want);
    b = wr("b", w, len);
    look("a", a);
    look("b", b);
    peek("after", r);
    local("reader", r);
    local("writer", w);
    rd("rest", r, 100);
    look("b-after", b);
    shut(r, w);
}

/* Two reads of 4 wait; then a write of 10. */
static void two_reads(const Cfg *c)
{
    HANDLE r, w;
    Op *a, *a2, *b;
    begin(c, "rr4-10");
    open_pair(c, FILE_FLAG_OVERLAPPED, FILE_FLAG_OVERLAPPED, &r, &w);
    a = rd("a", r, 4);
    a2 = rd("a2", r, 4);
    b = wr("b", w, 10);
    look("a", a);
    look("a2", a2);
    look("b", b);
    peek("after", r);
    rd("rest", r, 100);
    look("b-after", b);
    shut(r, w);
}

/* A write of `len`; then reads of `piece` until nothing is left. */
static void write_first(const Cfg *c, DWORD len, DWORD piece)
{
    char what[32];
    HANDLE r, w;
    Op *b;
    int i;
    sprintf(what, "wf%lu-%lu", len, piece);
    begin(c, what);
    open_pair(c, FILE_FLAG_OVERLAPPED, FILE_FLAG_OVERLAPPED, &r, &w);
    b = wr("b", w, len);
    peek("before", r);
    local("reader", r);
    local("writer", w);
    for (i = 0; i < 24 && peek(NULL, r) > 0; i++) {
        sprintf(what, "piece%d", i);
        rd(what, r, piece);
        look(what, b);
        peek(what, r);
    }
    local("reader-after", r);
    local("writer-after", w);
    shut(r, w);
}

/* Two writes; then a read of 4 and reads of 100. */
static void two_writes(const Cfg *c, DWORD first, DWORD second)
{
    char what[32];
    HANDLE r, w;
    Op *a, *b;
    int i;
    sprintf(what, "ww%lu-%lu", first, second);
    begin(c, what);
    open_pair(c, FILE_FLAG_OVERLAPPED, FILE_FLAG_OVERLAPPED, &r, &w);
    a = wr("a", w, first);
    b = wr("b", w, second);
    peek("before", r);
    local("writer", w);
    for (i = 0; i < 4 && peek(NULL, r) > 0; i++) {
        sprintf(what, "piece%d", i);
        rd(what, r, i ? 100 : 4);
        look("a", a);
        look("b", b);
        peek(what, r);
    }
    shut(r, w);
}

/* A write of no bytes, read after. */
static void zero(const Cfg *c)
{
    HANDLE r, w;
    Op *a, *b;
    begin(c, "zero");
    open_pair(c, FILE_FLAG_OVERLAPPED, FILE_FLAG_OVERLAPPED, &r, &w);
    b = wr("b", w, 0);
    peek("before", r);
    a = rd("a", r, 100);
    look("b", b);
    wr("one", w, 1);
    look("a", a);
    peek("after", r);
    shut(r, w);
}

static void s_ov(const Cfg *c)
{
    read_first(c, 100, 1);
    read_first(c, 4, 10);
    read_first(c, 100, 20);
    read_first(c, 16, 17);
    two_reads(c);
    write_first(c, 1, 100);
    write_first(c, 10, 4);
    write_first(c, 16, 100);
    write_first(c, 17, 1);
    write_first(c, 20, 4);
    two_writes(c, 10, 10);
    two_writes(c, 20, 1);
    zero(c);
}

/* ---- blk: blocking reads and writes ---- */

/* A blocking read waits (on a handle opened with `rflags`); then a
 * blocking write of `len`. */
static void blk_read_first(const Cfg *c, const char *what, DWORD rflags, DWORD wflags, DWORD len)
{
    HANDLE r, w;
    Blk *a, *b;
    begin(c, what);
    open_pair(c, rflags, wflags, &r, &w);
    a = blk(r, 100, FALSE);
    over("a", a, SHORT);
    b = blk(w, len, TRUE);
    over("b", b, LONG_MS);
    over("a-after", a, LONG_MS);
    peek("after", r);
    shut(r, w);
}

/* A blocking write of `len` waits; then reads of `piece`. */
static void blk_write_first(const Cfg *c, DWORD len, DWORD piece)
{
    char what[32];
    HANDLE r, w;
    Blk *b;
    BOOL done;
    int i;
    sprintf(what, "bwf%lu-%lu", len, piece);
    begin(c, what);
    open_pair(c, FILE_FLAG_OVERLAPPED, 0, &r, &w);
    b = blk(w, len, TRUE);
    done = over("b", b, SHORT);
    peek("before", r);
    local("reader", r);
    for (i = 0; i < 24 && peek(NULL, r) > 0; i++) {
        sprintf(what, "piece%d", i);
        rd(what, r, piece);
        if (!done)
            done = over(what, b, SHORT);
        peek(what, r);
    }
    if (!done) {
        drain(r);
        over("b-last", b, LONG_MS);
    }
    shut(r, w);
}

/* An overlapped read of `want` waits; then a blocking write of `len`. */
static void blk_write_to_read(const Cfg *c, DWORD want, DWORD len)
{
    char what[32];
    HANDLE r, w;
    Op *a;
    Blk *b;
    sprintf(what, "bwr%lu-%lu", want, len);
    begin(c, what);
    open_pair(c, FILE_FLAG_OVERLAPPED, 0, &r, &w);
    a = rd("a", r, want);
    b = blk(w, len, TRUE);
    if (!over("b", b, SHORT)) {
        look("a", a);
        peek("after", r);
        rd("rest", r, 100);
        over("b-after", b, LONG_MS);
    } else {
        look("a", a);
        peek("after", r);
    }
    shut(r, w);
}

static void s_blk(const Cfg *c)
{
    blk_read_first(c, "brf-sync", 0, 0, 1);
    blk_read_first(c, "brf-ovhandle", FILE_FLAG_OVERLAPPED, 0, 1);
    blk_read_first(c, "brf-both-ovhandle", FILE_FLAG_OVERLAPPED, FILE_FLAG_OVERLAPPED, 1);
    blk_read_first(c, "brf-sync20", 0, 0, 20);
    blk_write_first(c, 1, 100);
    blk_write_first(c, 10, 4);
    blk_write_first(c, 17, 1);
    blk_write_first(c, 20, 4);
    blk_write_to_read(c, 100, 1);
    blk_write_to_read(c, 100, 20);
    blk_write_to_read(c, 4, 10);
}

/* ---- nowait: the writer's end in PIPE_NOWAIT ---- */

static void now(const char *what, HANDLE w, DWORD len)
{
    char buf[64];
    DWORD n = 77;
    BOOL ret;
    memset(buf, 'w', sizeof buf);
    SetLastError(0xdead);
    ret = WriteFile(w, buf, len, &n, NULL);
    say(what, "write %lu ret=%d gle=%lu n=%lu", len, ret, GetLastError(), n);
}

static void s_nowait(const Cfg *c)
{
    HANDLE r, w;
    Op *a;
    DWORD mode = (c->type & PIPE_READMODE_MESSAGE) | PIPE_NOWAIT;
    begin(c, "nowait");
    open_pair(c, FILE_FLAG_OVERLAPPED, 0, &r, &w);
    say("set", "ret=%d", SetNamedPipeHandleState(w, &mode, NULL, NULL));
    now("empty-pipe-0", w, 0);
    drain(r);
    now("empty-pipe-1", w, 1);
    peek("after-1", r);
    drain(r);
    now("empty-pipe-16", w, 16);
    peek("after-16", r);
    drain(r);
    now("empty-pipe-20", w, 20);
    peek("after-20", r);
    drain(r);
    now("first-10", w, 10);
    now("second-10", w, 10);
    peek("after-10-10", r);
    now("third-0", w, 0);
    peek("after-0", r);
    drain(r);
    a = rd("a", r, 100);
    now("to-read-5", w, 5);
    look("a", a);
    peek("after-to-read-5", r);
    drain(r);
    a = rd("a4", r, 4);
    now("to-read4-10", w, 10);
    look("a4", a);
    peek("after-to-read4-10", r);
    drain(r);
    a = rd("a100", r, 100);
    now("to-read100-20", w, 20);
    look("a100", a);
    peek("after-to-read100-20", r);
    drain(r);
    a = rd("b4", r, 4);
    now("to-read4-30", w, 30);
    look("b4", a);
    peek("after-to-read4-30", r);
    drain(r);
    now("before-read-10", w, 10);
    a = rd("c4", r, 4);
    now("unread6-10", w, 10);
    now("unread6-11", w, 11);
    peek("after-unread6", r);
    shut(r, w);
}

/* ---- close: an end closing while the other waits ---- */

static void s_close(const Cfg *c)
{
    HANDLE r, w;
    Op *a, *b;
    Blk *t;

    begin(c, "close-reader-ov-write");
    open_pair(c, FILE_FLAG_OVERLAPPED, FILE_FLAG_OVERLAPPED, &r, &w);
    b = wr("b", w, 20);
    CloseHandle(r);
    look("b", b);
    wr("next", w, 1);
    CloseHandle(w);

    begin(c, "close-writer-ov-write");
    open_pair(c, FILE_FLAG_OVERLAPPED, FILE_FLAG_OVERLAPPED, &r, &w);
    b = wr("b", w, 20);
    CloseHandle(w);
    say("event", "%lu internal=0x%lx", WaitForSingleObject(b->ov.hEvent, 0), (unsigned long)b->ov.Internal);
    peek("after", r);
    rd("first", r, 4);
    say("event-after", "%lu internal=0x%lx", WaitForSingleObject(b->ov.hEvent, 0), (unsigned long)b->ov.Internal);
    rd("second", r, 100);
    rd("third", r, 100);
    CloseHandle(r);

    begin(c, "close-writer-ov-read");
    open_pair(c, FILE_FLAG_OVERLAPPED, FILE_FLAG_OVERLAPPED, &r, &w);
    a = rd("a", r, 100);
    CloseHandle(w);
    look("a", a);
    rd("next", r, 100);
    CloseHandle(r);

    begin(c, "close-reader-blk-write");
    open_pair(c, FILE_FLAG_OVERLAPPED, 0, &r, &w);
    t = blk(w, 20, TRUE);
    over("b", t, SHORT);
    CloseHandle(r);
    over("b-after", t, LONG_MS);
    CloseHandle(w);

    begin(c, "close-writer-blk-read");
    open_pair(c, 0, FILE_FLAG_OVERLAPPED, &r, &w);
    t = blk(r, 100, FALSE);
    over("a", t, SHORT);
    CloseHandle(w);
    over("a-after", t, LONG_MS);
    CloseHandle(r);
}

/* ---- more: a write of no bytes behind one that waits, and
 * GetOverlappedResultEx of a write that waits ---- */

static void ex(const char *what, Op *o, DWORD ms, BOOL alertable)
{
    DWORD n = 77, began = GetTickCount(), took;
    BOOL ret;
    SetLastError(0xdead);
    ret = GetOverlappedResultEx(o->h, &o->ov, &n, ms, alertable);
    took = GetTickCount() - began;
    say(what, "ex %lu %d ret=%d gle=%lu n=%lu waited=%d", ms, alertable, ret, GetLastError(), n, took + 5 >= ms && ms != 0);
}

static void s_more(const Cfg *c)
{
    HANDLE r, w;
    Op *a, *z;
    begin(c, "wz20-0");
    open_pair(c, FILE_FLAG_OVERLAPPED, FILE_FLAG_OVERLAPPED, &r, &w);
    a = wr("a", w, 20);
    z = wr("z", w, 0);
    look("z", z);
    peek("before", r);
    ex("a-0", a, 0, FALSE);
    ex("a-0-alertable", a, 0, TRUE);
    ex("a-50", a, 50, FALSE);
    ex("a-50-alertable", a, 50, TRUE);
    rd("first", r, 100);
    look("a", a);
    ex("a-done", a, 50, FALSE);
    peek("between", r);
    rd("second", r, 100);
    look("z-after", z);
    peek("after", r);
    shut(r, w);
}

static DWORD WINAPI watchdog(LPVOID arg)
{
    (void)arg;
    Sleep(240000);
    printf("stalled\n");
    ExitProcess(3);
}

int main(int argc, char **argv)
{
    static const DWORD sizes[4][2] = { { 0, 0 }, { 0, 16 }, { 16, 0 }, { 16, 16 } };
    const char *section = argc > 1 ? argv[1] : "";
    void (*run)(const Cfg *) = NULL;
    int kind, size, s2c, few = 0;
    setvbuf(stdout, NULL, _IONBF, 0);
    CreateThread(NULL, 0, watchdog, NULL, 0, NULL);
    if (!strcmp(section, "info"))
        run = s_info;
    else if (!strcmp(section, "ov"))
        run = s_ov;
    else if (!strcmp(section, "blk"))
        run = s_blk, few = 1;
    else if (!strcmp(section, "nowait"))
        run = s_nowait;
    else if (!strcmp(section, "close"))
        run = s_close, few = 1;
    else if (!strcmp(section, "more"))
        run = s_more, few = 1;
    if (!run) {
        printf("usage: pipe2436 info|ov|blk|nowait|close|more\n");
        return 1;
    }
    for (kind = 0; kind < 2; kind++) {
        for (size = 0; size < 4; size++) {
            for (s2c = 0; s2c < 2; s2c++) {
                Cfg c;
                /* (The slow sections: sizes 0x0 and 16x16 only, and the
                 * server writing only for 0x0.) */
                if (few && (size == 1 || size == 2 || (s2c && size != 0)))
                    continue;
                c.kind = kind ? "msg" : "byte";
                c.type = kind ? PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE : PIPE_TYPE_BYTE;
                c.out = sizes[size][0];
                c.in = sizes[size][1];
                c.s2c = s2c;
                run(&c);
            }
        }
    }
    printf("%s done\n", section);
    return 0;
}
