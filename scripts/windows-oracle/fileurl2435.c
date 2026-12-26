/* fileurl2435.c: what ShellExecuteA/W and ShellExecuteExA/W do with file:
 * URLs (#2435), and what SHLWAPI's conversions make of them.
 *
 * Every call is made in a process of its own (a copy of the probe that goes
 * through the same cases to its one). The files opened have extensions of
 * the probe's own, registered for a copy of it (r35ok.exe), which writes
 * its command line down; the command lines of an OpenWith.exe or a browser
 * that a call starts are read, and those processes ended.
 *
 *   cl /nologo /W3 fileurl2435.c shell32.lib advapi32.lib user32.lib ole32.lib shlwapi.lib
 *   fileurl2435.exe            (makes C:\r35w, its own folder)
 *
 * What it makes, and removes again: the folder C:\r35w and keys named
 * .r35* and r35* under HKEY_CURRENT_USER\Software\Classes.
 */
#define _CRT_SECURE_NO_WARNINGS
#define UNICODE
#include <windows.h>
#include <shellapi.h>
#include <shlwapi.h>
#include <objbase.h>
#include <tlhelp32.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define WORK L"C:\\r35w"
#define CLASSES L"Software\\Classes\\"
#define STARTED WORK L"\\r35started.txt"
#define UNTOUCHED 4660
#define MARK 0xCC

static WCHAR self[MAX_PATH];
static int only_case, only_function;
static HANDLE answer;

/* Text in quotes: what is not printable ASCII as \uXXXX (one unit) or, of
 * an A function, \xXX. */
static void quote_w(char *to, const WCHAR *text)
{
    if (!text) { strcpy(to, "NULL"); return; }
    *to++ = '"';
    for (; *text; text++) {
        if (*text >= 32 && *text < 127) *to++ = (char)*text;
        else to += sprintf(to, "\\u%04X", *text);
    }
    strcpy(to, "\"");
}

static void quote_a(char *to, const char *text)
{
    *to++ = '"';
    for (; *text; text++) {
        if (*text >= 32 && *text < 127) *to++ = *text;
        else to += sprintf(to, "\\x%02X", (unsigned char)*text);
    }
    strcpy(to, "\"");
}

/* `text` in the ANSI code page; NULL when it does not fit in it. */
static const char *ansi(const WCHAR *text, char *to, int size)
{
    BOOL lost = FALSE;
    if (!text) return NULL;
    WideCharToMultiByte(CP_ACP, WC_NO_BEST_FIT_CHARS, text, -1, to, size, NULL, &lost);
    return lost ? NULL : to;
}

/* ---- the watcher: boxes of this process, calls that do not return ---- */
static volatile LONG boxes, calling;
static WCHAR box_title[600];

static void tell(const char *text)
{
    DWORD wrote;
    WriteFile(answer, text, (DWORD)strlen(text), &wrote, NULL);
}

static BOOL CALLBACK top(HWND w, LPARAM p)
{
    DWORD pid;
    WCHAR kind[64] = L"";
    (void)p;
    GetWindowThreadProcessId(w, &pid);
    if (pid != GetCurrentProcessId() || !IsWindowVisible(w)) return TRUE;
    GetClassNameW(w, kind, 64);
    if (wcscmp(kind, L"#32770")) return TRUE;
    if (!boxes) {
        SendMessageTimeoutW(w, WM_GETTEXT, 600, (LPARAM)box_title, SMTO_ABORTIFHUNG, 500, NULL);
        InterlockedIncrement(&boxes);
    }
    PostMessageW(w, WM_COMMAND, IDOK, 0);
    PostMessageW(w, WM_CLOSE, 0, 0);
    return TRUE;
}

/* ---- what a call starts ---- */
typedef LONG (NTAPI *QUERY)(HANDLE, int, void *, ULONG, ULONG *);
typedef struct { USHORT length, room; WCHAR *text; } COUNTED;

static DWORD known[4096];
static int known_count;
static WCHAR other[2000];

static int one_of(const WCHAR *name)
{
    return !_wcsicmp(name, L"OpenWith.exe") || !_wcsicmp(name, L"msedge.exe");
}

/* Notes the processes there are, or takes the command line of a new one of
 * `one_of` and ends all of those. */
static void processes(int note)
{
    HANDLE all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    PROCESSENTRY32W entry;
    static BYTE raw[70000];
    QUERY query = (QUERY)GetProcAddress(GetModuleHandleW(L"ntdll.dll"), "NtQueryInformationProcess");
    int i;
    entry.dwSize = sizeof entry;
    if (note) known_count = 0;
    if (Process32FirstW(all, &entry)) do {
        HANDLE one;
        if (note) {
            if (known_count < 4096) known[known_count++] = entry.th32ProcessID;
            continue;
        }
        for (i = 0; i < known_count && known[i] != entry.th32ProcessID; i++) ;
        if (i < known_count || !one_of(entry.szExeFile)) continue;
        one = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, FALSE, entry.th32ProcessID);
        if (!one) continue;
        /* 60: ProcessCommandLineInformation */
        if (!other[0]) {
            COUNTED *line = (COUNTED *)raw;
            memset(raw, 0, sizeof raw);
            wcscpy(other, entry.szExeFile);
            if (query(one, 60, raw, sizeof raw - 2, NULL) >= 0 && line->text) {
                if (wcsstr(line->text, L"--type=")) other[0] = 0;
                else { wcscat(other, L" "); wcsncat(other, line->text, 1800); }
            }
        }
        TerminateProcess(one, 1);
        CloseHandle(one);
    } while (Process32NextW(all, &entry));
    CloseHandle(all);
}

/* A folder window: its title, and closed. */
static WCHAR folder_title[300];

