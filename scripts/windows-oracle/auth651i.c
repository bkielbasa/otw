/* auth651.c's WinINet rounds (#651): wininet.h and winhttp.h do not mix. */
#include <windows.h>
#include <wininet.h>
#include <stdio.h>

void out(const char *format, ...);

void round_wininet(const char *name, int options, unsigned short port, const char **challenge)
{
    HINTERNET inet, connect, request;
    DWORD status = 0, size = sizeof status, read = 0;
    char body[256];
    out("r %s\n", name);
    *challenge = "WWW-Authenticate: NTLM\r\n";
    inet = InternetOpenW(L"auth651", INTERNET_OPEN_TYPE_DIRECT, NULL, NULL, 0);
    connect = InternetConnectW(inet, L"localhost", port, options ? NULL : L"Domain\\User", options ? NULL : L"SecREt01",
                               INTERNET_SERVICE_HTTP, 0, 0);
    request = HttpOpenRequestW(connect, L"GET", L"/inet", NULL, NULL, NULL, INTERNET_FLAG_RELOAD | INTERNET_FLAG_NO_CACHE_WRITE, 0);
    if (options) {
        InternetSetOptionW(request, INTERNET_OPTION_USERNAME, L"Domain\\User", 11);
        InternetSetOptionW(request, INTERNET_OPTION_PASSWORD, L"SecREt01", 8);
    }
    if (!HttpSendRequestW(request, NULL, 0, NULL, 0))
        out("= send failed %lu\n", GetLastError());
    HttpQueryInfoW(request, HTTP_QUERY_STATUS_CODE | HTTP_QUERY_FLAG_NUMBER, &status, &size, NULL);
    InternetReadFile(request, body, sizeof body - 1, &read);
    body[read] = 0;
    out("= status %lu body \"%s\"\n", status, body);
    InternetCloseHandle(request);
    InternetCloseHandle(connect);
    InternetCloseHandle(inet);
}
