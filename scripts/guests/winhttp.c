/* WINHTTP.EXE (64-bit) and WINHTTP32.EXE (32-bit): a WinHTTP client (#527)
 * that fetches pages the ways programs do, synchronously and with
 * WINHTTP_FLAG_ASYNC and a status callback, over HTTP and HTTPS, directly,
 * through a named proxy and through the proxy a proxy auto-config script
 * picks (WinHttpGetProxyForUrl, then WINHTTP_OPTION_PROXY on the request);
 * answers a server's 401 and a proxy's 407 with Basic credentials (#641),
 * talks to a WebSocket echo server over ws and wss, synchronously and
 * asynchronously (#640), and through an http proxy's CONNECT tunnel
 * (#652), and asks the asynchronous proxy resolver (#639).
 *
 *   WINHTTP.EXE HTTP-PORT HTTPS-PORT PROXY-PORT SCRIPT-URL AUTH-PROXY-PORT WS-PORT WSS-PORT TUNNEL-PORT
 *
 * against servers on 127.0.0.1: HTTP-PORT answers /hello, echoes the
 * body of a POST to /echo and wants "user"/"pw" (Basic) for /auth,
 * HTTPS-PORT (a certificate for localhost the drive trusts) answers every
 * request, PROXY-PORT is an HTTP proxy, SCRIPT-URL a script that sends
 * www.winhttp-test.example to it, AUTH-PROXY-PORT a proxy that wants
 * "user"/"pw", WS-PORT and WSS-PORT WebSocket echo servers, TUNNEL-PORT an
 * http proxy that only opens CONNECT tunnels (ws.winhttp-test.example is
 * WS-PORT's server through it).
 *
 * It prints one line per check, "NAME: STATUS BODY" or "NAME: error N"
 * (GetLastError's, or the async result's), and "async order: ..." with
 * the notifications an asynchronous request got, then exits with the
 * number of checks that failed.
 *
 * Built by scripts/build-winhttp-guest.sh with llvm-mingw's clang, without
 * a C library. */
#include <windows.h>
#include <winhttp.h>

void *memset(void *to, int value, size_t count) {
    unsigned char *p = to;
    while (count--) *p++ = (unsigned char)value;
    return to;
}

void *memcpy(void *to, const void *from, size_t count) {
    unsigned char *p = to;
    const unsigned char *q = from;
    while (count--) *p++ = *q++;
    return to;
}

static void say(const char *text, DWORD length) {
    DWORD written;
    WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), text, length, &written, NULL);
}

static void print(const char *text) {
    DWORD length = 0;
    while (text[length]) length++;
    say(text, length);
}

static void print_number(DWORD n) {
    char digits[12];
    int at = sizeof digits;
    do {
        digits[--at] = (char)('0' + n % 10);
        n /= 10;
    } while (n);
    say(digits + at, sizeof digits - at);
}

static DWORD wide_number(const WCHAR *text) {
    DWORD n = 0;
    while (*text >= L'0' && *text <= L'9') n = n * 10 + (DWORD)(*text++ - L'0');
    return n;
}

static int words(WCHAR *line, WCHAR **out, int most) {
    int count = 0;
    while (*line) {
        while (*line == L' ') *line++ = 0;
        if (!*line) break;
        WCHAR *start = line;
        if (*line == L'"') {
            start = ++line;
            while (*line && *line != L'"') line++;
            if (*line) *line++ = 0;
        } else {
            while (*line && *line != L' ') line++;
        }
        if (count < most) out[count] = start;
        count++;
    }
    return count;
}

static int failures;

static void result(const char *name, DWORD status, const char *body, DWORD length, DWORD error) {
    print(name);
    print(": ");
    if (error) {
        print("error ");
        print_number(error);
        failures++;
    } else {
        print_number(status);
        print(" ");
        say(body, length);
    }
    print("\n");
}

/* ── Synchronous ── */

