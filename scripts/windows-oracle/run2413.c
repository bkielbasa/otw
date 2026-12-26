/* run2413.c: how ShellExecuteA/W, ShellExecuteExA/W and FindExecutableA/W
 * fail (#2413): what they return, hInstApp, GetLastError, and whether an
 * error box or the "Open with" picker comes up.
 *
 * Each case is a verb, a file and a folder; every function gets it, the Ex
 * ones with and without SEE_MASK_FLAG_NO_UI, in a process of its own. A
 * second thread there looks for a dialog of the process, notes and closes
 * it, and ends a call that does not return ("waits"). New OpenWith.exe,
 * explorer.exe and r13*.exe processes of a call are noted and ended.
 *
 *   cl /nologo /W3 run2413.c shell32.lib advapi32.lib user32.lib ole32.lib shlwapi.lib
 *   run2413.exe WORKDIR        (WORKDIR: an empty folder of its own)
 *
 * What it makes, and removes again: files named r13* in WORKDIR and keys
 * named r13* and .r13* under HKEY_CURRENT_USER\Software\Classes.
 */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <shellapi.h>
#include <shlwapi.h>
#include <objbase.h>
#include <sddl.h>
#include <tlhelp32.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define CLASSES "Software\\Classes\\"
#define UNTOUCHED 4660

static char work[MAX_PATH], self[MAX_PATH];

/* Each call is made in a process of its own, a copy of the probe that goes
 * through the same cases to the one it is started for (a call that waits
 * for ever ends with it): that case's number, 0 in the probe itself, the
 * function, and where the copy writes its answer. */
static int only_case;
static const char *only_function;
static HANDLE answer;

/* ---- the watcher: dialogs of this process ---- */
static volatile LONG boxes, calling;
static char box_title[300], other_window[80], started[256];

static void processes(char *list);

static void tell(const char *text)
{
    DWORD wrote;
    WriteFile(answer, text, (DWORD)strlen(text), &wrote, NULL);
}

static BOOL CALLBACK top(HWND w, LPARAM p)
{
    DWORD pid;
    char kind[64] = "";
    (void)p;
    GetWindowThreadProcessId(w, &pid);
    if (pid != GetCurrentProcessId() || !IsWindowVisible(w)) return TRUE;
    GetClassNameA(w, kind, sizeof kind);
    if (strcmp(kind, "#32770")) {
        strcpy(other_window, kind);
        return TRUE;
    }
    if (!boxes) {
        SendMessageTimeoutA(w, WM_GETTEXT, sizeof box_title, (LPARAM)box_title, SMTO_ABORTIFHUNG, 500, NULL);
        InterlockedIncrement(&boxes);
    }
    PostMessageA(w, WM_COMMAND, IDOK, 0);
    PostMessageA(w, WM_CLOSE, 0, 0);
    return TRUE;
}

static DWORD WINAPI watcher(void *p)
{
    int waited;
    char text[700];
    (void)p;
    for (waited = 0; ; waited++) {
        Sleep(100);
        if (!calling) return 0;
        EnumWindows(top, 0);
        /* What a call waits for longer than this is ended. */
        if (waited == 50) processes(started);
        if (waited > 100) {
            sprintf(text, " | %s waits%s%s%s%s", only_function, boxes ? " box" : "", started[0] ? " " : "", started, other_window[0] ? " window " : "");
            strcat(text, other_window);
            tell(text);
            ExitProcess(9);
        }
    }
}

/* ---- the processes a call starts ---- */
static DWORD known[4096];
static int known_count;

/* Notes the processes there are (`list` NULL), or names in `list` the new
 * ones that a call can have started, and ends them. */
static void processes(char *list)
{
    HANDLE all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    PROCESSENTRY32 entry;
    int i;
    entry.dwSize = sizeof entry;
    if (!list) known_count = 0;
    if (Process32First(all, &entry)) do {
        if (!list) {
            if (known_count < 4096) known[known_count++] = entry.th32ProcessID;
            continue;
        }
        for (i = 0; i < known_count && known[i] != entry.th32ProcessID; i++) ;
        if (i < known_count) continue;
        if (_stricmp(entry.szExeFile, "OpenWith.exe") && _stricmp(entry.szExeFile, "explorer.exe") && _strnicmp(entry.szExeFile, "r13", 3)) continue;
        if (!strstr(list, entry.szExeFile) && strlen(list) < 150) sprintf(list + strlen(list), "+%s", entry.szExeFile);
        {
            HANDLE one = OpenProcess(PROCESS_TERMINATE, FALSE, entry.th32ProcessID);
            if (one) { TerminateProcess(one, 1); CloseHandle(one); }
        }
    } while (Process32Next(all, &entry));
    CloseHandle(all);
}

