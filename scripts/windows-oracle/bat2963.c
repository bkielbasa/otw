/* bat2963.c: how CreateProcess starts a batch file (#2963).
 *
 *   bat2963.exe FOLDER
 *
 * Each case starts a batch file that writes its own command line
 * (%cmdcmdline%), %0, %1 and %2 to standard output and exits with 7; then
 * again with ComSpec naming this program, which prints the line it got.
 */
#define UNICODE
#define _UNICODE
#include <windows.h>
#include <stdio.h>
#include <wchar.h>

static wchar_t self[MAX_PATH], dir[MAX_PATH], text[8192];

static void file(const wchar_t *name, const char *what) {
    wchar_t path[MAX_PATH];
    FILE *f;
    swprintf(path, MAX_PATH, L"%ls\\%ls", dir, name);
    f = _wfopen(path, L"wb");
    if (f) { fputs(what, f); fclose(f); }
}

/* The probe's folder as ~ and the program as SELF, in either case. */
static void say(const wchar_t *what) {
    size_t d = wcslen(dir), s = wcslen(self);
    while (*what) {
        if (!_wcsnicmp(what, self, s)) { printf("SELF"); what += s; }
        else if (!_wcsnicmp(what, dir, d)) { printf("~"); what += d; }
        else { if (*what == '\r') printf("\\r"); else if (*what == '\n') printf("|"); else printf("%lc", *what); what++; }
    }
}

static const wchar_t *full(const wchar_t *with) { /* ~ is the folder */
    static wchar_t out[4][2048];
    static int n;
    wchar_t *o = out[n = (n + 1) % 4], *p = o;
    for (; *with; with++) if (*with == '~') { wcscpy(p, dir); p += wcslen(p); } else *p++ = *with;
    *p = 0;
    return o;
}

static void run(const char *name, const wchar_t *app, const wchar_t *line, void *env, DWORD flags) {
    SECURITY_ATTRIBUTES a = { sizeof a, 0, TRUE };
    STARTUPINFOW s = { sizeof s };
    PROCESS_INFORMATION p;
    HANDLE r, w;
    char raw[4096];
    wchar_t image[MAX_PATH] = L"?";
    DWORD n, size = MAX_PATH, code = 0, used = 0;
    wchar_t *mine = line ? _wcsdup(full(line)) : 0;
    BOOL ok;
    printf("%s: app ", name);
    if (app) say(full(app)); else printf("NULL");
    printf(" line ");
    if (line) { printf("["); say(mine); printf("]"); } else printf("NULL");
    CreatePipe(&r, &w, &a, 0);
    SetHandleInformation(r, HANDLE_FLAG_INHERIT, 0);
    s.dwFlags = STARTF_USESTDHANDLES;
    s.hStdOutput = s.hStdError = w;
    SetLastError(0);
    ok = CreateProcessW(app ? full(app) : 0, mine, 0, 0, TRUE, CREATE_SUSPENDED | flags, env, dir, &s, &p);
    n = GetLastError();
    CloseHandle(w);
    if (!ok) { printf(" -> 0 err=%lu\n", n); CloseHandle(r); return; }
    QueryFullProcessImageNameW(p.hProcess, 0, image, &size);
    ResumeThread(p.hThread);
    while (used < sizeof raw - 1 && ReadFile(r, raw + used, sizeof raw - 1 - used, &n, 0) && n) used += n;
    raw[used] = 0;
    if (WaitForSingleObject(p.hProcess, 20000)) TerminateProcess(p.hProcess, 99);
    GetExitCodeProcess(p.hProcess, &code);
    printf(" -> 1 exit=%lu image ", code);
    say(image);
    printf(" said ");
    MultiByteToWideChar(CP_ACP, 0, raw, -1, text, 8192);
    say(text);
    printf(" line-after ");
    if (mine) { printf("["); say(mine); printf("]"); } else printf("NULL");
    printf("\n");
    CloseHandle(r); CloseHandle(p.hProcess); CloseHandle(p.hThread);
}

