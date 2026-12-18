/* WCTOMB.EXE (64-bit) and WCTOMB32.EXE (32-bit): what WideCharToMultiByte
 * gives for a table of characters, code pages, flags and default
 * characters, and what the conversions Windows makes for an ANSI program
 * on its own give: GetWindowTextA of a window CreateWindowExW titled, and
 * the CF_TEXT the clipboard makes of CF_UNICODETEXT (#707).
 *
 * #716: the names A file functions give in the code page (a character it
 * lacks as its best fit), as Windows converts them: the test puts this
 * program in C:\OTW\Żółw with a file zażółć.txt; it goes there with
 * SetCurrentDirectoryW and reports GetModuleFileNameA,
 * QueryFullProcessImageNameA, GetCurrentDirectoryA, GetFullPathNameA and
 * FindFirstFileA (bytes), and FindFirstFileW (UTF-16 units, whole).
 *
 * #783: the A environment functions read a program's names and values in
 * the code page (OTWÉ=café as 1252 bytes) and give values there, a
 * character it lacks as its best fit. #782: GetLocaleInfoA gives a
 * locale's text in that locale's own code page (1250 for Polish, 1251 for
 * Russian), in the ANSI one with LOCALE_USE_CP_ACP.
 *
 * #788: text a W function hands an ANSI program's code is its best fit
 * too: an ANSI procedure a W Static is subclassed with gets
 * SetWindowTextW's text in WM_SETTEXT, a W ListBox's SendMessageW
 * LB_ADDSTRING's; an ANSI WH_CBT hook and an ANSI class's procedure get
 * CreateWindowExW's name (HCBT_CREATEWND, WM_NCCREATE, WM_CREATE); and
 * what an ANSI procedure answers WM_GETTEXT with reaches GetWindowTextW
 * through the code page (bytes of its UTF-16 units: 0x92 as U+2019, a
 * control byte as itself).
 *
 * #787: the OEM code pages convert with their own tables, CP_OEMCP as
 * 437 (GetOEMCP): MultiByteToWideChar of box drawing and accented bytes
 * in 437, 850, 852, 866 and CP_OEMCP (UTF-16 units as bytes), and
 * WideCharToMultiByte back; CharToOemA and OemToCharA between the code
 * pages; LOCALE_IDEFAULTCODEPAGE of en-US, de-DE, pl-PL and ru-RU.
 *
 * A line for each case: "NAME ret=R err=E used=U bytes=XX XX ..." (R the
 * function's result, E GetLastError, U what lpUsedDefaultChar was set to,
 * or '-' without one, the bytes it wrote in hex). At the end "done". */
#include "win.h"

typedef unsigned short WCHAR;
typedef const WCHAR *LPCWSTR;