/* ---- one case ---- */
static const WCHAR *wide(const char *text, WCHAR *to)
{
    if (!text) return NULL;
    MultiByteToWideChar(CP_ACP, 0, text, -1, to, 600);
    return to;
}

static void before(void)
{
    processes(NULL);
    if (only_case) {
        calling = 1;
        CloseHandle(CreateThread(NULL, 0, watcher, NULL, 0, NULL));
    }
    SetLastError(UNTOUCHED);
}

/* A folder window: its title noted, closed. */
static char folder_title[300];

static BOOL CALLBACK folder(HWND w, LPARAM p)
{
    char kind[64] = "";
    (void)p;
    GetClassNameA(w, kind, sizeof kind);
    if (strcmp(kind, "CabinetWClass") || !IsWindowVisible(w)) return TRUE;
    Sleep(300);
    SendMessageTimeoutA(w, WM_GETTEXT, sizeof folder_title, (LPARAM)folder_title, SMTO_ABORTIFHUNG, 1000, NULL);
    PostMessageA(w, WM_CLOSE, 0, 0);
    Sleep(700);
    return TRUE;
}

/* `value`: the result, or hInstApp; `ok`: -1 for a plain ShellExecute. */
static void after(int ok, INT_PTR value, DWORD error, const char *file)
{
    char text[1200];
    int success = ok < 0 ? value > 32 : ok, i;
    calling = 0;
    Sleep(success ? 1200 : 200);
    processes(started);
    for (i = 0; success && !started[0] && !folder_title[0] && i < 15; i++) {
        EnumWindows(folder, 0);
        Sleep(200);
    }
    sprintf(text, " | %s", only_function);
    if (ok >= 0) sprintf(text + strlen(text), " ok=%d", ok);
    if (value > 32) strcat(text, value == 42 ? " 42" : " >32"); else sprintf(text + strlen(text), " %d", (int)value);
    if (success) strcat(text, " -"); else sprintf(text + strlen(text), " %lu", error);
    if (boxes) strcat(text, " box");
    if (boxes && (!file || strcmp(box_title, file))) sprintf(text + strlen(text), " titled \"%s\"", box_title);
    if (started[0]) sprintf(text + strlen(text), " %s", started);
    if (folder_title[0]) sprintf(text + strlen(text), " folder \"%s\"", folder_title);
    tell(text);
}

static void execute_ex(int is_wide, DWORD mask, const char *verb, const char *file, const char *directory)
{
    WCHAR v[600], f[600], d[600];
    BOOL ok;
    DWORD error;
    INT_PTR value;
    if (is_wide) {
        SHELLEXECUTEINFOW info;
        memset(&info, 0, sizeof info);
        info.cbSize = sizeof info;
        info.fMask = SEE_MASK_NOASYNC | mask;
        info.lpVerb = wide(verb, v);
        info.lpFile = wide(file, f);
        info.lpDirectory = wide(directory, d);
        info.nShow = SW_SHOWNORMAL;
        info.hInstApp = (HINSTANCE)(INT_PTR)30;
        before();
        ok = ShellExecuteExW(&info);
        error = GetLastError();
        value = (INT_PTR)info.hInstApp;
    } else {
        SHELLEXECUTEINFOA info;
        memset(&info, 0, sizeof info);
        info.cbSize = sizeof info;
        info.fMask = SEE_MASK_NOASYNC | mask;
        info.lpVerb = verb;
        info.lpFile = file;
        info.lpDirectory = directory;
        info.nShow = SW_SHOWNORMAL;
        info.hInstApp = (HINSTANCE)(INT_PTR)30;
        before();
        ok = ShellExecuteExA(&info);
        error = GetLastError();
        value = (INT_PTR)info.hInstApp;
    }
    after(ok != 0, value, error, file);
}

