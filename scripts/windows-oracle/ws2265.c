/* What Windows answers for WS2_32's rarer calls (#2265), all on the
 * loopback:
 *
 * - acc-*: WSAAccept with its condition callback: what the callback is
 *   given, what CF_ACCEPT, CF_REJECT, CF_DEFER and other answers do to
 *   the call, the connection, the connections behind it and the client,
 *   the address buffer, what is refused, FD_ACCEPT after each.
 * - sd-*, rd-*: WSASendDisconnect and WSARecvDisconnect.
 * - cbn-*: WSAConnectByNameA of localhost.
 * - srv-*: WSAAsyncGetServByName and WSAAsyncGetServByPort: the value,
 *   the message, the SERVENT in the buffer.
 * - ns-*: WSAEnumNameSpaceProvidersA and W.
 * - pcc-*: WSAProviderConfigChange.
 * - bsp-*: getsockopt(SO_BSP_STATE)'s CSADDR_INFO of a socket in each
 *   state, and the room it needs.
 * - share-*: which of the sockets bound to one address and port with
 *   SO_REUSEADDR gets its connections.
 *
 * A port is printed as its relation to a known one, a pointer as an
 * offset or as nonzero.
 *
 * cl /nologo /W3 ws2265.c ws2_32.lib user32.lib
 */
#define _CRT_SECURE_NO_WARNINGS
#define _WINSOCK_DEPRECATED_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <stdio.h>
#include <string.h>

static SOCKET listener;
static struct sockaddr_in listen_name;

static void say(const char *label, long long value)
{
    int error = WSAGetLastError();
    printf("%s ret=%lld wsa=%d\n", label, value, error);
    fflush(stdout);
    WSASetLastError(0);
}

static SOCKET tcp(void) { return WSASocketW(AF_INET, SOCK_STREAM, IPPROTO_TCP, NULL, 0, WSA_FLAG_OVERLAPPED); }

static void listening(void)
{
    int length = sizeof listen_name;
    listener = tcp();
    memset(&listen_name, 0, sizeof listen_name);
    listen_name.sin_family = AF_INET;
    listen_name.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    bind(listener, (struct sockaddr *)&listen_name, sizeof listen_name);
    getsockname(listener, (struct sockaddr *)&listen_name, &length);
    listen(listener, 50);
}

static SOCKET client(void)
{
    DWORD timeout = 2000;
    SOCKET s = tcp();
    if (connect(s, (struct sockaddr *)&listen_name, sizeof listen_name)) printf("client: connect failed %d\n", WSAGetLastError());
    setsockopt(s, SOL_SOCKET, SO_RCVTIMEO, (char *)&timeout, sizeof timeout);
    WSASetLastError(0);
    return s;
}

static void pair(SOCKET *a, SOCKET *b)
{
    DWORD timeout = 2000;
    *a = client();
    *b = accept(listener, NULL, NULL);
    setsockopt(*b, SOL_SOCKET, SO_RCVTIMEO, (char *)&timeout, sizeof timeout);
    WSASetLastError(0);
}

static void nonblocking(SOCKET s, u_long on) { ioctlsocket(s, FIONBIO, &on); }

/* recv of the other end: what became of its connection. */
static void received(const char *label, SOCKET s)
{
    char bytes[16];
    int n;
    memset(bytes, 0, sizeof bytes);
    n = recv(s, bytes, sizeof bytes - 1, 0);
    printf("%s recv=%d wsa=%d bytes=%s\n", label, n, n < 0 ? WSAGetLastError() : 0, n > 0 ? bytes : "-");
    fflush(stdout);
    WSASetLastError(0);
}

/* ---- WSAAccept ---- */

static int answer, calls, verbose;
static DWORD caller_thread;
static struct sockaddr_in expected;

static void buffer(const char *name, LPWSABUF b)
{
    if (!b) printf(" %s=null", name);
    else printf(" %s=%lu/%s", name, b->len, b->buf ? "buf" : "null");
}

static int CALLBACK condition(LPWSABUF caller_id, LPWSABUF caller_data, LPQOS sqos, LPQOS gqos, LPWSABUF callee_id, LPWSABUF callee_data, GROUP *g, DWORD_PTR data)
{
    calls++;
    if (verbose) {
        struct sockaddr_in *from = (struct sockaddr_in *)caller_id->buf, *to = (struct sockaddr_in *)callee_id->buf;
        printf("  callback thread=%s data=%llx", GetCurrentThreadId() == caller_thread ? "caller" : "other", (unsigned long long)data);
        buffer("caller", caller_id);
        buffer("callerdata", caller_data);
        buffer("callee", callee_id);
        buffer("calleedata", callee_data);
        printf(" sqos=%s gqos=%s group=%s", sqos ? "set" : "null", gqos ? "set" : "null", g ? "set" : "null");
        if (g) printf("/%u", *g);
        printf(" from=%d/%s/%s to=%d/%s/%s\n", from->sin_family, from->sin_addr.s_addr == htonl(INADDR_LOOPBACK) ? "loopback" : "other",
               from->sin_port == expected.sin_port ? "client" : "other", to->sin_family, to->sin_addr.s_addr == htonl(INADDR_LOOPBACK) ? "loopback" : "other",
               to->sin_port == listen_name.sin_port ? "listener" : "other");
        fflush(stdout);
    }
    WSASetLastError(1234);
    return answer;
}

