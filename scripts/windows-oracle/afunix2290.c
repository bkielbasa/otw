/* AF_UNIX stream sockets, round of #2290: a send to a peer that shut its
   sending side and then closed, against one that only closed, and the
   small cases left over from #2199. Prints numbers and error codes only.
   cl /nologo /W3 afunix2290.c ws2_32.lib */
#define _WINSOCK_DEPRECATED_NO_WARNINGS
#include <winsock2.h>
#include <afunix.h>
#include <mswsock.h>
#include <windows.h>
#include <stdio.h>
#include <string.h>

#define PATH "h"

static SOCKET L;
static LPFN_ACCEPTEX accept_ex;
static LPFN_TRANSMITFILE transmit_file;

static int mk(SOCKADDR_UN *a, const char *path)
{
    memset(a, 0, sizeof *a);
    a->sun_family = AF_UNIX;
    memcpy(a->sun_path, path, strlen(path));
    return (int)sizeof *a;
}

static SOCKET unix_socket(DWORD flags)
{
    return WSASocketW(AF_UNIX, SOCK_STREAM, 0, NULL, 0, flags);
}

static SOCKET listener(const char *path)
{
    SOCKADDR_UN a;
    SOCKET l = unix_socket(WSA_FLAG_OVERLAPPED);
    int len = mk(&a, path);
    DeleteFileA(path);
    bind(l, (SOCKADDR *)&a, len);
    listen(l, 8);
    return l;
}

static int connect_to(SOCKET s, const char *path)
{
    SOCKADDR_UN a;
    int len = mk(&a, path);
    return connect(s, (SOCKADDR *)&a, len);
}

static void timeout(SOCKET s)
{
    DWORD ms = 500;
    setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, (char *)&ms, sizeof ms);
}

static void pair(DWORD flags, SOCKET *c, SOCKET *a)
{
    *c = unix_socket(flags);
    connect_to(*c, PATH);
    *a = accept(L, NULL, NULL);
    timeout(*c);
    timeout(*a);
}

/* One send by the way named, printed `ret/err` (`ok/gle` for WriteFile);
   a pending one adds `p/ok/err/n` after a wait of 300 ms. */
static void one_send(SOCKET s, int via)
{
    WSABUF wb;
    WSAOVERLAPPED o;
    DWORD n = 0xdead, flags = 0;
    int r, e;
    BOOL ok;

    memset(&o, 0, sizeof o);
    o.hEvent = WSACreateEvent();
    wb.buf = "s";
    wb.len = 1;
    switch (via) {
    case 0:
        r = send(s, "s", 1, 0);
        e = r == SOCKET_ERROR ? WSAGetLastError() : 0;
        printf("%d/%d", r, e);
        break;
    case 1:
    case 2:
        r = WSASend(s, &wb, 1, &n, 0, via == 2 ? &o : NULL, NULL);
        e = r == SOCKET_ERROR ? WSAGetLastError() : 0;
        printf("%d/%d", r, e);
        if (e == WSA_IO_PENDING) {
            WaitForSingleObject(o.hEvent, 300);
            ok = WSAGetOverlappedResult(s, &o, &n, FALSE, &flags);
            printf("p/%d/%d/%lu", ok, ok ? 0 : WSAGetLastError(), n);
        }
        break;
    default:
        ok = WriteFile((HANDLE)s, "s", 1, &n, via == 4 ? &o : NULL);
        e = ok ? 0 : (int)GetLastError();
        printf("%d/%d", ok, e);
        if (e == ERROR_IO_PENDING) {
            WaitForSingleObject(o.hEvent, 300);
            ok = GetOverlappedResult((HANDLE)s, &o, &n, FALSE);
            printf("p/%d/%lu/%lu", ok, ok ? 0 : GetLastError(), n);
        }
        break;
    }
    WSACloseEvent(o.hEvent);
}

static const char *HOW[] = { "close", "send-close", "both-close", "recv-close", "send-only" };
static const char *VIA[] = { "send", "wsasend", "wsasend-ov", "writefile", "writefile-ov" };
static const char *READ[] = { "none", "after", "before", "pend" };