static void fetch(const char *name, HINTERNET session, const WCHAR *host, INTERNET_PORT port, const WCHAR *verb, const WCHAR *path,
                  DWORD flags, const char *post, WINHTTP_PROXY_INFO *proxy) {
    char body[2048];
    DWORD total = 0, status = 0, size = sizeof status, error = 0;
    HINTERNET connect = WinHttpConnect(session, host, port, 0);
    HINTERNET request = connect ? WinHttpOpenRequest(connect, verb, path, NULL, WINHTTP_NO_REFERER, WINHTTP_DEFAULT_ACCEPT_TYPES, flags) : NULL;
    if (!request) {
        error = GetLastError();
        goto done;
    }
    if (proxy && !WinHttpSetOption(request, WINHTTP_OPTION_PROXY, proxy, sizeof *proxy)) {
        error = GetLastError();
        goto done;
    }
    DWORD post_length = 0;
    if (post)
        while (post[post_length]) post_length++;
    /* A POST's first byte with the request, the rest written after. */
    BOOL sent = post ? WinHttpSendRequest(request, L"Content-Type: text/plain\r\n", (DWORD)-1L, (void *)post, 1, post_length, 0)
                     : WinHttpSendRequest(request, WINHTTP_NO_ADDITIONAL_HEADERS, 0, WINHTTP_NO_REQUEST_DATA, 0, 0, 0);
    DWORD written = 0;
    if (!sent || (post && !WinHttpWriteData(request, post + 1, post_length - 1, &written)) || !WinHttpReceiveResponse(request, NULL)) {
        error = GetLastError();
        goto done;
    }
    if (!WinHttpQueryHeaders(request, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_HEADER_NAME_BY_INDEX, &status, &size,
                             WINHTTP_NO_HEADER_INDEX)) {
        error = GetLastError();
        goto done;
    }
    for (;;) {
        DWORD available = 0, read = 0;
        if (!WinHttpQueryDataAvailable(request, &available)) {
            error = GetLastError();
            break;
        }
        if (!available) break;
        if (available > sizeof body - total) available = sizeof body - total;
        if (!available || !WinHttpReadData(request, body + total, available, &read)) {
            error = available ? GetLastError() : 0;
            break;
        }
        total += read;
    }
done:
    result(name, status, body, total, error);
    if (request) WinHttpCloseHandle(request);
    if (connect) WinHttpCloseHandle(connect);
}

/* ── Asynchronous ── */

typedef struct {
    const char *name;
    HANDLE done;
    HANDLE closed;
    DWORD status;
    DWORD error;
    char body[2048];
    DWORD total;
    char order[256];
    DWORD order_length;
} Fetch;

static void note(Fetch *fetch, const char *what) {
    while (*what && fetch->order_length < sizeof fetch->order - 1) fetch->order[fetch->order_length++] = *what++;
}

static void CALLBACK status_callback(HINTERNET handle, DWORD_PTR context, DWORD status, LPVOID info, DWORD length) {
    Fetch *fetch = (Fetch *)context;
    switch (status) {
    case WINHTTP_CALLBACK_STATUS_SENDREQUEST_COMPLETE:
        note(fetch, "sent ");
        if (!WinHttpReceiveResponse(handle, NULL)) {
            fetch->error = GetLastError();
            SetEvent(fetch->done);
        }
        break;
    case WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE: {
        DWORD size = sizeof fetch->status;
        note(fetch, "headers ");
        WinHttpQueryHeaders(handle, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_HEADER_NAME_BY_INDEX, &fetch->status, &size,
                            WINHTTP_NO_HEADER_INDEX);
        if (!WinHttpQueryDataAvailable(handle, NULL)) {
            fetch->error = GetLastError();
            SetEvent(fetch->done);
        }
        break;
    }
    case WINHTTP_CALLBACK_STATUS_DATA_AVAILABLE: {
        DWORD available = *(DWORD *)info;
        note(fetch, "data ");
        if (available > sizeof fetch->body - fetch->total) available = sizeof fetch->body - fetch->total;
        if (!available) {
            SetEvent(fetch->done);
        } else if (!WinHttpReadData(handle, fetch->body + fetch->total, available, NULL)) {
            fetch->error = GetLastError();
            SetEvent(fetch->done);
        }
        break;
    }
    case WINHTTP_CALLBACK_STATUS_READ_COMPLETE:
        note(fetch, "read ");
        if (info != fetch->body + fetch->total) note(fetch, "(elsewhere!) ");
        fetch->total += length;
        if (!WinHttpQueryDataAvailable(handle, NULL)) {
            fetch->error = GetLastError();
            SetEvent(fetch->done);
        }
        break;
    case WINHTTP_CALLBACK_STATUS_REQUEST_ERROR: {
        WINHTTP_ASYNC_RESULT *result = info;
        note(fetch, "error ");
        fetch->error = result->dwError ? result->dwError : 1;
        SetEvent(fetch->done);
        break;
    }
    case WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING:
        note(fetch, "closing");
        if (*(HINTERNET *)info != handle) note(fetch, " (another handle!)");
        SetEvent(fetch->closed);
        break;
    }
}