static SOCKET waccept(const char *label, int says)
{
    struct sockaddr_in name;
    int length = sizeof name;
    SOCKET s;
    answer = says;
    calls = 0;
    memset(&name, 0x55, sizeof name);
    WSASetLastError(77);
    s = WSAAccept(listener, (struct sockaddr *)&name, &length, condition, 0x1234);
    printf("%s socket=%d wsa=%d calls=%d length=%d family=%x\n", label, s != INVALID_SOCKET, WSAGetLastError(), calls, length, name.sin_family);
    fflush(stdout);
    WSASetLastError(0);
    return s;
}

static void events(const char *label, WSAEVENT event)
{
    WSANETWORKEVENTS n;
    DWORD signaled = WSAWaitForMultipleEvents(1, &event, FALSE, 300, FALSE);
    memset(&n, 0, sizeof n);
    WSAEnumNetworkEvents(listener, event, &n);
    printf("%s signaled=%d events=%lx\n", label, signaled == 0, n.lNetworkEvents);
    fflush(stdout);
    WSASetLastError(0);
}

static void accepting(void)
{
    static const int others[] = { 3, 7, -1 };
    SOCKET a, b, c, s;
    struct sockaddr_in name;
    int length, i;
    WSAEVENT event;

    caller_thread = GetCurrentThreadId();
    listening();
    a = client();
    length = sizeof expected;
    getsockname(a, (struct sockaddr *)&expected, &length);
    verbose = 1;
    s = waccept("acc-accept", CF_ACCEPT);
    verbose = 0;
    send(s, "hi", 2, 0);
    received("acc-accept-client", a);
    closesocket(s); closesocket(a);

    a = client();
    s = WSAAccept(listener, NULL, NULL, NULL, 0);
    say("acc-nocondition", s != INVALID_SOCKET);
    closesocket(s); closesocket(a);

    /* Rejected: the client, and the connection behind it. */
    a = client(); b = client();
    waccept("acc-reject", CF_REJECT);
    received("acc-reject-client", a);
    s = waccept("acc-after-reject", CF_ACCEPT);
    send(s, "b", 1, 0);
    received("acc-after-reject-second", b);
    closesocket(s); closesocket(a); closesocket(b);

    /* Deferred: the same connection again. */
    a = client(); b = client();
    waccept("acc-defer", CF_DEFER);
    waccept("acc-defer-again", CF_DEFER);
    s = accept(listener, NULL, NULL);
    say("acc-after-defer", s != INVALID_SOCKET);
    send(s, "a", 1, 0);
    received("acc-after-defer-first", a);
    c = waccept("acc-after-defer-next", CF_ACCEPT);
    send(c, "b", 1, 0);
    received("acc-after-defer-second", b);
    closesocket(s); closesocket(c); closesocket(a); closesocket(b);

    nonblocking(listener, 1);
    waccept("acc-none", CF_ACCEPT);
    for (i = 0; i < 3; i++) {
        char label[32];
        sprintf(label, "acc-answer%d", others[i]);
        a = client();
        s = waccept(label, others[i]);
        strcat(label, "-next");
        c = waccept(label, CF_ACCEPT);
        if (s != INVALID_SOCKET) closesocket(s);
        if (c != INVALID_SOCKET) closesocket(c);
        strcat(label, "-client");
        received(label, a);
        closesocket(a);
    }

    /* The address: too short, one without the other. */
    a = client();
    answer = CF_ACCEPT; calls = 0;
    length = 8;
    s = WSAAccept(listener, (struct sockaddr *)&name, &length, condition, 0);
    printf("acc-short length=%d calls=%d\n", length, calls);
    say("acc-short", s != INVALID_SOCKET);
    if (s != INVALID_SOCKET) closesocket(s);
    s = accept(listener, NULL, NULL);
    say("acc-short-next", s != INVALID_SOCKET);
    if (s != INVALID_SOCKET) closesocket(s);
    closesocket(a);
    a = client();
    s = WSAAccept(listener, (struct sockaddr *)&name, NULL, condition, 0);
    say("acc-nolength", s != INVALID_SOCKET);
    if (s != INVALID_SOCKET) closesocket(s); else { s = accept(listener, NULL, NULL); say("acc-nolength-next", s != INVALID_SOCKET); closesocket(s); }
    closesocket(a);
    a = client();
    length = 16;
    s = WSAAccept(listener, NULL, &length, condition, 0);
    printf("acc-noname length=%d\n", length);
    say("acc-noname", s != INVALID_SOCKET);
    if (s != INVALID_SOCKET) closesocket(s); else { s = accept(listener, NULL, NULL); closesocket(s); }
    closesocket(a);

    /* FD_ACCEPT after each answer. */
    event = WSACreateEvent();
    WSAEventSelect(listener, event, FD_ACCEPT);
    a = client();
    events("acc-event-one", event);
    waccept("acc-event-defer", CF_DEFER);
    events("acc-event-after-defer", event);
    b = client();
    waccept("acc-event-reject", CF_REJECT);
    events("acc-event-after-reject", event);
    s = waccept("acc-event-accept", CF_ACCEPT);
    events("acc-event-after-accept", event);
    closesocket(s); closesocket(a); closesocket(b);
    WSAEventSelect(listener, NULL, 0);
    WSACloseEvent(event);

    calls = 0;
    s = WSAAccept(INVALID_SOCKET, NULL, NULL, condition, 0);
    say("acc-nosocket", s != INVALID_SOCKET);
    a = tcp();
    s = WSAAccept(a, NULL, NULL, condition, 0);
    say("acc-fresh", s != INVALID_SOCKET);
    memset(&name, 0, sizeof name);
    name.sin_family = AF_INET;
    name.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    bind(a, (struct sockaddr *)&name, sizeof name);
    s = WSAAccept(a, NULL, NULL, condition, 0);
    say("acc-bound", s != INVALID_SOCKET);
    closesocket(a);
    a = socket(AF_INET, SOCK_DGRAM, 0);
    s = WSAAccept(a, NULL, NULL, condition, 0);
    say("acc-udp", s != INVALID_SOCKET);
    closesocket(a);
    nonblocking(listener, 0);
}

