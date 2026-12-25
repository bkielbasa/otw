/* AF_UNIX stream sockets with overlapped I/O (#2199): AcceptEx and
 * ConnectEx (what pends, the packets' keys and bytes, the address
 * blocks, the names before and after SO_UPDATE_*_CONTEXT), overlapped
 * WSARecv and WSASend at the end of the stream, on a reset, cancelled,
 * with the socket closed under them and after shutdown, a receive of no
 * bytes, a send its peer has no room for, a completion routine,
 * FILE_SKIP_COMPLETION_PORT_ON_SUCCESS, ReadFile and WriteFile with and
 * without an OVERLAPPED of sockets with and without overlapped I/O, the
 * other extension functions, and what a poll of \Device\Afd reports.
 *
 * Built: cl /nologo /W3 afunix2199.c ws2_32.lib ntdll.lib
 * Run in a fresh folder of its own (paths are relative to it).
 * An OVERLAPPED prints as `st=0x<Internal> n=<InternalHigh>`; a packet as
 * `ok=<GetQueuedCompletionStatus> gle=<its error> got=<bytes> key=<key>
 * ov=<which OVERLAPPED, by the name the probe gave it; none for no
 * packet in 300 ms>`. Addresses print as afunix2175.c's do.
 */
#define WIN32_LEAN_AND_MEAN
#include <winsock2.h>
#include <ws2tcpip.h>
#include <afunix.h>
#include <mswsock.h>
#include <windows.h>
#include <winternl.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>

static void show_bytes(const char *p, int n)
{
    int i;
    putchar('"');
    for (i = 0; i < n; i++) {
        unsigned char c = (unsigned char)p[i];
        if (c == 0)
            fputs("\\0", stdout);
        else if (c < 32 || c > 126 || c == '"' || c == '\\')
            printf("\\x%02x", c);
        else
            putchar(c);
    }
    putchar('"');
}

/* The trailing bytes that repeat are counted: `"abc" +105x\0`. */
static void show_addr(const SOCKADDR_UN *a, int len)
{
    printf(" len=%d", len);
    if (len >= 2)
        printf(" fam=%u", a->sun_family);
    if (len > 2) {
        int n = len - 2, keep;
        if (n > (int)sizeof a->sun_path)
            n = (int)sizeof a->sun_path;
        keep = n;
        while (keep > 1 && a->sun_path[keep - 1] == a->sun_path[n - 1])
            keep--;
        if (n - keep < 4)
            keep = n;
        printf(" path=");
        show_bytes(a->sun_path, keep);
        if (keep < n)
            printf(" +%dx%02x", n - keep, (unsigned char)a->sun_path[n - 1]);
    }
}

static int last(int r) { return r == SOCKET_ERROR ? WSAGetLastError() : 0; }

static void say(const char *label, int r)
{
    int e = last(r);
    printf("%s ret=%d err=%d\n", label, r, e);
}

static void said(const char *label, BOOL ok)
{
    DWORD e = ok ? 0 : GetLastError();
    printf("%s ok=%d err=%lu\n", label, ok, e);
}

static int mk(SOCKADDR_UN *a, const char *path)
{
    size_t n = strlen(path);
    memset(a, 0, sizeof *a);
    a->sun_family = AF_UNIX;
    if (n > sizeof a->sun_path)
        n = sizeof a->sun_path;
    memcpy(a->sun_path, path, n);
    return (int)sizeof *a;
}

static SOCKET unix_socket(void)
{
    return socket(AF_UNIX, SOCK_STREAM, 0);
}

static void timeout(SOCKET s)
{
    DWORD ms = 2000;
    setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, (char *)&ms, sizeof ms);
}

static void name_of(const char *label, SOCKET s, int peer)
{
    SOCKADDR_UN a;
    int r, len = (int)sizeof a;
    memset(&a, 0xCC, sizeof a);
    r = peer ? getpeername(s, (SOCKADDR *)&a, &len) : getsockname(s, (SOCKADDR *)&a, &len);
    printf("%s-%s ret=%d err=%d", label, peer ? "peername" : "sockname", r, last(r));
    if (r == 0)
        show_addr(&a, len);
    printf("\n");
}

static void names(const char *label, SOCKET s)
{
    name_of(label, s, 0);
    name_of(label, s, 1);
}

static int bind_to(SOCKET s, const char *path, int len)
{
    SOCKADDR_UN a;
    mk(&a, path);
    return bind(s, (SOCKADDR *)&a, len);
}

static int connect_to(SOCKET s, const char *path)
{
    SOCKADDR_UN a;
    return connect(s, (SOCKADDR *)&a, mk(&a, path));
}

static SOCKET listener(const char *path)
{
    SOCKET l = unix_socket();
    DeleteFileA(path);
    bind_to(l, path, (int)sizeof(SOCKADDR_UN));
    listen(l, 5);
    return l;
}

/* A listener at `path` and a connected pair: *c the client, *a accepted. */
static SOCKET pair(const char *path, SOCKET *c, SOCKET *a)
{
    SOCKET l = listener(path);
    *c = unix_socket();
    connect_to(*c, path);
    *a = accept(l, NULL, NULL);
    timeout(*c);
    timeout(*a);
    return l;
}

/* The OVERLAPPEDs the probe uses, by name. */
#define OVS 6
static WSAOVERLAPPED OV[OVS];
static const char *OVN[OVS] = { "A", "B", "C", "D", "E", "F" };

static WSAOVERLAPPED *fresh(int i, int event)
{
    HANDLE old = OV[i].hEvent;
    if (old)
        CloseHandle((HANDLE)((ULONG_PTR)old & ~(ULONG_PTR)1));
    memset(&OV[i], 0, sizeof OV[i]);
    if (event)
        OV[i].hEvent = WSACreateEvent();
    return &OV[i];
}

static void state(const char *label, const WSAOVERLAPPED *o)
{
    printf("%s st=0x%lx n=%lu\n", label, (unsigned long)o->Internal, (unsigned long)o->InternalHigh);
}

static void packet(const char *label, HANDLE port)
{
    DWORD got = 0xdead;
    ULONG_PTR key = 0xdead;
    LPOVERLAPPED done = NULL;
    BOOL ok = GetQueuedCompletionStatus(port, &got, &key, &done, 300);
    DWORD e = ok ? 0 : GetLastError();
    const char *which = "none";
    int i;
    for (i = 0; i < OVS; i++)
        if (done == (LPOVERLAPPED)&OV[i])
            which = OVN[i];
    if (done && strcmp(which, "none") == 0)
        which = "other";
    printf("%s ok=%d gle=%lu got=%lu key=%lu ov=%s\n", label, ok, e, got, (unsigned long)key, which);
}