static void fetch_async(Fetch *fetch, HINTERNET session, const WCHAR *host, INTERNET_PORT port, const WCHAR *path, DWORD flags, WINHTTP_STATUS_CALLBACK callback) {
    fetch->done = CreateEventW(NULL, TRUE, FALSE, NULL);
    fetch->closed = CreateEventW(NULL, TRUE, FALSE, NULL);
    HINTERNET connect = WinHttpConnect(session, host, port, 0);
    HINTERNET request = connect ? WinHttpOpenRequest(connect, L"GET", path, NULL, WINHTTP_NO_REFERER, WINHTTP_DEFAULT_ACCEPT_TYPES, flags) : NULL;
    if (!request) {
        fetch->error = GetLastError();
    } else if (WinHttpSetStatusCallback(request, callback, WINHTTP_CALLBACK_FLAG_ALL_COMPLETIONS | WINHTTP_CALLBACK_FLAG_HANDLES, 0) ==
               WINHTTP_INVALID_STATUS_CALLBACK) {
        fetch->error = GetLastError();
    } else if (!WinHttpSendRequest(request, WINHTTP_NO_ADDITIONAL_HEADERS, 0, WINHTTP_NO_REQUEST_DATA, 0, 0, (DWORD_PTR)fetch)) {
        fetch->error = GetLastError();
    } else if (WaitForSingleObject(fetch->done, 30000) != WAIT_OBJECT_0) {
        fetch->error = ERROR_TIMEOUT;
    }
    if (request) {
        WinHttpCloseHandle(request);
        if (WaitForSingleObject(fetch->closed, 10000) != WAIT_OBJECT_0) note(fetch, "no HANDLE_CLOSING");
    }
    if (connect) WinHttpCloseHandle(connect);
    result(fetch->name, fetch->status, fetch->body, fetch->total, fetch->error);
    print(fetch->name);
    print(" order: ");
    say(fetch->order, fetch->order_length);
    print("\n");
}

static Fetch async_http = {"async http"}, async_https = {"async https"};

/* ── Authentication (#641) ── */

/* Send the request (again) and read its status. */
static DWORD send_receive(HINTERNET request, DWORD *status) {
    DWORD size = sizeof *status;
    if (!WinHttpSendRequest(request, WINHTTP_NO_ADDITIONAL_HEADERS, 0, WINHTTP_NO_REQUEST_DATA, 0, 0, 0) || !WinHttpReceiveResponse(request, NULL) ||
        !WinHttpQueryHeaders(request, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_HEADER_NAME_BY_INDEX, status, &size,
                             WINHTTP_NO_HEADER_INDEX))
        return GetLastError();
    return 0;
}

static DWORD read_all(HINTERNET request, char *body, DWORD room, DWORD *total) {
    for (;;) {
        DWORD available = 0, read = 0;
        if (!WinHttpQueryDataAvailable(request, &available)) return GetLastError();
        if (!available) return 0;
        if (available > room - *total) available = room - *total;
        if (!available) return 0;
        if (!WinHttpReadData(request, body + *total, available, &read)) return GetLastError();
        *total += read;
    }
}

/* A request answered 401 or 407: the schemes asked, Basic credentials set
 * for the target named, sent again. With `options`, the credentials go as
 * WINHTTP_OPTION_USERNAME/PASSWORD before the first send instead. */
