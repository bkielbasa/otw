/* pipe2495.c: reads of a pipe with several writes of different sizes
 * waiting, whose bytes each read has, the completion packets, the access
 * each end was granted and the error codes (#2495). As pipe2490.c, every
 * scenario is a script of short steps and its line repeats each step with
 * its answer, so that a replay runs the kept lines themselves; most
 * scripts here are made by a generator with a fixed seed.
 * The steps are in notes/pipe2495.md. Numbers only; no other process.
 *
 * cl /nologo /W3 /MT pipe2495.c
 * pipe2495.exe rw|big|port|nowait|blk|acc|err|anon
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef LONG (WINAPI *QueryObject)(HANDLE, int, void *, ULONG, ULONG *);
typedef LONG (WINAPI *QueryThread)(HANDLE, int, void *, ULONG, ULONG *);
static QueryObject query_object;
static QueryThread query_thread;

#define BUF 32768
#define PRESET 57005
#define MAXOPS 10

typedef struct {
    OVERLAPPED ov;
    HANDLE h, event;
    int read;
    char buf[BUF];
} Op;

typedef struct {
    HANDLE h, t;
    char call;
    DWORD len, gle, n;
    BOOL ret;
    char buf[BUF];
} Blk;

typedef struct {
    const char *cfg, *script;
    HANDLE done;
    char out[8192];
    size_t used;
    int message, message_read, server_ov, client_ov, anon, writes;
    char name[64];
    HANDLE s, c, d, port;
    Op *ops[MAXOPS + 2];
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
    }
    return NULL;
}

/* What was read: each letter and how many times running. */
static void put_bytes(Run *r, const char *buf, DWORD n)
{
    DWORD i = 0;
    put(r, ",");
    while (i < n) {
        DWORD from = i;
        while (i < n && buf[i] == buf[from])
            i++;
        put(r, "%c%lu", buf[from], i - from);
    }
}

static int io_pending(HANDLE t)
{
    ULONG pending = 0;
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
    }
    b->gle = b->ret ? 0 : GetLastError();
    return 0;
}

static void put_blk(Run *r, Blk *b)
{
    DWORD start = GetTickCount();
    for (;;) {
        if (WaitForSingleObject(b->t, 0) == WAIT_OBJECT_0) {
            put(r, "%d,%lu,%lu", b->ret, b->gle, b->n);
            return;
        }
        if (io_pending(b->t) == 1 && WaitForSingleObject(b->t, 100) != WAIT_OBJECT_0 && io_pending(b->t) == 1) {
            put(r, "io");
            return;
        }
        if (GetTickCount() - start > 2000) {
            put(r, "noio");
            return;
        }
        Sleep(1);
    }
}

static Op *op_new(Run *r, HANDLE h, char mode, int read)
{
    Op *o = calloc(1, sizeof *o);
    o->h = h;
    o->read = read;
    if (mode == 'e') {
        o->event = CreateEventA(NULL, TRUE, FALSE, NULL);
        o->ov.hEvent = o->event;
    }
    r->ops[r->nops++] = o;
    return o;
}

