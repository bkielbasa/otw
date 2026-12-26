/* ntdir2210.c: NtQueryDirectoryObject of an object directory of the
 * program's own (#2210): the MSYS2 runtime lists its processes (ps, the
 * process group a terminal's Ctrl+C signals) by the "cygpid.N" sections
 * in its directory under \BaseNamedObjects, one entry a call.
 *
 * The directory \BaseNamedObjects\otw-ntdir2210 gets an event, a mutant,
 * a semaphore, a section, a timer and a symbolic link. The entries come
 * in the order of the kernel's hash: they are printed sorted.
 *
 * cl /nologo /W3 ntdir2210.c
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef LONG NTSTATUS;
typedef struct { USHORT Length, MaximumLength; PWSTR Buffer; } USTR;
typedef struct { ULONG Length; HANDLE Root; USTR *Name; ULONG Attributes; PVOID Sd, Qos; } OATTR;
typedef struct { USTR Name, Type; } ENTRY;

typedef NTSTATUS(NTAPI *DirFn)(HANDLE *, ACCESS_MASK, OATTR *);
typedef NTSTATUS(NTAPI *QueryFn)(HANDLE, PVOID, ULONG, BOOLEAN, BOOLEAN, ULONG *, ULONG *);
typedef NTSTATUS(NTAPI *EventFn)(HANDLE *, ACCESS_MASK, OATTR *, int, BOOLEAN);
typedef NTSTATUS(NTAPI *MutantFn)(HANDLE *, ACCESS_MASK, OATTR *, BOOLEAN);
typedef NTSTATUS(NTAPI *SemaphoreFn)(HANDLE *, ACCESS_MASK, OATTR *, LONG, LONG);
typedef NTSTATUS(NTAPI *SectionFn)(HANDLE *, ACCESS_MASK, OATTR *, LARGE_INTEGER *, ULONG, ULONG, HANDLE);
typedef NTSTATUS(NTAPI *TimerFn)(HANDLE *, ACCESS_MASK, OATTR *, int);
typedef NTSTATUS(NTAPI *LinkFn)(HANDLE *, ACCESS_MASK, OATTR *, USTR *);

static QueryFn Query;
static BYTE buffer[4096];

static FARPROC fn(const char *name) { return GetProcAddress(GetModuleHandleW(L"ntdll.dll"), name); }

static OATTR *attr(HANDLE root, PCWSTR name)
{
    static OATTR a;
    static USTR u;
    u.Length = (USHORT)(wcslen(name) * 2);
    u.MaximumLength = u.Length + 2;
    u.Buffer = (PWSTR)name;
    memset(&a, 0, sizeof a);
    a.Length = sizeof a;
    a.Root = root;
    a.Name = &u;
    a.Attributes = 0x40;
    return &a;
}

static int order(const void *a, const void *b) { return strcmp((const char *)a, (const char *)b); }

/* One entry a call, to the end. */
static void singles(const char *label, HANDLE dir)
{
    char lines[32][200];
    int count = 0;
    ULONG context = 0xDEAD, i;
    BOOLEAN restart = TRUE;
    NTSTATUS s;
    for (;;) {
        ULONG ret = 0xDEADBEEF, before = context;
        memset(buffer, 0xAA, sizeof buffer);
        s = Query(dir, buffer, sizeof buffer, TRUE, restart, &context, &ret);
        if (s != 0 || count == 32) {
            printf("%s end status=0x%08lx context=%lu ret=0x%lx\n", label, s, context, ret);
            break;
        }
        ENTRY *e = (ENTRY *)buffer;
        /* Where the strings lie, the entry after it and the size. */
        BOOL zero = TRUE;
        for (i = 0; i < sizeof(ENTRY); i++)
            zero = zero && buffer[sizeof(ENTRY) + i] == 0;
        sprintf(lines[count++], "%s name=[%.*ls] %u/%u at=%+d type=[%.*ls] %u/%u at=%+d nul=%d%d zero=%d ret-over=%d step=%s",
            label, e->Name.Length / 2, e->Name.Buffer, e->Name.Length, e->Name.MaximumLength,
            (int)((BYTE *)e->Name.Buffer - buffer) - 2 * (int)sizeof(ENTRY),
            e->Type.Length / 2, e->Type.Buffer, e->Type.Length, e->Type.MaximumLength,
            (int)((BYTE *)e->Type.Buffer - (BYTE *)e->Name.Buffer) - (int)e->Name.MaximumLength,
            e->Name.Buffer[e->Name.Length / 2] == 0, e->Type.Buffer[e->Type.Length / 2] == 0, zero,
            (int)ret - (int)(2 * sizeof(ENTRY) + e->Name.MaximumLength + e->Type.MaximumLength),
            restart ? (context == 1 ? "first" : "?") : (context == before + 1 ? "one" : "?"));
        /* (Which entry is first is the hash's: leave the step out of it.) */
        char *step = strstr(lines[count - 1], " step=");
        if (strstr(step, "?")) printf("%s odd step %s\n", label, step);
        *step = 0;
        restart = FALSE;
    }
    qsort(lines, count, sizeof lines[0], order);
    for (i = 0; i < (ULONG)count; i++) printf("%s\n", lines[i]);
}

