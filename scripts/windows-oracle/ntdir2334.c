/* ntdir2334.c: NtOpenDirectoryObject, and how long an object directory
 * and a symbolic link object last (#2334): the MSYS2 runtime names each
 * of its processes by a link "winpid.N" in its directory under
 * \BaseNamedObjects and expects it gone with the process.
 *
 * In \BaseNamedObjects\otw-ntdir2334: directories opened by path, by a
 * root handle, in another case, with each access; names that are not
 * there or are no directory; the system's own directories; a directory
 * made twice; an empty directory in the listing; a link and a directory
 * after their handles close (one of two, both, a duplicate, with an
 * object left inside); a link made by a child process, while it runs
 * and after it ended.
 *
 * cl /nologo /W3 ntdir2334.c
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
typedef struct { ULONG Attributes; ACCESS_MASK Granted; ULONG Handles, Pointers; ULONG Reserved[10]; } BASIC;

typedef NTSTATUS(NTAPI *DirFn)(HANDLE *, ACCESS_MASK, OATTR *);
typedef NTSTATUS(NTAPI *QueryFn)(HANDLE, PVOID, ULONG, BOOLEAN, BOOLEAN, ULONG *, ULONG *);
typedef NTSTATUS(NTAPI *EventFn)(HANDLE *, ACCESS_MASK, OATTR *, int, BOOLEAN);
typedef NTSTATUS(NTAPI *LinkFn)(HANDLE *, ACCESS_MASK, OATTR *, USTR *);
typedef NTSTATUS(NTAPI *QueryLinkFn)(HANDLE, USTR *, ULONG *);
typedef NTSTATUS(NTAPI *QueryObjectFn)(HANDLE, int, PVOID, ULONG, ULONG *);
typedef NTSTATUS(NTAPI *CloseFn)(HANDLE);

#define BASE L"\\BaseNamedObjects\\otw-ntdir2334"

static FARPROC fn(const char *name) { return GetProcAddress(GetModuleHandleW(L"ntdll.dll"), name); }

static OATTR *attr_flags(HANDLE root, PCWSTR name, ULONG flags)
{
    static OATTR a;
    static USTR u;
    memset(&a, 0, sizeof a);
    a.Length = sizeof a;
    a.Root = root;
    if (name) {
        u.Length = (USHORT)(wcslen(name) * 2);
        u.MaximumLength = u.Length + 2;
        u.Buffer = (PWSTR)name;
        a.Name = &u;
    }
    a.Attributes = flags;
    return &a;
}

/* (OBJ_CASE_INSENSITIVE, as the runtime asks.) */
static OATTR *attr(HANDLE root, PCWSTR name) { return attr_flags(root, name, 0x40); }

static NTSTATUS make_dir(HANDLE *h, OATTR *a) { *h = NULL; return ((DirFn)fn("NtCreateDirectoryObject"))(h, 0xF000F, a); }
static NTSTATUS open_dir(HANDLE *h, ACCESS_MASK access, OATTR *a) { *h = NULL; return ((DirFn)fn("NtOpenDirectoryObject"))(h, access, a); }
static NTSTATUS make_event(HANDLE *h, OATTR *a) { *h = NULL; return ((EventFn)fn("NtCreateEvent"))(h, 0x1F0003, a, 0, 0); }
static NTSTATUS open_event(HANDLE *h, OATTR *a) { *h = NULL; return ((DirFn)fn("NtOpenEvent"))(h, 0x1F0003, a); }
static NTSTATUS open_link(HANDLE *h, OATTR *a) { *h = NULL; return ((DirFn)fn("NtOpenSymbolicLinkObject"))(h, 1, a); }
static void shut(HANDLE h) { if (h) ((CloseFn)fn("NtClose"))(h); }

static NTSTATUS make_link(HANDLE *h, OATTR *a, PCWSTR to)
{
    USTR target;
    target.Buffer = (PWSTR)to;
    target.Length = (USHORT)(wcslen(to) * 2);
    target.MaximumLength = target.Length + 2;
    *h = NULL;
    return ((LinkFn)fn("NtCreateSymbolicLinkObject"))(h, 0xF0001, a, &target);
}

/* An open's status and, opened, what the handle was granted. */
static void opened(const char *label, ACCESS_MASK access, OATTR *a)
{
    HANDLE h;
    NTSTATUS s = open_dir(&h, access, a);
    printf("%s status=0x%08lx", label, (unsigned long)s);
    if (s == 0) {
        BASIC basic;
        ULONG len = 0;
        memset(&basic, 0, sizeof basic);
        ((QueryObjectFn)fn("NtQueryObject"))(h, 0, &basic, sizeof basic, &len);
        printf(" granted=0x%05lx", basic.Granted);
        shut(h);
    }
    printf("\n");
}

