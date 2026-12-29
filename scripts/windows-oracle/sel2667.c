/* Which events a socket tells again when it is selected again (#2667):
 * WSAEventSelect and WSAAsyncSelect with the same mask, another mask,
 * another event, window or message, after a selection of no events, and
 * from the one call to the other.
 *
 * A line is a scenario and its steps, each with what was told after it:
 *
 *     data | E1.3f > 10:03: | E1.3f > 00:00:
 *
 * Steps: E1.3f is WSAEventSelect(s, event 1, 0x3f), E0.0 the event NULL;
 * A12.3f is WSAAsyncSelect(s, window 1, message 2, 0x3f), A10.0 the
 * message 0. recv1, send1, accept, data (the peer sends), fill (sends
 * until one would block), drain (the peer reads all), conn, bad (connects,
 * bad to a port nobody listens on), recv4, wait (80 ms). A step ending in
 * ~ is not looked at.
 * What was told: whether event 1 and event 2 are signaled; the events
 * WSAEnumNetworkEvents gives when the last selection was WSAEventSelect's
 * (it is given that selection's event); the messages, each as
 * window message . event. An error follows a !.
 *
 * cl /nologo /W3 sel2667.c ws2_32.lib user32.lib */
#define _CRT_SECURE_NO_WARNINGS
#define _WINSOCK_DEPRECATED_NO_WARNINGS
#include <winsock2.h>
#include <mswsock.h>
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>

typedef struct { unsigned short family; char path[108]; } UN;

static HWND g_w[3];
static HANDLE g_e[3];
static char g_big[65536];
static int g_paths;

/* The case's sockets: the one selected, its peer, the listener. */
static SOCKET g_s, g_c, g_l;
static HANDLE g_event;  /* The last selection's event. */
static char g_kind;     /* 'E' or 'A': the last selection's call. */
static DWORD g_settle;

static void address(struct sockaddr_in *a, unsigned short port)
{
    memset(a, 0, sizeof *a);
    a->sin_family = AF_INET;
    a->sin_port = port;
    a->sin_addr.s_addr = htonl(INADDR_LOOPBACK);
}

static unsigned short port_of(SOCKET s)
{
    struct sockaddr_in a;
    int n = sizeof a;
    getsockname(s, (struct sockaddr *)&a, &n);
    return a.sin_port;
}

/* A port nobody listens on. */
static unsigned short free_port(void)
{
    struct sockaddr_in a;
    unsigned short port;
    SOCKET s = socket(AF_INET, SOCK_STREAM, 0);
    address(&a, 0);
    bind(s, (struct sockaddr *)&a, sizeof a);
    port = port_of(s);
    closesocket(s);
    return port;
}

static SOCKET listening(int un, UN *path)
{
    SOCKET l = socket(un ? AF_UNIX : AF_INET, SOCK_STREAM, 0);
    if (un) {
        memset(path, 0, sizeof *path);
        path->family = AF_UNIX;
        sprintf(path->path, "sel%lu-%d", GetCurrentProcessId(), g_paths++);
        bind(l, (struct sockaddr *)path, sizeof *path);
    } else {
        struct sockaddr_in a;
        address(&a, 0);
        bind(l, (struct sockaddr *)&a, sizeof a);
    }
    if (listen(l, 8)) printf("listen failed %d\n", WSAGetLastError());
    return l;
}

static SOCKET client(int un, SOCKET l, UN *path)
{
    SOCKET c = socket(un ? AF_UNIX : AF_INET, SOCK_STREAM, 0);
    int r;
    if (un) {
        r = connect(c, (struct sockaddr *)path, sizeof *path);
    } else {
        struct sockaddr_in a;
        address(&a, port_of(l));
        r = connect(c, (struct sockaddr *)&a, sizeof a);
    }
    if (r) printf("connect failed %d\n", WSAGetLastError());
    return c;
}

static void fill(void)
{
    int i;
    u_long on = 1;
    ioctlsocket(g_s, FIONBIO, &on);
    for (i = 0; i < 4096; i++)
        if (send(g_s, g_big, sizeof g_big, 0) < 0) break;
    if (i == 4096 || WSAGetLastError() != WSAEWOULDBLOCK) printf("fill: %d sends, error %d\n", i, WSAGetLastError());
}

static void drain(void)
{
    u_long on = 1;
    int quiet = 0;
    ioctlsocket(g_c, FIONBIO, &on);
    while (quiet < 10) {
        if (recv(g_c, g_big, sizeof g_big, 0) > 0) quiet = 0;
        else { quiet++; Sleep(5); }
    }
}

/* The socket of a scenario; 0 for one that is made by its first step
 * (accepted). */