/* WSAGetOverlappedResult without waiting. */
static void result(const char *label, SOCKET s, WSAOVERLAPPED *o)
{
    DWORD got = 0xdead, flags = 0xdead;
    BOOL ok = WSAGetOverlappedResult(s, o, &got, FALSE, &flags);
    int e = ok ? 0 : WSAGetLastError();
    printf("%s ok=%d err=%d got=%lu flags=0x%lx st=0x%lx n=%lu\n", label, ok, e, got, flags, (unsigned long)o->Internal, (unsigned long)o->InternalHigh);
}

static int wsarecv(SOCKET s, char *buf, int len, WSAOVERLAPPED *o, DWORD *got)
{
    WSABUF wb;
    DWORD flags = 0;
    wb.buf = buf; wb.len = len;
    return WSARecv(s, &wb, 1, got, &flags, o, NULL);
}

static int wsasend(SOCKET s, const char *buf, int len, WSAOVERLAPPED *o, DWORD *got)
{
    WSABUF wb;
    wb.buf = (char *)buf; wb.len = len;
    return WSASend(s, &wb, 1, got, 0, o, NULL);
}

static void recv_line(const char *label, SOCKET s, char *buf, int len, WSAOVERLAPPED *o)
{
    DWORD got = 0xdead;
    int r = wsarecv(s, buf, len, o, &got);
    int e = last(r);
    printf("%s ret=%d err=%d got=%lu st=0x%lx n=%lu\n", label, r, e, got, (unsigned long)o->Internal, (unsigned long)o->InternalHigh);
}

static void send_line(const char *label, SOCKET s, const char *buf, int len, WSAOVERLAPPED *o)
{
    DWORD got = 0xdead;
    int r = wsasend(s, buf, len, o, &got);
    int e = last(r);
    printf("%s ret=%d err=%d got=%lu st=0x%lx n=%lu\n", label, r, e, got, (unsigned long)o->Internal, (unsigned long)o->InternalHigh);
}

static void waited(const char *label, WSAOVERLAPPED *o)
{
    DWORD r = WaitForSingleObject(o->hEvent, 300);
    printf("%s wait=%lu st=0x%lx n=%lu\n", label, r, (unsigned long)o->Internal, (unsigned long)o->InternalHigh);
}

static LPFN_ACCEPTEX accept_ex;
static LPFN_GETACCEPTEXSOCKADDRS addrs_ex;
static LPFN_CONNECTEX connect_ex;
static LPFN_DISCONNECTEX disconnect_ex;

#define ROOM ((DWORD)(sizeof(SOCKADDR_UN) + 16))

static void extensions(SOCKET s)
{
    GUID g1 = WSAID_ACCEPTEX, g2 = WSAID_GETACCEPTEXSOCKADDRS, g3 = WSAID_CONNECTEX, g4 = WSAID_DISCONNECTEX;
    GUID g5 = WSAID_TRANSMITFILE, g6 = WSAID_WSARECVMSG, g7 = WSAID_WSASENDMSG, g8 = WSAID_TRANSMITPACKETS;
    void *p = NULL;
    DWORD got = 0xdead;
    int r;
    r = WSAIoctl(s, SIO_GET_EXTENSION_FUNCTION_POINTER, &g1, sizeof g1, &accept_ex, sizeof accept_ex, &got, NULL, NULL); printf("ext-acceptex ret=%d err=%d got=%lu\n", r, last(r), got);
    r = WSAIoctl(s, SIO_GET_EXTENSION_FUNCTION_POINTER, &g2, sizeof g2, &addrs_ex, sizeof addrs_ex, &got, NULL, NULL); say("ext-getacceptexsockaddrs", r);
    r = WSAIoctl(s, SIO_GET_EXTENSION_FUNCTION_POINTER, &g3, sizeof g3, &connect_ex, sizeof connect_ex, &got, NULL, NULL); say("ext-connectex", r);
    r = WSAIoctl(s, SIO_GET_EXTENSION_FUNCTION_POINTER, &g4, sizeof g4, &disconnect_ex, sizeof disconnect_ex, &got, NULL, NULL); say("ext-disconnectex", r);
    r = WSAIoctl(s, SIO_GET_EXTENSION_FUNCTION_POINTER, &g5, sizeof g5, &p, sizeof p, &got, NULL, NULL); say("ext-transmitfile", r);
    r = WSAIoctl(s, SIO_GET_EXTENSION_FUNCTION_POINTER, &g6, sizeof g6, &p, sizeof p, &got, NULL, NULL); say("ext-wsarecvmsg", r);
    r = WSAIoctl(s, SIO_GET_EXTENSION_FUNCTION_POINTER, &g7, sizeof g7, &p, sizeof p, &got, NULL, NULL); say("ext-wsasendmsg", r);
    r = WSAIoctl(s, SIO_GET_EXTENSION_FUNCTION_POINTER, &g8, sizeof g8, &p, sizeof p, &got, NULL, NULL); say("ext-transmitpackets", r);
}

/* The two address blocks of an AcceptEx buffer: what GetAcceptExSockaddrs
 * reads back, and their bytes as they lie (the first 12 and the last 4 of
 * each block). */
static void blocks(const char *label, char *ab, DWORD data, DWORD local, DWORD remote)
{
    SOCKADDR *la = NULL, *ra = NULL;
    int ll = -1, rl = -1;
    DWORD i;
    addrs_ex(ab, data, local, remote, &la, &ll, &ra, &rl);
    printf("%s-local at=%d", label, la ? (int)((char *)la - ab) : -1); if (la && ll >= 0) show_addr((SOCKADDR_UN *)la, ll); printf("\n");
    printf("%s-remote at=%d", label, ra ? (int)((char *)ra - ab) : -1); if (ra && rl >= 0) show_addr((SOCKADDR_UN *)ra, rl); printf("\n");
    printf("%s-raw-local", label);
    for (i = 0; i < 12 && i < local; i++) printf(" %02x", (unsigned char)ab[data + i]);
    printf(" ..");
    for (i = local >= 4 ? local - 4 : 0; i < local; i++) printf(" %02x", (unsigned char)ab[data + i]);
    printf("\n%s-raw-remote", label);
    for (i = 0; i < 12 && i < remote; i++) printf(" %02x", (unsigned char)ab[data + local + i]);
    printf(" ..");
    for (i = remote >= 4 ? remote - 4 : 0; i < remote; i++) printf(" %02x", (unsigned char)ab[data + local + i]);
    printf("\n");
}