static void many(const char *label, HANDLE dir, ULONG length, BOOLEAN single)
{
    ULONG context = 0, ret = 0xDEADBEEF, n = 0;
    memset(buffer, 0xAA, sizeof buffer);
    NTSTATUS s = Query(dir, buffer, length, single, TRUE, &context, &ret);
    if (s == 0 || s == 0x105)
        while (((ENTRY *)buffer)[n].Name.Length) n++;
    printf("%s single=%d status=0x%08lx entries=%lu context=%lu ret=%s first=0x%02x\n", label, single, s, n, context,
        ret == 0xDEADBEEF ? "untouched" : ret == 0 ? "0" : ret > length ? "over" : ret == length ? "all" : "some", s ? buffer[0] : 0);
}

int main(void)
{
    HANDLE dir = NULL, empty = NULL, h[8] = {0}, narrow = NULL;
    LARGE_INTEGER size;
    USTR target;
    setvbuf(stdout, NULL, _IONBF, 0);
    Query = (QueryFn)fn("NtQueryDirectoryObject");
    printf("create 0x%08lx\n", ((DirFn)fn("NtCreateDirectoryObject"))(&dir, 0xF000F, attr(NULL, L"\\BaseNamedObjects\\otw-ntdir2210")));
    printf("empty 0x%08lx\n", ((DirFn)fn("NtCreateDirectoryObject"))(&empty, 0xF000F, attr(NULL, L"\\BaseNamedObjects\\otw-ntdir2210e")));
    singles("none", empty);
    many("none", empty, sizeof buffer, FALSE);
    size.QuadPart = 4096;
    printf("event 0x%08lx\n", ((EventFn)fn("NtCreateEvent"))(&h[0], 0x1F0003, attr(dir, L"An.Event"), 0, 0));
    printf("mutant 0x%08lx\n", ((MutantFn)fn("NtCreateMutant"))(&h[1], 0x1F0001, attr(dir, L"tty_list.mutex"), 0));
    printf("semaphore 0x%08lx\n", ((SemaphoreFn)fn("NtCreateSemaphore"))(&h[2], 0x1F0003, attr(dir, L"sem"), 0, 1));
    printf("section 0x%08lx\n", ((SectionFn)fn("NtCreateSection"))(&h[3], 0xF001F, attr(dir, L"cygpid.7"), &size, PAGE_READWRITE, SEC_COMMIT, NULL));
    printf("timer 0x%08lx\n", ((TimerFn)fn("NtCreateTimer"))(&h[4], 0x1F0003, attr(dir, L"a timer"), 0));
    target.Buffer = L"cygpid.7";
    target.Length = 16;
    target.MaximumLength = 18;
    printf("link 0x%08lx\n", ((LinkFn)fn("NtCreateSymbolicLinkObject"))(&h[5], 0xF0001, attr(dir, L"winpid.44"), &target));
    printf("inner 0x%08lx\n", ((DirFn)fn("NtCreateDirectoryObject"))(&h[6], 0xF000F, attr(dir, L"inner")));
    printf("inner event 0x%08lx\n", ((EventFn)fn("NtCreateEvent"))(&h[7], 0x1F0003, attr(h[6], L"below"), 0, 0));
    singles("own", dir);
    many("own", dir, sizeof buffer, FALSE);
    many("own", dir, 0, FALSE);
    many("own", dir, 0, TRUE);
    many("own", dir, sizeof(ENTRY), TRUE);
    many("own", dir, 2 * sizeof(ENTRY), TRUE);
    many("own", dir, 2 * sizeof(ENTRY), FALSE);
    many("own", dir, 2 * sizeof(ENTRY) + 200, TRUE);
    many("event", h[0], sizeof buffer, TRUE);
    many("closed", (HANDLE)(ULONG_PTR)0x7FF8, sizeof buffer, TRUE);
    many("null", NULL, sizeof buffer, TRUE);
    {
        ULONG context = 0;
        printf("noret 0x%08lx context=%lu\n", Query(dir, buffer, sizeof buffer, TRUE, TRUE, &context, NULL), context);
        context = 3;
        printf("from 3 0x%08lx context=%lu\n", Query(dir, buffer, sizeof buffer, TRUE, FALSE, &context, NULL), context);
        context = 7;
        printf("from 7 0x%08lx context=%lu\n", Query(dir, buffer, sizeof buffer, TRUE, FALSE, &context, NULL), context);
        context = 100;
        printf("from 100 0x%08lx context=%lu\n", Query(dir, buffer, sizeof buffer, TRUE, FALSE, &context, NULL), context);
    }
    printf("open 0x%08lx\n", ((DirFn)fn("NtOpenDirectoryObject"))(&narrow, 1, attr(NULL, L"\\BaseNamedObjects\\otw-ntdir2210")));
    many("query-only", narrow, sizeof buffer, FALSE);
    printf("open 0x%08lx\n", ((DirFn)fn("NtOpenDirectoryObject"))(&narrow, 2, attr(NULL, L"\\BaseNamedObjects\\otw-ntdir2210")));
    many("traverse-only", narrow, sizeof buffer, FALSE);
    printf("open none 0x%08lx\n", ((DirFn)fn("NtOpenDirectoryObject"))(&narrow, 1, attr(NULL, L"\\BaseNamedObjects\\otw-ntdir2210x")));
    printf("open event 0x%08lx\n", ((DirFn)fn("NtOpenDirectoryObject"))(&narrow, 1, attr(dir, L"An.Event")));
    CloseHandle(h[0]);
    singles("closed-event", dir);
    printf("done\n");
    return 0;
}
