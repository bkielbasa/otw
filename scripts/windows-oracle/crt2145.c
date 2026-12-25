/* crt2145: how the C runtime hands its file descriptors to a child it
 * starts (STARTUPINFO's cbReserved2/lpReserved2), what the child's C
 * runtime makes of such a block, and where a child finds a DLL it
 * imports (the parent's SetDllDirectory/AddDllDirectory, the PATH of the
 * child's environment or of the parent's) (#2145).
 *
 *   crt2145.exe                          the parent: every round
 *   crt2145.exe child REPORT [r:REPORT2] [FD...]
 *       the child: writes its STARTUPINFO block and its descriptors to
 *       REPORT, "child FD\n" to each FD, then (r:) starts itself as a
 *       child again (_spawnl) to show the block its own table makes.
 *
 * crt2145i.exe imports crt2145d.dll (crt2145i.c, crt2145d.c): its exit
 * code says whether the loader found the DLL (0xC0000135: not found). */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdarg.h>
#include <errno.h>
#include <io.h>
#include <fcntl.h>
#include <process.h>
#include <sys/stat.h>

static HANDLE report = INVALID_HANDLE_VALUE;

static void out(const char *fmt, ...)
{
    char text[2048];
    va_list ap;
    int n;
    DWORD written;
    va_start(ap, fmt);
    n = _vsnprintf(text, sizeof text - 1, fmt, ap);
    va_end(ap);
    if (n < 0) n = (int)strlen(text);
    if (report != INVALID_HANDLE_VALUE) {
        WriteFile(report, text, n, &written, NULL);
    } else {
        WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), text, n, &written, NULL);
    }
}

static void quiet(const wchar_t *e, const wchar_t *f, const wchar_t *file, unsigned line, uintptr_t r)
{
    (void)e; (void)f; (void)file; (void)line; (void)r;
}

static void dump_block(void)
{
    STARTUPINFOW si;
    const unsigned char *p;
    int count, i;
    memset(&si, 0, sizeof si);
    GetStartupInfoW(&si);
    out("startup cb=%lu flags=%#lx cbReserved2=%u lpReserved2=%s\n", si.cb, si.dwFlags, si.cbReserved2,
        si.lpReserved2 ? "set" : "NULL");
    if (!si.lpReserved2 || si.cbReserved2 < 4) return;
    p = si.lpReserved2;
    out("bytes");
    for (i = 0; i < si.cbReserved2; i++) out(" %02x", p[i]);
    out("\n");
    memcpy(&count, p, sizeof count);
    out("count=%d (4 + count*(1+%u) = %u)\n", count, (unsigned)sizeof(HANDLE),
        (unsigned)(4 + count * (1 + sizeof(HANDLE))));
    for (i = 0; i < count && i < 16 && 4 + count + (i + 1) * (int)sizeof(HANDLE) <= si.cbReserved2; i++) {
        HANDLE h;
        memcpy(&h, p + 4 + count + i * sizeof(HANDLE), sizeof h);
        out("  slot %d flags=%#04x handle=%p\n", i, p[4 + i], h);
    }
}

static const char *type_name(DWORD type)
{
    switch (type) {
    case FILE_TYPE_DISK: return "disk";
    case FILE_TYPE_CHAR: return "char";
    case FILE_TYPE_PIPE: return "pipe";
    case FILE_TYPE_UNKNOWN: return "unknown";
    default: return "?";
    }
}

static void dump_fds(void)
{
    int fd;
    out("std in=%p out=%p err=%p\n", GetStdHandle(STD_INPUT_HANDLE), GetStdHandle(STD_OUTPUT_HANDLE),
        GetStdHandle(STD_ERROR_HANDLE));
    for (fd = 0; fd < 16; fd++) {
        intptr_t h = _get_osfhandle(fd);
        int mode, tty;
        if (h == -1) {
            out("  fd %d closed (errno %d)\n", fd, errno);
            continue;
        }
        tty = _isatty(fd);
        mode = _setmode(fd, _O_BINARY);
        if (mode != -1) _setmode(fd, mode);
        out("  fd %d handle=%p type=%s isatty=%d mode=%#x\n", fd, (void *)h,
            h == -2 ? "none" : type_name(GetFileType((HANDLE)h)), tty, mode);
    }
}

