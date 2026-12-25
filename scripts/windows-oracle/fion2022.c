/* FIONREAD in every socket state (#2022): ioctlsocket and WSAIoctl on
 * blocking sockets (never made non-blocking), loopback only.
 *
 * Built: cl /nologo /W3 fion2022.c ws2_32.lib
 * Prints one line per state: `LABEL ioctl=R/E n=N wsaioctl=R/E n=N ret=B`
 * (R the return, E WSAGetLastError, N the value, B the bytes returned).
 * Data sent is waited for with select (a probe-side wait only).
 *
 * `fion2022.exe sd2033` (#2033): the same after a local shutdown, the
 * receive side shut with data waiting, with none, with data that comes
 * after, and both sides; then what recv says and FIONREAD again. One line
 * per state: `sd2033 LABEL shut=R/E ioctl=R/E n=N recv=R/E len=L ioctl2=R/E n=N`
 * (recv with a 1 s receive timeout, so a recv that would wait ends with
 * WSAETIMEDOUT).
 */
#include <winsock2.h>
#include <ws2tcpip.h>
#include <stdio.h>
#include <string.h>

static void wait_readable(SOCKET s)
{
    fd_set r; struct timeval tv = { 5, 0 };
    FD_ZERO(&r); FD_SET(s, &r);
    select(0, &r, NULL, NULL, &tv);
}

/* Both calls; 0xDEADBEEF is the value left when the call wrote nothing. */
static void both(const char *label, SOCKET s)
{
    u_long a = 0xDEADBEEF, b = 0xDEADBEEF;
    DWORD got = 0xDEAD;
    int r1, e1, r2, e2;
    WSASetLastError(0);
    r1 = ioctlsocket(s, FIONREAD, &a); e1 = WSAGetLastError();
    WSASetLastError(0);
    r2 = WSAIoctl(s, FIONREAD, NULL, 0, &b, sizeof b, &got, NULL, NULL); e2 = WSAGetLastError();
    printf("%s ioctl=%d/%d n=%lu wsaioctl=%d/%d n=%lu ret=%lu\n", label, r1, e1, a, r2, e2, b, (unsigned long)got);
}

static SOCKET tcp(void) { return socket(AF_INET, SOCK_STREAM, IPPROTO_TCP); }
static SOCKET udp(void) { return socket(AF_INET, SOCK_DGRAM, IPPROTO_UDP); }

static void loopback(struct sockaddr_in *a, int port)
{
    memset(a, 0, sizeof *a);
    a->sin_family = AF_INET;
    a->sin_port = (u_short)port;
    a->sin_addr.s_addr = htonl(INADDR_LOOPBACK);
}

/* A connected pair: *c the client, *a the accepted end. */
static void pair(SOCKET *c, SOCKET *a)
{
    struct sockaddr_in addr; int len = sizeof addr;
    SOCKET l = tcp();
    loopback(&addr, 0);
    bind(l, (struct sockaddr *)&addr, sizeof addr);
    listen(l, 1);
    getsockname(l, (struct sockaddr *)&addr, &len);
    *c = tcp();
    connect(*c, (struct sockaddr *)&addr, sizeof addr);
    *a = accept(l, NULL, NULL);
    closesocket(l);
}

static char big[20000];

/* #2033: shutdown(how) of `a`, FIONREAD, recv, FIONREAD. */
static void after_shutdown(const char *label, SOCKET a, int how, int shut_after_data)
{
    u_long n1 = 0xDEADBEEF, n2 = 0xDEADBEEF;
    char buf[100];
    int shut, e_shut, r1, e1, got, e_got, r2, e2, timeout = 1000;
    (void)shut_after_data;
    WSASetLastError(0);
    shut = shutdown(a, how); e_shut = WSAGetLastError();
    Sleep(200);
    WSASetLastError(0);
    r1 = ioctlsocket(a, FIONREAD, &n1); e1 = WSAGetLastError();
    setsockopt(a, SOL_SOCKET, SO_RCVTIMEO, (const char *)&timeout, sizeof timeout);
    WSASetLastError(0);
    got = recv(a, buf, sizeof buf, 0); e_got = WSAGetLastError();
    WSASetLastError(0);
    r2 = ioctlsocket(a, FIONREAD, &n2); e2 = WSAGetLastError();
    printf("sd2033 %s shut=%d/%d ioctl=%d/%d n=%lu recv=%d/%d len=%d ioctl2=%d/%d n=%lu\n",
           label, shut, e_shut, r1, e1, n1, got < 0 ? -1 : 0, got < 0 ? e_got : 0, got, r2, e2, n2);
}

