/* stack2587.c: the stack a program's header asks for (#2587). The PE
 * header's SizeOfStackReserve and SizeOfStackCommit against the stacks
 * Windows makes, addresses relative to the stack's StackBase:
 *
 *   stack2587 patch OUT RESERVE COMMIT   a copy of this program with these
 *                                        values in its header (hex)
 *   stack2587 launch FILE ARGS           CreateProcess, its error or the
 *                                        exit code (30 s at most)
 *   stack2587 bounds      the first thread: TEB, VirtualQuery,
 *                         GetCurrentThreadStackLimits
 *   stack2587 threads     CreateThread and _beginthreadex by size and flag
 *   stack2587 fibers      CreateFiberEx and CreateFiber by commit, reserve
 *   stack2587 pool        the threads of work items, timers and waits
 *   stack2587 native      RtlCreateUserThread, NtCreateThreadEx
 *   stack2587 grow        StackLimit as the first thread goes deeper
 *   stack2587 overflow G  recursion to the end: the exception, what is left
 *                         (G: SetThreadStackGuarantee first, hex, 0 none)
 *   stack2587 frame       a 3 MB frame, touched from the top down
 *   stack2587 many N      N threads of size 0, all alive: how many were
 *                         made, the commit and working set before and after
 *
 * cl /nologo /W3 /MT /GS- /Od stack2587.c /link /STACK:0x100000,0x1000
 */
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <psapi.h>
#include <process.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <malloc.h>
#pragma comment(lib, "psapi.lib")

#ifdef _WIN64
#define OFF_DEALLOC 0x1478
#define OFF_GUARANTEE 0x1748
#else
#define OFF_DEALLOC 0xE0C
#define OFF_GUARANTEE 0xF78
#endif

typedef unsigned long long U;

#define TIB ((NT_TIB *)NtCurrentTeb())
#define T_BASE ((ULONG_PTR)TIB->StackBase)
#define T_LIMIT ((ULONG_PTR)TIB->StackLimit)
#define T_DEALLOC (*(ULONG_PTR *)((BYTE *)NtCurrentTeb() + OFF_DEALLOC))
#define T_GUARANTEE (*(ULONG *)((BYTE *)NtCurrentTeb() + OFF_GUARANTEE))

/* What a thread sees of its stack, kept to be printed by the first one
 * (printing uses stack). */
typedef struct {
    U base, limit, dealloc, low, high, allocation, sp;
    int count;
    struct { U at, size; DWORD state, protect; } region[12];
} Seen;

static void __declspec(noinline) look(Seen *seen)
{
    MEMORY_BASIC_INFORMATION mbi;
    ULONG_PTR low = 0, high = 0, at;
    seen->base = T_BASE;
    seen->limit = T_LIMIT;
    seen->dealloc = T_DEALLOC;
    seen->sp = (U)(ULONG_PTR)&mbi;
    GetCurrentThreadStackLimits(&low, &high);
    seen->low = low;
    seen->high = high;
    seen->allocation = VirtualQuery(&mbi, &mbi, sizeof mbi) ? (U)(ULONG_PTR)mbi.AllocationBase : 0;
    seen->count = 0;
    for (at = T_DEALLOC; at < T_BASE && seen->count < 12; at = (ULONG_PTR)mbi.BaseAddress + mbi.RegionSize) {
        if (!VirtualQuery((void *)at, &mbi, sizeof mbi))
            break;
        seen->region[seen->count].at = (U)(ULONG_PTR)mbi.BaseAddress;
        seen->region[seen->count].size = mbi.RegionSize;
        seen->region[seen->count].state = mbi.State;
        seen->region[seen->count++].protect = mbi.Protect;
    }
}