IMPORT HANDLE WINAPI GetStdHandle(DWORD);
IMPORT BOOL WINAPI WriteFile(HANDLE, const void *, DWORD, DWORD *, void *);
IMPORT int WINAPI WideCharToMultiByte(UINT, DWORD, LPCWSTR, int, char *, int, LPCSTR, BOOL *);
IMPORT int WINAPI MultiByteToWideChar(UINT, DWORD, LPCSTR, int, WCHAR *, int);
IMPORT UINT WINAPI GetOEMCP(void);
IMPORT BOOL WINAPI CharToOemA(LPCSTR, char *);
IMPORT BOOL WINAPI OemToCharA(LPCSTR, char *);
IMPORT DWORD WINAPI GetLastError(void);
IMPORT void WINAPI SetLastError(DWORD);
IMPORT HWND WINAPI CreateWindowExW(DWORD, LPCWSTR, LPCWSTR, DWORD, int, int, int, int, HWND, HMENU, HINSTANCE, void *);
IMPORT int WINAPI GetWindowTextA(HWND, char *, int);
IMPORT BOOL WINAPI OpenClipboard(HWND);
IMPORT BOOL WINAPI EmptyClipboard(void);
IMPORT BOOL WINAPI CloseClipboard(void);
IMPORT HANDLE WINAPI SetClipboardData(UINT, HANDLE);
IMPORT HANDLE WINAPI GetClipboardData(UINT);
IMPORT HANDLE WINAPI GlobalAlloc(UINT, UINT_PTR);
IMPORT void *WINAPI GlobalLock(HANDLE);
IMPORT BOOL WINAPI GlobalUnlock(HANDLE);
IMPORT DWORD WINAPI GetModuleFileNameA(HMODULE, char *, DWORD);
IMPORT HANDLE WINAPI GetCurrentProcess(void);
IMPORT BOOL WINAPI QueryFullProcessImageNameA(HANDLE, DWORD, char *, DWORD *);
IMPORT BOOL WINAPI SetCurrentDirectoryW(LPCWSTR);
IMPORT DWORD WINAPI GetCurrentDirectoryA(DWORD, char *);
IMPORT DWORD WINAPI GetFullPathNameA(LPCSTR, DWORD, char *, char **);
IMPORT HANDLE WINAPI FindFirstFileA(LPCSTR, void *);
IMPORT HANDLE WINAPI FindFirstFileW(LPCWSTR, void *);
IMPORT BOOL WINAPI FindClose(HANDLE);
IMPORT BOOL WINAPI SetEnvironmentVariableA(LPCSTR, LPCSTR);
IMPORT BOOL WINAPI SetEnvironmentVariableW(LPCWSTR, LPCWSTR);
IMPORT DWORD WINAPI GetEnvironmentVariableA(LPCSTR, char *, DWORD);
IMPORT DWORD WINAPI GetEnvironmentVariableW(LPCWSTR, WCHAR *, DWORD);
IMPORT DWORD WINAPI ExpandEnvironmentStringsA(LPCSTR, char *, DWORD);
IMPORT int WINAPI GetLocaleInfoA(DWORD, DWORD, char *, int);
IMPORT LRESULT WINAPI CallWindowProcA(WNDPROC, HWND, UINT, WPARAM, LPARAM);
IMPORT LRESULT WINAPI SendMessageW(HWND, UINT, WPARAM, LPARAM);
IMPORT BOOL WINAPI SetWindowTextW(HWND, LPCWSTR);
IMPORT int WINAPI GetWindowTextW(HWND, WCHAR *, int);
IMPORT BOOL WINAPI DestroyWindow(HWND);
IMPORT DWORD WINAPI GetCurrentThreadId(void);
typedef LRESULT(WINAPI *HOOKPROC)(int, WPARAM, LPARAM);
IMPORT HANDLE WINAPI SetWindowsHookExA(int, HOOKPROC, HINSTANCE, DWORD);
IMPORT BOOL WINAPI UnhookWindowsHookEx(HANDLE);
IMPORT LRESULT WINAPI CallNextHookEx(HANDLE, int, WPARAM, LPARAM);
#ifdef _WIN64
IMPORT LONG_PTR WINAPI SetWindowLongPtrA(HWND, int, LONG_PTR);
#else
IMPORT LONG WINAPI SetWindowLongA(HWND, int, LONG);
#define SetWindowLongPtrA SetWindowLongA
#endif

#define CP_UTF8 65001
#define WC_DISCARDNS 0x10
#define WC_SEPCHARS 0x20
#define WC_DEFAULTCHAR 0x40
#define WC_ERR_INVALID_CHARS 0x80
#define WC_COMPOSITECHECK 0x200
#define WC_NO_BEST_FIT_CHARS 0x400
#define WS_POPUP 0x80000000
#define CF_TEXT 1
#define CF_UNICODETEXT 13
#define GMEM_MOVEABLE 2
#define GWLP_WNDPROC (-4)
#define WH_CBT 5
#define HCBT_CREATEWND 3
#define WM_CREATE 0x0001
#define WM_SETTEXT 0x000C
#define WM_GETTEXT 0x000D
#define WM_NCCREATE 0x0081
#define LB_ADDSTRING 0x0180

