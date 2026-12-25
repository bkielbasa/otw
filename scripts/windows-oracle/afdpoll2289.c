/* The poll of \Device\Afd (IOCTL_AFD_POLL through NtDeviceIoControlFile,
 * #2289), as the programs that wait for sockets themselves ask it (mio and
 * wepoll through a handle of \Device\Afd\<name> bound to a completion port,
 * libuv through a socket of its own): how the device opens, the base
 * handle WSAIoctls, what a poll reports of TCP and UDP sockets in each
 * state, several sockets in one poll, the timeout, the masks, a poll that
 * pends and ends through the port, an event and an APC, its cancelling,
 * the Exclusive flag, and a socket as the device.
 *
 * Built: cl /nologo /W3 afdpoll2289.c ws2_32.lib ntdll.lib
 *
 * The structures are the documented AFD_POLL_INFO layout:
 *   LARGE_INTEGER Timeout; ULONG NumberOfHandles; ULONG Exclusive;
 *   { HANDLE Handle; ULONG Events; NTSTATUS Status; } Handles[];
 *
 * A poll prints `st=<what the call returned>`, then `io=untouched` (the
 * IO_STATUS_BLOCK still as the probe filled it) or `io=<Status>
 * info=<Information> handles=<NumberOfHandles>` and one `[which=<the
 * handle's place in the input> events= status=]` for each handle given
 * back. `waited=1`: the call took 30 ms or more. A packet prints as
 * `ok=<GetQueuedCompletionStatus> gle= got=<bytes> key= ov=<the request
 * it names: r0..r7, none, or its value>` and the request's state after.
 */
#define WIN32_LEAN_AND_MEAN
#include <winsock2.h>
#include <ws2tcpip.h>
#include <mswsock.h>
#include <windows.h>
#include <winternl.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>

typedef struct {
    HANDLE Handle;
    ULONG Events;
    NTSTATUS Status;
} PH;

#define MAXH 4

typedef struct {
    LARGE_INTEGER Timeout;
    ULONG NumberOfHandles;
    ULONG Exclusive;
    PH Handles[MAXH];
} PI;

#define IOCTL_AFD_POLL 0x00012024
#define INSIZE(n) ((ULONG)(16 + (n) * sizeof(PH)))
#define FOREVER 0x7fffffffffffffffLL
#define MS50 (-500000LL)
#define ALL 0x1ff

#ifndef SIO_BSP_HANDLE
#define SIO_BSP_HANDLE 0x4800001B
#endif
#ifndef SIO_BSP_HANDLE_SELECT
#define SIO_BSP_HANDLE_SELECT 0x4800001C
#endif
#ifndef SIO_BSP_HANDLE_POLL
#define SIO_BSP_HANDLE_POLL 0x4800001D
#endif
#ifndef SIO_BASE_HANDLE
#define SIO_BASE_HANDLE 0x48000022
#endif
#ifndef FILE_SKIP_COMPLETION_PORT_ON_SUCCESS
#define FILE_SKIP_COMPLETION_PORT_ON_SUCCESS 1
#endif
#ifndef FILE_SKIP_SET_EVENT_ON_HANDLE
#define FILE_SKIP_SET_EVENT_ON_HANDLE 2
#endif

typedef NTSTATUS (NTAPI *CANCEL)(HANDLE, PIO_STATUS_BLOCK, PIO_STATUS_BLOCK);
static CANCEL cancel_io;

typedef struct {
    OVERLAPPED ov;
    PI in;
    PI info;
} REQ;

#define REQS 8
static REQ reqs[REQS];
#define IOSB(r) ((IO_STATUS_BLOCK *)&(r)->ov)

static struct sockaddr_in listener_addr;

static void show_out(const PI *in, const PI *out, ULONG_PTR info)
{
    ULONG i, j, n;
    if (info < 16)
        return;
    n = out->NumberOfHandles;
    printf(" handles=%lu", n);
    if (n > MAXH)
        return;
    for (i = 0; i < n; i++) {
        int which = -1;
        for (j = 0; j < in->NumberOfHandles && j < MAXH; j++) {
            if (in->Handles[j].Handle == out->Handles[i].Handle) {
                which = (int)j;
                break;
            }
        }
        printf(" [which=%d events=0x%lx status=0x%lx]", which, out->Handles[i].Events, (unsigned long)out->Handles[i].Status);
    }
}

static void show_io(const IO_STATUS_BLOCK *io, const PI *in, const PI *out)
{
    if ((ULONG)io->Status == 0xCCCCCCCC) {
        printf(" io=untouched");
        return;
    }
    printf(" io=0x%lx info=%lu", (unsigned long)io->Status, (unsigned long)io->Information);
    if ((ULONG)io->Status != 0x103)
        show_out(in, out, io->Information);
}

/* A poll through a handle that waits (FILE_SYNCHRONOUS_IO_NONALERT). */
static void spollx(const char *label, HANDLE afd, const SOCKET *s, ULONG n, ULONG events, LONGLONG timeout, ULONG exclusive, ULONG insize, ULONG outsize)
{
    PI in, out;
    IO_STATUS_BLOCK io;
    NTSTATUS st;
    ULONG i;
    DWORD t0, waited;
    memset(&in, 0, sizeof in);
    memset(&out, 0xCC, sizeof out);
    memset(&io, 0xCC, sizeof io);
    in.Timeout.QuadPart = timeout;
    in.NumberOfHandles = n;
    in.Exclusive = exclusive;
    for (i = 0; i < n && i < MAXH; i++) {
        in.Handles[i].Handle = (HANDLE)s[i];
        in.Handles[i].Events = events;
    }
    t0 = GetTickCount();
    st = NtDeviceIoControlFile(afd, NULL, NULL, NULL, &io, IOCTL_AFD_POLL, &in, insize, &out, outsize);
    waited = GetTickCount() - t0;
    printf("%s st=0x%lx", label, (unsigned long)st);
    show_io(&io, &in, &out);
    printf(" waited=%d\n", waited >= 30);
}

static void spoll(const char *label, HANDLE afd, SOCKET s, ULONG events)
{
    spollx(label, afd, &s, 1, events, MS50, 0, INSIZE(1), INSIZE(1));
}

static void show_req(const REQ *r)
{
    show_io((const IO_STATUS_BLOCK *)&r->ov, &r->in, &r->info);
}

/* A poll through a handle that does not wait: it may pend. */
static NTSTATUS start(const char *label, REQ *r, HANDLE dev, HANDLE event, PIO_APC_ROUTINE apc, PVOID ctx, const SOCKET *s, ULONG n, ULONG events, LONGLONG timeout,
                      ULONG exclusive)
{
    NTSTATUS st;
    ULONG i;
    memset(&r->ov, 0xCC, sizeof r->ov);
    r->ov.hEvent = NULL;
    memset(&r->info, 0, sizeof r->info);
    r->info.Timeout.QuadPart = timeout;
    r->info.NumberOfHandles = n;
    r->info.Exclusive = exclusive;
    for (i = 0; i < n && i < MAXH; i++) {
        r->info.Handles[i].Handle = (HANDLE)s[i];
        r->info.Handles[i].Events = events;
    }
    r->in = r->info;
    st = NtDeviceIoControlFile(dev, event, apc, ctx, IOSB(r), IOCTL_AFD_POLL, &r->info, INSIZE(n), &r->info, INSIZE(n));
    printf("%s st=0x%lx", label, (unsigned long)st);
    show_req(r);
    printf("\n");
    return st;
}

static NTSTATUS start1(const char *label, REQ *r, HANDLE dev, SOCKET s, ULONG events, LONGLONG timeout, ULONG exclusive)
{
    return start(label, r, dev, NULL, NULL, IOSB(r), &s, 1, events, timeout, exclusive);
}

