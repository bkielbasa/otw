/* KBDLANG.EXE: a program's view of keyboard layouts (#505).
 *
 * At start it checks USER32's layout functions against what Windows
 * answers: GetKeyboardLayout, GetKeyboardLayoutList, LoadKeyboardLayoutA,
 * ActivateKeyboardLayout (the previous layout back, WM_INPUTLANGCHANGE to
 * the window and, from DefWindowProc, to its child), GetKeyboardLayoutNameA,
 * ToUnicodeEx (AltGr as Ctrl+Alt, a dead key's -1), VkKeyScanExW, and
 * WM_INPUTLANGCHANGEREQUEST taken by DefWindowProc or refused by the
 * window. Then it puts its layout back and shows, a line each, what the
 * system tells it: the user's switches (WM_INPUTLANGCHANGEREQUEST, then
 * WM_INPUTLANGCHANGE), the characters typed (WM_CHAR) and its layout now.
 * Esc ends it: 0 when every check passed and at least one switch came
 * from the user, 1 when none came, else 100 times the first failed check
 * plus the number failed.
 *
 * #694: MapVirtualKeyEx (every kind), ToAsciiEx (a dead key, composed)
 * and GetKeyNameText follow the layout (German, Polish), as Windows
 * documents them; each key's WM_KEYDOWN lParam is logged, and a Z's scan
 * code checked (0x15 in German, 0x2C in QWERTY layouts).
 * #692: F2 makes the window refuse the user's switches (returning 0
 * without DefWindowProc) and F2 again take them: a refused switch leaves
 * its layout, and what its keys type, as they were.
 * #702: refusing, it is slow to answer (300 ms), so keys typed right after
 * the switch are queued behind the request; they must still type in its
 * own layout. The tests type only Z (scan 0x2C) while it refuses a switch
 * to German, which would make it y: a y then fails check 42.
 * #701: GetKeyNameText names keys in the layout's language (German Ctrl:
 * Strg, the dead acute: Akut-Akzent; OTW's own words for them, so checks
 * 31 and 32 check OTW's names, not Windows') and the keypad's decimal key
 * types ','.
 * #693: more layouts: Polish (214), Spanish, Czech and Russian load with
 * Windows' HKLs, and a key of each types its letter.
 * #715: refusing a switch from German to Polish, the tests type only the
 * key at scan 0x0D ('=' in Polish, the dead acute in German) and e: as
 * Windows translates them on its thread in German, WM_DEADCHAR 0xB4 (´)
 * then WM_CHAR 0xE9 (é), checks 43 and 44. */
#include "win.h"

typedef struct { HDC hdc; BOOL fErase; RECT rcPaint; BOOL fRestore, fIncUpdate; BYTE rgbReserved[32]; } PAINTSTRUCT;
typedef void *HKL;
typedef unsigned short WCHAR;

IMPORT BOOL WINAPI InvalidateRect(HWND, const RECT *, BOOL);
IMPORT HDC WINAPI BeginPaint(HWND, PAINTSTRUCT *);
IMPORT BOOL WINAPI EndPaint(HWND, const PAINTSTRUCT *);
IMPORT BOOL WINAPI TextOutA(HDC, int, int, LPCSTR, int);
IMPORT void WINAPI OutputDebugStringA(LPCSTR);
IMPORT HWND WINAPI SetFocus(HWND);
IMPORT LRESULT WINAPI SendMessageA(HWND, UINT, WPARAM, LPARAM);
IMPORT HKL WINAPI GetKeyboardLayout(DWORD);
IMPORT int WINAPI GetKeyboardLayoutList(int, HKL *);
IMPORT HKL WINAPI LoadKeyboardLayoutA(LPCSTR, UINT);
IMPORT HKL WINAPI ActivateKeyboardLayout(HKL, UINT);
IMPORT BOOL WINAPI GetKeyboardLayoutNameA(char *);
IMPORT int WINAPI ToUnicodeEx(UINT, UINT, const BYTE *, WCHAR *, int, UINT, HKL);
IMPORT short WINAPI VkKeyScanExW(WCHAR, HKL);
IMPORT UINT WINAPI MapVirtualKeyExA(UINT, UINT, HKL);
IMPORT UINT WINAPI MapVirtualKeyA(UINT, UINT);
IMPORT int WINAPI ToAsciiEx(UINT, UINT, const BYTE *, WORD *, UINT, HKL);
IMPORT int WINAPI GetKeyNameTextA(LONG, char *, int);
IMPORT void WINAPI Sleep(DWORD);