static int child(int argc, char **argv)
{
    int i;
    const char *relay = NULL;
    report = CreateFileA(argv[2], GENERIC_WRITE, FILE_SHARE_READ, NULL, CREATE_ALWAYS, 0, NULL);
    dump_block();
    dump_fds();
    for (i = 3; i < argc; i++) {
        if (strncmp(argv[i], "r:", 2) == 0) {
            relay = argv[i] + 2;
        } else {
            char text[32];
            int fd = atoi(argv[i]);
            int n = sprintf(text, "child %d\n", fd);
            int w = _write(fd, text, n);
            out("write fd %d -> %d (errno %d)\n", fd, w, w < 0 ? errno : 0);
        }
    }
    if (relay) {
        char self[MAX_PATH];
        intptr_t r;
        GetModuleFileNameA(NULL, self, MAX_PATH);
        r = _spawnl(_P_WAIT, self, self, "child", relay, NULL);
        out("relay -> %d\n", (int)r);
    }
    CloseHandle(report);
    return 0;
}

static void show(const char *name)
{
    char text[8192];
    DWORD got = 0;
    HANDLE f = CreateFileA(name, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
    if (f == INVALID_HANDLE_VALUE) {
        out("[%s missing]\n", name);
        return;
    }
    ReadFile(f, text, sizeof text - 1, &got, NULL);
    CloseHandle(f);
    text[got] = 0;
    out("--- %s\n", name);
    {
        DWORD at, written;
        for (at = 0; at < got; at += 1024) {
            WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), text + at, got - at < 1024 ? got - at : 1024, &written, NULL);
        }
    }
    out("---\n");
}

static void drain(int fd)
{
    char text[256];
    DWORD avail = 0;
    PeekNamedPipe((HANDLE)_get_osfhandle(fd), NULL, 0, NULL, &avail, NULL);
    if (avail == 0) {
        out("pipe fd %d: empty\n", fd);
        return;
    }
    {
        int n = _read(fd, text, sizeof text - 1);
        int i;
        out("pipe fd %d: %d bytes:", fd, n);
        for (i = 0; i < n; i++) out(" %02x", (unsigned char)text[i]);
        out("\n");
    }
}

static char here[MAX_PATH], self[MAX_PATH], dir[MAX_PATH];

static void put_dll(const char *where)
{
    char to[MAX_PATH];
    sprintf(to, "%s\\crt2145d.dll", where);
    if (!CopyFileA("dllsrc.dll", to, FALSE)) out("copy to %s failed %lu\n", where, GetLastError());
}

static void take_dll(const char *where)
{
    char to[MAX_PATH];
    sprintf(to, "%s\\crt2145d.dll", where);
    DeleteFileA(to);
}

static void importer(const char *label, char **env)
{
    char exe[MAX_PATH];
    intptr_t r;
    sprintf(exe, "%s\\sub\\crt2145i.exe", here);
    if (env) {
        r = _spawnle(_P_WAIT, exe, exe, NULL, env);
    } else {
        r = _spawnl(_P_WAIT, exe, exe, NULL);
    }
    out("dll %s: exit %#lx\n", label, (unsigned long)r);
}

