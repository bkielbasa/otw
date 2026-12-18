/* Which module handles SetWindowsHookEx takes for which hooks (#835).
 *
 *     cl /nologo /W3 /LD hookdll.c user32.lib
 *     cl /nologo /W3 hookmod.c user32.lib
 *     copy hookdll.dll hookdata.dll
 *     hookmod.exe
 *
 * For each kind of hook (WH_MSGFILTER to WH_MOUSE_LL, the journal ones
 * and the unused 8 left out), each thread it is for (every thread, the
 * calling one, another one of this program), each module handle (none,
 * the program's own, the hook DLL's, user32's, the hook DLL loaded as a
 * data file, one that is no module) and each procedure (in the program,
 * in the hook DLL): 0 for a hook made (unhooked at once), else
 * GetLastError. One line per case, the kinds in KINDS' order. Then
 * which refusal comes first (no procedure, no such thread, no such
 * module, no such kind).
 */
#include <windows.h>
#include <stdio.h>

static const int KINDS[] = {-1, 2, 3, 4, 5, 6, 7, 9, 10, 11, 12, 13, 14};
#define COUNT (sizeof KINDS / sizeof KINDS[0])

static LRESULT CALLBACK exe_proc(int code, WPARAM wparam, LPARAM lparam)
{
    return CallNextHookEx(0, code, wparam, lparam);
}

static HANDLE ready, done;

static DWORD WINAPI other_thread(void *param)
{
    MSG msg;
    (void)param;
    PeekMessageA(&msg, 0, 0, 0, PM_NOREMOVE); /* a message queue */
    SetEvent(ready);
    WaitForSingleObject(done, INFINITE);
    return 0;
}

static void measure(const char *target, DWORD thread, const char *module_name, HINSTANCE module, const char *proc_name, HOOKPROC proc, int wide)
{
    unsigned i;
    printf("%s module=%s proc=%s%s:", target, module_name, proc_name, wide ? " W" : "");
    for (i = 0; i < COUNT; i++) {
        HHOOK hook;
        DWORD error;
        SetLastError(0);
        hook = wide ? SetWindowsHookExW(KINDS[i], proc, module, thread) : SetWindowsHookExA(KINDS[i], proc, module, thread);
        error = GetLastError();
        if (hook) {
            UnhookWindowsHookEx(hook);
            printf(" 0");
        } else {
            printf(" %lu", (unsigned long)error);
        }
    }
    printf("\n");
    fflush(stdout);
}