/* ---- WSASendDisconnect, WSARecvDisconnect ---- */

static void disconnecting(void)
{
    char bytes[8];
    WSABUF data;
    SOCKET a, b;

    pair(&a, &b);
    say("sd-plain", WSASendDisconnect(a, NULL));
    received("sd-plain-peer", b);
    say("sd-plain-send", send(a, "x", 1, 0));
    say("sd-plain-peer-send", send(b, "back", 4, 0));
    received("sd-plain-own", a);
    say("sd-plain-again", WSASendDisconnect(a, NULL));
    closesocket(a); closesocket(b);

    pair(&a, &b);
    data.len = 3; data.buf = "bye";
    say("sd-data", WSASendDisconnect(a, &data));
    received("sd-data-peer", b);
    closesocket(a); closesocket(b);

    pair(&a, &b);
    data.len = 0; data.buf = NULL;
    say("sd-empty", WSASendDisconnect(a, &data));
    closesocket(a); closesocket(b);

    pair(&a, &b);
    say("rd-plain", WSARecvDisconnect(a, NULL));
    received("rd-plain-own", a);
    say("rd-plain-send", send(a, "on", 2, 0));
    received("rd-plain-peer", b);
    say("rd-plain-again", WSARecvDisconnect(a, NULL));
    say("rd-plain-peer-send", send(b, "late", 4, 0));
    Sleep(100);
    received("rd-plain-own-late", a);
    closesocket(a); closesocket(b);

    pair(&a, &b);
    send(b, "data", 4, 0);
    Sleep(100);
    data.len = sizeof bytes; data.buf = bytes;
    memset(bytes, 0x55, sizeof bytes);
    say("rd-waiting", WSARecvDisconnect(a, &data));
    printf("rd-waiting len=%lu first=%x\n", data.len, bytes[0]);
    received("rd-waiting-own", a);
    closesocket(a); closesocket(b);

    pair(&a, &b);
    shutdown(b, SD_SEND);
    Sleep(100);
    data.len = sizeof bytes; data.buf = bytes;
    say("rd-ended", WSARecvDisconnect(a, &data));
    printf("rd-ended len=%lu\n", data.len);
    closesocket(a); closesocket(b);

    a = tcp();
    say("sd-fresh", WSASendDisconnect(a, NULL));
    say("rd-fresh", WSARecvDisconnect(a, NULL));
    closesocket(a);
    say("sd-listener", WSASendDisconnect(listener, NULL));
    say("rd-listener", WSARecvDisconnect(listener, NULL));
    say("sd-nosocket", WSASendDisconnect(INVALID_SOCKET, NULL));
    say("rd-nosocket", WSARecvDisconnect(INVALID_SOCKET, NULL));
    a = socket(AF_INET, SOCK_DGRAM, 0);
    say("sd-udp-fresh", WSASendDisconnect(a, NULL));
    say("rd-udp-fresh", WSARecvDisconnect(a, NULL));
    connect(a, (struct sockaddr *)&listen_name, sizeof listen_name);
    say("sd-udp", WSASendDisconnect(a, NULL));
    say("sd-udp-send", send(a, "x", 1, 0));
    say("rd-udp", WSARecvDisconnect(a, NULL));
    closesocket(a);
}