static void accepts(void)
{
    SOCKET l, as, c, c2;
    HANDLE port;
    char ab[64 + 2 * 160];
    DWORD got;
    BOOL ok;
    int r;
    WSAOVERLAPPED *o;

    l = listener("ax");
    extensions(l);
    if (!accept_ex || !addrs_ex) {
        printf("accepts skipped\n");
        return;
    }
    port = CreateIoCompletionPort((HANDLE)l, NULL, 11, 0);
    said("ax-port-listener", port != NULL);

    /* nothing waiting: pends; a connection ends it */
    as = unix_socket();
    o = fresh(0, 0);
    memset(ab, 0xCC, sizeof ab);
    got = 0xdead;
    ok = accept_ex(l, as, ab, 0, ROOM, ROOM, &got, o);
    printf("ax-empty ok=%d err=%d got=%lu st=0x%lx\n", ok, ok ? 0 : WSAGetLastError(), got, (unsigned long)o->Internal);
    packet("ax-empty-packet-before", port);
    names("ax-before-connect", as);
    c = unix_socket();
    r = connect_to(c, "ax"); say("ax-connect", r);
    packet("ax-empty-packet", port);
    result("ax-empty-result", l, o);
    blocks("ax-empty", ab, 0, ROOM, ROOM);
    names("ax-before-update", as);
    r = send(c, "one", 3, 0); say("ax-send-before-update", r);
    { char b[8]; timeout(as); r = recv(as, b, sizeof b, 0); printf("ax-recv-before-update ret=%d err=%d\n", r, last(r)); }
    r = setsockopt(as, SOL_SOCKET, SO_UPDATE_ACCEPT_CONTEXT, (char *)&l, sizeof l); say("ax-update", r);
    names("ax-after-update", as);
    r = setsockopt(as, SOL_SOCKET, SO_UPDATE_ACCEPT_CONTEXT, (char *)&l, 2); say("ax-update-short", r);
    r = setsockopt(as, SOL_SOCKET, SO_UPDATE_ACCEPT_CONTEXT, NULL, 0); say("ax-update-null", r);
    { DWORD pid = 0, n = 0xdead; r = WSAIoctl(as, SIO_AF_UNIX_GETPEERPID, NULL, 0, &pid, sizeof pid, &n, NULL, NULL); printf("ax-peerpid ret=%d err=%d same=%d\n", r, last(r), pid == GetCurrentProcessId()); }
    /* the accepted socket and a port of its own */
    said("ax-port-accepted", CreateIoCompletionPort((HANDLE)as, port, 12, 0) != NULL);
    closesocket(as); closesocket(c);

    /* a connection waiting already: does it pend? */
    c = unix_socket();
    connect_to(c, "ax");
    as = unix_socket();
    o = fresh(1, 1);
    memset(ab, 0xCC, sizeof ab);
    got = 0xdead;
    ok = accept_ex(l, as, ab, 0, ROOM, ROOM, &got, o);
    printf("ax-waiting ok=%d err=%d got=%lu st=0x%lx\n", ok, ok ? 0 : WSAGetLastError(), got, (unsigned long)o->Internal);
    waited("ax-waiting-event", o);
    packet("ax-waiting-packet", port);
    closesocket(as); closesocket(c);

    /* a client bound to a path: the remote address */
    c = unix_socket();
    DeleteFileA("ax-cli");
    bind_to(c, "ax-cli", (int)sizeof(SOCKADDR_UN));
    connect_to(c, "ax");
    as = unix_socket();
    o = fresh(0, 0);
    memset(ab, 0xCC, sizeof ab);
    ok = accept_ex(l, as, ab, 0, ROOM, ROOM, &got, o);
    packet("ax-named-packet", port);
    blocks("ax-named", ab, 0, ROOM, ROOM);
    setsockopt(as, SOL_SOCKET, SO_UPDATE_ACCEPT_CONTEXT, (char *)&l, sizeof l);
    names("ax-named", as);
    closesocket(as); closesocket(c);
    printf("ax-cli-file attrs=0x%lx\n", GetFileAttributesA("ax-cli"));
    DeleteFileA("ax-cli");

    /* a client bound to a name that starts with a NUL */
    c = unix_socket();
    {
        SOCKADDR_UN a;
        memset(&a, 0, sizeof a);
        a.sun_family = AF_UNIX;
        memcpy(a.sun_path + 1, "abs", 3);
        r = bind(c, (SOCKADDR *)&a, (int)sizeof a); say("ax-abstract-bind", r);
    }
    connect_to(c, "ax");
    as = unix_socket();
    o = fresh(0, 0);
    memset(ab, 0xCC, sizeof ab);
    ok = accept_ex(l, as, ab, 0, ROOM, ROOM, &got, o);
    packet("ax-abstract-packet", port);
    blocks("ax-abstract", ab, 0, ROOM, ROOM);
    closesocket(as); closesocket(c);

    /* first data asked for: waits for it */
    as = unix_socket();
    o = fresh(0, 0);
    memset(ab, 0xCC, sizeof ab);
    ok = accept_ex(l, as, ab, 16, ROOM, ROOM, &got, o);
    printf("ax-data ok=%d err=%d\n", ok, ok ? 0 : WSAGetLastError());
    c = unix_socket();
    connect_to(c, "ax");
    packet("ax-data-packet-connected", port);
    send(c, "hello", 5, 0);
    packet("ax-data-packet", port);
    printf("ax-data-bytes "); show_bytes(ab, 8); printf("\n");
    blocks("ax-data", ab, 16, ROOM, ROOM);
    closesocket(as); closesocket(c);

    /* first data asked for, the client closes without sending */
    as = unix_socket();
    o = fresh(0, 0);
    ok = accept_ex(l, as, ab, 16, ROOM, ROOM, &got, o);
    c = unix_socket();
    connect_to(c, "ax");
    closesocket(c);
    packet("ax-data-closed-packet", port);
    state("ax-data-closed", o);
    closesocket(as);

    /* room for the addresses short */
    as = unix_socket();
    o = fresh(0, 0);
    ok = accept_ex(l, as, ab, 0, 32, 32, &got, o);
    printf("ax-room32 ok=%d err=%d\n", ok, ok ? 0 : WSAGetLastError());
    c = unix_socket();
    r = connect_to(c, "ax"); say("ax-room32-connect", r);
    packet("ax-room32-packet", port);
    state("ax-room32", o);
    closesocket(as);
    as = unix_socket();
    o = fresh(0, 0);
    ok = accept_ex(l, as, ab, 0, (DWORD)sizeof(SOCKADDR_UN), (DWORD)sizeof(SOCKADDR_UN), &got, o);
    printf("ax-room110 ok=%d err=%d\n", ok, ok ? 0 : WSAGetLastError());
    packet("ax-room110-packet", port);
    state("ax-room110", o);
    closesocket(as);
    /* (whatever is left waiting is accepted and closed) */
    {
        u_long on = 1;
        SOCKET x;
        ioctlsocket(l, FIONBIO, &on);
        while ((x = accept(l, NULL, NULL)) != INVALID_SOCKET)
            closesocket(x);
        on = 0;
        ioctlsocket(l, FIONBIO, &on);
    }
    closesocket(c);

    /* cancelled; the accept socket closed under it; the listener closed */
    as = unix_socket();
    o = fresh(0, 0);
    ok = accept_ex(l, as, ab, 0, ROOM, ROOM, &got, o);
    said("ax-cancel", CancelIoEx((HANDLE)l, (LPOVERLAPPED)o));
    packet("ax-cancel-packet", port);
    result("ax-cancel-result", l, o);
    said("ax-cancel-again", CancelIoEx((HANDLE)l, (LPOVERLAPPED)o));
    o = fresh(0, 0);
    ok = accept_ex(l, as, ab, 0, ROOM, ROOM, &got, o);
    printf("ax-again ok=%d err=%d\n", ok, ok ? 0 : WSAGetLastError());
    said("ax-cancel-accept-socket", CancelIoEx((HANDLE)as, NULL));
    packet("ax-cancel-accept-socket-packet", port);
    closesocket(as);
    packet("ax-accept-closed-packet", port);
    state("ax-accept-closed", o);

    /* refused: an accept socket bound, connected; a listener not listening */
    as = unix_socket();
    DeleteFileA("ax-b");
    bind_to(as, "ax-b", (int)sizeof(SOCKADDR_UN));
    o = fresh(0, 0);
    ok = accept_ex(l, as, ab, 0, ROOM, ROOM, &got, o);
    printf("ax-bound-accept-socket ok=%d err=%d st=0x%lx\n", ok, ok ? 0 : WSAGetLastError(), (unsigned long)o->Internal);
    if (!ok && WSAGetLastError() == WSA_IO_PENDING) {
        c = unix_socket(); connect_to(c, "ax");
        packet("ax-bound-accept-socket-packet", port);
        names("ax-bound-accept-socket", as);
        closesocket(c);
    }
    closesocket(as);
    DeleteFileA("ax-b");
    {
        SOCKET nl = unix_socket();
        as = unix_socket();
        o = fresh(0, 0);
        ok = accept_ex(nl, as, ab, 0, ROOM, ROOM, &got, o);
        printf("ax-not-listening ok=%d err=%d\n", ok, ok ? 0 : WSAGetLastError());
        closesocket(nl);
        ok = accept_ex(l, (SOCKET)socket(AF_INET, SOCK_STREAM, 0), ab, 0, ROOM, ROOM, &got, fresh(1, 0));
        printf("ax-tcp-accept-socket ok=%d err=%d\n", ok, ok ? 0 : WSAGetLastError());
        closesocket(as);
    }

    /* two AcceptEx under way, two connections: the order */
    as = unix_socket();
    c2 = unix_socket();
    accept_ex(l, as, ab, 0, ROOM, ROOM, &got, fresh(0, 0));
    accept_ex(l, c2, ab + 300, 0, 16, 16, &got, fresh(1, 0));
    c = unix_socket(); connect_to(c, "ax");
    packet("ax-two-first", port);
    closesocket(c);
    closesocket(l);
    packet("ax-listener-closed-packet", port);
    state("ax-listener-closed", &OV[1]);
    closesocket(as); closesocket(c2);
    CloseHandle(port);
    DeleteFileA("ax");
}