static REQ *req_of(const void *ov)
{
    int i;
    for (i = 0; i < REQS; i++)
        if (ov == (const void *)&reqs[i].ov)
            return &reqs[i];
    return NULL;
}

static void show_which(const void *ov)
{
    REQ *r = req_of(ov);
    if (r)
        printf(" ov=r%d", (int)(r - reqs));
    else if (!ov)
        printf(" ov=none");
    else
        printf(" ov=0x%lx", (unsigned long)(ULONG_PTR)ov);
}

static int packet(const char *label, HANDLE port, DWORD ms)
{
    DWORD got = 0xCCCC, gle;
    ULONG_PTR key = 0xCCCC;
    OVERLAPPED *ov = NULL;
    BOOL ok;
    SetLastError(0);
    ok = GetQueuedCompletionStatus(port, &got, &key, &ov, ms);
    gle = ok ? 0 : GetLastError();
    printf("%s ok=%d gle=%lu", label, ok, gle);
    if (ok || ov) {
        REQ *r = req_of(ov);
        printf(" got=%lu key=0x%lx", got, (unsigned long)key);
        show_which(ov);
        if (r)
            show_req(r);
    }
    printf("\n");
    return ok || ov;
}

/* GetQueuedCompletionStatusEx's entries: what Internal says. */
static void packet_ex(const char *label, HANDLE port, DWORD ms)
{
    OVERLAPPED_ENTRY e[4];
    ULONG n = 0, i;
    BOOL ok;
    DWORD gle;
    memset(e, 0xCC, sizeof e);
    SetLastError(0);
    ok = GetQueuedCompletionStatusEx(port, e, 4, &n, ms, FALSE);
    gle = ok ? 0 : GetLastError();
    printf("%s ok=%d gle=%lu n=%lu", label, ok, gle, ok ? n : 0);
    for (i = 0; ok && i < n; i++) {
        printf(" [key=0x%lx", (unsigned long)e[i].lpCompletionKey);
        show_which(e[i].lpOverlapped);
        printf(" internal=0x%lx got=%lu]", (unsigned long)e[i].Internal, e[i].dwNumberOfBytesTransferred);
    }
    printf("\n");
}

/* The packets left in the port, each printed. */
static void drain(const char *label, HANDLE port)
{
    char name[96];
    int i;
    for (i = 0; i < 8; i++) {
        DWORD got = 0;
        ULONG_PTR key = 0;
        OVERLAPPED *ov = NULL;
        BOOL ok = GetQueuedCompletionStatus(port, &got, &key, &ov, 100);
        DWORD gle = ok ? 0 : GetLastError();
        REQ *r;
        if (!ok && !ov)
            break;
        sprintf(name, "%s-left%d", label, i);
        printf("%s ok=%d gle=%lu got=%lu key=0x%lx", name, ok, gle, got, (unsigned long)key);
        show_which(ov);
        r = req_of(ov);
        if (r)
            show_req(r);
        printf("\n");
    }
}

static void cancel(const char *label, HANDLE dev, IO_STATUS_BLOCK *which)
{
    IO_STATUS_BLOCK cio;
    NTSTATUS st;
    memset(&cio, 0xCC, sizeof cio);
    st = cancel_io(dev, which, &cio);
    printf("%s st=0x%lx", label, (unsigned long)st);
    if ((ULONG)cio.Status == 0xCCCCCCCC)
        printf(" cio=untouched\n");
    else
        printf(" cio=0x%lx cinfo=%lu\n", (unsigned long)cio.Status, (unsigned long)cio.Information);
}

static NTSTATUS open_afd(const WCHAR *name, ULONG attributes, ULONG disposition, ULONG options, HANDLE *h, IO_STATUS_BLOCK *io)
{
    UNICODE_STRING us;
    OBJECT_ATTRIBUTES oa;
    us.Buffer = (PWSTR)name;
    us.Length = (USHORT)(wcslen(name) * sizeof(WCHAR));
    us.MaximumLength = (USHORT)(us.Length + sizeof(WCHAR));
    InitializeObjectAttributes(&oa, &us, attributes, NULL, NULL);
    *h = NULL;
    memset(io, 0xCC, sizeof *io);
    return NtCreateFile(h, SYNCHRONIZE, &oa, io, NULL, 0, FILE_SHARE_READ | FILE_SHARE_WRITE, disposition, options, NULL, 0);
}

static HANDLE show_open(const char *label, const WCHAR *name, ULONG attributes, ULONG disposition, ULONG options, int keep)
{
    HANDLE h;
    IO_STATUS_BLOCK io;
    NTSTATUS st = open_afd(name, attributes, disposition, options, &h, &io);
    printf("%s st=0x%lx", label, (unsigned long)st);
    if ((ULONG)io.Status == 0xCCCCCCCC)
        printf(" io=untouched");
    else
        printf(" io=0x%lx info=%lu", (unsigned long)io.Status, (unsigned long)io.Information);
    if (st == 0) {
        DWORD type, gle, flags = 0xCC;
        BOOL ok;
        SetLastError(0);
        type = GetFileType(h);
        gle = GetLastError();
        ok = GetHandleInformation(h, &flags);
        printf(" type=%lu gle=%lu info-ok=%d flags=0x%lx", type, gle, ok, flags);
        if (!keep) {
            CloseHandle(h);
            h = NULL;
        }
    }
    printf("\n");
    return st == 0 ? h : NULL;
}

static SOCKET tcp(void)
{
    return socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
}

static void loopback(struct sockaddr_in *addr)
{
    memset(addr, 0, sizeof *addr);
    addr->sin_family = AF_INET;
    addr->sin_addr.s_addr = htonl(INADDR_LOOPBACK);
}

static SOCKET tcp_listener(struct sockaddr_in *addr)
{
    SOCKET s = tcp();
    int len = sizeof *addr;
    loopback(addr);
    bind(s, (const struct sockaddr *)addr, sizeof *addr);
    getsockname(s, (struct sockaddr *)addr, &len);
    listen(s, 16);
    return s;
}

/* A loopback port nothing listens on. */
static void closed_port(struct sockaddr_in *addr)
{
    SOCKET s = tcp();
    int len = sizeof *addr;
    loopback(addr);
    bind(s, (const struct sockaddr *)addr, sizeof *addr);
    getsockname(s, (struct sockaddr *)addr, &len);
    closesocket(s);
}

static void pair(SOCKET l, SOCKET *c, SOCKET *a)
{
    *c = tcp();
    connect(*c, (const struct sockaddr *)&listener_addr, sizeof listener_addr);
    *a = accept(l, NULL, NULL);
}

static void nonblocking(SOCKET s)
{
    u_long on = 1;
    ioctlsocket(s, FIONBIO, &on);
}

static void reset_close(SOCKET s)
{
    struct linger lg;
    lg.l_onoff = 1;
    lg.l_linger = 0;
    setsockopt(s, SOL_SOCKET, SO_LINGER, (const char *)&lg, sizeof lg);
    closesocket(s);
}