/* CREATESTRUCTA and CBT_CREATEWNDA. */
typedef struct {
    void *lpCreateParams;
    HINSTANCE hInstance;
    HMENU hMenu;
    HWND hwndParent;
    int cy, cx, y, x;
    LONG style;
    LPCSTR lpszName, lpszClass;
    DWORD dwExStyle;
} CREATESTRUCTA;
typedef struct {
    CREATESTRUCTA *lpcs;
    HWND hwndInsertAfter;
} CBT_CREATEWNDA;

void *memset(void *d, int c, UINT_PTR n) {
    BYTE *p = d;
    while (n--) *p++ = (BYTE)c;
    return d;
}
void *memcpy(void *d, const void *s, UINT_PTR n) {
    BYTE *p = d;
    const BYTE *q = s;
    while (n--) *p++ = *q++;
    return d;
}

static char line[512];
static int used_len;

static void put(const char *s) {
    while (*s) line[used_len++] = *s++;
}
static void put_hex(UINT_PTR value, int min) {
    char digits[16];
    int n = 0;
    do {
        digits[n++] = "0123456789abcdef"[value & 0xF];
        value >>= 4;
    } while (value || n < min);
    while (n) line[used_len++] = digits[--n];
}
static void put_dec(int value) {
    if (value < 0) {
        line[used_len++] = '-';
        value = -value;
    }
    char digits[16];
    int n = 0;
    do {
        digits[n++] = (char)('0' + value % 10);
        value /= 10;
    } while (value);
    while (n) line[used_len++] = digits[--n];
}
static void flush(void) {
    line[used_len++] = '\n';
    DWORD written;
    WriteFile(GetStdHandle((DWORD)-11), line, (DWORD)used_len, &written, 0);
    used_len = 0;
}
static void report(const char *name, int ret, DWORD err, int has_used, BOOL used, const char *bytes, int count) {
    put(name);
    put(" ret=");
    put_dec(ret);
    put(" err=");
    put_dec((int)err);
    put(" used=");
    if (has_used) put_dec(used);
    else put("-");
    put(" bytes=");
    for (int i = 0; i < count; i++) {
        if (i) put(" ");
        put_hex((BYTE)bytes[i], 2);
    }
    flush();
}

/* One WideCharToMultiByte call: `size` bytes of room (the output shown up
 * to the result, or a small `size` when it failed). */
static void convert(const char *name, UINT cp, DWORD flags, LPCWSTR text, int units, int size, LPCSTR def, int ask_used) {
    char out[64];
    memset(out, 0, sizeof out);
    BOOL used = 7;
    SetLastError(0);
    int ret = WideCharToMultiByte(cp, flags, text, units, size ? out : 0, size, def, ask_used ? &used : 0);
    DWORD err = GetLastError();
    report(name, ret, err, ask_used, used, out, ret ? (size ? ret : 0) : (size <= 8 ? size : 0));
}

/* #788: what the ANSI procedures and hook below were handed. */
static char seen[64];
static int seen_len = -1;
static WNDPROC old_proc;
static HANDLE cbt_hook;
static UINT watch;
static int answer_gettext;

static void see(LPCSTR text) {
    seen_len = 0;
    if ((UINT_PTR)text < 0x10000) return;
    while (text[seen_len] && seen_len < 60) {
        seen[seen_len] = text[seen_len];
        seen_len++;
    }
}
static void report_seen(const char *name) {
    report(name, seen_len, 0, 0, 0, seen, seen_len < 0 ? 0 : seen_len);
    seen_len = -1;
}
static LRESULT WINAPI ansi_subclass(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    if (msg == watch) see((LPCSTR)lparam);
    return CallWindowProcA(old_proc, hwnd, msg, wparam, lparam);
}
static LRESULT WINAPI cbt(int code, WPARAM wparam, LPARAM lparam) {
    if (code == HCBT_CREATEWND) see(((CBT_CREATEWNDA *)lparam)->lpcs->lpszName);
    return CallNextHookEx(cbt_hook, code, wparam, lparam);
}
static LRESULT WINAPI ansi_class(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    if (msg == watch && (msg == WM_NCCREATE || msg == WM_CREATE)) see(((CREATESTRUCTA *)lparam)->lpszName);
    if (msg == WM_GETTEXT && answer_gettext) {
        static const char answer[] = "\x92o\x0Ek";
        int n = 0;
        while (answer[n] && n + 1 < (int)wparam) {
            ((char *)lparam)[n] = answer[n];
            n++;
        }
        ((char *)lparam)[n] = 0;
        return n;
    }
    return DefWindowProcA(hwnd, msg, wparam, lparam);
}

