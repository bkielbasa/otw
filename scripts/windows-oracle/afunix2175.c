/* AF_UNIX stream sockets (#2175), as Windows 10 1803+ has them: the
 * provider's catalogue entry, which socket types it makes, bind (the
 * socket file: its attributes, its reparse tag, what opening it does,
 * DeleteFile), listen, connect (to a missing path, a plain file, a socket
 * nobody listens on, a folder), accept, the names getsockname and
 * getpeername give and their lengths, send and recv, shutdown,
 * closesocket, socket options, select, WSAPoll and WSAEventSelect
 * readiness, overlapped WSARecv with an event and a completion port,
 * AcceptEx, ReadFile and WriteFile, SIO_AF_UNIX_GETPEERPID, and a
 * connection between two processes.
 *
 * Built: cl /nologo /W3 afunix2175.c ws2_32.lib
 * Run in a fresh folder of its own; paths are relative to it, and the
 * one absolute path is printed with the folder as <T>.
 * Every line: `LABEL ret=R err=E ...` (R the return, E WSAGetLastError or
 * GetLastError after it, 0 when the call did not fail). Addresses print
 * as `len=N fam=F path="..."` (the bytes the call wrote, a NUL as \0,
 * the buffer filled with 0xCC first so unwritten bytes show as \xcc).
 * Blocking receives have a 2 s SO_RCVTIMEO, so one that would wait for
 * ever ends with 10060 instead.
 */
#define WIN32_LEAN_AND_MEAN
#include <winsock2.h>
#include <ws2tcpip.h>
#include <afunix.h>
#include <mswsock.h>
#include <windows.h>
#include <winioctl.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>

static char T[MAX_PATH];
static size_t TL;