/* How the device opens. */
static void opens(void)
{
    HANDLE port, h, sync;
    BOOL ok;
    DWORD gle;
    IO_STATUS_BLOCK io;
    UNICODE_STRING us;
    OBJECT_ATTRIBUTES oa;
    NTSTATUS st;
    static const WCHAR name[] = L"\\Device\\Afd\\otw";

    sync = show_open("open-sync", L"\\Device\\Afd\\otw", 0, FILE_OPEN, FILE_SYNCHRONOUS_IO_NONALERT, 1);
    h = show_open("open-async", L"\\Device\\Afd\\Mio", 0, FILE_OPEN, 0, 1);
    show_open("open-wepoll", L"\\Device\\Afd\\Wepoll", 0, FILE_OPEN, 0, 0);
    show_open("open-bare", L"\\Device\\Afd", 0, FILE_OPEN, 0, 0);
    show_open("open-slash", L"\\Device\\Afd\\", 0, FILE_OPEN, 0, 0);
    show_open("open-deep", L"\\Device\\Afd\\a\\b", 0, FILE_OPEN, 0, 0);
    show_open("open-lower", L"\\device\\afd\\x", 0, FILE_OPEN, 0, 0);
    show_open("open-lower-insensitive", L"\\device\\afd\\x", OBJ_CASE_INSENSITIVE, FILE_OPEN, 0, 0);
    show_open("open-other", L"\\Device\\Afdx", 0, FILE_OPEN, 0, 0);
    show_open("open-create", L"\\Device\\Afd\\otw", 0, FILE_CREATE, 0, 0);
    show_open("open-open-if", L"\\Device\\Afd\\otw", 0, FILE_OPEN_IF, 0, 0);
    show_open("open-alert", L"\\Device\\Afd\\otw", 0, FILE_OPEN, FILE_SYNCHRONOUS_IO_ALERT, 0);

    us.Buffer = (PWSTR)name;
    us.Length = (USHORT)(sizeof name - sizeof(WCHAR));
    us.MaximumLength = (USHORT)sizeof name;
    InitializeObjectAttributes(&oa, &us, 0, NULL, NULL);
    memset(&io, 0xCC, sizeof io);
    h = NULL;
    st = NtOpenFile(&h, SYNCHRONIZE, &oa, &io, FILE_SHARE_READ | FILE_SHARE_WRITE, 0);
    printf("open-ntopenfile st=0x%lx io=0x%lx info=%lu\n", (unsigned long)st, (unsigned long)io.Status, (unsigned long)io.Information);

    port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 0);
    if (h) {
        SetLastError(0);
        ok = CreateIoCompletionPort(h, port, 0x77, 0) != NULL;
        gle = GetLastError();
        printf("bind-async ok=%d gle=%lu\n", ok, ok ? 0 : gle);
        SetLastError(0);
        ok = CreateIoCompletionPort(h, port, 0x78, 0) != NULL;
        gle = GetLastError();
        printf("bind-again ok=%d gle=%lu\n", ok, ok ? 0 : gle);
        SetLastError(0);
        ok = SetFileCompletionNotificationModes(h, FILE_SKIP_SET_EVENT_ON_HANDLE);
        gle = GetLastError();
        printf("modes-async ok=%d gle=%lu\n", ok, ok ? 0 : gle);
        SetLastError(0);
        ok = CloseHandle(h);
        gle = GetLastError();
        printf("close-async ok=%d gle=%lu\n", ok, ok ? 0 : gle);
    }
    if (sync) {
        SetLastError(0);
        ok = CreateIoCompletionPort(sync, port, 0x79, 0) != NULL;
        gle = GetLastError();
        printf("bind-sync ok=%d gle=%lu\n", ok, ok ? 0 : gle);
        SetLastError(0);
        ok = SetFileCompletionNotificationModes(sync, FILE_SKIP_SET_EVENT_ON_HANDLE);
        gle = GetLastError();
        printf("modes-sync ok=%d gle=%lu\n", ok, ok ? 0 : gle);
        CloseHandle(sync);
    }
    CloseHandle(port);
}

static void base(const char *label, SOCKET s, DWORD code, int outsize)
{
    SOCKET out;
    DWORD n = 0xCCCC;
    int r, gle;
    memset(&out, 0xCC, sizeof out);
    WSASetLastError(0);
    r = WSAIoctl(s, code, NULL, 0, outsize < 0 ? NULL : (void *)&out, outsize < 0 ? 0 : (DWORD)outsize, &n, NULL, NULL);
    gle = r ? WSAGetLastError() : 0;
    printf("%s ret=%d gle=%d", label, r, gle);
    if (n == 0xCCCC)
        printf(" n=untouched");
    else
        printf(" n=%lu", n);
    printf(" same=%d\n", out == s);
}

/* The base handle WSAIoctls. */
static void bases(SOCKET l)
{
    SOCKET t = tcp(), u = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
    base("base-tcp", t, SIO_BASE_HANDLE, sizeof(SOCKET));
    base("base-listener", l, SIO_BASE_HANDLE, sizeof(SOCKET));
    base("base-udp", u, SIO_BASE_HANDLE, sizeof(SOCKET));
    base("bsp-tcp", t, SIO_BSP_HANDLE, sizeof(SOCKET));
    base("bsp-select-tcp", t, SIO_BSP_HANDLE_SELECT, sizeof(SOCKET));
    base("bsp-poll-tcp", t, SIO_BSP_HANDLE_POLL, sizeof(SOCKET));
    base("bsp-poll-udp", u, SIO_BSP_HANDLE_POLL, sizeof(SOCKET));
    base("base-tcp-null", t, SIO_BASE_HANDLE, -1);
    base("base-tcp-short", t, SIO_BASE_HANDLE, 2);
    base("bsp-poll-tcp-null", t, SIO_BSP_HANDLE_POLL, -1);
    base("bsp-poll-tcp-short", t, SIO_BSP_HANDLE_POLL, 2);
    closesocket(t);
    base("base-closed", t, SIO_BASE_HANDLE, sizeof(SOCKET));
    closesocket(u);
}