static void show(const char *what, const Seen *s)
{
    int i;
    printf("%s: size %llx limit base-%llx limits %s allocation %s", what, s->base - s->dealloc, s->base - s->limit,
           s->low == s->dealloc && s->high == s->base ? "same" : "DIFFER", s->allocation == s->dealloc ? "same" : "DIFFERS");
    printf(" align %s regions", (s->dealloc & 0xFFFF) ? "NO" : "64K");
    for (i = 0; i < s->count; i++)
        printf(" base-%llx+%llx/%lx/%lx", s->base - s->region[i].at, s->region[i].size, s->region[i].state, s->region[i].protect);
    printf("\n");
}

static void header(void)
{
    BYTE *base = (BYTE *)GetModuleHandleW(NULL);
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)(base + ((IMAGE_DOS_HEADER *)base)->e_lfanew);
    printf("header reserve %llx commit %llx\n", (U)nt->OptionalHeader.SizeOfStackReserve, (U)nt->OptionalHeader.SizeOfStackCommit);
}

static DWORD WINAPI look_thread(void *seen)
{
    look(seen);
    return 0;
}

static unsigned __stdcall look_begin(void *seen)
{
    look(seen);
    return 0;
}

static const struct { SIZE_T size; DWORD flags; } asked[] = {
    {0, 0}, {1, 0}, {0x1000, 0}, {0x10000, 0}, {0xFF000, 0}, {0x100000, 0}, {0x180000, 0}, {0x300000, 0}, {0x900000, 0},
    {0, STACK_SIZE_PARAM_IS_A_RESERVATION}, {1, STACK_SIZE_PARAM_IS_A_RESERVATION}, {0x1000, STACK_SIZE_PARAM_IS_A_RESERVATION},
    {0x10000, STACK_SIZE_PARAM_IS_A_RESERVATION}, {0x12345, STACK_SIZE_PARAM_IS_A_RESERVATION}, {0x40000, STACK_SIZE_PARAM_IS_A_RESERVATION},
    {0x180000, STACK_SIZE_PARAM_IS_A_RESERVATION}, {0x2000000, STACK_SIZE_PARAM_IS_A_RESERVATION}, {0x7FFF0000, STACK_SIZE_PARAM_IS_A_RESERVATION},
};

static void threads(void)
{
    int i, begin;
    for (begin = 0; begin < 2; begin++)
        for (i = 0; i < (int)(sizeof asked / sizeof *asked); i++) {
            Seen seen;
            char what[80];
            HANDLE thread;
            if (begin && i != 0 && i != 3 && i != 12)
                continue;
            memset(&seen, 0, sizeof seen);
            sprintf(what, "%s %llx%s", begin ? "_beginthreadex" : "CreateThread", (U)asked[i].size, asked[i].flags ? " reservation" : "");
            SetLastError(0);
            thread = begin ? (HANDLE)_beginthreadex(NULL, (unsigned)asked[i].size, look_begin, &seen, asked[i].flags, NULL)
                           : CreateThread(NULL, asked[i].size, look_thread, &seen, asked[i].flags, NULL);
            if (!thread) {
                printf("%s: error %lu\n", what, GetLastError());
                continue;
            }
            WaitForSingleObject(thread, INFINITE);
            CloseHandle(thread);
            show(what, &seen);
        }
}

static void *first_fiber;

static void WINAPI look_fiber(void *seen)
{
    look(seen);
    SwitchToFiber(first_fiber);
}

static void fibers(void)
{
    static const SIZE_T sizes[][2] = {
        {0, 0}, {0x1000, 0}, {0x20000, 0}, {0x180000, 0}, {0x900000, 0}, {0, 0x10000}, {0, 0x12345}, {0, 0x40000}, {0, 0x300000}, {0x20000, 0x10000}, {0x10000, 0x10000}, {0x10000, 0x800000},
    };
    int i;
    first_fiber = ConvertThreadToFiber(NULL);
    for (i = 0; i < (int)(sizeof sizes / sizeof *sizes) + 2; i++) {
        Seen seen;
        char what[80];
        void *fiber;
        int plain = i - (int)(sizeof sizes / sizeof *sizes);
        memset(&seen, 0, sizeof seen);
        if (plain >= 0) {
            sprintf(what, "CreateFiber %x", plain ? 0x20000 : 0);
            fiber = CreateFiber(plain ? 0x20000 : 0, look_fiber, &seen);
        } else {
            sprintf(what, "CreateFiberEx %llx %llx", (U)sizes[i][0], (U)sizes[i][1]);
            fiber = CreateFiberEx(sizes[i][0], sizes[i][1], 0, look_fiber, &seen);
        }
        if (!fiber) {
            printf("%s: error %lu\n", what, GetLastError());
            continue;
        }
        SwitchToFiber(fiber);
        DeleteFiber(fiber);
        show(what, &seen);
    }
}