static void connects(void)
{
    SOCKET l, c, a;
    HANDLE port;
    SOCKADDR_UN to;
    WSAOVERLAPPED *o;
    DWORD got;
    BOOL ok;
    int r;
    char buf[32];

    if (!connect_ex) {
        printf("connects skipped\n");
        return;
    }
    l = listener("cx");
    /* (its accepts never wait: a ConnectEx that connected nobody) */
    {
        u_long on = 1;
        ioctlsocket(l, FIONBIO, &on);
    }
    port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, NULL, 0, 0);

    /* not bound */
    c = unix_socket();
    o = fresh(0, 0);
    ok = connect_ex(c, (SOCKADDR *)&to, mk(&to, "cx"), NULL, 0, NULL, o);
    printf("cx-unbound ok=%d err=%d st=0x%lx\n", ok, ok ? 0 : WSAGetLastError(), (unsigned long)o->Internal);
    closesocket(c);

    /* bound to a path */
    c = unix_socket();
    DeleteFileA("cx-cli");
    r = bind_to(c, "cx-cli", (int)sizeof(SOCKADDR_UN)); say("cx-bind", r);
    CreateIoCompletionPort((HANDLE)c, port, 21, 0);
    o = fresh(0, 0);
    got = 0xdead;
    ok = connect_ex(c, (SOCKADDR *)&to, mk(&to, "cx"), NULL, 0, &got, o);
    printf("cx-bound ok=%d err=%d got=%lu st=0x%lx\n", ok, ok ? 0 : WSAGetLastError(), got, (unsigned long)o->Internal);
    packet("cx-bound-packet", port);
    result("cx-bound-result", c, o);
    names("cx-before-update", c);
    r = send(c, "abc", 3, 0); say("cx-send-before-update", r);
    r = setsockopt(c, SOL_SOCKET, SO_UPDATE_CONNECT_CONTEXT, NULL, 0); say("cx-update", r);
    names("cx-after-update", c);
    a = accept(l, (SOCKADDR *)&to, (r = (int)sizeof to, &r));
    printf("cx-accepted ok=%d", a != INVALID_SOCKET); show_addr(&to, r); printf("\n");
    o = fresh(1, 0);
    ok = connect_ex(c, (SOCKADDR *)&to, mk(&to, "cx"), NULL, 0, NULL, o);
    printf("cx-connected-again ok=%d err=%d\n", ok, ok ? 0 : WSAGetLastError());
    closesocket(a); closesocket(c);
    DeleteFileA("cx-cli");

    /* bound to a name that starts with a NUL (2 bytes: the family alone) */
    c = unix_socket();
    mk(&to, "");
    r = bind(c, (SOCKADDR *)&to, 2); say("cx-bind-unnamed", r);
    CreateIoCompletionPort((HANDLE)c, port, 22, 0);
    o = fresh(0, 0);
    ok = connect_ex(c, (SOCKADDR *)&to, mk(&to, "cx"), "first", 5, &got, o);
    printf("cx-unnamed ok=%d err=%d st=0x%lx\n", ok, ok ? 0 : WSAGetLastError(), (unsigned long)o->Internal);
    packet("cx-unnamed-packet", port);
    a = accept(l, NULL, NULL);
    if (a != INVALID_SOCKET) {
        timeout(a);
        r = recv(a, buf, sizeof buf, 0);
        printf("cx-first-data ret=%d err=%d data=%.*s\n", r, last(r), r > 0 ? r : 0, buf);
        closesocket(a);
    }
    closesocket(c);

    /* to a path nobody listens on, a path not there */
    c = unix_socket();
    mk(&to, "");
    bind(c, (SOCKADDR *)&to, 2);
    CreateIoCompletionPort((HANDLE)c, port, 23, 0);
    o = fresh(0, 0);
    ok = connect_ex(c, (SOCKADDR *)&to, mk(&to, "cx-missing"), NULL, 0, NULL, o);
    printf("cx-missing ok=%d err=%d st=0x%lx\n", ok, ok ? 0 : WSAGetLastError(), (unsigned long)o->Internal);
    packet("cx-missing-packet", port);
    result("cx-missing-result", c, o);
    /* and again, to the listener: the socket connects after a failure? */
    o = fresh(0, 0);
    ok = connect_ex(c, (SOCKADDR *)&to, mk(&to, "cx"), NULL, 0, NULL, o);
    printf("cx-after-missing ok=%d err=%d\n", ok, ok ? 0 : WSAGetLastError());
    packet("cx-after-missing-packet", port);
    closesocket(c);

    /* DisconnectEx */
    if (disconnect_ex) {
        c = unix_socket();
        connect_to(c, "cx");
        a = accept(l, NULL, NULL);
        o = fresh(0, 1);
        ok = disconnect_ex(c, (LPOVERLAPPED)o, 0, 0);
        printf("dx ok=%d err=%d st=0x%lx\n", ok, ok ? 0 : WSAGetLastError(), (unsigned long)o->Internal);
        waited("dx-event", o);
        Sleep(50);
        if (a != INVALID_SOCKET) {
            r = recv(a, buf, sizeof buf, 0); say("dx-peer-recv", r);
        }
        r = send(c, "x", 1, 0); say("dx-send-after", r);
        closesocket(a); closesocket(c);
    }
    {
        u_long on = 1;
        SOCKET x;
        ioctlsocket(l, FIONBIO, &on);
        while ((x = accept(l, NULL, NULL)) != INVALID_SOCKET)
            closesocket(x);
    }
    closesocket(l);
    CloseHandle(port);
    DeleteFileA("cx");
}