static void show_bytes(const char *p, int n)
{
    int i = 0;
    putchar('"');
    if (TL && n >= (int)TL && _strnicmp(p, T, TL) == 0) {
        fputs("<T>", stdout);
        i = (int)TL;
    }
    for (; i < n; i++) {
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

static void show_addr(const SOCKADDR_UN *a, int len)
{
    printf(" len=%d", len);
    if (len >= 2)
        printf(" fam=%u", a->sun_family);
    if (len > 2) {
        int n = len - 2;
        if (n > (int)sizeof a->sun_path)
            n = (int)sizeof a->sun_path;
        printf(" path=");
        show_bytes(a->sun_path, n);
    }
}

static int last(int r) { return r == SOCKET_ERROR ? WSAGetLastError() : 0; }

static void say(const char *label, int r)
{
    int e = last(r);
    printf("%s ret=%d err=%d\n", label, r, e);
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

static void made(const char *label, SOCKET s)
{
    printf("%s ok=%d err=%d\n", label, s != INVALID_SOCKET, s == INVALID_SOCKET ? WSAGetLastError() : 0);
}

static void name_of(const char *label, SOCKET s, int peer, int len)
{
    SOCKADDR_UN a;
    int r;
    memset(&a, 0xCC, sizeof a);
    r = peer ? getpeername(s, (SOCKADDR *)&a, &len) : getsockname(s, (SOCKADDR *)&a, &len);
    printf("%s ret=%d err=%d", label, r, last(r));
    if (r == 0)
        show_addr(&a, len);
    else
        printf(" len=%d", len);
    printf("\n");
}

static void names(const char *label, SOCKET s)
{
    char l[128];
    sprintf(l, "%s-sockname", label);
    name_of(l, s, 0, (int)sizeof(SOCKADDR_UN));
    sprintf(l, "%s-peername", label);
    name_of(l, s, 1, (int)sizeof(SOCKADDR_UN));
}

static void file_info(const char *label, const char *path)
{
    WIN32_FIND_DATAA fd;
    BY_HANDLE_FILE_INFORMATION bi;
    FILE_ATTRIBUTE_TAG_INFO ti;
    static BYTE buf[16 * 1024];
    DWORD got = 0;
    HANDLE h;
    DWORD a = GetFileAttributesA(path);
    printf("%s attrs=0x%lx gle=%lu", label, a, a == INVALID_FILE_ATTRIBUTES ? GetLastError() : 0);
    h = FindFirstFileA(path, &fd);
    if (h != INVALID_HANDLE_VALUE) {
        printf(" find=0x%lx tag=0x%lx size=%lu", fd.dwFileAttributes, fd.dwReserved0, fd.nFileSizeLow);
        FindClose(h);
    } else {
        printf(" find-gle=%lu", GetLastError());
    }
    h = CreateFileA(path, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, OPEN_EXISTING, 0, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        printf(" open-gle=%lu", GetLastError());
    } else {
        printf(" open=ok type=%lu", GetFileType(h));
        CloseHandle(h);
    }
    h = CreateFileA(path, FILE_READ_ATTRIBUTES, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, OPEN_EXISTING,
                    FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS, NULL);
    if (h == INVALID_HANDLE_VALUE) {
        printf(" rp-open-gle=%lu", GetLastError());
    } else {
        if (DeviceIoControl(h, FSCTL_GET_REPARSE_POINT, NULL, 0, buf, sizeof buf, &got, NULL)) {
            DWORD i;
            printf(" rp-tag=0x%lx rp-len=%u got=%lu data=", *(DWORD *)buf, *(WORD *)(buf + 4), got);
            for (i = 8; i < got && i < 40; i++)
                printf("%02x", buf[i]);
        } else {
            printf(" rp-ioctl-gle=%lu", GetLastError());
        }
        if (GetFileInformationByHandle(h, &bi))
            printf(" h-attrs=0x%lx h-size=%lu links=%lu", bi.dwFileAttributes, bi.nFileSizeLow, bi.nNumberOfLinks);
        if (GetFileInformationByHandleEx(h, FileAttributeTagInfo, &ti, sizeof ti))
            printf(" ti-attrs=0x%lx ti-tag=0x%lx", ti.FileAttributes, ti.ReparseTag);
        CloseHandle(h);
    }
    printf("\n");
}

static void deleted(const char *label, const char *path)
{
    BOOL ok = DeleteFileA(path);
    printf("%s ret=%d gle=%lu\n", label, ok, ok ? 0 : GetLastError());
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

/* A listener at `path` and a connected pair: *c the client, *a accepted. */
static SOCKET pair(const char *path, SOCKET *c, SOCKET *a)
{
    SOCKET l = unix_socket();
    DeleteFileA(path);
    bind_to(l, path, (int)sizeof(SOCKADDR_UN));
    listen(l, 5);
    *c = unix_socket();
    connect_to(*c, path);
    *a = accept(l, NULL, NULL);
    timeout(*c);
    timeout(*a);
    return l;
}

static void ready(const char *label, SOCKET s)
{
    fd_set r, w, x;
    struct timeval tv = { 0, 0 };
    WSAPOLLFD p;
    int n, m;
    FD_ZERO(&r); FD_ZERO(&w); FD_ZERO(&x);
    FD_SET(s, &r); FD_SET(s, &w); FD_SET(s, &x);
    n = select(0, &r, &w, &x, &tv);
    printf("%s select=%d err=%d r=%d w=%d x=%d", label, n, last(n), FD_ISSET(s, &r) != 0, FD_ISSET(s, &w) != 0, FD_ISSET(s, &x) != 0);
    p.fd = s;
    p.events = POLLRDNORM | POLLWRNORM;
    p.revents = 0;
    m = WSAPoll(&p, 1, 0);
    printf(" poll=%d err=%d revents=0x%x\n", m, last(m), (unsigned)(unsigned short)p.revents);
}

static void net_events(const char *label, SOCKET s, WSAEVENT ev)
{
    WSANETWORKEVENTS ne;
    DWORD w = WaitForSingleObject(ev, 1000);
    int r, i;
    memset(&ne, 0, sizeof ne);
    r = WSAEnumNetworkEvents(s, ev, &ne);
    printf("%s wait=%lu ret=%d err=%d events=0x%lx", label, w, r, last(r), ne.lNetworkEvents);
    for (i = 0; i < FD_MAX_EVENTS; i++)
        if (ne.lNetworkEvents & (1 << i))
            printf(" e%d=%d", i, ne.iErrorCode[i]);
    printf("\n");
}

static void protocols(void)
{
    DWORD len = 0;
    int n, i, count = 0;
    WSAPROTOCOL_INFOW *p;
    n = WSAEnumProtocolsW(NULL, NULL, &len);
    p = (WSAPROTOCOL_INFOW *)malloc(len);
    n = WSAEnumProtocolsW(NULL, p, &len);
    for (i = 0; i < n; i++) {
        WSAPROTOCOL_INFOW *e = &p[i];
        GUID *g = &e->ProviderId;
        if (e->iAddressFamily != AF_UNIX)
            continue;
        count++;
        printf("proto index=%d fam=%d type=%d proto=%d maxsock=%d minsock=%d flags1=0x%lx flags2=0x%lx flags3=0x%lx flags4=0x%lx pflags=0x%lx",
               i, e->iAddressFamily, e->iSocketType, e->iProtocol, e->iMaxSockAddr, e->iMinSockAddr, e->dwServiceFlags1,
               e->dwServiceFlags2, e->dwServiceFlags3, e->dwServiceFlags4, e->dwProviderFlags);
        printf(" ver=%d protmax=%d offset=%d order=%d sec=%d msg=%lu reserved=%lu chain=%d",
               e->iVersion, e->iProtocolMaxOffset, e->iNetworkByteOrder, e->iSecurityScheme, e->iSecurityScheme,
               e->dwMessageSize, e->dwProviderReserved, e->ProtocolChain.ChainLen);
        printf(" guid={%08lX-%04X-%04X-%02X%02X-%02X%02X%02X%02X%02X%02X} name=\"%ls\"\n", g->Data1, g->Data2, g->Data3,
               g->Data4[0], g->Data4[1], g->Data4[2], g->Data4[3], g->Data4[4], g->Data4[5], g->Data4[6], g->Data4[7], e->szProtocol);
    }
    printf("proto-count unix=%d\n", count);
    free(p);
}

static void create(void)
{
    SOCKET s;
    FARPROC pair_fn = GetProcAddress(GetModuleHandleA("ws2_32.dll"), "socketpair");
    s = socket(AF_UNIX, SOCK_STREAM, 0); made("socket-stream-0", s); closesocket(s);
    s = socket(AF_UNIX, SOCK_STREAM, IPPROTO_TCP); made("socket-stream-6", s); closesocket(s);
    s = socket(AF_UNIX, SOCK_STREAM, 1); made("socket-stream-1", s); closesocket(s);
    s = socket(AF_UNIX, SOCK_DGRAM, 0); made("socket-dgram-0", s); closesocket(s);
    s = socket(AF_UNIX, SOCK_DGRAM, IPPROTO_UDP); made("socket-dgram-17", s); closesocket(s);
    s = socket(AF_UNIX, SOCK_RAW, 0); made("socket-raw-0", s); closesocket(s);
    s = socket(AF_UNIX, SOCK_SEQPACKET, 0); made("socket-seqpacket-0", s); closesocket(s);
    s = socket(AF_UNIX, 0, 0); made("socket-type0-0", s); closesocket(s);
    s = WSASocketW(AF_UNIX, SOCK_STREAM, 0, NULL, 0, WSA_FLAG_OVERLAPPED); made("wsasocket-overlapped", s); closesocket(s);
    s = WSASocketW(AF_UNIX, SOCK_STREAM, 0, NULL, 0, 0); made("wsasocket-plain", s); closesocket(s);
    s = WSASocketW(AF_UNIX, SOCK_DGRAM, 0, NULL, 0, 0); made("wsasocket-dgram", s); closesocket(s);
    printf("socketpair-export present=%d\n", pair_fn != NULL);
}

static void get_opt(SOCKET s, const char *label, int level, int name)
{
    int v = 0x5A5A5A5A, len = sizeof v, r;
    r = getsockopt(s, level, name, (char *)&v, &len);
    printf("getopt-%s ret=%d err=%d len=%d val=%d\n", label, r, last(r), len, v);
}

static void set_opt(SOCKET s, const char *label, int level, int name, int v)
{
    int r = setsockopt(s, level, name, (char *)&v, sizeof v);
    printf("setopt-%s ret=%d err=%d\n", label, r, last(r));
}

static void options(void)
{
    SOCKET s = unix_socket(), c, a, l;
    struct linger lg = { 1, 0 };
    WSAPROTOCOL_INFOW pi;
    int len = sizeof pi, r;
    get_opt(s, "type", SOL_SOCKET, SO_TYPE);
    get_opt(s, "acceptconn", SOL_SOCKET, SO_ACCEPTCONN);
    get_opt(s, "rcvbuf", SOL_SOCKET, SO_RCVBUF);
    get_opt(s, "sndbuf", SOL_SOCKET, SO_SNDBUF);
    get_opt(s, "reuseaddr", SOL_SOCKET, SO_REUSEADDR);
    get_opt(s, "exclusiveaddruse", SOL_SOCKET, SO_EXCLUSIVEADDRUSE);
    get_opt(s, "keepalive", SOL_SOCKET, SO_KEEPALIVE);
    get_opt(s, "broadcast", SOL_SOCKET, SO_BROADCAST);
    get_opt(s, "oobinline", SOL_SOCKET, SO_OOBINLINE);
    get_opt(s, "dontlinger", SOL_SOCKET, SO_DONTLINGER);
    get_opt(s, "error", SOL_SOCKET, SO_ERROR);
    get_opt(s, "rcvtimeo", SOL_SOCKET, SO_RCVTIMEO);
    get_opt(s, "sndtimeo", SOL_SOCKET, SO_SNDTIMEO);
    get_opt(s, "nodelay", IPPROTO_TCP, TCP_NODELAY);
    memset(&lg, 0x5A, sizeof lg);
    len = sizeof lg;
    r = getsockopt(s, SOL_SOCKET, SO_LINGER, (char *)&lg, &len);
    printf("getopt-linger ret=%d err=%d len=%d onoff=%u linger=%u\n", r, last(r), len, lg.l_onoff, lg.l_linger);
    len = sizeof pi;
    memset(&pi, 0, sizeof pi);
    r = getsockopt(s, SOL_SOCKET, SO_PROTOCOL_INFOW, (char *)&pi, &len);
    printf("getopt-protocol-info ret=%d err=%d len=%d fam=%d type=%d proto=%d maxsock=%d minsock=%d flags1=0x%lx\n", r, last(r), len,
           pi.iAddressFamily, pi.iSocketType, pi.iProtocol, pi.iMaxSockAddr, pi.iMinSockAddr, pi.dwServiceFlags1);
    set_opt(s, "rcvbuf", SOL_SOCKET, SO_RCVBUF, 4096);
    get_opt(s, "rcvbuf-after", SOL_SOCKET, SO_RCVBUF);
    set_opt(s, "sndbuf", SOL_SOCKET, SO_SNDBUF, 4096);
    get_opt(s, "sndbuf-after", SOL_SOCKET, SO_SNDBUF);
    set_opt(s, "reuseaddr", SOL_SOCKET, SO_REUSEADDR, 1);
    get_opt(s, "reuseaddr-after", SOL_SOCKET, SO_REUSEADDR);
    set_opt(s, "exclusiveaddruse", SOL_SOCKET, SO_EXCLUSIVEADDRUSE, 1);
    set_opt(s, "keepalive", SOL_SOCKET, SO_KEEPALIVE, 1);
    get_opt(s, "keepalive-after", SOL_SOCKET, SO_KEEPALIVE);
    set_opt(s, "broadcast", SOL_SOCKET, SO_BROADCAST, 1);
    set_opt(s, "oobinline", SOL_SOCKET, SO_OOBINLINE, 1);
    set_opt(s, "rcvtimeo", SOL_SOCKET, SO_RCVTIMEO, 1500);
    get_opt(s, "rcvtimeo-after", SOL_SOCKET, SO_RCVTIMEO);
    set_opt(s, "sndtimeo", SOL_SOCKET, SO_SNDTIMEO, 1500);
    set_opt(s, "nodelay", IPPROTO_TCP, TCP_NODELAY, 1);
    lg.l_onoff = 1; lg.l_linger = 0;
    r = setsockopt(s, SOL_SOCKET, SO_LINGER, (char *)&lg, sizeof lg);
    printf("setopt-linger ret=%d err=%d\n", r, last(r));
    closesocket(s);
    l = pair("opt-srv", &c, &a);
    get_opt(l, "listener-acceptconn", SOL_SOCKET, SO_ACCEPTCONN);
    get_opt(c, "client-acceptconn", SOL_SOCKET, SO_ACCEPTCONN);
    get_opt(c, "client-rcvbuf", SOL_SOCKET, SO_RCVBUF);
    get_opt(a, "accepted-sndbuf", SOL_SOCKET, SO_SNDBUF);
    get_opt(a, "accepted-type", SOL_SOCKET, SO_TYPE);
    set_opt(c, "client-nodelay", IPPROTO_TCP, TCP_NODELAY, 1);
    set_opt(c, "client-keepalive", SOL_SOCKET, SO_KEEPALIVE, 1);
    closesocket(c); closesocket(a); closesocket(l);
    DeleteFileA("opt-srv");
}

static void binds(void)
{
    SOCKET s;
    SOCKADDR_UN a;
    char big[sizeof(SOCKADDR_UN) + 8];
    char path[200];
    int r;
    HANDLE f;

    CreateDirectoryA("sub", NULL);
    f = CreateFileA("plain.txt", GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    CloseHandle(f);

    s = unix_socket();
    names("unbound", s);
    name_of("unbound-sockname-len0", s, 0, 0);
    name_of("unbound-sockname-len1", s, 0, 1);
    name_of("unbound-sockname-len2", s, 0, 2);
    r = bind_to(s, "sock-a", (int)sizeof(SOCKADDR_UN)); say("bind-full", r);
    names("bound", s);
    name_of("bound-sockname-len4", s, 0, 4);
    name_of("bound-sockname-len8", s, 0, 8);
    name_of("bound-sockname-len2", s, 0, 2);
    file_info("file-bound", "sock-a");
    r = bind_to(s, "sock-a2", (int)sizeof(SOCKADDR_UN)); say("bind-again", r);
    r = listen(s, 1); say("listen-bound", r);
    { SOCKET s2 = unix_socket(); r = bind_to(s2, "sock-a", (int)sizeof(SOCKADDR_UN)); say("bind-taken-open", r); closesocket(s2); }
    r = closesocket(s); say("close-bound", r);
    file_info("file-closed", "sock-a");
    { SOCKET s2 = unix_socket(); r = bind_to(s2, "sock-a", (int)sizeof(SOCKADDR_UN)); say("bind-taken-closed", r); closesocket(s2); }
    s = unix_socket(); r = connect_to(s, "sock-a"); say("connect-closed-file", r); closesocket(s);
    deleted("delete-closed", "sock-a");
    file_info("file-deleted", "sock-a");
    { SOCKET s2 = unix_socket(); r = bind_to(s2, "sock-a", (int)sizeof(SOCKADDR_UN)); say("bind-after-delete", r); deleted("delete-while-bound", "sock-a"); file_info("file-deleted-bound", "sock-a"); names("deleted-bound", s2); closesocket(s2); }

    s = unix_socket(); r = bind_to(s, "sock-b", 2 + 6 + 1); say("bind-len-nul", r); names("len-nul", s); closesocket(s); DeleteFileA("sock-b");
    s = unix_socket(); r = bind_to(s, "sock-c", 2 + 6); say("bind-len-nonul", r); names("len-nonul", s); file_info("file-len-nonul", "sock-c"); closesocket(s); DeleteFileA("sock-c");
    s = unix_socket(); r = bind_to(s, "sock-d", 2 + 3); say("bind-len-short", r); names("len-short", s); file_info("file-len-short", "soc"); closesocket(s); DeleteFileA("soc");
    s = unix_socket(); r = bind_to(s, "", 2); say("bind-len2", r); names("len2", s); closesocket(s);
    s = unix_socket(); r = bind_to(s, "", (int)sizeof(SOCKADDR_UN)); say("bind-empty-full", r); names("empty-full", s); closesocket(s);
    s = unix_socket(); r = bind_to(s, "x", 1); say("bind-len1", r); closesocket(s);
    s = unix_socket(); r = bind_to(s, "x", 0); say("bind-len0", r); closesocket(s);
    s = unix_socket(); memset(big, 0, sizeof big); ((SOCKADDR_UN *)big)->sun_family = AF_UNIX; memcpy(((SOCKADDR_UN *)big)->sun_path, "sock-e", 6);
    r = bind(s, (SOCKADDR *)big, (int)sizeof(SOCKADDR_UN) + 1); say("bind-len111", r); closesocket(s); DeleteFileA("sock-e");
    s = unix_socket(); r = bind(s, (SOCKADDR *)big, (int)sizeof(SOCKADDR_UN) + 8); say("bind-len118", r); closesocket(s); DeleteFileA("sock-e");
    memset(path, 'p', 108); path[108] = 0;
    s = unix_socket(); r = bind_to(s, path, (int)sizeof(SOCKADDR_UN)); say("bind-108-nonul", r); names("p108", s); closesocket(s); DeleteFileA(path);
    path[107] = 0;
    s = unix_socket(); r = bind_to(s, path, (int)sizeof(SOCKADDR_UN)); say("bind-107", r); names("p107", s); closesocket(s); DeleteFileA(path);
    s = unix_socket(); memset(&a, 0, sizeof a); a.sun_family = AF_UNIX; memcpy(a.sun_path + 1, "abs2175", 7);
    r = bind(s, (SOCKADDR *)&a, 2 + 1 + 7); say("bind-abstract", r); names("abstract", s); closesocket(s);
    s = unix_socket(); r = bind(s, (SOCKADDR *)&a, (int)sizeof a); say("bind-abstract-full", r); closesocket(s);
    s = unix_socket(); r = bind_to(s, "nodir\\sock", (int)sizeof(SOCKADDR_UN)); say("bind-missing-dir", r); closesocket(s);
    s = unix_socket(); r = bind_to(s, "plain.txt", (int)sizeof(SOCKADDR_UN)); say("bind-plain-file", r); closesocket(s);
    s = unix_socket(); r = bind_to(s, "sub", (int)sizeof(SOCKADDR_UN)); say("bind-folder", r); closesocket(s);
    sprintf(path, "%ssock-abs", T);
    s = unix_socket(); r = bind_to(s, path, (int)sizeof(SOCKADDR_UN)); say("bind-absolute", r); names("absolute", s); closesocket(s); DeleteFileA(path);
    s = unix_socket(); r = bind_to(s, "sub/sock-f", (int)sizeof(SOCKADDR_UN)); say("bind-slash", r); names("slash", s); file_info("file-slash", "sub\\sock-f"); closesocket(s); DeleteFileA("sub\\sock-f");
    s = unix_socket(); r = bind_to(s, "u-\xC3\xA9", (int)sizeof(SOCKADDR_UN)); say("bind-utf8", r);
    {
        WIN32_FIND_DATAW fw;
        HANDLE h = FindFirstFileW(L"u-*", &fw);
        printf("utf8-name");
        if (h != INVALID_HANDLE_VALUE) {
            int i;
            for (i = 0; fw.cFileName[i]; i++)
                printf(" %04x", fw.cFileName[i]);
            FindClose(h);
        }
        printf("\n");
        closesocket(s);
        if (h != INVALID_HANDLE_VALUE)
            DeleteFileW(fw.cFileName);
    }
    s = unix_socket(); a.sun_family = AF_INET; memcpy(a.sun_path, "sock-g", 7);
    r = bind(s, (SOCKADDR *)&a, (int)sizeof a); say("bind-wrong-family", r); closesocket(s); DeleteFileA("sock-g");
    s = unix_socket(); r = bind(s, NULL, (int)sizeof a); say("bind-null", r); closesocket(s);
    s = unix_socket(); r = listen(s, 1); say("listen-unbound", r); closesocket(s);
}

static void connects(void)
{
    SOCKET l, c, a, s, c2;
    SOCKADDR_UN addr;
    int r, len;
    char buf[64];
    u_long n = 0, on = 1;

    DeleteFileA("srv1");
    l = unix_socket();
    bind_to(l, "srv1", (int)sizeof(SOCKADDR_UN));
    r = listen(l, 5); say("listen", r);
    r = listen(l, 10); say("listen-again", r);
    names("listener", l);
    file_info("file-listening", "srv1");
    ready("ready-listener-empty", l);

    s = unix_socket(); r = connect_to(s, "missing"); say("connect-missing", r); ready("ready-after-failed", s); closesocket(s);
    s = unix_socket(); r = connect_to(s, "nodir\\missing"); say("connect-missing-dir", r); closesocket(s);
    s = unix_socket(); r = connect_to(s, "plain.txt"); say("connect-plain-file", r); closesocket(s);
    s = unix_socket(); r = connect_to(s, "sub"); say("connect-folder", r); closesocket(s);
    s = unix_socket(); memset(&addr, 0, sizeof addr); addr.sun_family = AF_UNIX;
    r = connect(s, (SOCKADDR *)&addr, 2); say("connect-len2", r);
    r = connect(s, (SOCKADDR *)&addr, (int)sizeof addr); say("connect-empty", r);
    memcpy(addr.sun_path + 1, "abs2175", 7);
    r = connect(s, (SOCKADDR *)&addr, 2 + 1 + 7); say("connect-abstract", r); closesocket(s);
    {
        SOCKET nl = unix_socket();
        DeleteFileA("srv-nl");
        bind_to(nl, "srv-nl", (int)sizeof(SOCKADDR_UN));
        s = unix_socket(); r = connect_to(s, "srv-nl"); say("connect-not-listening", r); closesocket(s);
        closesocket(nl);
        DeleteFileA("srv-nl");
    }
    s = unix_socket(); r = connect_to(l, "srv1"); say("connect-listener", r); closesocket(s);

    c = unix_socket();
    ready("ready-client-unconnected", c);
    r = connect_to(c, "srv1"); say("connect", r);
    names("client", c);
    ready("ready-listener-pending", l);
    ready("ready-client-connected", c);
    r = connect_to(c, "srv1"); say("connect-again", r);
    memset(&addr, 0xCC, sizeof addr);
    len = sizeof addr;
    a = accept(l, (SOCKADDR *)&addr, &len);
    printf("accept ok=%d err=%d", a != INVALID_SOCKET, a == INVALID_SOCKET ? WSAGetLastError() : 0);
    show_addr(&addr, len);
    printf("\n");
    names("accepted", a);
    timeout(a); timeout(c);
    ready("ready-accepted-empty", a);
    name_of("listener-peername", l, 1, (int)sizeof(SOCKADDR_UN));
    {
        SOCKET c3 = unix_socket(), a3;
        connect_to(c3, "srv1");
        len = 4;
        a3 = accept(l, (SOCKADDR *)&addr, &len);
        printf("accept-len4 ok=%d err=%d len=%d\n", a3 != INVALID_SOCKET, a3 == INVALID_SOCKET ? WSAGetLastError() : 0, len);
        if (a3 == INVALID_SOCKET)
            a3 = accept(l, NULL, NULL);
        printf("accept-null ok=%d\n", a3 != INVALID_SOCKET);
        closesocket(a3);
        closesocket(c3);
    }
    { SOCKET u = unix_socket(); SOCKET x = accept(u, NULL, NULL); made("accept-unlistening", x); closesocket(u); }

    r = send(c, "hello", 5, 0); say("send", r);
    ready("ready-accepted-data", a);
    r = ioctlsocket(a, FIONREAD, &n); printf("fionread ret=%d err=%d n=%lu\n", r, last(r), n);
    memset(buf, 0, sizeof buf);
    r = recv(a, buf, 2, MSG_PEEK); printf("recv-peek ret=%d err=%d data=%.*s\n", r, last(r), r > 0 ? r : 0, buf);
    r = recv(a, buf, 3, 0); printf("recv-part ret=%d err=%d data=%.*s\n", r, last(r), r > 0 ? r : 0, buf);
    r = recv(a, buf, sizeof buf, 0); printf("recv-rest ret=%d err=%d data=%.*s\n", r, last(r), r > 0 ? r : 0, buf);
    r = send(c, "x", 1, MSG_OOB); say("send-oob", r);
    r = recv(a, buf, sizeof buf, MSG_OOB); say("recv-oob", r);
    r = send(c, "", 0, 0); say("send-empty", r);
    ioctlsocket(a, FIONBIO, &on);
    r = recv(a, buf, sizeof buf, 0); say("recv-nonblocking-empty", r);
    r = recv(a, buf, 0, 0); say("recv-zero-len", r);
    {
        static char big[1 << 20];
        int total = 0, got = 0;
        ioctlsocket(c, FIONBIO, &on);
        for (;;) {
            r = send(c, big, sizeof big, 0);
            if (r == SOCKET_ERROR)
                break;
            total += r;
            if (total > 64 << 20)
                break;
        }
        printf("send-fill total=%d last=%d err=%d\n", total, r, last(r));
        ready("ready-client-full", c);
        for (;;) {
            r = recv(a, big, sizeof big, 0);
            if (r <= 0)
                break;
            got += r;
        }
        printf("recv-drain got=%d last=%d err=%d\n", got, r, last(r));
        on = 0;
        ioctlsocket(c, FIONBIO, &on);
        ioctlsocket(a, FIONBIO, &on);
        on = 1;
    }
    r = shutdown(c, SD_SEND); say("shutdown-client-send", r);
    ready("ready-accepted-peer-shut", a);
    r = recv(a, buf, sizeof buf, 0); say("recv-after-peer-shutdown", r);
    r = recv(a, buf, sizeof buf, 0); say("recv-after-peer-shutdown-2", r);
    r = send(c, "late", 4, 0); say("send-after-shutdown", r);
    r = send(a, "back", 4, 0); say("send-to-half-closed", r);
    r = recv(c, buf, sizeof buf, 0); printf("recv-half-closed ret=%d err=%d data=%.*s\n", r, last(r), r > 0 ? r : 0, buf);
    r = shutdown(c, 7); say("shutdown-bad-how", r);
    r = shutdown(l, SD_BOTH); say("shutdown-listener", r);
    { SOCKET u = unix_socket(); r = shutdown(u, SD_SEND); say("shutdown-unconnected", r); closesocket(u); }
    r = closesocket(a); say("close-accepted", r);
    r = recv(c, buf, sizeof buf, 0); say("recv-after-peer-close", r);
    r = send(c, "x", 1, 0); say("send-after-peer-close", r);
    get_opt(c, "error-after-peer-close", SOL_SOCKET, SO_ERROR);
    closesocket(c);

    /* the peer closes with data unread */
    c = unix_socket(); connect_to(c, "srv1"); a = accept(l, NULL, NULL); timeout(c); timeout(a);
    send(c, "unread", 6, 0);
    Sleep(100);
    r = closesocket(a); say("close-with-unread", r);
    ready("ready-client-peer-closed-unread", c);
    r = recv(c, buf, sizeof buf, 0); say("recv-after-close-unread", r);
    r = send(c, "x", 1, 0); say("send-after-close-unread", r);
    r = send(c, "x", 1, 0); say("send-after-close-unread-2", r);
    closesocket(c);

    /* the client closes gracefully, the accepted end reads 0 */
    c = unix_socket(); connect_to(c, "srv1"); a = accept(l, NULL, NULL); timeout(a);
    send(c, "bye", 3, 0);
    closesocket(c);
    ready("ready-accepted-peer-closed", a);
    r = recv(a, buf, sizeof buf, 0); printf("recv-data-then-close ret=%d err=%d\n", r, last(r));
    r = recv(a, buf, sizeof buf, 0); say("recv-data-then-close-2", r);
    r = send(a, "x", 1, 0); say("send-to-closed", r);
    closesocket(a);

    /* the receive side shut, the peer sends */
    c = unix_socket(); connect_to(c, "srv1"); a = accept(l, NULL, NULL); timeout(a); timeout(c);
    r = shutdown(a, SD_RECEIVE); say("shutdown-receive", r);
    r = send(c, "after", 5, 0); say("send-to-receive-shut", r);
    Sleep(100);
    r = recv(a, buf, sizeof buf, 0); say("recv-receive-shut", r);
    r = send(c, "again", 5, 0); say("send-to-receive-shut-2", r);
    closesocket(a); closesocket(c);

    /* a non-blocking connect */
    c = unix_socket();
    ioctlsocket(c, FIONBIO, &on);
    r = connect_to(c, "srv1"); say("connect-nonblocking", r);
    ready("ready-nonblocking-connect", c);
    get_opt(c, "error-nonblocking-connect", SOL_SOCKET, SO_ERROR);
    a = accept(l, NULL, NULL);
    closesocket(a); closesocket(c);
    c = unix_socket(); ioctlsocket(c, FIONBIO, &on);
    r = connect_to(c, "missing"); say("connect-nonblocking-missing", r);
    ready("ready-nonblocking-missing", c);
    get_opt(c, "error-nonblocking-missing", SOL_SOCKET, SO_ERROR);
    closesocket(c);

    /* the backlog */
    {
        SOCKET bl = unix_socket(), cs[4];
        int i;
        DeleteFileA("srv-bl");
        bind_to(bl, "srv-bl", (int)sizeof(SOCKADDR_UN));
        listen(bl, 1);
        for (i = 0; i < 4; i++) {
            char label[32];
            cs[i] = unix_socket();
            ioctlsocket(cs[i], FIONBIO, &on);
            r = connect_to(cs[i], "srv-bl");
            sprintf(label, "connect-backlog1-%d", i);
            say(label, r);
        }
        for (i = 0; i < 4; i++)
            closesocket(cs[i]);
        closesocket(bl);
        DeleteFileA("srv-bl");
    }

    /* the listener closes with a connection not accepted */
    {
        SOCKET ql = unix_socket(), qc = unix_socket();
        DeleteFileA("srv-q");
        bind_to(ql, "srv-q", (int)sizeof(SOCKADDR_UN));
        listen(ql, 5);
        connect_to(qc, "srv-q");
        timeout(qc);
        closesocket(ql);
        ready("ready-listener-gone", qc);
        r = recv(qc, buf, sizeof buf, 0); say("recv-listener-gone", r);
        r = send(qc, "x", 1, 0); say("send-listener-gone", r);
        closesocket(qc);
        file_info("file-listener-gone", "srv-q");
        s = unix_socket(); r = connect_to(s, "srv-q"); say("connect-listener-gone", r); closesocket(s);
        DeleteFileA("srv-q");
    }

    /* the file deleted while the socket listens */
    {
        SOCKET dl = unix_socket();
        DeleteFileA("srv-del");
        bind_to(dl, "srv-del", (int)sizeof(SOCKADDR_UN));
        listen(dl, 5);
        deleted("delete-listening", "srv-del");
        s = unix_socket(); r = connect_to(s, "srv-del"); say("connect-deleted", r); closesocket(s);
        closesocket(dl);
    }

    /* the peer's process id */
    c2 = unix_socket(); connect_to(c2, "srv1"); a = accept(l, NULL, NULL);
    {
        ULONG pid = 0;
        DWORD got = 0;
        r = WSAIoctl(c2, SIO_AF_UNIX_GETPEERPID, NULL, 0, &pid, sizeof pid, &got, NULL, NULL);
        printf("peerpid-client ret=%d err=%d got=%lu self=%d\n", r, last(r), got, pid == GetCurrentProcessId());
        pid = 0;
        r = WSAIoctl(a, SIO_AF_UNIX_GETPEERPID, NULL, 0, &pid, sizeof pid, &got, NULL, NULL);
        printf("peerpid-accepted ret=%d err=%d got=%lu self=%d\n", r, last(r), got, pid == GetCurrentProcessId());
        r = WSAIoctl(l, SIO_AF_UNIX_GETPEERPID, NULL, 0, &pid, sizeof pid, &got, NULL, NULL);
        printf("peerpid-listener ret=%d err=%d\n", r, last(r));
    }
    closesocket(c2); closesocket(a);

    r = closesocket(l); say("close-listener", r);
    file_info("file-listener-closed", "srv1");
    deleted("delete-listener-file", "srv1");
}

static void readiness(void)
{
    SOCKET l, c, a;
    WSAEVENT el = WSACreateEvent(), ec = WSACreateEvent(), ea = WSACreateEvent();
    char buf[32];
    int r;

    l = unix_socket();
    ready("ready-unbound", l);
    DeleteFileA("srv-ev");
    bind_to(l, "srv-ev", (int)sizeof(SOCKADDR_UN));
    ready("ready-bound", l);
    listen(l, 5);
    r = WSAEventSelect(l, el, FD_ACCEPT | FD_CLOSE); say("eventselect-listener", r);
    c = unix_socket();
    r = WSAEventSelect(c, ec, FD_CONNECT | FD_READ | FD_WRITE | FD_CLOSE); say("eventselect-client", r);
    r = connect_to(c, "srv-ev"); say("connect-eventselect", r);
    net_events("events-listener-pending", l, el);
    net_events("events-client-connected", c, ec);
    a = accept(l, NULL, NULL);
    net_events("events-listener-accepted", l, el);
    r = WSAEventSelect(a, ea, FD_READ | FD_WRITE | FD_CLOSE); say("eventselect-accepted", r);
    net_events("events-accepted-new", a, ea);
    send(c, "abc", 3, 0);
    net_events("events-accepted-data", a, ea);
    net_events("events-accepted-data-again", a, ea);
    r = recv(a, buf, 1, 0);
    net_events("events-accepted-after-part", a, ea);
    r = recv(a, buf, sizeof buf, 0);
    send(a, "xyz", 3, 0);
    net_events("events-client-data", c, ec);
    r = recv(c, buf, sizeof buf, 0);
    shutdown(c, SD_SEND);
    net_events("events-accepted-peer-shut", a, ea);
    closesocket(c);
    net_events("events-accepted-peer-closed", a, ea);
    closesocket(a);
    c = unix_socket();
    WSAEventSelect(c, ec, FD_CONNECT | FD_CLOSE);
    r = connect_to(c, "missing"); say("connect-eventselect-missing", r);
    net_events("events-client-missing", c, ec);
    closesocket(c);
    c = unix_socket(); connect_to(c, "srv-ev"); a = accept(l, NULL, NULL);
    WSAEventSelect(c, ec, FD_READ | FD_CLOSE);
    send(a, "unread", 6, 0);
    Sleep(50);
    net_events("events-client-unread", c, ec);
    closesocket(a);
    net_events("events-client-peer-gone-unread", c, ec);
    closesocket(c);
    closesocket(l);
    DeleteFileA("srv-ev");
    WSACloseEvent(el); WSACloseEvent(ec); WSACloseEvent(ea);
}

static void overlapped(void)
{
    SOCKET l, c, a, as;
    WSAOVERLAPPED ov;
    WSABUF wb;
    char buf[64], ab[2 * (sizeof(SOCKADDR_UN) + 16) + 16];
    DWORD got = 0, flags = 0;
    ULONG_PTR key = 0;
    LPOVERLAPPED done = NULL;
    HANDLE port;
    int r;
    BOOL ok;
    LPFN_ACCEPTEX accept_ex = NULL;
    LPFN_GETACCEPTEXSOCKADDRS addrs_ex = NULL;
    LPFN_CONNECTEX connect_ex = NULL;
    GUID g1 = WSAID_ACCEPTEX, g2 = WSAID_GETACCEPTEXSOCKADDRS, g3 = WSAID_CONNECTEX;

    l = pair("srv-ov", &c, &a);
    memset(&ov, 0, sizeof ov);
    ov.hEvent = WSACreateEvent();
    wb.buf = buf; wb.len = sizeof buf;
    flags = 0;
    r = WSARecv(a, &wb, 1, &got, &flags, &ov, NULL); say("wsarecv-overlapped-empty", r);
    send(c, "overlap", 7, 0);
    r = (int)WaitForSingleObject(ov.hEvent, 2000);
    ok = WSAGetOverlappedResult(a, &ov, &got, FALSE, &flags);
    printf("wsarecv-overlapped-done wait=%d ok=%d got=%lu flags=%lu data=%.*s\n", r, ok, got, flags, (int)got, buf);
    send(c, "ready", 5, 0);
    Sleep(50);
    WSAResetEvent(ov.hEvent);
    r = WSARecv(a, &wb, 1, &got, &flags, &ov, NULL); printf("wsarecv-overlapped-ready ret=%d err=%d got=%lu\n", r, last(r), got);

    port = CreateIoCompletionPort((HANDLE)a, NULL, 7, 0);
    printf("iocp-bind ok=%d gle=%lu\n", port != NULL, port ? 0 : GetLastError());
    memset(&ov, 0, sizeof ov);
    flags = 0;
    r = WSARecv(a, &wb, 1, &got, &flags, &ov, NULL); say("wsarecv-iocp-empty", r);
    send(c, "port", 4, 0);
    ok = GetQueuedCompletionStatus(port, &got, (PULONG_PTR)&key, &done, 2000);
    printf("iocp-recv ok=%d got=%lu key=%lu same=%d\n", ok, got, (unsigned long)key, done == &ov);
    memset(&ov, 0, sizeof ov);
    wb.buf = "sent"; wb.len = 4;
    r = WSASend(a, &wb, 1, &got, 0, &ov, NULL); printf("wsasend-iocp ret=%d err=%d got=%lu\n", r, last(r), got);
    ok = GetQueuedCompletionStatus(port, &got, (PULONG_PTR)&key, &done, 2000);
    printf("iocp-send ok=%d got=%lu key=%lu same=%d\n", ok, got, (unsigned long)key, done == &ov);
    r = recv(c, buf, sizeof buf, 0); printf("recv-wsasend ret=%d data=%.*s\n", r, r > 0 ? r : 0, buf);
    memset(&ov, 0, sizeof ov);
    wb.buf = buf; wb.len = sizeof buf; flags = 0;
    r = WSARecv(a, &wb, 1, &got, &flags, &ov, NULL); say("wsarecv-iocp-close", r);
    closesocket(c);
    ok = GetQueuedCompletionStatus(port, &got, (PULONG_PTR)&key, &done, 2000);
    printf("iocp-peer-close ok=%d gle=%lu got=%lu same=%d\n", ok, ok ? 0 : GetLastError(), got, done == &ov);
    closesocket(a);
    CloseHandle(port);

    r = WSAIoctl(l, SIO_GET_EXTENSION_FUNCTION_POINTER, &g1, sizeof g1, &accept_ex, sizeof accept_ex, &got, NULL, NULL); say("ext-acceptex", r);
    r = WSAIoctl(l, SIO_GET_EXTENSION_FUNCTION_POINTER, &g2, sizeof g2, &addrs_ex, sizeof addrs_ex, &got, NULL, NULL); say("ext-getacceptexsockaddrs", r);
    r = WSAIoctl(l, SIO_GET_EXTENSION_FUNCTION_POINTER, &g3, sizeof g3, &connect_ex, sizeof connect_ex, &got, NULL, NULL); say("ext-connectex", r);
    if (accept_ex && addrs_ex) {
        SOCKADDR *la = NULL, *ra = NULL;
        int ll = 0, rl = 0;
        as = unix_socket();
        memset(&ov, 0, sizeof ov);
        ov.hEvent = WSACreateEvent();
        memset(ab, 0xCC, sizeof ab);
        ok = accept_ex(l, as, ab, 0, sizeof(SOCKADDR_UN) + 16, sizeof(SOCKADDR_UN) + 16, &got, &ov);
        printf("acceptex ok=%d err=%d\n", ok, ok ? 0 : WSAGetLastError());
        c = unix_socket();
        connect_to(c, "srv-ov");
        r = (int)WaitForSingleObject(ov.hEvent, 2000);
        ok = WSAGetOverlappedResult(l, &ov, &got, FALSE, &flags);
        printf("acceptex-done wait=%d ok=%d got=%lu\n", r, ok, got);
        addrs_ex(ab, 0, sizeof(SOCKADDR_UN) + 16, sizeof(SOCKADDR_UN) + 16, &la, &ll, &ra, &rl);
        printf("acceptex-local"); show_addr((SOCKADDR_UN *)la, ll); printf("\n");
        printf("acceptex-remote"); show_addr((SOCKADDR_UN *)ra, rl); printf("\n");
        r = setsockopt(as, SOL_SOCKET, SO_UPDATE_ACCEPT_CONTEXT, (char *)&l, sizeof l); say("acceptex-update-context", r);
        names("acceptex", as);
        closesocket(as); closesocket(c);
    }
    if (connect_ex) {
        SOCKADDR_UN to;
        as = unix_socket();
        memset(&ov, 0, sizeof ov);
        ov.hEvent = WSACreateEvent();
        ok = connect_ex(as, (SOCKADDR *)&to, mk(&to, "srv-ov"), NULL, 0, NULL, &ov);
        printf("connectex-unbound ok=%d err=%d\n", ok, ok ? 0 : WSAGetLastError());
        closesocket(as);
    }

    /* ReadFile and WriteFile of the sockets */
    {
        HANDLE ev = CreateEventA(NULL, TRUE, FALSE, NULL);
        OVERLAPPED fo;
        DWORD n = 0;
        c = unix_socket(); connect_to(c, "srv-ov"); a = accept(l, NULL, NULL); timeout(a); timeout(c);
        memset(&fo, 0, sizeof fo); fo.hEvent = ev;
        ok = WriteFile((HANDLE)c, "file", 4, &n, &fo);
        if (!ok && GetLastError() == ERROR_IO_PENDING)
            ok = GetOverlappedResult((HANDLE)c, &fo, &n, TRUE);
        printf("writefile ok=%d n=%lu gle=%lu\n", ok, n, ok ? 0 : GetLastError());
        memset(&fo, 0, sizeof fo); fo.hEvent = ev;
        ResetEvent(ev);
        ok = ReadFile((HANDLE)a, buf, sizeof buf, &n, &fo);
        if (!ok && GetLastError() == ERROR_IO_PENDING)
            ok = GetOverlappedResult((HANDLE)a, &fo, &n, TRUE);
        printf("readfile ok=%d n=%lu data=%.*s\n", ok, n, (int)n, buf);
        printf("filetype socket=%lu\n", GetFileType((HANDLE)a));
        closesocket(a); closesocket(c);
        CloseHandle(ev);
    }
    closesocket(l);
    DeleteFileA("srv-ov");
}

static int child(const char *path, DWORD parent)
{
    SOCKET c = unix_socket();
    char buf[64];
    int r;
    ULONG pid = 0;
    DWORD got = 0;
    timeout(c);
    r = connect_to(c, path); say("child-connect", r);
    names("child", c);
    r = WSAIoctl(c, SIO_AF_UNIX_GETPEERPID, NULL, 0, &pid, sizeof pid, &got, NULL, NULL);
    printf("child-peerpid ret=%d parent=%d\n", r, pid == parent);
    r = send(c, "from child", 10, 0); say("child-send", r);
    r = recv(c, buf, sizeof buf, 0); printf("child-recv ret=%d err=%d data=%.*s\n", r, last(r), r > 0 ? r : 0, buf);
    r = closesocket(c); say("child-close", r);
    return 3;
}

static void two_processes(const char *self)
{
    SOCKET l = unix_socket(), a;
    char cmd[MAX_PATH * 2], buf[64], lines[2048];
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    SOCKADDR_UN addr;
    int len = sizeof addr, r, n = 0;
    DWORD code = 0, got = 0;
    ULONG pid = 0;

    DeleteFileA("srv-2p");
    bind_to(l, "srv-2p", (int)sizeof(SOCKADDR_UN));
    listen(l, 5);
    sprintf(cmd, "\"%s\" child srv-2p %lu", self, GetCurrentProcessId());
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
    si.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
    si.hStdError = GetStdHandle(STD_ERROR_HANDLE);
    fflush(stdout);
    if (!CreateProcessA(NULL, cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        printf("two-start gle=%lu\n", GetLastError());
        return;
    }
    memset(&addr, 0xCC, sizeof addr);
    a = accept(l, (SOCKADDR *)&addr, &len);
    timeout(a);
    n += sprintf(lines + n, "two-accept ok=%d\n", a != INVALID_SOCKET);
    r = WSAIoctl(a, SIO_AF_UNIX_GETPEERPID, NULL, 0, &pid, sizeof pid, &got, NULL, NULL);
    n += sprintf(lines + n, "two-peerpid ret=%d child=%d\n", r, pid == pi.dwProcessId);
    r = recv(a, buf, sizeof buf, 0);
    n += sprintf(lines + n, "two-recv ret=%d data=%.*s\n", r, r > 0 ? r : 0, buf);
    r = send(a, "from parent", 11, 0);
    n += sprintf(lines + n, "two-send ret=%d\n", r);
    r = recv(a, buf, sizeof buf, 0);
    n += sprintf(lines + n, "two-recv-end ret=%d err=%d\n", r, last(r));
    WaitForSingleObject(pi.hProcess, 10000);
    GetExitCodeProcess(pi.hProcess, &code);
    fputs(lines, stdout);
    printf("two-accept-addr");
    show_addr(&addr, len);
    printf("\n");
    names("two-accepted", a);
    printf("two-child-exit code=%lu\n", code);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
    closesocket(a);
    closesocket(l);
    file_info("file-two", "srv-2p");
    DeleteFileA("srv-2p");
}

/* Round 2 (`st2175`): a stream's sends, receives and ends, each case on a
 * fresh pair (round 1's MSG_OOB send aborted the connection the cases
 * after it used). */
static void st_ready(const char *label, SOCKET s)
{
    char l[64];
    u_long n = 0xDEAD;
    int r = ioctlsocket(s, FIONREAD, &n);
    sprintf(l, "st %s", label);
    ready(l, s);
    printf("st %s-fionread ret=%d err=%d n=%lu\n", label, r, last(r), n);
}

static void st_recv(const char *label, SOCKET s, int len, int flags)
{
    char buf[64];
    int r = recv(s, buf, len, flags);
    printf("st %s ret=%d err=%d data=%.*s\n", label, r, last(r), r > 0 ? r : 0, buf);
}

static void st_send(const char *label, SOCKET s, const char *data, int len, int flags)
{
    int r = send(s, data, len, flags);
    printf("st %s ret=%d err=%d\n", label, r, last(r));
}

static void st_error(const char *label, SOCKET s)
{
    int v = 0x5A5A, len = sizeof v, r;
    r = getsockopt(s, SOL_SOCKET, SO_ERROR, (char *)&v, &len);
    printf("st %s-so-error ret=%d val=%d\n", label, r, v);
}

static void streams(void)
{
    SOCKET l, c, a;
    u_long on = 1;
    int r;
    DWORD ms;

    l = unix_socket();
    DeleteFileA("srv-st");
    bind_to(l, "srv-st", (int)sizeof(SOCKADDR_UN));
    listen(l, 5);
#define PAIR() do { c = unix_socket(); connect_to(c, "srv-st"); a = accept(l, NULL, NULL); timeout(c); timeout(a); } while (0)
#define UNPAIR() do { closesocket(c); closesocket(a); } while (0)

    /* receives of an empty connection */
    PAIR();
    st_ready("empty", a);
    ioctlsocket(a, FIONBIO, &on);
    st_recv("recv-nonblocking-empty", a, 64, 0);
    st_recv("recv-zero-len-empty", a, 0, 0);
    st_recv("recv-peek-empty", a, 64, MSG_PEEK);
    st_send("send-empty", c, "", 0, 0);
    st_ready("after-send-empty", a);
    st_recv("recv-after-send-empty", a, 64, 0);
    on = 0; ioctlsocket(a, FIONBIO, &on); on = 1;
    ms = 300;
    setsockopt(a, SOL_SOCKET, SO_RCVTIMEO, (char *)&ms, sizeof ms);
    st_recv("recv-timeout", a, 64, 0);
    st_ready("after-timeout", a);
    st_send("send-after-timeout", c, "ok", 2, 0);
    st_recv("recv-after-timeout", a, 64, 0);
    UNPAIR();

    /* data: peek, parts, a zero-length recv with data, waitall */
    PAIR();
    st_send("send-hello", c, "hello world", 11, 0);
    Sleep(50);
    st_ready("data", a);
    st_recv("recv-zero-len-data", a, 0, 0);
    st_recv("recv-peek", a, 5, MSG_PEEK);
    st_recv("recv-waitall-part", a, 6, MSG_WAITALL);
    st_recv("recv-rest", a, 64, 0);
    st_send("send-two-a", c, "ab", 2, 0);
    st_send("send-two-b", c, "cd", 2, 0);
    Sleep(50);
    st_recv("recv-two", a, 64, 0);
    UNPAIR();

    /* a non-blocking sender fills the connection */
    PAIR();
    {
        static char big[1 << 16];
        int total = 0, got = 0;
        ioctlsocket(c, FIONBIO, &on);
        for (;;) {
            r = send(c, big, sizeof big, 0);
            if (r == SOCKET_ERROR)
                break;
            total += r;
            if (total > 64 << 20)
                break;
        }
        printf("st send-fill total=%d last=%d err=%d\n", total, r, last(r));
        r = send(c, big, 1, 0);
        printf("st send-fill-one ret=%d err=%d\n", r, last(r));
        st_ready("full-sender", c);
        st_ready("full-receiver", a);
        r = recv(a, big, 1000, 0);
        printf("st recv-from-full ret=%d\n", r);
        st_ready("full-sender-after-1000", c);
        ioctlsocket(a, FIONBIO, &on);
        for (;;) {
            r = recv(a, big, sizeof big, 0);
            if (r <= 0)
                break;
            got += r;
        }
        printf("st recv-drain got=%d last=%d err=%d\n", got, r, last(r));
        st_ready("drained-sender", c);
    }
    UNPAIR();

    /* SO_SNDBUF and SO_RCVBUF made small, then filled */
    PAIR();
    {
        static char big[1 << 16];
        int total = 0, v = 4096;
        setsockopt(c, SOL_SOCKET, SO_SNDBUF, (char *)&v, sizeof v);
        setsockopt(a, SOL_SOCKET, SO_RCVBUF, (char *)&v, sizeof v);
        ioctlsocket(c, FIONBIO, &on);
        for (;;) {
            r = send(c, big, 1000, 0);
            if (r == SOCKET_ERROR)
                break;
            total += r;
            if (total > 64 << 20)
                break;
        }
        printf("st send-fill-small total=%d err=%d\n", total, last(r));
    }
    UNPAIR();

    /* the client shuts its send side */
    PAIR();
    st_send("send-before-shut", c, "tail", 4, 0);
    r = shutdown(c, SD_SEND); printf("st shutdown-send ret=%d err=%d\n", r, last(r));
    Sleep(50);
    st_ready("peer-shut-unread", a);
    st_recv("recv-peer-shut-data", a, 64, 0);
    st_ready("peer-shut-read", a);
    st_recv("recv-peer-shut", a, 64, 0);
    st_recv("recv-peer-shut-2", a, 64, 0);
    st_send("send-after-shut", c, "late", 4, 0);
    st_ready("shut-self", c);
    st_send("send-to-shut", a, "back", 4, 0);
    st_recv("recv-shut-self", c, 64, 0);
    r = shutdown(c, SD_SEND); printf("st shutdown-send-again ret=%d err=%d\n", r, last(r));
    r = shutdown(a, SD_SEND); printf("st shutdown-send-both ret=%d err=%d\n", r, last(r));
    Sleep(50);
    st_ready("both-shut", c);
    st_recv("recv-both-shut", c, 64, 0);
    st_error("both-shut", c);
    UNPAIR();

    /* SD_BOTH */
    PAIR();
    r = shutdown(c, SD_BOTH); printf("st shutdown-both ret=%d err=%d\n", r, last(r));
    Sleep(50);
    st_ready("shut-both-self", c);
    st_recv("recv-shut-both-self", c, 64, 0);
    st_send("send-shut-both-self", c, "x", 1, 0);
    st_ready("shut-both-peer", a);
    st_recv("recv-shut-both-peer", a, 64, 0);
    st_send("send-to-shut-both", a, "y", 1, 0);
    Sleep(50);
    st_send("send-to-shut-both-2", a, "y", 1, 0);
    UNPAIR();

    /* SD_RECEIVE with nothing coming, then data coming */
    PAIR();
    r = shutdown(a, SD_RECEIVE); printf("st shutdown-receive ret=%d err=%d\n", r, last(r));
    st_ready("receive-shut", a);
    st_recv("recv-receive-shut-empty", a, 64, 0);
    st_send("send-from-receive-shut", a, "out", 3, 0);
    st_recv("recv-from-receive-shut", c, 64, 0);
    UNPAIR();

    /* the client closes gracefully with data its peer has not read */
    PAIR();
    st_send("send-then-close", c, "bye", 3, 0);
    closesocket(c);
    Sleep(50);
    st_ready("peer-closed-unread", a);
    st_recv("recv-peer-closed-data", a, 64, 0);
    st_ready("peer-closed-read", a);
    st_recv("recv-peer-closed", a, 64, 0);
    st_send("send-to-closed", a, "x", 1, 0);
    Sleep(50);
    st_ready("after-send-to-closed", a);
    st_send("send-to-closed-2", a, "x", 1, 0);
    st_recv("recv-after-send-to-closed", a, 64, 0);
    st_error("closed", a);
    closesocket(a);

    /* closed with data unread: the peer is reset */
    PAIR();
    st_send("send-unread", c, "unread", 6, 0);
    Sleep(50);
    closesocket(a);
    Sleep(50);
    st_ready("reset", c);
    st_error("reset", c);
    st_recv("recv-reset", c, 64, 0);
    st_recv("recv-reset-2", c, 64, 0);
    st_send("send-reset", c, "x", 1, 0);
    st_ready("reset-after", c);
    closesocket(c);

    /* SO_LINGER 0: a close that resets */
    PAIR();
    {
        struct linger lg = { 1, 0 };
        setsockopt(a, SOL_SOCKET, SO_LINGER, (char *)&lg, sizeof lg);
        closesocket(a);
        Sleep(50);
        st_ready("linger0", c);
        st_recv("recv-linger0", c, 64, 0);
        closesocket(c);
    }

    /* MSG_OOB: what it does to the connection */
    PAIR();
    st_recv("recv-oob-nothing", a, 64, MSG_OOB);
    st_ready("after-recv-oob", a);
    st_send("send-after-recv-oob", c, "z", 1, 0);
    st_recv("recv-after-recv-oob", a, 64, 0);
    UNPAIR();
    PAIR();
    st_send("send-oob", c, "x", 1, MSG_OOB);
    Sleep(50);
    st_ready("oob-sender", c);
    st_ready("oob-receiver", a);
    st_error("oob-sender", c);
    st_recv("recv-after-oob", a, 64, 0);
    st_send("send-after-oob", c, "y", 1, 0);
    UNPAIR();
    PAIR();
    st_send("send-dontroute", c, "d", 1, MSG_DONTROUTE);
    st_send("send-bad-flag", c, "d", 1, 0x400);
    st_recv("recv-after-flags", a, 64, 0);
    UNPAIR();

    /* a non-blocking accept with none waiting, a blocking listener's FIONREAD */
    ioctlsocket(l, FIONBIO, &on);
    {
        SOCKET x = accept(l, NULL, NULL);
        printf("st accept-nonblocking-none ok=%d err=%d\n", x != INVALID_SOCKET, x == INVALID_SOCKET ? WSAGetLastError() : 0);
    }
    st_ready("listener", l);
    st_recv("recv-listener", l, 64, 0);
    st_send("send-listener", l, "x", 1, 0);
    {
        SOCKET u = unix_socket();
        st_recv("recv-unconnected", u, 64, 0);
        st_send("send-unconnected", u, "x", 1, 0);
        closesocket(u);
    }
    /* an accepted socket of a non-blocking listener */
    c = unix_socket(); connect_to(c, "srv-st");
    Sleep(50);
    a = accept(l, NULL, NULL);
    st_recv("recv-accepted-of-nonblocking", a, 64, 0);
    UNPAIR();
#undef PAIR
#undef UNPAIR
    closesocket(l);
    DeleteFileA("srv-st");
}

int main(int argc, char **argv)
{
    WSADATA wd;
    char self[MAX_PATH], dir[MAX_PATH];
    setvbuf(stdout, NULL, _IONBF, 0);
    WSAStartup(MAKEWORD(2, 2), &wd);
    if (argc >= 4 && strcmp(argv[1], "child") == 0)
        return child(argv[2], (DWORD)strtoul(argv[3], NULL, 10));
    GetModuleFileNameA(NULL, self, sizeof self);
    GetCurrentDirectoryA(sizeof dir, dir);
    sprintf(T, "%s\\", dir);
    TL = strlen(T);
    if (argc >= 2 && strcmp(argv[1], "st2175") == 0) {
        streams();
        printf("st done\n");
        return 0;
    }
    printf("sizeof sockaddr_un=%d sun_path=%d\n", (int)sizeof(SOCKADDR_UN), (int)sizeof(((SOCKADDR_UN *)0)->sun_path));
    protocols();
    create();
    options();
    binds();
    connects();
    readiness();
    overlapped();
    two_processes(self);
    printf("done\n");
    return 0;
}
