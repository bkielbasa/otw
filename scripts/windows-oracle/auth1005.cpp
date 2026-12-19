/* WinINet's proxy credentials, default credentials and InternetErrorDlg
 * (#1005), and Negotiate's SPNEGO with default credentials (#1006).
 *
 *     cl /nologo /W3 /EHsc auth1005.cpp auth1005h.c winhttp.lib wininet.lib ws2_32.lib advapi32.lib
 *        urlmon.lib ole32.lib oleaut32.lib netapi32.lib user32.lib gdi32.lib uuid.lib
 *     auth1005.exe > auth1005.txt
 *     auth1005.exe second > auth1005-second.txt
 *     auth1005.exe third > auth1005-third.txt
 *
 * The server is auth1005h.c's (auth651.c's, with SPNEGO). Printed:
 *
 * - the zone and URLACTION_CREDENTIALS_USE policy of each host (z lines);
 * - WinINet's answers to a server's NTLM, Negotiate and Basic challenges
 *   with no credentials given, to localhost, 127.0.0.1, the runner's
 *   address, its name and its dotted name: whether it logs on by itself;
 * - a proxy's 407 (NTLM and Basic offered, Basic alone) with
 *   INTERNET_OPTION_PROXY_USERNAME/PASSWORD on the request, the connect
 *   handle and the session; with none (whether it logs on by itself),
 *   and then set and sent again; for http and https (CONNECT);
 * - InternetErrorDlg on a 401 and a 407 with each flag set: the dialog
 *   it shows (its windows, classes, ids, texts, styles and rectangles,
 *   its dialog base units, its font, the control with the focus, and
 *   the UI Automation tree), typed into (Domain\User, Tab, SecREt01,
 *   Enter) or cancelled (Escape); what it returns and what the request
 *   sends after it;
 * - wininet.dll's dialog templates (their layout);
 * - as a new local user (otw1006, password known, through
 *   CreateProcessWithLogonW: its output file is printed after "child"),
 *   WinHTTP's and WinINet's Negotiate with default credentials against
 *   a server speaking SPNEGO, so that each NTLM message can be checked
 *   byte for byte.
 *
 * "second": rounds each in a process of its own (WinINet keeps the
 * credentials that worked for the process): the proxy's credentials
 * from each handle and for each scheme, whether a server's and a
 * proxy's are kept for later sessions, and the credential dialog typed
 * into (it is the credential broker's, another process's window).
 * "third": the dialog typed into by clicking its fields and OK (the
 * second run's keys went astray), and WinHTTP's Negotiate to a proxy
 * with default credentials.
 */
#define _WIN32_WINNT 0x0A00
#define COBJMACROS
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <wininet.h>
#include <urlmon.h>
#include <lm.h>
#include <sddl.h>
#include <uiautomation.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

extern "C" {
extern unsigned short port;
extern const char *challenge;
extern int proxy;
extern int spnego;
void out(const char *format, ...);
void start_server(int loopback_only, FILE *file);
void winhttp_rounds(void);
void winhttp_proxy_rounds(void);
}

static wchar_t ip[64] = L"", name_w[256] = L"", dotted[300] = L"";
static HWND main_window;

static void print_zone(const wchar_t *host)
{
    IInternetSecurityManager *manager = NULL;
    wchar_t url[400];
    DWORD zone = 99, policy = 99;
    swprintf(url, 400, L"http://%ls/", host);
    if (FAILED(CoInternetCreateSecurityManager(NULL, &manager, 0))) {
        out("z %ls: no manager\n", host);
        return;
    }
    manager->MapUrlToZone(url, &zone, 0);
    HRESULT hr = manager->ProcessUrlAction(url, URLACTION_CREDENTIALS_USE, (BYTE *)&policy, sizeof policy, NULL, 0, PUAF_NOUI, 0);
    out("z %ls zone %lu credentials 0x%lx hr 0x%lx\n", host, zone, policy, hr);
    manager->Release();
}

static void query_text(HINTERNET handle, DWORD option, const char *label)
{
    wchar_t text[256];
    DWORD size = sizeof text;
    if (InternetQueryOptionW(handle, option, text, &size))
        out("= %s \"%ls\"\n", label, text);
    else
        out("= %s failed %lu\n", label, GetLastError());
}

static DWORD inet_send(HINTERNET request)
{
    DWORD status = 0, size = sizeof status, read = 0;
    char body[256];
    if (!HttpSendRequestW(request, NULL, 0, NULL, 0)) {
        out("= send failed %lu\n", GetLastError());
        return 0;
    }
    HttpQueryInfoW(request, HTTP_QUERY_STATUS_CODE | HTTP_QUERY_FLAG_NUMBER, &status, &size, NULL);
    InternetReadFile(request, body, sizeof body - 1, &read);
    body[read] = 0;
    out("= status %lu body \"%s\"\n", status, body);
    return status;
}

/* A server's challenge with no credentials given. */
static void round_default(const char *label, const wchar_t *host, const char *headers)
{
    HINTERNET inet, connect, request;
    out("r %s %ls\n", label, host);
    challenge = headers;
    inet = InternetOpenW(L"auth1005", INTERNET_OPEN_TYPE_DIRECT, NULL, NULL, 0);
    connect = InternetConnectW(inet, host, port, NULL, NULL, INTERNET_SERVICE_HTTP, 0, 0);
    request = HttpOpenRequestW(connect, L"GET", L"/inet", NULL, NULL, NULL, INTERNET_FLAG_RELOAD | INTERNET_FLAG_NO_CACHE_WRITE, 0);
    inet_send(request);
    InternetCloseHandle(request);
    InternetCloseHandle(connect);
    InternetCloseHandle(inet);
}