static int routine_calls;
static void CALLBACK routine(DWORD error, DWORD bytes, LPWSAOVERLAPPED o, DWORD flags)
{
    routine_calls++;
    printf("routine error=%lu bytes=%lu flags=0x%lx st=0x%lx\n", error, bytes, flags, (unsigned long)o->Internal);
}

static void streams(void)
{
    SOCKET l, c, a;
    HANDLE port;
    WSAOVERLAPPED *o, *o2;
    char buf[64], big[65536];
    DWORD got;
    int r, i;

    memset(big, 'x', sizeof big);

    /* a receive under way: data, a second one behind it, the order */
    l = pair("st", &c, &a);
    port = CreateIoCompletionPort((HANDLE)a, NULL, 31, 0);
    o = fresh(0, 0); o2 = fresh(1, 0);
    recv_line("rv-pend", a, buf, 4, o);
    recv_line("rv-pend-second", a, buf + 8, 4, o2);
    result("rv-pend-result", a, o);
    send(c, "abcdefgh", 8, 0);
    packet("rv-first-packet", port);
    packet("rv-second-packet", port);
    printf("rv-order first=%.4s second=%.4s\n", buf, buf + 8);
    result("rv-done-result", a, o);

    /* done in the call: data there; its packet all the same */
    send(c, "ready", 5, 0);
    Sleep(50);
    o = fresh(0, 0);
    recv_line("rv-ready", a, buf, sizeof buf, o);
    packet("rv-ready-packet", port);
    state("rv-ready-after-packet", o);

    /* no bytes asked for: ends when data comes, the data stays */
    o = fresh(0, 0);
    recv_line("rv-zero-pend", a, buf, 0, o);
    packet("rv-zero-packet-before", port);
    send(c, "zz", 2, 0);
    packet("rv-zero-packet", port);
    o = fresh(0, 0);
    recv_line("rv-zero-ready", a, buf, 0, o);
    packet("rv-zero-ready-packet", port);
    o = fresh(0, 0);
    recv_line("rv-after-zero", a, buf, sizeof buf, o);
    packet("rv-after-zero-packet", port);

    /* cancelled */
    o = fresh(0, 0);
    recv_line("rv-cancel-pend", a, buf, sizeof buf, o);
    said("rv-cancel", CancelIoEx((HANDLE)a, (LPOVERLAPPED)o));
    packet("rv-cancel-packet", port);
    result("rv-cancel-result", a, o);
    said("rv-cancel-nothing", CancelIoEx((HANDLE)a, NULL));
    o = fresh(0, 0);
    recv_line("rv-cancelio-pend", a, buf, sizeof buf, o);
    said("rv-cancelio", CancelIo((HANDLE)a));
    packet("rv-cancelio-packet", port);

    /* FILE_SKIP_COMPLETION_PORT_ON_SUCCESS */
    said("skip-set", SetFileCompletionNotificationModes((HANDLE)a, FILE_SKIP_COMPLETION_PORT_ON_SUCCESS | FILE_SKIP_SET_EVENT_ON_HANDLE));
    o = fresh(0, 0);
    send_line("skip-send", a, "s", 1, o);
    packet("skip-send-packet", port);
    send(c, "q", 1, 0);
    Sleep(50);
    o = fresh(0, 0);
    recv_line("skip-recv-ready", a, buf, sizeof buf, o);
    packet("skip-recv-ready-packet", port);
    o = fresh(0, 0);
    recv_line("skip-recv-pend", a, buf, sizeof buf, o);
    send(c, "q", 1, 0);
    packet("skip-recv-pend-packet", port);
    recv(c, buf, sizeof buf, 0);

    /* the peer shuts its sending side under a receive, and before one */
    o = fresh(0, 0);
    recv_line("fin-pend", a, buf, sizeof buf, o);
    shutdown(c, SD_SEND);
    packet("fin-packet", port);
    result("fin-result", a, o);
    o = fresh(0, 0);
    recv_line("fin-after", a, buf, sizeof buf, o);
    packet("fin-after-packet", port);
    o = fresh(0, 0);
    recv_line("fin-after-zero", a, buf, 0, o);
    packet("fin-after-zero-packet", port);
    o = fresh(0, 0);
    send_line("fin-send-to-shut-peer", a, "ok", 2, o);
    packet("fin-send-packet", port);
    closesocket(a); closesocket(c); closesocket(l);
    packet("closed-idle-packet", port);
    CloseHandle(port);

    /* a reset under a receive: the peer closed with bytes unread */
    l = pair("st", &c, &a);
    port = CreateIoCompletionPort((HANDLE)a, NULL, 32, 0);
    send(a, "unread", 6, 0);
    o = fresh(0, 0);
    recv_line("reset-pend", a, buf, sizeof buf, o);
    closesocket(c);
    packet("reset-packet", port);
    result("reset-result", a, o);
    o = fresh(0, 0);
    recv_line("reset-recv-after", a, buf, sizeof buf, o);
    packet("reset-recv-after-packet", port);
    o = fresh(0, 0);
    send_line("reset-send-after", a, "x", 1, o);
    packet("reset-send-after-packet", port);
    closesocket(a); closesocket(l);
    CloseHandle(port);

    /* the peer closes gracefully under a receive; a send to it after */
    l = pair("st", &c, &a);
    port = CreateIoCompletionPort((HANDLE)a, NULL, 33, 0);
    o = fresh(0, 0);
    recv_line("close-pend", a, buf, sizeof buf, o);
    closesocket(c);
    packet("close-packet", port);
    o = fresh(0, 0);
    send_line("close-send-after", a, "x", 1, o);
    packet("close-send-after-packet", port);
    o = fresh(0, 0);
    send_line("close-send-again", a, "x", 1, o);
    packet("close-send-again-packet", port);
    o = fresh(0, 0);
    recv_line("close-recv-after-send", a, buf, sizeof buf, o);
    packet("close-recv-after-send-packet", port);
    closesocket(a); closesocket(l);
    CloseHandle(port);

    /* its own closesocket under a receive */
    l = pair("st", &c, &a);
    port = CreateIoCompletionPort((HANDLE)a, NULL, 34, 0);
    o = fresh(0, 0);
    recv_line("own-close-pend", a, buf, sizeof buf, o);
    closesocket(a);
    packet("own-close-packet", port);
    state("own-close", o);
    closesocket(c); closesocket(l);
    CloseHandle(port);

    /* its own shutdown: under a receive, then the calls after */
    l = pair("st", &c, &a);
    port = CreateIoCompletionPort((HANDLE)a, NULL, 35, 0);
    o = fresh(0, 0);
    recv_line("shut-recv-pend", a, buf, sizeof buf, o);
    r = shutdown(a, SD_RECEIVE); say("shut-receive", r);
    packet("shut-recv-packet", port);
    state("shut-recv", o);
    o2 = fresh(1, 0);
    recv_line("shut-recv-after", a, buf, sizeof buf, o2);
    packet("shut-recv-after-packet", port);
    r = shutdown(a, SD_SEND); say("shut-send", r);
    o2 = fresh(1, 0);
    send_line("shut-send-after", a, "x", 1, o2);
    packet("shut-send-after-packet", port);
    closesocket(a); closesocket(c); closesocket(l);
    packet("shut-closed-packet", port);
    CloseHandle(port);

    /* sends its peer has no room for */
    l = pair("st", &c, &a);
    port = CreateIoCompletionPort((HANDLE)a, NULL, 36, 0);
    for (i = 0; i < 4; i++) {
        char label[32];
        sprintf(label, "fill-send-%d", i);
        send_line(label, a, big, sizeof big, fresh(i, 0));
    }
    for (i = 0; i < 4; i++)
        packet("fill-packet-before", port);
    {
        int total = 0;
        u_long on = 1;
        ioctlsocket(c, FIONBIO, &on);
        for (i = 0; i < 64; i++) {
            r = recv(c, big, sizeof big, 0);
            if (r <= 0) {
                if (total >= 4 * 65536)
                    break;
                Sleep(10);
                continue;
            }
            total += r;
        }
        printf("fill-read total=%d\n", total);
    }
    for (i = 0; i < 4; i++)
        packet("fill-packet-after", port);
    /* one under way, cancelled */
    {
        u_long on = 0;
        ioctlsocket(c, FIONBIO, &on);
    }
    for (i = 0; i < 4; i++)
        wsasend(a, big, sizeof big, fresh(i, 0), &got);
    state("fill-third", &OV[2]);
    said("fill-cancel", CancelIoEx((HANDLE)a, (LPOVERLAPPED)&OV[3]));
    for (i = 0; i < 4; i++)
        packet("fill-cancel-packet", port);
    closesocket(a);
    for (i = 0; i < 4; i++)
        packet("fill-closed-packet", port);
    closesocket(c); closesocket(l);
    CloseHandle(port);

    /* a completion routine */
    l = pair("st", &c, &a);
    {
        WSABUF wb;
        DWORD flags = 0;
        wb.buf = buf; wb.len = sizeof buf;
        o = fresh(0, 0);
        r = WSARecv(a, &wb, 1, NULL, &flags, o, routine); say("routine-recv-pend", r);
        r = (int)SleepEx(0, TRUE); printf("routine-sleep-before ret=%d calls=%d\n", r, routine_calls);
        send(c, "apc", 3, 0);
        r = (int)SleepEx(300, TRUE); printf("routine-sleep ret=%d calls=%d\n", r, routine_calls);
        wb.buf = "w"; wb.len = 1;
        o = fresh(0, 0);
        r = WSASend(a, &wb, 1, NULL, 0, o, routine); say("routine-send", r);
        r = (int)SleepEx(300, TRUE); printf("routine-send-sleep ret=%d calls=%d\n", r, routine_calls);
        wb.buf = buf; wb.len = sizeof buf;
        o = fresh(0, 0);
        r = WSARecv(a, &wb, 1, NULL, &flags, o, routine); say("routine-recv-close-pend", r);
        closesocket(c);
        r = (int)SleepEx(300, TRUE); printf("routine-close-sleep ret=%d calls=%d\n", r, routine_calls);
    }
    closesocket(a); closesocket(l);

    /* an event, no port: GetOverlappedResult waiting */
    l = pair("st", &c, &a);
    o = fresh(0, 1);
    recv_line("ev-pend", a, buf, sizeof buf, o);
    send(c, "evt", 3, 0);
    {
        DWORD n = 0xdead;
        BOOL ok = GetOverlappedResult((HANDLE)a, (LPOVERLAPPED)o, &n, TRUE);
        printf("ev-result ok=%d gle=%lu n=%lu\n", ok, ok ? 0 : GetLastError(), n);
        printf("ev-wait-handle wait=%lu\n", WaitForSingleObject((HANDLE)a, 0));
    }
    /* a socket of no overlapped I/O with an OVERLAPPED */
    closesocket(a); closesocket(c);
    c = WSASocketW(AF_UNIX, SOCK_STREAM, 0, NULL, 0, 0);
    printf("sync-socket ok=%d\n", c != INVALID_SOCKET);
    connect_to(c, "st");
    a = accept(l, NULL, NULL);
    send(a, "sy", 2, 0);
    Sleep(50);
    o = fresh(0, 1);
    recv_line("sync-wsarecv-ov", c, buf, sizeof buf, o);
    said("sync-port", CreateIoCompletionPort((HANDLE)c, NULL, 1, 0) != NULL);
    closesocket(a); closesocket(c); closesocket(l);
    DeleteFileA("st");
}