static void step(Run *r, const char *t)
{
    char end = t[1], mode = t[strlen(t) - 1];
    HANDLE *at = slot(r, end), h = at ? *at : NULL;
    DWORD number = 0, second = 0, n = 77, a = 77, b = 77;
    const char *dot = strchr(t, '.');
    BOOL ret;
    Op *o;
    if (dot) {
        number = strtoul(dot + 1, NULL, t[0] == 'V' || t[0] == 'W' ? 16 : 10);
        dot = strchr(dot + 1, '.');
        if (dot)
            second = strtoul(dot + 1, NULL, 10);
    }
    put(r, " %s=", t);
    SetLastError(PRESET);
    switch (t[0]) {
    case 'V': {
        DWORD set = PIPE_READMODE_MESSAGE;
        r->c = CreateFileA(r->name, number, 0, NULL, OPEN_EXISTING, r->client_ov ? FILE_FLAG_OVERLAPPED : 0, NULL);
        if (r->c == INVALID_HANDLE_VALUE) {
            r->c = NULL;
            put(r, "0,%lu", GetLastError());
            return;
        }
        if (r->message_read)
            SetNamedPipeHandleState(r->c, &set, NULL, NULL);
        put(r, "1");
        break;
    }
    case 'A': {
        ULONG info[14];
        LONG status = query_object(h, 0, info, sizeof info, NULL);
        put(r, "%lx,%lx", (unsigned long)status, status ? 0 : info[1]);
        break;
    }
    case 'R':
    case 'T': {
        static char own[BUF];
        char *buf = own;
        o = NULL;
        if (mode != 's') {
            o = op_new(r, h, mode, t[0] == 'R');
            buf = o->buf;
        }
        if (t[0] == 'T')
            memset(buf, 'a' + r->writes++ % 26, BUF);
        /* (Again: op_new's CreateEvent sets it to 0.) */
        SetLastError(PRESET);
        if (t[0] == 'R')
            ret = ReadFile(h, buf, number, &n, o ? &o->ov : NULL);
        else
            ret = WriteFile(h, buf, number, &n, o ? &o->ov : NULL);
        a = GetLastError();
        put(r, "%d,%lu,%lu", ret, a, n);
        if (t[0] == 'R' && (ret || (a == ERROR_MORE_DATA && !o)))
            put_bytes(r, buf, n);
        break;
    }
    case 'X':
        o = op_new(r, h, 'e', 1);
        {
            char in[256];
            memset(in, 'a' + r->writes++ % 26, sizeof in);
            SetLastError(PRESET);
            ret = TransactNamedPipe(h, in, number, o->buf, second, &n, &o->ov);
        }
        put(r, "%d,%lu", ret, GetLastError());
        break;
    case 'G':
        o = r->ops[t[1] - '0'];
        ret = GetOverlappedResult(o->h, &o->ov, &n, FALSE);
        a = GetLastError();
        put(r, "%d,%lu,%lu", ret, a, n);
        if (o->read && (ret || a == ERROR_MORE_DATA))
            put_bytes(r, o->buf, n);
        break;
    case 'i':
        o = r->ops[t[1] - '0'];
        put(r, "%lx,%lx", (unsigned long)o->ov.Internal, (unsigned long)o->ov.InternalHigh);
        break;
    case 'e':
        put(r, "%lu", WaitForSingleObject(r->ops[t[1] - '0']->event, 0));
        break;
    case 'L': {
        static char own[BUF];
        ret = PeekNamedPipe(h, number ? own : NULL, number, &n, &a, &b);
        put(r, "%d,%lu", ret, GetLastError());
        if (ret) {
            put(r, ",%lu,%lu,%lu", n, a, b);
            put_bytes(r, own, n);
        }
        break;
    }
    case 'Q':
        if (!r->port)
            r->port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 1);
        put(r, "%d", CreateIoCompletionPort(h, r->port, end, 0) != NULL);
        break;
    case 'K': {
        ULONG_PTR key = 77;
        OVERLAPPED *ov = NULL;
        int i, index = -1;
        ret = GetQueuedCompletionStatus(r->port, &n, &key, &ov, 0);
        a = GetLastError();
        for (i = 0; i < r->nops; i++)
            if (ov == &r->ops[i]->ov)
                index = i;
        put(r, "%d,%lu", ret, a);
        if (ov)
            put(r, ",%lu,%c,%d", n, (char)key, index);
        break;
    }
    case 'S':
        ret = SetNamedPipeHandleState(h, &number, NULL, NULL);
        put(r, "%d,%lu", ret, GetLastError());
        break;
    case 'J': {
        /* 1 state, 2 instances, 4 count, 8 timeout, 16 user. */
        DWORD count = 77, timeout = 77;
        char user[256] = "";
        ret = GetNamedPipeHandleStateA(h, number & 1 ? &n : NULL, number & 2 ? &a : NULL, number & 4 ? &count : NULL,
                                       number & 8 ? &timeout : NULL, number & 16 ? user : NULL, number & 16 ? sizeof user : 0);
        put(r, "%d,%lu,%lu,%lu,%lu,%lu,%d", ret, GetLastError(), n, a, count, timeout, user[0] != 0);
        break;
    }
    case 'q':
        SetLastError(0);
        ret = GetNamedPipeInfo(h, &n, &a, &b, NULL);
        put(r, "%d,%lu", ret, ret ? 0 : GetLastError());
        break;
    case 'F':
        ret = FlushFileBuffers(h);
        put(r, "%d,%lu", ret, GetLastError());
        break;
    case 'I':
        o = mode == 's' ? NULL : op_new(r, h, mode, 0);
        SetLastError(PRESET);
        ret = ConnectNamedPipe(h, o ? &o->ov : NULL);
        put(r, "%d,%lu", ret, GetLastError());
        break;
    case 'o':
        ret = WaitNamedPipeA(r->name, 1);
        put(r, "%d,%lu", ret, GetLastError());
        break;
    case 'U':
        ret = DuplicateHandle(GetCurrentProcess(), r->s, GetCurrentProcess(), &r->d, 0, FALSE, DUPLICATE_SAME_ACCESS);
        put(r, "%d", ret);
        break;
    case 'W':
        ret = DuplicateHandle(GetCurrentProcess(), r->s, GetCurrentProcess(), &r->d, number, FALSE, 0);
        put(r, "%d", ret);
        break;
    case 'M':
        put(r, "%d", SetFileCompletionNotificationModes(h, (UCHAR)number));
        break;
    case 'Y':
        o = r->ops[t[1] - '0'];
        SetLastError(0);
        ret = CancelIoEx(o->h, &o->ov);
        put(r, "%d,%lu", ret, ret ? 0 : GetLastError());
        break;
    case 'z':
        SetLastError(0);
        ret = CancelIo(h);
        put(r, "%d,%lu", ret, ret ? 0 : GetLastError());
        break;
    case 'C':
        *at = NULL;
        put(r, "%d", CloseHandle(h));
        break;
    case 'D':
        SetLastError(0);
        ret = DisconnectNamedPipe(r->s);
        put(r, "%d,%lu", ret, ret ? 0 : GetLastError());
        break;
    case 'b': {
        Blk *k = calloc(1, sizeof *k);
        k->h = h;
        k->call = t[3];
        k->len = second;
        memset(k->buf, 'w', sizeof k->buf);
        k->t = CreateThread(NULL, 0, blk_run, k, 0, NULL);
        r->blks[r->nblks++] = k;
        put_blk(r, k);
        break;
    }
    case 'k':
        put_blk(r, r->blks[t[1] - '0']);
        break;
    default:
        put(r, "?");
    }
}

