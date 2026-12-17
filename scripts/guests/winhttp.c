/* WINHTTP.EXE (64-bit) and WINHTTP32.EXE (32-bit): a WinHTTP client (#527)
 * that fetches pages the ways programs do, synchronously and with
 * WINHTTP_FLAG_ASYNC and a status callback, over HTTP and HTTPS, directly,
 * through a named proxy and through the proxy a proxy auto-config script
 * picks (WinHttpGetProxyForUrl, then WINHTTP_OPTION_PROXY on the request).
 *
 *   WINHTTP.EXE HTTP-PORT HTTPS-PORT PROXY-PORT SCRIPT-URL
 *
 * against servers on 127.0.0.1: HTTP-PORT answers /hello and echoes the
 * body of a POST to /echo, HTTPS-PORT (a certificate for localhost the
 * drive trusts) answers every request, PROXY-PORT is an HTTP proxy, and
 * SCRIPT-URL a script that sends www.winhttp-test.example to it.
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

static void fetch_async(Fetch *fetch, HINTERNET session, const WCHAR *host, INTERNET_PORT port, const WCHAR *path, DWORD flags) {
    fetch->done = CreateEventW(NULL, TRUE, FALSE, NULL);
    fetch->closed = CreateEventW(NULL, TRUE, FALSE, NULL);
    HINTERNET connect = WinHttpConnect(session, host, port, 0);
    HINTERNET request = connect ? WinHttpOpenRequest(connect, L"GET", path, NULL, WINHTTP_NO_REFERER, WINHTTP_DEFAULT_ACCEPT_TYPES, flags) : NULL;
    if (!request) {
        fetch->error = GetLastError();
    } else if (WinHttpSetStatusCallback(request, status_callback, WINHTTP_CALLBACK_FLAG_ALL_COMPLETIONS | WINHTTP_CALLBACK_FLAG_HANDLES, 0) ==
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

void start(void) {
    WCHAR *args[5] = {0};
    if (words(GetCommandLineW(), args, 5) < 5) {
        print("usage: WINHTTP.EXE HTTP-PORT HTTPS-PORT PROXY-PORT SCRIPT-URL\n");
        ExitProcess(100);
    }
    INTERNET_PORT http = (INTERNET_PORT)wide_number(args[1]), https = (INTERNET_PORT)wide_number(args[2]);
    WCHAR *proxy_port = args[3], *script = args[4];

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
    WinHttpCloseHandle(session);

    /* Asynchronous: each call returns at once, the callback goes on. */
    HINTERNET async = WinHttpOpen(L"OTW WinHTTP test", WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, WINHTTP_FLAG_ASYNC);
    if (async) {
        fetch_async(&async_http, async, L"127.0.0.1", http, L"/hello", 0);
        fetch_async(&async_https, async, L"localhost", https, L"/", WINHTTP_FLAG_SECURE);
        WinHttpCloseHandle(async);
    } else {
        result("async", 0, NULL, 0, GetLastError());
    }
    ExitProcess(failures);
}
