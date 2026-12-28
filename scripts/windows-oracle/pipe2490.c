/* pipe2490.c: a pipe handle as a wait object (#2490), FSCTL_PIPE_PEEK
 * through NtFsControlFile (#2491) and the flush of a pipe end (#2492).
 * Every scenario is a script of short steps; its line repeats each step
 * with what it answered, so that a replay runs the kept lines themselves.
 * The steps are in notes/pipe2490.md. Numbers only; no other process.
 *
 * cl /nologo /W3 /MT pipe2490.c
 * pipe2490.exe wait|peek|flush
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    ULONG_PTR status, info;
} Iosb;

typedef LONG (WINAPI *FsControl)(HANDLE, HANDLE, void *, void *, Iosb *, ULONG, void *, ULONG, void *, ULONG);
typedef LONG (WINAPI *Flush)(HANDLE, Iosb *);
typedef LONG (WINAPI *QueryFile)(HANDLE, Iosb *, void *, ULONG, int);
typedef LONG (WINAPI *QueryThread)(HANDLE, int, void *, ULONG, ULONG *);

static FsControl fs_control;
static Flush nt_flush;
static QueryFile query_file;
static QueryThread query_thread;

#define FSCTL_PEEK 0x0011400C

/* An overlapped call, or an NtFlushBuffersFile (its status block first). */
typedef struct {
    OVERLAPPED ov;
    HANDLE h, event;
    char buf[256];
} Op;

/* A blocking call on a thread of its own. */
typedef struct {
    HANDLE h, t;
    char call;
    DWORD len, gle, n;
    BOOL ret;
    Iosb iosb;
    char buf[256];
} Blk;

typedef struct {
    const char *cfg, *script;
    char end[2];
    HANDLE done;
    char out[4096];
    size_t used;
    /* The pipe: server, client, duplicate of the server. */
    int message, server_ov, client_ov, anon;
    DWORD size;
    char name[64];
    HANDLE s, c, d, port, file, event;
    Op *ops[16];
    int nops;
    Blk *blks[8];
    int nblks;
} Run;

static int serial;

static void put(Run *r, const char *format, ...)
{
    va_list args;
    va_start(args, format);
    r->used += vsprintf(r->out + r->used, format, args);
    va_end(args);
}

static HANDLE *slot(Run *r, char end)
{
    switch (end) {
    case 's': return &r->s;
    case 'c': return &r->c;
    case 'd': return &r->d;
    case 'f': return &r->file;
    case 'v': return &r->event;
    }
    return NULL;
}

static HANDLE handle(Run *r, char end)
{
    HANDLE *h = slot(r, end);
    return h ? *h : NULL;
}

static int io_pending(HANDLE t)
{
    ULONG pending = 0;
    /* ThreadIsIoPending */
    if (query_thread(t, 16, &pending, sizeof pending, NULL))
        return -1;
    return pending != 0;
}

static DWORD WINAPI blk_run(LPVOID arg)
{
    Blk *b = arg;
    b->n = 0;
    SetLastError(0);
    switch (b->call) {
    case 'r': b->ret = ReadFile(b->h, b->buf, b->len, &b->n, NULL); break;
    case 't': b->ret = WriteFile(b->h, b->buf, b->len, &b->n, NULL); break;
    case 'x': b->ret = ConnectNamedPipe(b->h, NULL); break;
    case 'f': b->ret = FlushFileBuffers(b->h); break;
    case 'n':
        b->iosb.status = b->iosb.info = 0x55;
        b->ret = nt_flush(b->h, &b->iosb);
        return 0;
    }
    b->gle = b->ret ? 0 : GetLastError();
    return 0;
}