static int drain(SOCKET s)
{
    char b[16];
    int r;
    do
        r = recv(s, b, sizeof b, 0);
    while (r > 0);
    return r == 0 ? 0 : WSAGetLastError();
}

/* `closer`: which side acts, 'a' the accepted one, 'c' the connecting one.
   `sync`: the connecting socket is made without overlapped I/O. */
static void half(char closer, int sync, int how, int cun, int sun, int rd, int via)
{
    SOCKET c, a, x, y; /* x acts, y sends */
    char b[16];
    int r, e, val = 0, len = sizeof val, seen = -1;
    WSAOVERLAPPED o;
    WSABUF wb;
    DWORD got = 0, flags = 0;

    pair(sync ? 0 : WSA_FLAG_OVERLAPPED, &c, &a);
    x = closer == 'a' ? a : c;
    y = closer == 'a' ? c : a;
    memset(&o, 0, sizeof o);
    if (rd == 3) {
        o.hEvent = WSACreateEvent();
        wb.buf = b;
        wb.len = sizeof b;
        WSARecv(y, &wb, 1, &got, &flags, &o, NULL);
    }
    if (cun)
        send(y, "u", 1, 0);
    if (sun)
        send(x, "xy", 2, 0);
    Sleep(10);
    if (how == 1 || how == 4)
        shutdown(x, SD_SEND);
    else if (how == 2)
        shutdown(x, SD_BOTH);
    else if (how == 3)
        shutdown(x, SD_RECEIVE);
    Sleep(10);
    if (rd == 2)
        seen = drain(y);
    if (how != 4)
        closesocket(x);
    Sleep(20);
    if (rd == 1)
        seen = drain(y);
    if (rd == 3) {
        BOOL ok;
        WaitForSingleObject(o.hEvent, 300);
        ok = WSAGetOverlappedResult(y, &o, &got, FALSE, &flags);
        seen = ok ? 0 : WSAGetLastError();
        WSACloseEvent(o.hEvent);
    }
    printf(" %s=", VIA[via]);
    one_send(y, via);
    Sleep(10);
    putchar(',');
    one_send(y, via);
    Sleep(10);
    r = recv(y, b, sizeof b, 0);
    e = r == SOCKET_ERROR ? WSAGetLastError() : 0;
    getsockopt(y, SOL_SOCKET, SO_ERROR, (char *)&val, &len);
    printf(",r%d/%d,o%d,e%d", r, e, val, seen);
    closesocket(y);
    if (how == 4)
        closesocket(x);
}

static void half_line(char closer, int sync, int how, int cun, int sun, int rd)
{
    int via;
    printf("half closer=%c sync=%d how=%s cun=%d sun=%d read=%s", closer, sync, HOW[how], cun, sun, READ[rd]);
    for (via = 0; via < 5; via++)
        half(closer, sync, how, cun, sun, rd, via);
    printf("\n");
    fflush(stdout);
}

static void halves(void)
{
    int side, how, cun, sun, rd;
    L = listener(PATH);
    for (side = 0; side < 3; side++)
        for (how = 0; how < 5; how++)
            for (cun = 0; cun < 2; cun++)
                for (sun = 0; sun < 2; sun++)
                    for (rd = 0; rd < 4; rd++) {
                        /* (Nothing to read before a plain close; and a
                           socket without overlapped I/O that reads from a
                           peer that shut only its receiving side waits past
                           SO_RCVTIMEO.) */
                        if (rd == 2 && (how == 0 || (how == 3 && side == 1)))
                            continue;
                        if (rd == 3 && (cun || sun || side == 1))
                            continue;
                        half_line(side == 2 ? 'c' : 'a', side == 1, how, cun, sun, rd);
                    }
    closesocket(L);
    DeleteFileA(PATH);
}

/* ---- a shutdown with bytes unread, the socket not closed ---- */

static void now(const char *label, SOCKET s, int receive)
{
    char b[16];
    u_long there = 0;
    int r, e;
    if (receive) {
        ioctlsocket(s, FIONREAD, &there);
        r = recv(s, b, sizeof b, 0);
    } else {
        r = send(s, "s", 1, 0);
    }
    e = r == SOCKET_ERROR ? WSAGetLastError() : 0;
    printf(" %s=%d/%d", label, r, e);
    if (receive)
        printf("/%lu", there);
    Sleep(10);
}

