/* PAC.EXE (64-bit) and PAC32.EXE (32-bit): a program that asks the
 * system which proxy a proxy auto-config script picks (#42), as Qt's
 * system proxy and other WinHTTP clients do, then fetches a page with
 * WinINet and the user's settings, which run the same script.
 *
 *   PAC.EXE SCRIPT-URL PAGE-URL [set]
 *
 * With "set" it first makes SCRIPT-URL the user's AutoConfigURL
 * (HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings), as
 * an administrator's logon script would.
 *
 *   PAC.EXE detect PAGE-URL
 *
 * finds the script by WPAD instead (#528): it turns on "Automatically
 * detect settings" as Settings saves it (PROXY_TYPE_AUTO_DETECT in the
 * flags of Internet Settings\Connections\DefaultConnectionSettings),
 * asks WinHttpDetectAutoProxyConfigUrl (DHCP's option 252 alone, then with
 * DNS), WinHttpGetProxyForUrl with WINHTTP_AUTOPROXY_AUTO_DETECT, and
 * fetches the page with WinINet and the user's settings, which detect
 * too. It prints "detect: dhcp=<url>", "detect: any=<url>",
 * "ie: autodetect=<0|1> ...", then the winhttp: and wininet: lines.
 *
 * It prints:
 *   ie: autoconfig=<the user's AutoConfigURL>   (WinHttpGetIEProxyConfigForCurrentUser)
 *   winhttp: access=<3 named, 1 none> proxy=<list>   (WinHttpGetProxyForUrl with SCRIPT-URL)
 *   wininet: <the page's body>                  (InternetOpenUrl, INTERNET_OPEN_TYPE_PRECONFIG)
 * or "...: error N" with GetLastError's code, and exits with 0 when all
 * three worked.
 *
 * Built by scripts/build-pac-guest.sh with llvm-mingw's clang, without a
 * C library. WinHTTP's and WinINet's headers do not go together, so the
 * little of each it needs is declared here. */
#include <windows.h>

typedef void *HINTERNET;

typedef struct {
    BOOL fAutoDetect;
    LPWSTR lpszAutoConfigUrl;
    LPWSTR lpszProxy;
    LPWSTR lpszProxyBypass;
} IE_PROXY_CONFIG;

typedef struct {
    DWORD dwFlags;
    DWORD dwAutoDetectFlags;
    LPCWSTR lpszAutoConfigUrl;
    LPVOID lpvReserved;
    DWORD dwReserved;
    BOOL fAutoLogonIfChallenged;
} AUTOPROXY_OPTIONS;

typedef struct {
    DWORD dwAccessType;
    LPWSTR lpszProxy;
    LPWSTR lpszProxyBypass;
} PROXY_INFO;

#define AUTOPROXY_AUTO_DETECT 1
#define AUTOPROXY_CONFIG_URL 2
#define AUTO_DETECT_TYPE_DHCP 1
#define AUTO_DETECT_TYPE_DNS_A 2
#define ACCESS_TYPE_NO_PROXY 1
#define INTERNET_OPEN_TYPE_PRECONFIG 0
#define INTERNET_FLAG_RELOAD 0x80000000u

__declspec(dllimport) BOOL WINAPI WinHttpGetIEProxyConfigForCurrentUser(IE_PROXY_CONFIG *config);
__declspec(dllimport) HINTERNET WINAPI WinHttpOpen(LPCWSTR agent, DWORD access, LPCWSTR proxy, LPCWSTR bypass, DWORD flags);
__declspec(dllimport) BOOL WINAPI WinHttpGetProxyForUrl(HINTERNET session, LPCWSTR url, AUTOPROXY_OPTIONS *options, PROXY_INFO *info);
__declspec(dllimport) BOOL WINAPI WinHttpCloseHandle(HINTERNET handle);
__declspec(dllimport) BOOL WINAPI WinHttpDetectAutoProxyConfigUrl(DWORD flags, LPWSTR *url);
__declspec(dllimport) HINTERNET WINAPI InternetOpenW(LPCWSTR agent, DWORD access, LPCWSTR proxy, LPCWSTR bypass, DWORD flags);
__declspec(dllimport) HINTERNET WINAPI InternetOpenUrlW(HINTERNET session, LPCWSTR url, LPCWSTR headers, DWORD length, DWORD flags, DWORD_PTR context);
__declspec(dllimport) BOOL WINAPI InternetReadFile(HINTERNET file, LPVOID buffer, DWORD size, DWORD *read);
__declspec(dllimport) BOOL WINAPI InternetCloseHandle(HINTERNET handle);

static void say(const char *text, DWORD length) {
    DWORD written;
    WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), text, length, &written, NULL);
}

static void print(const char *text) {
    DWORD length = 0;
    while (text[length]) length++;
    say(text, length);
}