/* where: 0 none, 1 the request, 2 the connect handle, 3 the session. */
static void round_proxy(const char *label, int secure, int where, const char *headers)
{
    wchar_t list[64];
    HINTERNET inet, connect, request, target;
    DWORD status;
    out("r %s\n", label);
    challenge = headers;
    proxy = 1;
    swprintf(list, 64, L"127.0.0.1:%u", port);
    inet = InternetOpenW(L"auth1005", INTERNET_OPEN_TYPE_PROXY, list, NULL, 0);
    connect = InternetConnectW(inet, L"example.test", secure ? 443 : 80, NULL, NULL, INTERNET_SERVICE_HTTP, 0, 0);
    request = HttpOpenRequestW(connect, L"GET", L"/p", NULL, NULL, NULL,
                               INTERNET_FLAG_RELOAD | INTERNET_FLAG_NO_CACHE_WRITE | (secure ? INTERNET_FLAG_SECURE : 0), 0);
    target = where == 1 ? request : where == 2 ? connect : inet;
    if (where) {
        if (!InternetSetOptionW(target, INTERNET_OPTION_PROXY_USERNAME, (void *)L"Domain\\User", 11))
            out("= set proxy username failed %lu\n", GetLastError());
        if (!InternetSetOptionW(target, INTERNET_OPTION_PROXY_PASSWORD, (void *)L"SecREt01", 8))
            out("= set proxy password failed %lu\n", GetLastError());
    }
    status = inet_send(request);
    query_text(request, INTERNET_OPTION_PROXY_USERNAME, "request proxy username");
    query_text(request, INTERNET_OPTION_PROXY_PASSWORD, "request proxy password");
    query_text(connect, INTERNET_OPTION_PROXY_USERNAME, "connect proxy username");
    if (status == 407 && where == 0) {
        InternetSetOptionW(request, INTERNET_OPTION_PROXY_USERNAME, (void *)L"Domain\\User", 11);
        InternetSetOptionW(request, INTERNET_OPTION_PROXY_PASSWORD, (void *)L"SecREt01", 8);
        out("= again with options\n");
        inet_send(request);
    }
    if (status == 407 && where != 0) {
        out("= again\n");
        inet_send(request);
    }
    InternetCloseHandle(request);
    InternetCloseHandle(connect);
    InternetCloseHandle(inet);
    proxy = 0;
}

/* ── InternetErrorDlg ── */

static DWORD our_pid;
static HWND seen[64];
static int seen_count;

struct Find {
    HWND found;
};

static BOOL CALLBACK find_top(HWND hwnd, LPARAM param)
{
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    if (pid != our_pid || hwnd == main_window || !IsWindowVisible(hwnd))
        return TRUE;
    for (int i = 0; i < seen_count; i++)
        if (seen[i] == hwnd) return TRUE;
    ((Find *)param)->found = hwnd;
    return FALSE;
}

static void describe(HWND hwnd, HWND dialog, const char *prefix)
{
    char cls[128], text[512];
    RECT r;
    GetClassNameA(hwnd, cls, sizeof cls);
    GetWindowTextA(hwnd, text, sizeof text);
    GetWindowRect(hwnd, &r);
    MapWindowPoints(NULL, dialog, (POINT *)&r, 2);
    out("%s hwnd %p parent %p id %d class \"%s\" text \"%s\" style 0x%08lx ex 0x%08lx rect %ld %ld %ld %ld visible %d enabled %d\n",
        prefix, hwnd, GetParent(hwnd), GetDlgCtrlID(hwnd), cls, text, GetWindowLongW(hwnd, GWL_STYLE),
        GetWindowLongW(hwnd, GWL_EXSTYLE), r.left, r.top, r.right, r.bottom, IsWindowVisible(hwnd), IsWindowEnabled(hwnd));
}

static BOOL CALLBACK each_child(HWND hwnd, LPARAM dialog)
{
    describe(hwnd, (HWND)dialog, "d  child");
    return TRUE;
}

/* Where the credential dialog's fields and OK button are (screen). */
static RECT user_at, password_at, ok_at;

static void uia_walk(IUIAutomationTreeWalker *walker, IUIAutomationElement *element, int depth, RECT origin)
{
    if (depth > 14) return;
    CONTROLTYPEID type = 0;
    BSTR name = NULL, id = NULL, cls = NULL;
    RECT r = {0};
    element->get_CurrentControlType(&type);
    element->get_CurrentName(&name);
    element->get_CurrentAutomationId(&id);
    element->get_CurrentClassName(&cls);
    element->get_CurrentBoundingRectangle(&r);
    out("u %*s type %d name \"%ls\" id \"%ls\" class \"%ls\" rect %ld %ld %ld %ld\n", depth * 2, "", type, name ? name : L"",
        id ? id : L"", cls ? cls : L"", r.left - origin.left, r.top - origin.top, r.right - origin.left, r.bottom - origin.top);
    if (cls && wcscmp(cls, L"TextBox") == 0 && !user_at.right) user_at = r;
    if (cls && wcscmp(cls, L"PasswordBox") == 0 && !password_at.right) password_at = r;
    if (id && wcscmp(id, L"OkButton") == 0) ok_at = r;
    SysFreeString(name);
    SysFreeString(id);
    SysFreeString(cls);
    IUIAutomationElement *child = NULL;
    walker->GetFirstChildElement(element, &child);
    while (child) {
        uia_walk(walker, child, depth + 1, origin);
        IUIAutomationElement *next = NULL;
        walker->GetNextSiblingElement(child, &next);
        child->Release();
        child = next;
    }
}