/* `how` shutdown's argument on x; `un`: bytes y sent that x has not read;
   `sun`: bytes x sent that y has not read; `first`: what is tried first. */
static void shut_case(char closer, int how, int un, int sun, int first)
{
    SOCKET c, a, x, y;
    WSAOVERLAPPED o;
    WSABUF wb;
    DWORD got = 0, flags = 0;
    char b[16];
    int r;

    pair(WSA_FLAG_OVERLAPPED, &c, &a);
    x = closer == 'a' ? a : c;
    y = closer == 'a' ? c : a;
    memset(&o, 0, sizeof o);
    o.hEvent = WSACreateEvent();
    if (un)
        send(y, "uv", 2, 0);
    if (sun)
        send(x, "xy", 2, 0);
    else if (first == 2) {
        wb.buf = b;
        wb.len = sizeof b;
        WSARecv(y, &wb, 1, &got, &flags, &o, NULL);
    }
    Sleep(10);
    r = shutdown(x, how);
    printf("shut closer=%c how=%d un=%d sun=%d first=%d shut=%d/%d", closer, how, un, sun, first, r, r ? WSAGetLastError() : 0);
    Sleep(20);
    if (!sun && first == 2) {
        DWORD w = WaitForSingleObject(o.hEvent, 100);
        BOOL ok = WSAGetOverlappedResult(y, &o, &got, FALSE, &flags);
        int e = ok ? 0 : WSAGetLastError();
        printf(" pend=%lu/%d/%d", w, ok, e);
    }
    if (first == 1) {
        now("xrecv", x, 1);
        now("xsend", x, 0);
    }
    now("yrecv", y, 1);
    now("ysend", y, 0);
    now("yrecv2", y, 1);
    now("ysend2", y, 0);
    now("xrecv", x, 1);
    now("xsend", x, 0);
    printf("\n");
    closesocket(x);
    closesocket(y);
    WSACloseEvent(o.hEvent);
}

static void shuts(void)
{
    int side, how, un, sun, first;
    L = listener(PATH);
    for (side = 0; side < 2; side++)
        for (how = 0; how < 3; how++)
            for (un = 0; un < 2; un++)
                for (sun = 0; sun < 2; sun++)
                    for (first = 0; first < 3; first++) {
                        if (first == 2 && sun)
                            continue;
                        shut_case(side ? 'c' : 'a', how, un, sun, first);
                    }
    closesocket(L);
    DeleteFileA(PATH);
}

/* ---- two and three AcceptEx under way ---- */

#define ROOM ((DWORD)(sizeof(SOCKADDR_UN) + 16))
static WSAOVERLAPPED OV[4];
static char AB[4][400];

static void packets(const char *label, HANDLE port)
{
    int i;
    printf("%s", label);
    for (i = 0; i < 4; i++) {
        DWORD got = 0xdead, e;
        ULONG_PTR key = 0;
        LPOVERLAPPED done = NULL;
        BOOL ok = GetQueuedCompletionStatus(port, &got, &key, &done, 200);
        e = ok ? 0 : GetLastError();
        if (!done)
            break;
        printf(" %c/%d/%lu/%lu", 'A' + (int)((WSAOVERLAPPED *)done - OV), ok, e, got);
    }
    printf("\n");
}

/* `rooms`: one letter per AcceptEx, f full room, s too short. */
static void accept_order(const char *rooms, int connections)
{
    SOCKET l = listener("ax"), as[4], c[4];
    HANDLE port = CreateIoCompletionPort((HANDLE)l, NULL, 11, 0);
    GUID id = WSAID_ACCEPTEX;
    DWORD n;
    char label[64];
    int i, count = (int)strlen(rooms);

    WSAIoctl(l, SIO_GET_EXTENSION_FUNCTION_POINTER, &id, sizeof id, &accept_ex, sizeof accept_ex, &n, NULL, NULL);
    for (i = 0; i < count; i++) {
        DWORD room = rooms[i] == 'f' ? ROOM : 16, got = 0;
        as[i] = unix_socket(WSA_FLAG_OVERLAPPED);
        memset(&OV[i], 0, sizeof OV[i]);
        accept_ex(l, as[i], AB[i], 0, room, room, &got, &OV[i]);
    }
    for (i = 0; i < connections; i++) {
        c[i] = unix_socket(WSA_FLAG_OVERLAPPED);
        connect_to(c[i], "ax");
        sprintf(label, "accepts rooms=%s connect=%d", rooms, i + 1);
        packets(label, port);
    }
    closesocket(l);
    sprintf(label, "accepts rooms=%s listener-closed", rooms);
    packets(label, port);
    for (i = 0; i < count; i++)
        closesocket(as[i]);
    for (i = 0; i < connections; i++)
        closesocket(c[i]);
    CloseHandle(port);
    DeleteFileA("ax");
}