/* ---- WSAConnectByNameA ---- */

static void by_name(const char *label, SOCKET s, const char *node, const char *service, DWORD room, struct timeval *timeout, LPWSAOVERLAPPED reserved)
{
    SOCKADDR_STORAGE local, remote;
    struct sockaddr_in *l = (struct sockaddr_in *)&local, *r = (struct sockaddr_in *)&remote, mine;
    DWORD local_length = room, remote_length = room;
    int length = sizeof mine, error, peer;
    BOOL ok;
    memset(&local, 0x55, sizeof local);
    memset(&remote, 0x55, sizeof remote);
    memset(&mine, 0, sizeof mine);
    WSASetLastError(77);
    ok = WSAConnectByNameA(s, node, service, &local_length, (SOCKADDR *)&local, &remote_length, (SOCKADDR *)&remote, timeout, reserved);
    error = WSAGetLastError();
    peer = getpeername(s, (struct sockaddr *)&mine, &length) == 0;
    length = sizeof mine;
    getsockname(s, (struct sockaddr *)&mine, &length);
    printf("%s ok=%d wsa=%d local=%lu/%x/%s remote=%lu/%x/%s connected=%d\n", label, ok, error, local_length, l->sin_family,
           l->sin_port == mine.sin_port && l->sin_addr.s_addr == mine.sin_addr.s_addr ? "own" : "other", remote_length, r->sin_family,
           r->sin_port == listen_name.sin_port && r->sin_addr.s_addr == listen_name.sin_addr.s_addr ? "listener" : "other", peer);
    if (ok) {
        /* The names the socket has, before and after its context is updated. */
        int round;
        for (round = 0; round < 2; round++) {
            int got;
            memset(&mine, 0, sizeof mine);
            length = sizeof mine;
            got = getsockname(s, (struct sockaddr *)&mine, &length);
            printf("%s-names%d sockname=%d/%s/%s local=%s/%s", label, round, got, mine.sin_addr.s_addr == htonl(INADDR_LOOPBACK) ? "loopback" : mine.sin_addr.s_addr ? "other" : "any",
                   mine.sin_port == l->sin_port ? "local" : mine.sin_port ? "other" : "0", l->sin_addr.s_addr == htonl(INADDR_LOOPBACK) ? "loopback" : l->sin_addr.s_addr ? "other" : "any",
                   l->sin_port == mine.sin_port ? "own" : l->sin_port == htons(mine.sin_port) ? "swapped" : l->sin_port ? "other" : "0");
            length = sizeof mine;
            WSASetLastError(0);
            got = getpeername(s, (struct sockaddr *)&mine, &length);
            printf(" peername=%d/%d", got, WSAGetLastError());
            if (!round) printf(" update=%d", setsockopt(s, SOL_SOCKET, 0x7010 /* SO_UPDATE_CONNECT_CONTEXT */, NULL, 0));
            printf("\n");
        }
    }
    fflush(stdout);
    WSASetLastError(0);
}

