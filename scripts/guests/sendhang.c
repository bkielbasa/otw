/* SENDHANG.EXE: a program whose first thread stands still in SendMessage
 * (#858). Its second thread makes a window and never looks for messages;
 * the first thread shows "Send hang" and, when its window is clicked (or,
 * started with a command line ending in `h`, after three seconds), sends
 * the second thread's window a message. On Windows that SendMessage never
 * comes back, and the window is "(Not responding)" five seconds later;
 * the same on OTW, where the desktop then offers to close the program
 * and Task Manager ends it. The title says how far it got: "Send hang",
 * "Send hang - sending", and "Send hang - came back" if the call ever
 * returned (it must not).
 *
 * Built by scripts/build-sendhang-guest.sh (llvm-mingw's clang, no C
 * library).
 */
#include <windows.h>

static HWND silent_window;
static HANDLE ready;

static LRESULT CALLBACK proc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam)
{
    switch (message) {
    case WM_TIMER:
        KillTimer(hwnd, 1);
        /* fall through */
    case WM_LBUTTONDOWN:
        if (hwnd == silent_window)
            break;
        SetWindowTextA(hwnd, "Send hang - sending");
        UpdateWindow(hwnd);
        SendMessageA(silent_window, WM_NULL, 0, 0);
        SetWindowTextA(hwnd, "Send hang - came back");
        return 0;
    case WM_DESTROY:
        if (hwnd != silent_window)
            PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcA(hwnd, message, wparam, lparam);
}

static DWORD WINAPI silent(void *param)
{
    (void)param;
    silent_window = CreateWindowExA(0, "otw-sendhang", "silent", WS_OVERLAPPED, 0, 0, 10, 10, 0, 0, GetModuleHandleA(0), 0);
    SetEvent(ready);
    Sleep(INFINITE);
    return 0;
}

void start(void)
{
    WNDCLASSA cls;
    const char *command = GetCommandLineA();
    HWND hwnd;
    MSG msg;
    int length = 0, i;
    for (i = 0; i < (int)sizeof cls; i++)
        ((char *)&cls)[i] = 0;
    cls.lpfnWndProc = proc;
    cls.hInstance = GetModuleHandleA(0);
    cls.lpszClassName = "otw-sendhang";
    cls.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    cls.hCursor = LoadCursorA(0, (LPCSTR)IDC_ARROW);
    RegisterClassA(&cls);
    ready = CreateEventA(0, FALSE, FALSE, 0);
    CreateThread(0, 0, silent, 0, 0, 0);
    WaitForSingleObject(ready, INFINITE);
    hwnd = CreateWindowExA(0, "otw-sendhang", "Send hang", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 120, 120, 420, 220, 0, 0, cls.hInstance, 0);
    while (command[length])
        length++;
    while (length && command[length - 1] == ' ')
        length--;
    if (length && command[length - 1] == 'h')
        SetTimer(hwnd, 1, 3000, 0);
    while (GetMessageA(&msg, 0, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageA(&msg);
    }
    ExitProcess(0);
}
