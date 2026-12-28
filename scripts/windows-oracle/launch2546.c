/* launch2546.c: where CreateProcess looks for the program it is given, and
 * in what order (#2546).
 *
 * The program copies itself to C:\o2546\prog\parent.exe and runs from there.
 * Each case puts copies of it in several places, starts the program named,
 * prints which copy ran, deletes that copy and asks again, until nothing is
 * found. Every case prints all it was set up with, so that a test can replay
 * it:
 *
 *   case LABEL
 *   file PATH          a copy of this program
 *   folder PATH        a folder of that name
 *   text PATH          a file that is no program
 *   cur PATH           the current folder
 *   path [VALUE]       the caller's PATH (or: path unset)
 *   given [VALUE]      the PATH of the environment given to CreateProcess
 *   dir [VALUE]        lpCurrentDirectory
 *   nodefault          NoDefaultCurrentDirectoryInExePath is set
 *   dlldir PATH        SetDllDirectory
 *   safe               SetSearchPathMode, the safe one
 *   app [VALUE]        lpApplicationName (or: app NULL)
 *   line [VALUE]       lpCommandLine (or: line NULL)
 *   ran [PATH] [LINE]  the child's module path and command line
 *   failed N           GetLastError
 *
 * cl /nologo /W3 /MT launch2546.c
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

#define R L"C:\\o2546\\"
#define W L"C:\\Windows\\"
#ifdef _WIN64
#define OTHER W L"SysWOW64\\"
#else
#define OTHER W L"Sysnative\\"
#endif
#define P12 R L"p1;" R L"p2"
#define OWN(n) R L"prog\\" n L"|" R L"cur\\" n L"|" R L"p1\\" n L"|" R L"p2\\" n
#define ALL(n) OWN(n) L"|" W L"System32\\" n L"|" W L"System\\" n L"|" W n L"|" OTHER n

static wchar_t self[MAX_PATH];

/* What a case may set besides its files and names; cleared after each. */
static struct {
    const wchar_t *path, *given, *dir, *dlldir, *cur;
    int unset, nodefault, safe;
} with;

static void folders_of(const wchar_t *file)
{
    wchar_t part[MAX_PATH];
    const wchar_t *at = file + 3;
    while ((at = wcschr(at, L'\\')) != NULL) {
        wcsncpy(part, file, at - file);
        part[at - file] = 0;
        CreateDirectoryW(part, NULL);
        at++;
    }
}

static void delete_file(const wchar_t *file)
{
    int i;
    for (i = 0; i < 100 && !DeleteFileW(file) && GetLastError() != ERROR_FILE_NOT_FOUND
         && GetLastError() != ERROR_PATH_NOT_FOUND; i++)
        Sleep(50);
}