static void make(const char *scenario)
{
    int un = scenario[0] == 'u' && strcmp(scenario, "udp");
    const char *what = scenario + un;
    UN path;
    g_s = g_c = g_l = INVALID_SOCKET;
    g_settle = 80;
    if (!strcmp(what, "new") || !strcmp(what, "refused")) {
        g_s = socket(AF_INET, SOCK_STREAM, 0);
        g_l = listening(0, &path);
        if (!strcmp(what, "refused")) g_settle = 2600;
        return;
    }
    if (!strcmp(what, "udp")) {
        struct sockaddr_in a;
        address(&a, 0);
        g_s = socket(AF_INET, SOCK_DGRAM, 0);
        bind(g_s, (struct sockaddr *)&a, sizeof a);
        address(&a, port_of(g_s));
        g_c = socket(AF_INET, SOCK_DGRAM, 0);
        connect(g_c, (struct sockaddr *)&a, sizeof a);
        send(g_c, "abcd", 4, 0);
        Sleep(30);
        return;
    }
    g_l = listening(un, &path);
    if (!strcmp(what, "taken")) {
        /* Accepted, its listener not selected. */
        g_c = client(0, g_l, &path);
        g_s = accept(g_l, NULL, NULL);
        Sleep(30);
        return;
    }
    if (!strcmp(what, "connectex") || !strcmp(what, "updated")) {
        LPFN_CONNECTEX connect_ex = NULL;
        GUID id = WSAID_CONNECTEX;
        OVERLAPPED o;
        struct sockaddr_in a;
        DWORD n;
        g_s = socket(AF_INET, SOCK_STREAM, 0);
        address(&a, 0);
        bind(g_s, (struct sockaddr *)&a, sizeof a);
        WSAIoctl(g_s, SIO_GET_EXTENSION_FUNCTION_POINTER, &id, sizeof id, &connect_ex, sizeof connect_ex, &n, NULL, NULL);
        memset(&o, 0, sizeof o);
        address(&a, port_of(g_l));
        if (!connect_ex(g_s, (struct sockaddr *)&a, sizeof a, NULL, 0, NULL, &o) && WSAGetLastError() != ERROR_IO_PENDING)
            printf("ConnectEx failed %d\n", WSAGetLastError());
        if (!GetOverlappedResult((HANDLE)g_s, &o, &n, TRUE)) printf("ConnectEx ended with %lu\n", GetLastError());
        if (!strcmp(what, "updated")) setsockopt(g_s, SOL_SOCKET, SO_UPDATE_CONNECT_CONTEXT, NULL, 0);
        g_c = accept(g_l, NULL, NULL);
        Sleep(30);
        return;
    }
    if (!strcmp(what, "accepted")) return;
    if (!strcmp(what, "listen")) {
        g_s = g_l;
        g_l = client(un, g_s, &path);
        g_c = client(un, g_s, &path);
        Sleep(30);
        return;
    }
    g_s = client(un, g_l, &path);
    g_c = accept(g_l, NULL, NULL);
    if (!strcmp(what, "data") || !strcmp(what, "datafin")) send(g_c, "abcd", 4, 0);
    if (!strcmp(what, "oob")) send(g_c, "x", 1, MSG_OOB);
    if (!strcmp(what, "reset")) {
        struct linger hard = { 1, 0 };
        setsockopt(g_c, SOL_SOCKET, SO_LINGER, (char *)&hard, sizeof hard);
    }
    if (!strcmp(what, "fin") || !strcmp(what, "datafin") || !strcmp(what, "reset")) {
        closesocket(g_c);
        g_c = INVALID_SOCKET;
    }
    if (!strcmp(what, "blocked")) fill();
    Sleep(30);
}

static void messages(int print)
{
    MSG m;
    int n = 0;
    while (PeekMessageA(&m, NULL, 0, 0, PM_REMOVE)) {
        if (m.message < WM_USER + 1 || m.message > WM_USER + 2) continue;
        if (!print) continue;
        if (m.wParam != (WPARAM)g_s) { printf("%s?", n++ ? "," : ""); continue; }
        printf("%s%d%d.%x", n++ ? "," : "", m.hwnd == g_w[1] ? 1 : 2, (int)(m.message - WM_USER), LOWORD(m.lParam));
        if (HIWORD(m.lParam)) printf("!%d", HIWORD(m.lParam));
    }
}

static void look(void)
{
    WSANETWORKEVENTS ne;
    int i, n = 0;
    Sleep(g_settle);
    printf("%d%d:", WaitForSingleObject(g_e[1], 0) == 0, WaitForSingleObject(g_e[2], 0) == 0);
    if (g_kind == 'E') {
        memset(&ne, 0, sizeof ne);
        if (WSAEnumNetworkEvents(g_s, g_event, &ne)) printf("failed%d", WSAGetLastError());
        else printf("%02lx", ne.lNetworkEvents);
        for (i = 0; i < FD_MAX_EVENTS; i++)
            if ((ne.lNetworkEvents & (1 << i)) && ne.iErrorCode[i]) printf("%s%x!%d", n++ ? "," : "/", 1 << i, ne.iErrorCode[i]);
    } else {
        printf("-");
    }
    printf(":");
    messages(1);
}