static HANDLE seen_it;

static DWORD WINAPI look_item(void *seen)
{
    look(seen);
    SetEvent(seen_it);
    return 0;
}

static void CALLBACK look_timer(void *seen, BOOLEAN fired)
{
    (void)fired;
    look_item(seen);
}

static void CALLBACK look_work(PTP_CALLBACK_INSTANCE instance, void *seen)
{
    (void)instance;
    look_item(seen);
}

/* The threads Windows makes for a program's callbacks. */
static void pool(void)
{
    static const char *const names[] = {"QueueUserWorkItem", "TrySubmitThreadpoolCallback", "CreateTimerQueueTimer", "CreateTimerQueueTimer in its thread", "RegisterWaitForSingleObject"};
    int i;
    seen_it = CreateEventW(NULL, FALSE, FALSE, NULL);
    for (i = 0; i < 5; i++) {
        Seen seen;
        HANDLE made = NULL, fired = CreateEventW(NULL, TRUE, TRUE, NULL);
        memset(&seen, 0, sizeof seen);
        if (i == 0)
            QueueUserWorkItem(look_item, &seen, 0);
        else if (i == 1)
            TrySubmitThreadpoolCallback(look_work, &seen, NULL);
        else if (i < 4)
            CreateTimerQueueTimer(&made, NULL, look_timer, &seen, 1, 0, i == 3 ? WT_EXECUTEINTIMERTHREAD : 0);
        else
            RegisterWaitForSingleObject(&made, fired, look_timer, &seen, INFINITE, WT_EXECUTEONLYONCE);
        if (WaitForSingleObject(seen_it, 10000) == WAIT_OBJECT_0)
            show(names[i], &seen);
        else
            printf("%s: nothing\n", names[i]);
    }
}

typedef LONG(NTAPI *RtlMake)(HANDLE, void *, BOOLEAN, ULONG, SIZE_T, SIZE_T, void *, void *, HANDLE *, void *);
typedef LONG(NTAPI *NtMake)(HANDLE *, ACCESS_MASK, void *, HANDLE, void *, void *, ULONG, SIZE_T, SIZE_T, SIZE_T, void *);

/* RtlCreateUserThread and NtCreateThreadEx: (commit, reserve). */
static void native(void)
{
    static const SIZE_T sizes[][2] = {{0, 0}, {0x10000, 0}, {0x180000, 0}, {0, 0x10000}, {0, 0x40000}, {0, 0x300000}, {0x20000, 0x10000}, {0x10000, 0x800000}};
    HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
    RtlMake rtl = (RtlMake)GetProcAddress(ntdll, "RtlCreateUserThread");
    NtMake nt = (NtMake)GetProcAddress(ntdll, "NtCreateThreadEx");
    int i, which;
    for (which = 0; which < 2; which++)
        for (i = 0; i < (int)(sizeof sizes / sizeof *sizes); i++) {
            Seen seen;
            char what[80];
            HANDLE thread = NULL;
            LONG status;
            memset(&seen, 0, sizeof seen);
            sprintf(what, "%s %llx %llx", which ? "NtCreateThreadEx" : "RtlCreateUserThread", (U)sizes[i][0], (U)sizes[i][1]);
            status = which ? nt(&thread, THREAD_ALL_ACCESS, NULL, GetCurrentProcess(), look_thread, &seen, 0, 0, sizes[i][0], sizes[i][1], NULL)
                           : rtl(GetCurrentProcess(), NULL, FALSE, 0, sizes[i][1], sizes[i][0], look_thread, &seen, &thread, NULL);
            if (status < 0) {
                printf("%s: status %lx\n", what, status);
                continue;
            }
            WaitForSingleObject(thread, INFINITE);
            CloseHandle(thread);
            show(what, &seen);
        }
}