static BOOL CALLBACK folder(HWND w, LPARAM p)
{
    WCHAR kind[64] = L"";
    int i;
    (void)p;
    GetClassNameW(w, kind, 64);
    if (wcscmp(kind, L"CabinetWClass") || !IsWindowVisible(w)) return TRUE;
    Sleep(500);
    SendMessageTimeoutW(w, WM_GETTEXT, 300, (LPARAM)folder_title, SMTO_ABORTIFHUNG, 1000, NULL);
    PostMessageW(w, WM_CLOSE, 0, 0);
    for (i = 0; i < 20 && IsWindow(w); i++) Sleep(100);
    return TRUE;
}

/* The helper's note of its command line. */
static int started(char *to)
{
    FILE *f = _wfopen(STARTED, L"rb");
    size_t n;
    if (!f) return 0;
    n = fread(to, 1, 3000, f);
    to[n] = 0;
    fclose(f);
    return n > 0;
}

static DWORD WINAPI watcher(void *p)
{
    int waited;
    (void)p;
    for (waited = 0; ; waited++) {
        Sleep(100);
        if (!calling) return 0;
        EnumWindows(top, 0);
        if (waited > 400) {
            char text[5000] = " waits ";
            processes(0);
            quote_w(text + 7, other);
            tell(text);
            ExitProcess(9);
        }
    }
}

static const char *functions[] = { "A", "W", "ExA", "ExW", "ExW-ui" };

/* The call `only_function` of one case. */
static void one_call(const WCHAR *verb, const WCHAR *file, const WCHAR *directory)
{
    char v[600], f[1200], d[600], text[9000], what[3100];
    const char *va = ansi(verb, v, 600), *fa = ansi(file, f, 1200), *da = ansi(directory, d, 600);
    int is_wide = only_function & 1 || only_function == 4, ok = -1, i, success;
    INT_PTR value;
    DWORD error;
    HANDLE process = NULL;
    if (!is_wide && file && !fa) { tell(" none"); return; }
    DeleteFileW(STARTED);
    processes(1);
    calling = 1;
    CloseHandle(CreateThread(NULL, 0, watcher, NULL, 0, NULL));
    if (only_function < 2) {
        SetLastError(UNTOUCHED);
        value = is_wide ? (INT_PTR)ShellExecuteW(NULL, verb, file, NULL, directory, SW_SHOWNORMAL)
                        : (INT_PTR)ShellExecuteA(NULL, va, fa, NULL, da, SW_SHOWNORMAL);
        error = GetLastError();
    } else {
        SHELLEXECUTEINFOW info;
        memset(&info, 0, sizeof info);
        info.cbSize = sizeof info;
        info.fMask = SEE_MASK_NOCLOSEPROCESS | (only_function == 4 ? 0 : SEE_MASK_FLAG_NO_UI);
        info.lpVerb = is_wide ? verb : (const WCHAR *)va;
        info.lpFile = is_wide ? file : (const WCHAR *)fa;
        info.lpDirectory = is_wide ? directory : (const WCHAR *)da;
        info.nShow = SW_SHOWNORMAL;
        info.hInstApp = (HINSTANCE)(INT_PTR)30;
        SetLastError(UNTOUCHED);
        ok = is_wide ? ShellExecuteExW(&info) : ShellExecuteExA((SHELLEXECUTEINFOA *)&info);
        error = GetLastError();
        value = (INT_PTR)info.hInstApp;
        process = info.hProcess;
    }
    calling = 0;
    success = ok < 0 ? value > 32 : ok;
    sprintf(text, " %d", value > 32 ? 42 : (int)value);
    if (ok >= 0 && (ok != 0) != (value > 32)) sprintf(text + strlen(text), " ok=%d", ok);
    if (!success) sprintf(text + strlen(text), " %lu", error);
    what[0] = 0;
    for (i = 0; success && i < 50 && !what[0]; i++) {
        Sleep(100);
        if (started(what)) break;
        processes(0);
        if (other[0]) quote_w(what, other);
        else {
            EnumWindows(folder, 0);
            if (folder_title[0]) { strcpy(what, "folder "); quote_w(what + 7, folder_title); }
        }
    }
    if (success) { strcat(text, " "); strcat(text, what[0] ? what : "nothing seen"); }
    if (process && !started(what)) strcat(text, " (process)");
    if (!process && success && only_function > 1 && started(what)) strcat(text, " (no process)");
    if (boxes) { strcat(text, " box "); quote_w(text + strlen(text), box_title); }
    tell(text);
    Sleep(200);
    processes(0);
}