static void selected(SOCKET s, const char *step)
{
    long events = strtol(strchr(step, '.') + 1, NULL, 16);
    int r;
    if (step[0] == 'E') {
        g_event = g_e[step[1] - '0'];
        r = WSAEventSelect(s, g_event, events);
    } else {
        r = WSAAsyncSelect(s, g_w[step[1] - '0'], step[2] == '0' ? 0 : WM_USER + (step[2] - '0'), events);
    }
    g_kind = step[0];
    if (r) printf("(ret=%d wsa=%d) ", r, WSAGetLastError());
}

static void connects(unsigned short port)
{
    struct sockaddr_in a;
    int r;
    address(&a, port);
    r = connect(g_s, (struct sockaddr *)&a, sizeof a);
    printf("(ret=%d wsa=%d) ", r, r ? WSAGetLastError() : 0);
}

static void step(const char *scenario, char *s, int first)
{
    size_t n = strlen(s);
    int quiet = n && s[n - 1] == '~';
    char b[16];
    printf(" | %s", s);
    if (quiet) s[n - 1] = 0;
    printf(quiet ? " " : " > ");
    if (first && !strcmp(scenario, "accepted")) {
        /* The listener is selected, what it accepts inherits it. */
        UN none;
        WSANETWORKEVENTS ne;
        selected(g_l, s);
        g_c = client(0, g_l, &none);
        Sleep(80);
        messages(0);
        if (s[0] == 'E') WSAEnumNetworkEvents(g_l, g_event, &ne);
        g_s = accept(g_l, NULL, NULL);
    } else if (s[0] == 'E' || s[0] == 'A') selected(g_s, s);
    else if (!strcmp(s, "recv1")) recv(g_s, b, 1, 0);
    else if (!strcmp(s, "recv4")) recv(g_s, b, 4, 0);
    else if (!strcmp(s, "wait")) Sleep(80);
    else if (!strcmp(s, "send1")) send(g_s, "x", 1, 0);
    else if (!strcmp(s, "data")) send(g_c, "efgh", 4, 0);
    else if (!strcmp(s, "accept")) { SOCKET a = accept(g_s, NULL, NULL); if (a != INVALID_SOCKET) closesocket(a); }
    else if (!strcmp(s, "fill")) fill();
    else if (!strcmp(s, "drain")) drain();
    else if (!strcmp(s, "conn")) connects(port_of(g_l));
    else if (!strcmp(s, "bad")) connects(free_port());
    else printf("(what?) ");
    if (!quiet) look();
}

/* `script`: the steps for the call `kind`: S its selection, T the one of
 * another event or window, M another message, O the other call, Z no
 * events, Y no events with the event given. */
static void run(const char *scenario, const char *script, char kind)
{
    char text[256], word[32];
    int first = 1;
    char *t;
    if (kind == 'E' && strchr(script, 'M')) return;
    if (kind == 'A' && strchr(script, 'Y')) return;
    make(scenario);
    ResetEvent(g_e[1]);
    ResetEvent(g_e[2]);
    messages(0);
    printf("%s", scenario);
    strcpy(text, script);
    for (t = strtok(text, " "); t; t = strtok(NULL, " ")) {
        const char *to = NULL;
        switch (t[0]) {
        case 'S': to = kind == 'E' ? "E1" : "A11"; break;
        case 'T': to = kind == 'E' ? "E2" : "A21"; break;
        case 'M': to = "A12"; break;
        case 'O': to = kind == 'E' ? "A11" : "E1"; break;
        case 'Z': to = kind == 'E' ? "E0.0" : "A10.0"; break;
        case 'Y': to = "E1.0"; break;
        }
        if (to) sprintf(word, "%s%s", to, t + 1); else strcpy(word, t);
        step(scenario, word, first);
        first = 0;
    }
    printf("\n");
    fflush(stdout);
    if (g_s != INVALID_SOCKET) closesocket(g_s);
    if (g_c != INVALID_SOCKET) closesocket(g_c);
    if (g_l != INVALID_SOCKET) closesocket(g_l);
    messages(0);
}

static void both(const char *scenario, const char *const *scripts)
{
    int i;
    for (i = 0; scripts[i]; i++) { run(scenario, scripts[i], 'E'); run(scenario, scripts[i], 'A'); }
}