#define WM_KEYDOWN 0x0100
#define WM_CHAR 0x0102
#define WM_DEADCHAR 0x0103
#define HKL_GERMAN ((HKL)(UINT_PTR)0x04070407)
#define WM_INPUTLANGCHANGEREQUEST 0x0050
#define WM_INPUTLANGCHANGE 0x0051
#define INPUTLANGCHANGE_FORWARD 2
#define VK_ESCAPE 0x1B
#define VK_F2 0x71
#define MAPVK_VK_TO_VSC 0
#define MAPVK_VSC_TO_VK 1
#define MAPVK_VK_TO_CHAR 2
#define MAPVK_VSC_TO_VK_EX 3
#define MAPVK_VK_TO_VSC_EX 4
#define HKL_NEXT ((HKL)1)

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

#define LINES 20
static char log_lines[LINES][80];
static int log_count;
static HWND window;
static int failed, first_failed, checks_done, user_switches;
static int changes, child_changes, reject, refuse_user;
static HKL refusing_in;
static UINT_PTR last_wparam, last_lparam;
static UINT_PTR dead_char;

static int put(char *out, const char *text) {
    int n = 0;
    while (text[n]) out[n] = text[n], n++;
    return n;
}

static int hex(char *out, UINT_PTR value, int digits) {
    for (int i = digits - 1; i >= 0; i--) {
        out[digits - 1 - i] = "0123456789ABCDEF"[(value >> (i * 4)) & 15];
    }
    return digits;
}

static void add_line(const char *text, UINT_PTR a, UINT_PTR b) {
    if (log_count == LINES) {
        for (int i = 1; i < LINES; i++) memcpy(log_lines[i - 1], log_lines[i], 80);
        log_count--;
    }
    char *line = log_lines[log_count++];
    int n = put(line, text);
    n += put(line + n, " ");
    n += hex(line + n, a, 4);
    n += put(line + n, " ");
    n += hex(line + n, b, 8);
    line[n] = 0;
    OutputDebugStringA(line);
    if (window) InvalidateRect(window, 0, 1);
}

static void check(int number, int ok) {
    if (!ok) {
        if (!failed) first_failed = number;
        failed++;
        add_line("FAILED check", (UINT_PTR)number, 0);
    }
}

static LRESULT WINAPI child_proc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
    if (message == WM_INPUTLANGCHANGE) child_changes++;
    return DefWindowProcA(hwnd, message, wparam, lparam);
}