/* The thread's call over (its answer), or in an I/O that stays. */
static void put_blk(Run *r, Blk *b, DWORD ms)
{
    DWORD start = GetTickCount();
    for (;;) {
        if (WaitForSingleObject(b->t, 0) == WAIT_OBJECT_0) {
            if (b->call == 'n')
                put(r, "%lx,%lx,%lx", (unsigned long)b->ret, (unsigned long)b->iosb.status, (unsigned long)b->iosb.info);
            else
                put(r, "%d,%lu,%lu", b->ret, b->gle, b->n);
            return;
        }
        if (ms == 0 && io_pending(b->t) == 1) {
            /* Pending, and still so a while later. */
            if (WaitForSingleObject(b->t, 150) != WAIT_OBJECT_0 && io_pending(b->t) == 1) {
                put(r, "io");
                return;
            }
        }
        if (GetTickCount() - start > (ms ? ms : 2000)) {
            put(r, "%s", ms ? "stuck" : "noio");
            return;
        }
        Sleep(1);
    }
}

static Op *op_new(Run *r, HANDLE h, char mode)
{
    Op *o = calloc(1, sizeof *o);
    o->h = h;
    memset(o->buf, 'w', sizeof o->buf);
    if (mode == 'e') {
        o->event = CreateEventA(NULL, TRUE, FALSE, NULL);
        o->ov.hEvent = o->event;
    }
    r->ops[r->nops++] = o;
    return o;
}

static void peek(Run *r, char end, DWORD size, HANDLE event, int null)
{
    unsigned char buf[256];
    ULONG f[4];
    Iosb iosb;
    LONG status;
    int i, data = 0;
    memset(buf, 0xAA, sizeof buf);
    iosb.status = iosb.info = 0x55;
    status = fs_control(handle(r, end), event, NULL, NULL, &iosb, FSCTL_PEEK, NULL, 0, null ? NULL : buf, size);
    memcpy(f, buf, sizeof f);
    for (i = 16; i < (int)sizeof buf; i++)
        if (buf[i] != 0xAA)
            data = i - 15;
    put(r, "%lx,%lx,%lx", (unsigned long)status, (unsigned long)iosb.status, (unsigned long)iosb.info);
    for (i = 0; i < 4; i++) {
        if (f[i] == 0xAAAAAAAA)
            put(r, ",-");
        else
            put(r, ",%lx", f[i]);
    }
    put(r, ",%d", data);
}

static void open_client(Run *r, DWORD access)
{
    DWORD mode = PIPE_READMODE_MESSAGE;
    r->c = CreateFileA(r->name, access, 0, NULL, OPEN_EXISTING, r->client_ov ? FILE_FLAG_OVERLAPPED : 0, NULL);
    if (r->c == INVALID_HANDLE_VALUE) {
        r->c = NULL;
        put(r, "0,%lu", GetLastError());
        return;
    }
    if (r->message)
        SetNamedPipeHandleState(r->c, &mode, NULL, NULL);
    put(r, "1");
}

