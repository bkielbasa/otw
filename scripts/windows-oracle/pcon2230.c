/* Pseudoconsoles (#2230): what a program started with
 * PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE finds, which input records the bytes
 * written to the input pipe become, and what the output pipe carries.
 * cl /nologo /W3 pcon2230.c user32.lib
 * pcon2230.exe             every test, in order
 * pcon2230.exe child KIND FILE   the program in the pseudoconsole */
#define _WIN32_WINNT 0x0A00
#define NTDDI_VERSION 0x0A000006
#include <windows.h>
#include <stdio.h>
#include <string.h>

static char out_text[65536];
static volatile LONG out_len;
static HANDLE from_console;

static DWORD WINAPI collect(void *unused)
{
    char piece[512];
    DWORD got;
    (void)unused;
    while (ReadFile(from_console, piece, sizeof piece, &got, NULL) && got) {
        LONG at = out_len;
        if (at + (LONG)got < (LONG)sizeof out_text) {
            memcpy(out_text + at, piece, got);
            out_len = at + got;
        }
    }
    return 0;
}

static void show(const char *label, const char *text, int len)
{
    int i;
    printf("%s ", label);
    for (i = 0; i < len; i++) {
        unsigned char c = (unsigned char)text[i];
        if (c == 0x1B) printf("\\e");
        else if (c == '\r') printf("\\r");
        else if (c == '\n') printf("\\n");
        else if (c < 0x20 || c >= 0x7F || c == '\\') printf("\\x%02x", c);
        else putchar(c);
    }
    printf("\n");
}

static FILE *report;

static BOOL WINAPI on_ctrl(DWORD event)
{
    fprintf(report, "ctrl event %lu\n", event);
    fflush(report);
    return event == CTRL_C_EVENT;
}