/* What a poll says of a socket in each state. */
static void states(HANDLE afd, SOCKET l)
{
    SOCKET t, a, c, u, u2, two[2];
    struct sockaddr_in addr, dead;
    char buf[64];
    int len, r;
    HANDLE ev;

    spoll("tcp-listener-idle", afd, l, ALL);
    spollx("tcp-timeout-zero", afd, &l, 1, ALL, 0, 0, INSIZE(1), INSIZE(1));
    t = tcp();
    spoll("tcp-fresh", afd, t, ALL);
    loopback(&addr);
    bind(t, (const struct sockaddr *)&addr, sizeof addr);
    spoll("tcp-bound", afd, t, ALL);
    nonblocking(t);
    r = connect(t, (const struct sockaddr *)&listener_addr, sizeof listener_addr);
    printf("tcp-nb-connect ret=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
    spoll("tcp-connecting", afd, t, ALL);
    spoll("tcp-listener-pending", afd, l, ALL);
    spoll("tcp-listener-pending-again", afd, l, ALL);
    a = accept(l, NULL, NULL);
    spoll("tcp-listener-accepted", afd, l, ALL);
    spoll("tcp-nb-connected", afd, t, ALL);
    spoll("tcp-accepted", afd, a, ALL);
    spoll("mask-recv-idle", afd, a, 0x01);
    spoll("mask-zero", afd, a, 0);
    spoll("mask-connect", afd, a, 0x40);
    send(t, "d", 1, 0);
    Sleep(50);
    spoll("tcp-data", afd, a, ALL);
    spoll("tcp-data-again", afd, a, ALL);
    spoll("mask-recv", afd, a, 0x01);
    spoll("mask-send", afd, a, 0x04);
    spoll("mask-accept", afd, a, 0x80);
    recv(a, buf, sizeof buf, 0);
    spoll("tcp-data-read", afd, a, ALL);
    send(t, "o", 1, MSG_OOB);
    Sleep(50);
    spoll("tcp-oob", afd, a, ALL);
    recv(a, buf, sizeof buf, MSG_OOB);
    shutdown(t, SD_SEND);
    Sleep(50);
    spoll("tcp-peer-fin", afd, a, ALL);
    spoll("tcp-local-shut", afd, t, ALL);
    r = recv(a, buf, sizeof buf, 0);
    printf("tcp-fin-recv ret=%d\n", r);
    spoll("tcp-peer-fin-read", afd, a, ALL);
    spoll("mask-recv-fin", afd, a, 0x01);
    closesocket(t);
    Sleep(50);
    spoll("tcp-peer-closed", afd, a, ALL);
    closesocket(a);
    spoll("tcp-closed", afd, a, ALL);

    pair(l, &c, &a);
    send(c, "z", 1, 0);
    shutdown(c, SD_SEND);
    Sleep(50);
    spoll("tcp-fin-data", afd, a, ALL);
    closesocket(c);
    closesocket(a);

    pair(l, &c, &a);
    reset_close(a);
    Sleep(50);
    spoll("tcp-reset", afd, c, ALL);
    r = recv(c, buf, sizeof buf, 0);
    printf("tcp-reset-recv ret=%d gle=%d\n", r, r < 0 ? WSAGetLastError() : 0);
    spoll("tcp-reset-after-recv", afd, c, ALL);
    closesocket(c);

    pair(l, &c, &a);
    send(c, "unread", 6, 0);
    Sleep(50);
    closesocket(a);
    Sleep(50);
    spoll("tcp-reset-unread", afd, c, ALL);
    closesocket(c);

    closed_port(&dead);
    t = tcp();
    r = connect(t, (const struct sockaddr *)&dead, sizeof dead);
    printf("tcp-connect-dead ret=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
    spoll("tcp-connect-failed", afd, t, ALL);
    closesocket(t);
    t = tcp();
    nonblocking(t);
    r = connect(t, (const struct sockaddr *)&dead, sizeof dead);
    printf("tcp-nb-connect-dead ret=%d gle=%d\n", r, r ? WSAGetLastError() : 0);
    spoll("tcp-nb-connect-failing", afd, t, ALL);
    spollx("tcp-nb-connect-failed", afd, &t, 1, ALL, -50000000LL, 0, INSIZE(1), INSIZE(1));
    spoll("tcp-nb-connect-failed-again", afd, t, ALL);
    spoll("mask-send-failed", afd, t, 0x04);
    closesocket(t);

    u = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
    spoll("udp-fresh", afd, u, ALL);
    loopback(&addr);
    bind(u, (const struct sockaddr *)&addr, sizeof addr);
    len = sizeof addr;
    getsockname(u, (struct sockaddr *)&addr, &len);
    spoll("udp-bound", afd, u, ALL);
    u2 = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
    sendto(u2, "dg", 2, 0, (const struct sockaddr *)&addr, sizeof addr);
    Sleep(50);
    spoll("udp-data", afd, u, ALL);
    spoll("udp-sender", afd, u2, ALL);
    recv(u, buf, sizeof buf, 0);
    spoll("udp-data-read", afd, u, ALL);
    connect(u2, (const struct sockaddr *)&addr, sizeof addr);
    spoll("udp-connected", afd, u2, ALL);

    /* Several sockets in one poll. */
    pair(l, &c, &a);
    two[0] = l;
    two[1] = a;
    spollx("two-second-ready", afd, two, 2, ALL, MS50, 0, INSIZE(2), INSIZE(2));
    two[0] = a;
    two[1] = c;
    spollx("two-both-ready", afd, two, 2, ALL, MS50, 0, INSIZE(2), INSIZE(2));
    two[0] = l;
    two[1] = u;
    spollx("two-none-ready", afd, two, 2, 0x81, MS50, 0, INSIZE(2), INSIZE(2));
    two[0] = a;
    two[1] = a;
    spollx("two-same", afd, two, 2, ALL, MS50, 0, INSIZE(2), INSIZE(2));
    two[0] = a;
    two[1] = c;
    spollx("two-out-for-one", afd, two, 2, ALL, MS50, 0, INSIZE(2), INSIZE(1));
    spollx("two-in-for-one", afd, two, 2, ALL, MS50, 0, INSIZE(1), INSIZE(2));

    /* What it refuses. */
    spollx("bad-no-handles", afd, two, 0, ALL, MS50, 0, INSIZE(0), INSIZE(0));
    spollx("bad-no-handles-room", afd, two, 0, ALL, MS50, 0, INSIZE(1), INSIZE(1));
    spollx("bad-short-in", afd, two, 1, ALL, MS50, 0, 8, INSIZE(1));
    spollx("bad-short-out", afd, two, 1, ALL, MS50, 0, INSIZE(1), 8);
    spollx("bad-no-out", afd, two, 1, ALL, MS50, 0, INSIZE(1), 0);
    spollx("bad-out-header", afd, two, 1, ALL, MS50, 0, INSIZE(1), 16);
    ev = CreateEventA(NULL, TRUE, FALSE, NULL);
    two[0] = (SOCKET)ev;
    spollx("bad-event-handle", afd, two, 1, ALL, MS50, 0, INSIZE(1), INSIZE(1));
    two[0] = (SOCKET)0x12344;
    spollx("bad-no-handle", afd, two, 1, ALL, MS50, 0, INSIZE(1), INSIZE(1));
    two[0] = 0;
    spollx("bad-null-handle", afd, two, 1, ALL, MS50, 0, INSIZE(1), INSIZE(1));
    two[0] = (SOCKET)afd;
    spollx("bad-afd-handle", afd, two, 1, ALL, MS50, 0, INSIZE(1), INSIZE(1));
    two[0] = a;
    two[1] = (SOCKET)ev;
    spollx("bad-second-handle", afd, two, 2, ALL, MS50, 0, INSIZE(2), INSIZE(2));
    spollx("exclusive-sync", afd, &a, 1, ALL, MS50, 1, INSIZE(1), INSIZE(1));
    CloseHandle(ev);
    closesocket(c);
    closesocket(a);
    closesocket(u);
    closesocket(u2);
}

/* A send buffer with no room, and room again. */
static void full(HANDLE sync, HANDLE afd, HANDLE port, SOCKET l)
{
    SOCKET c, a;
    static char chunk[65536];
    long sent = 0, got = 0;
    int r, i;
    pair(l, &c, &a);
    nonblocking(c);
    for (i = 0; i < 4096; i++) {
        r = send(c, chunk, sizeof chunk, 0);
        if (r <= 0)
            break;
        sent += r;
    }
    printf("full-filled blocked=%d gle=%d\n", r < 0, r < 0 ? WSAGetLastError() : 0);
    spoll("full-poll", sync, c, ALL);
    spoll("full-poll-send", sync, c, 0x04);
    start1("full-start", &reqs[0], afd, c, 0x04, FOREVER, 0);
    packet("full-none", port, 50);
    nonblocking(a);
    for (i = 0; i < 100000 && got < sent; i++) {
        r = recv(a, chunk, sizeof chunk, 0);
        if (r > 0)
            got += r;
        else
            Sleep(1);
    }
    printf("full-drained all=%d\n", got == sent);
    packet("full-room", port, 2000);
    closesocket(c);
    closesocket(a);
}

/* Polls that pend and end through a completion port. */
static void ports(HANDLE sync, SOCKET l)
{
    HANDLE port, afd, afd2, afd3, ev;
    SOCKET c, a, c2, a2, t, l2, two[2];
    struct sockaddr_in addr2, dead;
    char buf[64];
    BOOL ok;
    DWORD gle, w;
    IO_STATUS_BLOCK other;

    port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 0);
    afd = show_open("p-open", L"\\Device\\Afd\\Mio", 0, FILE_OPEN, 0, 1);
    if (!afd)
        return;
    CreateIoCompletionPort(afd, port, 0x77, 0);

    pair(l, &c, &a);
    start1("p-ready", &reqs[0], afd, c, ALL, FOREVER, 0);
    packet("p-ready-packet", port, 300);
    packet("p-ready-second", port, 50);
    closesocket(c);
    closesocket(a);

    start1("p-accept", &reqs[0], afd, l, ALL, FOREVER, 0);
    packet("p-accept-none", port, 50);
    c2 = tcp();
    connect(c2, (const struct sockaddr *)&listener_addr, sizeof listener_addr);
    packet("p-accept-packet", port, 1000);
    a2 = accept(l, NULL, NULL);

    start1("p-data", &reqs[0], afd, a2, 0x19, FOREVER, 0);
    send(c2, "x", 1, 0);
    packet("p-data-packet", port, 1000);
    start1("p-data-still", &reqs[1], afd, a2, 0x19, FOREVER, 0);
    packet("p-data-still-packet", port, 300);
    recv(a2, buf, sizeof buf, 0);

    start1("p-fin", &reqs[0], afd, a2, 0x19, FOREVER, 0);
    shutdown(c2, SD_SEND);
    packet("p-fin-packet", port, 1000);

    start1("p-local-close", &reqs[0], afd, c2, 0x31, FOREVER, 0);
    packet("p-local-close-none", port, 50);
    closesocket(c2);
    packet("p-local-close-packet", port, 1000);
    start1("p-peer-closed", &reqs[1], afd, a2, 0x19, FOREVER, 0);
    packet("p-peer-closed-packet", port, 300);
    closesocket(a2);
    drain("p-local-close", port);

    pair(l, &c, &a);
    start1("p-reset", &reqs[0], afd, c, 0x19, FOREVER, 0);
    reset_close(a);
    packet("p-reset-packet", port, 1000);
    closesocket(c);

    /* A connect made while the poll waits, as mio registers a socket. */
    t = tcp();
    nonblocking(t);
    start1("p-connect", &reqs[0], afd, t, 0x104, FOREVER, 0);
    packet("p-connect-none", port, 50);
    connect(t, (const struct sockaddr *)&listener_addr, sizeof listener_addr);
    packet("p-connect-packet", port, 1000);
    a = accept(l, NULL, NULL);
    closesocket(t);
    closesocket(a);
    closed_port(&dead);
    t = tcp();
    nonblocking(t);
    start1("p-connect-dead", &reqs[0], afd, t, 0x104, FOREVER, 0);
    connect(t, (const struct sockaddr *)&dead, sizeof dead);
    packet("p-connect-dead-packet", port, 6000);
    closesocket(t);
    drain("p-connect", port);

    /* The timeout. */
    start1("p-timeout", &reqs[0], afd, l, ALL, MS50, 0);
    packet("p-timeout-packet", port, 1000);
    start1("p-timeout-zero", &reqs[0], afd, l, ALL, 0, 0);
    packet("p-timeout-zero-packet", port, 300);
    start1("p-timeout-ex", &reqs[0], afd, l, ALL, MS50, 0);
    packet_ex("p-timeout-ex-packet", port, 1000);

    /* Cancelling. */
    start1("p-cancel", &reqs[0], afd, l, ALL, FOREVER, 0);
    cancel("p-cancel-call", afd, IOSB(&reqs[0]));
    packet("p-cancel-packet", port, 300);
    cancel("p-cancel-again", afd, IOSB(&reqs[0]));
    cancel("p-cancel-null-nothing", afd, NULL);
    memset(&other, 0, sizeof other);
    start1("p-cancel-other", &reqs[0], afd, l, ALL, FOREVER, 0);
    cancel("p-cancel-other-call", afd, &other);
    packet("p-cancel-other-none", port, 50);
    start1("p-cancel-all-second", &reqs[1], afd, l, ALL, FOREVER, 0);
    cancel("p-cancel-all-call", afd, NULL);
    packet("p-cancel-all-packet1", port, 300);
    packet("p-cancel-all-packet2", port, 300);
    packet("p-cancel-all-none", port, 50);
    start1("p-cancel-ex", &reqs[0], afd, l, ALL, FOREVER, 0);
    cancel("p-cancel-ex-call", afd, IOSB(&reqs[0]));
    packet_ex("p-cancel-ex-packet", port, 300);
    start1("p-cancelioex", &reqs[0], afd, l, ALL, FOREVER, 0);
    SetLastError(0);
    ok = CancelIoEx(afd, &reqs[0].ov);
    gle = GetLastError();
    printf("p-cancelioex-call ok=%d gle=%lu\n", ok, ok ? 0 : gle);
    packet("p-cancelioex-packet", port, 300);
    SetLastError(0);
    ok = CancelIoEx(afd, &reqs[0].ov);
    gle = GetLastError();
    printf("p-cancelioex-nothing ok=%d gle=%lu\n", ok, ok ? 0 : gle);
    start1("p-cancelio", &reqs[0], afd, l, ALL, FOREVER, 0);
    SetLastError(0);
    ok = CancelIo(afd);
    gle = GetLastError();
    printf("p-cancelio-call ok=%d gle=%lu\n", ok, ok ? 0 : gle);
    packet("p-cancelio-packet", port, 300);

    /* Two polls of one socket, and the Exclusive flag. */
    start1("p-two-first", &reqs[0], afd, l, ALL, FOREVER, 0);
    start1("p-two-second", &reqs[1], afd, l, ALL, FOREVER, 0);
    packet("p-two-none", port, 50);
    c = tcp();
    connect(c, (const struct sockaddr *)&listener_addr, sizeof listener_addr);
    packet("p-two-packet1", port, 1000);
    packet("p-two-packet2", port, 300);
    a = accept(l, NULL, NULL);
    closesocket(c);
    closesocket(a);
    cancel("p-two-cancel", afd, NULL);
    drain("p-two", port);

    start1("p-excl-first", &reqs[0], afd, l, ALL, FOREVER, 1);
    start1("p-excl-second", &reqs[1], afd, l, ALL, FOREVER, 1);
    packet("p-excl-packet", port, 300);
    packet("p-excl-none", port, 50);
    cancel("p-excl-cancel", afd, NULL);
    drain("p-excl", port);

    start1("p-excl-after-plain-first", &reqs[0], afd, l, ALL, FOREVER, 0);
    start1("p-excl-after-plain-second", &reqs[1], afd, l, ALL, FOREVER, 1);
    packet("p-excl-after-plain-packet", port, 300);
    cancel("p-excl-after-plain-cancel", afd, NULL);
    drain("p-excl-after-plain", port);

    start1("p-plain-after-excl-first", &reqs[0], afd, l, ALL, FOREVER, 1);
    start1("p-plain-after-excl-second", &reqs[1], afd, l, ALL, FOREVER, 0);
    packet("p-plain-after-excl-packet", port, 300);
    cancel("p-plain-after-excl-cancel", afd, NULL);
    drain("p-plain-after-excl", port);

    l2 = tcp_listener(&addr2);
    start1("p-excl-other-socket-first", &reqs[0], afd, l, ALL, FOREVER, 1);
    start1("p-excl-other-socket-second", &reqs[1], afd, l2, ALL, FOREVER, 1);
    packet("p-excl-other-socket-packet", port, 300);
    cancel("p-excl-other-socket-cancel", afd, NULL);
    drain("p-excl-other-socket", port);

    afd2 = show_open("p-open2", L"\\Device\\Afd\\Mio", 0, FILE_OPEN, 0, 1);
    CreateIoCompletionPort(afd2, port, 0x78, 0);
    start1("p-excl-other-afd-first", &reqs[0], afd, l, ALL, FOREVER, 1);
    start1("p-excl-other-afd-second", &reqs[1], afd2, l, ALL, FOREVER, 1);
    packet("p-excl-other-afd-packet", port, 300);
    cancel("p-excl-other-afd-cancel", afd, NULL);
    cancel("p-excl-other-afd-cancel2", afd2, NULL);
    drain("p-excl-other-afd", port);

    /* An exclusive poll of a ready socket, and one whose events differ. */
    start1("p-excl-events-first", &reqs[0], afd, l, 0x80, FOREVER, 1);
    start1("p-excl-events-second", &reqs[1], afd, l, 0x01, FOREVER, 1);
    packet("p-excl-events-packet", port, 300);
    cancel("p-excl-events-cancel", afd, NULL);
    drain("p-excl-events", port);

    /* Several sockets in a poll that pends. */
    pair(l, &c, &a);
    two[0] = l;
    two[1] = a;
    start("p-several", &reqs[0], afd, NULL, NULL, IOSB(&reqs[0]), two, 2, 0x81, FOREVER, 0);
    send(c, "s", 1, 0);
    packet("p-several-packet", port, 1000);
    recv(a, buf, sizeof buf, 0);

    /* The ApcContext: none, and a value that is no pointer. */
    start("p-ctx-null", &reqs[0], afd, NULL, NULL, NULL, &a, 1, 0x01, FOREVER, 0);
    send(c, "n", 1, 0);
    packet("p-ctx-null-none", port, 300);
    printf("p-ctx-null-after");
    show_req(&reqs[0]);
    printf("\n");
    recv(a, buf, sizeof buf, 0);
    start("p-ctx-other", &reqs[0], afd, NULL, NULL, (PVOID)(ULONG_PTR)0x12345, &a, 1, 0x01, FOREVER, 0);
    send(c, "o", 1, 0);
    packet_ex("p-ctx-other-packet", port, 1000);
    printf("p-ctx-other-after");
    show_req(&reqs[0]);
    printf("\n");
    recv(a, buf, sizeof buf, 0);
    start("p-ctx-other-cancel", &reqs[0], afd, NULL, NULL, (PVOID)(ULONG_PTR)0x12345, &a, 1, 0x01, FOREVER, 0);
    cancel("p-ctx-other-cancel-call", afd, IOSB(&reqs[0]));
    packet("p-ctx-other-cancel-packet", port, 300);
    start1("p-ex", &reqs[0], afd, a, 0x01, FOREVER, 0);
    send(c, "e", 1, 0);
    packet_ex("p-ex-packet", port, 1000);
    recv(a, buf, sizeof buf, 0);

    /* An event beside the port; a routine is refused. */
    ev = CreateEventA(NULL, TRUE, FALSE, NULL);
    start("p-event", &reqs[0], afd, ev, NULL, IOSB(&reqs[0]), &a, 1, 0x01, FOREVER, 0);
    w = WaitForSingleObject(ev, 50);
    printf("p-event-before wait=%lu\n", w);
    send(c, "v", 1, 0);
    packet("p-event-packet", port, 1000);
    w = WaitForSingleObject(ev, 300);
    printf("p-event-after wait=%lu\n", w);
    recv(a, buf, sizeof buf, 0);
    CloseHandle(ev);

    /* FILE_SKIP_COMPLETION_PORT_ON_SUCCESS. */
    SetLastError(0);
    ok = SetFileCompletionNotificationModes(afd, FILE_SKIP_COMPLETION_PORT_ON_SUCCESS | FILE_SKIP_SET_EVENT_ON_HANDLE);
    gle = GetLastError();
    printf("p-skip-modes ok=%d gle=%lu\n", ok, ok ? 0 : gle);
    start1("p-skip-ready", &reqs[0], afd, c, ALL, FOREVER, 0);
    packet("p-skip-ready-packet", port, 300);
    start1("p-skip-pend", &reqs[0], afd, a, 0x01, FOREVER, 0);
    send(c, "k", 1, 0);
    packet("p-skip-pend-packet", port, 1000);
    recv(a, buf, sizeof buf, 0);

    /* The device closed, and the socket closed, under a poll. */
    afd3 = show_open("p-open3", L"\\Device\\Afd\\Mio", 0, FILE_OPEN, 0, 1);
    CreateIoCompletionPort(afd3, port, 0x79, 0);
    start1("p-close-afd", &reqs[0], afd3, a, 0x01, FOREVER, 0);
    SetLastError(0);
    ok = CloseHandle(afd3);
    gle = GetLastError();
    printf("p-close-afd-call ok=%d gle=%lu\n", ok, ok ? 0 : gle);
    packet("p-close-afd-packet", port, 300);
    printf("p-close-afd-after");
    show_req(&reqs[0]);
    printf("\n");
    start1("p-close-socket", &reqs[0], afd, a, 0x01, FOREVER, 0);
    closesocket(a);
    packet("p-close-socket-packet", port, 1000);
    start1("p-closed-peer", &reqs[1], afd, c, 0x19, FOREVER, 0);
    packet("p-closed-peer-packet", port, 1000);
    closesocket(c);
    drain("p-close", port);

    full(sync, afd, port, l);
    closesocket(l2);
    CloseHandle(afd2);
    CloseHandle(afd);
    CloseHandle(port);
}

static int apc_calls;
static PVOID apc_ctx;
static PIO_STATUS_BLOCK apc_io;
static ULONG apc_reserved;

static VOID NTAPI on_apc(PVOID ctx, PIO_STATUS_BLOCK io, ULONG reserved)
{
    apc_calls++;
    apc_ctx = ctx;
    apc_io = io;
    apc_reserved = reserved;
}

static void show_apc(const char *label, DWORD slept, const REQ *r)
{
    printf("%s slept=%lu calls=%d", label, slept, apc_calls);
    if (apc_calls)
        printf(" ctx=0x%lx io-same=%d reserved=%lu", (unsigned long)(ULONG_PTR)apc_ctx, apc_io == IOSB(r), apc_reserved);
    show_req(r);
    printf("\n");
    apc_calls = 0;
}

/* Polls that pend on a handle bound to no port: an event, a routine. */
static void events(SOCKET l)
{
    HANDLE afd, ev;
    SOCKET c, a;
    DWORD w;
    char buf[64];

    afd = show_open("e-open", L"\\Device\\Afd\\Mio", 0, FILE_OPEN, 0, 1);
    if (!afd)
        return;
    ev = CreateEventA(NULL, TRUE, FALSE, NULL);
    pair(l, &c, &a);

    start("e-event", &reqs[0], afd, ev, NULL, NULL, &a, 1, 0x01, FOREVER, 0);
    w = WaitForSingleObject(ev, 50);
    printf("e-event-before wait=%lu\n", w);
    send(c, "1", 1, 0);
    w = WaitForSingleObject(ev, 1000);
    printf("e-event-after wait=%lu", w);
    show_req(&reqs[0]);
    printf("\n");
    start("e-event-ready", &reqs[0], afd, ev, NULL, NULL, &a, 1, 0x01, FOREVER, 0);
    w = WaitForSingleObject(ev, 0);
    printf("e-event-ready-after wait=%lu\n", w);
    recv(a, buf, sizeof buf, 0);
    start("e-event-reset", &reqs[0], afd, ev, NULL, NULL, &a, 1, 0x01, FOREVER, 0);
    w = WaitForSingleObject(ev, 0);
    printf("e-event-reset-after wait=%lu\n", w);
    cancel("e-cancel-call", afd, IOSB(&reqs[0]));
    w = WaitForSingleObject(ev, 300);
    printf("e-cancel-after wait=%lu", w);
    show_req(&reqs[0]);
    printf("\n");
    start("e-timeout", &reqs[0], afd, ev, NULL, NULL, &a, 1, 0x01, MS50, 0);
    w = WaitForSingleObject(ev, 1000);
    printf("e-timeout-after wait=%lu", w);
    show_req(&reqs[0]);
    printf("\n");

    start("e-plain", &reqs[0], afd, NULL, NULL, NULL, &a, 1, 0x01, FOREVER, 0);
    w = WaitForSingleObject(afd, 50);
    printf("e-plain-before wait=%lu\n", w);
    send(c, "2", 1, 0);
    w = WaitForSingleObject(afd, 1000);
    printf("e-plain-after wait=%lu", w);
    show_req(&reqs[0]);
    printf("\n");
    recv(a, buf, sizeof buf, 0);

    start("e-apc", &reqs[0], afd, NULL, on_apc, (PVOID)(ULONG_PTR)0x4242, &a, 1, 0x01, FOREVER, 0);
    w = SleepEx(50, TRUE);
    show_apc("e-apc-before", w, &reqs[0]);
    send(c, "3", 1, 0);
    w = SleepEx(1000, TRUE);
    show_apc("e-apc-after", w, &reqs[0]);
    start("e-apc-ready", &reqs[0], afd, NULL, on_apc, (PVOID)(ULONG_PTR)0x4343, &a, 1, 0x01, FOREVER, 0);
    w = SleepEx(100, TRUE);
    show_apc("e-apc-ready-after", w, &reqs[0]);
    recv(a, buf, sizeof buf, 0);
    start("e-apc-cancel", &reqs[0], afd, NULL, on_apc, (PVOID)(ULONG_PTR)0x4444, &a, 1, 0x01, FOREVER, 0);
    cancel("e-apc-cancel-call", afd, IOSB(&reqs[0]));
    w = SleepEx(300, TRUE);
    show_apc("e-apc-cancel-after", w, &reqs[0]);
    start("e-apc-event", &reqs[0], afd, ev, on_apc, (PVOID)(ULONG_PTR)0x4545, &a, 1, 0x01, MS50, 0);
    w = SleepEx(1000, TRUE);
    show_apc("e-apc-event-after", w, &reqs[0]);
    w = WaitForSingleObject(ev, 0);
    printf("e-apc-event-wait wait=%lu\n", w);

    closesocket(c);
    closesocket(a);
    CloseHandle(ev);
    CloseHandle(afd);
}

/* A socket as the device, as libuv polls (a socket of its own bound to
 * the port, the OVERLAPPED's first two fields the IO_STATUS_BLOCK). */
static void sockets(SOCKET l)
{
    HANDLE port, afd;
    SOCKET peer, c, a, u, plain;
    struct sockaddr_in addr;
    BOOL ok;
    DWORD gle;
    char buf[64];

    port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 0);
    peer = WSASocketW(AF_INET, SOCK_STREAM, IPPROTO_TCP, NULL, 0, WSA_FLAG_OVERLAPPED);
    CreateIoCompletionPort((HANDLE)peer, port, 0x55, 0);
    pair(l, &c, &a);

    start1("s-ready", &reqs[0], (HANDLE)peer, c, ALL, FOREVER, 1);
    packet("s-ready-packet", port, 300);
    start1("s-pend", &reqs[0], (HANDLE)peer, a, 0x19, FOREVER, 1);
    packet("s-pend-none", port, 50);
    send(c, "p", 1, 0);
    packet("s-pend-packet", port, 1000);
    recv(a, buf, sizeof buf, 0);

    /* libuv's two requests: the second, exclusive too, ends the first. */
    start1("s-excl-first", &reqs[0], (HANDLE)peer, a, 0x19, FOREVER, 1);
    start1("s-excl-second", &reqs[1], (HANDLE)peer, a, 0x104, FOREVER, 1);
    packet("s-excl-packet1", port, 300);
    packet("s-excl-packet2", port, 300);
    drain("s-excl", port);
    start1("s-excl-idle-first", &reqs[0], (HANDLE)peer, a, 0x19, FOREVER, 1);
    start1("s-excl-idle-second", &reqs[1], (HANDLE)peer, a, 0x18, FOREVER, 1);
    packet("s-excl-idle-packet", port, 300);
    SetLastError(0);
    ok = CancelIoEx((HANDLE)peer, &reqs[1].ov);
    gle = GetLastError();
    printf("s-cancelioex-call ok=%d gle=%lu\n", ok, ok ? 0 : gle);
    packet("s-cancelioex-packet", port, 300);
    SetLastError(0);
    ok = CancelIoEx((HANDLE)peer, &reqs[0].ov);
    gle = GetLastError();
    printf("s-cancelioex-first ok=%d gle=%lu\n", ok, ok ? 0 : gle);
    drain("s-cancelioex", port);

    /* Another kind of socket through it, and a socket polling itself. */
    u = socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP);
    loopback(&addr);
    bind(u, (const struct sockaddr *)&addr, sizeof addr);
    start1("s-udp", &reqs[0], (HANDLE)peer, u, ALL, FOREVER, 1);
    packet("s-udp-packet", port, 300);
    closesocket(u);
    CreateIoCompletionPort((HANDLE)a, port, 0x56, 0);
    start1("s-self", &reqs[0], (HANDLE)a, a, 0x19, FOREVER, 1);
    send(c, "q", 1, 0);
    packet("s-self-packet", port, 1000);
    recv(a, buf, sizeof buf, 0);

    /* The target closed under a poll made through another socket. */
    start1("s-target-closed", &reqs[0], (HANDLE)peer, a, 0x19, FOREVER, 1);
    closesocket(a);
    packet("s-target-closed-packet", port, 1000);
    closesocket(c);
    drain("s-target-closed", port);

    /* Through the device: a socket made without overlapped I/O polled. */
    afd = show_open("s-open", L"\\Device\\Afd\\otw", 0, FILE_OPEN, FILE_SYNCHRONOUS_IO_NONALERT, 1);
    plain = WSASocketW(AF_INET, SOCK_STREAM, IPPROTO_TCP, NULL, 0, 0);
    if (afd)
        spoll("s-plain-fresh", afd, plain, ALL);
    closesocket(plain);
    if (afd)
        CloseHandle(afd);
    closesocket(peer);
    CloseHandle(port);
}

