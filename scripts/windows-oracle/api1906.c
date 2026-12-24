/* What Windows answers for calls qBittorrent 5.3.1 makes at start-up
 * (#1906):
 *
 * - s2a-*: WSAStringToAddressW and WSAStringToAddressA: IPv4 and IPv6
 *   text with and without a port and a scope, other families, text that
 *   is no address, lengths too small; what is written to the SOCKADDR
 *   and to the length.
 * - a2s-*: WSAAddressToStringW and WSAAddressToStringA: the text of
 *   IPv4 and IPv6 addresses with and without a port, a scope and a flow
 *   label, a buffer too small, a SOCKADDR length too small, another
 *   family; what is written to the length.
 * - vol-*: GetVolumeNameForVolumeMountPointW (and A) of a drive's root,
 *   of a drive without its backslash, of a folder, of a drive there is
 *   none of, with a buffer too small. The GUID is printed as its shape.
 * - ws-*: SetProcessWorkingSetSizeEx and GetProcessWorkingSetSizeEx:
 *   (-1, -1), sizes, the flags, conflicting flags, a handle that is none.
 * - ord-*: which of SHELL32's exports is its ordinal 6.
 *
 * cl /nologo /W3 /MT api1906.c
 */
#define _CRT_SECURE_NO_WARNINGS
#define _WINSOCK_DEPRECATED_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

#pragma comment(lib, "ws2_32.lib")
#pragma comment(lib, "shell32.lib")

static void hex(const BYTE *b, DWORD n)
{
    DWORD i;
    for (i = 0; i < n; i++) printf("%02x", b[i]);
}

static void s2a(const char *label, const wchar_t *text, INT family, INT room)
{
    BYTE out[64];
    INT len = room;
    int r;
    memset(out, 0xCC, sizeof out);
    SetLastError(0xBEEF);
    WSASetLastError(0xBEEF);
    r = WSAStringToAddressW((LPWSTR)text, family, NULL, (LPSOCKADDR)out, &len);
    printf("s2a-%s ret=%d wsa=%d len=%d bytes=", label, r, WSAGetLastError(), len);
    hex(out, room > 0 && room < 40 ? (DWORD)room : 40);
    printf("\n");
}

static void s2a_a(const char *label, const char *text, INT family, INT room)
{
    BYTE out[64];
    INT len = room;
    int r;
    memset(out, 0xCC, sizeof out);
    WSASetLastError(0xBEEF);
    r = WSAStringToAddressA((LPSTR)text, family, NULL, (LPSOCKADDR)out, &len);
    printf("s2a-A-%s ret=%d wsa=%d len=%d bytes=", label, r, WSAGetLastError(), len);
    hex(out, room > 0 && room < 40 ? (DWORD)room : 40);
    printf("\n");
}

static void a2s(const char *label, const void *addr, DWORD addrlen, DWORD room)
{
    wchar_t buf[128];
    DWORD len = room;
    int r;
    wmemset(buf, L'#', 128);
    buf[127] = 0;
    WSASetLastError(0xBEEF);
    r = WSAAddressToStringW((LPSOCKADDR)addr, addrlen, NULL, buf, &len);
    printf("a2s-%s ret=%d wsa=%d len=%lu text=", label, r, WSAGetLastError(), len);
    if (r == 0) printf("%ls", buf); else printf("(first %04x)", buf[0]);
    printf("\n");
}

static void a2s_a(const char *label, const void *addr, DWORD addrlen, DWORD room)
{
    char buf[128];
    DWORD len = room;
    int r;
    memset(buf, '#', 128);
    buf[127] = 0;
    WSASetLastError(0xBEEF);
    r = WSAAddressToStringA((LPSOCKADDR)addr, addrlen, NULL, buf, &len);
    printf("a2s-A-%s ret=%d wsa=%d len=%lu text=", label, r, WSAGetLastError(), len);
    if (r == 0) printf("%s", buf); else printf("(first %02x)", (BYTE)buf[0]);
    printf("\n");
}

/* A volume name's shape: \\?\Volume{8-4-4-4-12}\ with the hex digits as x. */
static void shape(const wchar_t *s)
{
    int in_guid = 0;
    for (; *s; s++) {
        wchar_t c = *s;
        if (c == L'{') in_guid = 1;
        if (c == L'}') in_guid = 0;
        if (in_guid && ((c >= L'0' && c <= L'9') || (c >= L'a' && c <= L'f'))) putchar('x');
        else putchar((char)c);
    }
}

