/* What a typed character and the keys that move a page or to an end do to
 * a list box and to a drop-down combo box (#2953): LibreOffice's Save As
 * has its file types in a drop-down list, where W goes to the first Word.
 *
 * For a list box (one selected, sorted and not; several selected; one with
 * WM_CHARTOITEM; an owner-drawn one without strings) and a combo box
 * (CBS_DROPDOWNLIST sorted and not, CBS_DROPDOWN, closed and dropped): each
 * WM_CHAR or WM_KEYDOWN sent, the selection after it, the top item, and the
 * WM_COMMAND, WM_CHARTOITEM and WM_VKEYTOITEM the parent got meanwhile.
 * "pause" is 3 s with nothing typed.
 *
 *   lbchar2953.exe
 *
 * cl /nologo /W3 /MT lbchar2953.c user32.lib gdi32.lib
 *    (and with /DV6 /Felbchar2953v6.exe: comctl32 version 6's)
 */
#define UNICODE
#define _UNICODE
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>

#ifdef V6
#pragma comment(lib, "comctl32.lib")
#pragma comment(linker, "\"/manifestdependency:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static int g_quiet = 1;
static int g_answer = -1; /* What the parent answers WM_CHARTOITEM. */

static LRESULT CALLBACK parent_proc(HWND h, UINT m, WPARAM w, LPARAM l)
{
    if (!g_quiet) {
        if (m == WM_COMMAND)
            printf(" cmd=%d", HIWORD(w));
        else if (m == WM_CHARTOITEM || m == WM_VKEYTOITEM)
            printf(" %s=%x,%d", m == WM_CHARTOITEM ? "char" : "vkey", LOWORD(w), (short)HIWORD(w));
    }
    switch (m) {
    case WM_CHARTOITEM:
    case WM_VKEYTOITEM:
        return g_answer;
    case WM_MEASUREITEM:
        ((MEASUREITEMSTRUCT *)l)->itemHeight = 16;
        return TRUE;
    case WM_DRAWITEM:
        return TRUE;
    }
    return DefWindowProcW(h, m, w, l);
}

static HWND g_parent;
static const wchar_t *g_items[] = {L"cherry", L"apple", L"banana", L"alpha", L"Beta", L"apricot", L"beta two", L"1 one",
                                   L"delta", L"date", L" space", L"\x0142" L"ata", L"Bert", L"fig", L"grape", L"kiwi"};

static void state(HWND h, int combo)
{
    if (combo)
        printf(" -> sel %d top %d dropped %d", (int)SendMessageW(h, CB_GETCURSEL, 0, 0), (int)SendMessageW(h, CB_GETTOPINDEX, 0, 0),
               (int)SendMessageW(h, CB_GETDROPPEDSTATE, 0, 0));
    else {
        int i, n = (int)SendMessageW(h, LB_GETCOUNT, 0, 0);
        printf(" -> sel %d caret %d top %d", (int)SendMessageW(h, LB_GETCURSEL, 0, 0), (int)SendMessageW(h, LB_GETCARETINDEX, 0, 0),
               (int)SendMessageW(h, LB_GETTOPINDEX, 0, 0));
        if (GetWindowLongW(h, GWL_STYLE) & (LBS_MULTIPLESEL | LBS_EXTENDEDSEL)) {
            printf(" marked");
            for (i = 0; i < n; i++)
                if (SendMessageW(h, LB_GETSEL, i, 0) > 0)
                    printf(" %d", i);
        }
    }
    printf("\n");
}

static void step(HWND h, HWND to, int combo, UINT m, WPARAM w)
{
    printf("  %s %x:", m == WM_CHAR ? "char" : "key", (unsigned)w);
    g_quiet = 0;
    SendMessageW(to, m, w, 1);
    g_quiet = 1;
    state(h, combo);
}

static void pause3(void)
{
    MSG msg;
    DWORD start = GetTickCount();
    while (GetTickCount() - start < 3000) {
        while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE))
            DispatchMessageW(&msg);
        Sleep(20);
    }
    printf("  pause\n");
}