static void step(Run *r, const char *t)
{
    char end = t[1], mode = 0;
    HANDLE h = handle(r, end);
    DWORD number = 0, n = 0, a = 0, b = 0, c = 0;
    const char *dot = strchr(t, '.');
    BOOL ret;
    Op *o;
    if (dot) {
        number = strtoul(dot + 1, NULL, 10);
        mode = t[strlen(t) - 1];
        if (mode == 'a')
            mode = (end == 'c' ? r->client_ov : r->server_ov) ? 'e' : 's';
    }
    put(r, " %s=", t);
    SetLastError(0);
    switch (t[0]) {
    case 'O':
        open_client(r, t[1] == 'r' ? GENERIC_READ | FILE_WRITE_ATTRIBUTES : t[1] == 'w' ? GENERIC_WRITE : GENERIC_READ | GENERIC_WRITE);
        break;
    case 'U':
        ret = DuplicateHandle(GetCurrentProcess(), r->s, GetCurrentProcess(), &r->d, 0, FALSE, DUPLICATE_SAME_ACCESS);
        put(r, "%d", ret);
        break;
    case 'w':
        put(r, "%lu", WaitForSingleObject(h, 0));
        break;
    case 'r':
    case 't': {
        char own[256];
        o = mode == 's' ? NULL : op_new(r, h, mode);
        memset(own, 'w', sizeof own);
        if (t[0] == 'r')
            ret = ReadFile(h, o ? o->buf : own, number, &n, o ? &o->ov : NULL);
        else
            ret = WriteFile(h, o ? o->buf : own, number, &n, o ? &o->ov : NULL);
        put(r, "%d,%lu,%lu", ret, ret ? 0 : GetLastError(), n);
        break;
    }
    case 'x':
        o = op_new(r, h, mode);
        ret = ConnectNamedPipe(h, &o->ov);
        put(r, "%d,%lu", ret, ret ? 0 : GetLastError());
        break;
    case 'N': {
        LONG status;
        o = op_new(r, h, 'n');
        o->ov.Internal = o->ov.InternalHigh = 0x55;
        status = nt_flush(h, (Iosb *)&o->ov);
        put(r, "%lx,%lx,%lx", (unsigned long)status, (unsigned long)o->ov.Internal, (unsigned long)o->ov.InternalHigh);
        break;
    }
    case 'b': {
        Blk *k = calloc(1, sizeof *k);
        const char *second = dot ? strchr(dot + 1, '.') : NULL;
        k->h = h;
        k->call = dot ? dot[1] : 'f';
        k->len = second ? strtoul(second + 1, NULL, 10) : 0;
        memset(k->buf, 'w', sizeof k->buf);
        k->t = CreateThread(NULL, 0, blk_run, k, 0, NULL);
        r->blks[r->nblks++] = k;
        put_blk(r, k, 0);
        break;
    }
    case 'j':
        put_blk(r, r->blks[t[1] - '0'], 4000);
        break;
    case 'k':
        put_blk(r, r->blks[t[1] - '0'], 0);
        break;
    case 'g':
        o = r->ops[t[1] - '0'];
        ret = GetOverlappedResult(o->h, &o->ov, &n, FALSE);
        put(r, "%d,%lu,%lu", ret, ret ? 0 : GetLastError(), n);
        break;
    case 'e':
        put(r, "%lu", WaitForSingleObject(r->ops[t[1] - '0']->event, 0));
        break;
    case 'i':
        o = r->ops[t[1] - '0'];
        put(r, "%lx,%lx", (unsigned long)o->ov.Internal, (unsigned long)o->ov.InternalHigh);
        break;
    case 'm':
        ret = PeekNamedPipe(h, NULL, 0, &a, &b, &c);
        put(r, "%d,%lu,%lu,%lu", ret, ret ? 0 : GetLastError(), b, c);
        break;
    case 'p':
        peek(r, end, number, NULL, 0);
        break;
    case 'B':
        peek(r, end, number, NULL, 1);
        break;
    case 'E': {
        HANDLE event = CreateEventA(NULL, TRUE, FALSE, NULL);
        peek(r, end, number, event, 0);
        put(r, ",%lu", WaitForSingleObject(event, 0));
        break;
    }
    case 'q':
        ret = GetNamedPipeInfo(h, &n, &a, &b, &c);
        put(r, "%d,%lu", ret, ret ? 0 : GetLastError());
        break;
    case 'h':
        ret = GetNamedPipeHandleStateA(h, &n, &a, NULL, NULL, NULL, 0);
        put(r, "%d,%lu", ret, ret ? 0 : GetLastError());
        break;
    case 'H':
        ret = SetNamedPipeHandleState(h, &number, NULL, NULL);
        put(r, "%d,%lu", ret, ret ? 0 : GetLastError());
        break;
    case 'l': {
        ULONG info[10];
        Iosb iosb;
        put(r, "%lx", (unsigned long)query_file(h, &iosb, info, sizeof info, 24));
        break;
    }
    case 'z':
        ret = CancelIo(h);
        put(r, "%d,%lu", ret, ret ? 0 : GetLastError());
        break;
    case 'Z':
        ret = CancelIoEx(h, NULL);
        put(r, "%d,%lu", ret, ret ? 0 : GetLastError());
        break;
    case 'Y':
        o = r->ops[t[1] - '0'];
        ret = CancelIoEx(o->h, &o->ov);
        put(r, "%d,%lu", ret, ret ? 0 : GetLastError());
        break;
    case 'y':
        ret = CancelSynchronousIo(r->blks[t[1] - '0']->t);
        put(r, "%d,%lu", ret, ret ? 0 : GetLastError());
        break;
    case 'C':
        ret = CloseHandle(h);
        *slot(r, end) = NULL;
        put(r, "%d", ret);
        break;
    case 'D':
        ret = DisconnectNamedPipe(r->s);
        put(r, "%d,%lu", ret, ret ? 0 : GetLastError());
        break;
    case 'P':
        r->port = CreateIoCompletionPort(h, NULL, 7, 1);
        put(r, "%d", r->port != NULL);
        break;
    case 'M':
        ret = SetFileCompletionNotificationModes(h, (UCHAR)number);
        put(r, "%d", ret);
        break;
    default:
        put(r, "?");
    }
}