static void vol(const char *label, const wchar_t *path, DWORD room)
{
    wchar_t buf[128];
    BOOL r;
    wmemset(buf, L'#', 128);
    buf[127] = 0;
    SetLastError(0xBEEF);
    r = GetVolumeNameForVolumeMountPointW(path, buf, room);
    printf("vol-%s ret=%d gle=%lu text=", label, r, GetLastError());
    if (r) shape(buf); else printf("(first %04x)", buf[0]);
    printf("\n");
}

static void ws(const char *label, HANDLE h, SIZE_T lo, SIZE_T hi, DWORD flags)
{
    SIZE_T glo = 0, ghi = 0;
    DWORD gflags = 0xBEEF;
    BOOL r, g;
    SetLastError(0xBEEF);
    r = SetProcessWorkingSetSizeEx(h, lo, hi, flags);
    printf("ws-%s ret=%d gle=%lu", label, r, GetLastError());
    SetLastError(0xBEEF);
    g = GetProcessWorkingSetSizeEx(GetCurrentProcess(), &glo, &ghi, &gflags);
    printf(" get=%d min=%llu max=%llu flags=%lu\n", g, (unsigned long long)glo, (unsigned long long)ghi, gflags);
}

static void ordinals(void)
{
    HMODULE shell = LoadLibraryW(L"shell32.dll");
    BYTE *base = (BYTE *)shell;
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)(base + ((IMAGE_DOS_HEADER *)base)->e_lfanew);
    IMAGE_DATA_DIRECTORY dir = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_EXPORT];
    IMAGE_EXPORT_DIRECTORY *ex = (IMAGE_EXPORT_DIRECTORY *)(base + dir.VirtualAddress);
    DWORD *names = (DWORD *)(base + ex->AddressOfNames);
    WORD *ords = (WORD *)(base + ex->AddressOfNameOrdinals);
    DWORD i, want;
    printf("ord-base %lu\n", ex->Base);
    for (want = 2; want <= 8; want++) {
        int found = 0;
        for (i = 0; i < ex->NumberOfNames; i++) {
            if (ords[i] + ex->Base == want) {
                printf("ord-%lu name=%s\n", want, (char *)(base + names[i]));
                found = 1;
            }
        }
        if (!found)
            printf("ord-%lu noname same=%d\n", want,
                   GetProcAddress(shell, (LPCSTR)(ULONG_PTR)want) != NULL &&
                       GetProcAddress(shell, (LPCSTR)(ULONG_PTR)want) == GetProcAddress(shell, "SHDefExtractIconW"));
    }
    printf("ord-6-is-SHDefExtractIconW=%d\n",
           GetProcAddress(shell, (LPCSTR)6) == GetProcAddress(shell, "SHDefExtractIconW"));
}

static void order(const char *label, SOCKET s, int out)
{
    u_long l = 0xCCCCCCCC;
    u_short w = 0xCCCC;
    int r;
    WSASetLastError(0xBEEF);
    r = WSAHtonl(s, 0x11223344, out ? &l : NULL);
    printf("r2-ord-%s htonl ret=%d wsa=%d value=%08lx\n", label, r, WSAGetLastError(), l);
    l = 0xCCCCCCCC;
    WSASetLastError(0xBEEF);
    r = WSANtohl(s, 0x11223344, out ? &l : NULL);
    printf("r2-ord-%s ntohl ret=%d wsa=%d value=%08lx\n", label, r, WSAGetLastError(), l);
    WSASetLastError(0xBEEF);
    r = WSAHtons(s, 0x1122, out ? &w : NULL);
    printf("r2-ord-%s htons ret=%d wsa=%d value=%04x\n", label, r, WSAGetLastError(), w);
    w = 0xCCCC;
    WSASetLastError(0xBEEF);
    r = WSANtohs(s, 0x1122, out ? &w : NULL);
    printf("r2-ord-%s ntohs ret=%d wsa=%d value=%04x\n", label, r, WSAGetLastError(), w);
}