/* ---- getpeername of an accepted socket ---- */

static void peer_line(const char *label, SOCKET s)
{
    SOCKADDR_UN a;
    int len = sizeof a, r, e;
    memset(&a, 0xCC, sizeof a);
    r = getpeername(s, (SOCKADDR *)&a, &len);
    e = r ? WSAGetLastError() : 0;
    printf(" %s=%d/%d", label, r, e);
    if (!r)
        printf("/len%d/fam%u/b%u", len, a.sun_family, (unsigned char)a.sun_path[0]);
}

/* way: 0 accept, 1 AcceptEx without data, 2 AcceptEx with data.
   client: 0 not bound, 1 bound to the family alone, 2 bound to a path. */
static void peer_case(int way, int client)
{
    SOCKET l = listener("pn"), c = unix_socket(WSA_FLAG_OVERLAPPED), as;
    SOCKADDR_UN a, back;
    DWORD got = 0;
    int len;

    memset(&OV[0], 0, sizeof OV[0]);
    OV[0].hEvent = WSACreateEvent();
    memset(AB[0], 0xCC, sizeof AB[0]);
    mk(&a, "pc");
    DeleteFileA("pc");
    if (client)
        bind(c, (SOCKADDR *)&a, client == 1 ? 2 : (int)sizeof a);
    printf("peername way=%d client=%d", way, client);
    if (way == 0) {
        connect_to(c, "pn");
        memset(&back, 0xCC, sizeof back);
        len = sizeof back;
        as = accept(l, (SOCKADDR *)&back, &len);
        printf(" accept=len%d/fam%u/b%u", len, back.sun_family, (unsigned char)back.sun_path[0]);
    } else {
        as = unix_socket(WSA_FLAG_OVERLAPPED);
        accept_ex(l, as, AB[0], way == 2 ? 16 : 0, ROOM, ROOM, &got, &OV[0]);
        connect_to(c, "pn");
        if (way == 2)
            send(c, "one", 3, 0);
        WaitForSingleObject(OV[0].hEvent, 500);
        peer_line("before-update", as);
        /* way 3: bytes go both ways before the update, as `afunix2199.c`'s
           first AcceptEx did. */
        if (way == 3) {
            char bytes[8];
            send(c, "one", 3, 0);
            timeout(as);
            recv(as, bytes, sizeof bytes, 0);
        }
        setsockopt(as, SOL_SOCKET, SO_UPDATE_ACCEPT_CONTEXT, (char *)&l, sizeof l);
    }
    peer_line("first", as);
    peer_line("again", as);
    printf("\n");
    closesocket(as);
    closesocket(c);
    closesocket(l);
    WSACloseEvent(OV[0].hEvent);
    DeleteFileA("pn");
    DeleteFileA("pc");
}

/* ---- CancelIo and CancelIoEx with nothing under way ---- */

static void cancel_line(const char *label, SOCKET s)
{
    BOOL ok;
    DWORD e;
    SetLastError(0xbeef);
    ok = CancelIo((HANDLE)s);
    e = GetLastError();
    printf("cancel %s io=%d/%lu", label, ok, e);
    SetLastError(0xbeef);
    ok = CancelIoEx((HANDLE)s, NULL);
    e = GetLastError();
    printf(" ioex=%d/%lu\n", ok, e);
}

