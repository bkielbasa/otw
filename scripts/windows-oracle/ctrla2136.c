/* ctrla2136.c: Ctrl+A in an edit control, and the key state and characters
   a window gets for keys typed in one burst (#2136).

   Three edits in one top-level window (a single-line edit, a multiline
   edit and a CBS_DROPDOWN combo box's edit), each subclassed to print the
   key and character messages it gets with GetKeyState of Ctrl, Shift and
   Alt as it handles them. Rounds, each for each edit, the text "hello
   world" and the caret at 0 before it:

   - char01: WM_CHAR 0x01 sent, Ctrl up in the thread's key state;
   - char01ctrl: the same with Ctrl down (SetKeyboardState);
   - keydown: WM_KEYDOWN 'A' and WM_KEYUP 'A' sent, Ctrl down, no WM_CHAR;
   - sendinput: Ctrl down, A down, A up, Ctrl up in one SendInput, then
     the queue pumped (GetMessage, TranslateMessage, DispatchMessage);
   - keybd: the same four as keybd_event calls, nothing pumped between;
   - dialog: the SendInput burst pumped through IsDialogMessage;
   - shift: Shift down, A down, A up, Shift up in one SendInput;
   - alt: Alt down, F down, F up, Alt up in one SendInput.

   After each: EM_GETSEL and the text. Built with a comctl32 6 manifest and
   without (-DNOMANIFEST). */
#include <windows.h>
#include <stdio.h>

#ifndef NOMANIFEST
#pragma comment(linker, "\"/manifestdependency:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static HWND main_wnd, combo, edits[3];
static WNDPROC orig[3];
static const char *names[3] = {"single", "multi", "combo"};

static int down(int vk) { return (GetKeyState(vk) & 0x8000) != 0; }

static LRESULT CALLBACK sub(HWND h, UINT m, WPARAM w, LPARAM l) {
    int i;
    for (i = 0; i < 3; i++)
        if (edits[i] == h) break;
    if (i == 3) return 0;
    if ((m >= WM_KEYDOWN && m <= WM_SYSDEADCHAR) && m != WM_DEADCHAR)
        printf("  %s msg=%04X w=%02X l=%08X ctrl=%d shift=%d alt=%d\n", names[i], m, (unsigned)w, (unsigned)l, down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU));
    return CallWindowProcA(orig[i], h, m, w, l);
}

static LRESULT CALLBACK main_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    return DefWindowProcA(h, m, w, l);
}

static void pump(int dialog) {
    MSG msg;
    while (MsgWaitForMultipleObjects(0, NULL, FALSE, 400, QS_ALLINPUT) != WAIT_TIMEOUT) {
        while (PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE)) {
            if (dialog && IsDialogMessageA(main_wnd, &msg)) continue;
            TranslateMessage(&msg);
            DispatchMessageA(&msg);
        }
    }
}

static void set_ctrl(int on) {
    BYTE ks[256];
    GetKeyboardState(ks);
    ks[VK_CONTROL] = ks[VK_LCONTROL] = on ? 0x80 : 0;
    SetKeyboardState(ks);
}

static void reset(int i) {
    if (i == 2) SetWindowTextA(combo, "hello world");
    else SetWindowTextA(edits[i], "hello world");
    SetForegroundWindow(main_wnd);
    SetFocus(edits[i]);
    SendMessageA(edits[i], EM_SETSEL, 0, 0);
    pump(0);
}

static void report(int i, const char *round) {
    DWORD s = 0, e = 0;
    char text[64] = "";
    SendMessageA(edits[i], EM_GETSEL, (WPARAM)&s, (LPARAM)&e);
    GetWindowTextA(edits[i], text, sizeof text);
    printf("%s %s sel=%u,%u text=\"%s\" foreground=%d focus=%d\n", round, names[i], (unsigned)s, (unsigned)e, text, GetForegroundWindow() == main_wnd, GetFocus() == edits[i]);
}