static void shown(const char *text)
{
    size_t n = strlen(work);
    const char *at;
    if (!text) { printf("NULL"); return; }
    printf("\"");
    while ((at = strstr(text, work)) != NULL) {
        printf("%.*s{work}", (int)(at - text), text);
        text = at + n;
    }
    printf("%s\"", text);
}

/* FindExecutable of `file`. */
static void find(const char *file, const char *directory)
{
    char found[MAX_PATH + 8] = "untouched";
    WCHAR foundw[MAX_PATH + 8] = L"untouched", f[600], d[600];
    INT_PTR value;
    DWORD error;
    printf("find ");
    shown(file);
    printf(" in ");
    shown(directory);
    before();
    value = (INT_PTR)FindExecutableA(file, directory, found);
    error = GetLastError();
    calling = 0;
    printf(" | A %d %lu ", value > 32 ? 42 : (int)value, value > 32 ? 0 : error);
    shown(found);
    before();
    value = (INT_PTR)FindExecutableW(wide(file, f), wide(directory, d), foundw);
    error = GetLastError();
    calling = 0;
    WideCharToMultiByte(CP_ACP, 0, foundw, -1, found, sizeof found, NULL, NULL);
    printf(" | W %d %lu ", value > 32 ? 42 : (int)value, value > 32 ? 0 : error);
    shown(found);
    printf("\n");
    fflush(stdout);
}