static int child(const char *kind, const char *file)
{
    HANDLE in = GetStdHandle(STD_INPUT_HANDLE), out = GetStdHandle(STD_OUTPUT_HANDLE), err = GetStdHandle(STD_ERROR_HANDLE);
    HANDLE ready = OpenEventA(EVENT_MODIFY_STATE, FALSE, "pcon2230-ready");
    DWORD mode, n, list[8];
    report = fopen(file, "w");
    if (!report) return 9;
    if (!strcmp(kind, "std")) {
        CONSOLE_SCREEN_BUFFER_INFO info;
        mode = 0xFFFFFFFF;
        n = GetConsoleMode(in, &mode);
        fprintf(report, "in type %lu mode %lu %#lx\n", GetFileType(in), n, mode);
        mode = 0xFFFFFFFF;
        n = GetConsoleMode(out, &mode);
        fprintf(report, "out type %lu mode %lu %#lx\n", GetFileType(out), n, mode);
        mode = 0xFFFFFFFF;
        n = GetConsoleMode(err, &mode);
        fprintf(report, "err type %lu mode %lu %#lx\n", GetFileType(err), n, mode);
        fprintf(report, "processes %lu cp %u %u\n", GetConsoleProcessList(list, 8), GetConsoleCP(), GetConsoleOutputCP());
        if (GetConsoleScreenBufferInfo(CreateFileA("CONOUT$", GENERIC_READ | GENERIC_WRITE, 3, NULL, OPEN_EXISTING, 0, NULL), &info))
            fprintf(report, "size %d,%d window %d,%d-%d,%d cursor %d,%d\n", info.dwSize.X, info.dwSize.Y, info.srWindow.Left, info.srWindow.Top,
                    info.srWindow.Right, info.srWindow.Bottom, info.dwCursorPosition.X, info.dwCursorPosition.Y);
        fclose(report);
        return 7;
    }
    if (!strcmp(kind, "keys") || !strcmp(kind, "vtkeys")) {
        INPUT_RECORD records[64];
        DWORD i;
        SetConsoleMode(in, kind[0] == 'v' ? ENABLE_VIRTUAL_TERMINAL_INPUT : 0);
        FlushConsoleInputBuffer(in);
        SetEvent(ready);
        while (WaitForSingleObject(in, 3000) == WAIT_OBJECT_0 && ReadConsoleInputW(in, records, 64, &n)) {
            for (i = 0; i < n; i++) {
                KEY_EVENT_RECORD *k = &records[i].Event.KeyEvent;
                if (records[i].EventType == KEY_EVENT)
                    fprintf(report, "key %s vk %02x ch %04x state %#lx rep %u\n", k->bKeyDown ? "down" : "up", k->wVirtualKeyCode, k->uChar.UnicodeChar, k->dwControlKeyState, k->wRepeatCount);
                else
                    fprintf(report, "record %u\n", records[i].EventType);
            }
            fflush(report);
        }
        fclose(report);
        return 0;
    }
    if (!strcmp(kind, "line")) {
        WCHAR text[128];
        SetEvent(ready);
        for (;;) {
            DWORD i;
            n = 0;
            if (!ReadConsoleW(in, text, 128, &n, NULL)) {
                fprintf(report, "read fails %lu\n", GetLastError());
                break;
            }
            fprintf(report, "line");
            for (i = 0; i < n; i++) fprintf(report, " %04x", text[i]);
            fprintf(report, "\n");
            if (n && text[0] == 'q') break;
        }
        fclose(report);
        return 0;
    }
    if (!strcmp(kind, "out")) {
        COORD home = {0, 0}, at = {5, 3};
        CONSOLE_SCREEN_BUFFER_INFO info;
        WriteFile(out, "one\r\ntwo\n", 9, &n, NULL);
        Sleep(300);
        SetConsoleTitleA("a title");
        Sleep(300);
        SetConsoleTextAttribute(out, 0x1C);
        WriteConsoleA(out, "red", 3, &n, NULL);
        SetConsoleTextAttribute(out, 7);
        Sleep(300);
        GetConsoleScreenBufferInfo(out, &info);
        fprintf(report, "cursor %d,%d\n", info.dwCursorPosition.X, info.dwCursorPosition.Y);
        SetConsoleCursorPosition(out, at);
        WriteConsoleA(out, "at", 2, &n, NULL);
        Sleep(300);
        FillConsoleOutputCharacterA(out, ' ', info.dwSize.X * info.dwSize.Y, home, &n);
        SetConsoleCursorPosition(out, home);
        Sleep(300);
        SetConsoleMode(out, ENABLE_PROCESSED_OUTPUT | ENABLE_WRAP_AT_EOL_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
        WriteConsoleA(out, "\x1b[32mgreen\x1b[0m", 14, &n, NULL);
        Sleep(300);
        fclose(report);
        return 0;
    }
    if (!strcmp(kind, "ctrl")) {
        SetConsoleCtrlHandler(on_ctrl, TRUE);
        SetEvent(ready);
        Sleep(8000);
        fprintf(report, "woke\n");
        fclose(report);
        return 3;
    }
    /* "stay": until ended */
    SetEvent(ready);
    fprintf(report, "waits\n");
    fclose(report);
    Sleep(20000);
    return 4;
}

static HANDLE to_console;

static void type(const char *bytes, int len)
{
    DWORD n;
    if (len < 0) len = (int)strlen(bytes);
    WriteFile(to_console, bytes, len, &n, NULL);
    Sleep(400);
}

/* One pseudoconsole and one program in it. `std` 1: STARTF_USESTDHANDLES
 * with NULL handles, as node-pty; 0: without. */
static void run(const char *label, const char *kind, int std)
{
    HANDLE in_read, out_write, thread, ready;
    HPCON console = NULL;
    COORD size = {80, 25};
    STARTUPINFOEXA si;
    PROCESS_INFORMATION pi;
    SIZE_T bytes = 0;
    char self[MAX_PATH], line[2 * MAX_PATH], text[4096];
    HRESULT hr;
    DWORD code = 0;
    BOOL ok;
    size_t got;
    FILE *f;

    printf("== %s\n", label);
    out_len = 0;
    CreatePipe(&in_read, &to_console, NULL, 0);
    CreatePipe(&from_console, &out_write, NULL, 0);
    hr = CreatePseudoConsole(size, in_read, out_write, 0, &console);
    printf("CreatePseudoConsole %#lx\n", hr);
    CloseHandle(in_read);
    CloseHandle(out_write);
    thread = CreateThread(NULL, 0, collect, NULL, 0, NULL);
    ready = CreateEventA(NULL, FALSE, FALSE, "pcon2230-ready");
    ZeroMemory(&si, sizeof si);
    si.StartupInfo.cb = sizeof si;
    if (std) si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    InitializeProcThreadAttributeList(NULL, 1, 0, &bytes);
    si.lpAttributeList = HeapAlloc(GetProcessHeap(), 0, bytes);
    InitializeProcThreadAttributeList(si.lpAttributeList, 1, 0, &bytes);
    ok = UpdateProcThreadAttribute(si.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, console, sizeof console, NULL, NULL);
    GetModuleFileNameA(NULL, self, MAX_PATH);
    DeleteFileA("child.txt");
    sprintf(line, "\"%s\" child %s child.txt", self, kind);
    ok = CreateProcessA(NULL, line, NULL, NULL, FALSE, EXTENDED_STARTUPINFO_PRESENT, NULL, NULL, &si.StartupInfo, &pi);
    printf("CreateProcess %d\n", ok);
    if (!strcmp(kind, "keys") || !strcmp(kind, "vtkeys")) {
        static const char *typed[] = {"a", "Z", "1", "\r", "\t", "\x7f", "\x08", "\x01", "\x03", "\x1b", "\x1b[A", "\x1b[B", "\x1b[C", "\x1b[D", "\x1bOA", "\x1b[H", "\x1b[F",
                                      "\x1b[3~", "\x1b[5~", "\x1b[15~", "\x1bOP", "\x1b[1;5C", "\x1b[Z", "\x1b" "b", "\xc3\xa9", "\n", " ", "\x1b[200~x\x1b[201~", "\x1b[I", "\x1b[99z",
                                      "\x1b[65;30;97;1;0;1_", NULL};
        int i;
        WaitForSingleObject(ready, 5000);
        for (i = 0; typed[i]; i++) {
            char name[64];
            sprintf(name, "typed %d", i);
            show(name, typed[i], (int)strlen(typed[i]));
            type(typed[i], -1);
        }
    } else if (!strcmp(kind, "line")) {
        WaitForSingleObject(ready, 5000);
        Sleep(500);
        out_len = 0;
        type("d", -1); show("echo d", out_text, out_len); out_len = 0;
        type("irx", -1); show("echo irx", out_text, out_len); out_len = 0;
        type("\x7f", -1); show("echo del", out_text, out_len); out_len = 0;
        type("\x1b[D", -1); show("echo left", out_text, out_len); out_len = 0;
        type("Q", -1); show("echo insert", out_text, out_len); out_len = 0;
        type("\r", -1); show("echo enter", out_text, out_len); out_len = 0;
        type("\x03", -1); show("echo ctrl-c", out_text, out_len); out_len = 0;
        type("q\r", -1); show("echo q", out_text, out_len);
    } else if (!strcmp(kind, "ctrl")) {
        WaitForSingleObject(ready, 5000);
        Sleep(500);
        type("\x03", -1);
    } else if (!strcmp(kind, "stay")) {
        WaitForSingleObject(ready, 5000);
        Sleep(500);
        ClosePseudoConsole(console);
        console = NULL;
        printf("closed with its program running\n");
    }
    printf("child ends %lu\n", WaitForSingleObject(pi.hProcess, 20000));
    GetExitCodeProcess(pi.hProcess, &code);
    printf("child exit code %#lx\n", code);
    printf("output ends with the program %lu\n", WaitForSingleObject(thread, 1500));
    if (console) ClosePseudoConsole(console);
    printf("output ends after the close %lu\n", WaitForSingleObject(thread, 5000));
    f = fopen("child.txt", "r");
    if (f) {
        got = fread(text, 1, sizeof text - 1, f);
        text[got] = 0;
        printf("%s", text);
        fclose(f);
    }
    if (strcmp(kind, "line")) show("output", out_text, out_len);
    CloseHandle(to_console);
    CloseHandle(from_console);
    CloseHandle(ready);
    fflush(stdout);
}

int main(int argc, char **argv)
{
    HPCON console = NULL;
    COORD none = {0, 25};
    if (argc > 3) return child(argv[2], argv[3]);
    printf("no pipes %#lx\n", CreatePseudoConsole(none, NULL, NULL, 0, &console));
    run("std, NULL handles", "std", 1);
    run("std, none given", "std", 0);
    run("keys", "keys", 1);
    run("keys with ENABLE_VIRTUAL_TERMINAL_INPUT", "vtkeys", 1);
    run("line", "line", 1);
    run("out", "out", 1);
    run("ctrl", "ctrl", 1);
    run("stay", "stay", 1);
    return 0;
}