int main(void)
{
    HINSTANCE exe = GetModuleHandleA(0);
    HINSTANCE dll = LoadLibraryA("hookdll.dll");
    HINSTANCE data = LoadLibraryExA("hookdata.dll", 0, LOAD_LIBRARY_AS_DATAFILE);
    HINSTANCE user = GetModuleHandleA("user32.dll");
    HOOKPROC dll_proc = dll ? (HOOKPROC)GetProcAddress(dll, "HookProc") : 0;
    IMAGE_DOS_HEADER *dos = (IMAGE_DOS_HEADER *)exe;
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)((char *)exe + dos->e_lfanew);
    DWORD other;
    HANDLE thread;
    struct { const char *name; DWORD id; } targets[3];
    struct { const char *name; HINSTANCE handle; } modules[6];
    struct { const char *name; HOOKPROC proc; } procs[2];
    unsigned t, m, p;

    printf("pointer bytes: %u\n", (unsigned)sizeof(void *));
    printf("exe: characteristics %#x dll-characteristics %#x relocations %lu at-preferred-base %d\n",
           nt->FileHeader.Characteristics, nt->OptionalHeader.DllCharacteristics,
           (unsigned long)nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_BASERELOC].Size,
           (ULONG_PTR)exe == (ULONG_PTR)nt->OptionalHeader.ImageBase);
    printf("loaded: dll %d data %d (low bits %u) dll-proc %d\n", dll != 0, data != 0, (unsigned)((ULONG_PTR)data & 3), dll_proc != 0);
    printf("kinds:");
    for (t = 0; t < COUNT; t++)
        printf(" %d", KINDS[t]);
    printf("\n");
    fflush(stdout);

    ready = CreateEventA(0, TRUE, FALSE, 0);
    done = CreateEventA(0, TRUE, FALSE, 0);
    thread = CreateThread(0, 0, other_thread, 0, 0, &other);
    WaitForSingleObject(ready, INFINITE);

    targets[0].name = "every-thread"; targets[0].id = 0;
    targets[1].name = "this-thread"; targets[1].id = GetCurrentThreadId();
    targets[2].name = "other-thread"; targets[2].id = other;
    modules[0].name = "none"; modules[0].handle = 0;
    modules[1].name = "exe"; modules[1].handle = exe;
    modules[2].name = "dll"; modules[2].handle = dll;
    modules[3].name = "user32"; modules[3].handle = user;
    modules[4].name = "datafile"; modules[4].handle = data;
    modules[5].name = "bogus"; modules[5].handle = (HINSTANCE)(ULONG_PTR)0x12340000;
    procs[0].name = "exe"; procs[0].proc = exe_proc;
    procs[1].name = "dll"; procs[1].proc = dll_proc;

    for (t = 0; t < 3; t++)
        for (m = 0; m < 6; m++)
            for (p = 0; p < 2; p++) {
                if (!procs[p].proc || (m == 2 && !dll) || (m == 4 && !data))
                    continue;
                measure(targets[t].name, targets[t].id, modules[m].name, modules[m].handle, procs[p].name, procs[p].proc, 0);
            }
    /* The W function, where it could differ: every thread. */
    for (m = 0; m < 3; m++)
        measure("every-thread", 0, modules[m].name, modules[m].handle, "exe", exe_proc, 1);
    /* A procedure that is no code at all. */
    measure("every-thread", 0, "dll", dll, "null", 0, 0);
    measure("this-thread", GetCurrentThreadId(), "none", 0, "null", 0, 0);
    /* Which refusal comes first. */
    measure("every-thread", 0, "none", 0, "null", 0, 0);
    measure("every-thread", 0, "exe", exe, "null", 0, 0);
    measure("every-thread", 0, "bogus", modules[5].handle, "null", 0, 0);
    measure("this-thread", GetCurrentThreadId(), "bogus", modules[5].handle, "null", 0, 0);
    measure("no-such-thread", 0x7FFFFFF0, "none", 0, "exe", exe_proc, 0);
    measure("no-such-thread", 0x7FFFFFF0, "exe", exe, "exe", exe_proc, 0);
    measure("no-such-thread", 0x7FFFFFF0, "dll", dll, "exe", exe_proc, 0);
    measure("no-such-thread", 0x7FFFFFF0, "bogus", modules[5].handle, "exe", exe_proc, 0);
    measure("no-such-thread", 0x7FFFFFF0, "none", 0, "null", 0, 0);
    /* Kinds there are not: -2, 8, 15, 100. */
    for (t = 0; t < 4; t++) {
        static const int NONE[] = {-2, 8, 15, 100};
        HHOOK hook;
        SetLastError(0);
        hook = SetWindowsHookExA(NONE[t], exe_proc, 0, GetCurrentThreadId());
        printf("no-such-kind %d this-thread module=none proc=exe: %lu\n", NONE[t], hook ? 0ul : (unsigned long)GetLastError());
        if (hook)
            UnhookWindowsHookEx(hook);
        SetLastError(0);
        hook = SetWindowsHookExA(NONE[t], exe_proc, dll, 0);
        printf("no-such-kind %d every-thread module=dll proc=exe: %lu\n", NONE[t], hook ? 0ul : (unsigned long)GetLastError());
        if (hook)
            UnhookWindowsHookEx(hook);
        SetLastError(0);
        hook = SetWindowsHookExA(NONE[t], 0, modules[5].handle, 0x7FFFFFF0);
        printf("no-such-kind %d no-such-thread module=bogus proc=null: %lu\n", NONE[t], hook ? 0ul : (unsigned long)GetLastError());
        if (hook)
            UnhookWindowsHookEx(hook);
    }

    SetEvent(done);
    WaitForSingleObject(thread, INFINITE);
    printf("done\n");
    return 0;
}