static void fetch_auth(const char *name, HINTERNET session, const WCHAR *host, INTERNET_PORT port, const WCHAR *path, BOOL options) {
    char body[512];
    DWORD total = 0, status = 0, error = 0;
    HINTERNET connect = WinHttpConnect(session, host, port, 0);
    HINTERNET request = connect ? WinHttpOpenRequest(connect, L"GET", path, NULL, WINHTTP_NO_REFERER, WINHTTP_DEFAULT_ACCEPT_TYPES, 0) : NULL;
    if (!request) {
        error = GetLastError();
        goto done;
    }
    if (options && (!WinHttpSetOption(request, WINHTTP_OPTION_USERNAME, L"user", 4) || !WinHttpSetOption(request, WINHTTP_OPTION_PASSWORD, L"pw", 2))) {
        error = GetLastError();
        goto done;
    }
    if ((error = send_receive(request, &status))) goto done;
    if (status == 401 || status == 407) {
        DWORD supported = 0, first = 0, target = 0;
        if (!WinHttpQueryAuthSchemes(request, &supported, &first, &target)) {
            error = GetLastError();
            goto done;
        }
        print(name);
        print(" schemes: ");
        print_number(status);
        print(" ");
        print_number(supported);
        print(" ");
        print_number(first);
        print(" ");
        print_number(target);
        print("\n");
        if (!(supported & WINHTTP_AUTH_SCHEME_BASIC) || !WinHttpSetCredentials(request, target, WINHTTP_AUTH_SCHEME_BASIC, L"user", L"pw", NULL)) {
            error = supported & WINHTTP_AUTH_SCHEME_BASIC ? GetLastError() : 1;
            goto done;
        }
        if ((error = send_receive(request, &status))) goto done;
    }
    error = read_all(request, body, sizeof body, &total);
done:
    result(name, status, body, total, error);
    if (request) WinHttpCloseHandle(request);
    if (connect) WinHttpCloseHandle(connect);
}

/* Asynchronously: the 401 answered from the callback. */
static Fetch async_auth = {"async auth"};
static BOOL async_auth_answered;

static void CALLBACK auth_callback(HINTERNET handle, DWORD_PTR context, DWORD status, LPVOID info, DWORD length) {
    Fetch *fetch = (Fetch *)context;
    if (status == WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE && !async_auth_answered) {
        DWORD code = 0, size = sizeof code, supported = 0, first = 0, target = 0;
        WinHttpQueryHeaders(handle, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_HEADER_NAME_BY_INDEX, &code, &size, WINHTTP_NO_HEADER_INDEX);
        if (code == 401) {
            async_auth_answered = TRUE;
            note(fetch, "401 ");
            if (!WinHttpQueryAuthSchemes(handle, &supported, &first, &target) ||
                !WinHttpSetCredentials(handle, target, WINHTTP_AUTH_SCHEME_BASIC, L"user", L"pw", NULL) ||
                !WinHttpSendRequest(handle, WINHTTP_NO_ADDITIONAL_HEADERS, 0, WINHTTP_NO_REQUEST_DATA, 0, 0, context)) {
                fetch->error = GetLastError();
                SetEvent(fetch->done);
            }
            return;
        }
    }
    status_callback(handle, context, status, info, length);
}

/* ── WebSockets (#640) ── */

static void say_bytes(const char *bytes, DWORD count) { say(bytes, count); }

/* Upgrade a GET of /echo: the WebSocket handle (NULL with *error set). */
static HINTERNET upgrade(HINTERNET connect, DWORD flags, DWORD *error) {
    DWORD status = 0;
    HINTERNET request = WinHttpOpenRequest(connect, L"GET", L"/echo", NULL, WINHTTP_NO_REFERER, WINHTTP_DEFAULT_ACCEPT_TYPES, flags);
    if (!request) {
        *error = GetLastError();
        return NULL;
    }
    HINTERNET sock = NULL;
    if (!WinHttpSetOption(request, WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET, NULL, 0)) {
        *error = GetLastError();
    } else if ((*error = send_receive(request, &status))) {
    } else if (status != 101) {
        *error = status;
    } else if (!(sock = WinHttpWebSocketCompleteUpgrade(request, 0))) {
        *error = GetLastError();
    }
    WinHttpCloseHandle(request);
    return sock;
}

