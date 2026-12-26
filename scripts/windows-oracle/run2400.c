/* run2400.c: where ShellExecuteEx finds a bare program name (#2400).
 *
 * The probe copies itself as the helper: a copy whose file name starts with
 * "r24" writes its own path (and where the key's Path is in its PATH) to the
 * file that the environment variable R2400_OUT names, and ends. All of it is
 * done twice: elevated, and from a copy with a limited token. The order is
 * found by elimination: the helper is put in every place, the name is
 * started, the copy that answered is removed, until nothing starts.
 *
 *   cl /nologo /W3 run2400.c shell32.lib advapi32.lib user32.lib ole32.lib
 *   run2400.exe WORKDIR        (WORKDIR: an empty folder of its own)
 *
 * It needs an administrator (copies in the Windows folders and an App Paths
 * key under HKEY_LOCAL_MACHINE); everything it makes it removes again.
 */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <shellapi.h>
#include <objbase.h>
#include <stdio.h>
#include <string.h>

#define APP_PATHS "Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\\"

static char work[MAX_PATH], self[MAX_PATH], windows[MAX_PATH], system32[MAX_PATH], out_file[MAX_PATH];
/* The token names are started with; NULL: this process's own. */
static HANDLE limited;
/* This process is the copy that is not elevated. */
static int limited_copy;

/* The helper: says which copy of it runs. */
static int helper(void)
{
    static char path[32767];
    char out[MAX_PATH], me[MAX_PATH];
    FILE *f;
    if (!GetEnvironmentVariableA("R2400_OUT", out, sizeof out)) return 1;
    GetModuleFileNameA(NULL, me, sizeof me);
    path[0] = 0;
    GetEnvironmentVariableA("PATH", path, sizeof path);
    f = fopen(out, "w");
    if (!f) return 1;
    {
        /* Where the folder the App Paths key's Path names is in PATH. */
        char *at = strstr(path, "\\r2400w\\user");
        const char *where = !at ? "not in it" : at - path < 4 ? "first" : !at[12] ? "last" : !strcmp(at + 12, ";") ? "last, a semicolon after it" : "in the middle";
        fprintf(f, "%s\n%s\n", me, where);
    }
    fclose(f);
    return 0;
}

/* A path with this machine's folders taken out: {work}, {win}, {sys}. */
static const char *shown(const char *path)
{
    static char text[MAX_PATH + 16];
    size_t w = strlen(work), s = strlen(system32), n = strlen(windows);
    if (!_strnicmp(path, work, w)) sprintf(text, "{work}%s", path + w);
    else if (!_strnicmp(path, system32, s)) sprintf(text, "{sys}%s", path + s);
    else if (!_strnicmp(path, windows, n)) sprintf(text, "{win}%s", path + n);
    else sprintf(text, "%s", path);
    return text;
}

static void in_work(char *to, const char *rest)
{
    sprintf(to, "%s\\%s", work, rest);
}

/* A copy of the helper (or for .bat and .cmd a batch file that answers the
 * same way). */
static int put(const char *path)
{
    const char *ext = strrchr(path, '.');
    if (ext && (!_stricmp(ext, ".bat") || !_stricmp(ext, ".cmd"))) {
        FILE *f;
        /* (From the limited copy a batch file is cmd.exe's process, which
         * does not say which file it runs: left out there.) */
        if (limited) return 1;
        f = fopen(path, "w");
        if (!f) return 0;
        fprintf(f, "@echo %%~f0>\"%%R2400_OUT%%\"\n");
        fclose(f);
        return 1;
    }
    return CopyFileA(self, path, FALSE);
}

static void drop(const char *path)
{
    int i;
    const char *file = strrchr(path, '\\');
    /* Only ever the probe's own copies. */
    if (!file || _strnicmp(file + 1, "r24", 3)) return;
    for (i = 0; i < 50 && !DeleteFileA(path) && GetLastError() != ERROR_FILE_NOT_FOUND; i++) Sleep(100);
}

static void put_work(const char *rest)
{
    char path[MAX_PATH];
    in_work(path, rest);
    if (!put(path)) printf("  (no copy at %s: %lu)\n", rest, GetLastError());
}

static void drop_work(const char *rest)
{
    char path[MAX_PATH];
    in_work(path, rest);
    drop(path);
}

static void key(HKEY root, const char *name, DWORD type, const char *value, const char *path)
{
    char at[512];
    HKEY k;
    sprintf(at, "%s%s", APP_PATHS, name);
    if (RegCreateKeyExA(root, at, 0, NULL, 0, KEY_WRITE, NULL, &k, NULL)) {
        printf("  (no key %s)\n", name);
        return;
    }
    if (value) RegSetValueExA(k, NULL, 0, type, (const BYTE *)value, (DWORD)strlen(value) + 1);
    if (path) RegSetValueExA(k, "Path", 0, REG_SZ, (const BYTE *)path, (DWORD)strlen(path) + 1);
    RegCloseKey(k);
}

