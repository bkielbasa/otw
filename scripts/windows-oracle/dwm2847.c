/* DwmInvalidateIconicBitmaps' answer for windows of every kind (#2847).
 *
 * cl /nologo /W3 /MT dwm2847.c user32.lib dwmapi.lib
 */
#include <windows.h>
#include <dwmapi.h>
#include <stdio.h>

static int asked;

static LRESULT CALLBACK proc(HWND h, UINT m, WPARAM w, LPARAM l)
{
    if (m == 0x0323 || m == 0x0326) asked++; /* WM_DWMSENDICONICTHUMBNAIL, ...LIVEPREVIEWBITMAP */
    return DefWindowProcW(h, m, w, l);
}

static void say(const char *name, HWND h)
{
    MSG msg;
    HRESULT hr;
    DWORD error;
    asked = 0;
    SetLastError(12345);
    hr = DwmInvalidateIconicBitmaps(h);
    error = GetLastError();
    while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE)) DispatchMessageW(&msg);
    printf("%s hr=%08lx error=%lu asked=%d\n", name, hr, error, asked);
}

int main(void)
{
    WNDCLASSW wc = { 0 };
    HWND top, hidden, child, gone, message;
    BOOL on = TRUE, composed = FALSE;

    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"dwm2847";
    RegisterClassW(&wc);
    top = CreateWindowW(L"dwm2847", L"a", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 200, 100, NULL, NULL, wc.hInstance, NULL);
    hidden = CreateWindowW(L"dwm2847", L"b", WS_OVERLAPPEDWINDOW, 0, 0, 200, 100, NULL, NULL, wc.hInstance, NULL);
    child = CreateWindowW(L"dwm2847", L"c", WS_CHILD | WS_VISIBLE, 0, 0, 20, 10, top, NULL, wc.hInstance, NULL);
    gone = CreateWindowW(L"dwm2847", L"d", WS_OVERLAPPEDWINDOW, 0, 0, 200, 100, NULL, NULL, wc.hInstance, NULL);
    message = CreateWindowW(L"dwm2847", L"e", 0, 0, 0, 0, 0, HWND_MESSAGE, NULL, wc.hInstance, NULL);
    DestroyWindow(gone);
    DwmIsCompositionEnabled(&composed);
    printf("composed=%d\n", composed);
    say("top", top);
    say("hidden", hidden);
    say("child", child);
    say("message", message);
    say("null", NULL);
    say("no-window", (HWND)(ULONG_PTR)0x12345678);
    say("destroyed", gone);
    say("desktop", GetDesktopWindow());
    say("another-process", GetShellWindow() ? GetShellWindow() : FindWindowW(NULL, NULL));
    printf("has-iconic=%08lx\n", DwmSetWindowAttribute(top, DWMWA_HAS_ICONIC_BITMAP, &on, sizeof on));
    printf("force-iconic=%08lx\n", DwmSetWindowAttribute(top, DWMWA_FORCE_ICONIC_REPRESENTATION, &on, sizeof on));
    say("top-iconic", top);
    ShowWindow(top, SW_MINIMIZE);
    say("top-iconic-minimized", top);
    return 0;
}