static void files(void)
{
    SOCKET l, c, a;
    HANDLE ev = CreateEventA(NULL, TRUE, FALSE, NULL), dup = NULL;
    OVERLAPPED fo;
    DWORD n;
    BOOL ok;
    char buf[32];
    int r;

    /* sockets with overlapped I/O */
    l = pair("fh", &c, &a);
    n = 0xdead;
    ok = WriteFile((HANDLE)c, "w", 1, &n, NULL);
    printf("ov-writefile-none ok=%d gle=%lu n=%lu\n", ok, ok ? 0 : GetLastError(), n);
    n = 0xdead;
    ok = ReadFile((HANDLE)a, buf, sizeof buf, &n, NULL);
    printf("ov-readfile-none ok=%d gle=%lu n=%lu\n", ok, ok ? 0 : GetLastError(), n);
    memset(&fo, 0, sizeof fo); fo.hEvent = ev;
    n = 0xdead;
    ok = WriteFile((HANDLE)c, "file", 4, &n, &fo);
    printf("ov-writefile ok=%d gle=%lu n=%lu st=0x%lx high=%lu\n", ok, ok ? 0 : GetLastError(), n, (unsigned long)fo.Internal, (unsigned long)fo.InternalHigh);
    Sleep(50);
    memset(&fo, 0, sizeof fo); fo.hEvent = ev;
    n = 0xdead;
    ok = ReadFile((HANDLE)a, buf, sizeof buf, &n, &fo);
    printf("ov-readfile-ready ok=%d gle=%lu n=%lu st=0x%lx high=%lu\n", ok, ok ? 0 : GetLastError(), n, (unsigned long)fo.Internal, (unsigned long)fo.InternalHigh);
    memset(&fo, 0, sizeof fo); fo.hEvent = ev;
    ResetEvent(ev);
    n = 0xdead;
    ok = ReadFile((HANDLE)a, buf, sizeof buf, &n, &fo);
    printf("ov-readfile-pend ok=%d gle=%lu n=%lu st=0x%lx\n", ok, ok ? 0 : GetLastError(), n, (unsigned long)fo.Internal);
    n = 0xdead;
    ok = GetOverlappedResult((HANDLE)a, &fo, &n, FALSE);
    printf("ov-readfile-incomplete ok=%d gle=%lu n=%lu\n", ok, ok ? 0 : GetLastError(), n);
    shutdown(c, SD_SEND);
    r = (int)WaitForSingleObject(ev, 300);
    n = 0xdead;
    ok = GetOverlappedResult((HANDLE)a, &fo, &n, FALSE);
    printf("ov-readfile-eof wait=%d ok=%d gle=%lu n=%lu st=0x%lx\n", r, ok, ok ? 0 : GetLastError(), n, (unsigned long)fo.Internal);
    memset(&fo, 0, sizeof fo); fo.hEvent = ev;
    n = 0xdead;
    ok = ReadFile((HANDLE)a, buf, sizeof buf, &n, &fo);
    printf("ov-readfile-after-eof ok=%d gle=%lu n=%lu st=0x%lx\n", ok, ok ? 0 : GetLastError(), n, (unsigned long)fo.Internal);
    printf("filetype=%lu\n", GetFileType((HANDLE)a));
    SetLastError(0);
    n = GetFileSize((HANDLE)a, NULL);
    printf("filesize=%lu gle=%lu\n", n, GetLastError());
    said("flush", FlushFileBuffers((HANDLE)a));
    said("duplicate", DuplicateHandle(GetCurrentProcess(), (HANDLE)a, GetCurrentProcess(), &dup, 0, FALSE, DUPLICATE_SAME_ACCESS));
    if (dup) {
        r = send((SOCKET)dup, "d", 1, 0); say("duplicate-send", r);
        said("duplicate-close", CloseHandle(dup));
        r = send(a, "e", 1, 0); say("send-after-duplicate-closed", r);
    }
    said("closehandle", CloseHandle((HANDLE)a));
    r = send(a, "e", 1, 0); say("send-after-closehandle", r);
    r = closesocket(a); say("closesocket-after-closehandle", r);
    closesocket(c);

    /* a reset under ReadFile */
    c = unix_socket(); connect_to(c, "fh"); a = accept(l, NULL, NULL);
    send(a, "unread", 6, 0);
    memset(&fo, 0, sizeof fo); fo.hEvent = ev;
    ResetEvent(ev);
    ok = ReadFile((HANDLE)a, buf, sizeof buf, &n, &fo);
    closesocket(c);
    r = (int)WaitForSingleObject(ev, 300);
    n = 0xdead;
    ok = GetOverlappedResult((HANDLE)a, &fo, &n, FALSE);
    printf("ov-readfile-reset wait=%d ok=%d gle=%lu n=%lu st=0x%lx\n", r, ok, ok ? 0 : GetLastError(), n, (unsigned long)fo.Internal);
    memset(&fo, 0, sizeof fo); fo.hEvent = ev;
    n = 0xdead;
    ok = ReadFile((HANDLE)a, buf, sizeof buf, &n, &fo);
    printf("ov-readfile-after-reset ok=%d gle=%lu n=%lu\n", ok, ok ? 0 : GetLastError(), n);
    memset(&fo, 0, sizeof fo); fo.hEvent = ev;
    n = 0xdead;
    ok = WriteFile((HANDLE)a, "x", 1, &n, &fo);
    printf("ov-writefile-after-reset ok=%d gle=%lu n=%lu\n", ok, ok ? 0 : GetLastError(), n);
    closesocket(a);

    /* sockets without overlapped I/O */
    c = WSASocketW(AF_UNIX, SOCK_STREAM, 0, NULL, 0, 0);
    connect_to(c, "fh");
    a = accept(l, NULL, NULL);
    n = 0xdead;
    ok = WriteFile((HANDLE)c, "sync", 4, &n, NULL);
    printf("sync-writefile ok=%d gle=%lu n=%lu\n", ok, ok ? 0 : GetLastError(), n);
    send(a, "back", 4, 0);
    Sleep(50);
    n = 0xdead;
    ok = ReadFile((HANDLE)c, buf, sizeof buf, &n, NULL);
    printf("sync-readfile ok=%d gle=%lu n=%lu data=%.*s\n", ok, ok ? 0 : GetLastError(), n, ok ? (int)n : 0, buf);
    send(a, "more", 4, 0);
    Sleep(50);
    memset(&fo, 0, sizeof fo); fo.hEvent = ev;
    ResetEvent(ev);
    n = 0xdead;
    ok = ReadFile((HANDLE)c, buf, sizeof buf, &n, &fo);
    printf("sync-readfile-ov ok=%d gle=%lu n=%lu st=0x%lx high=%lu event=%lu\n", ok, ok ? 0 : GetLastError(), n, (unsigned long)fo.Internal, (unsigned long)fo.InternalHigh, WaitForSingleObject(ev, 0));
    shutdown(a, SD_SEND);
    n = 0xdead;
    ok = ReadFile((HANDLE)c, buf, sizeof buf, &n, NULL);
    printf("sync-readfile-eof ok=%d gle=%lu n=%lu\n", ok, ok ? 0 : GetLastError(), n);
    printf("sync-filetype=%lu\n", GetFileType((HANDLE)c));
    closesocket(a);
    n = 0xdead;
    ok = WriteFile((HANDLE)c, "gone", 4, &n, NULL);
    printf("sync-writefile-closed-peer ok=%d gle=%lu n=%lu\n", ok, ok ? 0 : GetLastError(), n);
    n = 0xdead;
    ok = WriteFile((HANDLE)c, "gone", 4, &n, NULL);
    printf("sync-writefile-reset ok=%d gle=%lu n=%lu\n", ok, ok ? 0 : GetLastError(), n);
    n = 0xdead;
    ok = ReadFile((HANDLE)c, buf, sizeof buf, &n, NULL);
    printf("sync-readfile-reset ok=%d gle=%lu n=%lu\n", ok, ok ? 0 : GetLastError(), n);
    closesocket(c);
    closesocket(l);
    CloseHandle(ev);
    DeleteFileA("fh");
}