static volatile int sink;

#pragma warning(disable : 4717)
/* One page of stack a call. */
static void __declspec(noinline) deeper(int left, U *limits, int step)
{
    volatile char page[0x1000];
    page[0] = 1;
    if (left % step == 0)
        limits[left / step] = T_BASE - T_LIMIT;
    if (left > 0)
        deeper(left - 1, limits, step);
    sink += page[0];
}

static void grow(void)
{
    U limits[9] = {0};
    int pages = (int)((T_BASE - T_DEALLOC) / 0x1000), step = pages / 12, i;
    Seen seen;
    if (step < 1)
        step = 1;
    look(&seen);
    show("before", &seen);
    deeper(8 * step, limits, step);
    for (i = 8; i >= 0; i--)
        printf("%x pages deeper: limit base-%llx\n", (8 - i) * step, limits[i]);
    look(&seen);
    show("after", &seen);
}

static void __declspec(noinline) forever(void)
{
    volatile char page[0x400];
    page[0] = 1;
    forever();
    sink += page[0];
}

static struct { DWORD code, count; U info[2], fault_sp, limit, dealloc, base, filter_sp; } caught;

static int filter(EXCEPTION_POINTERS *at)
{
    char here;
    caught.code = at->ExceptionRecord->ExceptionCode;
    caught.count = at->ExceptionRecord->NumberParameters;
    caught.info[0] = at->ExceptionRecord->ExceptionInformation[0];
    caught.info[1] = at->ExceptionRecord->ExceptionInformation[1];
#if defined(_M_IX86)
    caught.fault_sp = at->ContextRecord->Esp;
#elif defined(_M_X64)
    caught.fault_sp = at->ContextRecord->Rsp;
#else
    caught.fault_sp = at->ContextRecord->Sp;
#endif
    caught.limit = T_LIMIT;
    caught.dealloc = T_DEALLOC;
    caught.base = T_BASE;
    caught.filter_sp = (U)(ULONG_PTR)&here;
    return EXCEPTION_EXECUTE_HANDLER;
}

static void overflow(ULONG guarantee)
{
    int round, reset;
    Seen seen;
    if (guarantee) {
        ULONG size = guarantee;
        BOOL set = SetThreadStackGuarantee(&size);
        printf("guarantee %lx: %d was %lx teb %lx\n", guarantee, set, size, T_GUARANTEE);
    }
    for (round = 0; round < 2; round++) {
        __try {
            forever();
        } __except (filter(GetExceptionInformation())) {
        }
        printf("overflow: code %lx params %lu %llx at bottom+%llx sp bottom+%llx limit bottom+%llx filter sp bottom+%llx\n", caught.code, caught.count,
               caught.info[0], caught.info[1] - caught.dealloc, caught.fault_sp - caught.dealloc, caught.limit - caught.dealloc, caught.filter_sp - caught.dealloc);
        look(&seen);
        show("after", &seen);
        reset = _resetstkoflw();
        look(&seen);
        printf("_resetstkoflw %d\n", reset);
        show("reset", &seen);
    }
}

static void __declspec(noinline) frame(void)
{
    volatile char big[3000000];
    int i;
    for (i = (int)sizeof big - 1; i >= 0; i -= 0x800)
        big[i] = (char)i;
    sink += big[5];
}

static HANDLE go;
static LONG ready;

static DWORD WINAPI stay(void *unused)
{
    (void)unused;
    InterlockedIncrement(&ready);
    WaitForSingleObject(go, INFINITE);
    return 0;
}

