/* msys1894.c: native calls the MSYS2 runtime (Git for Windows' bash,
 * #1894) makes that OTW did not answer as Windows does.
 *
 *   msys1894 link   NtOpenSymbolicLinkObject on device objects, links and
 *                   names that do not exist (the runtime asks it of a
 *                   device's native name, e.g. \Device\Null for /dev/null,
 *                   to learn whether the device exists), with
 *                   SYMBOLIC_LINK_QUERY and with no access; a link's target
 *                   (NtQuerySymbolicLinkObject).
 *   msys1894 timer  NtCreateTimer, NtSetTimer, NtQueryTimer, NtCancelTimer
 *                   (the runtime's sleep, select and signal timers): the
 *                   statuses, TIMER_BASIC_INFORMATION before, while and
 *                   after a timer runs, previous states, lengths and bad
 *                   classes. Times are printed as buckets (the remaining
 *                   time's sign and whether it is within the due time),
 *                   never raw, so that two runs print the same.
 *
 * cl /nologo /W3 /MT msys1894.c
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <string.h>

typedef LONG NTSTATUS;
typedef struct { USHORT Length, MaximumLength; PWSTR Buffer; } USTR;
typedef struct {
    ULONG Length;
    HANDLE RootDirectory;
    USTR *ObjectName;
    ULONG Attributes;
    PVOID SecurityDescriptor;
    PVOID SecurityQualityOfService;
} OATTR;
typedef struct { LARGE_INTEGER RemainingTime; BOOLEAN TimerState; } TBI;

typedef NTSTATUS(NTAPI *OpenLinkFn)(HANDLE *, ACCESS_MASK, OATTR *);
typedef NTSTATUS(NTAPI *QueryLinkFn)(HANDLE, USTR *, ULONG *);
typedef NTSTATUS(NTAPI *CreateTimerFn)(HANDLE *, ACCESS_MASK, OATTR *, int);
typedef NTSTATUS(NTAPI *SetTimerFn)(HANDLE, LARGE_INTEGER *, PVOID, PVOID, BOOLEAN, LONG, BOOLEAN *);
typedef NTSTATUS(NTAPI *QueryTimerFn)(HANDLE, int, PVOID, ULONG, ULONG *);
typedef NTSTATUS(NTAPI *CancelTimerFn)(HANDLE, BOOLEAN *);
typedef NTSTATUS(NTAPI *CloseFn)(HANDLE);
typedef NTSTATUS(NTAPI *WaitFn)(HANDLE, BOOLEAN, LARGE_INTEGER *);

static OpenLinkFn OpenLink;
static QueryLinkFn QueryLink;
static CreateTimerFn CreateTimer;
static SetTimerFn SetTimer_;
static QueryTimerFn QueryTimer;
static CancelTimerFn CancelTimer;
static CloseFn Close;
static WaitFn Wait;

static void attr(OATTR *a, USTR *u, PCWSTR name)
{
    u->Length = (USHORT)(wcslen(name) * 2);
    u->MaximumLength = u->Length + 2;
    u->Buffer = (PWSTR)name;
    memset(a, 0, sizeof *a);
    a->Length = sizeof *a;
    a->ObjectName = u;
    a->Attributes = 0x40; /* OBJ_CASE_INSENSITIVE */
}

static void link_round(void)
{
    static PCWSTR names[] = {
        L"\\Device\\Null", L"\\device\\null", L"\\Device\\NamedPipe", L"\\Device\\ConDrv", L"\\Device\\Beep",
        L"\\Device\\Serial0", L"\\Device\\NoSuchDevice1894", L"\\Device", L"\\Device\\Null\\x",
        L"\\Device\\NoSuchDevice1894\\x", L"\\GLOBAL??\\NUL", L"\\??\\NUL", L"\\GLOBAL??\\C:",
        L"\\GLOBAL??\\NoSuchLink1894", L"\\NoSuchDirectory1894\\x", L"\\SystemRoot",
    };
    ACCESS_MASK accesses[] = { 1, 0 };
    for (int i = 0; i < (int)(sizeof names / sizeof names[0]); i++) {
        for (int j = 0; j < 2; j++) {
            OATTR a;
            USTR u;
            HANDLE h = (HANDLE)(ULONG_PTR)0x1234;
            attr(&a, &u, names[i]);
            NTSTATUS s = OpenLink(&h, accesses[j], &a);
            printf("link %ls access %lu: status 0x%08lx handle %s", names[i], accesses[j], (unsigned long)s,
                h == (HANDLE)(ULONG_PTR)0x1234 ? "untouched" : h == NULL ? "NULL" : "set");
            if (s == 0) {
                WCHAR buffer[260];
                USTR target = { 0, sizeof buffer, buffer };
                ULONG returned = 0xFFFF;
                NTSTATUS q = QueryLink(h, &target, &returned);
                printf(" query 0x%08lx", (unsigned long)q);
                /* A drive's target names a volume that differs per
                 * machine: only its start. */
                if (q == 0 && wcsncmp(buffer, L"\\Device\\HarddiskVolume", 22) == 0)
                    printf(" target \\Device\\HarddiskVolume...");
                else if (q == 0)
                    printf(" target %.*ls length %u returned %lu", target.Length / 2, buffer, target.Length, returned);
                Close(h);
            }
            printf("\n");
        }
    }
}