static void cancels(void)
{
    SOCKET c, a, s;
    char b[8];
    DWORD got = 0, flags = 0, e;
    WSABUF wb;
    WSAOVERLAPPED o;
    BOOL ok;

    L = listener(PATH);
    s = unix_socket(WSA_FLAG_OVERLAPPED);
    cancel_line("unix-fresh", s);
    closesocket(s);
    cancel_line("unix-listener", L);
    pair(WSA_FLAG_OVERLAPPED, &c, &a);
    cancel_line("unix-connected", c);
    cancel_line("unix-accepted", a);
    memset(&o, 0, sizeof o);
    o.hEvent = WSACreateEvent();
    wb.buf = b;
    wb.len = sizeof b;
    WSARecv(a, &wb, 1, &got, &flags, &o, NULL);
    SetLastError(0xbeef);
    ok = CancelIo((HANDLE)a);
    e = GetLastError();
    printf("cancel unix-under-way io=%d/%lu\n", ok, e);
    closesocket(c);
    closesocket(a);
    closesocket(L);
    DeleteFileA(PATH);
    WSACloseEvent(o.hEvent);
    s = socket(AF_INET, SOCK_STREAM, 0);
    cancel_line("tcp-fresh", s);
    closesocket(s);
}

/* ---- TransmitFile ---- */

static void transmit_case(DWORD flags, int with_file, int overlapped)
{
    SOCKET c, a;
    HANDLE f = NULL;
    WSAOVERLAPPED o;
    GUID id = WSAID_TRANSMITFILE;
    DWORD n = 0, got = 0, fl = 0;
    BOOL ok;
    int r, e, i;
    char b[32];

    pair(WSA_FLAG_OVERLAPPED, &c, &a);
    WSAIoctl(c, SIO_GET_EXTENSION_FUNCTION_POINTER, &id, sizeof id, &transmit_file, sizeof transmit_file, &n, NULL, NULL);
    if (with_file)
        f = CreateFileA("tf", GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, FILE_FLAG_SEQUENTIAL_SCAN, NULL);
    memset(&o, 0, sizeof o);
    o.hEvent = WSACreateEvent();
    ok = transmit_file(c, f, 0, 0, overlapped ? &o : NULL, NULL, flags);
    e = ok ? 0 : WSAGetLastError();
    printf("transmit flags=%lu file=%d ov=%d ret=%d/%d", flags, with_file, overlapped, ok, e);
    if (overlapped && (ok || e == WSA_IO_PENDING)) {
        WaitForSingleObject(o.hEvent, 500);
        ok = WSAGetOverlappedResult(c, &o, &got, FALSE, &fl);
        printf(" result=%d/%d/%lu", ok, ok ? 0 : WSAGetLastError(), got);
    }
    Sleep(20);
    printf(" peer=");
    for (i = 0; i < 2; i++) {
        r = recv(a, b, sizeof b, 0);
        printf("%s%d/%d", i ? "," : "", r, r == SOCKET_ERROR ? WSAGetLastError() : 0);
    }
    r = send(c, "s", 1, 0);
    printf(" send=%d/%d", r, r == SOCKET_ERROR ? WSAGetLastError() : 0);
    r = connect_to(c, PATH);
    e = r ? WSAGetLastError() : 0;
    printf(" reconnect=%d/%d", r, e);
    if (!r) {
        SOCKET a2 = accept(L, NULL, NULL);
        r = send(c, "t", 1, 0);
        printf(" then=%d/%d", r, r == SOCKET_ERROR ? WSAGetLastError() : 0);
        closesocket(a2);
    }
    printf("\n");
    closesocket(a);
    closesocket(c);
    if (with_file)
        CloseHandle(f);
    WSACloseEvent(o.hEvent);
}

struct transmit_args {
    DWORD flags;
    int with_file, overlapped;
};

static DWORD WINAPI transmit_thread(void *p)
{
    struct transmit_args *t = p;
    transmit_case(t->flags, t->with_file, t->overlapped);
    return 0;
}