static int order(const void *a, const void *b) { return strcmp((const char *)a, (const char *)b); }

/* What a directory holds: "name:Type" sorted. */
static void list(const char *label, HANDLE dir)
{
    static BYTE buffer[8192];
    char lines[32][96];
    ULONG context = 0, ret = 0, i, count = 0;
    NTSTATUS s = ((QueryFn)fn("NtQueryDirectoryObject"))(dir, buffer, sizeof buffer, FALSE, TRUE, &context, &ret);
    printf("%s list status=0x%08lx:", label, (unsigned long)s);
    if (s == 0) {
        ENTRY *e = (ENTRY *)buffer;
        for (; e->Name.Length && count < 32; e++) sprintf(lines[count++], "%.*ls:%.*ls", e->Name.Length / 2, e->Name.Buffer, e->Type.Length / 2, e->Type.Buffer);
        qsort(lines, count, sizeof lines[0], order);
        for (i = 0; i < count; i++) printf(" %s", lines[i]);
    }
    printf("\n");
}

static int child(void)
{
    /* Makes its link, says so, and ends when told. */
    HANDLE link, made = OpenEventW(EVENT_MODIFY_STATE, FALSE, L"otw-ntdir2334-made"), end = OpenEventW(SYNCHRONIZE, FALSE, L"otw-ntdir2334-end");
    NTSTATUS s = make_link(&link, attr(NULL, BASE L"\\child.link"), L"target");
    SetEvent(made);
    WaitForSingleObject(end, 20000);
    return (int)s;
}

