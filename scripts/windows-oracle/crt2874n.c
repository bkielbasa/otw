/* crt2874n: a child with no C runtime (#2874). It says what
 * GetStartupInfoW gives it (the block of cbReserved2/lpReserved2 as it
 * came, the standard handles), appended to rep.txt in its folder, and in
 * the mode "hop" starts a child of its own with an empty STARTUPINFO.
 *
 * cl /nologo /W3 /GS- /Od crt2874n.c /link /NODEFAULTLIB /ENTRY:entry
 *    /SUBSYSTEM:CONSOLE kernel32.lib
 */
#include <windows.h>

static HANDLE out;

static void put(const char *text)
{
    DWORD length = 0, written;
    while (text[length]) length++;
    WriteFile(out, text, length, &written, NULL);
}

static void hex(unsigned value, int digits)
{
    char text[17];
    int i;
    for (i = digits - 1; i >= 0; i--) {
        text[i] = "0123456789abcdef"[value & 15];
        value >>= 4;
    }
    text[digits] = 0;
    put(text);
}

static void decimal(unsigned value)
{
    char text[12];
    int at = 11;
    text[at] = 0;
    do {
        text[--at] = (char)('0' + value % 10);
        value /= 10;
    } while (value);
    put(text + at);
}

/* What a handle is: null, -1, or its file type (0 for none). */
static void kind(HANDLE handle)
{
    if (handle == NULL) put("null");
    else if (handle == INVALID_HANDLE_VALUE) put("-1");
    else { put("type"); decimal(GetFileType(handle)); }
}

void entry(void)
{
    STARTUPINFOW info;
    wchar_t mode[32];
    volatile unsigned char *bytes;
    unsigned i, shown;
    mode[0] = 0;
    GetEnvironmentVariableW(L"CRT2874_MODE", mode, 32);
    out = CreateFileW(L"rep.txt", FILE_APPEND_DATA, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    GetStartupInfoW(&info);
    put(mode[0] == 'l' ? "  leaf: " : "  raw: ");
    put("cb="); decimal(info.cb);
    put(" flags="); hex(info.dwFlags, 8);
    put(" cbReserved2="); decimal(info.cbReserved2);
    put(" lpReserved2="); put(info.lpReserved2 ? "set" : "null");
    put(" bytes=");
    bytes = info.lpReserved2;
    shown = info.cbReserved2 < 8 ? info.cbReserved2 : 8;
    if (bytes) for (i = 0; i < shown; i++) hex(bytes[i], 2);
    put(" info-std=");
    kind(info.hStdInput); put(","); kind(info.hStdOutput); put(","); kind(info.hStdError);
    put(" std=");
    kind(GetStdHandle(STD_INPUT_HANDLE)); put(","); kind(GetStdHandle(STD_OUTPUT_HANDLE)); put(","); kind(GetStdHandle(STD_ERROR_HANDLE));
    put(" desktop="); put(info.lpDesktop && info.lpDesktop[0] ? "set" : "none");
    put(" title="); put(info.lpTitle && info.lpTitle[0] ? "set" : "none");
    put("\r\n");
    if (mode[0] == 'h') {
        /* A child of its own: an empty STARTUPINFO, handles inherited. */
        STARTUPINFOW own;
        PROCESS_INFORMATION made;
        wchar_t path[MAX_PATH];
        DWORD code = 0xdead;
        volatile char *zero = (volatile char *)&own;
        for (i = 0; i < sizeof own; i++) zero[i] = 0;
        own.cb = sizeof own;
        GetModuleFileNameW(NULL, path, MAX_PATH);
        SetEnvironmentVariableW(L"CRT2874_MODE", L"leaf");
        if (CreateProcessW(path, NULL, NULL, NULL, TRUE, 0, NULL, NULL, &own, &made)) {
            if (WaitForSingleObject(made.hProcess, 30000) != WAIT_OBJECT_0) TerminateProcess(made.hProcess, 0xbad);
            GetExitCodeProcess(made.hProcess, &code);
            put("  hop: its child exit="); hex(code, 8); put("\r\n");
        } else {
            put("  hop: no child, error "); decimal(GetLastError()); put("\r\n");
        }
    }
    CloseHandle(out);
    ExitProcess(0);
}