static void connecting(void)
{
    char port[16], closed[16];
    struct timeval timeout = { 5, 0 };
    struct sockaddr_in name;
    int length = sizeof name;
    WSAOVERLAPPED ov;
    SOCKET s, c;

    sprintf(port, "%d", ntohs(listen_name.sin_port));
    s = tcp(); by_name("cbn-localhost", s, "localhost", port, sizeof(SOCKADDR_STORAGE), &timeout, NULL);
    send(s, "x", 1, 0);
    c = accept(listener, NULL, NULL); received("cbn-localhost-peer", c); closesocket(c);
    by_name("cbn-again", s, "localhost", port, sizeof(SOCKADDR_STORAGE), &timeout, NULL);
    closesocket(s);
    s = tcp(); by_name("cbn-address", s, "127.0.0.1", port, sizeof(SOCKADDR_STORAGE), NULL, NULL); closesocket(s);
    s = tcp(); by_name("cbn-room16", s, "127.0.0.1", port, 16, NULL, NULL); closesocket(s);
    s = tcp(); by_name("cbn-room8", s, "127.0.0.1", port, 8, NULL, NULL); closesocket(s);
    s = tcp();
    WSASetLastError(77);
    say("cbn-nonames", WSAConnectByNameA(s, "127.0.0.1", port, NULL, NULL, NULL, NULL, NULL, NULL));
    closesocket(s);
    s = tcp(); by_name("cbn-nonode", s, NULL, port, sizeof(SOCKADDR_STORAGE), &timeout, NULL); closesocket(s);
    s = tcp(); by_name("cbn-noservice", s, "127.0.0.1", NULL, sizeof(SOCKADDR_STORAGE), &timeout, NULL); closesocket(s);
    s = tcp(); by_name("cbn-badservice", s, "127.0.0.1", "nosuchservice", sizeof(SOCKADDR_STORAGE), &timeout, NULL); closesocket(s);
    s = tcp(); by_name("cbn-badnode", s, "300.300.300.300", port, sizeof(SOCKADDR_STORAGE), &timeout, NULL); closesocket(s);
    memset(&ov, 0, sizeof ov);
    s = tcp(); by_name("cbn-reserved", s, "127.0.0.1", port, sizeof(SOCKADDR_STORAGE), &timeout, &ov); closesocket(s);
    s = tcp(); nonblocking(s, 1); by_name("cbn-nonblocking", s, "127.0.0.1", port, sizeof(SOCKADDR_STORAGE), &timeout, NULL); closesocket(s);
    s = socket(AF_INET, SOCK_DGRAM, 0); by_name("cbn-udp", s, "127.0.0.1", port, sizeof(SOCKADDR_STORAGE), &timeout, NULL); closesocket(s);
    by_name("cbn-nosocket", INVALID_SOCKET, "127.0.0.1", port, sizeof(SOCKADDR_STORAGE), &timeout, NULL);
    /* A port no one listens on. */
    c = tcp();
    memset(&name, 0, sizeof name);
    name.sin_family = AF_INET;
    name.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    bind(c, (struct sockaddr *)&name, sizeof name);
    getsockname(c, (struct sockaddr *)&name, &length);
    sprintf(closed, "%d", ntohs(name.sin_port));
    s = tcp(); by_name("cbn-refused", s, "127.0.0.1", closed, sizeof(SOCKADDR_STORAGE), &timeout, NULL); closesocket(s);
    closesocket(c);
}

/* ---- WSAAsyncGetServByName, WSAAsyncGetServByPort ---- */

#define MESSAGE (WM_USER + 5)

static void message(const char *label, HWND window, HANDLE task, char *buf)
{
    MSG msg;
    int error = WSAGetLastError(), tries;
    printf("%s task=%s wsa=%d", label, task ? "set" : "0", error);
    for (tries = 0; tries < 200; tries++) {
        if (PeekMessageW(&msg, window, MESSAGE, MESSAGE, PM_REMOVE)) {
            SERVENT *e = (SERVENT *)buf;
            printf(" wparam=%s length=%u error=%u", (HANDLE)msg.wParam == task ? "task" : "other", LOWORD(msg.lParam), HIWORD(msg.lParam));
            if (!HIWORD(msg.lParam) && buf) {
                printf(" name=%d/%s proto=%d/%s port=%d aliases=%d", (int)(e->s_name - buf), e->s_name, (int)(e->s_proto - buf), e->s_proto, ntohs(e->s_port), (int)((char *)e->s_aliases - buf));
                if (e->s_aliases[0]) printf("/%d/%s", (int)(e->s_aliases[0] - buf), e->s_aliases[0]);
            }
            break;
        }
        Sleep(10);
    }
    if (tries == 200) printf(" no message");
    printf("\n");
    fflush(stdout);
    WSASetLastError(0);
}

static void services(void)
{
    static char buf[MAXGETHOSTSTRUCT];
    HWND w = CreateWindowExW(0, L"STATIC", L"", 0, 0, 0, 0, 0, NULL, NULL, NULL, NULL);
    HANDLE one, two;
    static const struct { const char *label, *name, *proto; int room; } names[] = {
        { "srv-name-http", "http", "tcp", MAXGETHOSTSTRUCT }, { "srv-name-noproto", "http", NULL, MAXGETHOSTSTRUCT },
        { "srv-name-upper", "HTTP", "TCP", MAXGETHOSTSTRUCT }, { "srv-name-udp", "http", "udp", MAXGETHOSTSTRUCT },
        { "srv-name-unknown", "nosuchservice", "tcp", MAXGETHOSTSTRUCT }, { "srv-name-small", "http", "tcp", 10 }, { "srv-name-zero", "http", "tcp", 0 },
        /* (A NULL name is an access violation in the caller.) */
        { "srv-name-domain", "domain", "udp", MAXGETHOSTSTRUCT }, { "srv-name-smtp", "smtp", "tcp", MAXGETHOSTSTRUCT },
        { "srv-name-telnet", "telnet", "tcp", MAXGETHOSTSTRUCT },
    };
    static const struct { const char *label; int port; const char *proto; int room; } ports[] = {
        { "srv-port-80", 80, "tcp", MAXGETHOSTSTRUCT }, { "srv-port-noproto", 80, NULL, MAXGETHOSTSTRUCT }, { "srv-port-unknown", 6, "tcp", MAXGETHOSTSTRUCT },
        { "srv-port-small", 80, "tcp", 10 }, { "srv-port-25", 25, "tcp", MAXGETHOSTSTRUCT },
    };
    int i;
    for (i = 0; i < sizeof names / sizeof *names; i++) {
        memset(buf, 0x55, sizeof buf);
        WSASetLastError(77);
        message(names[i].label, w, WSAAsyncGetServByName(w, MESSAGE, names[i].name, names[i].proto, buf, names[i].room), buf);
    }
    for (i = 0; i < sizeof ports / sizeof *ports; i++) {
        memset(buf, 0x55, sizeof buf);
        WSASetLastError(77);
        message(ports[i].label, w, WSAAsyncGetServByPort(w, MESSAGE, htons((u_short)ports[i].port), ports[i].proto, buf, ports[i].room), buf);
    }
    /* (No buffer with room said: the process ends in an access violation.) */
    WSASetLastError(77);
    say("srv-name-nowindow", WSAAsyncGetServByName(NULL, MESSAGE, "http", "tcp", buf, sizeof buf) != 0);
    WSASetLastError(77);
    say("srv-name-badwindow", WSAAsyncGetServByName((HWND)(ULONG_PTR)0x7ffffff0, MESSAGE, "http", "tcp", buf, sizeof buf) != 0);
    one = WSAAsyncGetServByName(w, MESSAGE, "http", "tcp", buf, sizeof buf);
    two = WSAAsyncGetServByName(w, MESSAGE, "http", "tcp", buf, sizeof buf);
    printf("srv-tasks different=%d\n", one != two);
    fflush(stdout);
}