/* \Device\Afd's poll, as a program that polls sockets itself asks it. */
typedef struct {
    HANDLE Handle;
    ULONG Events;
    NTSTATUS Status;
} AFD_POLL_HANDLE_INFO;

typedef struct {
    LARGE_INTEGER Timeout;
    ULONG NumberOfHandles;
    ULONG Exclusive;
    AFD_POLL_HANDLE_INFO Handles[1];
} AFD_POLL_INFO;

#define IOCTL_AFD_POLL 0x00012024

static HANDLE afd;

static void afd_poll(const char *label, SOCKET s)
{
    AFD_POLL_INFO in, out;
    IO_STATUS_BLOCK io;
    NTSTATUS st;
    SOCKET base = s;
    DWORD n = 0;
    WSAIoctl(s, SIO_BASE_HANDLE, NULL, 0, &base, sizeof base, &n, NULL, NULL);
    memset(&in, 0, sizeof in);
    memset(&out, 0xCC, sizeof out);
    memset(&io, 0xCC, sizeof io);
    in.Timeout.QuadPart = -500000; /* 50 ms */
    in.NumberOfHandles = 1;
    in.Handles[0].Handle = (HANDLE)base;
    in.Handles[0].Events = 0x1ff;
    st = NtDeviceIoControlFile(afd, NULL, NULL, NULL, &io, IOCTL_AFD_POLL, &in, sizeof in, &out, sizeof out);
    printf("%s base-same=%d st=0x%lx io=0x%lx info=%lu", label, base == s, (unsigned long)st, (unsigned long)io.Status, (unsigned long)io.Information);
    if (st == 0 && io.Information >= 16) {
        printf(" handles=%lu", out.NumberOfHandles);
        if (out.NumberOfHandles == 1)
            printf(" events=0x%lx status=0x%lx", out.Handles[0].Events, (unsigned long)out.Handles[0].Status);
    }
    printf("\n");
}