/* Text received in pieces of 8 bytes, binary, a close: one line. */
static void ws_sync(const char *name, HINTERNET session, const WCHAR *host, INTERNET_PORT port, DWORD flags) {
    char buffer[64];
    DWORD error = 0, read = 0;
    WINHTTP_WEB_SOCKET_BUFFER_TYPE type;
    HINTERNET connect = WinHttpConnect(session, host, port, 0);
    HINTERNET sock = connect ? upgrade(connect, flags, &error) : NULL;
    if (!connect) error = GetLastError();
    print(name);
    print(": ");
    if (!sock) goto failed;
    if ((error = WinHttpWebSocketSend(sock, WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE, "hello websocket", 15))) goto failed;
    print("text");
    do {
        if ((error = WinHttpWebSocketReceive(sock, buffer, 8, &read, &type))) goto failed;
        print(" ");
        say_bytes(buffer, read);
        print("(");
        print_number(type);
        print(")");
    } while (type == WINHTTP_WEB_SOCKET_UTF8_FRAGMENT_BUFFER_TYPE);
    unsigned char binary[3] = {1, 2, 3};
    if ((error = WinHttpWebSocketSend(sock, WINHTTP_WEB_SOCKET_BINARY_MESSAGE_BUFFER_TYPE, binary, 3))) goto failed;
    if ((error = WinHttpWebSocketReceive(sock, buffer, sizeof buffer, &read, &type))) goto failed;
    print(" binary ");
    print_number(read);
    print("(");
    print_number(type);
    print(")");
    if ((error = WinHttpWebSocketClose(sock, WINHTTP_WEB_SOCKET_SUCCESS_CLOSE_STATUS, "bye", 3))) goto failed;
    USHORT close = 0;
    DWORD used = 0;
    if ((error = WinHttpWebSocketQueryCloseStatus(sock, &close, buffer, sizeof buffer, &used))) goto failed;
    print(" close ");
    print_number(close);
    print(" ");
    say_bytes(buffer, used);
    print("\n");
    WinHttpCloseHandle(sock);
    WinHttpCloseHandle(connect);
    return;
failed:
    print("error ");
    print_number(error);
    print("\n");
    failures++;
    if (sock) WinHttpCloseHandle(sock);
    if (connect) WinHttpCloseHandle(connect);
}

typedef struct {
    HANDLE headers, written, received, closed;
    DWORD status, error;
    DWORD written_count, received_count, received_type;
    char buffer[64];
    char order[256];
    DWORD order_length;
} WsAsync;

static WsAsync ws_async_state;

static void ws_note(WsAsync *ws, const char *what) {
    while (*what && ws->order_length < sizeof ws->order - 1) ws->order[ws->order_length++] = *what++;
}

static void CALLBACK ws_callback(HINTERNET handle, DWORD_PTR context, DWORD status, LPVOID info, DWORD length) {
    WsAsync *ws = &ws_async_state;
    (void)context;
    (void)length;
    switch (status) {
    case WINHTTP_CALLBACK_STATUS_SENDREQUEST_COMPLETE:
        ws_note(ws, "sent ");
        if (!WinHttpReceiveResponse(handle, NULL)) {
            ws->error = GetLastError();
            SetEvent(ws->headers);
        }
        break;
    case WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE: {
        DWORD size = sizeof ws->status;
        ws_note(ws, "headers ");
        WinHttpQueryHeaders(handle, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_HEADER_NAME_BY_INDEX, &ws->status, &size,
                            WINHTTP_NO_HEADER_INDEX);
        SetEvent(ws->headers);
        break;
    }
    case WINHTTP_CALLBACK_STATUS_WRITE_COMPLETE:
        ws_note(ws, "written ");
        ws->written_count = ((WINHTTP_WEB_SOCKET_STATUS *)info)->dwBytesTransferred;
        SetEvent(ws->written);
        break;
    case WINHTTP_CALLBACK_STATUS_READ_COMPLETE:
        ws_note(ws, "read ");
        ws->received_count = ((WINHTTP_WEB_SOCKET_STATUS *)info)->dwBytesTransferred;
        ws->received_type = ((WINHTTP_WEB_SOCKET_STATUS *)info)->eBufferType;
        SetEvent(ws->received);
        break;
    case WINHTTP_CALLBACK_STATUS_CLOSE_COMPLETE:
        ws_note(ws, "closed ");
        SetEvent(ws->closed);
        break;
    case WINHTTP_CALLBACK_STATUS_REQUEST_ERROR:
        ws_note(ws, "error ");
        ws->error = ((WINHTTP_ASYNC_RESULT *)info)->dwError;
        SetEvent(ws->headers);
        SetEvent(ws->written);
        SetEvent(ws->received);
        SetEvent(ws->closed);
        break;
    }
}