static void all(const char *part) {
    printf("== %s\n", part);
    run("make", L"~\\x.bat", L"~\\x.bat", 0, 0);
    run("make-args", L"~\\x.bat", L"~\\x.bat a \"b c\"", 0, 0);
    run("app-only", L"~\\x.bat", 0, 0, 0);
    run("app-other-line", L"~\\x.bat", L"other a b", 0, 0);
    run("app-empty-line", L"~\\x.bat", L"", 0, 0);
    run("app-spaces", L"~\\with space\\y.cmd", L"y a", 0, 0);
    run("line", 0, L"~\\x.bat a \"b c\"", 0, 0);
    run("line-name", 0, L"x.bat a", 0, 0);
    run("line-no-extension", 0, L"x a", 0, 0);
    run("line-quoted-spaces", 0, L"\"~\\with space\\y.cmd\" a", 0, 0);
    run("line-spaces", 0, L"~\\with space\\y.cmd a", 0, 0);
    run("app-name", L"x.bat", L"x.bat a", 0, 0);
    run("upper", L"~\\UP.BAT", L"UP.BAT a", 0, 0);
    run("empty-file", L"~\\none.bat", L"none.bat", 0, 0);
    run("missing", L"~\\gone.bat", L"gone.bat", 0, 0);
    run("text", L"~\\t.txt", L"t.txt", 0, 0);
    run("program-named-bat", L"~\\prog.bat", L"prog.bat a", 0, 0);
}

int wmain(int argc, wchar_t **argv) {
    wchar_t to[MAX_PATH], old[MAX_PATH] = L"";
    const char *batch = "@echo off\r\necho line %cmdcmdline%\r\necho 0 %0\r\necho 1 %1\r\necho 2 %2\r\nexit 7\r\n";
    GetModuleFileNameW(0, self, MAX_PATH);
    if (argc > 1 && (!lstrcmpiW(argv[1], L"/c") || argc == 2 && !lstrcmpiW(argv[1], L"a"))) {
        printf("[%ls]", GetCommandLineW());
        return 5;
    }
    if (argc < 2) { printf("[%ls]", GetCommandLineW()); return 6; }
    setvbuf(stdout, 0, _IONBF, 0);
    GetFullPathNameW(argv[1], MAX_PATH, dir, 0);
    swprintf(to, MAX_PATH, L"%ls\\with space", dir);
    CreateDirectoryW(to, 0);
    file(L"x.bat", batch);
    file(L"UP.BAT", batch);
    file(L"with space\\y.cmd", batch);
    file(L"none.bat", "");
    file(L"t.txt", "text\r\n");
    swprintf(to, MAX_PATH, L"%ls\\prog.bat", dir);
    CopyFileW(self, to, FALSE);
    SetCurrentDirectoryW(dir);
    GetEnvironmentVariableW(L"ComSpec", old, MAX_PATH);
    all("ComSpec as it is");
    SetEnvironmentVariableW(L"ComSpec", self);
    all("ComSpec this program");
    /* Whose ComSpec: the caller's, or the block given to the child? */
    run("env-block-cmd", L"~\\x.bat", L"x.bat", (void *)(L"ComSpec=C:\\Windows\\System32\\cmd.exe\0SystemRoot=C:\\Windows\0"), CREATE_UNICODE_ENVIRONMENT);
    SetEnvironmentVariableW(L"ComSpec", 0);
    run("no-comspec", L"~\\x.bat", L"x.bat a", 0, 0);
    SetEnvironmentVariableW(L"ComSpec", L"C:\\gone\\cmd.exe");
    run("comspec-missing", L"~\\x.bat", L"x.bat a", 0, 0);
    SetEnvironmentVariableW(L"ComSpec", old);
    printf("== end\n");
    return 0;
}
