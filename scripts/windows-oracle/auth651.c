/* WinHTTP's and WinINet's NTLM, Negotiate and Digest (#651).
 *
 *     cl /nologo /W3 auth651.c auth651i.c winhttp.lib wininet.lib ws2_32.lib advapi32.lib
 *     auth651.exe > auth651.txt
 *     auth651.exe second > auth651-second.txt
 *
 * A server on 127.0.0.1 (a thread of this program) challenges each
 * request as the round says, keeps its connections alive, and prints
 * every request it gets ("> cN" lines: the connection's number and the
 * request's head). The client side prints what the program sees
 * ("= " lines). Printed per round:
 *
 * - WinHttpQueryAuthSchemes of challenges offering several schemes, in
 *   one header and in several: the supported set, the first, the target
 *   and the error when none is usable (q lines);
 * - NTLM with WinHttpSetCredentials, with the USERNAME/PASSWORD options,
 *   and with neither under each WINHTTP_OPTION_AUTOLOGON_POLICY, to
 *   localhost and to 127.0.0.1: which tokens go on which connection (the
 *   server answers the first message with a fixed challenge, MS-NLMP's
 *   with a timestamp added, and takes any third);
 * - Negotiate offered alone: what token Windows sends with no Kerberos
 *   (a raw NTLM message or SPNEGO);
 * - Digest with MD5, SHA-256 and both offered (RFC 7616's challenge),
 *   and the same request handle sent again;
 * - a proxy's 407 with NTLM, for http and for https (CONNECT);
 * - WinINet with InternetConnect's name and password, and with
 *   INTERNET_OPTION_USERNAME/PASSWORD.
 */
#define _WIN32_WINNT 0x0601
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <winhttp.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static unsigned short port;
static CRITICAL_SECTION lock;
static volatile LONG connections;

/* What the server does with a request that has no answer to its
 * challenge: the headers of its 401 (or 407 when proxy). */
static const char *challenge;
static int proxy;
/* The name given with the credentials; whether the challenge has a timestamp. */
static const wchar_t *user_name = L"Domain\\User";
static int challenge_info = 1;

void out(const char *format, ...)
{
    va_list list;
    EnterCriticalSection(&lock);
    va_start(list, format);
    vprintf(format, list);
    va_end(list);
    fflush(stdout);
    LeaveCriticalSection(&lock);
}