static void polls(void)
{
    static const WCHAR name[] = L"\\Device\\Afd\\otw";
    UNICODE_STRING us;
    OBJECT_ATTRIBUTES oa;
    IO_STATUS_BLOCK io;
    NTSTATUS st;
    SOCKET l, c, a, t;
    char buf[16];

    us.Buffer = (PWSTR)name;
    us.Length = (USHORT)(sizeof name - sizeof(WCHAR));
    us.MaximumLength = (USHORT)sizeof name;
    InitializeObjectAttributes(&oa, &us, 0, NULL, NULL);
    st = NtCreateFile(&afd, SYNCHRONIZE, &oa, &io, NULL, 0, FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_OPEN, FILE_SYNCHRONOUS_IO_NONALERT, NULL, 0);
    printf("afd-open st=0x%lx\n", (unsigned long)st);
    if (st != 0)
        return;
    l = listener("pl");
    afd_poll("afd-listener-idle", l);
    c = unix_socket();
    afd_poll("afd-fresh", c);
    connect_to(c, "pl");
    afd_poll("afd-listener-pending", l);
    a = accept(l, NULL, NULL);
    afd_poll("afd-connected", c);
    afd_poll("afd-accepted", a);
    send(c, "d", 1, 0);
    Sleep(50);
    afd_poll("afd-data", a);
    recv(a, buf, sizeof buf, 0);
    shutdown(c, SD_SEND);
    Sleep(50);
    afd_poll("afd-peer-fin", a);
    closesocket(c);
    Sleep(50);
    afd_poll("afd-peer-closed", a);
    closesocket(a);
    c = unix_socket(); connect_to(c, "pl"); a = accept(l, NULL, NULL);
    send(c, "unread", 6, 0);
    Sleep(50);
    closesocket(a);
    Sleep(50);
    afd_poll("afd-reset", c);
    closesocket(c);
    c = unix_socket();
    connect_to(c, "pl-missing");
    afd_poll("afd-connect-failed", c);
    closesocket(c);
    /* (a TCP socket beside them, for the same bits) */
    t = socket(AF_INET, SOCK_STREAM, 0);
    afd_poll("afd-tcp-fresh", t);
    closesocket(t);
    closesocket(l);
    CloseHandle(afd);
    DeleteFileA("pl");
}

int main(void)
{
    WSADATA wsa;
    setvbuf(stdout, NULL, _IONBF, 0);
    if (WSAStartup(MAKEWORD(2, 2), &wsa) != 0)
        return 1;
    accepts();
    connects();
    streams();
    files();
    polls();
    printf("done\n");
    WSACleanup();
    return 0;
}