/* ---- WSAEnumNameSpaceProviders ---- */

static void name_spaces(void)
{
    static char buf[16384];
    DWORD length = 0, needed;
    int n, i, wide;
    for (wide = 0; wide < 2; wide++) {
        const char *w = wide ? "w" : "a";
        length = 0;
        n = wide ? WSAEnumNameSpaceProvidersW(&length, NULL) : WSAEnumNameSpaceProvidersA(&length, NULL);
        needed = length;
        printf("ns-%s-query ret=%d wsa=%d needed=%s\n", w, n, WSAGetLastError(), length ? "set" : "0");
        WSASetLastError(0);
        length = needed - 1;
        n = wide ? WSAEnumNameSpaceProvidersW(&length, (void *)buf) : WSAEnumNameSpaceProvidersA(&length, (void *)buf);
        printf("ns-%s-short ret=%d wsa=%d same=%d\n", w, n, WSAGetLastError(), length == needed);
        WSASetLastError(77);
        length = sizeof buf;
        n = wide ? WSAEnumNameSpaceProvidersW(&length, (void *)buf) : WSAEnumNameSpaceProvidersA(&length, (void *)buf);
        printf("ns-%s-all count=%d wsa=%d entry=%d length=%s\n", w, n > 0, WSAGetLastError(), (int)sizeof(WSANAMESPACE_INFOA), length == sizeof buf ? "kept" : length == needed ? "needed" : "other");
        for (i = 0; i < n; i++) {
            WSANAMESPACE_INFOW *e = (WSANAMESPACE_INFOW *)buf + i;
            const unsigned char *g = (const unsigned char *)&e->NSProviderId;
            int k, chars = wide ? (int)wcslen(e->lpszIdentifier) : (int)strlen((char *)e->lpszIdentifier);
            if (e->dwNameSpace != 12 && e->dwNameSpace != 15) continue;
            printf("ns-%s-%lu active=%d version=%lu chars=%d first=%s guid=", w, e->dwNameSpace, e->fActive, e->dwVersion, chars, i == 0 && (char *)e->lpszIdentifier - buf == (long long)n * (int)sizeof *e ? "after-entries" : "-");
            for (k = 0; k < 16; k++) printf("%02x", g[k]);
            printf("\n");
        }
        WSASetLastError(77);
        n = wide ? WSAEnumNameSpaceProvidersW(NULL, (void *)buf) : WSAEnumNameSpaceProvidersA(NULL, (void *)buf);
        printf("ns-%s-nolength ret=%d wsa=%d\n", w, n, WSAGetLastError());
        fflush(stdout);
    }
    WSASetLastError(0);
}

/* ---- WSAProviderConfigChange ---- */