/* Asynchronously: the handshake through the callback, then a receive
 * left waiting while a message is sent, and a close. */
static void ws_async(const char *name, const WCHAR *host, INTERNET_PORT port, DWORD flags) {
    WsAsync *ws = &ws_async_state;
    ws->headers = CreateEventW(NULL, TRUE, FALSE, NULL);
    ws->written = CreateEventW(NULL, TRUE, FALSE, NULL);
    ws->received = CreateEventW(NULL, TRUE, FALSE, NULL);
    ws->closed = CreateEventW(NULL, TRUE, FALSE, NULL);
    HINTERNET session = WinHttpOpen(L"OTW WinHTTP test", WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, WINHTTP_FLAG_ASYNC);
    HINTERNET connect = session ? WinHttpConnect(session, host, port, 0) : NULL;
    HINTERNET request = connect ? WinHttpOpenRequest(connect, L"GET", L"/echo", NULL, WINHTTP_NO_REFERER, WINHTTP_DEFAULT_ACCEPT_TYPES, flags) : NULL;
    HINTERNET sock = NULL;
    print(name);
    print(": ");
    if (!request) {
        ws->error = GetLastError();
        goto done;
    }
    WinHttpSetStatusCallback(request, ws_callback, WINHTTP_CALLBACK_FLAG_ALL_NOTIFICATIONS, 0);
    if (!WinHttpSetOption(request, WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET, NULL, 0) ||
        !WinHttpSendRequest(request, WINHTTP_NO_ADDITIONAL_HEADERS, 0, WINHTTP_NO_REQUEST_DATA, 0, 0, 1)) {
        ws->error = GetLastError();
        goto done;
    }
    if (WaitForSingleObject(ws->headers, 30000) != WAIT_OBJECT_0) ws->error = ERROR_TIMEOUT;
    if (ws->error) goto done;
    if (ws->status != 101) {
        ws->error = ws->status;
        goto done;
    }
    if (!(sock = WinHttpWebSocketCompleteUpgrade(request, 2))) {
        ws->error = GetLastError();
        goto done;
    }
    if ((ws->error = WinHttpWebSocketReceive(sock, ws->buffer, sizeof ws->buffer, NULL, NULL))) goto done;
    if ((ws->error = WinHttpWebSocketSend(sock, WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE, "async hello", 11))) goto done;
    if (WaitForSingleObject(ws->written, 30000) != WAIT_OBJECT_0 || WaitForSingleObject(ws->received, 30000) != WAIT_OBJECT_0) ws->error = ERROR_TIMEOUT;
    if (ws->error) goto done;
    if ((ws->error = WinHttpWebSocketClose(sock, WINHTTP_WEB_SOCKET_SUCCESS_CLOSE_STATUS, NULL, 0))) goto done;
    if (WaitForSingleObject(ws->closed, 30000) != WAIT_OBJECT_0) ws->error = ERROR_TIMEOUT;
done:
    if (ws->error) {
        print("error ");
        print_number(ws->error);
        failures++;
    } else {
        print_number(ws->written_count);
        print(" ");
        say_bytes(ws->buffer, ws->received_count);
        print("(");
        print_number(ws->received_type);
        print(")");
    }
    print(" order: ");
    say(ws->order, ws->order_length);
    print("\n");
    if (sock) WinHttpCloseHandle(sock);
    if (request) WinHttpCloseHandle(request);
    if (connect) WinHttpCloseHandle(connect);
    if (session) WinHttpCloseHandle(session);
}

/* ── The asynchronous proxy resolver (#639) ── */

static HANDLE resolved;
static DWORD resolve_status, resolve_error;

static void CALLBACK resolver_callback(HINTERNET handle, DWORD_PTR context, DWORD status, LPVOID info, DWORD length) {
    (void)handle;
    (void)length;
    if (context != 0x77) return;
    if (status == WINHTTP_CALLBACK_STATUS_GETPROXYFORURL_COMPLETE) {
        resolve_status = status;
        SetEvent(resolved);
    } else if (status == WINHTTP_CALLBACK_STATUS_REQUEST_ERROR) {
        resolve_status = status;
        resolve_error = ((WINHTTP_ASYNC_RESULT *)info)->dwError;
        SetEvent(resolved);
    }
}

