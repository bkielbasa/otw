/* What a program with unsaved text answers when the session ends (#3038).
 *
 *   endq3038 SECONDS NAME[,NAME...] COMMAND LINE
 *
 * Starts COMMAND LINE, gives whoever drives the keyboard SECONDS to type
 * into it, then does to the top-level windows (hidden ones too) of every
 * process of an executable called NAME what the end of a session does:
 * WM_QUERYENDSESSION to each, 5 s to answer; if none says no or stays
 * silent, WM_ENDSESSION TRUE to each. Prints the windows, the answers, the
 * windows that came up meanwhile (a question) and whether the program ended
 * by itself. What is left is ended. Nothing is shut down.
 *
 * No C runtime (kernel32 and user32 only), so that the same source builds
 * for Windows (cl) and for OTW's runner (clang, lld-link).
 */
#include <windows.h>
#include <tlhelp32.h>

#define MOST 256
#define ANSWER_MS 5000

static HANDLE out;
static DWORD started;
static DWORD pids[MOST];
static int pid_count;
static HWND windows[MOST];
static int window_count;
static HWND known[MOST];
static int known_count;
static char names[512];

static void say(const char *text)
{
    DWORD done;
    WriteFile(out, text, lstrlenA(text), &done, NULL);
}

static BOOL named(const char *exe)
{
    char *at = names;
    while (*at) {
        if (lstrcmpiA(at, exe) == 0)
            return TRUE;
        at += lstrlenA(at) + 1;
    }
    return FALSE;
}

static void find_processes(void)
{
    PROCESSENTRY32 entry;
    HANDLE snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    BOOL more;
    pid_count = 0;
    if (snapshot == INVALID_HANDLE_VALUE)
        return;
    entry.dwSize = sizeof entry;
    for (more = Process32First(snapshot, &entry); more; more = Process32Next(snapshot, &entry))
        if (pid_count < MOST && named(entry.szExeFile))
            pids[pid_count++] = entry.th32ProcessID;
    CloseHandle(snapshot);
}

static int process_index(HWND window)
{
    DWORD pid = 0;
    int i;
    GetWindowThreadProcessId(window, &pid);
    for (i = 0; i < pid_count; i++)
        if (pids[i] == pid)
            return i;
    return -1;
}

static BOOL CALLBACK gather(HWND window, LPARAM unused)
{
    (void)unused;
    if (window_count < MOST && process_index(window) >= 0)
        windows[window_count++] = window;
    return TRUE;
}

static void find_windows(void)
{
    window_count = 0;
    find_processes();
    EnumWindows(gather, 0);
}

static void describe(const char *what, HWND window)
{
    char line[700], class_name[128], title[256];
    class_name[0] = title[0] = 0;
    GetClassNameA(window, class_name, sizeof class_name);
    /* (Another process's title, without asking a busy program for it.) */
    InternalGetWindowText(window, (WCHAR *)line, 100);
    WideCharToMultiByte(CP_ACP, 0, (WCHAR *)line, -1, title, sizeof title, NULL, NULL);
    wsprintfA(line, "%s process %d %s%s%s class \"%s\" title \"%s\"\r\n", what, process_index(window) + 1,
              IsWindowVisible(window) ? "visible" : "hidden", IsWindowEnabled(window) ? "" : " disabled",
              GetWindow(window, GW_OWNER) ? " owned" : "", class_name, title);
    say(line);
}

/* The visible windows that were not there when the asking began. */
static int describe_new(const char *when)
{
    char line[200];
    int i, j, count = 0;
    find_windows();
    for (i = 0; i < window_count; i++) {
        for (j = 0; j < known_count && known[j] != windows[i]; j++)
            ;
        if (j < known_count || !IsWindowVisible(windows[i]))
            continue;
        describe("  new window:", windows[i]);
        count++;
    }
    wsprintfA(line, "%s: %d processes, %d windows, %d of them new and visible\r\n", when, pid_count, window_count, count);
    say(line);
    return count;
}