/* One case through every function; the answers that are the same once. */
static void execute(const WCHAR *verb, const WCHAR *file, const WCHAR *directory)
{
    static int number;
    static char answers[5][9100], text[9000];
    HANDLE from, to;
    SECURITY_ATTRIBUTES inherit = { sizeof inherit, NULL, TRUE };
    int i, n;
    number++;
    if (only_case) {
        if (number != only_case) return;
        one_call(verb, file, directory);
        ExitProcess(0);
    }
    quote_w(text, verb);
    printf("run %s ", text);
    quote_w(text, file);
    printf("%s", text);
    if (directory) { quote_w(text, directory); printf(" in %s", text); }
    printf(" ->");
    fflush(stdout);
    for (i = 0; i < 5; i++) {
        STARTUPINFOW si;
        PROCESS_INFORMATION pi;
        WCHAR line[MAX_PATH + 40];
        DWORD got = 0, more;
        memset(&si, 0, sizeof si);
        si.cb = sizeof si;
        si.dwFlags = STARTF_USESTDHANDLES;
        CreatePipe(&from, &to, &inherit, 60000);
        SetHandleInformation(from, HANDLE_FLAG_INHERIT, 0);
        si.hStdOutput = to;
        swprintf(line, MAX_PATH + 40, L"\"%s\" %d %d", self, number, i);
        if (!CreateProcessW(self, line, NULL, NULL, TRUE, 0, NULL, WORK, &si, &pi)) { printf(" (no copy: %lu)", GetLastError()); exit(4); }
        CloseHandle(to);
        if (WaitForSingleObject(pi.hProcess, 60000)) TerminateProcess(pi.hProcess, 9);
        /* (What the call started may have the pipe too: no reading to its end.) */
        while (PeekNamedPipe(from, NULL, 0, NULL, &more, NULL) && more && got < 9000 && ReadFile(from, answers[i] + got, 9000 - got, &more, NULL)) got += more;
        answers[i][got] = 0;
        if (!got) strcpy(answers[i], " ended");
        CloseHandle(from);
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
    for (i = 0; i < 5; i++) {
        for (n = 0; n < i && strcmp(answers[n], answers[i]); n++) ;
        if (n < i) continue;
        printf("%s", i ? " |" : "");
        for (n = i; n < 5; n++) if (!strcmp(answers[n], answers[i])) printf("%s%s", n == i ? " " : ",", functions[n]);
        printf(":%s", answers[i]);
    }
    printf("\n");
    fflush(stdout);
}

/* ---- the conversions ---- */
typedef HRESULT (WINAPI *CONVERT_W)(const WCHAR *, WCHAR *, DWORD *, DWORD);
typedef HRESULT (WINAPI *CONVERT_A)(const char *, char *, DWORD *, DWORD);

/* `HRESULT LENGTH "TEXT"`; the text `untouched` or `empty`. */
static void convert(CONVERT_W to_w, CONVERT_A to_a, const WCHAR *text, DWORD room, int no_buffer, char *w, char *a)
{
    WCHAR out[2400];
    char outa[2400], in[2400];
    DWORD size = room;
    HRESULT hr;
    memset(out, MARK, sizeof out);
    out[2399] = 0;
    hr = to_w(text, no_buffer ? NULL : out, &size, 0);
    w += sprintf(w, "%08lx %lu ", hr, size);
    if (out[0] == MARK * 257) strcpy(w, "untouched"); else quote_w(w, out);
    memset(outa, MARK, sizeof outa);
    outa[2399] = 0;
    size = room;
    if (text && !ansi(text, in, sizeof in)) { strcpy(a, "none"); return; }
    hr = to_a(text ? in : NULL, no_buffer ? NULL : outa, &size, 0);
    a += sprintf(a, "%08lx %lu ", hr, size);
    if (outa[0] == (char)MARK && outa[1] == (char)MARK) strcpy(a, "untouched"); else quote_a(a, outa);
}

static void both(const char *w, const char *a)
{
    if (strcmp(w, a)) printf("W %s | A %s", w, a); else printf("%s", w);
}

static void url(const WCHAR *text, DWORD room, int no_buffer)
{
    char name[7000], w[9000], a[9000], in[2400];
    int kind, is_w = 0, is_a = 0;
    if (only_case) return;
    quote_w(name, text);
    printf("url %s", name);
    if (room != 2000 || no_buffer) printf(" room %lu%s", room, no_buffer ? " NULL" : "");
    convert(PathCreateFromUrlW, PathCreateFromUrlA, text, room, no_buffer, w, a);
    printf(" -> ");
    both(w, a);
    if (text && room == 2000 && !no_buffer) {
        const char *narrow = ansi(text, in, sizeof in);
        for (kind = 0; kind < 8; kind++) {
            is_w |= (UrlIsW(text, kind) != 0) << kind;
            is_a |= (narrow && UrlIsA(narrow, kind)) << kind;
        }
        sprintf(w, "is %02x url %d", is_w, PathIsURLW(text));
        if (narrow) sprintf(a, "is %02x url %d", is_a, PathIsURLA(narrow)); else strcpy(a, w);
        printf(" | ");
        both(w, a);
    }
    printf("\n");
}

static void path(const WCHAR *text, DWORD room, int no_buffer)
{
    char name[7000], w[9000], a[9000];
    if (only_case) return;
    quote_w(name, text);
    printf("path %s", name);
    if (room != 2000 || no_buffer) printf(" room %lu%s", room, no_buffer ? " NULL" : "");
    convert(UrlCreateFromPathW, UrlCreateFromPathA, text, room, no_buffer, w, a);
    printf(" -> ");
    both(w, a);
    printf("\n");
}

/* What the .NET Framework's loader calls beside the conversions, with
 * characters that are not ASCII: `NAME FLAGS "TEXT" -> HRESULT "RESULT"`. */
static void others(void)
{
    static const WCHAR *texts[] = {
        L"C:\\\x00e9 \x017c\x20ac%.txt", L"file:///C:/\x00e9 \x017c\x20ac%.txt", L"http://h/\x00e9 \x017c\x20ac%.txt", L"file:///C:/%C3%A9%E9%20%C5%BC", L"http://h/%C3%A9%E9%20%C5%BC",
        L"C:\\a#b?c%41&[d].txt", L"C:\\g.html#p", L"file:///C:/a#b?c%41&[d].txt",
    };
    static const DWORD flags[] = { 0, URL_ESCAPE_UNSAFE, URL_ESCAPE_SPACES_ONLY, URL_UNESCAPE, URL_FILE_USE_PATHURL, URL_ESCAPE_PERCENT, 0x40000 };
    WCHAR out[400], in[400];
    char name[800], text[2000];
    DWORD size;
    HRESULT hr;
    int i, f;
    printf("== others\n");
    for (i = 0; i < sizeof texts / sizeof *texts; i++) for (f = 0; f < 7; f++) {
        quote_w(name, texts[i]);
        out[0] = 0; size = 400;
        hr = UrlCanonicalizeW(texts[i], out, &size, flags[f]);
        quote_w(text, out);
        printf("UrlCanonicalize %08lx %s -> %08lx %s\n", flags[f], name, hr, text);
        out[0] = 0; size = 400;
        hr = UrlEscapeW(texts[i], out, &size, flags[f]);
        quote_w(text, out);
        printf("UrlEscape %08lx %s -> %08lx %s\n", flags[f], name, hr, text);
        if (flags[f] && flags[f] != 0x40000) continue;
        out[0] = 0; size = 400;
        wcscpy(in, texts[i]);
        hr = UrlUnescapeW(in, out, &size, flags[f]);
        quote_w(text, out);
        printf("UrlUnescape %08lx %s -> %08lx %s\n", flags[f], name, hr, text);
    }
}

/* Every character from 1 to U+017F in a path, and every byte escaped in a
 * file URL: the ones changed, and to what. */
static void characters(void)
{
    WCHAR in[8] = L"C:\\a?b", out[80], coded[40];
    char ina[8], outa[80], text[300];
    int c;
    DWORD size;
    if (only_case) return;
    printf("== characters\nescaped");
    for (c = 1; c < 0x180; c++) {
        in[4] = (WCHAR)c;
        size = 80;
        UrlCreateFromPathW(in, out, &size, 0);
        if (out[12] != c || size != 14) { quote_w(text, out + 12); printf(" %X=%s", c, text); }
    }
    printf("\nescaped A");
    for (c = 1; c < 0x100; c++) {
        sprintf(ina, "C:\\a%cb", c);
        size = 80;
        UrlCreateFromPathA(ina, outa, &size, 0);
        if (outa[12] != (char)c || size != 14) { quote_a(text, outa + 12); printf(" %X=%s", c, text); }
    }
    printf("\ndecoded");
    for (c = 1; c < 0x100; c++) {
        swprintf(coded, 40, L"file:%%%02X", c);
        size = 80;
        PathCreateFromUrlW(coded, out, &size, 0);
        if (out[0] != c || size != 1) { quote_w(text, out); printf(" %X=%s", c, text); }
    }
    printf("\ndecoded A");
    for (c = 1; c < 0x100; c++) {
        sprintf(text, "file:%%%02X", c);
        size = 80;
        PathCreateFromUrlA(text, outa, &size, 0);
        if (outa[0] != (char)c || size != 1) { quote_a(text, outa); printf(" %X=%s", c, text); }
    }
    printf("\nas given");
    for (c = 1; c < 0x180; c++) {
        swprintf(coded, 40, L"file:a%cb", c);
        size = 80;
        PathCreateFromUrlW(coded, out, &size, 0);
        if (out[1] != c || size != 3) { quote_w(text, out); printf(" %X=%s", c, text); }
    }
    printf("\nas given A");
    for (c = 1; c < 0x100; c++) {
        sprintf(text, "file:a%cb", c);
        size = 80;
        PathCreateFromUrlA(text, outa, &size, 0);
        if (outa[1] != (char)c || size != 3) { quote_a(text, outa); printf(" %X=%s", c, text); }
    }
    printf("\n");
    others();
}

/* ---- what the cases need ---- */
static const WCHAR *documents[] = {
    L"a.r35ok", L"sp ace+b.r35ok", L"c%41.r35ok", L"cA.r35ok", L"d#e.r35ok", L"d.r35ok", L"\x00e9.r35ok", L"\x017c.r35ok", L"a.r35none", L"a.r35gone",
    L"g.html", L"g h.html", L"noext", L"r35dir\\in.r35ok", L"semi;x=1&y.r35ok",
};
static const WCHAR *keys[] = { L".r35ok", L"r35okfile", L".r35gone", L"r35gonefile" };

static void key(const WCHAR *name, const WCHAR *value)
{
    WCHAR at[600];
    HKEY k;
    swprintf(at, 600, CLASSES L"%s", name);
    if (RegCreateKeyExW(HKEY_CURRENT_USER, at, 0, NULL, 0, KEY_WRITE, NULL, &k, NULL)) { printf("(no key)\n"); return; }
    RegSetValueExW(k, NULL, 0, REG_SZ, (const BYTE *)value, 2 * (DWORD)wcslen(value) + 2);
    RegCloseKey(k);
}

static void in_work(WCHAR *to, const WCHAR *name)
{
    swprintf(to, MAX_PATH, WORK L"\\%s", name);
}

static void make(void)
{
    WCHAR at[MAX_PATH];
    int i;
    CreateDirectoryW(WORK L"\\r35dir", NULL);
    CreateDirectoryW(WORK L"\\r35 dir", NULL);
    CopyFileW(self, WORK L"\\r35ok.exe", FALSE);
    for (i = 0; i < sizeof documents / sizeof *documents; i++) {
        FILE *f;
        in_work(at, documents[i]);
        f = _wfopen(at, L"w");
        if (!f) { printf("(no file %d)\n", i); continue; }
        fprintf(f, "<p>nothing in particular\n");
        fclose(f);
    }
    key(L".r35ok", L"r35okfile");
    key(L"r35okfile\\shell\\open\\command", L"\"" WORK L"\\r35ok.exe\" open \"%1\"");
    key(L"r35okfile\\shell\\edit\\command", L"\"" WORK L"\\r35ok.exe\" edit %1");
    key(L"r35okfile\\shell\\print\\command", L"\"" WORK L"\\r35ok.exe\" print \"%L\"");
    key(L".r35gone", L"r35gonefile");
    key(L"r35gonefile\\shell\\open\\command", L"\"" WORK L"\\r35missing.exe\" \"%1\"");
}

static void unmake(void)
{
    WCHAR at[MAX_PATH];
    int i, n;
    for (i = 0; i < 4; i++) {
        swprintf(at, MAX_PATH, CLASSES L"%s", keys[i]);
        RegDeleteTreeW(HKEY_CURRENT_USER, at);
    }
    for (i = 0; i < sizeof documents / sizeof *documents; i++) { in_work(at, documents[i]); DeleteFileW(at); }
    DeleteFileW(STARTED);
    for (n = 0; n < 30 && !DeleteFileW(WORK L"\\r35ok.exe"); n++) Sleep(100);
    RemoveDirectoryW(WORK L"\\r35dir");
    RemoveDirectoryW(WORK L"\\r35 dir");
    SetCurrentDirectoryW(L"C:\\");
    if (!RemoveDirectoryW(WORK)) printf("(%s stays: %lu)\n", "C:\\r35w", GetLastError());
}

/* The copy a class or URL starts: its command line, whole, for the probe. */
static int helper(void)
{
    char text[3000];
    FILE *f;
    quote_w(text, GetCommandLineW());
    f = _wfopen(WORK L"\\r35new.txt", L"wb");
    if (!f) return 1;
    fwrite(text, 1, strlen(text), f);
    fclose(f);
    MoveFileExW(WORK L"\\r35new.txt", STARTED, MOVEFILE_REPLACE_EXISTING);
    return 0;
}

#define U L"C:/r35w/"

static const WCHAR *spellings[] = {
    L"file:///" U L"a.r35ok", L"file://localhost/" U L"a.r35ok", L"file://LOCALHOST/" U L"a.r35ok", L"file:" U L"a.r35ok",
    L"file:/" U L"a.r35ok", L"file://" U L"a.r35ok", L"file:////" U L"a.r35ok", L"file://///" U L"a.r35ok", L"FILE:///" U L"a.r35ok",
    L"file:///C|/r35w/a.r35ok", L"file:///C%3A/r35w/a.r35ok", L"file://C:\\r35w\\a.r35ok", L"file:///C:\\r35w\\a.r35ok",
    L"file:C:\\r35w\\a.r35ok", L"file:\\\\\\C:\\r35w\\a.r35ok", L"file:///C:/r35w%2Fa.r35ok", L"file:///C:/r35w%5Ca.r35ok",
    L"file:///" U L"r35dir/../a.r35ok", L"file:///" U L"./a.r35ok", L"file:///" U L"/a.r35ok", L"file:///" U L"r35dir/in.r35ok",
    L"file:///" U L"sp%20ace%2Bb.r35ok", L"file:///" U L"sp ace+b.r35ok", L"file:///" U L"sp%20ace+b.r35ok", L"file:///" U L"sp+ace%2Bb.r35ok",
    L"file:///" U L"c%2541.r35ok", L"file:///" U L"c%41.r35ok", L"file:///" U L"%61.r35ok", L"file:///" U L"a%2Er35ok", L"file:///" U L"a.r35ok%",
    L"file:///" U L"a.r35ok%2", L"file:///" U L"a.r35ok%zz", L"file:///" U L"a.r35ok%00b",
    L"file:///" U L"%C3%A9.r35ok", L"file:///" U L"%c3%a9.r35ok", L"file:///" U L"\x00e9.r35ok", L"file:///" U L"%E9.r35ok",
    L"file:///" U L"%C5%BC.r35ok", L"file:///" U L"\x017c.r35ok", L"file:///" U L"%F0%9F%98%80.r35ok", L"file:///" U L"\x00e9%C5%BC.r35ok",
    L"file:///" U L"a.r35ok?q=1", L"file:///" U L"a.r35ok#part", L"file:///" U L"a.r35ok?q=1#part", L"file:///" U L"a.r35ok#part?q",
    L"file:///" U L"a.r35ok?", L"file:///" U L"a.r35ok#", L"file:///" U L"d#e.r35ok", L"file:///" U L"d%23e.r35ok",
    L"file:///" U L"a.r35ok%3Fq=1", L"file:///" U L"sp%20ace%2Bb.r35ok#a%20b", L"file:///" U L"semi;x=1&y.r35ok",
    L"file:///" U L"g.html", L"file:///" U L"g.html#part", L"file:///" U L"g.html?q=1", L"file:///" U L"g.html?q=1#pa%20rt", L"file:///" U L"g%20h.html#part",
    U L"g.html#part", L"C:\\r35w\\g.html#part", L"C:\\r35w\\g.html?q=1",
    L"file:a.r35ok", L"file:///a.r35ok", L"file:./a.r35ok", L"a.r35ok#part",
    L"file:///C:/r35w", L"file:///" U, L"file:///" U L"r35dir", L"file:///" U L"r35dir/", L"file:///" U L"r35%20dir/", L"file:///" U L"r35dir#x", L"file:///" U L"r35dir/?x",
    L"file:///C:/", L"file:///C:", L"file:", L"file:/", L"file://", L"file:///", L"file://localhost", L"file://localhost/",
    L"file:///" U L"a.r35none", L"file:///" U L"noext", L"file:///" U L"a.r35gone", L"file:///" U L"r35ok.exe", L"file:///" U L"r35ok.exe?x#y", L"file:///" U L"r35ok",
    L"file:///" U L"missing.r35ok", L"file:///" U L"missing.r35none", L"file:///" U L"missing/x.r35ok", L"file:///" U L"missing/", L"file:///" U L"miss%20ing.r35ok#x",
    L"file:///Q:/x.r35ok", L"file:///Q:/", L"file://r35srv.invalid/share/x.r35ok", L"file://///r35srv.invalid/share/x.r35ok", L"file://r35srv.invalid/", L"file://r35srv.invalid",
};
#define COUNT(table) (int)(sizeof table / sizeof *table)

int main(void)
{
    static const WCHAR *verbs[] = { NULL, L"edit", L"print", L"r35verb", L"explore", L"runas" };
    static const WCHAR *verbed[] = {
        L"file:///" U L"a.r35ok", L"file:///" U L"sp%20ace%2Bb.r35ok", L"file:///" U L"a.r35ok#part", L"file:///" U L"a.r35none", L"file:///" U L"a.r35gone",
        L"file:///" U L"g.html#part", L"file:///" U L"r35dir", L"file:///" U L"r35ok.exe", L"file:///" U L"missing.r35ok",
    };
    static const WCHAR *paths[] = {
        L"C:\\r35w\\a.r35ok", L"C:\\sp ace+b.txt", L"C:\\c%41.txt", L"C:\\d#e?f.txt", L"C:\\a;b=c&d@e$f,g!h'i(j)k~l_m-n.txt", L"C:\\q[r]s{t}u^v`w.txt",
        L"C:\\a\"b<c>d|e*f.txt", L"C:\\\x00e9.txt", L"C:\\\x017c.txt", L"C:\\\xd83d\xde00.txt", L"C:/a/b.txt", L"C:\\a\\", L"C:\\", L"C:", L"C:a.txt", L"c:\\Lower.TXT",
        L"C:\\a\\..\\b.txt", L"C:\\a\\.\\b.txt", L"C:\\a\\\\b.txt", L" C:\\a.txt", L"C:\\a.txt ", L"\\\\server\\share\\a b.txt", L"\\\\server", L"\\\\server\\", L"//server/share/a", L"\\\\?\\C:\\a.txt",
        L"\\\\localhost\\c$\\a", L"a.txt", L"a b\\c.txt", L"\\a.txt", L"/a.txt", L"", L".", L"file:///C:/a b", L"file:C:\\a", L"http://h/a b", L"http:x", L"x:y", L"xy:z", L"mailto:a@b", L"C|\\a.txt",
        L"C:\\a%20b", L"C:\\a%", L"  C:\\a  b  ", L"\tC:\\a\t", L"\nC:\\a", L" file:///C:/a", L" a", L"\\\\localhost", L"\\\\localhost\\", L"\\\\LocalHost\\C:\\a", L"\\\\localhostx\\a", L"\\\\server\\share", L"\\\\server\\share\\", L"\\\\server\\\\share", L"\\\\\\server\\a", L"\\\\", L"\\", L"\\\\?\\UNC\\s\\h", L"\\\\.\\COM1", L"\\\\ser ver\\a", L"1:\\a", L"C:\\.", L"C:\\..", L"..", L"..\\a", L".\\a", L"a\\.", L"a\\..", L"a\\b\\..\\c", L"a\\.\\c", L"a/./c", L"\\a\\..\\b", L"C:.", L"\\\\s\\h\\..\\x", L"C:/a?b#c", L"a#b", L"a;b", L"a:b", L"ab:c", L"ab c:d", L"C:\\a:b", L"C:\\\x00e9\x017c.txt", L"C:\\\x0100", L"C:\\\x00ff\x0080",
        L"C:\\g.html#p", L"C:\\g.html#a b\\c", L"g.htm#p", L"C:\\g.html\\#p", L"C:\\a#b.html", L"C:\\x#g.html#p", L"C:\\g.xml#p", L"C:\\g.pdf#p", L"C:\\g.hta#p", L"C:\\g.txt#p", L"C:\\a?b#c?d#e f", L"C:\\a?b c/d\\e", L"C:\\a?%&[\x00e9", L"C:\\a#b?c#d", L"C:\\g.html?a#b", L"C:\\g.html#a?b", L"C:\\?", L"C:\\#", L"\\\\s\\g.html#p", L"\\\\s\\h?x#y",
        L"\\\\\\\\server\\a", L"\\\\\\\\\\server\\a", L"\\\\\\C:\\a", L"\\C:\\a", L"\\\\C:\\a", L"\\\\C:", L"\\\\s\\C:\\a", L"\\\\s\\.", L"\\\\s\\..", L"\\.", L"\\..", L"\\\\.", L"C:\\a\\.\\", L"\x00e9:\\a", L"\x0001" L"a\x0001", L"\ra\r", L"a\r\n\tb",
    };
    static const WCHAR *more[] = {
        L"", L"C:\\a.txt", L"\\\\server\\a", L"a.txt", L"http://h/a.txt", L"http:", L"http", L"https://h/", L"https://h/?q", L"mailto:a@b", L"shell:startup", L"about:blank", L"javascript:x", L"news:x", L"res://x/y", L"ftp://h/d/",
        L"r35none:x", L"r35none://x/", L"x:y", L"xy:z", L" file:///C:/a", L"\tfile:///C:/a", L"file:///C:/a ", L"\"file:///C:/a\"", L"<file:///C:/a>", L"URL:file:///C:/a", L"URL:http://h/", L"url:", L"fi le:///C:/a", L"file+x:a", L"a.b:c", L"a-b:c", L"1a:b", L"a_b:c", L"+a:b", L":a", L"file//C:/a",
        L"file:///C:/a%20b/", L"file:///c:/Lower", L"file:///C:/a/b/../../../c", L"file:///C|", L"file:///C|a", L"file:///C:a.txt", L"file://C|/a", L"file:///C:/a?b/c", L"file:///C:/a/#", L"file://server/share/a%20b", L"file://server/share?x", L"file://server/share#x", L"file://server", L"file://server/",
        L"file:////server/share/a", L"file://///server/share/a", L"file:///server/share/a", L"file:/server/share/a", L"file:\\\\server\\share\\a", L"file://127.0.0.1/c$/a", L"file://localhost/c$/a", L"file://localhost/share/a", L"file://localhostx/a", L"file://user@server/a", L"file://server:80/a",
        L"file:///%43:/a", L"file:///%2F/a", L"file:///C:/a%0Ab", L"file:///C:/a%80b", L"file:///C:/%C3", L"file:///C:/%C3%28", L"file:///C:/%C5%BC%E9", L"file:///C:/%ED%A0%80", L"file:///C:/\x00e9%E9", L"file:///C:/\x00e9%C3%A9", L"file:///C:/%25%32%30",
        L"file:..\\a", L"file:../a", L"file:a/b", L"file:/a/b", L"file:///a/b", L"file:?x", L"file:#x",
        /* which names end at a '#' */
        L"file:///C:/g.htm#p", L"file:///C:/g.HTML#p", L"file:///C:/g.shtml#p", L"file:///C:/g.xhtml#p", L"file:///C:/g.xht#p", L"file:///C:/g.xml#p", L"file:///C:/g.xsl#p", L"file:///C:/g.mht#p", L"file:///C:/g.mhtml#p", L"file:///C:/g.stm#p", L"file:///C:/g.shtm#p", L"file:///C:/g.htmls#p",
        L"file:///C:/g.asp#p", L"file:///C:/g.aspx#p", L"file:///C:/g.php#p", L"file:///C:/g.svg#p", L"file:///C:/g.pdf#p", L"file:///C:/g.txt#p", L"file:///C:/g.htt#p", L"file:///C:/g.hta#p", L"file:///C:/g.htc#p", L"file:///C:/g.chm#p", L"file:///C:/g.css#p", L"file:///C:/g.js#p", L"file:///C:/g.ht#p", L"file:///C:/g.jsp#p", L"file:///C:/g.cfm#p",
        L"file:///C:/g.html.r35#p", L"file:///C:/g.html/x.r35#p", L"file:///C:/g.html#p#q", L"file:///C:/x#y/g.html#p", L"file:///C:/x#g.html", L"file:///C:/x#g.html#p", L"file:///C:/g.html%23p", L"file:///C:/g%2Ehtml#p", L"file:///C:/g.html/#p", L"file:///C:/html#p", L"file:///C:/.html#p", L"file://server/g.html#p", L"file:g.html#p", L"file:///C:/g.html#p?q", L"file:///C:/g.html#p/r", L"file:///C:/g.htm#", L"file://g.htm#p", L"file:///C:/g.html #p", L"file:///C:/g.html;x#p", L"file:///C:/a#b#c", L"file:///C:/a?b?c", L"file:///C:/a?b#c?d",
        /* slashes, drives, hosts */
        L"file://////C:/a", L"file:///////C:/a", L"file://////server/a", L"file:///////server/a", L"file:////server", L"file:////", L"file://///", L"file://////", L"file:///C", L"file:///C/a", L"file:///1:/a", L"file://1:/a", L"file:///\x00e9:/a", L"file:///CD:/a", L"file:\\/C:/a", L"file:/\\C:/a", L"file:\\\\C:/a", L"file:\\C:/a", L"file:\\a", L"file:\\\\\\a", L"file:\\\\\\\\server\\a", L"file:///C:\\a/b\\c",
        L"file://localhost//a", L"file://localhost//server/a", L"file://localhost/C|/a", L"file://localhost:80/a", L"file:localhost/a", L"file:/localhost/C:/a", L"file:///localhost/C:/a", L"file:////localhost/C:/a", L"file:\\\\localhost\\C:\\a", L"file://localhost?x", L"file://localhost#x", L"file://localhost/?x", L"file://server?x", L"file://server#x", L"file://server/?x", L"file://server//a", L"file://serv%65r/a", L"file://serv%20er/a", L"file://?x", L"file:///?x", L"file:///#x", L"file://#x", L"file:///C:?x", L"file:///C:#x", L"file://%6Cocalhost/C:/a", L"file://localhos%74/C:/a", L"file://./a", L"file://../a", L"file:///?/C:/a", L"file://%3F/C:/a",
        /* what UrlIs says */
        L"http://h", L"http://h#x", L"http://h/#x", L"http://h/a/#x", L"http://h/d/?q#x", L"http://h/a#b?q", L"http://h/a?", L"http://h/a?#x", L"http://h/a#", L"http://h?q", L"http://h/?", L"http://h\\", L"http:a/", L"http:/", L"http://", L"mailto:", L"mailto:a/", L"mailto:a?b", L"about:", L"about:a/", L"res://x/y/", L"r35none:", L"r35none:a/", L"r35none:?x", L"r35none:a/?x", L"r35none:a/#x", L"file:///C:/a/?x#y", L"file:///C:/a?x/", L"file:///C:/a#x/", L"http://h/a?x/", L"http://h/a#x/", L"file:///C:\\a\\", L"http://h/a\\",
        L"vbscript:x", L"livescript:x", L"data:x", L"tel:x", L"sip:x", L"ldap://x", L"local:x", L"ms-help://x", L"ms-its:x", L"mk:@x", L"https:x", L"ftp:x", L"gopher:x", L"wais:x", L"nntp:x", L"snews:x", L"telnet:x", L"search:x", L"search-ms:x", L"knownfolder:x", L"ms-settings:x", L"view-source:x", L"hcp:x", L"ms-appx:x", L"MAILTO:x", L"Shell:x", L"JavaScript:x", L"res:x", L"wysiwyg:x", L"microsoft-edge:x",
        L"www.example.com", L"www.example.com/", L"ftp.example.com", L"//h/a", L"example.com", L"mk:@x/a", L"mk:@x/a/", L"mk:x", L"mk:/x", L"file:a/", L"file://C:", L"file://C:/", L"file://a#b/c", L"file:/a#b/", L"file:g.html#a/",
        L"file:///C:/g.xml#a/", L"javascript:a?b", L"res://x/y?z", L"about:?x",
        L"file://server/C:/a", L"file://server/C|/a", L"file:///server/", L"file:////server/", L"file:////server/C:/a", L"file:////////C:/a", L"file:////////server/a", L"file://///localhost/C:/a", L"file://////localhost/C:/a", L"file:///////localhost/a", L"file://localhost//C:/a", L"file:////C|/a",
        L"file:///C:/a?%00", L"file:///C:/g.html#%00", L"file:///C:/%00", L"file:///C:/a%2", L"file:///C:/x#y/z?w", L"file:///C:/x#y\\z",
    };
    /* Paths a file system finds and a file: URL may not. */
    static const WCHAR *last[] = {
        L"file:///r35w/a.r35ok", L"file:///C:a.r35ok", L"file:///c:/R35W/A.R35ok", L"C:\\R35W\\A.R35ok", L"file:///C:/r35w/a.r35ok/", L"file:///C:/r35w/a.r35ok.", L"file:///C:/r35w/a.r35ok%20",
        L"file:///C:/r35w/r35dir//", L"file:///C:/r35w/r35dir/..", L"file:///C:/r35w/r35dir/.", L"file:///C:/r35w//", L"file:///C://", L"file:///C://r35w", L"file:C:", L"file:///r35w", L"file:r35dir", L"file:///C:/r35w/*.r35ok",
        L"C:/r35w/a.r35ok", L"C:\\r35w\\r35dir\\..\\a.r35ok", L"C:\\r35w\\\\a.r35ok", L"file:?x", L"file:///?x", L"file:#x", L"file://localhost?x",
    };
    const WCHAR *name;
    WCHAR *line = GetCommandLineW();
    int i, v;
    GetModuleFileNameW(NULL, self, MAX_PATH);
    name = wcsrchr(self, L'\\');
    if (name && !_wcsicmp(name + 1, L"r35ok.exe")) return helper();
    if (wcsncmp(self, WORK, 7)) {
        /* The probe itself; its copies have a case and a function. */
        int count;
        WCHAR **words = CommandLineToArgvW(line, &count);
        if (count > 2) { only_case = _wtoi(words[1]); only_function = _wtoi(words[2]); }
    }
    if (!only_case && !CreateDirectoryW(WORK, NULL)) { printf("C:\\r35w is there already: not touched\n"); return 3; }
    SetCurrentDirectoryW(WORK);
    CoInitializeEx(NULL, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    if (only_case) {
        answer = GetStdHandle(STD_OUTPUT_HANDLE);
        SetHandleInformation(answer, HANDLE_FLAG_INHERIT, 0);
    } else {
        make();
        printf("%d-bit, ANSI code page %u, the current folder is C:\\r35w\n", (int)sizeof(void *) * 8, GetACP());
        printf("== conversions\n");
    }
    for (i = 0; i < COUNT(spellings); i++) url(spellings[i], 2000, 0);
    for (i = 0; i < COUNT(more); i++) url(more[i], 2000, 0);
    for (i = 0; i < COUNT(paths); i++) path(paths[i], 2000, 0);
    for (i = 0; i < 2; i++) {
        /* C:\abc: 6 characters */
        url(L"file:///C:/abc", 7 - i, 0);
        url(L"http://h/", 7 - i, 0);
        path(L"C:\\abc", 15 - i, 0);
        path(L"http://h/", 10 - i, 0);
        path(L"abc", 4 - i, 0);
    }
    url(L"file:///C:/abc", 0, 0);
    path(L"C:\\abc", 0, 0);
    url(L"file:///C:/abc", 2000, 1);
    path(L"C:\\abc", 2000, 1);
    url(NULL, 2000, 0);
    path(NULL, 2000, 0);
    characters();

    if (!only_case) printf("== open\n");
    for (i = 0; i < COUNT(spellings); i++) execute(L"open", spellings[i], NULL);
    if (!only_case) printf("== other verbs\n");
    for (v = 0; v < 6; v++) for (i = 0; i < COUNT(verbed); i++) execute(verbs[v], verbed[i], NULL);
    if (!only_case) printf("== spaces, quotes, folders\n");
    execute(L"open", L" file:///" U L"a.r35ok", NULL);
    execute(L"open", L"file:///" U L"a.r35ok ", NULL);
    execute(L"open", L"\"file:///" U L"a.r35ok\"", NULL);
    execute(L"open", L"\"file:///" U L"sp%20ace%2Bb.r35ok\"", NULL);
    execute(L"open", L"file:in.r35ok", WORK L"\\r35dir");
    execute(L"open", L"file:a.r35ok", WORK L"\\r35dir");
    execute(L"open", L"file:///" U L"a.r35ok", WORK L"\\missing");
    for (i = 0; i < COUNT(last); i++) execute(L"open", last[i], NULL);
    execute(L"edit", L"file:", NULL);
    execute(L"explore", L"file:///", NULL);
    execute(L"r35verb", L"file:///C:/", NULL);
    if (!only_case) printf("== a name of two quotes\n");
    for (v = 0; v < 5; v++) execute(verbs[v], L"\"\"", NULL);
    execute(L"open", L"\"\"", WORK L"\\r35dir");
    execute(L"open", L"\"", NULL);
    execute(L"open", L"\"\" ", NULL);
    unmake();
    printf("== end\n");
    return 0;
}