static void usage(const char *what)
{
    PROCESS_MEMORY_COUNTERS_EX now;
    now.cb = sizeof now;
    GetProcessMemoryInfo(GetCurrentProcess(), (PROCESS_MEMORY_COUNTERS *)&now, sizeof now);
    printf("%s: commit %lluK working set %lluK\n", what, (U)now.PrivateUsage >> 10, (U)now.WorkingSetSize >> 10);
}

static void many(int count)
{
    static HANDLE made[4096];
    int i;
    DWORD error = 0;
    go = CreateEventW(NULL, TRUE, FALSE, NULL);
    usage("before");
    for (i = 0; i < count; i++) {
        made[i] = CreateThread(NULL, 0, stay, NULL, 0, NULL);
        if (!made[i]) {
            error = GetLastError();
            break;
        }
    }
    while (ready < i)
        Sleep(10);
    printf("threads %d of %d error %lu\n", i, count, error);
    usage("with them");
    SetEvent(go);
}

static int patch(const char *out, U reserve, U commit)
{
    static char self[MAX_PATH];
    FILE *file;
    BYTE *bytes;
    long size;
    IMAGE_NT_HEADERS *nt;
    GetModuleFileNameA(NULL, self, MAX_PATH);
    file = fopen(self, "rb");
    fseek(file, 0, SEEK_END);
    size = ftell(file);
    fseek(file, 0, SEEK_SET);
    bytes = malloc(size);
    fread(bytes, 1, size, file);
    fclose(file);
    nt = (IMAGE_NT_HEADERS *)(bytes + ((IMAGE_DOS_HEADER *)bytes)->e_lfanew);
    nt->OptionalHeader.SizeOfStackReserve = (SIZE_T)reserve;
    nt->OptionalHeader.SizeOfStackCommit = (SIZE_T)commit;
    file = fopen(out, "wb");
    if (!file)
        return 1;
    fwrite(bytes, 1, size, file);
    fclose(file);
    return 0;
}

static void launch(int argc, char **argv)
{
    STARTUPINFOA startup = {sizeof startup};
    PROCESS_INFORMATION made;
    char line[1024] = "";
    DWORD code = 0;
    int i;
    for (i = 2; i < argc; i++) {
        strcat(line, argv[i]);
        strcat(line, " ");
    }
    printf("== %s\n", line);
    fflush(stdout);
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    if (!CreateProcessA(NULL, line, NULL, NULL, TRUE, 0, NULL, NULL, &startup, &made)) {
        printf("CreateProcess: error %lu\n", GetLastError());
        return;
    }
    if (WaitForSingleObject(made.hProcess, 30000) != WAIT_OBJECT_0) {
        printf("still running\n");
        TerminateProcess(made.hProcess, 99);
        WaitForSingleObject(made.hProcess, INFINITE);
    }
    GetExitCodeProcess(made.hProcess, &code);
    printf("exit %lx\n", code);
}

int main(int argc, char **argv)
{
    const char *round = argc > 1 ? argv[1] : "";
    Seen seen;
    if (!strcmp(round, "patch") && argc > 4)
        return patch(argv[2], _strtoui64(argv[3], NULL, 16), _strtoui64(argv[4], NULL, 16));
    if (!strcmp(round, "launch")) {
        launch(argc, argv);
        return 0;
    }
    if (!strcmp(round, "bounds")) {
        look(&seen);
        header();
        show("first", &seen);
        printf("guarantee %lx\n", T_GUARANTEE);
    } else if (!strcmp(round, "threads")) {
        threads();
    } else if (!strcmp(round, "fibers")) {
        fibers();
    } else if (!strcmp(round, "pool")) {
        pool();
    } else if (!strcmp(round, "native")) {
        native();
    } else if (!strcmp(round, "grow")) {
        grow();
    } else if (!strcmp(round, "overflow")) {
        overflow(argc > 2 ? strtoul(argv[2], NULL, 16) : 0);
    } else if (!strcmp(round, "frame")) {
        frame();
        printf("frame done\n");
    } else if (!strcmp(round, "many")) {
        many(argc > 2 ? atoi(argv[2]) : 16);
    }
    fflush(stdout);
    return 0;
}