static void config_change(void)
{
    HANDLE h = NULL, bad = (HANDLE)(ULONG_PTR)0x7ffffff0, event = CreateEventW(NULL, TRUE, TRUE, NULL);
    WSAOVERLAPPED ov;
    int r;
    DWORD flags;
    memset(&ov, 0, sizeof ov);
    ov.hEvent = event;
    WSASetLastError(77);
    say("pcc-null", WSAProviderConfigChange(NULL, NULL, NULL));
    WSASetLastError(77);
    r = WSAProviderConfigChange(&bad, &ov, NULL);
    say("pcc-bad", r);
    WSASetLastError(77);
    r = WSAProviderConfigChange(&h, NULL, NULL);
    printf("pcc-first ret=%d wsa=%d handle=%s info=%d type=%lu\n", r, WSAGetLastError(), h && h != INVALID_HANDLE_VALUE ? "set" : "none", GetHandleInformation(h, &flags), GetFileType(h));
    WSASetLastError(77);
    r = WSAProviderConfigChange(&h, &ov, NULL);
    say("pcc-second", r);
    printf("pcc-second internal=%lx event=%d wait=%lu\n", (unsigned long)ov.Internal, WaitForSingleObject(event, 0) == 0, WaitForSingleObject(h, 0));
    SetLastError(0);
    r = CancelIo(h);
    Sleep(50);
    printf("pcc-cancel ret=%d gle=%lu internal=%lx event=%d\n", r, GetLastError(), (unsigned long)ov.Internal, WaitForSingleObject(event, 0) == 0);
    memset(&ov, 0, sizeof ov);
    ov.hEvent = event;
    say("pcc-third", WSAProviderConfigChange(&h, &ov, NULL));
    r = CloseHandle(h);
    Sleep(50);
    printf("pcc-close ret=%d internal=%lx info=%lu event=%d\n", r, (unsigned long)ov.Internal, (unsigned long)ov.InternalHigh, WaitForSingleObject(event, 0) == 0);
    /* An OVERLAPPED at the first call. */
    h = NULL;
    memset(&ov, 0, sizeof ov);
    ov.hEvent = event;
    SetEvent(event);
    WSASetLastError(77);
    r = WSAProviderConfigChange(&h, &ov, NULL);
    say("pcc-first-overlapped", r);
    printf("pcc-first-overlapped handle=%s internal=%lx event=%d\n", h ? "set" : "none", (unsigned long)ov.Internal, WaitForSingleObject(event, 0) == 0);
    CloseHandle(h);
    CloseHandle(event);
    fflush(stdout);
}

/* ---- getsockopt(SO_BSP_STATE) ---- */

static void address_of(const char *name, const SOCKET_ADDRESS *a, const char *buf)
{
    const struct sockaddr_in *in = (const struct sockaddr_in *)a->lpSockaddr;
    printf(" %s=", name);
    if (!in) { printf("null/%d", a->iSockaddrLength); return; }
    printf("%d/%d/%d/%s/%s", (int)((const char *)in - buf), a->iSockaddrLength, in->sin_family,
           in->sin_addr.s_addr == htonl(INADDR_LOOPBACK) ? "loopback" : in->sin_addr.s_addr ? "other" : "any",
           !in->sin_port ? "0" : in->sin_port == listen_name.sin_port ? "listener" : "other");
}

static void state_room(const char *label, SOCKET s, int room)
{
    char buf[256];
    CSADDR_INFO *info = (CSADDR_INFO *)buf;
    int length = room, r;
    memset(buf, 0x55, sizeof buf);
    WSASetLastError(0);
    r = getsockopt(s, SOL_SOCKET, 0x1009 /* SO_BSP_STATE */, buf, &length);
    printf("%s ret=%d wsa=%d length=%d", label, r, WSAGetLastError(), length);
    if (!r) {
        address_of("local", &info->LocalAddr, buf);
        address_of("remote", &info->RemoteAddr, buf);
        printf(" type=%d protocol=%d", info->iSocketType, info->iProtocol);
    } else printf(" touched=%d", buf[0] != 0x55);
    printf("\n");
    fflush(stdout);
    WSASetLastError(0);
}

static void states(void)
{
    struct sockaddr_in name;
    SOCKET a, b, u;
    int room;
    static const int rooms[] = { 0, 4, sizeof(CSADDR_INFO) - 1, sizeof(CSADDR_INFO), sizeof(CSADDR_INFO) + 16, sizeof(CSADDR_INFO) + 31, sizeof(CSADDR_INFO) + 32 };
    printf("bsp-size %d\n", (int)sizeof(CSADDR_INFO));
    memset(&name, 0, sizeof name);
    name.sin_family = AF_INET;
    name.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    a = tcp(); state_room("bsp-fresh", a, 256);
    bind(a, (struct sockaddr *)&name, sizeof name); state_room("bsp-bound", a, 256); closesocket(a);
    state_room("bsp-listener", listener, 256);
    pair(&a, &b);
    state_room("bsp-connected", a, 256);
    state_room("bsp-accepted", b, 256);
    for (room = 0; room < 7; room++) {
        char label[32];
        sprintf(label, "bsp-room%d", rooms[room] - (rooms[room] > 4 ? (int)sizeof(CSADDR_INFO) : 0) + (rooms[room] > 4 ? 100 : 0));
        state_room(label, a, rooms[room]);
    }
    closesocket(b); closesocket(a);
    u = socket(AF_INET, SOCK_DGRAM, 0); state_room("bsp-udp-fresh", u, 256);
    bind(u, (struct sockaddr *)&name, sizeof name); state_room("bsp-udp-bound", u, 256);
    connect(u, (struct sockaddr *)&listen_name, sizeof listen_name); state_room("bsp-udp-connected", u, 256); closesocket(u);
}