/* KIND/SERVER/CLIENT/OUTxIN/MODE: KIND byte, msg (read as messages at both
 * ends), msb (messages, read as bytes) or anon; MODE the server's open
 * mode's digit. */
static DWORD WINAPI run(LPVOID arg)
{
    Run *r = arg;
    char script[1024], *t, *next;
    int i;
    DWORD out, in, open = PIPE_ACCESS_DUPLEX;
    const char *p = strchr(r->cfg, '/');
    r->message = r->cfg[0] == 'm';
    r->message_read = r->message && r->cfg[2] == 'g';
    r->anon = r->cfg[0] == 'a';
    r->server_ov = p[1] == 'o';
    r->client_ov = p[3] == 'o';
    sscanf(p + 5, "%lux%lu/%lu", &out, &in, &open);
    sprintf(r->name, "\\\\.\\pipe\\otw-2495-%lu-%d", GetCurrentProcessId(), ++serial);
    if (r->anon)
        CreatePipe(&r->s, &r->c, NULL, out);
    else
        r->s = CreateNamedPipeA(r->name, open | (r->server_ov ? FILE_FLAG_OVERLAPPED : 0),
                                (r->message ? PIPE_TYPE_MESSAGE : 0) | (r->message_read ? PIPE_READMODE_MESSAGE : 0), 1, out, in, 0, NULL);
    strcpy(script, r->script);
    for (t = script; t && *t; t = next) {
        next = strchr(t, ' ');
        if (next)
            *next++ = 0;
        step(r, t);
    }
    SetEvent(r->done);
    for (i = 0; i < r->nblks; i++) {
        while (WaitForSingleObject(r->blks[i]->t, 10) != WAIT_OBJECT_0) {
            CancelSynchronousIo(r->blks[i]->t);
            CancelIoEx(r->blks[i]->h, NULL);
        }
    }
    if (r->c)
        CloseHandle(r->c);
    if (r->d)
        CloseHandle(r->d);
    if (r->s)
        CloseHandle(r->s);
    return 0;
}