/* Round 2: WSAHtonl and its kin; the working set's smallest sizes. */
static void round2(void)
{
    SOCKET tcp = socket(AF_INET, SOCK_STREAM, 0);
    SOCKET udp = socket(AF_INET, SOCK_DGRAM, 0);
    HANDLE event = CreateEventW(NULL, FALSE, FALSE, NULL);
    SYSTEM_INFO info;
    SIZE_T page;
    order("tcp", tcp, 1);
    order("udp", udp, 1);
    order("tcp-null", tcp, 0);
    order("invalid", INVALID_SOCKET, 1);
    order("zero", 0, 1);
    order("event", (SOCKET)event, 1);
    order("invalid-null", INVALID_SOCKET, 0);
    closesocket(udp);
    order("closed", udp, 1);
    GetSystemInfo(&info);
    page = info.dwPageSize;
    printf("r2-page %lu\n", (unsigned long)page);
    ws("r2-min19", GetCurrentProcess(), 19 * page, 64 << 20, 0);
    ws("r2-min20", GetCurrentProcess(), 20 * page, 64 << 20, 0);
    ws("r2-min21", GetCurrentProcess(), 21 * page, 64 << 20, 0);
    ws("r2-max12", GetCurrentProcess(), 20 * page, 12 * page, 0);
    ws("r2-max-eq-min", GetCurrentProcess(), 20 * page, 20 * page, 0);
    ws("r2-max-min1", GetCurrentProcess(), 20 * page, 21 * page, 0);
    ws("r2-max-min12", GetCurrentProcess(), 20 * page, 32 * page, 0);
    ws("r2-max-min13", GetCurrentProcess(), 20 * page, 33 * page, 0);
    ws("r2-max-min-big", GetCurrentProcess(), 20 * page, 1 << 30, 0);
    ws("r2-min-minus1", GetCurrentProcess(), (SIZE_T)-1, 64 << 20, 0);
    ws("r2-max-minus1", GetCurrentProcess(), 4 << 20, (SIZE_T)-1, 0);
    ws("r2-min-0", GetCurrentProcess(), 0, 64 << 20, 0);
    ws("r2-max-0", GetCurrentProcess(), 4 << 20, 0, 0);
    ws("r2-max-enable-min-enable", GetCurrentProcess(), 4 << 20, 64 << 20, QUOTA_LIMITS_HARDWS_MIN_ENABLE | QUOTA_LIMITS_HARDWS_MAX_ENABLE);
    ws("r2-minus1-flags", GetCurrentProcess(), (SIZE_T)-1, (SIZE_T)-1, QUOTA_LIMITS_HARDWS_MAX_DISABLE);
    ws("r2-max-both", GetCurrentProcess(), 4 << 20, 64 << 20, QUOTA_LIMITS_HARDWS_MAX_ENABLE | QUOTA_LIMITS_HARDWS_MAX_DISABLE);
    {
        SIZE_T lo = 0, hi = 0;
        BOOL r;
        DWORD flags = 0;
        SetLastError(0xBEEF);
        r = GetProcessWorkingSetSize(GetCurrentProcess(), &lo, &hi);
        printf("r2-get-plain ret=%d gle=%lu min=%llu max=%llu\n", r, GetLastError(), (unsigned long long)lo, (unsigned long long)hi);
        SetLastError(0xBEEF);
        r = GetProcessWorkingSetSizeEx(NULL, &lo, &hi, &flags);
        printf("r2-get-null ret=%d gle=%lu\n", r, GetLastError());
    }
    {
        STARTUPINFOW si;
        PROCESS_INFORMATION pi;
        wchar_t line[] = L"cmd.exe /c exit 0";
        SIZE_T lo = 0, hi = 0;
        DWORD flags = 0;
        BOOL r;
        memset(&si, 0, sizeof si);
        si.cb = sizeof si;
        if (CreateProcessW(NULL, line, NULL, NULL, FALSE, CREATE_SUSPENDED, NULL, NULL, &si, &pi)) {
            SetLastError(0xBEEF);
            r = GetProcessWorkingSetSizeEx(pi.hProcess, &lo, &hi, &flags);
            printf("r2-get-child ret=%d gle=%lu min=%llu max=%llu flags=%lu\n", r, GetLastError(), (unsigned long long)lo, (unsigned long long)hi, flags);
            SetLastError(0xBEEF);
            r = SetProcessWorkingSetSizeEx(pi.hProcess, 4 << 20, 64 << 20, 0);
            printf("r2-set-child ret=%d gle=%lu\n", r, GetLastError());
            TerminateProcess(pi.hProcess, 0);
            CloseHandle(pi.hThread);
            CloseHandle(pi.hProcess);
        }
    }
}