static void resolve(WCHAR *script) {
    HINTERNET session = WinHttpOpen(L"OTW WinHTTP test", WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, WINHTTP_FLAG_ASYNC);
    HINTERNET resolver = NULL;
    DWORD error = 0;
    resolved = CreateEventW(NULL, TRUE, FALSE, NULL);
    print("resolver: ");
    if (!session) {
        error = GetLastError();
        goto done;
    }
    WinHttpSetStatusCallback(session, resolver_callback, WINHTTP_CALLBACK_FLAG_REQUEST_ERROR | WINHTTP_CALLBACK_FLAG_GETPROXYFORURL_COMPLETE, 0);
    if ((error = WinHttpCreateProxyResolver(session, &resolver))) goto done;
    WINHTTP_AUTOPROXY_OPTIONS options = {0};
    options.dwFlags = WINHTTP_AUTOPROXY_CONFIG_URL;
    options.lpszAutoConfigUrl = script;
    error = WinHttpGetProxyForUrlEx(resolver, L"http://www.winhttp-test.example/page", &options, 0x77);
    if (error != ERROR_IO_PENDING) goto done;
    error = 0;
    if (WaitForSingleObject(resolved, 30000) != WAIT_OBJECT_0) error = ERROR_TIMEOUT;
    if (!error && resolve_status != WINHTTP_CALLBACK_STATUS_GETPROXYFORURL_COMPLETE) error = resolve_error ? resolve_error : 1;
    if (error) goto done;
    WINHTTP_PROXY_RESULT found = {0};
    if ((error = WinHttpGetProxyResult(resolver, &found))) goto done;
    for (DWORD i = 0; i < found.cEntries; i++) {
        WINHTTP_PROXY_RESULT_ENTRY *entry = &found.pEntries[i];
        if (i) print("; ");
        if (!entry->fProxy) {
            print("DIRECT");
            continue;
        }
        print("scheme ");
        print_number(entry->ProxyScheme);
        print(" ");
        for (WCHAR *c = entry->pwszProxy; c && *c; c++) {
            char narrow = (char)*c;
            say(&narrow, 1);
        }
        print(":");
        print_number(entry->ProxyPort);
    }
    WinHttpFreeProxyResult(&found);
    if (found.cEntries || found.pEntries) print(" (not freed!)");
done:
    if (error) {
        print("error ");
        print_number(error);
        failures++;
    }
    print("\n");
    if (resolver) WinHttpCloseHandle(resolver);
    if (session) WinHttpCloseHandle(session);
}