static void round_of(const char *name, const wchar_t *cls, DWORD style, int drop, int start)
{
    int combo = !lstrcmpW(cls, L"ComboBox"), i;
    HWND h = CreateWindowExW(0, cls, L"", WS_CHILD | WS_VISIBLE | WS_VSCROLL | style, 10, 10, 160, combo ? 120 : 84, g_parent, (HMENU)40, NULL, NULL);
    HWND to = h;
    printf("round %s style %x\n", name, (unsigned)style);
    for (i = 0; i < (int)(sizeof g_items / sizeof g_items[0]); i++)
        SendMessageW(h, combo ? CB_ADDSTRING : LB_ADDSTRING, 0, (LPARAM)g_items[i]);
    SendMessageW(h, combo ? CB_SETCURSEL : LB_SETCURSEL, start, 0);
    SetFocus(h);
    if (drop)
        SendMessageW(h, CB_SHOWDROPDOWN, TRUE, 0);
    to = GetFocus();
    if (to != h && !IsChild(h, to))
        to = h;
    printf("  start");
    state(h, combo);
    {
        static const wchar_t typed[] = L"bbbbb";
        for (i = 0; typed[i]; i++)
            step(h, to, combo, WM_CHAR, typed[i]);
        pause3();
        step(h, to, combo, WM_CHAR, L'a');
        step(h, to, combo, WM_CHAR, L'p');
        step(h, to, combo, WM_CHAR, L'r');
        pause3();
        step(h, to, combo, WM_CHAR, L'B');
        step(h, to, combo, WM_CHAR, L'e');
        step(h, to, combo, WM_CHAR, L'z');
        pause3();
        step(h, to, combo, WM_CHAR, L'z');
        step(h, to, combo, WM_CHAR, L' ');
        step(h, to, combo, WM_CHAR, L'1');
        pause3();
        step(h, to, combo, WM_CHAR, 0x0142);
        step(h, to, combo, WM_CHAR, 0x02);
        step(h, to, combo, WM_CHAR, L'\b');
        pause3();
    }
    if (GetWindow(h, GW_CHILD) == NULL || !combo || (style & 3) == 3) {
        static const WPARAM keys[] = {VK_HOME, VK_NEXT, VK_NEXT, VK_NEXT, VK_NEXT, VK_NEXT, VK_PRIOR, VK_PRIOR, VK_END, VK_END,
                                      VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_DOWN, VK_HOME, VK_UP, VK_SPACE, VK_INSERT};
        for (i = 0; i < (int)(sizeof keys / sizeof keys[0]); i++)
            step(h, to, combo, WM_KEYDOWN, keys[i]);
    }
    if (drop)
        SendMessageW(h, CB_SHOWDROPDOWN, FALSE, 0);
    DestroyWindow(h);
    fflush(stdout);
}

int main(void)
{
    WNDCLASSW wc = {0};
    int answer;
#ifdef V6
    INITCOMMONCONTROLSEX init = {sizeof init, ICC_STANDARD_CLASSES};
    InitCommonControlsEx(&init);
#endif
    setvbuf(stdout, NULL, _IOFBF, 1 << 16);
    wc.lpfnWndProc = parent_proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"LbChar2953";
    RegisterClassW(&wc);
    g_parent = CreateWindowExW(0, L"LbChar2953", L"typing", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 40, 40, 300, 300, NULL, NULL, wc.hInstance, NULL);
    SetForegroundWindow(g_parent);
    round_of("list", L"ListBox", LBS_NOTIFY, 0, -1);
    round_of("list-from-9", L"ListBox", LBS_NOTIFY, 0, 9);
    round_of("list-sorted", L"ListBox", LBS_NOTIFY | LBS_SORT, 0, -1);
    round_of("list-multiple", L"ListBox", LBS_NOTIFY | LBS_MULTIPLESEL, 0, -1);
    round_of("list-extended", L"ListBox", LBS_NOTIFY | LBS_EXTENDEDSEL, 0, -1);
    for (answer = -2; answer <= 4; answer += 3) {
        char name[40];
        g_answer = answer;
        sprintf(name, "list-keys-answer%d", answer);
        round_of(name, L"ListBox", LBS_NOTIFY | LBS_WANTKEYBOARDINPUT, 0, 2);
        sprintf(name, "list-drawn-answer%d", answer);
        round_of(name, L"ListBox", LBS_NOTIFY | LBS_OWNERDRAWFIXED, 0, 2);
    }
    g_answer = -1;
    round_of("droplist", L"ComboBox", CBS_DROPDOWNLIST, 0, 0);
    round_of("droplist-none", L"ComboBox", CBS_DROPDOWNLIST, 0, -1);
    round_of("droplist-sorted", L"ComboBox", CBS_DROPDOWNLIST | CBS_SORT, 0, 0);
    round_of("droplist-dropped", L"ComboBox", CBS_DROPDOWNLIST, 1, 0);
    round_of("droplist-sorted-dropped", L"ComboBox", CBS_DROPDOWNLIST | CBS_SORT, 1, 0);
    round_of("droplist-drawn", L"ComboBox", CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS, 0, 0);
    DestroyWindow(g_parent);
    fflush(stdout);
    return 0;
}
