/* combo2187.c: what an owner-drawn combo box sends its parent for its
   selection field (#2187).

   A shown top-level window with a button and a 150 x 200 combo box (id
   42) of each kind: CBS_DROPDOWNLIST with CBS_OWNERDRAWFIXED |
   CBS_HASSTRINGS, CBS_OWNERDRAWVARIABLE | CBS_HASSTRINGS and
   CBS_OWNERDRAWFIXED without strings (item data only), the field 18 and
   30 high (WM_MEASUREITEM's answer for item -1; the items 16), and a
   CBS_DROPDOWN with CBS_OWNERDRAWFIXED | CBS_HASSTRINGS. Three items;
   item 1's data a value above 4 GiB in a 64-bit program. Steps, each
   followed by UpdateWindow of the window:

   - made: the combo box's window and client rects, CB_GETITEMHEIGHT -1;
   - paint: nothing selected;
   - setcursel1: CB_SETCURSEL 1;
   - focus: SetFocus to the combo box (GetFocus after);
   - keydown: WM_KEYDOWN VK_DOWN sent to it;
   - blur: SetFocus to the button;
   - disabled: EnableWindow FALSE;
   - enabled: EnableWindow TRUE;
   - setcursel-1: CB_SETCURSEL -1;
   - invalidate: CB_SETCURSEL 0, then InvalidateRect of the combo box.

   Every WM_DRAWITEM the window gets: CtlType, CtlID, itemID, itemAction,
   itemState (hex), whether hwndItem is the combo box, rcItem, itemData
   (hex, whole), and the DC's text colour, background colour, background
   mode and clip box; WM_COMMAND's notification codes and WM_MEASUREITEM.
   Built without a manifest (classic controls). */
#include <windows.h>
#include <stdio.h>

static HWND main_wnd, button, combo;
static int field_height = 18;

static LRESULT CALLBACK main_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_MEASUREITEM) {
        MEASUREITEMSTRUCT *mi = (MEASUREITEMSTRUCT *)l;
        mi->itemHeight = (int)mi->itemID == -1 ? field_height : 16;
        printf("    WM_MEASUREITEM type %u id %u item %d -> %u\n", mi->CtlType, mi->CtlID, (int)mi->itemID, mi->itemHeight);
        return TRUE;
    }
    if (m == WM_DRAWITEM) {
        DRAWITEMSTRUCT *d = (DRAWITEMSTRUCT *)l;
        RECT clip;
        int region = GetClipBox(d->hDC, &clip);
        printf("    WM_DRAWITEM wParam %u type %u id %u item %d action %x state %x combo %d rc %ld %ld %ld %ld data %llx text %06lx bk %06lx mode %d clip %d %ld %ld %ld %ld\n",
               (unsigned)w, d->CtlType, d->CtlID, (int)d->itemID, d->itemAction, d->itemState, d->hwndItem == combo,
               d->rcItem.left, d->rcItem.top, d->rcItem.right, d->rcItem.bottom, (unsigned long long)d->itemData,
               (unsigned long)GetTextColor(d->hDC), (unsigned long)GetBkColor(d->hDC), GetBkMode(d->hDC),
               region, clip.left, clip.top, clip.right, clip.bottom);
        return TRUE;
    }
    if (m == WM_COMMAND && (HWND)l == combo) {
        printf("    WM_COMMAND code %u\n", HIWORD(w));
        return 0;
    }
    return DefWindowProcA(h, m, w, l);
}

static void update(void) {
    MSG msg;
    while (PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE)) {
        TranslateMessage(&msg);
        DispatchMessageA(&msg);
    }
    UpdateWindow(main_wnd);
    UpdateWindow(combo);
}

static void step(const char *name) {
    printf("  %s:\n", name);
}

static void round_of(const char *name, DWORD style, int height) {
    RECT wr, cr;
    int i;
    static const char *items[3] = {"Red", "Green", "Blue"};
    ULONG_PTR high = (ULONG_PTR)0x9ABCDEF0;
#ifdef _WIN64
    high = (ULONG_PTR)0x123456789AULL;
#endif
    field_height = height;
    printf("%s, field %d:\n", name, height);
    step("create");
    combo = CreateWindowExA(0, "COMBOBOX", "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | style, 10, 40, 150, 200, main_wnd, (HMENU)42, GetModuleHandleA(NULL), NULL);
    for (i = 0; i < 3; i++) {
        if (style & CBS_HASSTRINGS)
            SendMessageA(combo, CB_ADDSTRING, 0, (LPARAM)items[i]);
        else
            SendMessageA(combo, CB_ADDSTRING, 0, (LPARAM)(0x1110 + i));
    }
    SendMessageA(combo, CB_SETITEMDATA, 1, (LPARAM)high);
    GetWindowRect(combo, &wr);
    GetClientRect(combo, &cr);
    printf("  made: window %ld x %ld, client %ld x %ld, CB_GETITEMHEIGHT -1 %d, 0 %d\n", wr.right - wr.left, wr.bottom - wr.top,
           cr.right, cr.bottom, (int)SendMessageA(combo, CB_GETITEMHEIGHT, (WPARAM)-1, 0), (int)SendMessageA(combo, CB_GETITEMHEIGHT, 0, 0));
    step("paint");
    update();
    step("setcursel1");
    SendMessageA(combo, CB_SETCURSEL, 1, 0);
    update();
    step("focus");
    SetFocus(combo);
    printf("    focus is the combo box %d\n", GetFocus() == combo);
    update();
    step("keydown");
    SendMessageA(combo, WM_KEYDOWN, VK_DOWN, 0x00500001);
    update();
    printf("    CB_GETCURSEL %d\n", (int)SendMessageA(combo, CB_GETCURSEL, 0, 0));
    step("blur");
    SetFocus(button);
    update();
    step("disabled");
    EnableWindow(combo, FALSE);
    update();
    step("enabled");
    EnableWindow(combo, TRUE);
    update();
    step("setcursel-1");
    SendMessageA(combo, CB_SETCURSEL, (WPARAM)-1, 0);
    update();
    step("invalidate");
    SendMessageA(combo, CB_SETCURSEL, 0, 0);
    update();
    InvalidateRect(combo, NULL, TRUE);
    update();
    DestroyWindow(combo);
    combo = NULL;
    update();
}

int main(void) {
    WNDCLASSA wc = {0};
    wc.lpfnWndProc = main_proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.hbrBackground = (HBRUSH)(COLOR_BTNFACE + 1);
    wc.lpszClassName = "combo2187";
    wc.hCursor = LoadCursor(NULL, IDC_ARROW);
    RegisterClassA(&wc);
    main_wnd = CreateWindowExA(0, "combo2187", "combo2187", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 400, 300, NULL, NULL, wc.hInstance, NULL);
    button = CreateWindowExA(0, "BUTTON", "OK", WS_CHILD | WS_VISIBLE | WS_TABSTOP, 200, 40, 80, 24, main_wnd, (HMENU)1, wc.hInstance, NULL);
    SetForegroundWindow(main_wnd);
    update();
    printf("sizeof(void*)=%d\n", (int)sizeof(void *));
    round_of("CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS", CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS, 18);
    round_of("CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS", CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS, 30);
    round_of("CBS_DROPDOWNLIST | CBS_OWNERDRAWVARIABLE | CBS_HASSTRINGS", CBS_DROPDOWNLIST | CBS_OWNERDRAWVARIABLE | CBS_HASSTRINGS, 18);
    round_of("CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED", CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED, 18);
    round_of("CBS_DROPDOWN | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS", CBS_DROPDOWN | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS, 18);
    DestroyWindow(main_wnd);
    return 0;
}
