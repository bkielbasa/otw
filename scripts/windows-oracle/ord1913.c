/* Which export ordinal of ws2_32.dll and of wsock32.dll is which Winsock
 * function (#1913): CPython's _socket.pyd imports ws2_32 by ordinal, and
 * OTW read ws2_32's ordinals as wsock32's (#10 ran inet_addr, not
 * ioctlsocket).
 *
 * Built: cl /nologo /W3 ord1913.c
 * Prints lines of
 *   DLL ORDINAL NAME
 * for every ordinal from 1 to 1200 whose address is one of the named
 * functions' (a forwarder resolves to its target), and
 *   DLL - NAME
 * for a name the DLL does not export.
 */
#include <windows.h>
#include <stdio.h>

static const char *names[] = {
    "accept", "bind", "closesocket", "connect", "getpeername", "getsockname", "getsockopt",
    "htonl", "htons", "inet_addr", "inet_ntoa", "ioctlsocket", "listen", "ntohl", "ntohs",
    "recv", "recvfrom", "select", "send", "sendto", "setsockopt", "shutdown", "socket",
    "gethostbyaddr", "gethostbyname", "getprotobyname", "getprotobynumber", "getservbyname",
    "getservbyport", "gethostname", "WSAAsyncSelect", "WSAAsyncGetHostByAddr",
    "WSAAsyncGetHostByName", "WSAAsyncGetProtoByNumber", "WSAAsyncGetProtoByName",
    "WSAAsyncGetServByPort", "WSAAsyncGetServByName", "WSACancelAsyncRequest",
    "WSASetBlockingHook", "WSAUnhookBlockingHook", "WSAGetLastError", "WSASetLastError",
    "WSACancelBlockingCall", "WSAIsBlocking", "WSAStartup", "WSACleanup", "__WSAFDIsSet",
    "WSARecvEx", "WEP",
};

static void scan(const char *dll)
{
    HMODULE h = LoadLibraryA(dll);
    FARPROC by_name[sizeof names / sizeof names[0]];
    int i, n;
    if (!h) {
        printf("%s not loaded %lu\n", dll, GetLastError());
        return;
    }
    for (i = 0; i < (int)(sizeof names / sizeof names[0]); i++) {
        by_name[i] = GetProcAddress(h, names[i]);
        if (!by_name[i])
            printf("%s - %s\n", dll, names[i]);
    }
    for (n = 1; n <= 1200; n++) {
        FARPROC p = GetProcAddress(h, MAKEINTRESOURCEA(n));
        if (!p)
            continue;
        for (i = 0; i < (int)(sizeof names / sizeof names[0]); i++)
            if (by_name[i] == p)
                printf("%s %d %s\n", dll, n, names[i]);
    }
}

int main(void)
{
    scan("ws2_32.dll");
    scan("wsock32.dll");
    return 0;
}