static void dll_rounds(void)
{
    char a[MAX_PATH], b[MAX_PATH], c[MAX_PATH], path[8192], env_path[8192], from[MAX_PATH];
    wchar_t wide[MAX_PATH];
    char *env[3];
    const char *old = getenv("PATH");
    HMODULE k32 = GetModuleHandleA("kernel32.dll");
    typedef PVOID (WINAPI * add_t)(PCWSTR);
    typedef BOOL (WINAPI * remove_t)(PVOID);
    typedef BOOL (WINAPI * defaults_t)(DWORD);
    add_t add = (add_t)GetProcAddress(k32, "AddDllDirectory");
    remove_t remove_dir = (remove_t)GetProcAddress(k32, "RemoveDllDirectory");
    defaults_t defaults = (defaults_t)GetProcAddress(k32, "SetDefaultDllDirectories");
    PVOID cookie;

    sprintf(a, "%s\\dllA", here);
    sprintf(b, "%s\\dllB", here);
    sprintf(c, "%s\\dllC", here);
    CreateDirectoryA(a, NULL);
    CreateDirectoryA(b, NULL);
    CreateDirectoryA(c, NULL);
    CreateDirectoryA("sub", NULL);
    sprintf(from, "%s\\crt2145i.exe", dir);
    {
        char to[MAX_PATH];
        sprintf(to, "%s\\sub\\crt2145i.exe", here);
        CopyFileA(from, to, FALSE);
    }
    sprintf(from, "%s\\crt2145d.dll", dir);
    MoveFileExA(from, "dllsrc.dll", MOVEFILE_REPLACE_EXISTING | MOVEFILE_COPY_ALLOWED);

    importer("nowhere", NULL);

    put_dll(dir);
    importer("parent-exe-dir", NULL);
    take_dll(dir);

    put_dll(a);
    MultiByteToWideChar(CP_ACP, 0, a, -1, wide, MAX_PATH);
    out("SetDllDirectoryW -> %d\n", SetDllDirectoryW(wide));
    importer("setdlldirectory", NULL);
    /* A child that loads it at run time, and its own child. */
    out("hop -> %d\n", (int)_spawnl(_P_WAIT, self, self, "hop", "rep5.txt", NULL));
    show("rep5.txt");
    SetDllDirectoryW(NULL);

    if (add && defaults) {
        cookie = add(wide);
        out("AddDllDirectory -> %s, SetDefaultDllDirectories -> %d\n", cookie ? "cookie" : "NULL",
            defaults(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS));
        importer("adddlldirectory", NULL);
        if (cookie) remove_dir(cookie);
        defaults(LOAD_LIBRARY_SEARCH_APPLICATION_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_USER_DIRS);
    }
    take_dll(a);

    /* The child's own environment says PATH=b;old, the parent's has no b. */
    put_dll(b);
    sprintf(env_path, "PATH=%s;%s", b, old ? old : "");
    env[0] = env_path;
    env[1] = "SystemRoot=C:\\Windows";
    env[2] = NULL;
    importer("child-env-path", env);
    take_dll(b);

    /* The parent's PATH has c, the child's environment does not. */
    put_dll(c);
    sprintf(path, "PATH=%s;%s", c, old ? old : "");
    _putenv(path);
    importer("parent-path-inherited", NULL);
    sprintf(env_path, "PATH=%s", old ? old : "");
    env[0] = env_path;
    importer("parent-path-not-child", env);
    /* SetEnvironmentVariable only (not the CRT's copy). */
    sprintf(path, "PATH=%s", old ? old : "");
    _putenv(path);
    sprintf(path, "%s;%s", c, old ? old : "");
    SetEnvironmentVariableA("PATH", path);
    importer("win32-path-only", NULL);
    SetEnvironmentVariableA("PATH", old);
    take_dll(c);
}