static void transmits(void)
{
    static const DWORD FLAGS[] = { 0, TF_DISCONNECT, TF_REUSE_SOCKET, TF_DISCONNECT | TF_REUSE_SOCKET };
    HANDLE f = CreateFileA("tf", GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    DWORD n;
    int i, file, ov;

    WriteFile(f, "hello", 5, &n, NULL);
    CloseHandle(f);
    L = listener(PATH);
    for (i = 0; i < 4; i++)
        for (file = 0; file < 2; file++)
            for (ov = 0; ov < 2; ov++) {
                /* (On a thread of its own: a call that does not return is
                   left there.) */
                struct transmit_args t = { FLAGS[i], file, ov };
                HANDLE th = CreateThread(NULL, 0, transmit_thread, &t, 0, NULL);
                if (WaitForSingleObject(th, 4000) == WAIT_TIMEOUT) {
                    printf(" hung\n");
                    TerminateThread(th, 1);
                }
                CloseHandle(th);
            }
    closesocket(L);
    DeleteFileA(PATH);
    DeleteFileA("tf");
}

/* ---- overlapped WSARecv with MSG_WAITALL ---- */

static void wait_line(const char *label, SOCKET s, WSAOVERLAPPED *o)
{
    DWORD w = WaitForSingleObject(o->hEvent, 200), got = 0, fl = 0;
    BOOL ok = WSAGetOverlappedResult(s, o, &got, FALSE, &fl);
    int e = ok ? 0 : WSAGetLastError();
    printf(" %s=%lu/%d/%d/%lu", label, w, ok, e, ok || e != WSA_IO_INCOMPLETE ? got : 0);
}

/* what: what the peer does after the first 3 bytes are there.
   before: they are there at the call. */
static void waitall_case(int what, int before, int len, DWORD how)
{
    static const char *WHAT[] = { "rest", "shutdown", "close", "cancel", "own-shutdown", "own-close" };
    SOCKET c, a;
    WSAOVERLAPPED o;
    WSABUF wb;
    DWORD got = 0xdead, flags = how;
    char b[16];
    int r, e;

    pair(WSA_FLAG_OVERLAPPED, &c, &a);
    memset(&o, 0, sizeof o);
    o.hEvent = WSACreateEvent();
    wb.buf = b;
    wb.len = len;
    if (before) {
        send(c, "abc", 3, 0);
        Sleep(20);
    }
    r = WSARecv(a, &wb, 1, &got, &flags, &o, NULL);
    e = r ? WSAGetLastError() : 0;
    printf("waitall len=%d flags=%lu before=%d then=%s call=%d/%d", len, how, before, WHAT[what], r, e);
    if (!r || e == WSA_IO_PENDING) {
        if (!before) {
            wait_line("empty", a, &o);
            send(c, "abc", 3, 0);
        }
        wait_line("partial", a, &o);
        switch (what) {
        case 0: send(c, "defgh", 5, 0); break;
        case 1: shutdown(c, SD_SEND); break;
        case 2: closesocket(c); break;
        case 3: CancelIoEx((HANDLE)a, (LPOVERLAPPED)&o); break;
        case 4: shutdown(a, SD_RECEIVE); break;
        default: closesocket(a); break;
        }
        wait_line("end", a, &o);
    }
    printf("\n");
    closesocket(a);
    closesocket(c);
    WSACloseEvent(o.hEvent);
}

static void waitalls(void)
{
    int what, before;
    L = listener(PATH);
    for (what = 0; what < 6; what++)
        for (before = 0; before < 2; before++)
            waitall_case(what, before, 8, MSG_WAITALL);
    waitall_case(0, 1, 3, MSG_WAITALL);
    waitall_case(0, 1, 0, MSG_WAITALL);
    waitall_case(0, 1, 8, MSG_WAITALL | MSG_PEEK);
    closesocket(L);
    DeleteFileA(PATH);
}

int main(void)
{
    WSADATA wd;
    int way, client;
    static const char *ROOMS[] = { "ff", "fff", "fs", "sf", "fsf", "ss" };
    int i;

    setvbuf(stdout, NULL, _IONBF, 0);
    WSAStartup(MAKEWORD(2, 2), &wd);
    for (i = 0; i < 6; i++)
        accept_order(ROOMS[i], (int)strlen(ROOMS[i]));
    for (way = 0; way < 4; way++)
        for (client = 0; client < 3; client++)
            peer_case(way, client);
    cancels();
    waitalls();
    shuts();
    halves();
    transmits();
    printf("done\n");
    return 0;
}