static void drop_key(HKEY root, const char *name)
{
    char at[512];
    sprintf(at, "%s%s", APP_PATHS, name);
    RegDeleteKeyA(root, at);
}

/* This process's token as the user has it before elevation: no
 * administrator, medium integrity (S-1-16-8192). */
static HANDLE limited_token(void)
{
    HANDLE own, limited;
    TOKEN_MANDATORY_LABEL label;
    SID_IDENTIFIER_AUTHORITY authority = { { 0, 0, 0, 0, 0, 16 } };
    PSID sid;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &own)) return NULL;
    if (!CreateRestrictedToken(own, LUA_TOKEN, 0, NULL, 0, NULL, 0, NULL, &limited)) return NULL;
    AllocateAndInitializeSid(&authority, 1, 8192, 0, 0, 0, 0, 0, 0, 0, &sid);
    label.Label.Attributes = SE_GROUP_INTEGRITY;
    label.Label.Sid = sid;
    if (!SetTokenInformation(limited, TokenIntegrityLevel, &label, sizeof label + GetLengthSid(sid))) return NULL;
    return limited;
}

/* Whether this process is elevated. */
static int elevated(void)
{
    HANDLE own;
    TOKEN_ELEVATION is = { 0 };
    DWORD size;
    OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &own);
    GetTokenInformation(own, TokenElevation, &is, sizeof is, &size);
    CloseHandle(own);
    return is.TokenIsElevated != 0;
}

static void start_here(const char *label, const char *name, const char *directory, char *found, int with_path);

/* Start `name`, from this process or (with `limited`) from a copy of the
 * probe that is not elevated; `found` gets the copy that answered ("" when
 * none did). */
