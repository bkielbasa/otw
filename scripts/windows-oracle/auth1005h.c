/* auth1005.cpp's server and WinHTTP rounds (#1005, #1006): winhttp.h and
 * wininet.h do not mix, so the WinHTTP side is C in a file of its own.
 *
 * The server (a thread of the program, on 127.0.0.1 or every address)
 * challenges each request as the round says, keeps its connections
 * alive and prints every request it gets ("> cN" lines). Besides
 * auth651.c's raw NTLM it speaks SPNEGO (RFC 4178) for Negotiate: it
 * answers a NegTokenInit with a NegTokenResp (accept-incomplete, NTLM,
 * the CHALLENGE message as responseToken) and takes the client's next
 * NegTokenResp, answering it as the round's `spnego` says:
 *   0  "other token" (auth651.c's server: SPNEGO not understood),
 *   1  NegTokenResp, then 200 with no token,
 *   2  NegTokenResp, then 200 with an accept-completed NegTokenResp,
 *   3  a raw NTLM CHALLENGE under Negotiate answering the NegTokenInit.
 */
#define _WIN32_WINNT 0x0A00
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <winhttp.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

unsigned short port;
static CRITICAL_SECTION lock;
static volatile LONG connections;
static FILE *sink;

/* The round's server behaviour. */
const char *challenge = "WWW-Authenticate: NTLM\r\n";
int proxy;
int spnego;
/* A path that is answered 200 without any challenge. */
static const char open_path[] = "/open";