void start(void) {
    /* ą ż ł ć ∞ ＂ р 中 ¿ */
    static const WCHAR polish[] = {0x5A, 0x61, 0x17C, 0xF3, 0x142, 0x107, 0};
    static const WCHAR fits[] = {0x105, 0x221E, 0xFF02, 0x440, 0x4E2D, 0};
    static const WCHAR inverted[] = {0xBF, 0};
    static const WCHAR question[] = {'?', 0};
    static const WCHAR umlaut[] = {0xE4, 0x440, 0};
    static const WCHAR e_acute[] = {'e', 0x301, 0};
    static const WCHAR z_dot[] = {'z', 0x307, 'x', 0};
    static const WCHAR lone[] = {'a', 0xD800, 'b', 0};
    static const WCHAR emoji[] = {0xD83D, 0xDE00, 0};
    convert("acp", 0, 0, polish, -1, 64, 0, 1);
    convert("1252", 1252, 0, fits, -1, 64, 0, 1);
    convert("1252-nobestfit", 1252, WC_NO_BEST_FIT_CHARS, fits, -1, 64, 0, 1);
    convert("1252-default", 1252, WC_NO_BEST_FIT_CHARS, fits, -1, 64, "*", 1);
    convert("1252-fit-default", 1252, 0, fits, -1, 64, "*", 1);
    convert("1252-fit-only", 1252, 0, polish, 6, 64, 0, 1);
    convert("1252-question", 1252, 0, question, 1, 64, 0, 1);
    convert("1250", 1250, 0, polish, -1, 64, 0, 1);
    convert("1250-inverted", 1250, 0, inverted, 1, 64, 0, 1);
    convert("1250-inverted-default", 1250, 0, inverted, 1, 64, "#", 1);
    convert("1251", 1251, 0, umlaut, 2, 64, 0, 1);
    convert("1252-sep", 1252, 0, e_acute, 2, 64, 0, 1);
    convert("1252-composite", 1252, WC_COMPOSITECHECK, e_acute, 2, 64, 0, 1);
    convert("1252-composite-fit", 1252, WC_COMPOSITECHECK, z_dot, 3, 64, 0, 1);
    convert("1252-composite-sepchars", 1252, WC_COMPOSITECHECK | WC_NO_BEST_FIT_CHARS | WC_SEPCHARS, z_dot, 3, 64, 0, 1);
    convert("1252-composite-discardns", 1252, WC_COMPOSITECHECK | WC_NO_BEST_FIT_CHARS | WC_DISCARDNS, z_dot, 3, 64, 0, 1);
    convert("1252-composite-defaultchar", 1252, WC_COMPOSITECHECK | WC_NO_BEST_FIT_CHARS | WC_DEFAULTCHAR, z_dot, 3, 64, "#", 1);
    convert("1252-surrogates", 1252, 0, emoji, 2, 64, 0, 1);
    convert("1252-size", 1252, 0, polish, -1, 0, 0, 1);
    convert("1252-small", 1252, 0, polish, -1, 3, 0, 1);
    convert("1252-badflag", 1252, 0x100, polish, -1, 64, 0, 0);
    convert("1252-errinvalid", 1252, WC_ERR_INVALID_CHARS, polish, -1, 64, 0, 0);
    convert("utf8", CP_UTF8, 0, polish, -1, 64, 0, 0);
    convert("utf8-lone", CP_UTF8, 0, lone, 3, 64, 0, 0);
    convert("utf8-lone-err", CP_UTF8, WC_ERR_INVALID_CHARS, lone, 3, 64, 0, 0);
    convert("utf8-nobestfit", CP_UTF8, WC_NO_BEST_FIT_CHARS, polish, -1, 64, 0, 0);
    convert("utf8-used", CP_UTF8, 0, lone, 3, 64, 0, 1);
    convert("utf8-small", CP_UTF8, 0, polish, -1, 3, 0, 0);

    /* #787: the OEM code pages. é╔═╗ and Żółw, 中 (in no code page). */
    static const WCHAR box[] = {0xE9, 0x2554, 0x2550, 0x2557, 0};
    static const WCHAR o_slash[] = {0xD8, 0};
    static const WCHAR turtle_w[] = {0x17B, 0xF3, 0x142, 'w', 0};
    static const WCHAR han[] = {0x4E2D, 0};
    convert("437", 437, 0, box, 4, 64, 0, 1);
    convert("oemcp", 1, 0, box, 4, 64, 0, 1);
    convert("850", 850, 0, o_slash, 1, 64, 0, 1);
    convert("852", 852, 0, turtle_w, 4, 64, 0, 1);
    convert("437-missing", 437, 0, han, 1, 64, 0, 1);
    static const struct { const char *name; UINT cp; const char *bytes; int count; } oem[] = {
        {"mb-oemcp", 1, "\x82\xC9\xCD\xBB", 4},
        {"mb-437", 437, "\x9D\xB5\xB3\xDB", 4},
        {"mb-850", 850, "\x9D\xB5\xB3\xDB", 4},
        {"mb-852", 852, "\xBD\xA2\x88", 3},
        {"mb-866", 866, "\x8F\xE0\xA8", 3},
    };
    for (int i = 0; i < (int)(sizeof oem / sizeof oem[0]); i++) {
        WCHAR units[16];
        memset(units, 0, sizeof units);
        SetLastError(0);
        int got = MultiByteToWideChar(oem[i].cp, 0, oem[i].bytes, oem[i].count, units, 16);
        report(oem[i].name, got, GetLastError(), 0, 0, (const char *)units, 2 * got);
    }
    char oem_text[16];
    memset(oem_text, 0, sizeof oem_text);
    report("getoemcp", (int)GetOEMCP(), 0, 0, 0, "", 0);
    CharToOemA("caf\xE9", oem_text);
    report("chartooem", 4, 0, 0, 0, oem_text, 4);
    OemToCharA("caf\x82", oem_text);
    report("oemtochar", 4, 0, 0, 0, oem_text, 4);

    /* GetWindowTextA of a window titled by CreateWindowExW. */
    HWND hwnd = CreateWindowExW(0, L"Static", polish, WS_POPUP, 0, 0, 100, 20, 0, 0, GetModuleHandleA(0), 0);
    char text[64];
    memset(text, 0, sizeof text);
    int got = GetWindowTextA(hwnd, text, sizeof text);
    report("getwindowtexta", got, 0, 0, 0, text, got);

    /* The clipboard's CF_TEXT of CF_UNICODETEXT. */
    if (OpenClipboard(0)) {
        EmptyClipboard();
        HANDLE block = GlobalAlloc(GMEM_MOVEABLE, sizeof polish);
        memcpy(GlobalLock(block), polish, sizeof polish);
        GlobalUnlock(block);
        SetClipboardData(CF_UNICODETEXT, block);
        CloseClipboard();
    }
    if (OpenClipboard(0)) {
        HANDLE data = GetClipboardData(CF_TEXT);
        const char *ansi = data ? GlobalLock(data) : 0;
        int n = 0;
        if (ansi) while (ansi[n] && n < 60) n++;
        report("cf_text", n, 0, 0, 0, ansi ? ansi : "", n);
        if (data) GlobalUnlock(data);
        CloseClipboard();
    }
    /* #716: A file names in the code page, W ones whole. */
    static const WCHAR folder[] = {'C', ':', '\\', 'O', 'T', 'W', '\\', 0x17B, 0xF3, 0x142, 'w', 0};
    static const WCHAR pattern_w[] = {'*', '.', 't', 'x', 't', 0};
    char name[300];
    memset(name, 0, sizeof name);
    DWORD n = GetModuleFileNameA(0, name, sizeof name);
    report("module-a", (int)n, 0, 0, 0, name, (int)n);
    memset(name, 0, sizeof name);
    DWORD size = sizeof name;
    BOOL ok = QueryFullProcessImageNameA(GetCurrentProcess(), 0, name, &size);
    report("image-a", ok ? (int)size : -1, 0, 0, 0, name, ok ? (int)size : 0);
    SetCurrentDirectoryW(folder);
    memset(name, 0, sizeof name);
    n = GetCurrentDirectoryA(sizeof name, name);
    report("curdir-a", (int)n, 0, 0, 0, name, (int)n);
    memset(name, 0, sizeof name);
    n = GetFullPathNameA("a.txt", sizeof name, name, 0);
    report("fullpath-a", (int)n, 0, 0, 0, name, (int)n);
    static BYTE find[600];
    HANDLE search = FindFirstFileA("*.txt", find);
    n = 0;
    while (search != (HANDLE)-1 && find[44 + n]) n++;
    report("find-a", search != (HANDLE)-1, 0, 0, 0, (const char *)find + 44, (int)n);
    if (search != (HANDLE)-1) FindClose(search);
    memset(find, 0, sizeof find);
    search = FindFirstFileW(pattern_w, find);
    n = 0;
    while (search != (HANDLE)-1 && (find[44 + 2 * n] || find[45 + 2 * n])) n++;
    report("find-w", search != (HANDLE)-1, 0, 0, 0, (const char *)find + 44, (int)(2 * n));
    if (search != (HANDLE)-1) FindClose(search);
    /* #783: environment variables through the code page. */
    static const WCHAR e_name[] = {'O', 'T', 'W', 0xC9, 0};
    static const WCHAR pl_name[] = {'O', 'T', 'W', 'P', 'L', 0};
    static const WCHAR turtle[] = {0x17B, 0xF3, 0x142, 'w', 0};
    WCHAR wide_value[32];
    memset(wide_value, 0, sizeof wide_value);
    SetLastError(0);
    ok = SetEnvironmentVariableA("OTW\xC9", "caf\xE9");
    report("setenv-a", ok, GetLastError(), 0, 0, "", 0);
    n = GetEnvironmentVariableW(e_name, wide_value, 32);
    report("getenv-w", (int)n, 0, 0, 0, (const char *)wide_value, (int)(2 * n));
    memset(name, 0, sizeof name);
    n = GetEnvironmentVariableA("OTW\xC9", name, sizeof name);
    report("getenv-a", (int)n, 0, 0, 0, name, (int)n);
    SetEnvironmentVariableW(pl_name, turtle);
    memset(name, 0, sizeof name);
    n = GetEnvironmentVariableA("OTWPL", name, sizeof name);
    report("getenv-a-fit", (int)n, 0, 0, 0, name, (int)n);
    memset(name, 0, sizeof name);
    n = ExpandEnvironmentStringsA("%OTW\xC9%-%OTWPL%", name, sizeof name);
    report("expand-a", (int)n, 0, 0, 0, name, n ? (int)n - 1 : 0);
    /* #782: GetLocaleInfoA in the locale's own code page. */
    static const struct { const char *name; DWORD lcid, type; } locales[] = {
        {"locale-pl-currency", 0x415, 0x14},
        {"locale-pl-currency-acp", 0x415, 0x40000014},
        {"locale-pl-acp", 0x415, 0x1004},
        {"locale-ru-name", 0x419, 0x04},
        {"locale-ru-name-acp", 0x419, 0x40000004},
        {"locale-ru-acp", 0x419, 0x1004},
        {"locale-us-oem", 0x409, 0x0B},
        {"locale-de-oem", 0x407, 0x0B},
        {"locale-pl-oem", 0x415, 0x0B},
        {"locale-ru-oem", 0x419, 0x0B},
    };
    for (int i = 0; i < (int)(sizeof locales / sizeof locales[0]); i++) {
        memset(name, 0, sizeof name);
        int got = GetLocaleInfoA(locales[i].lcid, locales[i].type, name, sizeof name);
        report(locales[i].name, got, 0, 0, 0, name, got ? got - 1 : 0);
    }
    /* #788: a W window subclassed by an ANSI procedure. */
    static const WCHAR static_w[] = {'S', 't', 'a', 't', 'i', 'c', 0};
    static const WCHAR listbox_w[] = {'L', 'i', 's', 't', 'B', 'o', 'x', 0};
    static const WCHAR ansi_w[] = {'O', 't', 'w', 'A', 'n', 's', 'i', 0};
    HINSTANCE module = GetModuleHandleA(0);
    HWND sub = CreateWindowExW(0, static_w, pl_name, WS_POPUP, 0, 0, 100, 20, 0, 0, module, 0);
    old_proc = (WNDPROC)SetWindowLongPtrA(sub, GWLP_WNDPROC, (LONG_PTR)ansi_subclass);
    watch = WM_SETTEXT;
    SetWindowTextW(sub, turtle);
    report_seen("subclass-settext");
    DestroyWindow(sub);
    HWND list = CreateWindowExW(0, listbox_w, 0, WS_POPUP, 0, 0, 100, 100, 0, 0, module, 0);
    old_proc = (WNDPROC)SetWindowLongPtrA(list, GWLP_WNDPROC, (LONG_PTR)ansi_subclass);
    watch = LB_ADDSTRING;
    SendMessageW(list, LB_ADDSTRING, 0, (LPARAM)turtle);
    report_seen("subclass-addstring");
    DestroyWindow(list);
    watch = 0;
    /* An ANSI WH_CBT hook sees CreateWindowExW's name. */
    cbt_hook = SetWindowsHookExA(WH_CBT, cbt, 0, GetCurrentThreadId());
    HWND hooked = CreateWindowExW(0, static_w, turtle, WS_POPUP, 0, 0, 100, 20, 0, 0, module, 0);
    UnhookWindowsHookEx(cbt_hook);
    report_seen("cbt-createwnd");
    DestroyWindow(hooked);
    /* An ANSI class's procedure: WM_NCCREATE and WM_CREATE. */
    WNDCLASSA class_a;
    memset(&class_a, 0, sizeof class_a);
    class_a.lpfnWndProc = ansi_class;
    class_a.hInstance = module;
    class_a.lpszClassName = "OtwAnsi";
    RegisterClassA(&class_a);
    watch = WM_NCCREATE;
    HWND ansi_window = CreateWindowExW(0, ansi_w, turtle, WS_POPUP, 0, 0, 100, 20, 0, 0, module, 0);
    report_seen("ansi-nccreate");
    DestroyWindow(ansi_window);
    watch = WM_CREATE;
    ansi_window = CreateWindowExW(0, ansi_w, turtle, WS_POPUP, 0, 0, 100, 20, 0, 0, module, 0);
    report_seen("ansi-create");
    watch = 0;
    /* Its answer to WM_GETTEXT, to GetWindowTextW: 0x92 as U+2019, 0x0E
     * as U+000E. */
    answer_gettext = 1;
    memset(wide_value, 0, sizeof wide_value);
    got = GetWindowTextW(ansi_window, wide_value, 32);
    report("ansi-gettext-w", got, 0, 0, 0, (const char *)wide_value, got > 0 ? 2 * got : 0);
    answer_gettext = 0;
    DestroyWindow(ansi_window);
    put("done");
    flush();
    ExitProcess(0);
}