static void burst(WORD mod, WORD key) {
    INPUT in[4];
    UINT sent;
    ZeroMemory(in, sizeof in);
    for (int k = 0; k < 4; k++) in[k].type = INPUT_KEYBOARD;
    in[0].ki.wVk = mod;
    in[1].ki.wVk = key;
    in[2].ki.wVk = key;
    in[2].ki.dwFlags = KEYEVENTF_KEYUP;
    in[3].ki.wVk = mod;
    in[3].ki.dwFlags = KEYEVENTF_KEYUP;
    sent = SendInput(4, in, sizeof in[0]);
    printf("  SendInput %02X+%02X: %u\n", mod, key, sent);
}

int main(void) {
    WNDCLASSA wc = {0};
    wc.lpfnWndProc = main_proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = "ctrla2136";
    wc.hbrBackground = (HBRUSH)(COLOR_BTNFACE + 1);
    RegisterClassA(&wc);
    main_wnd = CreateWindowExA(0, "ctrla2136", "ctrla2136", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 400, 300, NULL, NULL, wc.hInstance, NULL);
    edits[0] = CreateWindowExA(WS_EX_CLIENTEDGE, "EDIT", "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL, 10, 10, 200, 24, main_wnd, (HMENU)101, wc.hInstance, NULL);
    edits[1] = CreateWindowExA(WS_EX_CLIENTEDGE, "EDIT", "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_MULTILINE | ES_AUTOVSCROLL, 10, 40, 200, 60, main_wnd, (HMENU)102, wc.hInstance, NULL);
    combo = CreateWindowExA(0, "COMBOBOX", "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | CBS_DROPDOWN | CBS_AUTOHSCROLL, 10, 110, 200, 120, main_wnd, (HMENU)103, wc.hInstance, NULL);
    edits[2] = FindWindowExA(combo, NULL, "EDIT", NULL);
    printf("combo edit found %d\n", edits[2] != NULL);
    if (!edits[2]) return 1;
    for (int i = 0; i < 3; i++) orig[i] = (WNDPROC)SetWindowLongPtrA(edits[i], GWLP_WNDPROC, (LONG_PTR)sub);
    ShowWindow(main_wnd, SW_SHOW);
    SetForegroundWindow(main_wnd);
    pump(0);
    for (int i = 0; i < 3; i++) {
        reset(i);
        set_ctrl(0);
        SendMessageA(edits[i], WM_CHAR, 0x01, 0x001E0001);
        report(i, "char01");

        reset(i);
        set_ctrl(1);
        SendMessageA(edits[i], WM_CHAR, 0x01, 0x001E0001);
        set_ctrl(0);
        report(i, "char01ctrl");

        reset(i);
        set_ctrl(1);
        SendMessageA(edits[i], WM_KEYDOWN, 'A', 0x001E0001);
        SendMessageA(edits[i], WM_KEYUP, 'A', 0xC01E0001);
        set_ctrl(0);
        report(i, "keydown");

        reset(i);
        burst(VK_CONTROL, 'A');
        pump(0);
        report(i, "sendinput");

        reset(i);
        keybd_event(VK_CONTROL, 0x1D, 0, 0);
        keybd_event('A', 0x1E, 0, 0);
        keybd_event('A', 0x1E, KEYEVENTF_KEYUP, 0);
        keybd_event(VK_CONTROL, 0x1D, KEYEVENTF_KEYUP, 0);
        pump(0);
        report(i, "keybd");

        reset(i);
        burst(VK_CONTROL, 'A');
        pump(1);
        report(i, "dialog");

        reset(i);
        burst(VK_SHIFT, 'A');
        pump(0);
        report(i, "shift");

        reset(i);
        burst(VK_MENU, 'F');
        pump(0);
        report(i, "alt");
    }
    DestroyWindow(main_wnd);
    return 0;
}