void out(const char *format, ...)
{
    va_list list;
    EnterCriticalSection(&lock);
    va_start(list, format);
    vfprintf(sink ? sink : stdout, format, list);
    va_end(list);
    fflush(sink ? sink : stdout);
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

/* The CHALLENGE message: auth651.c's (MS-NLMP 4.2.4.3's, with a timestamp). */
static int type2(unsigned char *m)
{
    unsigned char info[128];
    int ni = 0, nt;
    memset(m, 0, 256);
    ni += av(info + ni, 2, "Domain");
    ni += av(info + ni, 1, "Server");
    put16(info + ni, 7); put16(info + ni + 2, 8);
    put32(info + ni + 4, 0x1db2c000); put32(info + ni + 8, 0x01d56e1b); /* 2019-09-23 */
    ni += 12;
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
    return 56 + nt + ni;
}

/* DER: a tag, its length, its content (which may be at `at`'s end). */
static int der(unsigned char *at, int tag, const unsigned char *content, int n)
{
    int k = 0;
    unsigned char head[4];
    head[k++] = (unsigned char)tag;
    if (n < 128) head[k++] = (unsigned char)n;
    else if (n < 256) { head[k++] = 0x81; head[k++] = (unsigned char)n; }
    else { head[k++] = 0x82; head[k++] = (unsigned char)(n >> 8); head[k++] = (unsigned char)n; }
    memmove(at + k, content, n);
    memcpy(at, head, k);
    return k + n;
}

/* NegTokenResp { negState accept-incomplete, supportedMech NTLM,
 * responseToken CHALLENGE }. */
static int neg_token_resp(unsigned char *out)
{
    static const unsigned char state[] = {0xa0, 0x03, 0x0a, 0x01, 0x01};
    static const unsigned char mech[] = {0xa1, 0x0c, 0x06, 0x0a, 0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x02, 0x02, 0x0a};
    unsigned char m[256], inner[512], token[512];
    int n = type2(m), k = 0, t;
    memcpy(inner, state, sizeof state); k += sizeof state;
    memcpy(inner + k, mech, sizeof mech); k += sizeof mech;
    t = der(token, 0x04, m, n);
    k += der(inner + k, 0xa2, token, t);
    k = der(inner, 0x30, inner, k);
    return der(out, 0xa1, inner, k);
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
    char reply[8192];
    int n = sprintf(reply, "HTTP/1.1 %s\r\n%sContent-Length: %d\r\nContent-Type: text/plain\r\n\r\n%s",
                    status, headers, (int)strlen(body), body);
    send(s, reply, n, 0);
}

static DWORD WINAPI serve(LPVOID param)
{
    SOCKET s = (SOCKET)param;
    LONG id = InterlockedIncrement(&connections);
    static char buffer_[64][16384];
    char *buffer = buffer_[id % 64];
    int have = 0;
    for (;;) {
        char *end, head[16384], extra[4096];
        const char *auth, *line;
        const char *deny = proxy ? "407 Proxy Authentication Required" : "401 Unauthorized";
        const char *challenge_name = proxy ? "Proxy-Authenticate" : "WWW-Authenticate";
        int length, got;
        buffer[have] = 0;
        while (!(end = strstr(buffer, "\r\n\r\n"))) {
            got = recv(s, buffer + have, 16384 - 1 - have, 0);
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
                got = recv(s, buffer + have, 16384 - 1 - have, 0);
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
        if (strncmp(head + 4, open_path, sizeof open_path - 1) == 0) {
            answer(s, "200 OK", "", "open");
            continue;
        }
        auth = header(head, proxy ? "Proxy-Authorization" : "Authorization");
        if (!auth) {
            answer(s, deny, challenge, "denied");
            continue;
        }
        if (_strnicmp(auth, "NTLM ", 5) == 0 || _strnicmp(auth, "Negotiate ", 10) == 0) {
            const char *token = strchr(auth, ' ') + 1;
            int scheme_len = (int)(token - 1 - auth);
            if (strncmp(token, "TlRMTVNTUAAB", 12) == 0 || (spnego == 3 && token[0] == 'Y')) {
                unsigned char m[256];
                char t2[512];
                base64(m, type2(m), t2);
                sprintf(extra, "%s: %.*s %s\r\n", challenge_name, scheme_len, auth, t2);
                answer(s, deny, extra, "challenge");
                continue;
            }
            if (spnego && token[0] == 'Y') {
                unsigned char m[512];
                char t[800];
                base64(m, neg_token_resp(m), t);
                sprintf(extra, "%s: Negotiate %s\r\n", challenge_name, t);
                answer(s, deny, extra, "spnego challenge");
                continue;
            }
            if (spnego && token[0] == 'o') {
                if (spnego == 2) {
                    static const unsigned char done[] = {0xa1, 0x07, 0x30, 0x05, 0xa0, 0x03, 0x0a, 0x01, 0x00};
                    char t[32];
                    base64(done, sizeof done, t);
                    sprintf(extra, "%s: Negotiate %s\r\n", challenge_name, t);
                    answer(s, "200 OK", extra, "welcome");
                } else {
                    answer(s, "200 OK", "", "welcome");
                }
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
            out("> c%ld tunnel\n", id);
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

/* Start the server: on every address, or on 127.0.0.1 only. Output goes
 * to `file` when it is given. */
void start_server(int loopback_only, FILE *file)
{
    WSADATA wsa;
    SOCKET l;
    struct sockaddr_in a;
    int alen = sizeof a;
    InitializeCriticalSection(&lock);
    sink = file;
    WSAStartup(MAKEWORD(2, 2), &wsa);
    l = socket(AF_INET, SOCK_STREAM, 0);
    memset(&a, 0, sizeof a);
    a.sin_family = AF_INET;
    a.sin_addr.s_addr = htonl(loopback_only ? INADDR_LOOPBACK : INADDR_ANY);
    bind(l, (struct sockaddr *)&a, sizeof a);
    listen(l, 16);
    getsockname(l, (struct sockaddr *)&a, &alen);
    port = ntohs(a.sin_port);
    CloseHandle(CreateThread(NULL, 0, listen_thread, (LPVOID)l, 0, NULL));
    {
        unsigned char m[512];
        char t[800];
        base64(m, type2(m), t);
        out("type2 %s\n", t);
        base64(m, neg_token_resp(m), t);
        out("negtokenresp %s\n", t);
    }
}

/* ── WinHTTP: Negotiate with default credentials (#1006) ── */

static DWORD send_receive(HINTERNET request)
{
    DWORD status = 0, size = sizeof status, read = 0;
    char body[256];
    wchar_t auth[2048];
    DWORD auth_size = sizeof auth;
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
    if (WinHttpQueryHeaders(request, WINHTTP_QUERY_WWW_AUTHENTICATE, NULL, auth, &auth_size, NULL))
        out("= www-authenticate %ls\n", auth);
    return status;
}

/* how: 0 nothing (default credentials, autologon LOW), 1 the
 * USERNAME/PASSWORD options. */
void round_winhttp(const char *name, const char *headers, int mode, int how)
{
    HINTERNET session, connect, request;
    DWORD low = WINHTTP_AUTOLOGON_SECURITY_LEVEL_LOW;
    out("r %s\n", name);
    challenge = headers;
    spnego = mode;
    session = WinHttpOpen(L"auth1005", WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, 0);
    connect = WinHttpConnect(session, L"localhost", port, 0);
    request = WinHttpOpenRequest(connect, L"GET", L"/negotiate", NULL, WINHTTP_NO_REFERER, WINHTTP_DEFAULT_ACCEPT_TYPES, 0);
    WinHttpSetOption(request, WINHTTP_OPTION_AUTOLOGON_POLICY, &low, sizeof low);
    if (how == 1) {
        WinHttpSetOption(request, WINHTTP_OPTION_USERNAME, L"Domain\\User", 11);
        WinHttpSetOption(request, WINHTTP_OPTION_PASSWORD, L"SecREt01", 8);
    }
    send_receive(request);
    out("= again\n");
    send_receive(request);
    WinHttpCloseHandle(request);
    WinHttpCloseHandle(connect);
    WinHttpCloseHandle(session);
    spnego = 0;
}

void winhttp_rounds(void)
{
    round_winhttp("winhttp negotiate default, spnego then no token", "WWW-Authenticate: Negotiate\r\n", 1, 0);
    round_winhttp("winhttp negotiate default, spnego then accept-completed", "WWW-Authenticate: Negotiate\r\n", 2, 0);
    round_winhttp("winhttp negotiate default, raw ntlm challenge", "WWW-Authenticate: Negotiate\r\n", 3, 0);
    round_winhttp("winhttp negotiate ntlm default, spnego", "WWW-Authenticate: Negotiate\r\nWWW-Authenticate: NTLM\r\n", 1, 0);
    round_winhttp("winhttp ntlm default", "WWW-Authenticate: NTLM\r\n", 1, 0);
    round_winhttp("winhttp negotiate options, spnego server", "WWW-Authenticate: Negotiate\r\n", 1, 1);
}

/* WinHTTP's Negotiate to a proxy with default credentials (autologon
 * LOW): SPNEGO or raw NTLM? */
void winhttp_proxy_rounds(void)
{
    int mode;
    for (mode = 0; mode < 2; mode++) {
        HINTERNET session, connect, request;
        DWORD low = WINHTTP_AUTOLOGON_SECURITY_LEVEL_LOW;
        wchar_t list[64];
        out("r winhttp proxy negotiate default, spnego %d\n", mode);
        challenge = "Proxy-Authenticate: Negotiate\r\n";
        proxy = 1;
        spnego = mode;
        swprintf(list, 64, L"127.0.0.1:%u", port);
        session = WinHttpOpen(L"auth1005", WINHTTP_ACCESS_TYPE_NAMED_PROXY, list, WINHTTP_NO_PROXY_BYPASS, 0);
        connect = WinHttpConnect(session, L"example.test", 80, 0);
        request = WinHttpOpenRequest(connect, L"GET", L"/p", NULL, WINHTTP_NO_REFERER, WINHTTP_DEFAULT_ACCEPT_TYPES, 0);
        WinHttpSetOption(request, WINHTTP_OPTION_AUTOLOGON_POLICY, &low, sizeof low);
        send_receive(request);
        WinHttpCloseHandle(request);
        WinHttpCloseHandle(connect);
        WinHttpCloseHandle(session);
        proxy = 0;
        spnego = 0;
    }
}
