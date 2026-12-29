/* crt2874: what a child is given for each kind of STARTUPINFO
 * cbReserved2/lpReserved2 block, and what a C runtime's start-up makes of
 * it (#2874): none, a pointer with no size, a block shorter than its
 * count, a count beyond the block and beyond the C runtime's table, a
 * block that fits with an inherited handle, and a child of such a child.
 *
 * Built three ways: /MT (the C runtime in the program, as Electron's),
 * /MD (crt2874d.exe, the UCRT DLL), and crt2874n.c with no C runtime,
 * which says what GetStartupInfoW gives whatever the block is.
 *
 * With no CRT2874_MODE it is the parent: it starts each child for each
 * case and prints the child's exit code and what the child wrote to
 * rep.txt. With CRT2874_MODE=crt it is the child with a C runtime: it
 * says which descriptors its start-up took.
 */
#include <windows.h>
#include <io.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void quiet(const wchar_t *a, const wchar_t *b, const wchar_t *c, unsigned d, uintptr_t e)
{
    (void)a; (void)b; (void)c; (void)d; (void)e;
}

/* The child with a C runtime: its descriptors 0 to 5. */
static int child(void)
{
    char text[512];
    int at = 0, fd;
    DWORD written;
    HANDLE out = CreateFileW(L"rep.txt", FILE_APPEND_DATA, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    /* (After the start-up: it only keeps _get_osfhandle from ending the
     * program for a descriptor that is not open.) */
    _set_invalid_parameter_handler(quiet);
    at += sprintf(text + at, "  crt:");
    for (fd = 0; fd < 6; fd++) {
        intptr_t handle = _get_osfhandle(fd);
        if (handle == -1 || handle == -2) at += sprintf(text + at, " %d=%d", fd, (int)handle);
        else at += sprintf(text + at, " %d=type%lu", fd, GetFileType((HANDLE)handle));
    }
    at += sprintf(text + at, " write3=%d\r\n", _write(3, "x", 1));
    WriteFile(out, text, at, &written, NULL);
    CloseHandle(out);
    return 0;
}

static wchar_t folder[MAX_PATH];

/* The lines the child left in rep.txt, then the file is gone. */
static void show_report(void)
{
    char text[4096];
    DWORD got = 0;
    HANDLE in = CreateFileW(L"rep.txt", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
    if (in == INVALID_HANDLE_VALUE) {
        printf("  (no report)\n");
        return;
    }
    ReadFile(in, text, sizeof text - 1, &got, NULL);
    CloseHandle(in);
    text[got] = 0;
    fputs(text, stdout);
    DeleteFileW(L"rep.txt");
}

static void start(const char *name, const wchar_t *exe, const wchar_t *mode, BOOL inherit, DWORD flags, WORD size, BYTE *block, HANDLE std)
{
    STARTUPINFOW info;
    PROCESS_INFORMATION made;
    wchar_t path[MAX_PATH];
    DWORD code = 0xdead;
    memset(&info, 0, sizeof info);
    info.cb = sizeof info;
    info.dwFlags = flags;
    info.cbReserved2 = size;
    info.lpReserved2 = block;
    if (flags & STARTF_USESTDHANDLES) {
        info.hStdOutput = std;
        info.hStdError = std;
    }
    swprintf(path, MAX_PATH, L"%ls\\%ls", folder, exe);
    SetEnvironmentVariableW(L"CRT2874_MODE", mode);
    DeleteFileW(L"rep.txt");
    if (!CreateProcessW(path, NULL, NULL, NULL, inherit, 0, NULL, NULL, &info, &made)) {
        printf("%s %ls %ls: not created, error %lu\n", name, exe, mode, GetLastError());
        return;
    }
    if (WaitForSingleObject(made.hProcess, 30000) != WAIT_OBJECT_0) {
        TerminateProcess(made.hProcess, 0xbad);
        WaitForSingleObject(made.hProcess, 5000);
    }
    GetExitCodeProcess(made.hProcess, &code);
    CloseHandle(made.hThread);
    CloseHandle(made.hProcess);
    printf("%s %ls %ls: exit=%08lx\n", name, exe, mode, code);
    show_report();
    fflush(stdout);
}

/* The three children for one case. */
static void each(const char *name, BOOL inherit, DWORD flags, WORD size, BYTE *block, HANDLE std)
{
    start(name, L"crt2874n.exe", L"raw", inherit, flags, size, block, std);
    start(name, L"crt2874.exe", L"crt", inherit, flags, size, block, std);
    start(name, L"crt2874d.exe", L"crt", inherit, flags, size, block, std);
}

static BYTE block[65536];

/* A block of `size` bytes whose count is `count`, the rest zero. */
static void counted(const char *name, int count, WORD size)
{
    memset(block, 0, sizeof block);
    memcpy(block, &count, sizeof count);
    each(name, FALSE, 0, size, block, NULL);
}

int main(void)
{
    wchar_t mode[32] = L"";
    wchar_t *slash;
    SECURITY_ATTRIBUTES inheritable = { sizeof inheritable, NULL, TRUE };
    HANDLE file;
    intptr_t handles[4];
    int count;
    GetEnvironmentVariableW(L"CRT2874_MODE", mode, 32);
    if (mode[0]) return child();

    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
    GetModuleFileNameW(NULL, folder, MAX_PATH);
    slash = wcsrchr(folder, L'\\');
    if (slash) *slash = 0;
    printf("pointer=%u\n", (unsigned)sizeof(void *));

    /* No block; a pointer with no size. */
    each("none", FALSE, 0, 0, NULL, NULL);
    memset(block, 0, sizeof block);
    block[0] = 3;
    each("pointer-no-size", FALSE, 0, 0, block, NULL);

    /* Shorter than a count; a count with nothing after it. */
    block[0] = 1;
    each("two-bytes", FALSE, 0, 2, block, NULL);
    counted("count0-alone", 0, 4);
    counted("count1-alone", 1, 4);

    /* A count beyond the block (16 bytes, and the largest block). */
    counted("count64-in16", 64, 16);
    counted("count8191-in16", 8191, 16);
    counted("count8192-in16", 8192, 16);
    counted("count8193-in16", 8193, 16);
    counted("count65536-in16", 65536, 16);
    counted("countmax-in16", 0x7fffffff, 16);
    counted("countminus1-in16", -1, 16);
    counted("countmin-in16", (int)0x80000000u, 16);
    counted("count7281-in65535", 7281, 65535);
    counted("count8191-in65535", 8191, 65535);
    counted("count8192-in65535", 8192, 65535);
    counted("countmax-in65535", 0x7fffffff, 65535);
    counted("countminus1-in65535", -1, 65535);

    /* A block that fits: descriptor 3 a file, open, binary. */
    file = CreateFileW(L"fd3.txt", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, &inheritable, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    memset(block, 0, sizeof block);
    count = 4;
    memcpy(block, &count, 4);
    block[4 + 3] = 0x01;
    handles[0] = handles[1] = handles[2] = -1;
    handles[3] = (intptr_t)file;
    memcpy(block + 8, handles, sizeof handles);
    each("fits-inherited", TRUE, 0, (WORD)(8 + sizeof handles), block, NULL);
    each("fits-not-inherited", FALSE, 0, (WORD)(8 + sizeof handles), block, NULL);

    /* No block: standard handles given, handles inherited. */
    each("std-handles", TRUE, STARTF_USESTDHANDLES, 0, NULL, file);

    /* A child of a child: the first is given the block, its own child an
     * empty STARTUPINFO. */
    start("hop-fits", L"crt2874n.exe", L"hop", TRUE, 0, (WORD)(8 + sizeof handles), block, NULL);
    count = 0x7fffffff;
    memcpy(block, &count, 4);
    start("hop-countmax", L"crt2874n.exe", L"hop", TRUE, 0, 16, block, NULL);
    start("hop-std", L"crt2874n.exe", L"hop", TRUE, STARTF_USESTDHANDLES, 0, NULL, file);
    CloseHandle(file);
    return 0;
}