static LRESULT WINAPI proc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
    switch (message) {
    case WM_INPUTLANGCHANGEREQUEST:
        if (checks_done) {
            user_switches++;
            add_line(refuse_user ? "WM_INPUTLANGCHANGEREQUEST refused" : "WM_INPUTLANGCHANGEREQUEST flags/HKL", wparam, (UINT_PTR)lparam);
        }
        if (reject) return 0;
        if (checks_done && refuse_user) {
            /* Slow to answer: keys typed meanwhile queue behind it. */
            Sleep(300);
            return 0;
        }
        break;
    case WM_INPUTLANGCHANGE:
        changes++;
        last_wparam = wparam;
        last_lparam = (UINT_PTR)lparam;
        if (checks_done) add_line("WM_INPUTLANGCHANGE charset/HKL", wparam, (UINT_PTR)lparam);
        break;
    case WM_DEADCHAR:
        add_line("WM_DEADCHAR / layout now", wparam, (UINT_PTR)GetKeyboardLayout(0));
        /* Refusing Polish in German: the dead acute. */
        if (checks_done) check(43, refuse_user && refusing_in == HKL_GERMAN && wparam == 0xB4);
        dead_char = wparam;
        return 0;
    case WM_CHAR:
        add_line("WM_CHAR / layout now", wparam, (UINT_PTR)GetKeyboardLayout(0));
        /* Refusing German: the Y/Z key typed is the program's own z. */
        if (refuse_user && checks_done) check(42, wparam != 'y' && wparam != 'Y');
        /* Refusing Polish in German: the acute and e are e acute. */
        if (refuse_user && checks_done && refusing_in == HKL_GERMAN) check(44, dead_char == 0xB4 && wparam == 0xE9);
        dead_char = 0;
        return 0;
    case WM_KEYDOWN:
        if (wparam == VK_ESCAPE) {
            ExitProcess(failed ? (UINT)(100 * first_failed + failed) : user_switches ? 0 : 1);
        }
        if (wparam == VK_F2) {
            refuse_user = !refuse_user;
            refusing_in = GetKeyboardLayout(0);
            add_line(refuse_user ? "refusing switches / layout" : "taking switches / layout", 0, (UINT_PTR)GetKeyboardLayout(0));
            return 0;
        }
        add_line("WM_KEYDOWN vk/lParam", wparam, (UINT_PTR)lparam);
        /* Refusing: still the layout it had. */
        if (refuse_user) check(41, GetKeyboardLayout(0) == refusing_in);
        /* A Z: where the layout has it (Polish (214) is QWERTZ too). */
        if (wparam == 'Z') {
            UINT_PTR scan = ((UINT_PTR)lparam >> 16) & 0xFF;
            HKL now = GetKeyboardLayout(0);
            /* German has it at 0x15 (QWERTZ); every layout where it says. */
            check(40, scan == MapVirtualKeyExA('Z', 0, now) && (((UINT_PTR)now & 0xFFFF) != 0x407 || scan == 0x15));
        }
        return 0;
    case WM_PAINT: {
        PAINTSTRUCT ps;
        HDC dc = BeginPaint(hwnd, &ps);
        for (int i = 0; i < log_count; i++) {
            int n = 0;
            while (log_lines[i][n]) n++;
            TextOutA(dc, 8, 8 + i * 18, log_lines[i], n);
        }
        EndPaint(hwnd, &ps);
        return 0;
    }
    case WM_DESTROY:
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcA(hwnd, message, wparam, lparam);
}