/* Makes (or removes) the files of a list: PATH|F:FOLDER|T:TEXT FILE */
static void files(const wchar_t *list, int make)
{
    wchar_t copy[4096], *file, *next;
    wcscpy(copy, list);
    for (file = copy; file && *file; file = next) {
        next = wcschr(file, L'|');
        if (next)
            *next++ = 0;
        if (file[0] == L'F' && file[1] == L':') {
            if (make) {
                folders_of(file + 2);
                CreateDirectoryW(file + 2, NULL);
                printf("folder %ls\n", file + 2);
            } else
                RemoveDirectoryW(file + 2);
        } else if (file[0] == L'T' && file[1] == L':') {
            if (make) {
                HANDLE h;
                DWORD n;
                folders_of(file + 2);
                h = CreateFileW(file + 2, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
                WriteFile(h, "no program\r\n", 12, &n, NULL);
                CloseHandle(h);
                printf("text %ls\n", file + 2);
            } else
                delete_file(file + 2);
        } else if (make) {
            folders_of(file);
            printf("file %ls%s\n", file, CopyFileW(self, file, FALSE) ? "" : " NOT MADE");
        } else
            delete_file(file);
    }
}

static void run(const char *label, const wchar_t *list, const wchar_t *app, const wchar_t *line)
{
    const wchar_t *path = with.path ? with.path : P12;
    const wchar_t *cur = with.cur ? with.cur : R L"cur";
    wchar_t block[2048], buffer[1024], ran[2048];
    int turn;
    printf("case %s\n", label);
    files(list, 1);
    printf("cur %ls\n", cur);
    if (with.unset)
        printf("path unset\n");
    else
        printf("path [%ls]\n", path);
    if (with.given)
        printf("given [%ls]\n", with.given);
    if (with.dir)
        printf("dir [%ls]\n", with.dir);
    if (with.nodefault)
        printf("nodefault\n");
    if (with.dlldir)
        printf("dlldir %ls\n", with.dlldir);
    if (with.safe)
        printf("safe\n");
    if (app)
        printf("app [%ls]\n", app);
    else
        printf("app NULL\n");
    if (line)
        printf("line [%ls]\n", line);
    else
        printf("line NULL\n");
    CreateDirectoryW(cur, NULL);
    SetCurrentDirectoryW(cur);
    SetEnvironmentVariableW(L"PATH", with.unset ? NULL : path);
    SetEnvironmentVariableW(L"NoDefaultCurrentDirectoryInExePath", with.nodefault ? L"1" : NULL);
    SetDllDirectoryW(with.dlldir);
    if (with.given) {
        wchar_t *at = block;
        at += swprintf(at, 600, L"OTW2546=child") + 1;
        at += swprintf(at, 600, L"PATH=%ls", with.given) + 1;
        at += swprintf(at, 600, L"SystemRoot=C:\\Windows") + 1;
        *at = 0;
    }
    for (turn = 0; turn < 12; turn++) {
        STARTUPINFOW si;
        PROCESS_INFORMATION pi;
        FILE *f;
        size_t n;
        wchar_t *tab;
        memset(&si, 0, sizeof si);
        si.cb = sizeof si;
        if (line)
            wcscpy(buffer, line);
        DeleteFileW(R L"ran.txt");
        SetLastError(0);
        if (!CreateProcessW(app, line ? buffer : NULL, NULL, NULL, FALSE,
                            with.given ? CREATE_UNICODE_ENVIRONMENT : 0,
                            with.given ? block : NULL, with.dir, &si, &pi)) {
            printf("failed %lu\n", GetLastError());
            break;
        }
        WaitForSingleObject(pi.hProcess, 20000);
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        f = _wfopen(R L"ran.txt", L"rb");
        if (!f) {
            printf("ran nothing of ours\n");
            break;
        }
        n = fread(ran, sizeof(wchar_t), 2047, f);
        fclose(f);
        ran[n] = 0;
        tab = wcschr(ran, L'\t');
        *tab = 0;
        printf("ran [%ls] [%ls]\n", ran, tab + 1);
        delete_file(ran);
    }
    SetDllDirectoryW(NULL);
    SetCurrentDirectoryW(R);
    files(list, 0);
    memset(&with, 0, sizeof with);
}

static int child(void)
{
    wchar_t module[MAX_PATH];
    FILE *f = _wfopen(R L"ran.txt", L"wb");
    GetModuleFileNameW(NULL, module, MAX_PATH);
    if (!f)
        return 1;
    fwrite(module, sizeof(wchar_t), wcslen(module), f);
    fwrite(L"\t", sizeof(wchar_t), 1, f);
    fwrite(GetCommandLineW(), sizeof(wchar_t), wcslen(GetCommandLineW()), f);
    fclose(f);
    return 0;
}

static void cases(void)
{
    /* The order. */
    run("order", ALL(L"x2546.exe"), NULL, L"x2546.exe 1");
    run("order-noext", ALL(L"x2546.exe"), NULL, L"x2546 1");
    run("order-quoted", ALL(L"x2546.exe"), NULL, L"\"x2546.exe\" 1");
    run("order-quoted-noext", ALL(L"x2546.exe"), NULL, L"\"x2546\" 1");
    with.safe = 1;
    SetSearchPathMode(BASE_SEARCH_PATH_ENABLE_SAFE_SEARCHMODE);
    run("order-safe", ALL(L"x2546.exe"), NULL, L"x2546.exe 1");
    SetSearchPathMode(BASE_SEARCH_PATH_DISABLE_SAFE_SEARCHMODE);
    with.dlldir = R L"dll";
    run("order-dlldir", OWN(L"x2546.exe") L"|" R L"dll\\x2546.exe", NULL, L"x2546.exe 1");
    with.dir = R L"dir";
    run("order-dir", OWN(L"x2546.exe") L"|" R L"dir\\x2546.exe", NULL, L"x2546.exe 1");
    with.nodefault = 1;
    run("nodefault", ALL(L"x2546.exe"), NULL, L"x2546.exe 1");

    /* Extensions. */
    run("bare-file", OWN(L"x2546"), NULL, L"x2546 1");
    run("bare-and-exe", OWN(L"x2546") L"|" OWN(L"x2546.exe"), NULL, L"x2546 1");
    run("dot-name", OWN(L"x.y") L"|" OWN(L"x.y.exe"), NULL, L"x.y 1");
    run("dot-end", OWN(L"x2546") L"|" OWN(L"x2546.exe"), NULL, L"x2546. 1");
    run("com", OWN(L"x2546.com"), NULL, L"x2546 1");
    run("full-noext", R L"cur\\x2546|" R L"cur\\x2546.exe", NULL, R L"cur\\x2546 1");
    run("full-noext-quoted", R L"cur\\x2546|" R L"cur\\x2546.exe", NULL, L"\"" R L"cur\\x2546\" 1");
    run("full-dot-name", R L"cur\\x.y.exe", NULL, R L"cur\\x.y 1");
    run("full-dot-folder", R L"d.ot\\x2546.exe", NULL, R L"d.ot\\x2546 1");

    /* A folder in the name. */
    run("sub", OWN(L"sub\\x2546.exe"), NULL, L"sub\\x2546.exe 1");
    run("sub-noext", OWN(L"sub\\x2546.exe"), NULL, L"sub\\x2546 1");
    run("sub-slash", OWN(L"sub\\x2546.exe"), NULL, L"sub/x2546.exe 1");
    run("sub-dot-folder", OWN(L"s.b\\x2546.exe"), NULL, L"s.b\\x2546 1");
    run("dot-slash", OWN(L"x2546.exe"), NULL, L".\\x2546.exe 1");
    run("dotdot", OWN(L"x2546.exe"), NULL, L"..\\p2\\x2546.exe 1");
    run("rooted", OWN(L"x2546.exe"), NULL, L"\\o2546\\p2\\x2546.exe 1");
    run("drive-relative", OWN(L"x2546.exe"), NULL, L"C:x2546.exe 1");
    with.nodefault = 1;
    run("nodefault-sub", OWN(L"sub\\x2546.exe"), NULL, L"sub\\x2546.exe 1");
    with.nodefault = 1;
    run("nodefault-dot", OWN(L"x2546.exe"), NULL, L".\\x2546.exe 1");

    /* lpApplicationName. */
    run("app", ALL(L"x2546.exe"), L"x2546.exe", L"one two");
    run("app-noline", ALL(L"x2546.exe"), L"x2546.exe", NULL);
    run("app-noext", OWN(L"x2546.exe"), L"x2546", L"one two");
    run("app-bare", OWN(L"x2546") L"|" OWN(L"x2546.exe"), L"x2546", L"one two");
    run("app-sub", OWN(L"sub\\x2546.exe"), L"sub\\x2546.exe", L"one two");
    run("app-full", OWN(L"x2546.exe"), R L"p1\\x2546.exe", L"one two");
    run("app-full-noext", R L"p1\\x2546.exe", R L"p1\\x2546", L"one two");
    run("app-quoted", R L"p1\\x2546.exe", L"\"" R L"p1\\x2546.exe\"", L"one two");
    run("app-blank", R L"cur\\x 1.exe|" R L"cur\\x.exe", L"x 1.exe", L"one two");
    run("app-empty", OWN(L"x2546.exe"), L"", L"x2546.exe 1");
    with.nodefault = 1;
    run("app-nodefault", ALL(L"x2546.exe"), L"x2546.exe", L"one two");

    /* PATH. */
    with.path = L";;" R L"p1;;" R L"p2;";
    run("path-empty-parts", OWN(L"x2546.exe"), NULL, L"x2546.exe 1");
    with.path = L";;" R L"p1;;" R L"p2;";
    with.nodefault = 1;
    run("path-empty-parts-nodefault", OWN(L"x2546.exe"), NULL, L"x2546.exe 1");
    with.path = R L"p1;;" R L"p2";
    with.nodefault = 1;
    run("path-empty-middle", OWN(L"x2546.exe"), NULL, L"x2546.exe 1");
    with.path = R L"p1;" R L"p2;";
    with.nodefault = 1;
    run("path-empty-last", OWN(L"x2546.exe"), NULL, L"x2546.exe 1");
    with.path = L";";
    with.nodefault = 1;
    run("path-semicolon", OWN(L"x2546.exe"), NULL, L"x2546.exe 1");
    with.path = L"";
    with.nodefault = 1;
    run("path-empty", OWN(L"x2546.exe"), NULL, L"x2546.exe 1");
    with.path = L"\"" R L"p1\";" R L"p2";
    run("path-quoted", OWN(L"x2546.exe"), NULL, L"x2546.exe 1");
    with.path = L"\"" R L"p;3\";" R L"p2";
    run("path-quoted-semicolon", R L"p;3\\x2546.exe|" R L"p2\\x2546.exe", NULL, L"x2546.exe 1");
    with.path = R L"p 4;" R L"p2";
    run("path-blank", R L"p 4\\x2546.exe|" R L"p2\\x2546.exe", NULL, L"x2546.exe 1");
    with.path = L" " R L"p1 ; " R L"p2";
    run("path-blanks-around", R L"p1\\x2546.exe|" R L"p2\\x2546.exe", NULL, L"x2546.exe 1");
    with.path = R L"p1\\;C:/o2546/p2/";
    run("path-slashes", OWN(L"x2546.exe"), NULL, L"x2546.exe 1");
    with.path = L"rel;..\\p2;.";
    with.nodefault = 1;
    run("path-relative", R L"cur\\rel\\x2546.exe|" OWN(L"x2546.exe"), NULL, L"x2546.exe 1");
    with.path = L"%OTWP%;" R L"p2";
    SetEnvironmentVariableW(L"OTWP", R L"p1");
    run("path-variable", R L"p1\\x2546.exe|" R L"p2\\x2546.exe", NULL, L"x2546.exe 1");
    with.path = R L"nosuch;Z:\\nosuch;" R L"p2";
    run("path-missing", R L"p2\\x2546.exe", NULL, L"x2546.exe 1");
    with.unset = 1;
    run("path-unset", ALL(L"x2546.exe"), NULL, L"x2546.exe 1");
    with.given = R L"p2";
    with.path = R L"p1";
    run("path-given", OWN(L"x2546.exe"), NULL, L"x2546.exe 1");

    /* Unquoted lines with blanks. */
    run("blank-names", OWN(L"x.exe") L"|" OWN(L"x y.exe"), NULL, L"x y.exe 1");
    run("blank-names-noext", OWN(L"x.exe") L"|" OWN(L"x y.exe"), NULL, L"x y 1");
    run("blank-quoted", OWN(L"x.exe") L"|" OWN(L"x y.exe"), NULL, L"\"x y\" 1");
    run("program-rule", R L"cur\\pro.exe|" R L"cur\\pro gram\\x2546.exe", NULL, R L"cur\\pro gram\\x2546.exe 1");
    run("program-rule-bare", R L"cur\\pro|" R L"cur\\pro gram\\x2546.exe", NULL, R L"cur\\pro gram\\x2546.exe 1");
    run("program-rule-quoted", R L"cur\\pro.exe|" R L"cur\\pro gram\\x2546.exe", NULL, L"\"" R L"cur\\pro gram\\x2546.exe\" 1");
    run("blank-first", OWN(L"x2546.exe"), NULL, L" x2546.exe 1");
    run("quote-open", OWN(L"x2546.exe"), NULL, L"\"x2546.exe");
    run("quote-inside", OWN(L"x2546.exe"), NULL, L"x2546\".exe\" 1");

    /* What is there and is no program. */
    run("folder-first", L"F:" R L"prog\\x2546.exe|" R L"cur\\x2546.exe|" R L"p1\\x2546.exe", NULL, L"x2546.exe 1");
    run("text-first", L"T:" R L"prog\\x2546.exe|" R L"cur\\x2546.exe", NULL, L"x2546.exe 1");
    run("text-on-path", L"T:" R L"p1\\x2546.exe|" R L"p2\\x2546.exe", NULL, L"x2546.exe 1");
    run("none", L"", NULL, L"x2546.exe 1");
    run("none-full", L"", NULL, R L"cur\\x2546.exe 1");
    run("none-folder", L"", NULL, R L"nosuch\\x2546.exe 1");
    run("none-app", L"", L"x2546.exe", NULL);
    run("none-app-folder", L"", R L"nosuch\\x2546.exe", NULL);
}

int main(void)
{
    wchar_t stage[16] = L"";
    setvbuf(stdout, NULL, _IONBF, 0);
    GetModuleFileNameW(NULL, self, MAX_PATH);
    GetEnvironmentVariableW(L"OTW2546", stage, 16);
    if (!wcscmp(stage, L"child"))
        return child();
    if (!wcscmp(stage, L"parent")) {
        SetEnvironmentVariableW(L"OTW2546", L"child");
        cases();
        printf("done\n");
        return 0;
    }
    {
        STARTUPINFOW si;
        PROCESS_INFORMATION pi;
        memset(&si, 0, sizeof si);
        si.cb = sizeof si;
        folders_of(R L"prog\\parent.exe");
        CopyFileW(self, R L"prog\\parent.exe", FALSE);
        SetEnvironmentVariableW(L"OTW2546", L"parent");
        if (!CreateProcessW(R L"prog\\parent.exe", NULL, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
            printf("no parent %lu\n", GetLastError());
            return 1;
        }
        WaitForSingleObject(pi.hProcess, INFINITE);
    }
    return 0;
}