static const char *bucket(LONGLONG remaining, LONGLONG due)
{
    if (remaining < 0)
        return remaining > -due ? "negative, within the due time" : "negative, beyond the due time";
    if (remaining == 0)
        return "zero";
    return remaining <= due ? "positive, within the due time" : "positive, beyond the due time";
}

static void query(const char *when, HANDLE h, LONGLONG due)
{
    TBI info;
    ULONG returned = 0xFFFF;
    memset(&info, 0xCC, sizeof info);
    NTSTATUS s = QueryTimer(h, 0, &info, sizeof info, &returned);
    printf("query %s: status 0x%08lx returned %lu state %d remaining %s\n", when, (unsigned long)s, returned,
        (int)info.TimerState, s == 0 ? bucket(info.RemainingTime.QuadPart, due) : "-");
}

static void timer_round(void)
{
    const LONGLONG due = 2000000; /* 200 ms in 100 ns units */
    printf("sizeof TIMER_BASIC_INFORMATION %u\n", (unsigned)sizeof(TBI));
    for (int type = 0; type < 3; type++) {
        HANDLE h = NULL;
        NTSTATUS s = CreateTimer(&h, 0x1F0003, NULL, type);
        printf("create type %d: status 0x%08lx handle %s\n", type, (unsigned long)s, h ? "set" : "NULL");
        if (s != 0)
            continue;
        query("before set", h, due);
        BOOLEAN previous = 0x55;
        s = CancelTimer(h, &previous);
        printf("cancel unset: status 0x%08lx previous %d\n", (unsigned long)s, (int)previous);
        LARGE_INTEGER when;
        when.QuadPart = -due;
        previous = 0x55;
        s = SetTimer_(h, &when, NULL, NULL, FALSE, 0, &previous);
        printf("set relative: status 0x%08lx previous %d\n", (unsigned long)s, (int)previous);
        query("while running", h, due);
        LARGE_INTEGER no_wait;
        no_wait.QuadPart = 0;
        printf("wait at once: 0x%08lx\n", (unsigned long)Wait(h, FALSE, &no_wait));
        printf("wait: 0x%08lx\n", (unsigned long)Wait(h, FALSE, NULL));
        query("after it fired and was waited on", h, due);
        previous = 0x55;
        s = SetTimer_(h, &when, NULL, NULL, FALSE, 0, &previous);
        printf("set again: status 0x%08lx previous %d\n", (unsigned long)s, (int)previous);
        query("set again", h, due);
        previous = 0x55;
        s = CancelTimer(h, &previous);
        printf("cancel running: status 0x%08lx previous %d\n", (unsigned long)s, (int)previous);
        query("after cancel", h, due);
        printf("wait after cancel (50 ms): 0x%08lx\n", (unsigned long)(when.QuadPart = -500000, Wait(h, FALSE, &when)));
        /* Fired, not waited on, then cancelled. */
        when.QuadPart = -100000;
        SetTimer_(h, &when, NULL, NULL, FALSE, 0, NULL);
        Sleep(100);
        query("fired, not waited on", h, due);
        previous = 0x55;
        s = CancelTimer(h, &previous);
        printf("cancel fired: status 0x%08lx previous %d\n", (unsigned long)s, (int)previous);
        query("fired then cancelled", h, due);
        no_wait.QuadPart = 0;
        printf("wait fired then cancelled: 0x%08lx\n", (unsigned long)Wait(h, FALSE, &no_wait));
        s = CancelTimer(h, NULL);
        printf("cancel with no out: status 0x%08lx\n", (unsigned long)s);
        /* An absolute due time already past. */
        FILETIME now;
        GetSystemTimeAsFileTime(&now);
        when.LowPart = now.dwLowDateTime;
        when.HighPart = (LONG)now.dwHighDateTime;
        when.QuadPart -= 10000000;
        s = SetTimer_(h, &when, NULL, NULL, FALSE, 0, NULL);
        printf("set absolute past: status 0x%08lx\n", (unsigned long)s);
        no_wait.QuadPart = 0;
        printf("wait absolute past: 0x%08lx\n", (unsigned long)Wait(h, FALSE, &no_wait));
        /* A periodic timer: 50 ms, waited twice. */
        when.QuadPart = -500000;
        s = SetTimer_(h, &when, NULL, NULL, FALSE, 50, NULL);
        printf("set periodic: status 0x%08lx\n", (unsigned long)s);
        printf("periodic wait 1: 0x%08lx\n", (unsigned long)Wait(h, FALSE, NULL));
        printf("periodic wait 2: 0x%08lx\n", (unsigned long)Wait(h, FALSE, NULL));
        CancelTimer(h, NULL);
        /* Lengths and classes. */
        TBI info;
        ULONG returned = 0xFFFF;
        s = QueryTimer(h, 0, &info, sizeof info - 1, &returned);
        printf("query short: status 0x%08lx returned %lu\n", (unsigned long)s, returned);
        returned = 0xFFFF;
        s = QueryTimer(h, 0, &info, sizeof info + 8, &returned);
        printf("query long: status 0x%08lx returned %lu\n", (unsigned long)s, returned);
        returned = 0xFFFF;
        s = QueryTimer(h, 1, &info, sizeof info, &returned);
        printf("query class 1: status 0x%08lx returned %lu\n", (unsigned long)s, returned);
        s = QueryTimer(h, 0, &info, sizeof info, NULL);
        printf("query no length out: status 0x%08lx\n", (unsigned long)s);
        Close(h);
    }
    HANDLE event = CreateEventW(NULL, TRUE, FALSE, NULL);
    LARGE_INTEGER when;
    when.QuadPart = -10000;
    printf("set on an event: 0x%08lx\n", (unsigned long)SetTimer_(event, &when, NULL, NULL, FALSE, 0, NULL));
    printf("cancel on an event: 0x%08lx\n", (unsigned long)CancelTimer(event, NULL));
    TBI info;
    ULONG returned = 0xFFFF;
    printf("query on an event: 0x%08lx\n", (unsigned long)QueryTimer(event, 0, &info, sizeof info, &returned));
    printf("set on a bad handle: 0x%08lx\n", (unsigned long)SetTimer_((HANDLE)(ULONG_PTR)0x123458, &when, NULL, NULL, FALSE, 0, NULL));
    CloseHandle(event);
}

int main(int argc, char **argv)
{
    HMODULE nt = GetModuleHandleW(L"ntdll.dll");
    OpenLink = (OpenLinkFn)GetProcAddress(nt, "NtOpenSymbolicLinkObject");
    QueryLink = (QueryLinkFn)GetProcAddress(nt, "NtQuerySymbolicLinkObject");
    CreateTimer = (CreateTimerFn)GetProcAddress(nt, "NtCreateTimer");
    SetTimer_ = (SetTimerFn)GetProcAddress(nt, "NtSetTimer");
    QueryTimer = (QueryTimerFn)GetProcAddress(nt, "NtQueryTimer");
    CancelTimer = (CancelTimerFn)GetProcAddress(nt, "NtCancelTimer");
    Close = (CloseFn)GetProcAddress(nt, "NtClose");
    Wait = (WaitFn)GetProcAddress(nt, "NtWaitForSingleObject");
    const char *round = argc > 1 ? argv[1] : "";
    printf("== %s (%d-bit)\n", round, (int)(sizeof(void *) * 8));
    if (strcmp(round, "link") == 0)
        link_round();
    else if (strcmp(round, "timer") == 0)
        timer_round();
    else
        printf("rounds: link timer\n");
    return 0;
}