static const char b64[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

static void base64(const unsigned char *data, int length, char *text)
{
    int i, j = 0;
    for (i = 0; i < length; i += 3) {
        unsigned n = data[i] << 16 | (i + 1 < length ? data[i + 1] << 8 : 0) | (i + 2 < length ? data[i + 2] : 0);
        text[j++] = b64[n >> 18 & 63];
        text[j++] = b64[n >> 12 & 63];
        text[j++] = i + 1 < length ? b64[n >> 6 & 63] : '=';
        text[j++] = i + 2 < length ? b64[n & 63] : '=';
    }
    text[j] = 0;
}

static int put16(unsigned char *at, unsigned v) { at[0] = (unsigned char)v; at[1] = (unsigned char)(v >> 8); return 2; }
static int put32(unsigned char *at, unsigned v) { put16(at, v & 0xffff); put16(at + 2, v >> 16); return 4; }

static int wide(unsigned char *at, const char *text)
{
    int n = 0;
    while (*text) { at[n++] = (unsigned char)*text++; at[n++] = 0; }
    return n;
}

static int av(unsigned char *at, unsigned id, const char *text)
{
    int n = wide(at + 4, text);
    put16(at, id);
    put16(at + 2, n);
    return n + 4;
}

/* The challenge message: MS-NLMP 4.2.4.3's, with a timestamp. */
static void type2(char *text)
{
    unsigned char m[256], info[128];
    int ni = 0, nt, total;
    memset(m, 0, sizeof m);
    ni += av(info + ni, 2, "Domain");
    ni += av(info + ni, 1, "Server");
    if (challenge_info) {
        put16(info + ni, 7); put16(info + ni + 2, 8);
        put32(info + ni + 4, 0x1db2c000); put32(info + ni + 8, 0x01d56e1b); /* 2019-09-23 */
        ni += 12;
    }
    put32(info + ni, 0); ni += 4;
    memcpy(m, "NTLMSSP", 8);
    put32(m + 8, 2);
    nt = wide(m + 56, "Domain");
    put16(m + 12, nt); put16(m + 14, nt); put32(m + 16, 56);
    put32(m + 20, 0xe28a8235);
    memcpy(m + 24, "\x01\x23\x45\x67\x89\xab\xcd\xef", 8);
    memcpy(m + 56 + nt, info, ni);
    put16(m + 40, ni); put16(m + 42, ni); put32(m + 44, 56 + nt);
    memcpy(m + 48, "\x06\x00\x70\x17\x00\x00\x00\x0f", 8);
    total = 56 + nt + ni;
    base64(m, total, text);
}

static const char *header(const char *head, const char *name)
{
    size_t n = strlen(name);
    const char *line = strstr(head, "\r\n");
    while (line && line[2] && !(line[2] == '\r')) {
        line += 2;
        if (_strnicmp(line, name, n) == 0 && line[n] == ':') {
            line += n + 1;
            while (*line == ' ') line++;
            return line;
        }
        line = strstr(line, "\r\n");
    }
    return NULL;
}

static void answer(SOCKET s, const char *status, const char *headers, const char *body)
{
    char reply[4096];
    int n = sprintf(reply, "HTTP/1.1 %s\r\n%sContent-Length: %d\r\nContent-Type: text/plain\r\n\r\n%s",
                    status, headers, (int)strlen(body), body);
    send(s, reply, n, 0);
}

static DWORD WINAPI serve(LPVOID param)
{
    SOCKET s = (SOCKET)param;
    LONG id = InterlockedIncrement(&connections);
    char buffer[16384];
    int have = 0;
    for (;;) {
        char *end, head[16384], extra[1024];
        const char *auth, *line;
        const char *deny = proxy ? "407 Proxy Authentication Required" : "401 Unauthorized";
        const char *challenge_name = proxy ? "Proxy-Authenticate" : "WWW-Authenticate";
        int length, got;
        buffer[have] = 0;
        while (!(end = strstr(buffer, "\r\n\r\n"))) {
            got = recv(s, buffer + have, (int)sizeof buffer - 1 - have, 0);
            if (got <= 0) { out("> c%ld closed\n", id); closesocket(s); return 0; }
            have += got;
            buffer[have] = 0;
        }
        length = (int)(end - buffer) + 4;
        memcpy(head, buffer, length);
        head[length] = 0;
        {
            const char *cl = header(head, "Content-Length");
            int body = cl ? atoi(cl) : 0;
            while (have < length + body) {
                got = recv(s, buffer + have, (int)sizeof buffer - 1 - have, 0);
                if (got <= 0) break;
                have += got;
            }
            length += body;
        }
        memmove(buffer, buffer + length, have - length);
        have -= length;
        for (line = head; *line && !(line[0] == '\r' && line[1] == '\n');) {
            const char *eol = strstr(line, "\r\n");
            out("> c%ld %.*s\n", id, (int)(eol - line), line);
            line = eol + 2;
        }
        auth = header(head, proxy ? "Proxy-Authorization" : "Authorization");
        if (!auth) {
            answer(s, deny, challenge, "denied");
            continue;
        }
        if (_strnicmp(auth, "NTLM ", 5) == 0 || _strnicmp(auth, "Negotiate ", 10) == 0) {
            const char *token = strchr(auth, ' ') + 1;
            int scheme_len = (int)(token - 1 - auth);
            if (strncmp(token, "TlRMTVNTUAAB", 12) == 0) {
                char t2[512];
                type2(t2);
                sprintf(extra, "%s: %.*s %s\r\n", challenge_name, scheme_len, auth, t2);
                answer(s, deny, extra, "challenge");
                continue;
            }
            if (strncmp(token, "TlRMTVNTUAAD", 12) == 0) {
                if (proxy && strncmp(head, "CONNECT", 7) == 0) {
                    answer(s, "200 Connection established", "", "");
                    out("> c%ld tunnel\n", id);
                    closesocket(s);
                    return 0;
                }
                answer(s, "200 OK", "", "welcome");
                continue;
            }
            answer(s, deny, challenge, "other token");
            continue;
        }
        if (proxy && strncmp(head, "CONNECT", 7) == 0) {
            answer(s, "200 Connection established", "", "");
            closesocket(s);
            return 0;
        }
        answer(s, "200 OK", "", "welcome");
    }
}

static DWORD WINAPI listen_thread(LPVOID param)
{
    SOCKET l = (SOCKET)param;
    for (;;) {
        SOCKET s = accept(l, NULL, NULL);
        if (s == INVALID_SOCKET) return 0;
        CloseHandle(CreateThread(NULL, 0, serve, (LPVOID)s, 0, NULL));
    }
}

/* ── WinHTTP ── */

static HINTERNET session;

static HINTERNET open_request(const wchar_t *host, const wchar_t *path, HINTERNET *connect)
{
    *connect = WinHttpConnect(session, host, port, 0);
    return WinHttpOpenRequest(*connect, L"GET", path, NULL, WINHTTP_NO_REFERER, WINHTTP_DEFAULT_ACCEPT_TYPES, 0);
}

static DWORD send_receive(HINTERNET request)
{
    DWORD status = 0, size = sizeof status;
    char body[256];
    DWORD read = 0;
    if (!WinHttpSendRequest(request, WINHTTP_NO_ADDITIONAL_HEADERS, 0, WINHTTP_NO_REQUEST_DATA, 0, 0, 0)) {
        out("= send failed %lu\n", GetLastError());
        return 0;
    }
    if (!WinHttpReceiveResponse(request, NULL)) {
        out("= receive failed %lu\n", GetLastError());
        return 0;
    }
    WinHttpQueryHeaders(request, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, NULL, &status, &size, NULL);
    WinHttpReadData(request, body, sizeof body - 1, &read);
    body[read] = 0;
    out("= status %lu body \"%s\"\n", status, body);
    return status;
}

static void schemes(HINTERNET request)
{
    DWORD supported = 0, first = 0, target = 0;
    if (WinHttpQueryAuthSchemes(request, &supported, &first, &target))
        out("= schemes supported 0x%lx first 0x%lx target %lu\n", supported, first, target);
    else
        out("= schemes failed %lu\n", GetLastError());
}

static void round_query(const char *name, const char *headers)
{
    HINTERNET connect, request;
    out("q %s\n", name);
    challenge = headers;
    request = open_request(L"localhost", L"/q", &connect);
    send_receive(request);
    schemes(request);
    WinHttpCloseHandle(request);
    WinHttpCloseHandle(connect);
}

/* how: 0 SetCredentials, 1 options, 2 nothing (default credentials). */
static void round_ntlm(const char *name, const char *headers, const wchar_t *host, DWORD scheme, int how, int policy)
{
    HINTERNET connect, request;
    DWORD status;
    out("r %s\n", name);
    challenge = headers;
    request = open_request(host, L"/ntlm", &connect);
    if (policy >= 0) {
        DWORD value = (DWORD)policy;
        if (!WinHttpSetOption(request, WINHTTP_OPTION_AUTOLOGON_POLICY, &value, sizeof value))
            out("= policy failed %lu\n", GetLastError());
    }
    if (how == 1) {
        WinHttpSetOption(request, WINHTTP_OPTION_USERNAME, L"Domain\\User", 11);
        WinHttpSetOption(request, WINHTTP_OPTION_PASSWORD, L"SecREt01", 8);
    }
    status = send_receive(request);
    if (status == 401 && how == 0) {
        schemes(request);
        if (!WinHttpSetCredentials(request, WINHTTP_AUTH_TARGET_SERVER, scheme, user_name, L"SecREt01", NULL))
            out("= setcredentials failed %lu\n", GetLastError());
        else
            send_receive(request);
        out("= again\n");
        send_receive(request);
    }
    WinHttpCloseHandle(request);
    WinHttpCloseHandle(connect);
}

static void round_digest(const char *name, const char *headers)
{
    HINTERNET connect, request;
    out("r %s\n", name);
    challenge = headers;
    request = open_request(L"localhost", L"/dir/index.html", &connect);
    if (send_receive(request) == 401) {
        schemes(request);
        if (!WinHttpSetCredentials(request, WINHTTP_AUTH_TARGET_SERVER, WINHTTP_AUTH_SCHEME_DIGEST, L"Mufasa", L"Circle of Life", NULL))
            out("= setcredentials failed %lu\n", GetLastError());
        send_receive(request);
        out("= again\n");
        send_receive(request);
    }
    WinHttpCloseHandle(request);
    WinHttpCloseHandle(connect);
    out("r %s, options\n", name);
    request = open_request(L"localhost", L"/dir/index.html", &connect);
    WinHttpSetOption(request, WINHTTP_OPTION_USERNAME, L"Mufasa", 6);
    WinHttpSetOption(request, WINHTTP_OPTION_PASSWORD, L"Circle of Life", 14);
    send_receive(request);
    WinHttpCloseHandle(request);
    WinHttpCloseHandle(connect);
}

static void round_proxy(const char *name, const wchar_t *url_host, DWORD flags, int how)
{
    wchar_t list[64];
    HINTERNET proxied, connect, request;
    DWORD status;
    out("r %s\n", name);
    challenge = "Proxy-Authenticate: NTLM\r\nProxy-Authenticate: Basic realm=\"proxy\"\r\n";
    proxy = 1;
    swprintf(list, 64, L"127.0.0.1:%u", port);
    proxied = WinHttpOpen(L"auth651", WINHTTP_ACCESS_TYPE_NAMED_PROXY, list, WINHTTP_NO_PROXY_BYPASS, 0);
    connect = WinHttpConnect(proxied, url_host, flags ? 443 : 80, 0);
    request = WinHttpOpenRequest(connect, L"GET", L"/p", NULL, WINHTTP_NO_REFERER, WINHTTP_DEFAULT_ACCEPT_TYPES, flags);
    if (how == 1) {
        WinHttpSetOption(request, WINHTTP_OPTION_PROXY_USERNAME, L"Domain\\User", 11);
        WinHttpSetOption(request, WINHTTP_OPTION_PROXY_PASSWORD, L"SecREt01", 8);
    }
    status = send_receive(request);
    if (status == 407 && how == 0) {
        schemes(request);
        if (!WinHttpSetCredentials(request, WINHTTP_AUTH_TARGET_PROXY, WINHTTP_AUTH_SCHEME_NTLM, L"Domain\\User", L"SecREt01", NULL))
            out("= setcredentials failed %lu\n", GetLastError());
        send_receive(request);
    }
    WinHttpCloseHandle(request);
    WinHttpCloseHandle(connect);
    WinHttpCloseHandle(proxied);
    proxy = 0;
}

/* WinINet is in auth651i.c: its header and WinHTTP's do not mix. */
void round_wininet(const char *name, int options, unsigned short port, const char **challenge);

#define RFC7616 "realm=\"http-auth@example.org\", qop=\"auth, auth-int\", nonce=\"7ypf/xlj9XXwfDPEoM4URrv/xwf94BcCAzFZH4GiTo0v\", opaque=\"FQhe/qaU925kfnzjCev0ciny7QMkPqMAFRtzCUYo5tdS\""

/* The second round: what the first left open. */
static void second(void)
{
    char name[256];
    wchar_t ip[64] = L"", dotted[300];
    struct addrinfo *found = NULL, *at;
    DWORD level = 99, size = sizeof level;
    HINTERNET connect, request;
    gethostname(name, sizeof name);
    if (!getaddrinfo(name, NULL, NULL, &found)) {
        for (at = found; at; at = at->ai_next)
            if (at->ai_family == AF_INET) {
                unsigned char *b = (unsigned char *)&((struct sockaddr_in *)at->ai_addr)->sin_addr;
                swprintf(ip, 64, L"%u.%u.%u.%u", b[0], b[1], b[2], b[3]);
                break;
            }
    }
    swprintf(dotted, 300, L"%S.", name);
    out("host %s ip %ls\n", name, ip);
    request = open_request(L"localhost", L"/x", &connect);
    if (WinHttpQueryOption(request, WINHTTP_OPTION_AUTOLOGON_POLICY, &level, &size))
        out("= policy default %lu\n", level);
    else
        out("= policy query failed %lu\n", GetLastError());
    WinHttpCloseHandle(request);
    WinHttpCloseHandle(connect);
    {
        DWORD high = WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH;
        HINTERNET s = session;
        out("r high on session\n");
        session = WinHttpOpen(L"auth651", WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, 0);
        if (!WinHttpSetOption(session, WINHTTP_OPTION_AUTOLOGON_POLICY, &high, sizeof high))
            out("= session policy failed %lu\n", GetLastError());
        round_ntlm("high on session, localhost", "WWW-Authenticate: NTLM\r\n", L"localhost", 0, 2, -1);
        WinHttpCloseHandle(session);
        session = s;
    }
    round_ntlm("default ip medium", "WWW-Authenticate: NTLM\r\n", ip, 0, 2, WINHTTP_AUTOLOGON_SECURITY_LEVEL_MEDIUM);
    round_ntlm("default ip high", "WWW-Authenticate: NTLM\r\n", ip, 0, 2, WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH);
    round_ntlm("default ip low", "WWW-Authenticate: NTLM\r\n", ip, 0, 2, WINHTTP_AUTOLOGON_SECURITY_LEVEL_LOW);
    round_ntlm("default name. medium", "WWW-Authenticate: NTLM\r\n", dotted, 0, 2, WINHTTP_AUTOLOGON_SECURITY_LEVEL_MEDIUM);
    round_ntlm("default name. high", "WWW-Authenticate: NTLM\r\n", dotted, 0, 2, WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH);
    round_ntlm("setcredentials ntlm, high", "WWW-Authenticate: NTLM\r\n", L"localhost", WINHTTP_AUTH_SCHEME_NTLM, 0, WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH);
    round_ntlm("setcredentials ntlm, ip high", "WWW-Authenticate: NTLM\r\n", ip, WINHTTP_AUTH_SCHEME_NTLM, 0, WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH);
    round_ntlm("options negotiate ntlm", "WWW-Authenticate: Negotiate\r\nWWW-Authenticate: NTLM\r\n", ip, 0, 1, WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH);
    round_ntlm("options ntlm negotiate", "WWW-Authenticate: NTLM\r\nWWW-Authenticate: Negotiate\r\n", ip, 0, 1, WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH);
    round_ntlm("options digest ntlm", "WWW-Authenticate: Digest realm=\"r\", nonce=\"abc\", qop=\"auth\"\r\nWWW-Authenticate: NTLM\r\n", ip, 0, 1, WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH);
    round_ntlm("options basic digest", "WWW-Authenticate: Basic realm=\"x\"\r\nWWW-Authenticate: Digest realm=\"r\", nonce=\"abc\", qop=\"auth\"\r\n", ip, 0, 1, WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH);
    round_ntlm("options digest basic", "WWW-Authenticate: Digest realm=\"r\", nonce=\"abc\", qop=\"auth\"\r\nWWW-Authenticate: Basic realm=\"x\"\r\n", ip, 0, 1, WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH);
    round_ntlm("options digest auth-int", "WWW-Authenticate: Digest realm=\"r\", nonce=\"abc\", qop=\"auth-int\"\r\n", ip, 0, 1, WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH);
    round_ntlm("options digest sha256 then md5", "WWW-Authenticate: Digest realm=\"r\", nonce=\"abc\", qop=\"auth\", algorithm=SHA-256\r\nWWW-Authenticate: Digest realm=\"r\", nonce=\"abc\", qop=\"auth\", algorithm=MD5\r\n", ip, 0, 1, WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH);
    round_ntlm("options digest md5 then sha256", "WWW-Authenticate: Digest realm=\"r\", nonce=\"abc\", qop=\"auth\", algorithm=MD5\r\nWWW-Authenticate: Digest realm=\"r\", nonce=\"abc\", qop=\"auth\", algorithm=SHA-256\r\n", ip, 0, 1, WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH);
    user_name = L"User";
    round_ntlm("setcredentials ntlm, no domain", "WWW-Authenticate: NTLM\r\n", ip, WINHTTP_AUTH_SCHEME_NTLM, 0, WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH);
    user_name = L"User@Domain.test";
    round_ntlm("setcredentials ntlm, upn", "WWW-Authenticate: NTLM\r\n", ip, WINHTTP_AUTH_SCHEME_NTLM, 0, WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH);
    user_name = L"Domain\\User";
    challenge_info = 0;
    round_ntlm("setcredentials ntlm, no timestamp", "WWW-Authenticate: NTLM\r\n", ip, WINHTTP_AUTH_SCHEME_NTLM, 0, WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH);
    challenge_info = 1;
    round_ntlm("setcredentials basic", "WWW-Authenticate: Basic realm=\"x\"\r\n", ip, WINHTTP_AUTH_SCHEME_BASIC, 0, WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH);
    if (found) freeaddrinfo(found);
}

int main(int argc, char **argv)
{
    WSADATA wsa;
    SOCKET l;
    struct sockaddr_in a;
    int alen = sizeof a;
    char t2[512];
    InitializeCriticalSection(&lock);
    WSAStartup(MAKEWORD(2, 2), &wsa);
    l = socket(AF_INET, SOCK_STREAM, 0);
    memset(&a, 0, sizeof a);
    a.sin_family = AF_INET;
    a.sin_addr.s_addr = htonl(INADDR_ANY);
    bind(l, (struct sockaddr *)&a, sizeof a);
    listen(l, 16);
    getsockname(l, (struct sockaddr *)&a, &alen);
    port = ntohs(a.sin_port);
    CloseHandle(CreateThread(NULL, 0, listen_thread, (LPVOID)l, 0, NULL));
    type2(t2);
    out("type2 %s\n", t2);
    {
        OSVERSIONINFOW v = {sizeof v};
        DWORD level = 0, size = sizeof level;
        HKEY key;
#pragma warning(suppress : 4996)
        GetVersionExW(&v);
        out("windows %lu.%lu.%lu\n", v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber);
        if (!RegOpenKeyExW(HKEY_LOCAL_MACHINE, L"SYSTEM\\CurrentControlSet\\Control\\Lsa", 0, KEY_READ, &key)) {
            if (!RegQueryValueExW(key, L"LmCompatibilityLevel", NULL, NULL, (BYTE *)&level, &size))
                out("lmcompatibilitylevel %lu\n", level);
            else
                out("lmcompatibilitylevel absent\n");
            RegCloseKey(key);
        }
    }

    session = WinHttpOpen(L"auth651", WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, 0);
    if (argc > 1 && strcmp(argv[1], "second") == 0) {
        second();
        out("done\n");
        return 0;
    }

    round_query("basic ntlm negotiate", "WWW-Authenticate: Basic realm=\"x\"\r\nWWW-Authenticate: NTLM\r\nWWW-Authenticate: Negotiate\r\n");
    round_query("negotiate ntlm", "WWW-Authenticate: Negotiate\r\nWWW-Authenticate: NTLM\r\n");
    round_query("ntlm negotiate", "WWW-Authenticate: NTLM\r\nWWW-Authenticate: Negotiate\r\n");
    round_query("digest basic", "WWW-Authenticate: Digest " RFC7616 "\r\nWWW-Authenticate: Basic realm=\"x\"\r\n");
    round_query("digest sha256", "WWW-Authenticate: Digest " RFC7616 ", algorithm=SHA-256\r\n");
    round_query("ntlm", "WWW-Authenticate: NTLM\r\n");
    round_query("one header negotiate, ntlm", "WWW-Authenticate: Negotiate, NTLM\r\n");
    round_query("one header basic, ntlm", "WWW-Authenticate: Basic realm=\"x\", NTLM\r\n");
    round_query("bearer", "WWW-Authenticate: Bearer realm=\"x\"\r\n");
    round_query("passport", "WWW-Authenticate: Passport1.4 x\r\n");

    round_ntlm("ntlm setcredentials", "WWW-Authenticate: NTLM\r\n", L"localhost", WINHTTP_AUTH_SCHEME_NTLM, 0, -1);
    round_ntlm("negotiate setcredentials", "WWW-Authenticate: Negotiate\r\n", L"localhost", WINHTTP_AUTH_SCHEME_NEGOTIATE, 0, -1);
    round_ntlm("negotiate ntlm setcredentials ntlm", "WWW-Authenticate: Negotiate\r\nWWW-Authenticate: NTLM\r\n", L"localhost", WINHTTP_AUTH_SCHEME_NTLM, 0, -1);
    round_ntlm("ntlm setcredentials negotiate (not offered)", "WWW-Authenticate: NTLM\r\n", L"localhost", WINHTTP_AUTH_SCHEME_NEGOTIATE, 0, -1);
    round_ntlm("ntlm options", "WWW-Authenticate: NTLM\r\n", L"localhost", 0, 1, -1);
    round_ntlm("negotiate options", "WWW-Authenticate: Negotiate\r\n", L"localhost", 0, 1, -1);
    round_ntlm("ntlm basic options", "WWW-Authenticate: NTLM\r\nWWW-Authenticate: Basic realm=\"x\"\r\n", L"localhost", 0, 1, -1);
    round_ntlm("basic ntlm options", "WWW-Authenticate: Basic realm=\"x\"\r\nWWW-Authenticate: NTLM\r\n", L"localhost", 0, 1, -1);
    round_ntlm("default localhost", "WWW-Authenticate: NTLM\r\n", L"localhost", 0, 2, -1);
    round_ntlm("default 127.0.0.1", "WWW-Authenticate: NTLM\r\n", L"127.0.0.1", 0, 2, -1);
    round_ntlm("default localhost low", "WWW-Authenticate: NTLM\r\n", L"localhost", 0, 2, WINHTTP_AUTOLOGON_SECURITY_LEVEL_LOW);
    round_ntlm("default 127.0.0.1 low", "WWW-Authenticate: NTLM\r\n", L"127.0.0.1", 0, 2, WINHTTP_AUTOLOGON_SECURITY_LEVEL_LOW);
    round_ntlm("default localhost medium", "WWW-Authenticate: NTLM\r\n", L"localhost", 0, 2, WINHTTP_AUTOLOGON_SECURITY_LEVEL_MEDIUM);
    round_ntlm("default 127.0.0.1 medium", "WWW-Authenticate: NTLM\r\n", L"127.0.0.1", 0, 2, WINHTTP_AUTOLOGON_SECURITY_LEVEL_MEDIUM);
    round_ntlm("default localhost high", "WWW-Authenticate: NTLM\r\n", L"localhost", 0, 2, WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH);
    round_ntlm("default negotiate localhost low", "WWW-Authenticate: Negotiate\r\n", L"localhost", 0, 2, WINHTTP_AUTOLOGON_SECURITY_LEVEL_LOW);
    {
        /* NULL name with SetCredentials: the logged-on user's. */
        HINTERNET connect, request;
        out("r ntlm setcredentials null\n");
        challenge = "WWW-Authenticate: NTLM\r\n";
        request = open_request(L"localhost", L"/ntlm", &connect);
        if (send_receive(request) == 401) {
            if (!WinHttpSetCredentials(request, WINHTTP_AUTH_TARGET_SERVER, WINHTTP_AUTH_SCHEME_NTLM, NULL, NULL, NULL))
                out("= setcredentials failed %lu\n", GetLastError());
            else
                send_receive(request);
        }
        WinHttpCloseHandle(request);
        WinHttpCloseHandle(connect);
    }

    round_digest("digest md5", "WWW-Authenticate: Digest " RFC7616 ", algorithm=MD5\r\n");
    round_digest("digest sha256", "WWW-Authenticate: Digest " RFC7616 ", algorithm=SHA-256\r\n");
    round_digest("digest sha256 md5", "WWW-Authenticate: Digest " RFC7616 ", algorithm=SHA-256\r\nWWW-Authenticate: Digest " RFC7616 ", algorithm=MD5\r\n");
    round_digest("digest no algorithm", "WWW-Authenticate: Digest " RFC7616 "\r\n");
    round_digest("digest md5-sess", "WWW-Authenticate: Digest " RFC7616 ", algorithm=MD5-sess\r\n");
    round_digest("digest no qop", "WWW-Authenticate: Digest realm=\"r\", nonce=\"abc\"\r\n");

    round_proxy("proxy http setcredentials", L"example.test", 0, 0);
    round_proxy("proxy http options", L"example.test", 0, 1);
    round_proxy("proxy https options", L"example.test", WINHTTP_FLAG_SECURE, 1);
    round_proxy("proxy https setcredentials", L"example.test", WINHTTP_FLAG_SECURE, 0);

    round_wininet("wininet connect credentials", 0, port, &challenge);
    round_wininet("wininet options", 1, port, &challenge);
    out("done\n");
    return 0;
}