static void execute(const char *verb, const char *file, const char *directory)
{
    static const char *functions[] = { "A", "W", "ExA", "ExW", "ExA-ui", "ExW-ui" };
    static int number;
    WCHAR v[600], f[600], d[600];
    INT_PTR value;
    DWORD error;
    int i;
    number++;
    if (only_case) {
        if (number != only_case) return;
        if (!strncmp(only_function, "Ex", 2)) {
            execute_ex(only_function[2] == 'W', only_function[3] ? 0 : SEE_MASK_FLAG_NO_UI, verb, file, directory);
            ExitProcess(0);
        }
        before();
        if (only_function[0] == 'W') value = (INT_PTR)ShellExecuteW(NULL, wide(verb, v), wide(file, f), NULL, wide(directory, d), SW_SHOWNORMAL);
        else value = (INT_PTR)ShellExecuteA(NULL, verb, file, NULL, directory, SW_SHOWNORMAL);
        error = GetLastError();
        after(-1, value, error, file);
        ExitProcess(0);
    }
    printf("run ");
    shown(verb);
    printf(" ");
    shown(file);
    printf(" in ");
    shown(directory);
    fflush(stdout);
    for (i = 0; i < 6; i++) {
        STARTUPINFOA si;
        PROCESS_INFORMATION pi;
        char line[2 * MAX_PATH + 40];
        memset(&si, 0, sizeof si);
        si.cb = sizeof si;
        sprintf(line, "\"%s\" \"%s\" %d %s", self, work, number, functions[i]);
        if (!CreateProcessA(self, line, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) { printf(" (no copy: %lu)", GetLastError()); continue; }
        if (WaitForSingleObject(pi.hProcess, 30000)) { TerminateProcess(pi.hProcess, 9); printf(" | %s ended", functions[i]); fflush(stdout); }
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
    printf("\n");
    fflush(stdout);
}

/* ---- what the cases need ---- */
static const char *in_work(const char *rest)
{
    static char paths[8][MAX_PATH + 16];
    static int next;
    char *to = paths[next++ % 8];
    sprintf(to, "%s\\%s", work, rest);
    return to;
}

static void text_file(const char *name)
{
    FILE *f = fopen(in_work(name), "w");
    if (!f) { printf("(no file %s)\n", name); return; }
    fprintf(f, "nothing in particular\n");
    fclose(f);
}

static void key(const char *name, const char *value_name, const char *value)
{
    char at[600];
    HKEY k;
    sprintf(at, CLASSES "%s", name);
    if (RegCreateKeyExA(HKEY_CURRENT_USER, at, 0, NULL, 0, KEY_WRITE, NULL, &k, NULL)) { printf("(no key %s)\n", name); return; }
    if (value) RegSetValueExA(k, value_name, 0, REG_SZ, (const BYTE *)value, (DWORD)strlen(value) + 1);
    RegCloseKey(k);
}

static void allow(const char *name, const char *sddl)
{
    PSECURITY_DESCRIPTOR sd;
    if (!ConvertStringSecurityDescriptorToSecurityDescriptorA(sddl, SDDL_REVISION_1, &sd, NULL)) return;
    if (!SetFileSecurityA(in_work(name), DACL_SECURITY_INFORMATION, sd)) printf("(no access set on %s: %lu)\n", name, GetLastError());
    LocalFree(sd);
}

static const char *files[] = { "r13ok.exe", "r13denied.exe", "r13shared.exe", "r13bad.exe", "r13a.r13none", "r13noext", "r13a.r13ok", "r13a.r13bare", "r13a.r13gone", "r13a.r13edit", "r13a b.r13none", "r13mz.exe" };
static const char *keys[] = { ".r13ok", "r13okfile", ".r13bare", "r13barefile", ".r13gone", "r13gonefile", ".r13edit", "r13editfile", "r13prot", "r13url", "r13goneurl", "r13plain" };

static void make(void)
{
    char command[MAX_PATH + 40];
    int i;
    CreateDirectoryA(in_work("r13dir"), NULL);
    for (i = 0; i < 3; i++) if (!CopyFileA(self, in_work(files[i]), FALSE)) printf("(no copy %s)\n", files[i]);
    for (i = 3; i < 11; i++) text_file(files[i]);
    {
        /* A program's first header with nothing after it. */
        char header[128] = "MZ";
        FILE *f = fopen(in_work("r13mz.exe"), "wb");
        header[60] = 64;
        if (f) { fwrite(header, 1, sizeof header, f); fclose(f); }
    }
    sprintf(command, "\"%s\" \"%%1\"", in_work("r13ok.exe"));
    key(".r13ok", NULL, "r13okfile");
    key("r13okfile\\shell\\open\\command", NULL, command);
    key(".r13bare", NULL, "r13barefile");
    key("r13barefile", NULL, "a class without a verb");
    key(".r13edit", NULL, "r13editfile");
    key("r13editfile\\shell\\edit\\command", NULL, command);
    key("r13url", "URL Protocol", "");
    key("r13url\\shell\\open\\command", NULL, command);
    key("r13prot", "URL Protocol", "");
    key("r13plain\\shell\\open\\command", NULL, command);
    sprintf(command, "\"%s\" \"%%1\"", in_work("r13missing.exe"));
    key(".r13gone", NULL, "r13gonefile");
    key("r13gonefile\\shell\\open\\command", NULL, command);
    key("r13goneurl", "URL Protocol", "");
    key("r13goneurl\\shell\\open\\command", NULL, command);
}

static void unmake(void)
{
    char at[200];
    int i, n;
    allow("r13denied.exe", "D:P(A;;FA;;;WD)");
    for (i = 0; i < 12; i++)
        for (n = 0; n < 30 && !DeleteFileA(in_work(files[i])) && GetLastError() != ERROR_FILE_NOT_FOUND; n++) Sleep(100);
    RemoveDirectoryA(in_work("r13dir"));
    for (i = 0; i < 12; i++) {
        sprintf(at, CLASSES "%s", keys[i]);
        RegDeleteTreeA(HKEY_CURRENT_USER, at);
    }
}

/* Whether the machine has a program for `scheme`. */
static int handled(const char *scheme)
{
    char command[1024];
    DWORD size = sizeof command;
    return AssocQueryStringA(ASSOCF_IS_PROTOCOL | ASSOCF_NOTRUNCATE, ASSOCSTR_COMMAND, scheme, "open", command, &size) == S_OK;
}

int main(int argc, char **argv)
{
    static const char *verbs[] = { NULL, "open", "r13verb" };
    const char *file, *schemes[] = { "mailto", "http", "https" };
    char spaced[MAX_PATH + 40];
    HANDLE shared;
    int i, v;
    GetModuleFileNameA(NULL, self, sizeof self);
    file = strrchr(self, '\\');
    if (file && !_strnicmp(file + 1, "r13", 3)) return 0; /* the program started */
    if (argc < 2) return 2;
    GetFullPathNameA(argv[1], sizeof work, work, NULL);
    if (!SetCurrentDirectoryA(work)) return 3;
    CoInitializeEx(NULL, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    if (argc > 3) {
        only_case = atoi(argv[2]);
        only_function = argv[3];
        DuplicateHandle(GetCurrentProcess(), GetStdHandle(STD_OUTPUT_HANDLE), GetCurrentProcess(), &answer, 0, FALSE, DUPLICATE_SAME_ACCESS);
        freopen("NUL", "w", stdout);
    } else {
        make();
    }
    printf("%d-bit, the current folder is {work}, the last error before each call is %d\n", (int)sizeof(void *) * 8, UNTOUCHED);

    printf("== nowhere\n");
    for (v = 0; v < 3; v++) execute(verbs[v], "r13nothing", NULL);
    execute("runas", "r13nothing", NULL);
    execute("open", "r13nothing.exe", NULL);
    execute("open", "r13nothing.txt", NULL);
    execute("open", "r13nothing.r13none", NULL);
    execute("open", in_work("r13nothing.exe"), NULL);
    execute("open", in_work("r13nothing.txt"), NULL);
    execute("open", in_work("r13nothing.r13none"), NULL);
    execute("r13verb", in_work("r13nothing.txt"), NULL);
    printf("== a missing folder, a missing drive\n");
    for (v = 0; v < 3; v++) execute(verbs[v], in_work("r13gone\\r13nothing.exe"), NULL);
    execute("open", in_work("r13gone\\r13nothing.txt"), NULL);
    execute("open", in_work("r13gone\\"), NULL);
    execute("explore", in_work("r13gone"), NULL);
    execute("open", "r13gone\\r13nothing.exe", NULL);
    execute("open", "Q:\\r13nothing.exe", NULL);
    execute("open", "Q:\\", NULL);
    execute("open", in_work("r13ok.exe"), in_work("r13gone"));
    execute("open", "r13nothing", in_work("r13gone"));
    printf("== a file nothing is associated with\n");
    for (v = 0; v < 3; v++) execute(verbs[v], in_work("r13a.r13none"), NULL);
    execute("open", "r13a.r13none", NULL);
    execute("open", in_work("r13noext"), NULL);
    for (v = 0; v < 3; v++) execute(verbs[v], in_work("r13a.r13bare"), NULL);
    printf("== a class whose program is gone, one with another verb only\n");
    for (v = 0; v < 2; v++) execute(verbs[v], in_work("r13a.r13gone"), NULL);
    for (v = 0; v < 2; v++) execute(verbs[v], in_work("r13a.r13edit"), NULL);
    printf("== an unknown verb\n");
    execute("r13verb", in_work("r13a.r13ok"), NULL);
    execute("print", in_work("r13a.r13ok"), NULL);
    execute("r13verb", in_work("r13ok.exe"), NULL);
    execute("print", in_work("r13ok.exe"), NULL);
    execute("runas", in_work("r13a.r13ok"), NULL);
    execute("runas", in_work("r13a.r13none"), NULL);
    printf("== a folder\n");
    for (v = 0; v < 3; v++) execute(verbs[v], in_work("r13dir"), NULL);
    execute("print", in_work("r13dir"), NULL);
    execute("runas", in_work("r13dir"), NULL);
    printf("== no file\n");
    for (v = 0; v < 3; v++) execute(verbs[v], "", NULL);
    for (v = 0; v < 3; v++) execute(verbs[v], NULL, NULL);
    execute("explore", NULL, NULL);
    execute("open", NULL, in_work("r13dir"));
    execute("open", "", in_work("r13gone"));
    execute("open", " ", NULL);
    execute("open", "\"\"", NULL);
    printf("== a URL\n");
    for (v = 0; v < 3; v++) execute(verbs[v], "r13none:bar", NULL);
    execute("open", "r13none://bar/", NULL);
    execute("open", "r13none:", NULL);
    for (v = 0; v < 3; v++) execute(verbs[v], "r13prot:bar", NULL);
    execute("open", "r13goneurl:bar", NULL);
    execute("open", "r13goneurl://bar/", NULL);
    execute("open", "r13url:bar", NULL);
    execute("r13verb", "r13url:bar", NULL);
    execute("open", "r13plain:bar", NULL);
    execute("open", " r13url:bar ", NULL);
    execute("open", " r13none:bar ", NULL);
    for (i = 0; i < 3; i++) {
        int there = handled(schemes[i]);
        printf("(%s has %s)\n", schemes[i], there ? "a program, not started" : "no program");
        if (!there) {
            sprintf(spaced, i ? "%s://r13.invalid/" : "%s:r13@r13.invalid", schemes[i]);
            for (v = 0; v < 3; v++) execute(verbs[v], spaced, NULL);
        }
    }
    printf("== not allowed, in use, no program\n");
    if (!only_case) allow("r13denied.exe", "D:P(D;;FRFX;;;WD)(A;;FA;;;WD)");
    execute("open", in_work("r13denied.exe"), NULL);
    shared = only_case ? NULL : CreateFileA(in_work("r13shared.exe"), GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    execute("open", in_work("r13shared.exe"), NULL);
    if (shared) CloseHandle(shared);
    execute("open", in_work("r13bad.exe"), NULL);
    execute("open", in_work("r13mz.exe"), NULL);
    execute("r13verb", in_work("r13noext"), NULL);
    execute(NULL, "r13goneurl:bar", NULL);
    execute(NULL, "r13plain:bar", NULL);
    execute("open", "r13ok.exe ", NULL);
    execute("open", "\" r13ok\"", NULL);
    sprintf(spaced, "%s ", in_work("r13dir"));
    execute("open", spaced, NULL);
    printf("== spaces and quotes around\n");
    execute("open", "r13ok", NULL);
    execute("open", " r13ok", NULL);
    execute("open", "r13ok ", NULL);
    execute("open", " r13ok.exe ", NULL);
    execute("open", "\"r13ok\"", NULL);
    execute("open", " \"r13ok\" ", NULL);
    sprintf(spaced, " %s", in_work("r13ok.exe"));
    execute("open", spaced, NULL);
    sprintf(spaced, "%s ", in_work("r13ok.exe"));
    execute("open", spaced, NULL);
    sprintf(spaced, "\"%s\"", in_work("r13ok.exe"));
    execute("open", spaced, NULL);
    sprintf(spaced, " %s", in_work("r13a.r13ok"));
    execute("open", spaced, NULL);
    sprintf(spaced, "%s ", in_work("r13a.r13ok"));
    execute("open", spaced, NULL);
    sprintf(spaced, " %s ", in_work("r13dir"));
    execute("open", spaced, NULL);

    printf("== FindExecutable\n");
    find("r13nothing", NULL);
    find("r13nothing.exe", NULL);
    find(in_work("r13nothing.txt"), NULL);
    find(in_work("r13nothing.r13ok"), NULL);
    find(in_work("r13gone\\r13nothing.exe"), NULL);
    find(in_work("r13gone\\r13nothing.txt"), NULL);
    find("Q:\\r13nothing.exe", NULL);
    find(in_work("r13a.r13none"), NULL);
    find(in_work("r13noext"), NULL);
    find(in_work("r13a.r13bare"), NULL);
    find(in_work("r13a.r13gone"), NULL);
    find(in_work("r13a.r13edit"), NULL);
    find(in_work("r13a.r13ok"), NULL);
    find("r13a.r13ok", NULL);
    find("r13a.r13ok", work);
    find("r13a.r13ok", in_work("r13dir"));
    find("r13a.r13ok", in_work("r13gone"));
    find(in_work("r13a b.r13none"), NULL);
    find(in_work("r13ok.exe"), NULL);
    find("r13ok.exe", NULL);
    find("r13ok", NULL);
    find(" r13ok.exe ", NULL);
    sprintf(spaced, "\"%s\"", in_work("r13a.r13ok"));
    find(spaced, NULL);
    find(in_work("r13bad.exe"), NULL);
    find(in_work("r13dir"), NULL);
    find("", NULL);
    find("", in_work("r13dir"));
    find("notepad", NULL);
    find("notepad.exe", in_work("r13dir"));
    find("r13none:bar", NULL);
    find("r13url:bar", NULL);
    find("r13url://bar/", NULL);
    find("mailto:r13@r13.invalid", NULL);
    find("http://r13.invalid/", NULL);
    unmake();
    printf("== end\n");
    fflush(stdout);
    /* (Last: it may not return.) */
    __try {
        find(NULL, NULL);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf(" | exception %08lx\n", GetExceptionCode());
    }
    fflush(stdout);
    return 0;
}