/* ---- Listeners that share a port (SO_REUSEADDR) ---- */

static SOCKET sharing(struct sockaddr_in *name)
{
    int on = 1, length = sizeof *name;
    SOCKET s = tcp();
    setsockopt(s, SOL_SOCKET, SO_REUSEADDR, (char *)&on, sizeof on);
    if (bind(s, (struct sockaddr *)name, sizeof *name)) printf("sharing: bind failed %d\n", WSAGetLastError());
    getsockname(s, (struct sockaddr *)name, &length);
    nonblocking(s, 1);
    return s;
}

static int connects(const struct sockaddr_in *name, SOCKET *clients, int n)
{
    int i, made = 0;
    for (i = 0; i < n; i++) {
        clients[i] = tcp();
        if (!connect(clients[i], (const struct sockaddr *)name, sizeof *name)) made++;
        else if (!i) printf("  connect failed %d\n", WSAGetLastError());
    }
    Sleep(100);
    WSASetLastError(0);
    return made;
}

static int accepts(SOCKET s)
{
    int n = 0;
    SOCKET a;
    while ((a = accept(s, NULL, NULL)) != INVALID_SOCKET) { closesocket(a); n++; }
    return n;
}

static void fresh_name(struct sockaddr_in *name)
{
    memset(name, 0, sizeof *name);
    name->sin_family = AF_INET;
    name->sin_addr.s_addr = htonl(INADDR_LOOPBACK);
}

static void shares(void)
{
    struct sockaddr_in name;
    SOCKET a, b, c, clients[8];
    int i, made, order;
    for (order = 0; order < 2; order++) {
        fresh_name(&name);
        a = sharing(&name); b = sharing(&name);
        listen(order ? b : a, 10); listen(order ? a : b, 10);
        made = connects(&name, clients, 8);
        i = accepts(a);
        printf("share-two-%s made=%d first=%d second=%d\n", order ? "second-listens-first" : "first-listens-first", made, i, accepts(b));
        for (i = 0; i < 8; i++) closesocket(clients[i]);
        /* The first closed: the second's. A third bound and not listening. */
        closesocket(a);
        c = sharing(&name);
        made = connects(&name, clients, 8);
        printf("share-after-close-%d made=%d second=%d\n", order, made, accepts(b));
        for (i = 0; i < 8; i++) closesocket(clients[i]);
        listen(c, 10);
        made = connects(&name, clients, 8);
        i = accepts(b);
        printf("share-third-%d made=%d second=%d third=%d\n", order, made, i, accepts(c));
        for (i = 0; i < 8; i++) closesocket(clients[i]);
        closesocket(b); closesocket(c);
    }
    /* The first bound does not listen. */
    fresh_name(&name);
    a = sharing(&name); b = sharing(&name);
    listen(b, 10);
    made = connects(&name, clients, 8);
    printf("share-first-bound-only made=%d second=%d\n", made, accepts(b));
    for (i = 0; i < 8; i++) closesocket(clients[i]);
    closesocket(b);
    made = connects(&name, clients, 1);
    printf("share-bound-only made=%d\n", made);
    closesocket(clients[0]);
    closesocket(a);
    fflush(stdout);
}

static void before_startup(void)
{
    DWORD length = 0;
    HANDLE h = NULL;
    char buf[64];
    say("no-accept", WSAAccept(1, NULL, NULL, NULL, 0) != INVALID_SOCKET);
    say("no-senddisconnect", WSASendDisconnect(1, NULL));
    say("no-recvdisconnect", WSARecvDisconnect(1, NULL));
    say("no-connectbyname", WSAConnectByNameA(1, "127.0.0.1", "80", NULL, NULL, NULL, NULL, NULL, NULL));
    say("no-servbyname", WSAAsyncGetServByName(NULL, MESSAGE, "http", "tcp", buf, sizeof buf) != 0);
    say("no-servbyport", WSAAsyncGetServByPort(NULL, MESSAGE, htons(80), "tcp", buf, sizeof buf) != 0);
    say("no-namespaces", WSAEnumNameSpaceProvidersW(&length, NULL));
    say("no-configchange", WSAProviderConfigChange(&h, NULL, NULL));
}

int main(void)
{
    WSADATA data;
    before_startup();
    WSAStartup(MAKEWORD(2, 2), &data);
    WSASetLastError(0);
    accepting();
    /* (Nothing a part left waiting is the next part's.) */
    closesocket(listener);
    listening();
    disconnecting();
    closesocket(listener);
    listening();
    states();
    shares();
    connecting();
    name_spaces();
    services();
    config_change();
    printf("done\n");
    return 0;
}