/* Send `message` to every window known: how many said 0 or nothing. */
static int tell_all(const char *name, UINT message, WPARAM wparam)
{
    char line[300], class_name[128];
    int i, refused = 0;
    for (i = 0; i < known_count; i++) {
        DWORD_PTR answer = 0x5555;
        DWORD before, error;
        LRESULT sent;
        if (!IsWindow(known[i])) {
            wsprintfA(line, "%s window %d: gone\r\n", name, i + 1);
            say(line);
            continue;
        }
        class_name[0] = 0;
        GetClassNameA(known[i], class_name, sizeof class_name);
        before = GetTickCount();
        SetLastError(0);
        sent = SendMessageTimeoutA(known[i], message, wparam, 0, SMTO_NORMAL, ANSWER_MS, &answer);
        error = GetLastError();
        if (sent)
            wsprintfA(line, "%s window %d \"%s\": answer %d (%u ms)\r\n", name, i + 1, class_name, (int)answer, GetTickCount() - before);
        else
            wsprintfA(line, "%s window %d \"%s\": no answer, error %u (%u ms), window %s\r\n", name, i + 1, class_name, error, GetTickCount() - before,
                      IsWindow(known[i]) ? "there" : "gone");
        say(line);
        if (message == WM_QUERYENDSESSION && (sent ? answer == 0 : IsWindow(known[i])))
            refused++;
        if (!sent)
            describe_new("  meanwhile");
    }
    return refused;
}

static const char *word(const char *at, char *to, int room)
{
    while (*at == ' ')
        at++;
    while (*at && *at != ' ') {
        if (room > 1) {
            *to++ = *at;
            room--;
        }
        at++;
    }
    *to = 0;
    while (*at == ' ')
        at++;
    return at;
}

void __cdecl entry(void)
{
    static char command[2000];
    char line[300], seconds[16];
    const char *at = GetCommandLineA();
    STARTUPINFOA startup;
    PROCESS_INFORMATION process;
    int i, wait = 0;

    out = GetStdHandle(STD_OUTPUT_HANDLE);
    /* Past this program's own name. */
    if (*at == '"') {
        for (at++; *at && *at != '"'; at++)
            ;
        if (*at)
            at++;
    } else {
        while (*at && *at != ' ')
            at++;
    }
    at = word(at, seconds, sizeof seconds);
    at = word(at, names, sizeof names - 1);
    lstrcpynA(command, at, sizeof command);
    for (i = 0; seconds[i] >= '0' && seconds[i] <= '9'; i++)
        wait = wait * 10 + seconds[i] - '0';
    for (i = 0; names[i]; i++)
        if (names[i] == ',')
            names[i] = 0;
    names[i + 1] = 0;
    if (!wait || !command[0]) {
        say("usage: endq3038 SECONDS NAME[,NAME] COMMAND LINE\r\n");
        ExitProcess(2);
    }
    for (i = 0; i < (int)sizeof startup; i++)
        ((volatile char *)&startup)[i] = 0;
    startup.cb = sizeof startup;
    if (!CreateProcessA(NULL, command, NULL, NULL, FALSE, 0, NULL, NULL, &startup, &process)) {
        wsprintfA(line, "not started: error %u\r\n", GetLastError());
        say(line);
        ExitProcess(3);
    }
    Sleep(wait * 1000);

    find_windows();
    wsprintfA(line, "== %d processes, %d top-level windows\r\n", pid_count, window_count);
    say(line);
    for (i = 0; i < window_count; i++) {
        known[i] = windows[i];
        wsprintfA(line, "window %d:", i + 1);
        describe(line, windows[i]);
    }
    known_count = window_count;
    if (!known_count) {
        say("no window to ask\r\n");
        ExitProcess(4);
    }

    started = GetTickCount();
    if (tell_all("WM_QUERYENDSESSION", WM_QUERYENDSESSION, 0)) {
        say("the session is held up\r\n");
        describe_new("after the asking");
        Sleep(4000);
    } else {
        say("every window agreed\r\n");
        describe_new("after the asking");
        tell_all("WM_ENDSESSION", WM_ENDSESSION, TRUE);
        describe_new("after WM_ENDSESSION");
        for (i = 0; i < 20 && pid_count; i++) {
            Sleep(500);
            find_windows();
        }
        if (pid_count) {
            describe_new("10 s later");
            say("still running\r\n");
        } else {
            say("ended by itself\r\n");
        }
    }
    find_processes();
    for (i = 0; i < pid_count; i++) {
        HANDLE left = OpenProcess(PROCESS_TERMINATE, FALSE, pids[i]);
        if (left) {
            TerminateProcess(left, 99);
            CloseHandle(left);
        }
    }
    say("== done\r\n");
    ExitProcess(0);
}