static void dump_dialog(HWND dialog)
{
    RECT r, c, units = {0, 0, 4, 8};
    GetWindowRect(dialog, &r);
    GetClientRect(dialog, &c);
    describe(dialog, NULL, "d top");
    out("d  window %ld %ld %ld %ld client %ld %ld owner %p main %p dpi %u\n", r.left, r.top, r.right - r.left, r.bottom - r.top,
        c.right, c.bottom, GetWindow(dialog, GW_OWNER), main_window, GetDpiForWindow(dialog));
    if (MapDialogRect(dialog, &units))
        out("d  base units %ld %ld\n", units.right, units.bottom);
    HFONT font = (HFONT)SendMessageW(dialog, WM_GETFONT, 0, 0);
    LOGFONTW lf;
    if (font && GetObjectW(font, sizeof lf, &lf))
        out("d  font \"%ls\" height %ld weight %ld\n", lf.lfFaceName, lf.lfHeight, lf.lfWeight);
    GUITHREADINFO gui = {sizeof gui};
    if (GetGUIThreadInfo(GetWindowThreadProcessId(dialog, NULL), &gui) && gui.hwndFocus) {
        char cls[64];
        GetClassNameA(gui.hwndFocus, cls, sizeof cls);
        out("d  focus %p id %d class \"%s\" active %p\n", gui.hwndFocus, GetDlgCtrlID(gui.hwndFocus), cls, gui.hwndActive);
    }
    EnumChildWindows(dialog, each_child, (LPARAM)dialog);
    IUIAutomation *uia = NULL;
    if (SUCCEEDED(CoCreateInstance(__uuidof(CUIAutomation), NULL, CLSCTX_INPROC_SERVER, __uuidof(IUIAutomation), (void **)&uia))) {
        IUIAutomationElement *root = NULL;
        IUIAutomationTreeWalker *walker = NULL;
        uia->get_RawViewWalker(&walker);
        if (SUCCEEDED(uia->ElementFromHandle(dialog, &root)) && root && walker) {
            uia_walk(walker, root, 0, r);
            root->Release();
        }
        if (walker) walker->Release();
        uia->Release();
    }
}

static void key(WORD vk, wchar_t ch)
{
    INPUT in[2] = {};
    in[0].type = in[1].type = INPUT_KEYBOARD;
    if (vk) {
        in[0].ki.wVk = in[1].ki.wVk = vk;
    } else {
        in[0].ki.wScan = in[1].ki.wScan = ch;
        in[0].ki.dwFlags = in[1].ki.dwFlags = KEYEVENTF_UNICODE;
    }
    in[1].ki.dwFlags |= KEYEVENTF_KEYUP;
    SendInput(2, in, sizeof(INPUT));
    Sleep(30);
}