int main(int argc, char **argv)
{
    WSADATA data;
    struct sockaddr_in v4;
    struct sockaddr_in6 v6;
    WSAStartup(MAKEWORD(2, 2), &data);
    if (argc > 1 && strcmp(argv[1], "r2") == 0) {
        round2();
        return 0;
    }

    s2a("v4", L"1.2.3.4", AF_INET, 16);
    s2a("v4-port", L"1.2.3.4:80", AF_INET, 16);
    s2a("v4-port0", L"1.2.3.4:0", AF_INET, 16);
    s2a("v4-port-big", L"1.2.3.4:70000", AF_INET, 16);
    s2a("v4-port-empty", L"1.2.3.4:", AF_INET, 16);
    s2a("v4-short", L"1.2.3", AF_INET, 16);
    s2a("v4-one", L"16909060", AF_INET, 16);
    s2a("v4-hex", L"0x7f.0.0.1", AF_INET, 16);
    s2a("v4-octal", L"010.0.0.1", AF_INET, 16);
    s2a("v4-space", L" 1.2.3.4", AF_INET, 16);
    s2a("v4-trail", L"1.2.3.4 ", AF_INET, 16);
    s2a("v4-name", L"localhost", AF_INET, 16);
    s2a("v4-empty", L"", AF_INET, 16);
    s2a("v4-room8", L"1.2.3.4", AF_INET, 8);
    s2a("v4-room15", L"1.2.3.4", AF_INET, 15);
    s2a("v4-room28", L"1.2.3.4", AF_INET, 28);
    s2a("v4-as-v6", L"1.2.3.4", AF_INET6, 28);
    s2a("v6", L"::1", AF_INET6, 28);
    s2a("v6-full", L"2001:db8::8:800:200c:417a", AF_INET6, 28);
    s2a("v6-port", L"[::1]:443", AF_INET6, 28);
    s2a("v6-brackets", L"[::1]", AF_INET6, 28);
    s2a("v6-scope", L"fe80::1%5", AF_INET6, 28);
    s2a("v6-scope-port", L"[fe80::1%5]:80", AF_INET6, 28);
    s2a("v6-mapped", L"::ffff:1.2.3.4", AF_INET6, 28);
    s2a("v6-room16", L"::1", AF_INET6, 16);
    s2a("v6-room27", L"::1", AF_INET6, 27);
    s2a("v6-as-v4", L"::1", AF_INET, 16);
    s2a("v6-bad", L"1:2:3", AF_INET6, 28);
    s2a("unspec-v4", L"1.2.3.4", AF_UNSPEC, 28);
    s2a("unspec-v6", L"::1", AF_UNSPEC, 28);
    s2a("family17", L"1.2.3.4", 17, 28);
    s2a_a("v4-port", "1.2.3.4:80", AF_INET, 16);
    s2a_a("v6-port", "[::1]:443", AF_INET6, 28);
    s2a_a("bad", "nope", AF_INET, 16);
    {
        INT len = 16;
        int r;
        WSASetLastError(0xBEEF);
        r = WSAStringToAddressW(L"1.2.3.4", AF_INET, NULL, NULL, &len);
        printf("s2a-null-out ret=%d wsa=%d len=%d\n", r, WSAGetLastError(), len);
    }

    memset(&v4, 0, sizeof v4);
    v4.sin_family = AF_INET;
    v4.sin_addr.s_addr = htonl(0x01020304);
    a2s("v4", &v4, sizeof v4, 64);
    v4.sin_port = htons(80);
    a2s("v4-port", &v4, sizeof v4, 64);
    a2s("v4-room10", &v4, sizeof v4, 10);
    a2s("v4-room11", &v4, sizeof v4, 11);
    a2s("v4-room0", &v4, sizeof v4, 0);
    a2s("v4-addrlen8", &v4, 8, 64);
    a2s("v4-addrlen15", &v4, 15, 64);
    a2s("v4-addrlen28", &v4, 28, 64);
    memset(v4.sin_zero, 0x55, 8);
    a2s("v4-zero-junk", &v4, sizeof v4, 64);
    a2s_a("v4-port", &v4, sizeof v4, 64);
    a2s_a("v4-room10", &v4, sizeof v4, 10);
    memset(&v6, 0, sizeof v6);
    v6.sin6_family = AF_INET6;
    v6.sin6_addr.s6_addr[15] = 1;
    a2s("v6", &v6, sizeof v6, 64);
    v6.sin6_port = htons(443);
    a2s("v6-port", &v6, sizeof v6, 64);
    v6.sin6_port = 0;
    v6.sin6_addr.s6_addr[0] = 0xfe;
    v6.sin6_addr.s6_addr[1] = 0x80;
    v6.sin6_scope_id = 5;
    a2s("v6-scope", &v6, sizeof v6, 64);
    v6.sin6_port = htons(80);
    a2s("v6-scope-port", &v6, sizeof v6, 64);
    v6.sin6_flowinfo = htonl(7);
    a2s("v6-flow", &v6, sizeof v6, 64);
    a2s("v6-addrlen24", &v6, 24, 64);
    a2s("v6-addrlen16", &v6, 16, 64);
    a2s("v6-room5", &v6, sizeof v6, 5);
    a2s_a("v6-scope-port", &v6, sizeof v6, 64);
    memset(&v6, 0, sizeof v6);
    v6.sin6_family = AF_INET6;
    v6.sin6_addr.s6_addr[10] = 0xff;
    v6.sin6_addr.s6_addr[11] = 0xff;
    v6.sin6_addr.s6_addr[12] = 1;
    v6.sin6_addr.s6_addr[15] = 4;
    a2s("v6-mapped", &v6, sizeof v6, 64);
    v4.sin_family = 17;
    a2s("family17", &v4, sizeof v4, 64);
    {
        DWORD len = 64;
        int r;
        wchar_t buf[64];
        WSASetLastError(0xBEEF);
        r = WSAAddressToStringW(NULL, 16, NULL, buf, &len);
        printf("a2s-null-addr ret=%d wsa=%d len=%lu\n", r, WSAGetLastError(), len);
        v4.sin_family = AF_INET;
        WSASetLastError(0xBEEF);
        r = WSAAddressToStringW((LPSOCKADDR)&v4, sizeof v4, NULL, NULL, &len);
        printf("a2s-null-buf ret=%d wsa=%d len=%lu\n", r, WSAGetLastError(), len);
    }

    vol("root", L"C:\\", 50);
    vol("root-big", L"C:\\", 128);
    vol("root-lower", L"c:\\", 50);
    vol("nobackslash", L"C:", 50);
    vol("folder", L"C:\\Windows\\", 50);
    vol("folder-noslash", L"C:\\Windows", 50);
    vol("nodrive", L"Q:\\", 50);
    vol("room49", L"C:\\", 49);
    vol("room48", L"C:\\", 48);
    vol("room10", L"C:\\", 10);
    vol("room0", L"C:\\", 0);
    vol("volume", L"\\\\?\\GLOBALROOT\\", 50);
    {
        wchar_t first[64];
        if (GetVolumeNameForVolumeMountPointW(L"C:\\", first, 64)) {
            vol("of-volume", first, 50);
        }
    }
    {
        char buf[64];
        BOOL r;
        SetLastError(0xBEEF);
        r = GetVolumeNameForVolumeMountPointA("C:\\", buf, 50);
        printf("vol-A-root ret=%d gle=%lu len=%u\n", r, GetLastError(), (unsigned)(r ? strlen(buf) : 0));
    }

    ws("minus1", GetCurrentProcess(), (SIZE_T)-1, (SIZE_T)-1, 0);
    ws("sizes", GetCurrentProcess(), 4 << 20, 64 << 20, 0);
    ws("disable", GetCurrentProcess(), 4 << 20, 64 << 20, QUOTA_LIMITS_HARDWS_MIN_DISABLE | QUOTA_LIMITS_HARDWS_MAX_DISABLE);
    ws("enable-max", GetCurrentProcess(), 4 << 20, 64 << 20, QUOTA_LIMITS_HARDWS_MAX_ENABLE);
    ws("min-both", GetCurrentProcess(), 4 << 20, 64 << 20, QUOTA_LIMITS_HARDWS_MIN_ENABLE | QUOTA_LIMITS_HARDWS_MIN_DISABLE);
    ws("badflag", GetCurrentProcess(), 4 << 20, 64 << 20, 0x100);
    ws("min-over-max", GetCurrentProcess(), 64 << 20, 4 << 20, 0);
    ws("zero-zero", GetCurrentProcess(), 0, 0, 0);
    ws("tiny", GetCurrentProcess(), 4096, 8192, 0);
    ws("null-handle", NULL, (SIZE_T)-1, (SIZE_T)-1, 0);
    ws("bad-handle", (HANDLE)(ULONG_PTR)0x1234, (SIZE_T)-1, (SIZE_T)-1, 0);
    {
        BOOL r;
        SetLastError(0xBEEF);
        r = SetProcessWorkingSetSize(GetCurrentProcess(), (SIZE_T)-1, (SIZE_T)-1);
        printf("ws-plain-minus1 ret=%d gle=%lu\n", r, GetLastError());
    }

    ordinals();
    return 0;
}