static DWORD WINAPI run(LPVOID arg)
{
    Run *r = arg;
    char script[512], *t, *next;
    int i;
    const char *p = strchr(r->cfg, '/');
    r->message = r->cfg[0] == 'm';
    r->anon = r->cfg[0] == 'a';
    r->server_ov = p[1] == 'o';
    r->client_ov = p[3] == 'o';
    r->size = strtoul(p + 5, NULL, 10);
    sprintf(r->name, "\\\\.\\pipe\\otw-2490-%lu-%d", GetCurrentProcessId(), ++serial);
    r->event = CreateEventA(NULL, TRUE, FALSE, NULL);
    {
        char path[MAX_PATH];
        GetModuleFileNameA(NULL, path, sizeof path);
        r->file = CreateFileA(path, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    }
    if (r->anon)
        CreatePipe(&r->s, &r->c, NULL, r->size);
    else
        r->s = CreateNamedPipeA(r->name, PIPE_ACCESS_DUPLEX | (r->server_ov ? FILE_FLAG_OVERLAPPED : 0),
                                r->message ? PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE : 0, 1, r->size, r->size, 0, NULL);
    strcpy(script, r->script);
    /* `A` the end the scenario is about, `B` the other one. */
    for (i = 0; script[i]; i++) {
        if (i && script[i - 1] != ' ' && (script[i] == 'A' || script[i] == 'B'))
            script[i] = r->end[script[i] == 'B'];
    }
    for (t = script; t && *t; t = next) {
        next = strchr(t, ' ');
        if (next)
            *next++ = 0;
        step(r, t);
    }
    SetEvent(r->done);
    /* What still waits is let go before the handles are closed. */
    for (i = 0; i < r->nblks; i++) {
        while (WaitForSingleObject(r->blks[i]->t, 10) != WAIT_OBJECT_0)
            CancelSynchronousIo(r->blks[i]->t);
    }
    if (r->c)
        CloseHandle(r->c);
    if (r->d)
        CloseHandle(r->d);
    if (r->s)
        CloseHandle(r->s);
    return 0;
}

static void one(const char *section, const char *cfg, const char *script, char a)
{
    Run *r = calloc(1, sizeof *r);
    HANDLE t;
    r->cfg = cfg;
    r->script = script;
    r->end[0] = a;
    r->end[1] = a == 's' ? 'c' : 's';
    r->done = CreateEventA(NULL, TRUE, FALSE, NULL);
    t = CreateThread(NULL, 0, run, r, 0, NULL);
    if (WaitForSingleObject(r->done, 15000) != WAIT_OBJECT_0)
        printf("%s %s%s HANG\n", section, cfg, r->out);
    else {
        printf("%s %s%s\n", section, cfg, r->out);
        WaitForSingleObject(t, 5000);
    }
    fflush(stdout);
}

/* The script on each of the space-separated pipes; with an `A` in it, for
 * either end. */
static void each(const char *section, const char *cfgs, const char *script)
{
    char list[256], *t, *next;
    strcpy(list, cfgs);
    for (t = list; t && *t; t = next) {
        const char *at;
        int ends = 0;
        next = strchr(t, ' ');
        if (next)
            *next++ = 0;
        for (at = script; *at; at++)
            ends |= at != script && at[-1] != ' ' && *at == 'A';
        one(section, _strdup(t), script, 's');
        if (ends)
            one(section, _strdup(t), script, 'c');
    }
}

#define OV "byte/o/o/64"
#define OVS "byte/o/o/64 msg/o/o/64"
#define SY "byte/y/y/64"
#define SYS "byte/y/y/64 msg/y/y/64"
#define ALL "byte/o/o/64 msg/o/o/64 byte/y/y/64 msg/y/y/64"

static void s_wait(void)
{
    static const char *const ov[] = {
        "ws ws O ws wc ws wc",
        /* a connect */
        "xs.e ws e0 O ws e0 i0 g0 ws",
        "xs.n ws O ws i0 ws",
        "O xs.e ws e0",
        "O xs.n ws",
        "O ts.5.n ws xs.e ws ts.5.n ws xs.n ws",
        "xs.e zs ws e0 i0",
        "xs.n zs ws i0",
        "xs.e D ws e0 i0",
        "xs.n D ws i0",
        /* a read that waits */
        "O rA.5.e wA wB tB.5.e wB wA e0 i0 g0 wA",
        "O rA.5.n wA tB.5.n wB wA i0 wA",
        "O rA.5.e zA wA e0 i0",
        "O rA.5.n zA wA i0",
        "O rA.5.e Y0 wA i0",
        "O rA.5.n Y0 wA i0",
        "O rA.5.n CB wA i0 rA.5.n wA rA.5.e wA rA.5.n wA",
        "O rA.5.e CB wA e0 i0",
        "O rA.5.n D wA i0",
        "O rA.5.e D wA i0",
        /* done at once */
        "O tA.5.n wA rB.5.n wB tA.5.e wA rB.5.e wB tA.5.n wA tA.5.e wA",
        "O tA.0.e wA tA.0.n wA",
        "O tA.5.n wA CB tA.5.n wA tA.5.e wA",
        "O tA.5.e wA CB tA.5.n wA",
        /* the calls that only ask, from set and from reset */
        "O tA.5.n wA qA wA hA wA lA wA mA wA pA.64 wA HA.0 wA",
        "O tA.5.e wA qA wA",
        "O tA.5.e wA hA wA",
        "O tA.5.e wA lA wA",
        "O tA.5.e wA mA wA",
        "O tA.5.e wA pA.64 wA",
        "O tA.5.e wA EA.64 wA",
        "O tA.5.n wA EA.64 wA",
        "O tA.5.e wA HA.0 wA",
        "O rA.5.n wA qA wA",
        "O rA.5.n wA hA wA",
        "O rA.5.n wA lA wA",
        "O rA.5.n wA mA wA",
        "O rA.5.n wA HA.0 wA",
        "O rA.5.n wA pA.8 wA",
        "O wA pA.8 wA",
        "O tA.5.n wA pA.8 wA",
        /* two at once */
        "O rA.5.e wA tA.3.n wA tB.5.e wA",
        "O rA.5.n wA tA.3.e wA tB.5.e wA",
        "O rA.5.n rA.5.n wA tB.5.e wA tB.5.e wA",
        "O rA.5.n tA.3.n wA rA.5.n wA tB.5.e wA",
        /* disconnects */
        "D ws",
        "O D ws wc",
        "O ts.5.n D ws",
        "O ts.5.e ws D ws",
        /* a port */
        "O PA rA.5.n wA tB.5.n wA rA.5.e wA tB.5.n wA",
        "O PA MA.2 rA.5.n wA tB.5.n wA tA.5.n wA",
        "O PA MA.1 rA.5.n wA tB.5.n wA tA.5.n wA",
        "O MA.2 rA.5.n wA tB.5.n wA tA.5.n wA",
        /* a duplicate */
        "O U rs.5.n ws wd tc.5.n ws wd Cd ws",
        /* blocking calls of a handle made for overlapped ones */
        "bs.x ws O j0 ws",
        "O bs.x ws",
        "O bA.r.5 wA tB.5.e j0 wA",
        "O bA.r.5 wA y0 j0 wA",
        "O bA.r.5 wA CB j0 wA",
        "O tA.5.e bA.t.5 wA",
        "O NA wA",
        "O bA.f wA",
        "O tA.5.e wA bA.f wA rB.5.e j0 wA",
        "O tA.5.n wA bA.n wA rB.5.e j0 wA",
        /* a read too short for its message */
        "O tA.5.n rB.2.n wB rB.9.e wB",
        "O tA.5.n rB.2.e wB rB.9.n wB",
        "O rB.2.n tA.5.n wB",
        /* what a port changes, and a mode refused */
        "O PA pA.64 wA",
        "O PA mA wA",
        "O PA qA wA",
        "O PA HA.0 wA",
        "O HA.8 wA",
    };
    static const char *const sync[] = {
        "ws ws O ws wc ws wc",
        "bs.x ws O j0 ws ws",
        "bs.x ws y0 j0 ws",
        "bs.x ws Zs j0 ws",
        "O bs.x ws",
        "O bA.r.5 wA wB tB.5.s wB j0 wA",
        "O bA.r.5 wA y0 j0 wA",
        "O bA.r.5 wA ZA j0 wA",
        "O bA.r.5 wA CB j0 wA rA.5.s wA tA.5.s wA",
        "O bc.r.5 wc D j0 wc ws",
        "O tA.5.s wA rB.5.s wB",
        "O tA.5.s wA qA wA hA wA lA wA mA wA pA.64 wA pA.8 wA HA.0 wA",
        "O qA wA hA wA lA wA mA wA pA.64 wA pA.8 wA HA.0 wA",
        "O pA.8 wA",
        "O tA.5.s bA.f wA rB.5.s j0 wA",
        "O tA.5.s bA.f wA y0 j0 wA",
        "O bA.f wA",
        "O D ws wc",
        "D ws",
        "O CB wA rA.5.s wA",
        "O U bs.r.5 ws wd tc.5.s j0 ws wd",
        "O tB.5.s rA.5.e wA e0 tB.5.s rA.5.n wA",
        "O tA.5.e wA e0 tA.5.n wA",
        "O tA.5.s rB.2.s wB rB.9.s wB",
        "O HA.8 wA",
        "O tA.5.s bA.n wA rB.5.s j0 wA",
    };
    int i;
    for (i = 0; i < (int)(sizeof ov / sizeof *ov); i++)
        each("wait", OVS, ov[i]);
    for (i = 0; i < (int)(sizeof sync / sizeof *sync); i++)
        each("wait", SYS, sync[i]);
    each("wait", "byte/o/o/4 msg/o/o/4", "O tA.9.e wA rB.9.e wA e0");
    each("wait", "byte/o/o/4 msg/o/o/4", "O tA.9.n wA rB.9.e wA");
    each("wait", "byte/o/o/4 msg/o/o/4", "O tA.9.n wA zA wA i0");
    /* (CancelSynchronousIo of a call that waits on an overlapped handle.) */
    each("wait", "byte/o/o/4 msg/o/o/4", "O bA.t.9 wA y0 rB.9.e j0 wA");
    each("wait", OVS, "bs.x y0 O j0 ws");
    each("wait", OVS, "bs.x Zs j0 ws");
    each("wait", OVS, "O bA.r.5 ZA j0 wA");
    each("wait", "byte/y/y/4 msg/y/y/4", "O bA.t.9 wA rB.9.s j0 wA");
    each("wait", "byte/y/y/4 msg/y/y/4", "O bA.t.9 wA y0 j0 wA");
    each("wait", "byte/y/y/4 msg/y/y/4", "O bA.t.9 wA CB j0 wA");
    each("wait", "anon/y/y/64", "ws wc bs.r.5 ws wc tc.5.s wc j0 ws wc");
    each("wait", "anon/y/y/64", "bs.r.5 ws y0 j0 ws");
    each("wait", "anon/y/y/64", "bs.r.5 ws Cc j0 ws");
    each("wait", "anon/y/y/4", "bc.t.9 wc rs.9.s j0 wc");
}

static void s_peek(void)
{
    static const char *const any[] = {
        "ps.64 ps.16 ps.15 ps.8 ps.0 Bs.64 ms",
        "O ps.64 ps.17 ps.16 ps.15 ps.8 ps.1 ps.0 pc.64 pc.16 pc.15 pc.0",
        "O tA.5.a pB.0 pB.1 pB.15 pB.16 pB.17 pB.19 pB.20 pB.21 pB.22 pB.64 mB pA.64",
        "O tA.5.a tA.7.a pB.16 pB.19 pB.21 pB.24 pB.28 pB.64 mB rB.3.a pB.16 pB.17 pB.64 mB rB.2.a pB.64 pB.20 mB rB.9.a pB.64 mB",
        "O tA.0.a pB.64 pB.16 pB.8 mB tA.3.a pB.64 pB.17 pB.16 mB",
        "O tA.3.a tA.0.a tA.4.a pB.64 pB.16 mB rB.3.a pB.64 mB",
        "O HB.0 tA.5.a tA.7.a pB.64 pB.18 pB.21 pB.16 mB rB.3.a pB.64 mB",
        "O HB.1 pB.64 pB.16 tA.5.a pB.64 pB.17",
        "O tA.5.a CA pB.64 pB.17 pB.16 pB.8 mB rB.9.a pB.64 pB.16 pB.8 pB.0 mB",
        "O CB pA.64 pA.8 mA",
        "O tA.5.a CB pA.64 mA",
        "O tB.5.a tA.3.a D ps.64 ps.16 ps.8 ps.0 pc.64 pc.8 pc.0 ms mc",
        "D ps.64 ps.8 ms",
        "O Cc D ps.64 ms",
        "Or pc.64 pc.16 pc.8 mc ts.5.a pc.64",
        "Ow pc.64 pc.8 mc",
        "O tA.5.a EB.64 EB.18 EB.8",
        "O tA.5.a BB.64 BB.0",
    };
    int i;
    for (i = 0; i < (int)(sizeof any / sizeof *any); i++)
        each("peek", ALL, any[i]);
    each("peek", OVS, "xs.e ps.64 ps.8 e0");
    each("peek", OVS, "O rA.5.e pA.64 pA.16 tB.9.e pA.64 pA.17 mA");
    each("peek", "byte/o/o/4 msg/o/o/4", "O tA.9.e pB.64 pB.16 tA.2.e pB.64 rB.3.e pB.64 mB");
    each("peek", "anon/y/y/64", "ps.64 pc.64 pc.8 mc tc.5.s ps.64 ps.18 Cc ps.64 rs.9.s ps.64 ms");
    each("peek", "anon/y/y/64", "Cs pc.64 mc");
    each("peek", SY, "pn.64 pf.64 pv.64 pf.8 pn.8 pv.8");
}

static void s_flush(void)
{
    static const char *const any[] = {
        "O bA.f NA",
        "O tA.5.a bA.f mB rB.2.a k0 rB.3.a j0 mB",
        "O tA.5.a NB",
        "O tA.5.a tA.3.a bA.f rB.5.a k0 rB.3.a j0",
        "O tB.5.a bA.f NA",
        "O tA.5.a bA.f CB j0 bA.f",
        "O tA.5.a CB bA.f NA",
        "O CB bA.f NA",
        "O D bs.f bc.f Ns Nc",
        "O Cc D bs.f",
        "D bs.f Ns",
        "bs.f Ns",
        "O tc.5.a bc.f D j0",
        "O tA.5.a bA.f y0 j0 mB bA.f y1 j1",
        "O tA.5.a bA.f ZA j0 mB",
        "O HA.1 tA.5.a bA.f rB.9.a j0",
        "O tA.0.a bA.f mB",
        "O tA.5.a bA.n rB.2.a k0 rB.3.a j0",
        "O tA.5.a bA.n y0 j0",
        "O tA.5.a bA.n ZA j0",
        "O tA.5.a bA.n CB j0",
        "O tc.5.a bc.n D j0",
        "O CB bA.n",
        "Or bc.f Nc",
        "Ow bc.f Nc ts.5.a bs.f y1 j1",
        "Ow tc.5.a bc.f rs.5.a j0",
    };
    static const char *const ov[] = {
        "xs.e bs.f Ns",
        "O tA.5.e bA.f tA.3.e rB.5.e k0 rB.3.e j0",
        "O rB.9.e tA.5.e bA.f",
        "O rA.9.e bA.f NA",
        "O tA.5.e bA.f rB.9.e j0",
        "O ts.5.e bs.f D j0",
        "O ts.5.e bs.n D j0",
        "O tA.5.e bA.f bA.f tA.3.e rB.5.e k0 k1 rB.3.e",
        "O tA.5.e bA.f tA.3.e bA.f rB.5.e k0 k1 rB.3.e j1",
        "O tA.5.e bA.f zA k0 rB.5.e j0",
        "O HB.0 tA.0.e bA.f rB.9.e j0",
        "O HB.0 tA.0.e tA.3.e bA.f rB.3.e j0",
        "O rB.9.e tA.0.e bA.f",
    };
    int i;
    for (i = 0; i < (int)(sizeof any / sizeof *any); i++)
        each("flush", ALL, any[i]);
    for (i = 0; i < (int)(sizeof ov / sizeof *ov); i++)
        each("flush", OVS, ov[i]);
    /* (A byte pipe's read after an empty write would wait for good.) */
    each("flush", "msg/o/o/64 msg/y/y/64", "O tA.0.a bA.f rB.9.a j0");
    each("flush", "msg/o/o/64 msg/y/y/64", "O tA.3.a tA.0.a bA.f rB.3.a k0 rB.9.a j0");
    each("flush", "byte/o/o/4 msg/o/o/4", "O tA.9.e bA.f rB.5.e k0 g0 rB.4.e j0 g0");
    each("flush", "byte/o/o/4 msg/o/o/4", "O tA.9.e bA.f Y0 j0 mB");
    each("flush", "anon/y/y/64", "bc.f Nc tc.5.s bc.f rs.2.s k1 rs.3.s j1 bs.f Ns");
    each("flush", "anon/y/y/64", "tc.5.s bc.f Cs j0 bc.f Nc");
    each("flush", SY, "Nn Nf Nv");
}

int main(int argc, char **argv)
{
    HMODULE ntdll = GetModuleHandleA("ntdll.dll");
    fs_control = (FsControl)GetProcAddress(ntdll, "NtFsControlFile");
    nt_flush = (Flush)GetProcAddress(ntdll, "NtFlushBuffersFile");
    query_file = (QueryFile)GetProcAddress(ntdll, "NtQueryInformationFile");
    query_thread = (QueryThread)GetProcAddress(ntdll, "NtQueryInformationThread");
    if (argc < 2)
        return 1;
    if (!strcmp(argv[1], "wait"))
        s_wait();
    else if (!strcmp(argv[1], "peek"))
        s_peek();
    else if (!strcmp(argv[1], "flush"))
        s_flush();
    /* (Threads still in a call end with the process.) */
    ExitProcess(0);
}