static void print_wide(const WCHAR *text) {
    char buffer[512];
    DWORD length = 0;
    if (!text) text = L"(none)";
    while (text[length] && length < sizeof buffer) {
        buffer[length] = text[length] < 128 ? (char)text[length] : '?';
        length++;
    }
    say(buffer, length);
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

static void error(const char *what) {
    print(what);
    print(": error ");
    print_number(GetLastError());
    print("\n");
}

/* The command line's words after the program's name (no quotes in the
 * URLs). */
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

void start(void) {
    WCHAR *args[4] = {0};
    int count = words(GetCommandLineW(), args, 4);
    if (count < 3) {
        print("usage: PAC.EXE SCRIPT-URL PAGE-URL [set] | PAC.EXE detect PAGE-URL\n");
        ExitProcess(2);
    }
    WCHAR *script = args[1], *page = args[2];
    int failed = 0;
    int detect = script[0] == L'd' && script[1] == L'e';

    if (detect) {
        /* DefaultConnectionSettings: version, counter, flags
         * (PROXY_TYPE_DIRECT | PROXY_TYPE_AUTO_DETECT), then three empty
         * strings (proxy, bypass, script) and the detection state. */
        static BYTE blob[56] = {0x46, 0, 0, 0, 1, 0, 0, 0, 9, 0, 0, 0};
        HKEY key;
        if (RegCreateKeyExW(HKEY_CURRENT_USER, L"Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings\\Connections", 0, NULL, 0,
                            KEY_SET_VALUE, NULL, &key, NULL) == ERROR_SUCCESS) {
            RegSetValueExW(key, L"DefaultConnectionSettings", 0, REG_BINARY, blob, sizeof blob);
            RegCloseKey(key);
            print("set: autodetect\n");
        } else {
            error("set");
        }
        static const DWORD ways[2] = {AUTO_DETECT_TYPE_DHCP, AUTO_DETECT_TYPE_DHCP | AUTO_DETECT_TYPE_DNS_A};
        static const char *names[2] = {"detect: dhcp=", "detect: any="};
        for (int i = 0; i < 2; i++) {
            LPWSTR found = NULL;
            if (WinHttpDetectAutoProxyConfigUrl(ways[i], &found)) {
                print(names[i]);
                print_wide(found);
                print("\n");
                GlobalFree(found);
            } else {
                error(names[i]);
                failed = 1;
            }
        }
    }

    if (count > 3 && args[3][0] == L's') {
        HKEY key;
        DWORD length = 0;
        while (script[length]) length++;
        if (RegCreateKeyExW(HKEY_CURRENT_USER, L"Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings", 0, NULL, 0,
                            KEY_SET_VALUE, NULL, &key, NULL) == ERROR_SUCCESS) {
            RegSetValueExW(key, L"AutoConfigURL", 0, REG_SZ, (const BYTE *)script, (length + 1) * sizeof(WCHAR));
            RegCloseKey(key);
            print("set: autoconfig\n");
        } else {
            error("set");
        }
    }

    IE_PROXY_CONFIG ie = {0};
    if (WinHttpGetIEProxyConfigForCurrentUser(&ie)) {
        print("ie: autodetect=");
        print_number(ie.fAutoDetect);
        print(" autoconfig=");
        print_wide(ie.lpszAutoConfigUrl);
        print("\n");
        if (ie.lpszAutoConfigUrl) GlobalFree(ie.lpszAutoConfigUrl);
        if (ie.lpszProxy) GlobalFree(ie.lpszProxy);
        if (ie.lpszProxyBypass) GlobalFree(ie.lpszProxyBypass);
    } else {
        error("ie");
        failed = 1;
    }

    HINTERNET session = WinHttpOpen(L"OTW PAC test", ACCESS_TYPE_NO_PROXY, NULL, NULL, 0);
    AUTOPROXY_OPTIONS options = {0};
    if (detect) {
        options.dwFlags = AUTOPROXY_AUTO_DETECT;
        options.dwAutoDetectFlags = AUTO_DETECT_TYPE_DHCP | AUTO_DETECT_TYPE_DNS_A;
    } else {
        options.dwFlags = AUTOPROXY_CONFIG_URL;
        options.lpszAutoConfigUrl = script;
    }
    PROXY_INFO info = {0};
    if (session && WinHttpGetProxyForUrl(session, page, &options, &info)) {
        print("winhttp: access=");
        print_number(info.dwAccessType);
        print(" proxy=");
        print_wide(info.lpszProxy);
        print("\n");
        if (info.lpszProxy) GlobalFree(info.lpszProxy);
        if (info.lpszProxyBypass) GlobalFree(info.lpszProxyBypass);
    } else {
        error("winhttp");
        failed = 1;
    }
    if (session) WinHttpCloseHandle(session);

    HINTERNET internet = InternetOpenW(L"OTW PAC test", INTERNET_OPEN_TYPE_PRECONFIG, NULL, NULL, 0);
    HINTERNET file = internet ? InternetOpenUrlW(internet, page, NULL, 0, INTERNET_FLAG_RELOAD, 0) : NULL;
    if (file) {
        char body[1024];
        DWORD total = 0, read = 0;
        while (InternetReadFile(file, body + total, sizeof body - 1 - total, &read) && read) total += read;
        print("wininet: ");
        say(body, total);
        print("\n");
        InternetCloseHandle(file);
    } else {
        error("wininet");
        failed = 1;
    }
    if (internet) InternetCloseHandle(internet);
    ExitProcess(failed);
}
