/* What a non-blocking connect to a loopback listener answers, measured
 * for #2045 (Chromium's network service CHECKs that a non-blocking
 * connect never returns 0: TCPSocketWin::DoConnect).
 *
 * Sockets made non-blocking with ioctlsocket(FIONBIO) or with
 * WSAEventSelect(FD_CONNECT), connecting to a listening loopback port and
 * to a closed one. One line per case:
 *
 *   CASE connect=R/E wait=W events=0xN fdconnect=E select=R/W/X soerror=E again=R/E
 *
 * (R the return, E WSAGetLastError, set to 0 before; wait the
 * WaitForSingleObject of the event (WSAEventSelect), events and fdconnect
 * WSAEnumNetworkEvents' lNetworkEvents and iErrorCode[FD_CONNECT_BIT];
 * select's result with the socket writable / in the exception set; the
 * SO_ERROR then; a second connect's answer.)
 *
 * cl /nologo /W3 /MT nb2045.c ws2_32.lib */
#define _CRT_SECURE_NO_WARNINGS
#include <winsock2.h>
#include <windows.h>
#include <stdio.h>
#pragma comment(lib, "ws2_32.lib")

static void one(const char *name, int how, unsigned short port) {
    SOCKET s = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    WSAEVENT event = WSACreateEvent();
    if (how == 0) {
        u_long on = 1;
        ioctlsocket(s, FIONBIO, &on);
    } else {
        WSAEventSelect(s, event, FD_CONNECT);
    }
    struct sockaddr_in to = {0};
    to.sin_family = AF_INET;
    to.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    to.sin_port = htons(port);
    WSASetLastError(0);
    int r = connect(s, (struct sockaddr *)&to, sizeof(to));
    int e = WSAGetLastError();
    printf("%s connect=%d/%d", name, r, e);
    if (how == 1) {
        DWORD w = WaitForSingleObject(event, 5000);
        WSANETWORKEVENTS ne = {0};
        WSAEnumNetworkEvents(s, event, &ne);
        printf(" wait=%lu events=0x%lx fdconnect=%d", w, ne.lNetworkEvents, ne.iErrorCode[FD_CONNECT_BIT]);
    }
    fd_set wr, ex;
    FD_ZERO(&wr);
    FD_ZERO(&ex);
    FD_SET(s, &wr);
    FD_SET(s, &ex);
    struct timeval tv = {5, 0};
    int sr = select(0, NULL, &wr, &ex, &tv);
    printf(" select=%d/%d/%d", sr, FD_ISSET(s, &wr) ? 1 : 0, FD_ISSET(s, &ex) ? 1 : 0);
    int soerror = -1, len = sizeof(soerror);
    getsockopt(s, SOL_SOCKET, SO_ERROR, (char *)&soerror, &len);
    printf(" soerror=%d", soerror);
    WSASetLastError(0);
    r = connect(s, (struct sockaddr *)&to, sizeof(to));
    printf(" again=%d/%d\n", r, WSAGetLastError());
    closesocket(s);
    WSACloseEvent(event);
}

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    WSADATA data;
    WSAStartup(MAKEWORD(2, 2), &data);
    printf("pointer %u\n", (unsigned)sizeof(void *));
    SOCKET listener = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    struct sockaddr_in at = {0};
    at.sin_family = AF_INET;
    at.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    bind(listener, (struct sockaddr *)&at, sizeof(at));
    listen(listener, 8);
    int len = sizeof(at);
    getsockname(listener, (struct sockaddr *)&at, &len);
    unsigned short port = ntohs(at.sin_port);
    /* A port nothing listens on: one bound and closed again. */
    SOCKET spare = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    struct sockaddr_in free_at = {0};
    free_at.sin_family = AF_INET;
    free_at.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    bind(spare, (struct sockaddr *)&free_at, sizeof(free_at));
    len = sizeof(free_at);
    getsockname(spare, (struct sockaddr *)&free_at, &len);
    unsigned short closed = ntohs(free_at.sin_port);
    closesocket(spare);
    one("fionbio listening", 0, port);
    one("eventselect listening", 1, port);
    one("fionbio closed", 0, closed);
    one("eventselect closed", 1, closed);
    closesocket(listener);
    WSACleanup();
    return 0;
}
