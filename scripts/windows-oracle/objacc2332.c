/* objacc2332.c: the access OpenEvent, OpenMutex, OpenSemaphore and
 * OpenWaitableTimer grant and what the calls on such a handle need of it
 * (#2332): the MSYS2 runtime opens its events with SYNCHRONIZE alone and
 * expects NtQueryEvent to be refused.
 *
 * For each kind an object is made by name, opened with each access of a
 * list (and duplicated with it, from the maker's handle and from one
 * opened with SYNCHRONIZE alone), and each handle is asked: its granted
 * access (NtQueryObject), a wait of 0 ms, and the kind's calls. The
 * object is put back as it was after every handle (the event set, the
 * mutex free, the semaphore at 1 of 2, the timer not set).
 *
 * cl /nologo /W3 objacc2332.c
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <string.h>

typedef LONG NTSTATUS;
typedef struct { ULONG Attributes; ACCESS_MASK Granted; ULONG Handles, Pointers; ULONG Reserved[10]; } BASIC;
typedef struct { USHORT Length, MaximumLength; PWSTR Buffer; } USTR;
typedef struct { ULONG Length; HANDLE Root; USTR *Name; ULONG Attributes; PVOID Sd, Qos; } OATTR;
typedef NTSTATUS(NTAPI *QueryObjectFn)(HANDLE, int, PVOID, ULONG, ULONG *);
typedef NTSTATUS(NTAPI *QueryFn)(HANDLE, int, PVOID, ULONG, ULONG *);
typedef NTSTATUS(NTAPI *OpenFn)(HANDLE *, ACCESS_MASK, OATTR *);

static FARPROC fn(const char *name) { return GetProcAddress(GetModuleHandleW(L"ntdll.dll"), name); }

enum { EVENT, MUTEX, SEMAPHORE, TIMER, KINDS };
static const char *const KIND[KINDS] = {"event", "mutex", "semaphore", "timer"};
static const char *const NAME[KINDS] = {"otw-objacc2332-event", "otw-objacc2332-mutex", "otw-objacc2332-semaphore", "otw-objacc2332-timer"};
static HANDLE maker[KINDS];

static const DWORD ACCESSES[] = {
    0, 1, 2, 3, SYNCHRONIZE, SYNCHRONIZE | 1, SYNCHRONIZE | 2, READ_CONTROL, DELETE, WRITE_DAC, WRITE_OWNER,
    0x1F0003, 0x1F0001, 0x100, 0x1F0FFF, 0xFFFF,
    GENERIC_READ, GENERIC_WRITE, GENERIC_EXECUTE, GENERIC_ALL, MAXIMUM_ALLOWED, MAXIMUM_ALLOWED | SYNCHRONIZE, MAXIMUM_ALLOWED | 2,
    ACCESS_SYSTEM_SECURITY,
};
#define N_ACCESSES (sizeof ACCESSES / sizeof ACCESSES[0])

static const char *res(BOOL ok)
{
    static char text[4][24];
    static int next;
    char *t = text[next++ & 3];
    if (ok) return "ok";
    sprintf(t, "err %lu", GetLastError());
    return t;
}

static const char *wait_res(HANDLE h)
{
    static char text[24];
    DWORD got;
    SetLastError(0xdead);
    got = WaitForSingleObject(h, 0);
    if (got == WAIT_FAILED) sprintf(text, "err %lu", GetLastError());
    else sprintf(text, "%lu", got);
    return text;
}

static HANDLE open_kind(int kind, DWORD access)
{
    switch (kind) {
    case EVENT: return OpenEventA(access, FALSE, NAME[kind]);
    case MUTEX: return OpenMutexA(access, FALSE, NAME[kind]);
    case SEMAPHORE: return OpenSemaphoreA(access, FALSE, NAME[kind]);
    default: return OpenWaitableTimerA(access, FALSE, NAME[kind]);
    }
}

/* The object as it was. */
static void restore(int kind)
{
    LONG before;
    switch (kind) {
    case EVENT: SetEvent(maker[kind]); break;
    case MUTEX: while (ReleaseMutex(maker[kind])) {} break;
    case SEMAPHORE:
        while (WaitForSingleObject(maker[kind], 0) == 0) {}
        ReleaseSemaphore(maker[kind], 1, &before);
        break;
    default: CancelWaitableTimer(maker[kind]); break;
    }
}

