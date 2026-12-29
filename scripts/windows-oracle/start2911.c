/* What Notepad3 calls before its window is there (#2911): USER32's
 * SetWindowCompositionAttribute, by attribute, size, value and window, and
 * what the DWM's dark mode attribute then says; SHLWAPI's
 * StrFormatByteSizeEx, by number, flags and room.
 *
 * cl /nologo /W3 /MT start2911.c user32.lib shlwapi.lib dwmapi.lib
 */
#include <windows.h>
#include <shlwapi.h>
#include <dwmapi.h>
#include <stdio.h>

typedef struct { DWORD attribute; void *data; SIZE_T size; } COMPOSITION;
typedef BOOL (WINAPI *SETWCA)(HWND, COMPOSITION *);
static SETWCA set_wca;

static void wca(const char *what, HWND window, DWORD attribute, void *data, SIZE_T size)
{
    COMPOSITION c;
    BOOL ok;
    DWORD error;
    c.attribute = attribute;
    c.data = data;
    c.size = size;
    SetLastError(0xBEEF);
    ok = set_wca(window, &c);
    error = GetLastError();
    printf("wca %s %lu size %lu: %d err %lu\n", what, attribute, (unsigned long)size, ok, error);
}

static void dark(const char *what, HWND window)
{
    BOOL value = 0x55;
    HRESULT hr = DwmGetWindowAttribute(window, 20, &value, sizeof value);
    printf("dark %s: %08lX %X\n", what, hr, value);
}

static void windows_part(void)
{
    static BYTE data[256];
    static const SIZE_T sizes[] = {0, 1, 3, 4, 5, 8, 16, 64};
    HWND top, child, message, gone;
    BOOL on = 1, off = 0, two = 2;
    DWORD i;
    HMODULE user = GetModuleHandleA("user32.dll");
    set_wca = (SETWCA)GetProcAddress(user, "SetWindowCompositionAttribute");
    printf("wca there %d\n", set_wca != NULL);
    if (!set_wca)
        return;
    top = CreateWindowA("Static", "t", WS_OVERLAPPEDWINDOW, 0, 0, 200, 100, NULL, NULL, NULL, NULL);
    child = CreateWindowA("Static", "c", WS_CHILD, 0, 0, 50, 50, top, NULL, NULL, NULL);
    message = CreateWindowA("Static", "m", 0, 0, 0, 0, 0, HWND_MESSAGE, NULL, NULL, NULL);
    gone = CreateWindowA("Static", "g", WS_OVERLAPPEDWINDOW, 0, 0, 9, 9, NULL, NULL, NULL, NULL);
    DestroyWindow(gone);
    /* The dark mode colours' attribute. */
    dark("at first", top);
    wca("on", top, 26, &on, 4);
    dark("on", top);
    wca("off", top, 26, &off, 4);
    dark("off", top);
    wca("two", top, 26, &two, 4);
    dark("two", top);
    for (i = 0; i < sizeof sizes / sizeof sizes[0]; i++) {
        data[0] = 1;
        wca("top", top, 26, data, sizes[i]);
    }
    wca("nodata", top, 26, NULL, 4);
    wca("nodata", top, 26, NULL, 0);
    wca("child", child, 26, &on, 4);
    dark("child", child);
    wca("message", message, 26, &on, 4);
    wca("none", NULL, 26, &on, 4);
    wca("gone", gone, 26, &on, 4);
    wca("desktop", GetDesktopWindow(), 26, &on, 4);
    SetLastError(0xBEEF);
    i = set_wca(top, NULL);
    printf("wca nostruct: %lu err %lu\n", i, GetLastError());
    ShowWindow(top, SW_SHOWNOACTIVATE);
    wca("shown", top, 26, &on, 4);
    dark("shown", top);
    /* The others, everything 0. */
    ZeroMemory(data, sizeof data);
    for (i = 0; i <= 30; i++) {
        wca("zero", top, i, data, 4);
        wca("zero", top, i, data, 16);
    }
}

static void size_part(void)
{
    static const ULONGLONG numbers[] = {
        0, 1, 532, 999, 1000, 1023, 1024, 1029, 1030, 1034, 1035, 1340, 1536, 2047, 10188, 10189, 10239, 10240, 10290, 10291, 10292, 23506, 23507, 102348, 102349, 102399, 102400,
        102911, 102912, 1022975, 1022976, 1023487, 1023488, 1023999, 1024000, 1048575, 1048576, 1053818, 1053819, 2400016, 2400000000ULL, 2400000000000ULL, 1072693247ULL, 1072693248ULL,
        2400000000000000ULL, 2400000000000000000ULL, 9223372036854775807ULL, 9223372036854775808ULL, 18446744073709551615ULL};
    WCHAR text[64];
    HRESULT hr;
    int i, flags, room;
    for (i = 0; i < (int)(sizeof numbers / sizeof numbers[0]); i++)
        for (flags = 1; flags <= 2; flags++) {
            text[0] = 0;
            SetLastError(0xBEEF);
            hr = StrFormatByteSizeEx(numbers[i], (SFBS_FLAGS)flags, text, 64);
            printf("size %llu flags %d: %08lX [%ls] err %lu\n", numbers[i], flags, hr, text, GetLastError());
        }
    for (flags = 0; flags <= 9; flags++) {
        wcscpy(text, L"zz");
        hr = StrFormatByteSizeEx(2047, (SFBS_FLAGS)flags, text, 64);
        printf("flags %d: %08lX [%ls]\n", flags, hr, text);
    }
    for (room = 0; room <= 9; room++) {
        wcscpy(text, L"zzzzzzzzzzzz");
        hr = StrFormatByteSizeEx(2047, SFBS_FLAGS_TRUNCATE_UNDISPLAYED_DECIMAL_DIGITS, text, room);
        printf("room %d: %08lX [%ls] next %04X\n", room, hr, text, text[room]);
    }
    for (room = 5; room <= 9; room++) {
        wcscpy(text, L"zzzzzzzzzzzz");
        hr = StrFormatByteSizeEx(532, SFBS_FLAGS_TRUNCATE_UNDISPLAYED_DECIMAL_DIGITS, text, room);
        printf("bytes room %d: %08lX [%ls]\n", room, hr, text);
    }
}

int main(int argc, char **argv)
{
    setvbuf(stdout, NULL, _IONBF, 0);
    if (argc > 1 && argv[1][0] == 'w')
        windows_part();
    else
        size_part();
    return 0;
}