static void click(RECT r)
{
    INPUT in[2] = {};
    SetCursorPos((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    Sleep(100);
    in[0].type = in[1].type = INPUT_MOUSE;
    in[0].mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
    in[1].mi.dwFlags = MOUSEEVENTF_LEFTUP;
    SendInput(2, in, sizeof(INPUT));
    Sleep(300);
}

static void type(const wchar_t *text)
{
    for (; *text; text++) key(0, *text);
}

/* What the watcher does with the dialog. */
enum { TYPE_IN, ESCAPE, NOTHING };
static int action;

static DWORD WINAPI watcher(LPVOID)
{
    CoInitializeEx(NULL, COINIT_MULTITHREADED);
    Find find = {NULL};
    for (int i = 0; i < 80 && !find.found; i++) {
        Sleep(100);
        EnumWindows(find_top, (LPARAM)&find);
    }
    if (!find.found) {
        /* Windows' credential dialog is another process's (the
         * credential broker's): wait for it in front. */
        for (int i = 0; i < 40; i++) {
            char c[128] = "";
            GetClassNameA(GetForegroundWindow(), c, sizeof c);
            if (strcmp(c, "Credential Dialog Xaml Host") == 0) {
                find.found = GetForegroundWindow();
                break;
            }
            Sleep(100);
        }
    }
    if (!find.found) {
        HWND fg = GetForegroundWindow();
        DWORD pid = 0;
        char cls[128] = "", text[256] = "";
        GetWindowThreadProcessId(fg, &pid);
        GetClassNameA(fg, cls, sizeof cls);
        GetWindowTextA(fg, text, sizeof text);
        out("d none (foreground pid %lu ours %lu class \"%s\" text \"%s\")\n", pid, our_pid, cls, text);
        if (pid != our_pid && strcmp(cls, "ConsoleWindowClass") != 0 && strcmp(cls, "PseudoConsoleWindow") != 0) {
            /* A dialog of another process (a credential broker?). */
            dump_dialog(fg);
            key(VK_ESCAPE, 0);
        }
        CoUninitialize();
        return 0;
    }
    if (seen_count < 64) seen[seen_count++] = find.found;
    Sleep(1500);
    memset(&user_at, 0, sizeof user_at);
    memset(&password_at, 0, sizeof password_at);
    memset(&ok_at, 0, sizeof ok_at);
    dump_dialog(find.found);
    out("d foreground is dialog %d\n", GetForegroundWindow() == find.found);
    if (action == TYPE_IN && user_at.right && password_at.right && ok_at.right) {
        /* Click into each field, type, click OK: as a user does. */
        click(user_at);
        type(L"Domain\\User");
        click(password_at);
        type(L"SecREt01");
        Sleep(300);
        out("d typed, clicking OK\n");
        click(ok_at);
    } else if (action == TYPE_IN) {
        out("d fields not found\n");
        key(VK_ESCAPE, 0);
    } else if (action == ESCAPE) {
        key(VK_ESCAPE, 0);
    }
    for (int i = 0; i < 50 && IsWindow(find.found); i++) Sleep(100);
    if (IsWindow(find.found)) {
        out("d still open: closing\n");
        PostMessageW(find.found, WM_CLOSE, 0, 0);
    }
    CoUninitialize();
    return 0;
}

static void pump(DWORD ms)
{
    DWORD until = GetTickCount() + ms;
    MSG msg;
    while (GetTickCount() < until) {
        while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Sleep(20);
    }
}

static const wchar_t *dialog_host = L"localhost";

static void round_dialog(const char *label, const char *headers, int via_proxy, const wchar_t *path, DWORD error, DWORD flags, int act, int parent)
{
    HINTERNET inet, connect, request;
    wchar_t list[64];
    out("r %s\n", label);
    challenge = headers;
    proxy = via_proxy;
    swprintf(list, 64, L"127.0.0.1:%u", port);
    inet = via_proxy ? InternetOpenW(L"auth1005", INTERNET_OPEN_TYPE_PROXY, list, NULL, 0)
                     : InternetOpenW(L"auth1005", INTERNET_OPEN_TYPE_DIRECT, NULL, NULL, 0);
    connect = InternetConnectW(inet, via_proxy ? L"example.test" : dialog_host, via_proxy ? 80 : port, NULL, NULL, INTERNET_SERVICE_HTTP, 0, 0);
    request = HttpOpenRequestW(connect, L"GET", path, NULL, NULL, NULL, INTERNET_FLAG_RELOAD | INTERNET_FLAG_NO_CACHE_WRITE, 0);
    inet_send(request);
    action = act;
    HANDLE w = CreateThread(NULL, 0, watcher, NULL, 0, NULL);
    SetLastError(0xdead);
    LPVOID data = NULL;
    DWORD result = InternetErrorDlg(parent ? main_window : NULL, request, error, flags, &data);
    DWORD last = GetLastError();
    out("= dialog returned %lu last error %lu data %p\n", result, last, data);
    WaitForSingleObject(w, 15000);
    CloseHandle(w);
    query_text(request, INTERNET_OPTION_USERNAME, "username");
    query_text(request, INTERNET_OPTION_PASSWORD, "password");
    query_text(request, INTERNET_OPTION_PROXY_USERNAME, "proxy username");
    query_text(request, INTERNET_OPTION_PROXY_PASSWORD, "proxy password");
    if (result == ERROR_INTERNET_FORCE_RETRY || result == 0) {
        out("= again\n");
        inet_send(request);
    }
    InternetCloseHandle(request);
    InternetCloseHandle(connect);
    InternetCloseHandle(inet);
    /* The next request on a new session to the same server: are the
     * typed credentials remembered? */
    out("= new session\n");
    inet = via_proxy ? InternetOpenW(L"auth1005", INTERNET_OPEN_TYPE_PROXY, list, NULL, 0)
                     : InternetOpenW(L"auth1005", INTERNET_OPEN_TYPE_DIRECT, NULL, NULL, 0);
    connect = InternetConnectW(inet, via_proxy ? L"example.test" : dialog_host, via_proxy ? 80 : port, NULL, NULL, INTERNET_SERVICE_HTTP, 0, 0);
    request = HttpOpenRequestW(connect, L"GET", path, NULL, NULL, NULL, INTERNET_FLAG_RELOAD | INTERNET_FLAG_NO_CACHE_WRITE, 0);
    inet_send(request);
    InternetCloseHandle(request);
    InternetCloseHandle(connect);
    InternetCloseHandle(inet);
    proxy = 0;
    pump(300);
}

/* ── wininet.dll's dialog templates ── */

static const WORD *sz_or_ord(const WORD *p, wchar_t *text, int room)
{
    text[0] = 0;
    if (*p == 0) return p + 1;
    if (*p == 0xffff) { swprintf(text, room, L"#%u", p[1]); return p + 2; }
    int n = 0;
    while (*p && n < room - 1) text[n++] = *p++;
    text[n] = 0;
    while (*p) p++;
    return p + 1;
}

static BOOL CALLBACK each_dialog(HMODULE module, LPCWSTR type, LPWSTR name, LONG_PTR)
{
    HRSRC found = FindResourceW(module, name, type);
    const WORD *p = (const WORD *)LockResource(LoadResource(module, found));
    if (!p) return TRUE;
    int ex = p[0] == 1 && p[1] == 0xffff;
    DWORD style = ex ? *(DWORD *)(p + 6) : *(DWORD *)p;
    DWORD exstyle = ex ? *(DWORD *)(p + 4) : *(DWORD *)(p + 2);
    const WORD *h = ex ? p + 8 : p + 4;
    int count = h[0];
    out("t dialog %u ex %d style 0x%08lx exstyle 0x%08lx items %d at %d %d size %d %d\n", IS_INTRESOURCE(name) ? (unsigned)(ULONG_PTR)name : 0,
        ex, style, exstyle, count, (short)h[1], (short)h[2], (short)h[3], (short)h[4]);
    wchar_t menu[64], cls[64], title[256], face[64];
    const WORD *q = sz_or_ord(h + 5, menu, 64);
    q = sz_or_ord(q, cls, 64);
    q = sz_or_ord(q, title, 256);
    out("t  menu \"%ls\" class \"%ls\" title \"%ls\"\n", menu, cls, title);
    if (style & DS_SETFONT) {
        WORD points = *q++;
        WORD weight = 0, italic = 0;
        if (ex) { weight = *q++; italic = *q++; }
        q = sz_or_ord(q, face, 64);
        out("t  font %u \"%ls\" weight %u italic %u\n", points, face, weight, italic);
    }
    for (int i = 0; i < count && i < 64; i++) {
        q = (const WORD *)(((ULONG_PTR)q + 3) & ~(ULONG_PTR)3);
        DWORD istyle, iex, id;
        short x, y, cx, cy;
        if (ex) {
            iex = *(DWORD *)(q + 2); istyle = *(DWORD *)(q + 4);
            x = q[6]; y = q[7]; cx = q[8]; cy = q[9]; id = *(DWORD *)(q + 10);
            q += 12;
        } else {
            istyle = *(DWORD *)q; iex = *(DWORD *)(q + 2);
            x = q[4]; y = q[5]; cx = q[6]; cy = q[7]; id = q[8];
            q += 9;
        }
        wchar_t icls[64], itext[256];
        q = sz_or_ord(q, icls, 64);
        q = sz_or_ord(q, itext, 256);
        WORD extra = *q++;
        q = (const WORD *)((const BYTE *)q + extra);
        out("t  item id %ld class \"%ls\" text \"%ls\" at %d %d size %d %d style 0x%08lx ex 0x%08lx\n", (long)(int)id, icls, itext, x, y, cx, cy, istyle, iex);
    }
    return TRUE;
}

/* ── The child: a known user's default credentials (#1006) ── */

static void child(const char *path)
{
    FILE *file = fopen(path, "w");
    start_server(1, file);
    wchar_t user[128], computer[128];
    DWORD n = 128;
    GetUserNameW(user, &n);
    n = 128;
    GetComputerNameW(computer, &n);
    LPWSTR group = NULL;
    NETSETUP_JOIN_STATUS status;
    NetGetJoinInformation(NULL, &group, &status);
    out("whoami user %ls computer %ls workgroup %ls join %d\n", user, computer, group ? group : L"", (int)status);
    if (group) NetApiBufferFree(group);
    winhttp_rounds();
    round_default("wininet negotiate default, spnego", L"localhost", "WWW-Authenticate: Negotiate\r\n");
    out("done\n");
    fclose(file);
}

static void as_new_user(const char *self)
{
    USER_INFO_1 ui = {};
    ui.usri1_name = (LPWSTR)L"otw1006";
    ui.usri1_password = (LPWSTR)L"Otw-1006-pass!x";
    ui.usri1_priv = USER_PRIV_USER;
    ui.usri1_flags = UF_SCRIPT | UF_DONT_EXPIRE_PASSWD;
    out("NetUserAdd %lu\n", NetUserAdd(NULL, 1, (BYTE *)&ui, NULL));
    SECURITY_ATTRIBUTES sa = {sizeof sa};
    ConvertStringSecurityDescriptorToSecurityDescriptorW(L"D:(A;OICI;GA;;;WD)", SDDL_REVISION_1, &sa.lpSecurityDescriptor, NULL);
    CreateDirectoryW(L"C:\\otw1006", &sa);
    wchar_t exe[MAX_PATH];
    GetModuleFileNameW(NULL, exe, MAX_PATH);
    if (!CopyFileW(exe, L"C:\\otw1006\\auth1005.exe", FALSE))
        out("copy failed %lu\n", GetLastError());
    STARTUPINFOW si = {sizeof si};
    PROCESS_INFORMATION pi;
    wchar_t command[] = L"C:\\otw1006\\auth1005.exe child C:\\otw1006\\child.txt";
    if (!CreateProcessWithLogonW(L"otw1006", L".", L"Otw-1006-pass!x", LOGON_WITH_PROFILE, NULL, command, CREATE_NO_WINDOW, NULL,
                                 L"C:\\otw1006", &si, &pi)) {
        out("CreateProcessWithLogonW failed %lu\n", GetLastError());
        return;
    }
    DWORD waited = WaitForSingleObject(pi.hProcess, 180000);
    DWORD code = 0;
    GetExitCodeProcess(pi.hProcess, &code);
    out("child waited %lu exit %lu\n", waited, code);
    if (waited != WAIT_OBJECT_0) TerminateProcess(pi.hProcess, 1);
    FILE *file = fopen("C:\\otw1006\\child.txt", "r");
    char line[8192];
    while (file && fgets(line, sizeof line, file))
        out("child %s", line);
    if (file) fclose(file);
    (void)self;
}

static LRESULT CALLBACK main_proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp)
{
    return DefWindowProcW(hwnd, msg, wp, lp);
}

/* ── Rounds each in a process of its own (#1005's second run): WinINet
 * keeps the credentials that worked for the process, so one round's
 * would answer the next. ── */

/* A server's Basic with InternetConnect's credentials, then a new
 * session to it with none: are they kept for the process? */
static void round_server_cache(void)
{
    HINTERNET inet, connect, request;
    out("r server basic connect credentials, then a new session\n");
    challenge = "WWW-Authenticate: Basic realm=\"otw1005\"\r\n";
    inet = InternetOpenW(L"auth1005", INTERNET_OPEN_TYPE_DIRECT, NULL, NULL, 0);
    connect = InternetConnectW(inet, L"localhost", port, L"Domain\\User", L"SecREt01", INTERNET_SERVICE_HTTP, 0, 0);
    request = HttpOpenRequestW(connect, L"GET", L"/dir/a", NULL, NULL, NULL, INTERNET_FLAG_RELOAD | INTERNET_FLAG_NO_CACHE_WRITE, 0);
    inet_send(request);
    InternetCloseHandle(request);
    out("= same connect, another path\n");
    request = HttpOpenRequestW(connect, L"GET", L"/dir/b", NULL, NULL, NULL, INTERNET_FLAG_RELOAD | INTERNET_FLAG_NO_CACHE_WRITE, 0);
    inet_send(request);
    InternetCloseHandle(request);
    InternetCloseHandle(connect);
    InternetCloseHandle(inet);
    out("= new session, no credentials\n");
    inet = InternetOpenW(L"auth1005", INTERNET_OPEN_TYPE_DIRECT, NULL, NULL, 0);
    connect = InternetConnectW(inet, L"localhost", port, NULL, NULL, INTERNET_SERVICE_HTTP, 0, 0);
    request = HttpOpenRequestW(connect, L"GET", L"/dir/a", NULL, NULL, NULL, INTERNET_FLAG_RELOAD | INTERNET_FLAG_NO_CACHE_WRITE, 0);
    inet_send(request);
    InternetCloseHandle(request);
    out("= new session, other folder\n");
    request = HttpOpenRequestW(connect, L"GET", L"/other", NULL, NULL, NULL, INTERNET_FLAG_RELOAD | INTERNET_FLAG_NO_CACHE_WRITE, 0);
    inet_send(request);
    InternetCloseHandle(request);
    InternetCloseHandle(connect);
    InternetCloseHandle(inet);
}

/* A proxy round, then a new request on a new session with none. */
static void round_proxy_then(const char *label, int secure, int where, const char *headers)
{
    round_proxy(label, secure, where, headers);
    if (secure) return;
    proxy = 1;
    challenge = headers;
    wchar_t list[64];
    swprintf(list, 64, L"127.0.0.1:%u", port);
    out("= new session, no credentials\n");
    HINTERNET inet = InternetOpenW(L"auth1005", INTERNET_OPEN_TYPE_PROXY, list, NULL, 0);
    HINTERNET connect = InternetConnectW(inet, L"example.test", 80, NULL, NULL, INTERNET_SERVICE_HTTP, 0, 0);
    HINTERNET request = HttpOpenRequestW(connect, L"GET", L"/q", NULL, NULL, NULL, INTERNET_FLAG_RELOAD | INTERNET_FLAG_NO_CACHE_WRITE, 0);
    inet_send(request);
    InternetCloseHandle(request);
    InternetCloseHandle(connect);
    InternetCloseHandle(inet);
    proxy = 0;
}

static void isolated(int n)
{
    const char *both = "Proxy-Authenticate: NTLM\r\nProxy-Authenticate: Basic realm=\"proxy\"\r\n";
    const char *basic = "Proxy-Authenticate: Basic realm=\"proxy\"\r\n";
    const char *negotiate = "Proxy-Authenticate: Negotiate\r\n";
    const char *realm = "WWW-Authenticate: Basic realm=\"otw1005\"\r\n";
    const DWORD all = FLAGS_ERROR_UI_FILTER_FOR_ERRORS | FLAGS_ERROR_UI_FLAGS_CHANGE_OPTIONS | FLAGS_ERROR_UI_FLAGS_GENERATE_DATA;
    if (n >= 20) {
        WNDCLASSW wc = {};
        wc.lpfnWndProc = main_proc;
        wc.hInstance = GetModuleHandleW(NULL);
        wc.lpszClassName = L"auth1005";
        RegisterClassW(&wc);
        main_window = CreateWindowW(L"auth1005", L"auth1005", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 400, 300, NULL, NULL, wc.hInstance, NULL);
        SetForegroundWindow(main_window);
        pump(500);
    }
    switch (n) {
    case 1: round_proxy_then("i proxy http request options, ntlm basic", 0, 1, both); break;
    case 2: round_proxy_then("i proxy http request options, basic", 0, 1, basic); break;
    case 3: round_proxy_then("i proxy http connect options, ntlm basic", 0, 2, both); break;
    case 4: round_proxy_then("i proxy http none, basic", 0, 0, basic); break;
    case 5: round_proxy_then("i proxy https request options, ntlm basic", 1, 1, both); break;
    case 6: round_proxy_then("i proxy https request options, basic", 1, 1, basic); break;
    case 7: round_proxy_then("i proxy http request options, negotiate", 0, 1, negotiate); break;
    case 8: round_proxy_then("i proxy http none, negotiate", 0, 0, negotiate); spnego = 0; break;
    case 9: spnego = 1; round_proxy_then("i proxy http none, negotiate spnego", 0, 0, negotiate); spnego = 0; break;
    case 10: round_proxy_then("i proxy https none, ntlm basic", 1, 0, both); break;
    case 11: round_server_cache(); break;
    case 12: winhttp_proxy_rounds(); break;
    case 20: round_dialog("i dialog basic, incorrect password, typed", realm, 0, L"/d1", ERROR_INTERNET_INCORRECT_PASSWORD, all, TYPE_IN, 1); break;
    case 21: round_dialog("i dialog basic, success code, typed", realm, 0, L"/d2", ERROR_SUCCESS, all, TYPE_IN, 1); break;
    case 22: round_dialog("i dialog basic, flags 0, typed", realm, 0, L"/d3", ERROR_INTERNET_INCORRECT_PASSWORD, 0, TYPE_IN, 1); break;
    case 23: round_dialog("i dialog basic, no change options, typed", realm, 0, L"/d4", ERROR_INTERNET_INCORRECT_PASSWORD,
                          FLAGS_ERROR_UI_FILTER_FOR_ERRORS | FLAGS_ERROR_UI_FLAGS_GENERATE_DATA, TYPE_IN, 1); break;
    case 24: round_dialog("i dialog proxy basic, typed", basic, 1, L"/d5", ERROR_INTERNET_INCORRECT_PASSWORD, all, TYPE_IN, 1); break;
    case 25: dialog_host = L"127.0.0.1";
             round_dialog("i dialog ntlm 127.0.0.1, typed", "WWW-Authenticate: NTLM\r\n", 0, L"/d6", ERROR_INTERNET_INCORRECT_PASSWORD, all, TYPE_IN, 1); break;
    case 26: round_dialog("i dialog basic, escape", realm, 0, L"/d7", ERROR_INTERNET_INCORRECT_PASSWORD, all, ESCAPE, 1); break;
    case 27: round_dialog("i dialog proxy basic, success code, typed", basic, 1, L"/d8", ERROR_SUCCESS, all, TYPE_IN, 1); break;
    case 29: round_dialog("i dialog basic, typed, then a second request on the connect handle", realm, 0, L"/d10", ERROR_INTERNET_INCORRECT_PASSWORD, all, TYPE_IN, 1);
             break;
    case 28: dialog_host = L"127.0.0.1";
             round_dialog("i dialog negotiate 127.0.0.1, typed", "WWW-Authenticate: Negotiate\r\n", 0, L"/d9", ERROR_INTERNET_INCORRECT_PASSWORD, all, TYPE_IN, 1); break;
    }
    out("i done %d\n", n);
}

static void spawn_isolated(int n)
{
    wchar_t exe[MAX_PATH], command[MAX_PATH + 32];
    GetModuleFileNameW(NULL, exe, MAX_PATH);
    swprintf(command, MAX_PATH + 32, L"\"%ls\" round %d", exe, n);
    STARTUPINFOW si = {sizeof si};
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
    si.hStdError = GetStdHandle(STD_ERROR_HANDLE);
    si.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
    PROCESS_INFORMATION pi;
    if (!CreateProcessW(NULL, command, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        out("spawn %d failed %lu\n", n, GetLastError());
        return;
    }
    if (WaitForSingleObject(pi.hProcess, 90000) != WAIT_OBJECT_0) {
        out("round %d timed out\n", n);
        TerminateProcess(pi.hProcess, 1);
    }
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
}

int main(int argc, char **argv)
{
    if (argc > 2 && strcmp(argv[1], "child") == 0) {
        CoInitialize(NULL);
        child(argv[2]);
        return 0;
    }
    CoInitialize(NULL);
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_UNAWARE);
    our_pid = GetCurrentProcessId();
    if (argc > 2 && strcmp(argv[1], "round") == 0) {
        start_server(0, NULL);
        isolated(atoi(argv[2]));
        return 0;
    }
    if (argc > 1 && strcmp(argv[1], "third") == 0) {
        const int rounds[] = {12, 20, 23, 24, 25, 29};
        for (int n : rounds) spawn_isolated(n);
        out("done\n");
        return 0;
    }
    if (argc > 1 && strcmp(argv[1], "second") == 0) {
        const int rounds[] = {1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 20, 21, 22, 23, 24, 25, 26, 27, 28};
        for (int n : rounds) spawn_isolated(n);
        out("done\n");
        return 0;
    }
    start_server(0, NULL);
    {
        char name[256];
        struct addrinfo *found = NULL, *at;
        OSVERSIONINFOW v = {sizeof v};
#pragma warning(suppress : 4996)
        GetVersionExW(&v);
        out("windows %lu.%lu.%lu\n", v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber);
        gethostname(name, sizeof name);
        if (!getaddrinfo(name, NULL, NULL, &found)) {
            for (at = found; at; at = at->ai_next)
                if (at->ai_family == AF_INET) {
                    unsigned char *b = (unsigned char *)&((struct sockaddr_in *)at->ai_addr)->sin_addr;
                    swprintf(ip, 64, L"%u.%u.%u.%u", b[0], b[1], b[2], b[3]);
                    break;
                }
            freeaddrinfo(found);
        }
        swprintf(name_w, 256, L"%S", name);
        swprintf(dotted, 300, L"%S.", name);
        out("host %s ip %ls\n", name, ip);
    }

    /* Zones. */
    const wchar_t *hosts[] = {L"localhost", L"127.0.0.1", ip, name_w, dotted, L"example.test", L"intranet"};
    for (const wchar_t *h : hosts) print_zone(h);

    /* WinINet's default credentials to a server. */
    const wchar_t *servers[] = {L"localhost", L"127.0.0.1", ip, name_w, dotted};
    for (const wchar_t *h : servers) round_default("default ntlm", h, "WWW-Authenticate: NTLM\r\n");
    round_default("default negotiate, spnego refused", L"localhost", "WWW-Authenticate: Negotiate\r\n");
    spnego = 1;
    round_default("default negotiate, spnego", L"localhost", "WWW-Authenticate: Negotiate\r\n");
    spnego = 0;
    round_default("default basic ntlm", L"localhost", "WWW-Authenticate: Basic realm=\"x\"\r\nWWW-Authenticate: NTLM\r\n");
    round_default("default ntlm basic", L"localhost", "WWW-Authenticate: NTLM\r\nWWW-Authenticate: Basic realm=\"x\"\r\n");
    round_default("default basic", L"localhost", "WWW-Authenticate: Basic realm=\"x\"\r\n");

    /* A proxy's 407. */
    const char *both = "Proxy-Authenticate: NTLM\r\nProxy-Authenticate: Basic realm=\"proxy\"\r\n";
    const char *basic = "Proxy-Authenticate: Basic realm=\"proxy\"\r\n";
    const char *ntlm = "Proxy-Authenticate: NTLM\r\n";
    round_proxy("proxy http none, ntlm basic", 0, 0, both);
    round_proxy("proxy http none, ntlm", 0, 0, ntlm);
    round_proxy("proxy http none, basic", 0, 0, basic);
    round_proxy("proxy http request options, ntlm basic", 0, 1, both);
    round_proxy("proxy http request options, basic", 0, 1, basic);
    round_proxy("proxy http connect options, ntlm basic", 0, 2, both);
    round_proxy("proxy http session options, ntlm basic", 0, 3, both);
    round_proxy("proxy https request options, ntlm basic", 1, 1, both);
    round_proxy("proxy https request options, basic", 1, 1, basic);
    round_proxy("proxy https none, basic", 1, 0, basic);

    /* InternetErrorDlg. */
    WNDCLASSW wc = {};
    wc.lpfnWndProc = main_proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"auth1005";
    RegisterClassW(&wc);
    main_window = CreateWindowW(L"auth1005", L"auth1005", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 400, 300, NULL, NULL, wc.hInstance, NULL);
    pump(500);
    const char *realm = "WWW-Authenticate: Basic realm=\"otw1005\"\r\n";
    const DWORD all = FLAGS_ERROR_UI_FILTER_FOR_ERRORS | FLAGS_ERROR_UI_FLAGS_CHANGE_OPTIONS | FLAGS_ERROR_UI_FLAGS_GENERATE_DATA;
    round_dialog("dialog basic, incorrect password, typed", realm, 0, L"/d1", ERROR_INTERNET_INCORRECT_PASSWORD, all, TYPE_IN, 1);
    round_dialog("dialog basic, success code, typed", realm, 0, L"/d2", ERROR_SUCCESS, all, TYPE_IN, 1);
    round_dialog("dialog basic, escape", realm, 0, L"/d3", ERROR_INTERNET_INCORRECT_PASSWORD, all, ESCAPE, 1);
    round_dialog("dialog 200, success code", realm, 0, L"/open", ERROR_SUCCESS, all, ESCAPE, 1);
    round_dialog("dialog 200, incorrect password", realm, 0, L"/open", ERROR_INTERNET_INCORRECT_PASSWORD, all, ESCAPE, 1);
    round_dialog("dialog basic, no ui", realm, 0, L"/d4", ERROR_INTERNET_INCORRECT_PASSWORD, all | FLAGS_ERROR_UI_FLAGS_NO_UI, ESCAPE, 1);
    round_dialog("dialog basic, null window", realm, 0, L"/d5", ERROR_INTERNET_INCORRECT_PASSWORD, all, ESCAPE, 0);
    round_dialog("dialog basic, no change options, typed", realm, 0, L"/d6", ERROR_INTERNET_INCORRECT_PASSWORD,
                 FLAGS_ERROR_UI_FILTER_FOR_ERRORS | FLAGS_ERROR_UI_FLAGS_GENERATE_DATA, TYPE_IN, 1);
    round_dialog("dialog basic, flags 0, typed", realm, 0, L"/d7", ERROR_INTERNET_INCORRECT_PASSWORD, 0, TYPE_IN, 1);
    round_dialog("dialog proxy basic, typed", basic, 1, L"/d8", ERROR_INTERNET_INCORRECT_PASSWORD, all, TYPE_IN, 1);
    round_dialog("dialog ntlm ip, typed", "WWW-Authenticate: NTLM\r\n", 0, L"/d9", ERROR_INTERNET_INCORRECT_PASSWORD, all, TYPE_IN, 1);
    round_dialog("dialog digest, typed", "WWW-Authenticate: Digest realm=\"otw1005\", nonce=\"abc\", qop=\"auth\"\r\n", 0, L"/d10",
                 ERROR_INTERNET_INCORRECT_PASSWORD, all, TYPE_IN, 1);

    /* The templates. */
    HMODULE wininet = LoadLibraryExW(L"wininet.dll", NULL, LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE);
    if (wininet) EnumResourceNamesW(wininet, MAKEINTRESOURCEW(5), each_dialog, 0);
    else out("t no wininet.dll %lu\n", GetLastError());

    /* As the runner's user, then as a new one. */
    winhttp_rounds();
    as_new_user(argv[0]);
    out("done\n");
    return 0;
}