static void checks(void) {
    HKL start = GetKeyboardLayout(0);
    HKL list[16];
    check(1, ((UINT_PTR)start & 0xFFFF) != 0);
    check(2, GetKeyboardLayoutList(0, 0) >= 1);
    HKL polish = LoadKeyboardLayoutA("00000415", 0);
    check(3, (UINT_PTR)polish == 0x04150415);
    int count = GetKeyboardLayoutList(16, list), listed = 0;
    for (int i = 0; i < count; i++) listed |= list[i] == polish;
    check(4, listed && count == GetKeyboardLayoutList(0, 0));
    /* ActivateKeyboardLayout: the one it had back, the window and its
     * child told. */
    if (start != polish) {
        changes = child_changes = 0;
        check(5, ActivateKeyboardLayout(polish, 0) == start);
        check(6, changes == 1 && last_wparam == 238 && last_lparam == 0x04150415);
        check(7, child_changes == 1);
    }
    check(8, GetKeyboardLayout(0) == polish);
    char name[9];
    check(9, GetKeyboardLayoutNameA(name) && name[0] == '0' && name[4] == '0' && name[5] == '4' && name[6] == '1' && name[7] == '5' && !name[8]);
    /* AltGr+A in Polish (Programmers): ą. */
    BYTE state[256];
    memset(state, 0, sizeof state);
    state[0x11] = state[0x12] = 0x80;
    WCHAR out[4] = {0};
    check(10, ToUnicodeEx('A', 0x1E, state, out, 4, 0, polish) == 1 && out[0] == 0x105);
    check(11, (WORD)VkKeyScanExW(0x17C, polish) == 0x65A);
    /* A request DefWindowProc takes. */
    HKL german = LoadKeyboardLayoutA("00000407", 0);
    changes = 0;
    SendMessageA(window, WM_INPUTLANGCHANGEREQUEST, INPUTLANGCHANGE_FORWARD, (LPARAM)german);
    check(12, GetKeyboardLayout(0) == german && changes == 1 && last_wparam == 0 && last_lparam == 0x04070407);
    /* One the window refuses: nothing changes. */
    HKL french = LoadKeyboardLayoutA("0000040C", 0);
    reject = 1;
    changes = 0;
    SendMessageA(window, WM_INPUTLANGCHANGEREQUEST, INPUTLANGCHANGE_FORWARD, (LPARAM)french);
    reject = 0;
    check(13, GetKeyboardLayout(0) == german && changes == 0);
    /* French: the key right of P is a dead circumflex. */
    memset(state, 0, sizeof state);
    check(14, ToUnicodeEx(0xDD, 0x1A, state, out, 4, 0, french) == -1 && out[0] == '^');
    /* Space takes the waiting accent (as Windows keeps it for the thread). */
    check(30, ToUnicodeEx(0x20, 0x39, state, out, 4, 0, french) == 1 && out[0] == '^');
    /* The next layout of the list. */
    check(15, ActivateKeyboardLayout(HKL_NEXT, 0) == german && GetKeyboardLayout(0) != german);
    /* #694: MapVirtualKeyEx in German (QWERTZ, ü is VK_OEM_1, ´ dead). */
    check(17, MapVirtualKeyExA('Z', MAPVK_VK_TO_VSC, german) == 0x15 && MapVirtualKeyExA('Y', MAPVK_VK_TO_VSC, german) == 0x2C);
    check(18, MapVirtualKeyExA(0x15, MAPVK_VSC_TO_VK, german) == 'Z' && MapVirtualKeyExA(0x1A, MAPVK_VSC_TO_VK, german) == 0xBA);
    check(19, MapVirtualKeyExA(0xBA, MAPVK_VK_TO_CHAR, german) == 0xFC);
    check(20, MapVirtualKeyExA(0xDD, MAPVK_VK_TO_CHAR, german) == 0x800000B4);
    check(21, MapVirtualKeyExA('A', MAPVK_VK_TO_CHAR, german) == 'A');
    check(22, MapVirtualKeyExA(0xA3, MAPVK_VK_TO_VSC_EX, german) == 0xE01D && MapVirtualKeyExA(0x36, MAPVK_VSC_TO_VK_EX, german) == 0xA1
              && MapVirtualKeyExA(0x36, MAPVK_VSC_TO_VK, german) == 0x10);
    add_line("German Z->scan / OEM_1->char", MapVirtualKeyExA('Z', MAPVK_VK_TO_VSC, german), MapVirtualKeyExA(0xBA, MAPVK_VK_TO_CHAR, german));
    /* ToAsciiEx: ´ is dead (-1), then E is é; ´ then X: both. */
    WORD ascii = 0;
    memset(state, 0, sizeof state);
    int dead = ToAsciiEx(0xDD, 0x0D, state, &ascii, 0, german);
    check(23, dead == -1 && (ascii & 0xFF) == 0xB4);
    int composed = ToAsciiEx('E', 0x12, state, &ascii, 0, german);
    check(24, composed == 1 && (ascii & 0xFF) == 0xE9);
    add_line("ToAsciiEx dead / composed", (UINT_PTR)(dead & 0xFFFF), ascii);
    ToAsciiEx(0xDD, 0x0D, state, &ascii, 0, german);
    int both = ToAsciiEx('X', 0x2D, state, &ascii, 0, german);
    check(25, both == 2 && ascii == 0x78B4);
    /* Polish (Programmers): QWERTY, AltGr+A one character. */
    check(26, MapVirtualKeyExA('Z', MAPVK_VK_TO_VSC, polish) == 0x2C && MapVirtualKeyExA(0x2C, MAPVK_VSC_TO_VK, polish) == 'Z');
    state[0x11] = state[0x12] = 0x80;
    int altgr = ToAsciiEx('A', 0x1E, state, &ascii, 0, polish);
    check(27, altgr == 1);
    add_line("Polish AltGr+A ToAsciiEx / char", (UINT_PTR)altgr, ascii);
    /* The program in German: MapVirtualKey and GetKeyNameText are its. */
    ActivateKeyboardLayout(german, 0);
    check(28, MapVirtualKeyA('Z', MAPVK_VK_TO_VSC) == 0x15);
    char key_name[16];
    int name_length = GetKeyNameTextA(0x1A << 16, key_name, sizeof key_name);
    check(29, name_length == 1);
    add_line("German key 1A name / length", (BYTE)key_name[0], (UINT_PTR)name_length);
    /* #701: key names in German, the keypad's decimal key a comma. */
    name_length = GetKeyNameTextA(0x1D << 16, key_name, sizeof key_name);
    check(31, name_length == 4 && key_name[0] == 'S' && key_name[1] == 't' && key_name[2] == 'r' && key_name[3] == 'g');
    name_length = GetKeyNameTextA(0x0D << 16, key_name, sizeof key_name);
    check(32, name_length == 11 && key_name[0] == 'A' && key_name[3] == 't' && key_name[4] == '-');
    add_line("German key 0D name / length", (BYTE)key_name[0], (UINT_PTR)name_length);
    check(33, MapVirtualKeyExA(0x6E, MAPVK_VK_TO_CHAR, german) == ',');
    memset(state, 0, sizeof state);
    check(34, ToUnicodeEx(0x6E, 0x53, state, out, 4, 0, german) == 1 && out[0] == ',');
    /* #693: the new layouts, with Windows' HKLs. */
    HKL polish214 = LoadKeyboardLayoutA("00010415", 0);
    check(35, (DWORD)(UINT_PTR)polish214 == 0xF0070415);
    check(36, ToUnicodeEx(0xDB, 0x1A, state, out, 4, 0, polish214) == 1 && out[0] == 0x17C);
    HKL spanish = LoadKeyboardLayoutA("0000040A", 0);
    check(37, (UINT_PTR)spanish == 0x040A0C0A && (WORD)VkKeyScanExW(0xF1, spanish) == 0xC0);
    HKL czech = LoadKeyboardLayoutA("00000405", 0);
    check(38, ToUnicodeEx('3', 0x04, state, out, 4, 0, czech) == 1 && out[0] == 0x161);
    HKL russian = LoadKeyboardLayoutA("00000419", 0);
    check(39, (UINT_PTR)russian == 0x04190419 && ToUnicodeEx('Q', 0x10, state, out, 4, 0, russian) == 1 && out[0] == 0x439);
    add_line("Polish 214 / Russian HKL", (UINT_PTR)polish214 >> 16, (UINT_PTR)russian);
    /* Back to how it started. */
    ActivateKeyboardLayout(start, 0);
    check(16, GetKeyboardLayout(0) == start);
    add_line(failed ? "checks failed, first" : "checks passed", (UINT_PTR)first_failed, (UINT_PTR)GetKeyboardLayout(0));
    checks_done = 1;
}

void start(void) {
    WNDCLASSA wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(0);
    wc.lpszClassName = "KbdLang";
    wc.hbrBackground = (HBRUSH)(UINT_PTR)6; /* COLOR_WINDOW + 1 */
    RegisterClassA(&wc);
    wc.lpfnWndProc = child_proc;
    wc.lpszClassName = "KbdLangChild";
    RegisterClassA(&wc);
    window = CreateWindowExA(0, "KbdLang", "KBDLANG", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 60, 60, 640, 440, 0, 0, wc.hInstance, 0);
    /* WS_CHILD | WS_VISIBLE */
    CreateWindowExA(0, "KbdLangChild", "", 0x40000000 | 0x10000000, 0, 300, 10, 10, window, 0, wc.hInstance, 0);
    SetFocus(window);
    checks();
    MSG msg;
    while (GetMessageA(&msg, 0, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageA(&msg);
    }
    ExitProcess(2);
}