static void start(const char *label, const char *name, const char *directory, char *found, int with_path)
{
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    char line[MAX_PATH + 8] = "";
    FILE *f;
    if (!limited) {
        start_here(label, name, directory, found, with_path);
        return;
    }
    fflush(stdout);
    SetEnvironmentVariableA("R2400_LABEL", label);
    SetEnvironmentVariableA("R2400_NAME", name);
    SetEnvironmentVariableA("R2400_DIRECTORY", directory);
    sprintf(line, "%d", with_path);
    SetEnvironmentVariableA("R2400_WITH_PATH", line);
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
    si.hStdError = GetStdHandle(STD_ERROR_HANDLE);
    sprintf(line, "\"%s\" /start", self);
    DeleteFileA(out_file);
    if (!CreateProcessAsUserA(limited, self, line, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        printf("%s: the limited copy did not start: %lu\n", label, GetLastError());
        if (found) found[0] = 0;
        return;
    }
    WaitForSingleObject(pi.hProcess, 60000);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
    line[0] = 0;
    f = fopen(out_file, "r");
    if (f) {
        if (fgets(line, sizeof line, f)) line[strcspn(line, "\r\n")] = 0;
        fclose(f);
    }
    if (found) strcpy(found, line);
}

static void start_here(const char *label, const char *name, const char *directory, char *found, int with_path)
{
    SHELLEXECUTEINFOA info;
    BOOL ok;
    DWORD error, waited = 0;
    char line[MAX_PATH + 8] = "", path[256] = "";
    FILE *f;
    DeleteFileA(out_file);
    memset(&info, 0, sizeof info);
    info.cbSize = sizeof info;
    info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC;
    info.lpFile = name;
    info.lpDirectory = directory;
    info.nShow = SW_HIDE;
    SetLastError(0);
    ok = ShellExecuteExA(&info);
    error = ok ? 0 : GetLastError();
    if (info.hProcess) {
        /* A program started by a copy that is not elevated stops before its
         * main on the runner: which one it is, its handle says. */
        char image[MAX_PATH] = "";
        DWORD size = sizeof image;
        QueryFullProcessImageNameA(info.hProcess, 0, image, &size);
        waited = WaitForSingleObject(info.hProcess, limited_copy ? 1500 : 20000);
        if (waited) {
            TerminateProcess(info.hProcess, 1);
            WaitForSingleObject(info.hProcess, 5000);
            f = fopen(out_file, "w");
            if (f) {
                fprintf(f, "%s\n", image);
                fclose(f);
            }
        }
        CloseHandle(info.hProcess);
    }
    f = fopen(out_file, "r");
    if (f) {
        if (fgets(line, sizeof line, f)) line[strcspn(line, "\r\n")] = 0;
        if (fgets(path, sizeof path, f)) path[strcspn(path, "\r\n")] = 0;
        fclose(f);
    }
    printf("%s \"%s\": ok=%d err=%lu inst=%d process=%d%s ran=%s", label, name, ok, error, (int)(INT_PTR)info.hInstApp > 32 ? 33 : (int)(INT_PTR)info.hInstApp, info.hProcess != NULL, waited ? " (not ended)" : "", line[0] ? shown(line) : "-");
    if (with_path == 1) printf(" its Path in PATH: %s", path);
    if (with_path == 2) printf(" elevated=%d", elevated());
    printf("\n");
    fflush(stdout);
    if (found) strcpy(found, line);
}

/* Start `name` until nothing starts, removing what did each time. */
static void eliminate(const char *label, const char *name, const char *directory)
{
    char found[MAX_PATH + 8], user[MAX_PATH], machine[MAX_PATH];
    int round;
    in_work(user, "user\\r24user.exe");
    in_work(machine, "machine\\r24machine.exe");
    for (round = 1; round <= 24; round++) {
        char title[64];
        sprintf(title, "%s %d", label, round);
        start(title, name, directory, found, 0);
        if (!found[0] || !strstr(found, "\\r24")) break;
        if (!_stricmp(found, user)) drop_key(HKEY_CURRENT_USER, "r24x.exe");
        else if (!_stricmp(found, machine)) drop_key(HKEY_LOCAL_MACHINE, "r24x.exe");
        else drop(found);
    }
}

static void everywhere(void)
{
    static const char *folders[] = { "app", "cwd", "dir", "path1", "path2" };
    char path[MAX_PATH], user[MAX_PATH], machine[MAX_PATH];
    int i;
    for (i = 0; i < 5; i++) {
        sprintf(path, "%s\\r24x.exe", folders[i]);
        put_work(path);
    }
    sprintf(path, "%s\\r24x.exe", windows);
    if (!put(path)) printf("  (no copy in the Windows folder: %lu)\n", GetLastError());
    sprintf(path, "%s\\System\\r24x.exe", windows);
    if (!put(path)) printf("  (no copy in the System folder: %lu)\n", GetLastError());
    sprintf(path, "%s\\r24x.exe", system32);
    if (!put(path)) printf("  (no copy in System32: %lu)\n", GetLastError());
    in_work(user, "user\\r24user.exe");
    in_work(machine, "machine\\r24machine.exe");
    key(HKEY_CURRENT_USER, "r24x.exe", REG_SZ, user, NULL);
    key(HKEY_LOCAL_MACHINE, "r24x.exe", REG_SZ, machine, NULL);
}

static void clear(void)
{
    static const char *folders[] = { "app", "cwd", "dir", "path1", "path2" };
    char path[MAX_PATH];
    int i;
    for (i = 0; i < 5; i++) {
        sprintf(path, "%s\\r24x.exe", folders[i]);
        drop_work(path);
    }
    sprintf(path, "%s\\r24x.exe", windows);
    drop(path);
    sprintf(path, "%s\\System\\r24x.exe", windows);
    drop(path);
    sprintf(path, "%s\\r24x.exe", system32);
    drop(path);
    drop_key(HKEY_CURRENT_USER, "r24x.exe");
    drop_key(HKEY_LOCAL_MACHINE, "r24x.exe");
}

static void measure(HKEY root);

int main(int argc, char **argv)
{
    static const char *made[] = { "app", "cwd", "dir", "path1", "path2", "user", "machine" };
    static char text[33000], old[32767];
    char path[MAX_PATH];
    const char *file;
    int i;

    GetModuleFileNameA(NULL, self, sizeof self);
    file = strrchr(self, '\\');
    if (file && !_strnicmp(file + 1, "r24", 3)) return helper();
    if (argc < 2) return 2;
    GetWindowsDirectoryA(windows, sizeof windows);
    GetSystemDirectoryA(system32, sizeof system32);
    CoInitializeEx(NULL, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    if (!strcmp(argv[1], "/start")) {
        /* The copy that is not elevated: one name, given in the
         * environment. The probe runs from WORKDIR\app. */
        static char label[128], name[MAX_PATH], directory[MAX_PATH], with[8];
        int has_directory = GetEnvironmentVariableA("R2400_DIRECTORY", directory, sizeof directory) != 0;
        limited_copy = 1;
        strcpy(work, self);
        *strrchr(work, '\\') = 0;
        *strrchr(work, '\\') = 0;
        GetEnvironmentVariableA("R2400_LABEL", label, sizeof label);
        GetEnvironmentVariableA("R2400_NAME", name, sizeof name);
        GetEnvironmentVariableA("R2400_OUT", out_file, sizeof out_file);
        GetEnvironmentVariableA("R2400_WITH_PATH", with, sizeof with);
        start_here(label, name, has_directory ? directory : NULL, NULL, atoi(with));
        return 0;
    }
    GetFullPathNameA(argv[1], sizeof work, work, NULL);
    for (i = 0; i < 7; i++) {
        in_work(path, made[i]);
        CreateDirectoryA(path, NULL);
    }
    /* The probe itself has to run from "app" (the application's folder). */
    in_work(path, "app\\run2400.exe");
    if (_stricmp(self, path)) {
        STARTUPINFOA si;
        PROCESS_INFORMATION pi;
        DWORD code = 1;
        memset(&si, 0, sizeof si);
        si.cb = sizeof si;
        if (!CopyFileA(self, path, FALSE)) return 3;
        sprintf(text, "\"%s\" \"%s\"", path, work);
        if (!CreateProcessA(path, text, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) return 4;
        WaitForSingleObject(pi.hProcess, INFINITE);
        GetExitCodeProcess(pi.hProcess, &code);
        return (int)code;
    }
    in_work(out_file, "answer.txt");
    SetEnvironmentVariableA("R2400_OUT", out_file);
    GetEnvironmentVariableA("PATH", old, sizeof old);
    sprintf(text, "%s\\path1;%s\\path2;%s", work, work, old);
    SetEnvironmentVariableA("PATH", text);
    in_work(path, "cwd");
    SetCurrentDirectoryA(path);
    in_work(path, "user\\r24user.exe");
    put(path);
    in_work(path, "machine\\r24machine.exe");
    put(path);
    printf("%d-bit, PATH = {work}\\path1;{work}\\path2;the machine's\n", (int)sizeof(void *) * 8);
    printf("=== elevated=%d, the keys under HKEY_LOCAL_MACHINE\n", elevated());
    fflush(stdout);
    measure(HKEY_LOCAL_MACHINE);
    limited = limited_token();
    if (!limited) {
        printf("no limited token: %lu\n", GetLastError());
        return 0;
    }
    printf("=== a copy that is not elevated, the keys under HKEY_CURRENT_USER\n");
    fflush(stdout);
    measure(HKEY_CURRENT_USER);
    return 0;
}

/* Everything measured, with the single keys under `root`. */
static void measure(HKEY root)
{
    static const char *extensions[] = { "com", "exe", "bat", "cmd", "pif" };
    static char old[32767];
    HKEY second = root == HKEY_LOCAL_MACHINE ? HKEY_CURRENT_USER : HKEY_LOCAL_MACHINE;
    char path[MAX_PATH], other[MAX_PATH];
    int i;

    start("who", "r24nothing", NULL, NULL, 2);
    printf("== the places, by elimination\n");
    everywhere();
    eliminate("bare", "r24x", NULL);
    clear();
    everywhere();
    eliminate("exe", "r24x.exe", NULL);
    clear();
    everywhere();
    in_work(path, "dir");
    eliminate("directory", "r24x", path);
    clear();

    printf("== the extensions in one folder, by elimination\n");
    for (i = 0; i < 5; i++) {
        sprintf(path, "cwd\\r24e.%s", extensions[i]);
        put_work(path);
    }
    eliminate("extension", "r24e", NULL);
    for (i = 0; i < 5; i++) {
        sprintf(path, "path1\\r24e.%s", extensions[i]);
        put_work(path);
    }
    eliminate("extension on PATH", "r24e", NULL);

    printf("== the process's PATHEXT\n");
    GetEnvironmentVariableA("PATHEXT", old, sizeof old);
    printf("PATHEXT=%s\n", old);
    SetEnvironmentVariableA("PATHEXT", ".CMD;.EXE");
    for (i = 0; i < 4; i++) {
        sprintf(path, "path1\\r24p.%s", extensions[i]);
        put_work(path);
    }
    eliminate("PATHEXT=.CMD;.EXE", "r24p", NULL);
    for (i = 0; i < 4; i++) {
        sprintf(path, "path1\\r24p.%s", extensions[i]);
        drop_work(path);
    }
    SetEnvironmentVariableA("PATHEXT", old);

    printf("== a folder's worse extension or a later folder's better one\n");
    put_work("cwd\\r24f.cmd");
    put_work("path1\\r24f.exe");
    eliminate("cwd .cmd, path1 .exe", "r24f", NULL);
    put_work("path1\\r24g.bat");
    put_work("path2\\r24g.com");
    eliminate("path1 .bat, path2 .com", "r24g", NULL);

    printf("== a name with a dot\n");
    put_work("path1\\r24d1.5.exe");
    start("r24d1.5.exe on PATH", "r24d1.5", NULL, NULL, 0);
    drop_work("path1\\r24d1.5.exe");
    put_work("cwd\\r24d1.5.exe");
    start("r24d1.5.exe in cwd", "r24d1.5", NULL, NULL, 0);
    drop_work("cwd\\r24d1.5.exe");
    in_work(path, "user\\r24user.exe");
    key(root, "r24d1.5.exe", REG_SZ, path, NULL);
    start("key r24d1.5.exe", "r24d1.5", NULL, NULL, 0);
    start("key r24d1.5.exe", "r24d1.5.exe", NULL, NULL, 0);
    drop_key(root, "r24d1.5.exe");
    key(root, "r24d1.5", REG_SZ, path, NULL);
    start("key r24d1.5", "r24d1.5", NULL, NULL, 0);
    drop_key(root, "r24d1.5");
    put_work("cwd\\r24t.exe");
    start("r24t.exe in cwd", "r24t.", NULL, NULL, 0);
    drop_work("cwd\\r24t.exe");

    printf("== the App Paths key\n");
    key(root, "r24k", REG_SZ, path, NULL);
    start("key without .exe", "r24k", NULL, NULL, 0);
    drop_key(root, "r24k");
    key(root, "r24k.com", REG_SZ, path, NULL);
    start("key r24k.com", "r24k", NULL, NULL, 0);
    start("key r24k.com", "r24k.com", NULL, NULL, 0);
    drop_key(root, "r24k.com");
    sprintf(other, "\"%s\"", path);
    key(root, "r24k.exe", REG_SZ, other, NULL);
    start("value in quotes", "r24k", NULL, NULL, 0);
    SetEnvironmentVariableA("R2400_USER", path);
    key(root, "r24k.exe", REG_EXPAND_SZ, "%R2400_USER%", NULL);
    start("REG_EXPAND_SZ", "r24k", NULL, NULL, 0);
    key(root, "r24k.exe", REG_SZ, "%R2400_USER%", NULL);
    start("REG_SZ with a variable", "r24k", NULL, NULL, 0);
    in_work(other, "gone\\r24gone.exe");
    key(root, "r24k.exe", REG_SZ, other, NULL);
    start("the program is gone", "r24k", NULL, NULL, 0);
    put_work("path1\\r24k.exe");
    start("the program is gone, one in path1", "r24k", NULL, NULL, 0);
    drop_work("path1\\r24k.exe");
    in_work(other, "machine\\r24machine.exe");
    key(second, "r24k.exe", REG_SZ, other, NULL);
    start("gone here, there under the other root", "r24k", NULL, NULL, 0);
    key(root, "r24k.exe", REG_SZ, "", NULL);
    start("empty here, there under the other root", "r24k", NULL, NULL, 0);
    drop_key(root, "r24k.exe");
    start("only under the other root", "r24k", NULL, NULL, 0);
    drop_key(second, "r24k.exe");
    in_work(other, "user");
    key(root, "r24k.exe", REG_SZ, path, other);
    start("with a Path value", "r24k", NULL, NULL, 1);
    key(root, "r24user.exe", REG_SZ, path, other);
    start("with a Path value under the program's own name", "r24user", NULL, NULL, 1);
    start("that program by another key", "r24k", NULL, NULL, 1);
    start("that program in full", path, NULL, NULL, 1);
    drop_key(root, "r24user.exe");
    key(root, "r24k.exe", REG_SZ, "r24user.exe", other);
    start("a bare name and a Path value", "r24k", NULL, NULL, 0);
    drop_key(root, "r24k.exe");

    printf("== nowhere\n");
    in_work(path, "cwd\\r24q");
    CreateDirectoryA(path, NULL);
    put_work("path1\\r24q.exe");
    start("a folder in cwd, r24q.exe in path1", "r24q", NULL, NULL, 0);
    drop_work("path1\\r24q.exe");
    RemoveDirectoryA(path);
    start("nothing", "r24nothing", NULL, NULL, 0);
    start("nothing", "r24nothing.exe", NULL, NULL, 0);
    start("spaces around", " r24nothing ", NULL, NULL, 0);
    put_work("cwd\\r24s.exe");
    start("spaces around r24s", " r24s ", NULL, NULL, 0);
    start("quotes around r24s", "\"r24s\"", NULL, NULL, 0);
    drop_work("cwd\\r24s.exe");
    printf("== end\n");
    fflush(stdout);
}