static void round_2033(void)
{
    struct sockaddr_in addr; int len = sizeof addr;
    SOCKET c, a, u, v;
    int how;
    static const char *names[] = { "receive", "send", "both" };

    for (how = 0; how < 3; how++) {
        char label[64];
        /* data waiting before the shutdown */
        pair(&c, &a);
        send(c, "xy", 2, 0); Sleep(200);
        sprintf(label, "tcp-%s-data-before", names[how]);
        after_shutdown(label, a, how, 1);
        closesocket(a); closesocket(c);
        /* nothing waiting */
        pair(&c, &a);
        sprintf(label, "tcp-%s-empty", names[how]);
        after_shutdown(label, a, how, 0);
        closesocket(a); closesocket(c);
        /* data that comes after the shutdown */
        pair(&c, &a);
        {
            u_long n = 0xDEADBEEF; char buf[100]; int got, e, timeout = 1000;
            shutdown(a, how);
            send(c, "xyz", 3, 0); Sleep(300);
            ioctlsocket(a, FIONREAD, &n);
            setsockopt(a, SOL_SOCKET, SO_RCVTIMEO, (const char *)&timeout, sizeof timeout);
            WSASetLastError(0);
            got = recv(a, buf, sizeof buf, 0); e = WSAGetLastError();
            printf("sd2033 tcp-%s-data-after ioctl_n=%lu recv=%d/%d len=%d\n", names[how], n, got < 0 ? -1 : 0, got < 0 ? e : 0, got);
        }
        closesocket(a); closesocket(c);
    }

    /* UDP: a connected socket shut for receiving with a datagram waiting. */
    u = udp(); v = udp();
    loopback(&addr, 0); bind(u, (struct sockaddr *)&addr, sizeof addr);
    getsockname(u, (struct sockaddr *)&addr, &len);
    connect(v, (struct sockaddr *)&addr, sizeof addr);
    len = sizeof addr;
    getsockname(v, (struct sockaddr *)&addr, &len);
    loopback(&addr, ntohs(addr.sin_port));
    connect(u, (struct sockaddr *)&addr, sizeof addr);
    send(u, "abc", 3, 0); Sleep(200);
    after_shutdown("udp-receive-data-before", v, 0, 1);
    closesocket(u); closesocket(v);
}

int main(int argc, char **argv)
{
    WSADATA wd; struct sockaddr_in addr; int len = sizeof addr;
    SOCKET c, a, s, u, v;
    WSAStartup(MAKEWORD(2, 2), &wd);
    memset(big, 'x', sizeof big);
    if (argc > 1 && !strcmp(argv[1], "sd2033")) {
        round_2033();
        WSACleanup();
        return 0;
    }

    s = tcp(); both("tcp-unconnected", s);
    loopback(&addr, 0); bind(s, (struct sockaddr *)&addr, sizeof addr);
    both("tcp-bound", s);
    listen(s, 1); both("tcp-listening", s);
    getsockname(s, (struct sockaddr *)&addr, &len);
    c = tcp(); connect(c, (struct sockaddr *)&addr, sizeof addr);
    Sleep(200);
    both("tcp-listening-pending", s);
    a = accept(s, NULL, NULL);
    both("tcp-accepted-empty", a);
    both("tcp-client-empty", c);
    send(c, "hello", 5, 0); wait_readable(a);
    both("tcp-data5", a);
    send(c, "abc", 3, 0); Sleep(200);
    both("tcp-data8", a);
    both("tcp-data8-again", a);
    recv(a, big, 3, 0);
    both("tcp-data5-after-recv3", a);
    recv(a, big, 100, 0);
    both("tcp-drained", a);
    send(c, big, 10000, 0); Sleep(500);
    both("tcp-data10000", a);
    send(c, big, 10000, 0); Sleep(500);
    both("tcp-data20000", a);
    closesocket(a); closesocket(c); closesocket(s);

    pair(&c, &a);
    shutdown(c, SD_SEND); wait_readable(a);
    both("tcp-peer-shutdown-empty", a);
    both("tcp-shutdown-sender", c);
    closesocket(a); closesocket(c);

    pair(&c, &a);
    send(c, "bye", 3, 0); Sleep(200);
    closesocket(c); Sleep(200);
    both("tcp-peer-closed-with-data", a);
    recv(a, big, 100, 0);
    both("tcp-peer-closed-drained", a);
    closesocket(a);

    pair(&c, &a);
    closesocket(c); wait_readable(a);
    both("tcp-peer-closed-empty", a);
    closesocket(a);

    pair(&c, &a);
    send(c, "xy", 2, 0); Sleep(200);
    shutdown(a, SD_RECEIVE);
    both("tcp-local-shutdown-receive", a);
    closesocket(a); closesocket(c);

    pair(&c, &a);
    send(c, "xy", 2, 0); Sleep(200);
    shutdown(a, SD_SEND);
    both("tcp-local-shutdown-send", a);
    closesocket(a); closesocket(c);

    u = udp(); both("udp-unbound", u);
    loopback(&addr, 0); bind(u, (struct sockaddr *)&addr, sizeof addr);
    getsockname(u, (struct sockaddr *)&addr, &len);
    both("udp-bound-empty", u);
    v = udp();
    sendto(v, "abc", 3, 0, (struct sockaddr *)&addr, sizeof addr); wait_readable(u);
    both("udp-one3", u);
    sendto(v, "wxyz", 4, 0, (struct sockaddr *)&addr, sizeof addr); Sleep(200);
    both("udp-two3-4", u);
    sendto(v, big, 1000, 0, (struct sockaddr *)&addr, sizeof addr); Sleep(200);
    both("udp-three-1000", u);
    recv(u, big, 5000, 0);
    both("udp-after-recv1", u);
    recv(u, big, 5000, 0); recv(u, big, 5000, 0);
    both("udp-drained", u);
    sendto(v, big, 0, 0, (struct sockaddr *)&addr, sizeof addr); Sleep(200);
    both("udp-empty-datagram", u);
    recv(u, big, 5000, 0);
    sendto(v, big, 3000, 0, (struct sockaddr *)&addr, sizeof addr); Sleep(200);
    recv(u, big, 10, MSG_PEEK);
    both("udp-3000-small-peek", u);
    closesocket(u); closesocket(v);

    u = udp(); v = udp();
    loopback(&addr, 0); bind(u, (struct sockaddr *)&addr, sizeof addr);
    getsockname(u, (struct sockaddr *)&addr, &len);
    connect(v, (struct sockaddr *)&addr, sizeof addr);
    both("udp-connected-empty", v);
    closesocket(u); closesocket(v);
    WSACleanup();
    return 0;
}