static void one(const char *section, const char *cfg, const char *script)
{
    Run *r = calloc(1, sizeof *r);
    HANDLE t;
    r->cfg = cfg;
    r->script = script;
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

/* The script on each of the space-separated pipes. */
static void each(const char *section, const char *cfgs, const char *script)
{
    char list[512], *t, *next;
    strcpy(list, cfgs);
    for (t = list; t && *t; t = next) {
        next = strchr(t, ' ');
        if (next)
            *next++ = 0;
        one(section, _strdup(t), script);
    }
}

/* The generator. */
static unsigned seed;

static unsigned rnd(unsigned below)
{
    seed = seed * 1103515245u + 12345u;
    return (seed >> 16) % below;
}

typedef struct {
    char text[1024];
    int ops, open[2], port, scale;
} Script;

static void add(Script *s, const char *format, ...)
{
    va_list args;
    size_t used = strlen(s->text);
    if (used)
        s->text[used++] = ' ';
    va_start(args, format);
    vsprintf(s->text + used, format, args);
    va_end(args);
}

/* A read or a write of end `side`, overlapped. */
static void add_io(Script *s, int side, int write, char mode)
{
    static const int sizes[] = {0, 10, 10, 20, 30, 40, 50, 60, 70, 100};
    add(s, "%c%c.%d.%c", write ? 'T' : 'R', "sc"[side], sizes[rnd(10)] * s->scale, mode);
    if (mode != 's')
        s->ops++;
}

static void random_rw(const char *section, int number, int scale)
{
    static const char *const kinds[] = {"byte", "byte", "msg", "msb"};
    static const int sizes[][2] = {{50, 60}, {50, 60}, {0, 0}, {16, 16}};
    int i, port = !strcmp(section, "port"), nowait = !strcmp(section, "nowait");
    for (i = 0; i < number; i++) {
        Script *s = calloc(1, sizeof *s);
        char cfg[64];
        int size, k, steps, from, modes = 0, duplicate = 0;
        seed = i * 7919u + (port ? 1000003u : nowait ? 2000003u : 17u);
        rnd(2);
        size = rnd(4);
        sprintf(cfg, "%s/o/o/%dx%d/3", kinds[rnd(4)], sizes[size][0] * scale, sizes[size][1] * scale);
        s->scale = scale;
        s->open[0] = s->open[1] = 1;
        add(s, "V.c0000000");
        if (port) {
            add(s, "Qs");
            if (rnd(2))
                add(s, "Qc");
            if (!rnd(5))
                add(s, "M%c.1", "sc"[rnd(2)]);
        }
        if (nowait)
            add(s, "S%c.%d", "sc"[rnd(2)], strncmp(cfg, "msg", 3) ? 1 : 3);
        from = rnd(2);
        steps = 5 + rnd(7);
        for (k = 0; k < steps && s->ops < MAXOPS; k++) {
            unsigned what = rnd(100);
            int side = rnd(4) ? from : 1 - from;
            char mode = port ? (rnd(5) ? 'n' : 'e') : 'e';
            if (what < 36) {
                if (s->open[side])
                    add_io(s, side, 1, mode);
            } else if (what < 66) {
                if (s->open[1 - side])
                    add_io(s, 1 - side, 0, mode);
            } else if (what < 74) {
                if (s->open[1 - side])
                    add(s, "L%c.%d", "sc"[1 - side], rnd(4) * 25 * scale);
            } else if (what < 82) {
                if (s->ops)
                    add(s, "Y%d", rnd(s->ops));
            } else if (what < 88) {
                if (port)
                    add(s, "K");
                else if (s->ops)
                    add(s, "G%d", rnd(s->ops));
            } else if (what < 91) {
                if (s->open[side])
                    add(s, "z%c", "sc"[side]);
            } else if (what < 94) {
                if (s->open[side] && !strncmp(cfg, "msg", 3) && scale == 1) {
                    add(s, "X%c.%d.%d.e", "sc"[side], 10 * rnd(4), 10 * (1 + rnd(5)));
                    s->ops++;
                }
            } else if (what < 96) {
                if (s->open[0] && !modes++)
                    add(s, "D");
            } else if (port && !duplicate && s->open[0]) {
                add(s, "U");
                duplicate = 1;
            } else if (s->open[side] && s->open[1 - side]) {
                add(s, "C%c", "sc"[side]);
                s->open[side] = 0;
            }
        }
        for (k = 0; k < 2; k++)
            if (s->open[k])
                add(s, "L%c.%d", "sc"[k], 200 * scale);
        /* (An operation whose handle was closed: its status.) */
        for (k = 0; k < s->ops; k++)
            add(s, s->open[0] && s->open[1] ? "G%d" : "i%d", k);
        if (port)
            for (k = 0; k <= s->ops; k++)
                add(s, "K");
        one(section, _strdup(cfg), s->text);
    }
}

/* One blocking call on a thread of its own at one end, overlapped ones at
 * the other. */
static void random_blk(int number)
{
    static const char *const kinds[] = {"byte", "msg", "msb"};
    int i, k;
    for (i = 0; i < number; i++) {
        Script *s = calloc(1, sizeof *s);
        char cfg[64];
        int side, steps, gone = 0;
        char ends[2];
        seed = i * 104729u + 5u;
        rnd(2);
        side = rnd(2);
        ends[side] = rnd(2) ? 'y' : 'o';
        ends[1 - side] = 'o';
        sprintf(cfg, "%s/%c/%c/%s/3", kinds[rnd(3)], ends[0], ends[1], rnd(2) ? "50x60" : "16x16");
        s->scale = 1;
        add(s, "V.c0000000");
        for (k = rnd(3); k > 0; k--)
            add_io(s, 1 - side, rnd(2), 'e');
        switch (rnd(3)) {
        case 0: add(s, "b%c.r.%d", "sc"[side], 10 * (1 + rnd(5))); break;
        case 1: add(s, "b%c.t.%d", "sc"[side], 10 * (1 + rnd(10))); break;
        default: add(s, "b%c.f", "sc"[side]);
        }
        steps = 2 + rnd(4);
        for (k = 0; k < steps && !gone; k++) {
            if (!rnd(9)) {
                add(s, side ? "D" : "Cc");
                gone = 1;
            } else if (rnd(5)) {
                add_io(s, 1 - side, rnd(2), 'e');
            } else if (s->ops)
                add(s, "Y%d", rnd(s->ops));
            add(s, "k0");
        }
        if (!gone)
            add(s, "L%c.200", "sc"[1 - side]);
        for (k = 0; k < s->ops; k++)
            add(s, gone ? "i%d" : "G%d", k);
        one("blk", _strdup(cfg), s->text);
    }
}

/* Synchronous ends in PIPE_NOWAIT mode, and what only asks. */
static void random_err(int number)
{
    static const char *const kinds[] = {"byte", "msg", "msb"};
    int i, k;
    for (i = 0; i < number; i++) {
        Script *s = calloc(1, sizeof *s);
        char cfg[64];
        const char *kind;
        int steps, mode, waits[2] = {0, 0};
        seed = i * 611953u + 3u;
        rnd(2);
        kind = kinds[rnd(3)];
        mode = !strcmp(kind, "msg") ? 3 : 1;
        sprintf(cfg, "%s/y/y/50x60/3", kind);
        s->scale = 1;
        s->open[0] = 1;
        add(s, "Ss.%d", mode);
        steps = 6 + rnd(8);
        for (k = 0; k < steps; k++) {
            int side = rnd(2);
            unsigned what = rnd(100);
            if (what < 14 && !s->open[1]) {
                add(s, "V.c0000000 Sc.%d", mode);
                s->open[1] = 1;
                continue;
            }
            if (!s->open[side])
                continue;
            if (what < 40)
                add_io(s, side, rnd(2), 's');
            else if (what < 50)
                add(s, "L%c.%d", "sc"[side], 25 * rnd(3));
            else if (what < 62)
                add(s, "J%c.%d", "sc"[side], 1 << rnd(5));
            else if (what < 66)
                add(s, "S%c.%d", "sc"[side], mode | (rnd(2) ? 2 : 0));
            else if (what < 74)
                add(s, "I%c.s", "sc"[side]);
            else if (what < 78)
                add(s, "q%c", "sc"[side]);
            else if (what < 82)
                add(s, "o");
            else if (what < 90)
                add(s, "D");
            else if (what < 94 && s->open[1]) {
                add(s, "Cc");
                s->open[1] = 0;
            }
            (void)waits;
        }
        one("err", _strdup(cfg), s->text);
    }
}

static void s_acc(void)
{
    static const char *const kinds[] = {"byte", "msg"};
    static const char *const opens[] = {"c0000000", "80000000", "40000000", "0", "80", "80000100", "40000080", "1", "2", "4", "20000000", "10000000", "2000000", "120089", "120116", "100000", "20000", "180"};
    int kind, mode, k;
    char cfg[64], script[1024];
    for (kind = 0; kind < 2; kind++)
        for (mode = 1; mode <= 3; mode++) {
            sprintf(cfg, "%s/o/o/64x64/%d", kinds[kind], mode);
            each("acc", cfg, "As Ts.5.e Rs.5.e Ls.9 Fs qs Js.1 Ss.0 Is.e");
            for (k = 0; k < (int)(sizeof opens / sizeof *opens); k++) {
                sprintf(script, "V.%s Ac Ts.5.e Tc.5.e Ls.9 Lc.9 Rs.5.e Rc.5.e Fc qc Jc.1 Sc.0 Xc.5.5.e", opens[k]);
                each("acc", cfg, _strdup(script));
            }
        }
    each("acc", "byte/o/o/64x64/3", "V.c0000000 U Ad Cd W.0 Ad Cd W.80000000 Ad Td.5.e Cd W.40000000 Ad Rd.5.e Cd W.2000000 Ad Cd W.10000000 Ad");
    each("acc", "byte/o/o/64x64/1", "V.40000000 U Ad Cd W.40000000 Ad Td.5.e Cd W.c0000000 Ad");
    /* WRITE_DAC, WRITE_OWNER of the server's open mode. */
    each("acc", "byte/o/o/64x64/262147 byte/o/o/64x64/524289", "As");
    each("acc", "anon/y/y/64x64/3", "As Ac Ts.5.s Rc.5.s Ls.9 Lc.9 Js.1 Jc.1 Js.3 Fs");
}

static void s_err(void)
{
    static const char *const any[] = {
        "Is.s", "V.c0000000 Ic.s Is.s", "V.c0000000 Cc Is.s", "V.c0000000 Cc Ts.5.s Rs.5.s Is.s D Is.s",
        "V.c0000000 D Ic.s Tc.5.s Rc.5.s Lc.9 Jc.1 Sc.0 qc Fc", "D Is.s D", "V.c0000000 D D D", "Cs V.c0000000 o",
        "V.c0000000 o Cc o D o", "o V.c0000000 V.c0000000",
        "V.c0000000 Js.0 Js.1 Js.2 Js.4 Js.8 Js.16 Js.31", "V.c0000000 Jc.0 Jc.1 Jc.2 Jc.4 Jc.8 Jc.16 Jc.31",
        "Js.0 Js.3 Js.16", "V.c0000000 Tc.5.s Js.16 Rs.5.s Js.16 Js.19 Cc Js.16",
        "V.c0000000 Tc.5.s Cc Js.16 Rs.5.s Js.16 Ss.0 Ss.2 Ss.8", "V.c0000000 Ts.5.s Cs Jc.1 Sc.0 Rc.0.s Rc.2.s Rc.0.s Rc.9.s Rc.0.s Rc.9.s Sc.0 Fc",
        "V.c0000000 Ts.0.s Ts.5.s Cs Rc.0.s Rc.9.s Rc.9.s Rc.9.s", "V.c0000000 Ts.5.s Ts.0.s Cs Rc.9.s Rc.9.s Rc.9.s Tc.0.s Tc.5.s",
        "V.c0000000 Tc.5.s Tc.7.s Cc Rs.3.s Rs.0.s Rs.9.s Ls.9 Rs.9.s Rs.9.s Ts.0.s", "V.c0000000 Ts.0.s Cs Lc.9 Rc.9.s Rc.9.s Lc.9",
        "V.c0000000 Ts.5.s Rc.0.s Rc.5.s Fs Ls.0", "V.c0000000 Ts.5.s D Rc.5.s Rc.0.s Tc.0.s Lc.0 Cc Rs.5.s",
    };
    static const char *const ov[] = {
        "Is.e Is.e D Is.e i0 i1 i2", "V.c0000000 Ic.e i0", "Is.e V.c0000000 Cc i0 Is.e Rs.5.e Ts.5.e i1 i2 i3",
        "Rs.5.e Ts.5.e Is.e Rs.5.e V.c0000000 G2 Rs.5.e Tc.5.e G4",
        "V.c0000000 Ts.5.e Cs Rc.0.e Rc.2.e Rc.0.e Rc.9.e Rc.0.e Rc.9.e G1 G2 G3 G4 G5 G6",
        "V.c0000000 Ts.0.e Cs Rc.9.e Rc.9.e i1 i2", "V.c0000000 Rc.0.e G0 Ts.5.e G0 Lc.9", "V.c0000000 Rc.0.e G0 Ts.0.e G0 Lc.9 Rc.9.e G2",
        "V.c0000000 Rc.0.e Rc.9.e Ts.5.e G0 G1", "V.c0000000 Rc.9.e Rc.9.e Rc.9.e Ts.5.e Ts.0.e Ts.3.e G0 G1 G2",
        "V.c0000000 Sc.1 Rc.5.e i0 Ts.5.e Rc.5.e i2", "V.c0000000 Rc.5.e Sc.1 Rc.5.e G0 G1 Ts.5.e G0", "V.c0000000 Ss.1 Rc.5.e Ts.9.e G0 G1 Lc.9",
        "Ss.1 Is.e i0 V.c0000000 Is.e Cc Is.e D Is.e",
    };
    int i;
    for (i = 0; i < (int)(sizeof any / sizeof *any); i++)
        /* (On a pipe that waits a ConnectNamedPipe with no client would.) */
        if (strncmp(any[i], "Is.s", 4) && strcmp(any[i], "D Is.s D") && !strstr(any[i], "D Is.s"))
            each("err", "byte/y/y/64x64/3 msg/y/y/64x64/3 msb/y/y/64x64/3", any[i]);
    for (i = 0; i < (int)(sizeof ov / sizeof *ov); i++)
        each("err", "byte/o/o/64x64/3 msg/o/o/64x64/3 msb/o/o/64x64/3", ov[i]);
}

static void s_port(void)
{
    static const char *const any[] = {
        /* the handle, or a duplicate, closed under a read, a write, a connect */
        "V.c0000000 Qs Rs.5.n Cs K K", "V.c0000000 Qs U Rs.5.n Cd K i0 Cs K K", "V.c0000000 Qs U Rs.5.n Cs K i0 Tc.5.e K i0 Cd K",
        "V.c0000000 Qs U Rd.5.n Cd K i0 Tc.5.e K i0 Cs K", "V.c0000000 Qs U Rd.5.n Rs.5.n Cd Cs K K K",
        "V.c0000000 Qs Ts.99.n Cs K i0 Rc.200.e K i0", "V.c0000000 Qs U Ts.99.n Cs K i0 Rc.200.e K i0", "V.c0000000 Qs Ts.99.n Cc K K",
        "Qs Is.n Cs K K", "Qs U Is.n Cs K i0 V.c0000000 K i0", "Qs U Is.n Cd K i0 V.c0000000 K i0", "Qs Is.n V.c0000000 K Is.n K", "Qs Is.n D K K",
        "V.c0000000 Qs Rs.5.n Y0 K K", "V.c0000000 Qs Rs.5.n zs K K", "V.c0000000 Qs U Rs.5.n zd K K", "V.c0000000 Qs Rs.5.n D K K", "V.c0000000 Qc Rc.5.n D K K",
        "V.c0000000 Qc Rc.5.n Cs K K", "V.c0000000 Qc Rc.5.n Rc.5.n Cs K K K", "V.c0000000 Rs.5.n Qs Tc.5.e K K", "V.c0000000 Ts.99.n Qs Rc.200.e K K",
        "V.c0000000 Qs Ts.5.n Ts.5.n Ts.5.n Cs K K K K", "V.c0000000 Qs Ms.1 Ts.5.n K Ts.99.n Rc.200.e K K", "V.c0000000 Qs Rs.5.n Tc.9.e K K Rs.5.n K K",
    };
    int i;
    for (i = 0; i < (int)(sizeof any / sizeof *any); i++)
        each("port", "byte/o/o/64x64/3 msg/o/o/64x64/3", any[i]);
}

static void s_anon(void)
{
    static const char *const any[] = {
        "Tc.5.s Cc Rs.0.s Rs.2.s Rs.0.s Rs.9.s Rs.0.s Rs.9.s", "Tc.0.s Tc.5.s Tc.6.s Rs.3.s Rs.100.s", "Tc.5.s Rs.0.s Ls.9 Rs.5.s",
        "bc.t.99 Rs.10.s k0 Ls.200 Rs.60.s k0 Rs.99.s k0", "bc.t.99 Cs k0", "Tc.5.s Cs Tc.5.s Tc.0.s Lc.9", "Cc Rs.0.s Rs.9.s Ls.9 Js.1",
        "bs.r.50 Tc.20.s k0 Tc.20.s Rs.9.s", "bs.r.10 Tc.30.s k0 Ls.0 Rs.9.s", "Ss.1 Rs.5.s Sc.1 Tc.70.s Tc.60.s Tc.60.s Tc.4.s Tc.1.s Rs.99.s",
        "Is.s Ic.s Js.31 Jc.31 qs qc", "D Ts.5.s", "Tc.5.s bc.f k0 Rs.5.s k0",
    };
    int i;
    for (i = 0; i < (int)(sizeof any / sizeof *any); i++)
        each("anon", "anon/y/y/64x64/3", any[i]);
}

int main(int argc, char **argv)
{
    HMODULE ntdll = GetModuleHandleA("ntdll.dll");
    query_object = (QueryObject)GetProcAddress(ntdll, "NtQueryObject");
    query_thread = (QueryThread)GetProcAddress(ntdll, "NtQueryInformationThread");
    if (argc < 2)
        return 1;
    if (!strcmp(argv[1], "rw"))
        random_rw("rw", 500, 1);
    else if (!strcmp(argv[1], "big"))
        random_rw("big", 150, 100);
    else if (!strcmp(argv[1], "nowait"))
        random_rw("nowait", 200, 1);
    else if (!strcmp(argv[1], "port")) {
        s_port();
        random_rw("port", 300, 1);
    } else if (!strcmp(argv[1], "blk"))
        random_blk(250);
    else if (!strcmp(argv[1], "acc"))
        s_acc();
    else if (!strcmp(argv[1], "err")) {
        s_err();
        random_err(300);
    } else if (!strcmp(argv[1], "anon"))
        s_anon();
    /* (Threads still in a call end with the process.) */
    ExitProcess(0);
}
