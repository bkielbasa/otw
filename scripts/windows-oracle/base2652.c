/* base2652.c (#2652): programs without relocations, linked at one address
 * after another: whether CreateProcess starts them, where they run, and
 * the error and status it fails with.
 *
 *   cl /nologo /W3 /MT base2652.c
 *   cl /nologo /W3 /GS- /c /DCHILD /Fochild.obj base2652.c
 *   link /nologo /NODEFAULTLIB /ENTRY:start /SUBSYSTEM:CONSOLE /FIXED
 *        /OUT:small.exe child.obj
 *   (the same with /DCHILD=300 for a program of 300 MiB: big.exe)
 *   base2652 small.exe 100000000 400000 ...
 *
 * One line for each base (hex): the error, the status behind it, and, for
 * a program that starts, whether its PEB names the base asked for, its
 * exit code (42), and whether a second one started beside the first is at
 * that base too.
 */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef CHILD
#if CHILD > 1
static volatile char room[CHILD * 1024 * 1024];
#endif
int start(void)
{
#if CHILD > 1
    room[sizeof(room) - 1] = 42;
    return room[sizeof(room) - 1];
#else
    return 42;
#endif
}
#else

typedef LONG(NTAPI *QueryProcess)(HANDLE, int, void *, ULONG, ULONG *);
typedef LONG(NTAPI *LastStatus)(void);

static unsigned long long peb_base(HANDLE process)
{
    QueryProcess query = (QueryProcess)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtQueryInformationProcess");
    void *info[6] = {0};
    void *base = NULL;
    SIZE_T got = 0;
    if (query(process, 0, info, sizeof(info), NULL) != 0)
        return ~0ull;
    if (!ReadProcessMemory(process, (char *)info[1] + 2 * sizeof(void *), &base, sizeof(base), &got))
        return ~0ull;
    return (unsigned long long)(ULONG_PTR)base;
}

static int copy_at(const char *from, const char *to, unsigned long long base)
{
    FILE *file = fopen(from, "rb");
    static unsigned char bytes[1 << 20];
    size_t length;
    unsigned pe;
    if (!file)
        return 0;
    length = fread(bytes, 1, sizeof(bytes), file);
    fclose(file);
    pe = *(unsigned *)(bytes + 0x3C);
    if (*(unsigned short *)(bytes + pe + 24) == 0x20B) {
        *(unsigned long long *)(bytes + pe + 24 + 24) = base;
    } else {
        *(unsigned *)(bytes + pe + 24 + 28) = (unsigned)base;
    }
    file = fopen(to, "wb");
    if (!file)
        return 0;
    fwrite(bytes, 1, length, file);
    fclose(file);
    return 1;
}

static BOOL begin(char *name, PROCESS_INFORMATION *process)
{
    STARTUPINFOA startup = {sizeof(startup)};
    memset(process, 0, sizeof(*process));
    return CreateProcessA(name, NULL, NULL, NULL, FALSE, CREATE_SUSPENDED, NULL, NULL, &startup, process);
}

static DWORD finish(PROCESS_INFORMATION *process)
{
    DWORD code = 0xFFFFFFFF;
    ResumeThread(process->hThread);
    WaitForSingleObject(process->hProcess, 20000);
    GetExitCodeProcess(process->hProcess, &code);
    TerminateProcess(process->hProcess, 1);
    CloseHandle(process->hThread);
    CloseHandle(process->hProcess);
    return code;
}

int main(int argc, char **argv)
{
    LastStatus last = (LastStatus)GetProcAddress(GetModuleHandleA("ntdll.dll"), "RtlGetLastNtStatus");
    int i;
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    for (i = 2; i < argc; i++) {
        unsigned long long base = _strtoui64(argv[i], NULL, 16);
        PROCESS_INFORMATION first, second;
        char name[MAX_PATH];
        sprintf(name, "at%d_%s", i, argv[1]);
        if (!copy_at(argv[1], name, base)) {
            printf("%s %llx: no file\n", argv[1], base);
            continue;
        }
        SetLastError(0);
        if (!begin(name, &first)) {
            DWORD error = GetLastError();
            printf("%s %llx: refused error=%lu status=%08lx\n", argv[1], base, error, (unsigned long)last());
        } else {
            BOOL beside = begin(name, &second);
            unsigned long long at = peb_base(first.hProcess), too = beside ? peb_base(second.hProcess) : 0;
            DWORD code = finish(&first);
            DWORD again = beside ? finish(&second) : 0;
            printf("%s %llx: started at_base=%d exit=%lx second=%d at_base=%d exit=%lx\n", argv[1], base, at == base, code, beside, too == base, again);
        }
        fflush(stdout);
        DeleteFileA(name);
    }
    return 0;
}
#endif