static void raw_round(int pipe_write, int text_fd, int binary_fd, int append_fd)
{
    /* Made by hand: 8 slots. */
    unsigned char block[4 + 8 + 8 * sizeof(HANDLE)];
    unsigned char flags[8] = { 0x00, 0x81, 0x01, 0x09, 0x81, 0x01, 0x00, 0x21 };
    HANDLE handles[8];
    int count = 8, i;
    wchar_t line[1024];
    STARTUPINFOW si;
    PROCESS_INFORMATION pi;
    handles[0] = INVALID_HANDLE_VALUE;
    handles[1] = (HANDLE)_get_osfhandle(pipe_write);
    handles[2] = INVALID_HANDLE_VALUE;
    handles[3] = (HANDLE)_get_osfhandle(pipe_write);
    handles[4] = (HANDLE)_get_osfhandle(text_fd);
    handles[5] = (HANDLE)_get_osfhandle(binary_fd);
    handles[6] = (HANDLE)_get_osfhandle(binary_fd);
    handles[7] = (HANDLE)_get_osfhandle(append_fd);
    memcpy(block, &count, 4);
    memcpy(block + 4, flags, 8);
    for (i = 0; i < 8; i++) memcpy(block + 12 + i * sizeof(HANDLE), &handles[i], sizeof(HANDLE));
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    si.cbReserved2 = (WORD)sizeof block;
    si.lpReserved2 = block;
    swprintf(line, 1024, L"\"%hs\" child rep3.txt r:rep3b.txt 1 3 4 5 6 7", self);
    if (CreateProcessW(NULL, line, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        WaitForSingleObject(pi.hProcess, 30000);
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        out("raw: started\n");
    } else {
        out("raw: CreateProcessW failed %lu\n", GetLastError());
    }

    /* Standard output given in binary (FOPEN alone): does it stay binary? */
    block[5] = 0x01;
    swprintf(line, 1024, L"\"%hs\" child rep6.txt 1", self);
    if (CreateProcessW(NULL, line, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        WaitForSingleObject(pi.hProcess, 30000);
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        out("raw binary std: started\n");
    }
    block[5] = 0x81;

    /* A block whose count says more slots than cbReserved2 holds. */
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    count = 40;
    memcpy(block, &count, 4);
    si.cbReserved2 = (WORD)sizeof block;
    si.lpReserved2 = block;
    swprintf(line, 1024, L"\"%hs\" child rep4.txt 3", self);
    if (CreateProcessW(NULL, line, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        WaitForSingleObject(pi.hProcess, 30000);
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        out("short: started\n");
    }
}

int main(int argc, char **argv)
{
    int p[2], q[2], t, b, a, n, nul, w, i;
    intptr_t r;
    _set_invalid_parameter_handler(quiet);
    GetModuleFileNameA(NULL, self, MAX_PATH);
    strcpy(dir, self);
    *strrchr(dir, '\\') = 0;
    GetCurrentDirectoryA(MAX_PATH, here);
    if (argc >= 3 && strcmp(argv[1], "child") == 0) return child(argc, argv);
    if (argc >= 3 && strcmp(argv[1], "hop") == 0) {
        wchar_t dll_dir[MAX_PATH] = L"";
        DWORD got;
        HMODULE dll;
        report = CreateFileA(argv[2], GENERIC_WRITE, FILE_SHARE_READ, NULL, CREATE_ALWAYS, 0, NULL);
        got = GetDllDirectoryW(MAX_PATH, dll_dir);
        out("hop: GetDllDirectoryW -> %lu \"%ls\"\n", got, dll_dir);
        dll = LoadLibraryA("crt2145d.dll");
        out("hop: LoadLibraryA -> %s (error %lu)\n", dll ? "loaded" : "NULL", dll ? 0 : GetLastError());
        if (dll) FreeLibrary(dll);
        importer("grandchild", NULL);
        CloseHandle(report);
        return 0;
    }
    out("sizeof(HANDLE)=%u\n", (unsigned)sizeof(HANDLE));

    out("_pipe binary -> %d\n", _pipe(p, 4096, _O_BINARY));
    out("_pipe text noinherit -> %d\n", _pipe(q, 4096, _O_TEXT | _O_NOINHERIT));
    t = _open("t.txt", _O_CREAT | _O_TRUNC | _O_RDWR | _O_TEXT, _S_IREAD | _S_IWRITE);
    b = _open("b.bin", _O_CREAT | _O_TRUNC | _O_RDWR | _O_BINARY, _S_IREAD | _S_IWRITE);
    a = _open("a.txt", _O_CREAT | _O_TRUNC | _O_WRONLY | _O_APPEND | _O_BINARY, _S_IREAD | _S_IWRITE);
    n = _open("n.txt", _O_CREAT | _O_TRUNC | _O_RDWR | _O_NOINHERIT, _S_IREAD | _S_IWRITE);
    nul = _open("NUL", _O_WRONLY);
    w = _open("w.txt", _O_CREAT | _O_TRUNC | _O_RDWR | _O_U16TEXT, _S_IREAD | _S_IWRITE);
    out("fds: pipe %d %d, pipe noinherit %d %d, text %d, binary %d, append %d, noinherit %d, nul %d, u16 %d\n",
        p[0], p[1], q[0], q[1], t, b, a, n, nul, w);
    out("_dup2(binary, 14) -> %d\n", _dup2(b, 14));
    out("parent:\n");
    dump_fds();

    {
        char fd_text[16];
        sprintf(fd_text, "%d", p[1]);
        r = _spawnl(_P_WAIT, self, self, "child", "rep1.txt", fd_text, "14", NULL);
        out("_spawnl P_WAIT -> %d\n", (int)r);
        show("rep1.txt");
        drain(p[0]);

        DeleteFileA("rep2.txt");
        r = _spawnl(_P_DETACH, self, self, "child", "rep2.txt", fd_text, NULL);
        out("_spawnl P_DETACH -> %d\n", (int)r);
        for (i = 0; i < 100 && GetFileAttributesA("rep2.txt") == INVALID_FILE_ATTRIBUTES; i++) Sleep(100);
        Sleep(1000);
        show("rep2.txt");
        drain(p[0]);
    }

    raw_round(p[1], t, b, a);
    show("rep3.txt");
    show("rep3b.txt");
    show("rep4.txt");
    show("rep6.txt");
    drain(p[0]);

    dll_rounds();
    return 0;
}