/* Two polls of one socket under way together, neither exclusive: which
 * of them an event ends. And a routine on a handle bound to a port. */
static void twos(SOCKET l)
{
    HANDLE port, afd, afd2;
    SOCKET c, a, c2, a2;
    char buf[64];

    port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 0);
    afd = show_open("t-open", L"\\Device\\Afd\\Mio", 0, FILE_OPEN, 0, 1);
    afd2 = show_open("t-open2", L"\\Device\\Afd\\Mio", 0, FILE_OPEN, 0, 1);
    if (!afd || !afd2)
        return;
    CreateIoCompletionPort(afd, port, 0x77, 0);
    CreateIoCompletionPort(afd2, port, 0x78, 0);
    pair(l, &c, &a);

    start1("t-data-first", &reqs[0], afd, a, 0x01, FOREVER, 0);
    start1("t-data-second", &reqs[1], afd, a, 0x01, FOREVER, 0);
    send(c, "1", 1, 0);
    packet("t-data-packet1", port, 1000);
    packet("t-data-packet2", port, 300);
    send(c, "2", 1, 0);
    packet("t-data-more", port, 300);
    start1("t-data-third", &reqs[2], afd, a, 0x01, FOREVER, 0);
    packet("t-data-third-packet1", port, 300);
    packet("t-data-third-packet2", port, 300);
    recv(a, buf, sizeof buf, 0);
    cancel("t-data-cancel", afd, NULL);
    drain("t-data", port);

    start1("t-masks-first", &reqs[0], afd, a, 0x08, FOREVER, 0);
    start1("t-masks-second", &reqs[1], afd, a, 0x01, FOREVER, 0);
    start1("t-masks-third", &reqs[2], afd, a, 0x09, FOREVER, 0);
    send(c, "3", 1, 0);
    packet("t-masks-packet1", port, 1000);
    packet("t-masks-packet2", port, 300);
    shutdown(c, SD_SEND);
    packet("t-masks-fin1", port, 1000);
    packet("t-masks-fin2", port, 300);
    recv(a, buf, sizeof buf, 0);
    cancel("t-masks-cancel", afd, NULL);
    drain("t-masks", port);
    closesocket(c);
    closesocket(a);

    start1("t-afds-first", &reqs[0], afd, l, 0x80, FOREVER, 0);
    start1("t-afds-second", &reqs[1], afd2, l, 0x80, FOREVER, 0);
    c = tcp();
    connect(c, (const struct sockaddr *)&listener_addr, sizeof listener_addr);
    packet("t-afds-packet1", port, 1000);
    packet("t-afds-packet2", port, 300);
    c2 = tcp();
    connect(c2, (const struct sockaddr *)&listener_addr, sizeof listener_addr);
    packet("t-afds-more", port, 300);
    a = accept(l, NULL, NULL);
    a2 = accept(l, NULL, NULL);
    cancel("t-afds-cancel", afd, NULL);
    cancel("t-afds-cancel2", afd2, NULL);
    drain("t-afds", port);

    /* Newest first, as the cancelling of all showed? Three, then one event. */
    start1("t-three-first", &reqs[0], afd, a, 0x01, FOREVER, 0);
    start1("t-three-second", &reqs[1], afd, a, 0x01, FOREVER, 0);
    start1("t-three-third", &reqs[2], afd, a, 0x01, FOREVER, 0);
    send(c, "4", 1, 0);
    packet("t-three-packet1", port, 1000);
    packet("t-three-packet2", port, 300);
    packet("t-three-packet3", port, 300);
    recv(a, buf, sizeof buf, 0);
    cancel("t-three-cancel", afd, NULL);
    drain("t-three", port);

    start("t-apc-port", &reqs[0], afd, NULL, on_apc, (PVOID)(ULONG_PTR)0x4646, &a, 1, 0x01, FOREVER, 0);
    send(c, "5", 1, 0);
    {
        DWORD w = SleepEx(300, TRUE);
        show_apc("t-apc-port-after", w, &reqs[0]);
    }
    drain("t-apc-port", port);
    recv(a, buf, sizeof buf, 0);
    cancel("t-apc-port-cancel", afd, NULL);
    drain("t-apc-port-cancel", port);

    closesocket(c);
    closesocket(a);
    closesocket(c2);
    closesocket(a2);
    CloseHandle(afd);
    CloseHandle(afd2);
    CloseHandle(port);
}

