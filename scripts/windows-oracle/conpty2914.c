// What becomes of the programs in a pseudoconsole when the process that
// made it ends, or closes its pipes, without ClosePseudoConsole (#2914).
//
//   cl /nologo /W3 /MT conpty2914.c
//
// It starts itself as "maker MODE CLIENT FILE", which makes a
// pseudoconsole with "client HANDLER FILE" (or cmd.exe) in it.
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <stdio.h>
#include <string.h>

typedef HRESULT(WINAPI *create_fn)(COORD, HANDLE, HANDLE, DWORD, void **);

static void note(const char *file, const char *text)
{
    FILE *f = fopen(file, "a");
    if (!f) return;
    fputs(text, f);
    fclose(f);
}

static const char *client_file;
static int answer;

static BOOL WINAPI handler(DWORD event)
{
    char line[32];
    sprintf(line, "event %lu\n", event);
    note(client_file, line);
    return answer;
}

static int client(const char *how, const char *file)
{
    client_file = file;
    if (strcmp(how, "none")) {
        answer = !strcmp(how, "true");
        SetConsoleCtrlHandler(handler, TRUE);
    }
    Sleep(30000);
    note(file, "not ended\n");
    return 7;
}

static DWORD WINAPI drain(void *pipe)
{
    char buffer[512];
    DWORD n;
    while (ReadFile((HANDLE)pipe, buffer, sizeof buffer, &n, NULL) && n) {
    }
    return 0;
}

static int maker(const char *mode, const char *how, const char *file)
{
    create_fn create = (create_fn)GetProcAddress(GetModuleHandleA("kernel32"), "CreatePseudoConsole");
    HANDLE in_read, in_write, out_read, out_write, reader;
    void *pcon = NULL;
    COORD size = { 80, 25 };
    STARTUPINFOEXA six;
    PROCESS_INFORMATION pi;
    SIZE_T bytes = 0;
    char self[MAX_PATH], cmd[MAX_PATH * 3], line[64];

    if (!create) return 2;
    CreatePipe(&in_read, &in_write, NULL, 0);
    CreatePipe(&out_read, &out_write, NULL, 0);
    if (create(size, in_read, out_write, 0, &pcon)) return 3;
    CloseHandle(in_read);
    CloseHandle(out_write);
    reader = CreateThread(NULL, 0, drain, out_read, 0, NULL);
    ZeroMemory(&six, sizeof six);
    six.StartupInfo.cb = sizeof six;
    six.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    InitializeProcThreadAttributeList(NULL, 1, 0, &bytes);
    six.lpAttributeList = HeapAlloc(GetProcessHeap(), 0, bytes);
    InitializeProcThreadAttributeList(six.lpAttributeList, 1, 0, &bytes);
    // PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE
    UpdateProcThreadAttribute(six.lpAttributeList, 0, 0x00020016, pcon, sizeof pcon, NULL, NULL);
    GetModuleFileNameA(NULL, self, sizeof self);
    if (!strcmp(how, "cmd"))
        strcpy(cmd, "cmd.exe");
    else
        sprintf(cmd, "\"%s\" client %s \"%s\"", self, how, file);
    if (!CreateProcessA(NULL, cmd, NULL, NULL, FALSE, EXTENDED_STARTUPINFO_PRESENT, NULL, NULL, &six.StartupInfo, &pi)) return 4;
    Sleep(1500);
    sprintf(line, "pid %lu\n", pi.dwProcessId);
    note(file, line);
    if (!strcmp(mode, "exit")) {
        Sleep(1000);
        ExitProcess(0);
    }
    if (!strcmp(mode, "pipes")) {
        Sleep(1000);
        CloseHandle(in_write);
        CancelSynchronousIo(reader);
        WaitForSingleObject(reader, 2000);
        CloseHandle(out_read);
        note(file, "closed\n");
    }
    Sleep(40000);
    return 0;
}

static int find(const char *file, const char *word, char *found, size_t len)
{
    char line[128];
    FILE *f = fopen(file, "r");
    int there = 0;
    if (!f) return 0;
    while (fgets(line, sizeof line, f)) {
        if (!strncmp(line, word, strlen(word))) {
            there = 1;
            if (found) {
                line[strcspn(line, "\r\n")] = 0;
                strncpy(found, line + strlen(word), len - 1);
                found[len - 1] = 0;
            }
        }
    }
    fclose(f);
    return there;
}

static void run(const char *mode, const char *how, int number)
{
    char self[MAX_PATH], cmd[MAX_PATH * 3], file[MAX_PATH], text[32];
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    HANDLE child;
    DWORD start, took, wait, code = 0;
    int i;

    GetTempPathA(sizeof file, file);
    sprintf(file + strlen(file), "conpty2914-%lu-%d.txt", GetCurrentProcessId(), number);
    DeleteFileA(file);
    GetModuleFileNameA(NULL, self, sizeof self);
    sprintf(cmd, "\"%s\" maker %s %s \"%s\"", self, mode, how, file);
    ZeroMemory(&si, sizeof si);
    si.cb = sizeof si;
    printf("case %s, client %s:\n", mode, how);
    if (!CreateProcessA(NULL, cmd, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi)) {
        printf("  maker not started %lu\n", GetLastError());
        return;
    }
    for (i = 0; i < 100 && !find(file, "pid ", text, sizeof text); i++) Sleep(100);
    if (!find(file, "pid ", text, sizeof text)) {
        printf("  no client\n");
        TerminateProcess(pi.hProcess, 1);
        return;
    }
    child = OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE, FALSE, strtoul(text, NULL, 10));
    if (!strcmp(mode, "exit")) {
        WaitForSingleObject(pi.hProcess, 10000);
    } else if (!strcmp(mode, "killed")) {
        Sleep(1000);
        TerminateProcess(pi.hProcess, 1);
        WaitForSingleObject(pi.hProcess, 10000);
    } else {
        for (i = 0; i < 100 && !find(file, "closed", NULL, 0); i++) Sleep(100);
    }
    start = GetTickCount();
    wait = WaitForSingleObject(child, 12000);
    took = GetTickCount() - start;
    if (wait == WAIT_OBJECT_0) {
        GetExitCodeProcess(child, &code);
        printf("  client ended %08lX, %s\n", code, took < 2000 ? "at once" : took < 8000 ? "within 8 s" : "later");
    } else {
        printf("  client still runs after 12 s\n");
        TerminateProcess(child, 99);
    }
    if (find(file, "event ", text, sizeof text))
        printf("  handler event %s\n", text);
    else
        printf("  handler not called\n");
    TerminateProcess(pi.hProcess, 1);
    CloseHandle(child);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
    DeleteFileA(file);
}

int main(int argc, char **argv)
{
    static const char *modes[] = { "exit", "killed", "pipes" };
    static const char *hows[] = { "none", "true", "false", "cmd" };
    int m, h, n = 0;
    setvbuf(stdout, NULL, _IONBF, 0);
    if (argc == 4 && !strcmp(argv[1], "client")) return client(argv[2], argv[3]);
    if (argc == 5 && !strcmp(argv[1], "maker")) return maker(argv[2], argv[3], argv[4]);
    for (m = 0; m < 3; m++)
        for (h = 0; h < 4; h++)
            run(modes[m], hows[h], n++);
    return 0;
}