int main(int argc, char **argv)
{
    HANDLE dir, h, h2, inner, event, link;
    NTSTATUS s;
    DWORD session = 0;
    WCHAR path[128];
    setvbuf(stdout, NULL, _IONBF, 0);
    if (argc > 1 && !strcmp(argv[1], "child")) return child();
    printf("arch %d\n", (int)(sizeof(void *) * 8));
    ProcessIdToSessionId(GetCurrentProcessId(), &session);
    printf("create 0x%08lx\n", (unsigned long)make_dir(&dir, attr(NULL, BASE)));

    /* Made twice. */
    printf("create again 0x%08lx\n", (unsigned long)make_dir(&h, attr(NULL, BASE)));
    shut(h);
    printf("create again openif 0x%08lx\n", (unsigned long)make_dir(&h, attr_flags(NULL, BASE, 0xC0)));
    shut(h);
    printf("create below missing 0x%08lx\n", (unsigned long)make_dir(&h, attr(NULL, BASE L"\\none\\below")));
    shut(h);
    printf("create no name 0x%08lx\n", (unsigned long)make_dir(&h, attr(NULL, NULL)));
    shut(h);
    printf("create relative no root 0x%08lx\n", (unsigned long)make_dir(&h, attr(NULL, L"otw-ntdir2334-rel")));
    shut(h);

    /* Opened. */
    {
        static const ACCESS_MASK ACCESSES[] = {0, 1, 2, 3, 4, 8, 0xF, 0xF000F, 0x20000, GENERIC_READ, GENERIC_WRITE, GENERIC_EXECUTE, GENERIC_ALL, MAXIMUM_ALLOWED, SYNCHRONIZE, 0x10};
        int i;
        for (i = 0; i < (int)(sizeof ACCESSES / sizeof ACCESSES[0]); i++) {
            char label[48];
            sprintf(label, "open access 0x%08lx", ACCESSES[i]);
            opened(label, ACCESSES[i], attr(NULL, BASE));
        }
    }
    printf("inner 0x%08lx\n", (unsigned long)make_dir(&inner, attr(dir, L"Inner")));
    printf("event 0x%08lx\n", (unsigned long)make_event(&event, attr(dir, L"An.Event")));
    opened("open other case", 1, attr(NULL, L"\\BASENAMEDOBJECTS\\OTW-NTDIR2334"));
    opened("open other case sensitive", 1, attr_flags(NULL, L"\\BaseNamedObjects\\OTW-NTDIR2334", 0));
    opened("open same case sensitive", 1, attr_flags(NULL, BASE, 0));
    opened("open by root", 1, attr(dir, L"Inner"));
    opened("open by root other case", 1, attr(dir, L"inner"));
    opened("open by root absolute", 1, attr(dir, L"\\Inner"));
    opened("open by root no name", 1, attr(dir, NULL));
    opened("open by root empty name", 1, attr(dir, L""));
    opened("open by path below", 1, attr(NULL, BASE L"\\Inner"));
    opened("open trailing backslash", 1, attr(NULL, BASE L"\\"));
    opened("open missing", 1, attr(NULL, BASE L"-none"));
    opened("open below missing", 1, attr(NULL, BASE L"\\none\\below"));
    opened("open by root missing", 1, attr(dir, L"none"));
    opened("open an event", 1, attr(dir, L"An.Event"));
    opened("open below an event", 1, attr(dir, L"An.Event\\below"));
    opened("open by event root", 1, attr(event, L"x"));
    opened("open by bad root", 1, attr((HANDLE)(ULONG_PTR)0x7FF8, L"x"));
    opened("open no name", 1, attr(NULL, NULL));
    opened("open empty name", 1, attr(NULL, L""));
    opened("open relative no root", 1, attr(NULL, L"BaseNamedObjects"));
    s = ((DirFn)fn("NtOpenDirectoryObject"))(&h, 1, NULL);
    printf("open no attributes status=0x%08lx\n", (unsigned long)s);
    /* The system's. */
    opened("open \\", 1, attr(NULL, L"\\"));
    opened("open \\BaseNamedObjects", 1, attr(NULL, L"\\BaseNamedObjects"));
    opened("open \\BaseNamedObjects max", MAXIMUM_ALLOWED, attr(NULL, L"\\BaseNamedObjects"));
    opened("open \\BaseNamedObjects\\Restricted", 1, attr(NULL, L"\\BaseNamedObjects\\Restricted"));
    swprintf(path, 128, L"\\Sessions\\%lu\\BaseNamedObjects", session);
    opened("open \\Sessions\\N\\BaseNamedObjects", 1, attr(NULL, path));
    swprintf(path, 128, L"\\Sessions\\%lu", session);
    opened("open \\Sessions\\N", 1, attr(NULL, path));
    opened("open \\Sessions", 1, attr(NULL, L"\\Sessions"));
    opened("open \\Sessions\\BNOLINKS", 1, attr(NULL, L"\\Sessions\\BNOLINKS"));
    opened("open \\Device", 1, attr(NULL, L"\\Device"));
    opened("open \\Device\\Null", 1, attr(NULL, L"\\Device\\Null"));
    opened("open \\Device\\NamedPipe", 1, attr(NULL, L"\\Device\\NamedPipe"));
    opened("open \\Device\\None", 1, attr(NULL, L"\\Device\\None"));
    opened("open \\??", 1, attr(NULL, L"\\??"));
    opened("open \\GLOBAL??", 1, attr(NULL, L"\\GLOBAL??"));
    opened("open \\DosDevices", 1, attr(NULL, L"\\DosDevices"));
    opened("open \\??\\C:", 1, attr(NULL, L"\\??\\C:"));
    opened("open \\KnownDlls", 1, attr(NULL, L"\\KnownDlls"));
    opened("open \\Windows", 1, attr(NULL, L"\\Windows"));
    opened("open \\RPC Control", 1, attr(NULL, L"\\RPC Control"));
    opened("open \\ObjectTypes", 1, attr(NULL, L"\\ObjectTypes"));
    opened("open \\Driver", 1, attr(NULL, L"\\Driver"));
    opened("open \\SystemRoot", 1, attr(NULL, L"\\SystemRoot"));
    opened("open \\None", 1, attr(NULL, L"\\None"));

    /* An empty directory is in the listing. */
    list("with empty inner", dir);
    printf("below 0x%08lx\n", (unsigned long)make_event(&h, attr(inner, L"below")));
    list("with inner holding", dir);
    list("inner", inner);
    shut(h);
    list("inner emptied", inner);

    /* A link: there while a handle is. */
    printf("link 0x%08lx\n", (unsigned long)make_link(&link, attr(dir, L"a.link"), L"An.Event"));
    printf("link again 0x%08lx\n", (unsigned long)make_link(&h, attr(dir, L"a.link"), L"other"));
    shut(h);
    printf("link openif 0x%08lx\n", (unsigned long)make_link(&h, attr_flags(dir, L"a.link", 0xC0), L"other"));
    shut(h);
    printf("link second handle 0x%08lx\n", (unsigned long)open_link(&h2, attr(dir, L"a.link")));
    shut(link);
    printf("link, first closed 0x%08lx\n", (unsigned long)open_link(&h, attr(dir, L"a.link")));
    shut(h);
    list("link, first closed", dir);
    shut(h2);
    printf("link, both closed 0x%08lx\n", (unsigned long)open_link(&h, attr(dir, L"a.link")));
    shut(h);
    list("link, both closed", dir);
    printf("link made anew 0x%08lx\n", (unsigned long)make_link(&link, attr(dir, L"a.link"), L"An.Event"));
    DuplicateHandle(GetCurrentProcess(), link, GetCurrentProcess(), &h2, 0, FALSE, DUPLICATE_SAME_ACCESS);
    shut(link);
    printf("link, a duplicate left 0x%08lx\n", (unsigned long)open_link(&h, attr(dir, L"a.link")));
    shut(h);
    shut(h2);
    printf("link, duplicate closed 0x%08lx\n", (unsigned long)open_link(&h, attr(dir, L"a.link")));
    shut(h);
    /* A permanent one (OBJ_PERMANENT 0x10). */
    s = make_link(&link, attr_flags(dir, L"kept.link", 0x50), L"An.Event");
    printf("permanent link 0x%08lx\n", (unsigned long)s);
    if (s == 0) {
        shut(link);
        s = open_link(&h, attr(dir, L"kept.link"));
        printf("permanent link, closed 0x%08lx\n", (unsigned long)s);
        if (s == 0) {
            printf("permanent link made temporary 0x%08lx\n", (unsigned long)((CloseFn)fn("NtMakeTemporaryObject"))(h));
            shut(h);
            printf("temporary link, closed 0x%08lx\n", (unsigned long)open_link(&h, attr(dir, L"kept.link")));
            shut(h);
        }
    }
    /* An unnamed link. */
    printf("link no name 0x%08lx\n", (unsigned long)make_link(&h, attr(NULL, NULL), L"An.Event"));
    shut(h);

    /* A directory: there while a handle is, whatever is in it. */
    printf("dir 0x%08lx\n", (unsigned long)make_dir(&h, attr(dir, L"gone")));
    shut(h);
    opened("dir, closed", 1, attr(dir, L"gone"));
    list("dir, closed", dir);
    printf("dir 0x%08lx\n", (unsigned long)make_dir(&h, attr(dir, L"held")));
    printf("dir second handle 0x%08lx\n", (unsigned long)open_dir(&h2, 1, attr(dir, L"held")));
    shut(h);
    opened("dir, first closed", 1, attr(dir, L"held"));
    shut(h2);
    opened("dir, both closed", 1, attr(dir, L"held"));
    printf("dir 0x%08lx\n", (unsigned long)make_dir(&h, attr(dir, L"kept")));
    printf("dir event 0x%08lx\n", (unsigned long)make_event(&h2, attr(h, L"inside")));
    shut(h);
    opened("dir with an object, closed", 1, attr(dir, L"kept"));
    list("dir with an object, closed", dir);
    {
        HANDLE again;
        printf("object by path, dir closed 0x%08lx\n", (unsigned long)open_event(&again, attr(dir, L"kept\\inside")));
        shut(again);
        printf("dir made anew 0x%08lx\n", (unsigned long)make_dir(&h, attr(dir, L"kept")));
        printf("object by path, dir anew 0x%08lx\n", (unsigned long)open_event(&again, attr(dir, L"kept\\inside")));
        shut(again);
        list("dir anew", h);
        shut(h);
    }
    shut(h2);
    /* An object in a directory by its path, and after the object's
     * handle closed. */
    printf("object by path 0x%08lx\n", (unsigned long)open_event(&h, attr(NULL, BASE L"\\An.Event")));
    shut(h);
    shut(event);
    printf("object by path, closed 0x%08lx\n", (unsigned long)open_event(&h, attr(NULL, BASE L"\\An.Event")));
    shut(h);

    /* A child's link: there while it runs, gone when it ended. */
    {
        HANDLE made = CreateEventW(NULL, TRUE, FALSE, L"otw-ntdir2334-made"), end = CreateEventW(NULL, TRUE, FALSE, L"otw-ntdir2334-end");
        STARTUPINFOA si;
        PROCESS_INFORMATION pi;
        char command[MAX_PATH + 16];
        DWORD code = 0;
        memset(&si, 0, sizeof si);
        si.cb = sizeof si;
        sprintf(command, "\"%s\" child", argv[0]);
        if (!CreateProcessA(NULL, command, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi)) {
            printf("child not started %lu\n", GetLastError());
        } else {
            printf("child made %lu\n", WaitForSingleObject(made, 20000));
            printf("child's link, running 0x%08lx\n", (unsigned long)open_link(&h, attr(dir, L"child.link")));
            list("child running", dir);
            SetEvent(end);
            WaitForSingleObject(pi.hProcess, 20000);
            GetExitCodeProcess(pi.hProcess, &code);
            printf("child ended 0x%08lx\n", code);
            printf("child's link, ended, a handle here 0x%08lx\n", (unsigned long)open_link(&h2, attr(dir, L"child.link")));
            shut(h2);
            shut(h);
            printf("child's link, ended 0x%08lx\n", (unsigned long)open_link(&h, attr(dir, L"child.link")));
            shut(h);
            list("child ended", dir);
        }
        CloseHandle(made);
        CloseHandle(end);
    }
    shut(inner);
    list("at the end", dir);
    shut(dir);
    opened("own directory, closed", 1, attr(NULL, BASE));
    printf("done\n");
    return 0;
}