/* What `h` (to an object of `kind`) may do. */
static void ask(const char *label, int kind, DWORD access, HANDLE h)
{
    BASIC basic;
    ULONG len = 0;
    NTSTATUS s;
    BYTE info[64];
    memset(&basic, 0, sizeof basic);
    s = ((QueryObjectFn)fn("NtQueryObject"))(h, 0, &basic, sizeof basic, &len);
    printf("%s %s 0x%08lx: granted=", label, KIND[kind], access);
    if (s) printf("(0x%08lx)", (unsigned long)s);
    else printf("0x%06lx", basic.Granted);
    printf(" wait=%s", wait_res(h));
    switch (kind) {
    case EVENT:
        SetLastError(0xdead);
        printf(" set=%s", res(SetEvent(h)));
        SetLastError(0xdead);
        printf(" reset=%s", res(ResetEvent(h)));
        SetLastError(0xdead);
        printf(" pulse=%s", res(PulseEvent(h)));
        printf(" query=0x%08lx", (unsigned long)((QueryFn)fn("NtQueryEvent"))(h, 0, info, 8, &len));
        break;
    case MUTEX:
        SetLastError(0xdead);
        printf(" release=%s", res(ReleaseMutex(h)));
        printf(" query=0x%08lx", (unsigned long)((QueryFn)fn("NtQueryMutant"))(h, 0, info, 8, &len));
        break;
    case SEMAPHORE:
        SetLastError(0xdead);
        printf(" release=%s", res(ReleaseSemaphore(h, 1, NULL)));
        printf(" query=0x%08lx", (unsigned long)((QueryFn)fn("NtQuerySemaphore"))(h, 0, info, 8, &len));
        break;
    default: {
        LARGE_INTEGER due;
        due.QuadPart = -36000000000LL;
        SetLastError(0xdead);
        printf(" set=%s", res(SetWaitableTimer(h, &due, 0, NULL, NULL, FALSE)));
        SetLastError(0xdead);
        printf(" cancel=%s", res(CancelWaitableTimer(h)));
        printf(" query=0x%08lx", (unsigned long)((QueryFn)fn("NtQueryTimer"))(h, 0, info, 16, &len));
        break;
    }
    }
    printf("\n");
    restore(kind);
}

static OATTR *attr(const char *name)
{
    static OATTR a;
    static USTR u;
    static WCHAR wide[128];
    DWORD session = 0;
    char native[128];
    ProcessIdToSessionId(GetCurrentProcessId(), &session);
    sprintf(native, "\\Sessions\\%lu\\BaseNamedObjects\\%s", session, name);
    MultiByteToWideChar(CP_ACP, 0, native, -1, wide, 128);
    u.Length = (USHORT)(wcslen(wide) * 2);
    u.MaximumLength = u.Length + 2;
    u.Buffer = wide;
    memset(&a, 0, sizeof a);
    a.Length = sizeof a;
    a.Name = &u;
    a.Attributes = 0x40;
    return &a;
}