/* Which poll an event ends, by their masks and their order: one poll
 * whose mask the event is not in, two with different masks, and the one
 * left when the next event comes. */
static void orders(SOCKET l)
{
    HANDLE port, afd, afd2;
    SOCKET c, a, c2, a2;
    char buf[64];

    port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 0);
    afd = show_open("o-open", L"\\Device\\Afd\\Mio", 0, FILE_OPEN, 0, 1);
    afd2 = show_open("o-open2", L"\\Device\\Afd\\Mio", 0, FILE_OPEN, 0, 1);
    if (!afd || !afd2)
        return;
    CreateIoCompletionPort(afd, port, 0x77, 0);
    CreateIoCompletionPort(afd2, port, 0x78, 0);
    pair(l, &c, &a);
    pair(l, &c2, &a2);

    /* One poll, the event outside its mask; then the one in it. */
    start1("o-one", &reqs[0], afd, a, 0x08, FOREVER, 0);
    send(c, "1", 1, 0);
    packet("o-one-data", port, 300);
    recv(a, buf, sizeof buf, 0);
    send(c, "2", 1, 0);
    packet("o-one-data-again", port, 300);
    cancel("o-one-cancel", afd, NULL);
    drain("o-one", port);
    recv(a, buf, sizeof buf, 0);

    /* The older one's mask does not have the event, the newer one's does. */
    start1("o-newer-first", &reqs[0], afd, a, 0x08, FOREVER, 0);
    start1("o-newer-second", &reqs[1], afd, a, 0x01, FOREVER, 0);
    send(c, "3", 1, 0);
    packet("o-newer-packet1", port, 1000);
    packet("o-newer-packet2", port, 300);
    recv(a, buf, sizeof buf, 0);
    cancel("o-newer-cancel", afd, NULL);
    drain("o-newer", port);

    /* The older one ended by data: the newer one at the next data. */
    start1("o-next-first", &reqs[0], afd, a, 0x01, FOREVER, 0);
    start1("o-next-second", &reqs[1], afd, a, 0x01, FOREVER, 0);
    send(c, "4", 1, 0);
    packet("o-next-packet1", port, 1000);
    packet("o-next-packet2", port, 300);
    recv(a, buf, sizeof buf, 0);
    send(c, "5", 1, 0);
    packet("o-next-again1", port, 1000);
    packet("o-next-again2", port, 300);
    recv(a, buf, sizeof buf, 0);
    cancel("o-next-cancel", afd, NULL);
    drain("o-next", port);

    /* Two sockets, a poll each. */
    start1("o-sockets-first", &reqs[0], afd, a, 0x01, FOREVER, 0);
    start1("o-sockets-second", &reqs[1], afd, a2, 0x01, FOREVER, 0);
    send(c2, "6", 1, 0);
    packet("o-sockets-packet1", port, 1000);
    packet("o-sockets-none", port, 100);
    send(c, "7", 1, 0);
    packet("o-sockets-packet2", port, 1000);
    recv(a, buf, sizeof buf, 0);
    recv(a2, buf, sizeof buf, 0);
    drain("o-sockets", port);

    /* Through two handles of the device. */
    start1("o-afds-first", &reqs[0], afd, a, 0x01, FOREVER, 0);
    start1("o-afds-second", &reqs[1], afd2, a, 0x01, FOREVER, 0);
    send(c, "8", 1, 0);
    packet("o-afds-packet1", port, 1000);
    packet("o-afds-packet2", port, 300);
    recv(a, buf, sizeof buf, 0);
    send(c, "9", 1, 0);
    packet("o-afds-again1", port, 1000);
    packet("o-afds-again2", port, 300);
    recv(a, buf, sizeof buf, 0);
    cancel("o-afds-cancel", afd, NULL);
    cancel("o-afds-cancel2", afd2, NULL);
    drain("o-afds", port);

    /* The peer's FIN with the data before it read, and unread. */
    start1("o-fin-first", &reqs[0], afd, a, 0x01, FOREVER, 0);
    start1("o-fin-second", &reqs[1], afd, a, 0x08, FOREVER, 0);
    shutdown(c, SD_SEND);
    packet("o-fin-packet1", port, 1000);
    packet("o-fin-packet2", port, 300);
    cancel("o-fin-cancel", afd, NULL);
    drain("o-fin", port);
    start1("o-fin-unread", &reqs[0], afd, a2, 0x08, FOREVER, 0);
    send(c2, "u", 1, 0);
    packet("o-fin-unread-data", port, 300);
    shutdown(c2, SD_SEND);
    packet("o-fin-unread-packet", port, 1000);
    cancel("o-fin-unread-cancel", afd, NULL);
    drain("o-fin-unread", port);

    closesocket(c);
    closesocket(a);
    closesocket(c2);
    closesocket(a2);
    CloseHandle(afd);
    CloseHandle(afd2);
    CloseHandle(port);
}

int main(void)
{
    WSADATA wsa;
    HANDLE sync;
    SOCKET l;
    setvbuf(stdout, NULL, _IONBF, 0);
    if (WSAStartup(MAKEWORD(2, 2), &wsa) != 0)
        return 1;
    cancel_io = (CANCEL)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtCancelIoFileEx");
    printf("sizes info=%lu handle=%lu one=%lu iosb=%lu\n", (unsigned long)sizeof(PI), (unsigned long)sizeof(PH), INSIZE(1), (unsigned long)sizeof(IO_STATUS_BLOCK));
    opens();
    l = tcp_listener(&listener_addr);
    bases(l);
    sync = show_open("states-open", L"\\Device\\Afd\\otw", 0, FILE_OPEN, FILE_SYNCHRONOUS_IO_NONALERT, 1);
    if (sync) {
        states(sync, l);
        ports(sync, l);
        events(l);
        sockets(l);
        twos(l);
        orders(l);
        CloseHandle(sync);
    }
    closesocket(l);
    WSACleanup();
    printf("done\n");
    return 0;
}