int main(void)
{
    static const char *const every[] = { "listen", "idle", "data", "oob", "fin", "datafin", "reset", "blocked", "udp", "accepted",
                                         "uidle", "ulisten", "udata", "ufin", NULL };
    static const char *const again[] = {
        "S.3f S.3f", "S.3f T.3f", "S.3f M.3f", "S.3f Z S.3f", "S.3f Y S.3f", "S.3f Z T.3f",
        "S.3f O.3f", "S.3f O.3f S.3f", "S.3f Z O.3f",
        "S.2 S.3f", "S.39 S.3f", "S.4 S.3f", "S.3f S.2", "S.3f S.39", "S.3f S.2 S.3f", "S.3f S.10 S.3f", "S.2 Z S.3f",
        "S.3f~ S.3f", "S.3f~ T.3f", "S.3f~ M.3f", "S.3f~ Z S.3f", "S.3f~ O.3f", "S.3f~ S.10",
        "S.3f~ S.3f~ S.3f~ S.3f", "S.3f S.3f S.3f S.3f", NULL };
    static const char *const idle[] = { "S.3f send1 S.3f", "S.3f Z send1 S.3f", "S.3f S.3f data", "S.3f Z data S.3f", "S.3f Z S.3f data",
        "S.3f fill S.3f drain", "S.3f fill Z S.3f drain", "S.3f fill Z drain S.3f", "S.3f fill T.3f drain", "S.3f fill O.3f drain", NULL };
    static const char *const data[] = { "S.3f recv1 S.3f", "S.3f Z recv1 S.3f", "S.3f S.3f recv1", "S.3f S.3f data", "S.3f Z data S.3f",
        "S.3f data S.3f", "S.3f S.10 recv1 S.3f", NULL };
    static const char *const listener[] = { "S.3f accept S.3f", "S.3f Z accept S.3f", "S.3f S.3f accept", "S.3f S.3f accept accept S.3f", NULL };
    static const char *const blocked[] = { "S.3f drain S.3f", "S.3f S.3f drain", "S.3f Z drain S.3f", NULL };
    static const char *const connecting[] = { "S.12 conn Z conn S.3b", "S.12 conn S.3b", "S.3f conn S.3f", "S.3f conn Z S.3f", "S.3f conn O.3f",
        "S.3f conn~ T.3f", "S.3f conn S.10", "S.3f conn S.10 S.3f", "S.1 conn S.3f", "S.3f S.3f", "S.3f Z S.3f", NULL };
    static const char *const refused[] = { "S.3f bad S.3f", "S.3f bad Z S.3f", "S.3f bad~ S.3f", "S.3f bad~ Z S.3f", "S.3f bad~ T.3f", "S.1 bad S.3f",
        "S.3f bad O.3f", NULL };
    /* The messages posted and not fetched, the events recorded and not
     * enumerated, when the socket is selected again. */
    static const char *const waiting[] = { "S.3f~ wait~ S.3f", "S.3f~ wait~ T.3f", "S.3f~ wait~ M.3f", "S.3f~ wait~ Z S.3f", "S.3f~ wait~ S.10",
        "S.3f~ wait~ O.3f", "S.3f~ wait~ S.3f~ wait~ S.3f~ wait~ S.3f", NULL };
    static const char *const data_waiting[] = { "S.3f~ wait~ recv4", "S.3f~ wait~ recv1", "S.3f~ wait~ recv4~ S.3f", "S.3f~ wait~ recv1~ S.3f",
        "S.3f~ wait~ recv4~ data", NULL };
    static const char *const idle_waiting[] = { "S.3f~ wait~ fill", "S.3f~ wait~ fill~ S.3f", "S.3f~ wait~ fill~ drain", NULL };
    static const char *const listener_waiting[] = { "S.8~ wait~ accept", "S.8~ wait~ accept~ accept", "S.8~ wait~ accept~ accept~ S.8", NULL };
    static const char *const made[] = { "S.3f", "S.3f S.3f", "S.3f Z O.3f", NULL };
    WSADATA wsa;
    int i;
    WSAStartup(MAKEWORD(2, 2), &wsa);
    for (i = 1; i < 3; i++) {
        g_w[i] = CreateWindowA("STATIC", "", 0, 0, 0, 0, 0, HWND_MESSAGE, NULL, NULL, NULL);
        g_e[i] = WSACreateEvent();
    }
    for (i = 0; every[i]; i++) both(every[i], again);
    both("idle", idle);
    both("data", data);
    both("udp", data);
    both("listen", listener);
    both("blocked", blocked);
    both("new", connecting);
    both("refused", refused);
    for (i = 0; every[i]; i++) both(every[i], waiting);
    both("data", data_waiting);
    both("udp", data_waiting);
    both("idle", idle_waiting);
    both("listen", listener_waiting);
    both("taken", made);
    both("connectex", made);
    both("updated", made);
    return 0;
}