int main(void)
{
    int kind;
    size_t i;
    static const char *const NT_OPEN[KINDS] = {"NtOpenEvent", "NtOpenMutant", "NtOpenSemaphore", "NtOpenTimer"};
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("arch %d\n", (int)(sizeof(void *) * 8));
    maker[EVENT] = CreateEventA(NULL, TRUE, TRUE, NAME[EVENT]);
    maker[MUTEX] = CreateMutexA(NULL, FALSE, NAME[MUTEX]);
    maker[SEMAPHORE] = CreateSemaphoreA(NULL, 1, 2, NAME[SEMAPHORE]);
    maker[TIMER] = CreateWaitableTimerA(NULL, TRUE, NAME[TIMER]);
    for (kind = 0; kind < KINDS; kind++) {
        HANDLE narrow, again, h;
        ask("made", kind, 0, maker[kind]);
        /* Made again by its name: the one that is there, opened. */
        switch (kind) {
        case EVENT: again = CreateEventA(NULL, TRUE, TRUE, NAME[kind]); break;
        case MUTEX: again = CreateMutexA(NULL, FALSE, NAME[kind]); break;
        case SEMAPHORE: again = CreateSemaphoreA(NULL, 1, 2, NAME[kind]); break;
        default: again = CreateWaitableTimerA(NULL, TRUE, NAME[kind]); break;
        }
        ask("made-again", kind, GetLastError(), again);
        CloseHandle(again);
        for (i = 0; i < N_ACCESSES; i++) {
            SetLastError(0xdead);
            h = open_kind(kind, ACCESSES[i]);
            if (!h) {
                printf("open %s 0x%08lx: err %lu\n", KIND[kind], ACCESSES[i], GetLastError());
                continue;
            }
            ask("open", kind, ACCESSES[i], h);
            CloseHandle(h);
        }
        for (i = 0; i < N_ACCESSES; i++) {
            NTSTATUS s;
            h = NULL;
            s = ((OpenFn)fn(NT_OPEN[kind]))(&h, ACCESSES[i], attr(NAME[kind]));
            if (s) {
                printf("ntopen %s 0x%08lx: status 0x%08lx\n", KIND[kind], ACCESSES[i], (unsigned long)s);
                continue;
            }
            ask("ntopen", kind, ACCESSES[i], h);
            CloseHandle(h);
        }
        for (i = 0; i < N_ACCESSES; i++) {
            SetLastError(0xdead);
            if (!DuplicateHandle(GetCurrentProcess(), maker[kind], GetCurrentProcess(), &h, ACCESSES[i], FALSE, 0)) {
                printf("dup %s 0x%08lx: err %lu\n", KIND[kind], ACCESSES[i], GetLastError());
                continue;
            }
            ask("dup", kind, ACCESSES[i], h);
            CloseHandle(h);
        }
        /* From a handle that may only wait. */
        narrow = open_kind(kind, SYNCHRONIZE);
        for (i = 0; i < N_ACCESSES; i++) {
            SetLastError(0xdead);
            if (!DuplicateHandle(GetCurrentProcess(), narrow, GetCurrentProcess(), &h, ACCESSES[i], FALSE, 0)) {
                printf("dup-narrow %s 0x%08lx: err %lu\n", KIND[kind], ACCESSES[i], GetLastError());
                continue;
            }
            ask("dup-narrow", kind, ACCESSES[i], h);
            CloseHandle(h);
        }
        SetLastError(0xdead);
        if (DuplicateHandle(GetCurrentProcess(), narrow, GetCurrentProcess(), &h, 0, FALSE, DUPLICATE_SAME_ACCESS)) {
            ask("dup-narrow-same", kind, 0, h);
            CloseHandle(h);
        } else {
            printf("dup-narrow-same %s: err %lu\n", KIND[kind], GetLastError());
        }
        CloseHandle(narrow);
    }
    /* A name that is not there, and one of another kind. */
    {
        HANDLE h;
        SetLastError(0xdead);
        h = OpenEventA(SYNCHRONIZE, FALSE, "otw-objacc2332-none");
        printf("open event missing: %s\n", res(h != NULL));
        SetLastError(0xdead);
        h = OpenEventA(SYNCHRONIZE, FALSE, NAME[MUTEX]);
        printf("open event a mutex: %s\n", res(h != NULL));
        SetLastError(0xdead);
        h = OpenMutexA(SYNCHRONIZE, FALSE, NAME[EVENT]);
        printf("open mutex an event: %s\n", res(h != NULL));
        SetLastError(0xdead);
        h = OpenSemaphoreA(SYNCHRONIZE, FALSE, NAME[TIMER]);
        printf("open semaphore a timer: %s\n", res(h != NULL));
        SetLastError(0xdead);
        h = OpenWaitableTimerA(SYNCHRONIZE, FALSE, NAME[SEMAPHORE]);
        printf("open timer a semaphore: %s\n", res(h != NULL));
        SetLastError(0xdead);
        h = OpenEventA(SYNCHRONIZE, FALSE, NULL);
        printf("open event no name: %s\n", res(h != NULL));
        SetLastError(0xdead);
        h = OpenEventA(SYNCHRONIZE, FALSE, "");
        printf("open event empty name: %s\n", res(h != NULL));
    }
    printf("done\n");
    return 0;
}