void start(void) {
    WCHAR *args[9] = {0};
    if (words(GetCommandLineW(), args, 9) < 9) {
        print("usage: WINHTTP.EXE HTTP-PORT HTTPS-PORT PROXY-PORT SCRIPT-URL AUTH-PROXY-PORT WS-PORT WSS-PORT TUNNEL-PORT\n");
        ExitProcess(100);
    }
    INTERNET_PORT http = (INTERNET_PORT)wide_number(args[1]), https = (INTERNET_PORT)wide_number(args[2]);
    WCHAR *proxy_port = args[3], *script = args[4], *auth_proxy_port = args[5];
    INTERNET_PORT ws_port = (INTERNET_PORT)wide_number(args[6]), wss_port = (INTERNET_PORT)wide_number(args[7]);

    HINTERNET session = WinHttpOpen(L"OTW WinHTTP test", WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, 0);
    if (!session) {
        result("open", 0, NULL, 0, GetLastError());
        ExitProcess(failures);
    }
    fetch("sync http", session, L"127.0.0.1", http, L"GET", L"/hello", 0, NULL, NULL);
    fetch("sync post", session, L"127.0.0.1", http, L"POST", L"/echo", 0, "posted through WinHTTP", NULL);
    fetch("sync https", session, L"localhost", https, L"GET", L"/", WINHTTP_FLAG_SECURE, NULL, NULL);

    /* A named proxy: the session's. */
    WCHAR named[64] = L"127.0.0.1:";
    int at = 10;
    for (int i = 0; proxy_port[i] && at < 60; i++) named[at++] = proxy_port[i];
    named[at] = 0;
    HINTERNET proxied = WinHttpOpen(L"OTW WinHTTP test", WINHTTP_ACCESS_TYPE_NAMED_PROXY, named, WINHTTP_NO_PROXY_BYPASS, 0);
    if (proxied) {
        fetch("named proxy", proxied, L"www.winhttp-test.example", 0, L"GET", L"/page", 0, NULL, NULL);
        WinHttpCloseHandle(proxied);
    } else {
        result("named proxy", 0, NULL, 0, GetLastError());
    }

    /* A script's: asked, then set on the request. */
    WINHTTP_AUTOPROXY_OPTIONS options = {0};
    options.dwFlags = WINHTTP_AUTOPROXY_CONFIG_URL;
    options.lpszAutoConfigUrl = script;
    WINHTTP_PROXY_INFO info = {0};
    if (WinHttpGetProxyForUrl(session, L"http://www.winhttp-test.example/page", &options, &info)) {
        fetch("script proxy", session, L"www.winhttp-test.example", 0, L"GET", L"/page", 0, NULL, &info);
        if (info.lpszProxy) GlobalFree(info.lpszProxy);
        if (info.lpszProxyBypass) GlobalFree(info.lpszProxyBypass);
    } else {
        result("script proxy", 0, NULL, 0, GetLastError());
    }
    /* Authentication: a server's 401, answered by the program and by
     * WinHTTP with the options; a proxy's 407. */
    fetch_auth("server auth", session, L"127.0.0.1", http, L"/auth", FALSE);
    fetch_auth("option auth", session, L"127.0.0.1", http, L"/auth", TRUE);
    WCHAR guarded[64] = L"127.0.0.1:";
    at = 10;
    for (int i = 0; auth_proxy_port[i] && at < 60; i++) guarded[at++] = auth_proxy_port[i];
    guarded[at] = 0;
    HINTERNET through = WinHttpOpen(L"OTW WinHTTP test", WINHTTP_ACCESS_TYPE_NAMED_PROXY, guarded, WINHTTP_NO_PROXY_BYPASS, 0);
    if (through) {
        fetch_auth("proxy auth", through, L"www.winhttp-test.example", 0, L"/page", FALSE);
        WinHttpCloseHandle(through);
    } else {
        result("proxy auth", 0, NULL, 0, GetLastError());
    }

    /* WebSockets, synchronously. */
    ws_sync("ws sync", session, L"127.0.0.1", ws_port, 0);
    ws_sync("wss sync", session, L"localhost", wss_port, WINHTTP_FLAG_SECURE);
    WinHttpCloseHandle(session);

    /* A ws:// WebSocket through an http proxy: in a CONNECT tunnel (#652). */
    WCHAR tunnel[64] = L"127.0.0.1:";
    at = 10;
    for (int i = 0; args[8][i] && at < 60; i++) tunnel[at++] = args[8][i];
    tunnel[at] = 0;
    HINTERNET tunnelled = WinHttpOpen(L"OTW WinHTTP test", WINHTTP_ACCESS_TYPE_NAMED_PROXY, tunnel, WINHTTP_NO_PROXY_BYPASS, 0);
    if (tunnelled) {
        ws_sync("ws proxy", tunnelled, L"ws.winhttp-test.example", ws_port, 0);
        WinHttpCloseHandle(tunnelled);
    } else {
        result("ws proxy", 0, NULL, 0, GetLastError());
    }

    /* Asynchronous: each call returns at once, the callback goes on. */
    HINTERNET async = WinHttpOpen(L"OTW WinHTTP test", WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, WINHTTP_FLAG_ASYNC);
    if (async) {
        fetch_async(&async_http, async, L"127.0.0.1", http, L"/hello", 0, status_callback);
        fetch_async(&async_https, async, L"localhost", https, L"/", WINHTTP_FLAG_SECURE, status_callback);
        WinHttpCloseHandle(async);
    } else {
        result("async", 0, NULL, 0, GetLastError());
    }
    /* A 401 answered from the callback. */
    async = WinHttpOpen(L"OTW WinHTTP test", WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, WINHTTP_FLAG_ASYNC);
    if (async) {
        fetch_async(&async_auth, async, L"127.0.0.1", http, L"/auth", 0, auth_callback);
        WinHttpCloseHandle(async);
    } else {
        result("async auth", 0, NULL, 0, GetLastError());
    }
    ws_async("ws async", L"127.0.0.1", ws_port, 0);
    resolve(script);
    ExitProcess(failures);
}
