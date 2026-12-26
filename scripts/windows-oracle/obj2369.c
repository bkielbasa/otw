/* obj2369.c: what was left unmeasured of the named objects, tokens and
 * mutexes the MSYS2 runtime, Chromium's sandbox and .NET ask about
 * (#2369, #2370, #2371).
 *
 * - "dirs": object directories and links whose handles another process
 *   holds. The probe starts itself as a child that inherits handles
 *   (OBJ_INHERIT, SetHandleInformation), is given duplicates
 *   (DuplicateHandle into it, also with DUPLICATE_CLOSE_SOURCE), takes
 *   one from its parent and closes one of its parent's; the parent then
 *   closes its own and asks for the names, while the child runs and
 *   after it ended. The child's lines start with "child". Then a
 *   directory in a directory whose last handle closed.
 * - "mutant", "semaphore": NtQueryMutant and NtQuerySemaphore: the
 *   classes, the lengths, the handles, a mutex owned by the caller, by
 *   another thread and abandoned, NtReleaseMutant's previous count.
 * - "tokens": GetTokenInformation(TokenSource); the access of
 *   OpenThreadToken's, NtOpenProcessToken(Ex)'s and
 *   NtOpenThreadToken(Ex)'s handle for each access asked; the process's
 *   and the thread's handle they need; DuplicateTokenEx asked for bits
 *   that are none of a token's.
 *
 * cl /nologo /W3 obj2369.c
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#pragma comment(lib, "advapi32.lib")

typedef LONG NTSTATUS;
typedef struct { USHORT Length, MaximumLength; PWSTR Buffer; } USTR;
typedef struct { ULONG Length; HANDLE Root; USTR *Name; ULONG Attributes; PVOID Sd, Qos; } OATTR;
typedef struct { USTR Name, Type; } ENTRY;
typedef struct { ULONG Attributes; ACCESS_MASK Granted; ULONG Handles, Pointers; ULONG Reserved[10]; } BASIC;
typedef struct { LONG Count; BOOLEAN Owned, Abandoned; } MUTANT;
typedef struct { LONG Count, Maximum; } SEMAPHORE;
typedef struct { HANDLE Process, Thread; } OWNER;

typedef NTSTATUS(NTAPI *DirFn)(HANDLE *, ACCESS_MASK, OATTR *);
typedef NTSTATUS(NTAPI *ListFn)(HANDLE, PVOID, ULONG, BOOLEAN, BOOLEAN, ULONG *, ULONG *);
typedef NTSTATUS(NTAPI *EventFn)(HANDLE *, ACCESS_MASK, OATTR *, int, BOOLEAN);
typedef NTSTATUS(NTAPI *LinkFn)(HANDLE *, ACCESS_MASK, OATTR *, USTR *);
typedef NTSTATUS(NTAPI *QueryLinkFn)(HANDLE, USTR *, ULONG *);
typedef NTSTATUS(NTAPI *QueryFn)(HANDLE, int, PVOID, ULONG, ULONG *);
typedef NTSTATUS(NTAPI *CloseFn)(HANDLE);
typedef NTSTATUS(NTAPI *ReleaseFn)(HANDLE, LONG *);
typedef NTSTATUS(NTAPI *ProcessTokenFn)(HANDLE, ACCESS_MASK, HANDLE *);
typedef NTSTATUS(NTAPI *ProcessTokenExFn)(HANDLE, ACCESS_MASK, ULONG, HANDLE *);
typedef NTSTATUS(NTAPI *ThreadTokenFn)(HANDLE, ACCESS_MASK, BOOLEAN, HANDLE *);
typedef NTSTATUS(NTAPI *ThreadTokenExFn)(HANDLE, ACCESS_MASK, BOOLEAN, ULONG, HANDLE *);

#define BASE L"\\BaseNamedObjects\\otw-obj2369"

static FILE *out;

static void say(const char *format, ...)
{
    va_list args;
    va_start(args, format);
    vfprintf(out, format, args);
    va_end(args);
    fflush(out);
}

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

/* (OBJ_CASE_INSENSITIVE, as the runtime asks; OBJ_INHERIT is 2.) */
static OATTR *attr(HANDLE root, PCWSTR name) { return attr_flags(root, name, 0x40); }
static OATTR *attr_inherit(HANDLE root, PCWSTR name) { return attr_flags(root, name, 0x42); }

static NTSTATUS make_dir(HANDLE *h, OATTR *a) { *h = NULL; return ((DirFn)fn("NtCreateDirectoryObject"))(h, 0xF000F, a); }
static NTSTATUS open_dir(HANDLE *h, ACCESS_MASK access, OATTR *a) { *h = NULL; return ((DirFn)fn("NtOpenDirectoryObject"))(h, access, a); }
static NTSTATUS make_event(HANDLE *h, OATTR *a) { *h = NULL; return ((EventFn)fn("NtCreateEvent"))(h, 0x1F0003, a, 0, 0); }
static NTSTATUS open_event(HANDLE *h, OATTR *a) { *h = NULL; return ((DirFn)fn("NtOpenEvent"))(h, 0x1F0003, a); }
static NTSTATUS open_link(HANDLE *h, OATTR *a) { *h = NULL; return ((DirFn)fn("NtOpenSymbolicLinkObject"))(h, 1, a); }
static NTSTATUS shut(HANDLE h) { return h ? ((CloseFn)fn("NtClose"))(h) : 0; }

static NTSTATUS make_link(HANDLE *h, OATTR *a, PCWSTR to)
{
    USTR target;
    target.Buffer = (PWSTR)to;
    target.Length = (USHORT)(wcslen(to) * 2);
    target.MaximumLength = target.Length + 2;
    *h = NULL;
    return ((LinkFn)fn("NtCreateSymbolicLinkObject"))(h, 0xF0001, a, &target);
}

static ACCESS_MASK granted_of(HANDLE h)
{
    BASIC basic;
    ULONG len = 0;
    memset(&basic, 0, sizeof basic);
    ((QueryFn)fn("NtQueryObject"))(h, 0, &basic, sizeof basic, &len);
    return basic.Granted;
}

static void status(const char *label, NTSTATUS s) { say("%s 0x%08lx\n", label, (unsigned long)s); }

/* An open's status. */
static void opened(const char *label, OATTR *a)
{
    HANDLE h;
    NTSTATUS s = open_dir(&h, 1, a);
    say("%s status=0x%08lx\n", label, (unsigned long)s);
    shut(h);
}

static void event_at(const char *label, OATTR *a)
{
    HANDLE h;
    status(label, open_event(&h, a));
    shut(h);
}

static void link_at(const char *label, OATTR *a)
{
    HANDLE h;
    status(label, open_link(&h, a));
    shut(h);
}

static int order(const void *a, const void *b) { return strcmp((const char *)a, (const char *)b); }

/* What a directory holds: "name:Type" sorted. */
static void list(const char *label, HANDLE dir)
{
    static BYTE buffer[8192];
    char lines[32][96];
    ULONG context = 0, ret = 0, i, count = 0;
    NTSTATUS s = ((ListFn)fn("NtQueryDirectoryObject"))(dir, buffer, sizeof buffer, FALSE, TRUE, &context, &ret);
    say("%s list status=0x%08lx:", label, (unsigned long)s);
    if (s == 0) {
        ENTRY *e = (ENTRY *)buffer;
        for (; e->Name.Length && count < 32; e++) sprintf(lines[count++], "%.*ls:%.*ls", e->Name.Length / 2, e->Name.Buffer, e->Type.Length / 2, e->Type.Buffer);
        qsort(lines, count, sizeof lines[0], order);
        for (i = 0; i < count; i++) say(" %s", lines[i]);
    }
    say("\n");
}

/* A link's target by its handle. */
static void target_of(const char *label, HANDLE link)
{
    WCHAR text[64];
    USTR u;
    ULONG len = 0;
    NTSTATUS s;
    u.Length = 0;
    u.MaximumLength = sizeof text;
    u.Buffer = text;
    s = ((QueryLinkFn)fn("NtQuerySymbolicLinkObject"))(link, &u, &len);
    say("%s target status=0x%08lx", label, (unsigned long)s);
    if (s == 0) say(" %.*ls", u.Length / 2, u.Buffer);
    say("\n");
}

/* ---- dirs ---- */

/* What the parent and the child tell each other: handle values. */
enum { INH, INH_LINK, FLAGGED, DUP, DUP_LINK, MOVED, PULLED, TAKEN, PARENT, VALUES };

static HANDLE as_handle(ULONGLONG value) { return (HANDLE)(ULONG_PTR)value; }
static ULONGLONG as_value(HANDLE h) { return (ULONGLONG)(ULONG_PTR)h; }

/* The child: its turn is over, until the parent says go. */
static void turn(HANDLE step, HANDLE go)
{
    SetEvent(step);
    WaitForSingleObject(go, 30000);
}

static int child(const char *log)
{
    HANDLE map = OpenFileMappingW(FILE_MAP_ALL_ACCESS, FALSE, L"otw-obj2369-shared");
    ULONGLONG *v = map ? (ULONGLONG *)MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, 0) : NULL;
    HANDLE step = OpenEventW(EVENT_ALL_ACCESS, FALSE, L"otw-obj2369-step"), go = OpenEventW(EVENT_ALL_ACCESS, FALSE, L"otw-obj2369-go");
    HANDLE inh, parent, pulled = NULL, made = NULL;
    out = fopen(log, "ab");
    if (!out || !v || !step || !go) return 3;
    /* (The parent gives the duplicates.) */
    turn(step, go);
    inh = as_handle(v[INH]);

    say("child inherited dir granted=0x%05lx\n", granted_of(inh));
    event_at("child event by inherited root", attr(inh, L"inside"));
    list("child inherited dir", inh);
    target_of("child inherited link", as_handle(v[INH_LINK]));
    list("child dir inherited by flag", as_handle(v[FLAGGED]));
    say("child duplicated dir granted=0x%05lx\n", granted_of(as_handle(v[DUP])));
    event_at("child event by duplicated root", attr(as_handle(v[DUP]), L"inside"));
    list("child duplicated dir", as_handle(v[DUP]));
    target_of("child duplicated link", as_handle(v[DUP_LINK]));
    list("child moved dir", as_handle(v[MOVED]));
    parent = OpenProcess(PROCESS_DUP_HANDLE, FALSE, (DWORD)v[PARENT]);
    say("child pulls %d\n", DuplicateHandle(parent, as_handle(v[PULLED]), GetCurrentProcess(), &pulled, 0, FALSE, DUPLICATE_SAME_ACCESS));
    list("child pulled dir", pulled);
    say("child takes %d\n", DuplicateHandle(parent, as_handle(v[TAKEN]), NULL, NULL, 0, FALSE, DUPLICATE_CLOSE_SOURCE));
    turn(step, go);

    /* (The parent closed its handles.) */
    status("child event in inherited dir", make_event(&made, attr(inh, L"by.child")));
    event_at("child event by inherited root, parent's closed", attr(inh, L"inside"));
    list("child inherited dir, parent's closed", inh);
    status("child closes moved", shut(as_handle(v[MOVED])));
    status("child closes duplicated link", shut(as_handle(v[DUP_LINK])));
    turn(step, go);
    return 0;
}

/* The child's new lines. */
static void dump(const char *log)
{
    static long offset;
    char line[512];
    FILE *f = fopen(log, "rb");
    if (!f) return;
    fseek(f, offset, SEEK_SET);
    while (fgets(line, sizeof line, f)) say("%s", line);
    offset = ftell(f);
    fclose(f);
}

static void child_turn(HANDLE step, HANDLE go, const char *log)
{
    SetEvent(go);
    say("child's turn %lu\n", WaitForSingleObject(step, 30000));
    dump(log);
}

static void dirs(const char *self)
{
    static const PCWSTR HELD[] = {L"inh", L"flagged", L"plain", L"dup", L"moved", L"pulled"};
    static const char *const HELD_TEXT[] = {"inh", "flagged", "plain", "dup", "moved", "pulled"};
    HANDLE dir, inh, inh_link, flagged, plain, dup, dup_link, moved, pulled, taken, inside, dup_inside, h;
    HANDLE map = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 4096, L"otw-obj2369-shared");
    ULONGLONG *v = (ULONGLONG *)MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, 0);
    HANDLE step = CreateEventW(NULL, FALSE, FALSE, L"otw-obj2369-step"), go = CreateEventW(NULL, FALSE, FALSE, L"otw-obj2369-go");
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    char command[2 * MAX_PATH + 32], log[64];
    DWORD code = 0;
    int i;

    status("create", make_dir(&dir, attr(NULL, BASE)));
    status("inh", make_dir(&inh, attr_inherit(dir, L"inh")));
    say("inh granted=0x%05lx\n", granted_of(inh));
    status("inh event", make_event(&inside, attr(inh, L"inside")));
    status("inh.link", make_link(&inh_link, attr_inherit(dir, L"inh.link"), L"target-inh"));
    status("flagged", make_dir(&flagged, attr(dir, L"flagged")));
    say("flagged set inherit %d\n", SetHandleInformation(flagged, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT));
    status("plain", make_dir(&plain, attr(dir, L"plain")));
    status("dup", make_dir(&dup, attr(dir, L"dup")));
    status("dup event", make_event(&dup_inside, attr(dup, L"inside")));
    status("dup.link", make_link(&dup_link, attr(dir, L"dup.link"), L"target-dup"));
    status("moved", make_dir(&moved, attr(dir, L"moved")));
    status("pulled", make_dir(&pulled, attr(dir, L"pulled")));
    status("taken", make_dir(&taken, attr(dir, L"taken")));
    v[INH] = as_value(inh);
    v[INH_LINK] = as_value(inh_link);
    v[FLAGGED] = as_value(flagged);
    v[PULLED] = as_value(pulled);
    v[TAKEN] = as_value(taken);
    v[PARENT] = GetCurrentProcessId();

    sprintf(log, "obj2369-child-%d.txt", (int)(sizeof(void *) * 8));
    DeleteFileA(log);
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    sprintf(command, "\"%s\" child %s", self, log);
    if (!CreateProcessA(NULL, command, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        say("child not started %lu\n", GetLastError());
        return;
    }
    say("child started %lu\n", WaitForSingleObject(step, 30000));
    h = NULL;
    say("dup given %d\n", DuplicateHandle(GetCurrentProcess(), dup, pi.hProcess, &h, 0, FALSE, DUPLICATE_SAME_ACCESS));
    v[DUP] = as_value(h);
    h = NULL;
    say("dup.link given %d\n", DuplicateHandle(GetCurrentProcess(), dup_link, pi.hProcess, &h, 0, FALSE, DUPLICATE_SAME_ACCESS));
    v[DUP_LINK] = as_value(h);
    h = NULL;
    say("moved given %d\n", DuplicateHandle(GetCurrentProcess(), moved, pi.hProcess, &h, 0, FALSE, DUPLICATE_SAME_ACCESS | DUPLICATE_CLOSE_SOURCE));
    v[MOVED] = as_value(h);
    child_turn(step, go, log);

    /* The child closed `taken`; the rest the parent closes. */
    opened("taken, closed by the child", attr(dir, L"taken"));
    status("taken's handle closed here", shut(taken));
    status("moved's handle closed here", shut(moved));
    shut(inh);
    shut(inh_link);
    shut(flagged);
    shut(plain);
    shut(dup);
    shut(dup_link);
    shut(pulled);
    for (i = 0; i < 6; i++) {
        char label[64];
        sprintf(label, "%s, the child's handle", HELD_TEXT[i]);
        opened(label, attr(dir, HELD[i]));
    }
    link_at("inh.link, the child's handle", attr(dir, L"inh.link"));
    link_at("dup.link, the child's handle", attr(dir, L"dup.link"));
    event_at("inh's event by path", attr(dir, L"inh\\inside"));
    event_at("dup's event by path", attr(dir, L"dup\\inside"));
    list("the child's handles", dir);
    child_turn(step, go, log);

    event_at("the child's event by path", attr(dir, L"inh\\by.child"));
    opened("moved, closed by the child", attr(dir, L"moved"));
    link_at("dup.link, closed by the child", attr(dir, L"dup.link"));
    list("the child closed two", dir);
    SetEvent(go);
    say("child over %lu\n", WaitForSingleObject(pi.hProcess, 30000));
    GetExitCodeProcess(pi.hProcess, &code);
    say("child ended 0x%08lx\n", code);
    dump(log);
    DeleteFileA(log);

    for (i = 0; i < 6; i++) {
        char label[64];
        sprintf(label, "%s, child ended", HELD_TEXT[i]);
        opened(label, attr(dir, HELD[i]));
    }
    link_at("inh.link, child ended", attr(dir, L"inh.link"));
    event_at("inh's event by path, child ended", attr(dir, L"inh\\inside"));
    event_at("the child's event by path, child ended", attr(dir, L"inh\\by.child"));
    list("child ended", dir);
    shut(inside);
    shut(dup_inside);

    /* A directory in a directory whose last handle closed. */
    {
        HANDLE outer, nested, deep, fresh, again;
        status("outer", make_dir(&outer, attr(dir, L"outer")));
        status("nested", make_dir(&nested, attr(outer, L"nested")));
        status("deep", make_event(&deep, attr(nested, L"deep")));
        shut(outer);
        opened("nested by path, outer closed", attr(dir, L"outer\\nested"));
        event_at("deep by path, outer closed", attr(dir, L"outer\\nested\\deep"));
        event_at("deep by nested's handle, outer closed", attr(nested, L"deep"));
        status("an event in nested, outer closed", make_event(&fresh, attr(nested, L"fresh")));
        event_at("the event by nested's handle", attr(nested, L"fresh"));
        list("nested, outer closed", nested);
        status("a directory in nested, outer closed", make_dir(&h, attr(nested, L"below")));
        shut(h);
        status("outer anew", make_dir(&outer, attr(dir, L"outer")));
        opened("nested by path, outer anew", attr(dir, L"outer\\nested"));
        list("outer anew", outer);
        status("nested anew", make_dir(&again, attr(outer, L"nested")));
        event_at("deep by path, both anew", attr(dir, L"outer\\nested\\deep"));
        list("nested anew", again);
        list("nested of old", nested);
        shut(again);
        shut(outer);
        shut(fresh);
        shut(deep);
        shut(nested);
    }
    list("at the end", dir);
    shut(dir);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
}

/* ---- mutant, semaphore ---- */

static HANDLE worker_mutex, worker_holds, worker_let;

/* Takes the mutex and ends holding it. */
static DWORD WINAPI worker(void *unused)
{
    (void)unused;
    WaitForSingleObject(worker_mutex, 30000);
    SetEvent(worker_holds);
    WaitForSingleObject(worker_let, 30000);
    return 0;
}

/* A query given no buffer and no place for the length. */
static void no_buffer(const char *kind, const char *name, HANDLE h)
{
    NTSTATUS s = 0xDEAD;
    __try {
        s = ((QueryFn)fn(name))(h, 0, NULL, 8, NULL);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        say("%s no buffer: exception\n", kind);
        return;
    }
    say("%s no buffer: status=0x%08lx\n", kind, (unsigned long)s);
}

static void mutant(const char *label, HANDLE h, int class, ULONG len)
{
    BYTE info[64];
    ULONG ret = 0xDEAD;
    NTSTATUS s;
    MUTANT *m = (MUTANT *)info;
    memset(info, 0xAA, sizeof info);
    s = ((QueryFn)fn("NtQueryMutant"))(h, class, info, len, &ret);
    say("mutant %s class=%d len=%lu: status=0x%08lx ret=%lu", label, class, len, (unsigned long)s, ret);
    if (s == 0 && class == 0) say(" count=%ld owned=%u abandoned=%u", m->Count, m->Owned, m->Abandoned);
    say("\n");
}

static const char *who(ULONG_PTR value, DWORD own, DWORD other)
{
    if (value == 0) return "0";
    if (value == own) return "own";
    if (other && value == other) return "other";
    return "unknown";
}

/* MutantOwnerInformation (class 1): the owner's process and thread;
 * the length in pointers. */
static void owner(const char *label, HANDLE h, int pointers, int more, DWORD other)
{
    BYTE info[64];
    ULONG ret = 0xDEAD, len = (ULONG)(pointers * sizeof(void *) + more);
    NTSTATUS s;
    OWNER *o = (OWNER *)info;
    memset(info, 0xAA, sizeof info);
    s = ((QueryFn)fn("NtQueryMutant"))(h, 1, info, len, &ret);
    say("mutant %s class=1 len=%dp+%d: status=0x%08lx ret=", label, pointers, more, (unsigned long)s);
    if (ret == 0xDEAD) say("untouched");
    else if (ret % sizeof(void *) == 0) say("%lup", (unsigned long)(ret / sizeof(void *)));
    else say("%lu", ret);
    if (s == 0) say(" process=%s thread=%s", who((ULONG_PTR)o->Process, GetCurrentProcessId(), 0), who((ULONG_PTR)o->Thread, GetCurrentThreadId(), other));
    say("\n");
}

static void release(const char *label, HANDLE h)
{
    LONG before = 0xDEAD;
    NTSTATUS s = ((ReleaseFn)fn("NtReleaseMutant"))(h, &before);
    say("mutant %s release: status=0x%08lx previous=%ld\n", label, (unsigned long)s, before);
}

static void mutants(void)
{
    static const ULONG LENGTHS[] = {0, 1, 4, 7, 8, 9, 16};
    HANDLE m = CreateMutexW(NULL, FALSE, NULL), event = CreateEventW(NULL, TRUE, FALSE, NULL), narrow = NULL, query = NULL, thread;
    DWORD tid = 0;
    int i;
    mutant("free", m, 0, 8);
    owner("free", m, 2, 0, 0);
    release("free", m);
    say("mutant wait %lu\n", WaitForSingleObject(m, 0));
    mutant("owned once", m, 0, 8);
    owner("owned once", m, 2, 0, 0);
    say("mutant wait %lu\n", WaitForSingleObject(m, 0));
    mutant("owned twice", m, 0, 8);
    say("mutant wait %lu\n", WaitForSingleObject(m, 0));
    mutant("owned three times", m, 0, 8);
    release("owned three times", m);
    release("owned twice", m);
    mutant("owned once again", m, 0, 8);
    release("owned once", m);
    mutant("released", m, 0, 8);
    release("released", m);

    /* Another thread's, then abandoned by it. */
    worker_mutex = m;
    worker_holds = CreateEventW(NULL, TRUE, FALSE, NULL);
    worker_let = CreateEventW(NULL, TRUE, FALSE, NULL);
    thread = CreateThread(NULL, 0, worker, NULL, 0, &tid);
    say("mutant worker holds %lu\n", WaitForSingleObject(worker_holds, 30000));
    mutant("another thread's", m, 0, 8);
    owner("another thread's", m, 2, 0, tid);
    release("another thread's", m);
    say("mutant wait %lu\n", WaitForSingleObject(m, 0));
    SetEvent(worker_let);
    say("mutant worker ended %lu\n", WaitForSingleObject(thread, 30000));
    mutant("abandoned", m, 0, 8);
    owner("abandoned", m, 2, 0, tid);
    say("mutant wait %lu\n", WaitForSingleObject(m, 0));
    mutant("abandoned, taken", m, 0, 8);
    owner("abandoned, taken", m, 2, 0, tid);
    release("abandoned, taken", m);
    mutant("abandoned, released", m, 0, 8);
    say("mutant wait %lu\n", WaitForSingleObject(m, 0));
    mutant("taken again", m, 0, 8);
    release("taken again", m);
    CloseHandle(thread);

    /* Made owned. */
    {
        HANDLE own = CreateMutexW(NULL, TRUE, NULL);
        mutant("made owned", own, 0, 8);
        release("made owned", own);
        CloseHandle(own);
    }

    /* The lengths and the classes. */
    for (i = 0; i < (int)(sizeof LENGTHS / sizeof LENGTHS[0]); i++) mutant("length", m, 0, LENGTHS[i]);
    owner("length", m, 0, 0, 0);
    owner("length", m, 1, 0, 0);
    owner("length", m, 2, 1, 0);
    owner("length", m, 3, 0, 0);
    mutant("class", m, 2, 8);
    mutant("class", m, 3, 8);
    mutant("class", m, -1, 8);
    {
        BYTE info[16];
        say("mutant no returned length: status=0x%08lx\n", (unsigned long)((QueryFn)fn("NtQueryMutant"))(m, 0, info, 8, NULL));
    }
    no_buffer("mutant", "NtQueryMutant", m);

    /* The handles. */
    DuplicateHandle(GetCurrentProcess(), m, GetCurrentProcess(), &narrow, SYNCHRONIZE, FALSE, 0);
    DuplicateHandle(GetCurrentProcess(), m, GetCurrentProcess(), &query, 1, FALSE, 0);
    mutant("may wait", narrow, 0, 8);
    mutant("may wait", narrow, 0, 4);
    mutant("may wait", narrow, 2, 8);
    owner("may wait", narrow, 2, 0, 0);
    mutant("may query", query, 0, 8);
    owner("may query", query, 2, 0, 0);
    mutant("an event", event, 0, 8);
    mutant("an event", event, 0, 4);
    mutant("an event", event, 2, 8);
    mutant("no handle", NULL, 0, 8);
    mutant("no handle", NULL, 0, 4);
    mutant("no handle", NULL, 2, 8);
    mutant("a closed handle", (HANDLE)(ULONG_PTR)0x7FF8, 0, 8);
    CloseHandle(narrow);
    CloseHandle(query);
    CloseHandle(event);
    CloseHandle(m);
}

static void semaphore(const char *label, HANDLE h, int class, ULONG len)
{
    BYTE info[64];
    ULONG ret = 0xDEAD;
    NTSTATUS s;
    SEMAPHORE *sem = (SEMAPHORE *)info;
    memset(info, 0xAA, sizeof info);
    s = ((QueryFn)fn("NtQuerySemaphore"))(h, class, info, len, &ret);
    say("semaphore %s class=%d len=%lu: status=0x%08lx ret=%lu", label, class, len, (unsigned long)s, ret);
    if (s == 0 && class == 0) say(" count=%ld maximum=%ld", sem->Count, sem->Maximum);
    say("\n");
}

static void semaphores(void)
{
    static const ULONG LENGTHS[] = {0, 1, 4, 7, 8, 9, 16};
    HANDLE s = CreateSemaphoreW(NULL, 1, 3, NULL), event = CreateEventW(NULL, TRUE, FALSE, NULL), narrow = NULL, query = NULL, modify = NULL;
    int i;
    semaphore("made", s, 0, 8);
    say("semaphore wait %lu\n", WaitForSingleObject(s, 0));
    semaphore("taken", s, 0, 8);
    say("semaphore release %d\n", ReleaseSemaphore(s, 3, NULL));
    semaphore("full", s, 0, 8);
    say("semaphore wait %lu\n", WaitForSingleObject(s, 0));
    semaphore("one taken", s, 0, 8);
    for (i = 0; i < (int)(sizeof LENGTHS / sizeof LENGTHS[0]); i++) semaphore("length", s, 0, LENGTHS[i]);
    semaphore("class", s, 1, 8);
    semaphore("class", s, 2, 8);
    semaphore("class", s, -1, 8);
    {
        BYTE info[16];
        say("semaphore no returned length: status=0x%08lx\n", (unsigned long)((QueryFn)fn("NtQuerySemaphore"))(s, 0, info, 8, NULL));
    }
    no_buffer("semaphore", "NtQuerySemaphore", s);
    DuplicateHandle(GetCurrentProcess(), s, GetCurrentProcess(), &narrow, SYNCHRONIZE, FALSE, 0);
    DuplicateHandle(GetCurrentProcess(), s, GetCurrentProcess(), &query, 1, FALSE, 0);
    DuplicateHandle(GetCurrentProcess(), s, GetCurrentProcess(), &modify, 2, FALSE, 0);
    semaphore("may wait", narrow, 0, 8);
    semaphore("may wait", narrow, 0, 4);
    semaphore("may wait", narrow, 1, 8);
    semaphore("may query", query, 0, 8);
    semaphore("may release", modify, 0, 8);
    semaphore("an event", event, 0, 8);
    semaphore("an event", event, 0, 4);
    semaphore("an event", event, 1, 8);
    semaphore("no handle", NULL, 0, 8);
    semaphore("no handle", NULL, 0, 4);
    semaphore("no handle", NULL, 1, 8);
    semaphore("a closed handle", (HANDLE)(ULONG_PTR)0x7FF8, 0, 8);
    CloseHandle(narrow);
    CloseHandle(query);
    CloseHandle(modify);
    CloseHandle(event);
    CloseHandle(s);
}

/* ---- tokens ---- */

static const char *res(BOOL ok)
{
    static char text[8][24];
    static int next;
    char *t = text[next++ & 7];
    if (ok) return "ok";
    sprintf(t, "err %lu", GetLastError());
    return t;
}

/* GetTokenInformation(TokenSource) into `len` bytes. */
static void source(const char *label, HANDLE h, DWORD len)
{
    BYTE info[64];
    DWORD need = 0xDEAD;
    BOOL ok;
    const char *said;
    TOKEN_SOURCE *s = (TOKEN_SOURCE *)info;
    int i;
    memset(info, 0xAA, sizeof info);
    SetLastError(0xdead);
    ok = GetTokenInformation(h, TokenSource, len ? info : NULL, len, &need);
    said = res(ok);
    say("source %s len=%lu: %s need=%lu", label, len, said, need);
    if (ok) {
        say(" name=");
        for (i = 0; i < 8; i++) {
            unsigned char c = (unsigned char)s->SourceName[i];
            if (c > 32 && c < 127) say("%c", c);
            else say("\\x%02x", c);
        }
        say(" luid=%s", s->SourceIdentifier.LowPart || s->SourceIdentifier.HighPart ? "set" : "0");
    }
    say("\n");
}

static void nt_source(const char *label, HANDLE h, ULONG len)
{
    BYTE info[64];
    ULONG need = 0xDEAD;
    NTSTATUS s;
    memset(info, 0xAA, sizeof info);
    s = ((QueryFn)fn("NtQueryInformationToken"))(h, 7, len ? info : NULL, len, &need);
    say("nt-source %s len=%lu: status=0x%08lx need=%lu\n", label, len, (unsigned long)s, need);
}

static void token_line(const char *label, DWORD access, BOOL ok, HANDLE h)
{
    if (!ok) {
        say("%s 0x%08lx: err %lu\n", label, access, GetLastError());
        return;
    }
    say("%s 0x%08lx: granted=0x%06lx\n", label, access, granted_of(h));
    CloseHandle(h);
}

static void nt_token_line(const char *label, DWORD access, NTSTATUS s, HANDLE h)
{
    say("%s 0x%08lx: status=0x%08lx", label, access, (unsigned long)s);
    if (s == 0) {
        DWORD flags = 0;
        GetHandleInformation(h, &flags);
        say(" granted=0x%06lx inherit=%lu", granted_of(h), flags & HANDLE_FLAG_INHERIT);
        CloseHandle(h);
    }
    say("\n");
}

static void tokens(void)
{
    static const DWORD ACCESSES[] = {
        0, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_IMPERSONATE, TOKEN_QUERY, TOKEN_QUERY_SOURCE, TOKEN_ADJUST_PRIVILEGES,
        TOKEN_ADJUST_GROUPS, TOKEN_ADJUST_DEFAULT, TOKEN_ADJUST_SESSIONID, READ_CONTROL, TOKEN_READ, TOKEN_WRITE, TOKEN_EXECUTE,
        TOKEN_QUERY | TOKEN_DUPLICATE, TOKEN_ALL_ACCESS, 0x200, SYNCHRONIZE, TOKEN_QUERY | 0x200, ACCESS_SYSTEM_SECURITY,
        GENERIC_READ, GENERIC_WRITE, GENERIC_EXECUTE, GENERIC_ALL, MAXIMUM_ALLOWED, MAXIMUM_ALLOWED | 0x200,
    };
    static const DWORD FEW[] = {0, TOKEN_QUERY, 0x200, GENERIC_READ, MAXIMUM_ALLOWED};
    static const DWORD BITS[] = {
        0x200, 0x400, 0x8000, 0xFFFF, SYNCHRONIZE, SYNCHRONIZE | TOKEN_QUERY, 0x200 | TOKEN_QUERY, DELETE, WRITE_DAC, 0x000F0000, 0x001F01FF,
        ACCESS_SYSTEM_SECURITY, GENERIC_WRITE, GENERIC_ALL, MAXIMUM_ALLOWED | 0x200, MAXIMUM_ALLOWED | TOKEN_QUERY, TOKEN_ADJUST_PRIVILEGES,
        TOKEN_ASSIGN_PRIMARY, TOKEN_QUERY_SOURCE,
    };
    static const DWORD PROCESS_RIGHTS[] = {SYNCHRONIZE, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ, PROCESS_DUP_HANDLE, PROCESS_ALL_ACCESS};
    static const DWORD THREAD_RIGHTS[] = {SYNCHRONIZE, THREAD_QUERY_LIMITED_INFORMATION, THREAD_QUERY_INFORMATION, THREAD_SET_THREAD_TOKEN, THREAD_IMPERSONATE, THREAD_DIRECT_IMPERSONATION, THREAD_ALL_ACCESS};
    HANDLE all = NULL, query = NULL, source_only = NULL, narrow = NULL, imp = NULL, primary = NULL, h, event = CreateEventW(NULL, TRUE, FALSE, NULL);
    size_t i;
    BOOL ok;
    NTSTATUS s;

    OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &all);
    OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &query);
    OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY_SOURCE, &source_only);
    OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE | TOKEN_QUERY, &narrow);
    DuplicateTokenEx(all, TOKEN_ALL_ACCESS, NULL, SecurityImpersonation, TokenImpersonation, &imp);
    DuplicateTokenEx(all, TOKEN_ALL_ACCESS, NULL, SecurityImpersonation, TokenPrimary, &primary);

    /* TokenSource. */
    source("every right", all, 16);
    source("every right", all, 64);
    source("every right", all, 15);
    source("every right", all, 8);
    source("every right", all, 0);
    source("may query", query, 16);
    source("may query", query, 0);
    source("may query the source", source_only, 16);
    source("may query the source", source_only, 0);
    source("an impersonation copy", imp, 16);
    source("a primary copy", primary, 16);
    source("an event", event, 16);
    nt_source("every right", all, 16);
    nt_source("every right", all, 64);
    nt_source("every right", all, 15);
    nt_source("every right", all, 0);
    nt_source("may query", query, 16);
    nt_source("may query", query, 0);
    nt_source("may query the source", source_only, 16);

    /* The process's token by NTDLL. */
    for (i = 0; i < sizeof ACCESSES / sizeof ACCESSES[0]; i++) {
        h = NULL;
        s = ((ProcessTokenFn)fn("NtOpenProcessToken"))(GetCurrentProcess(), ACCESSES[i], &h);
        nt_token_line("nt-process-token", ACCESSES[i], s, h);
    }
    for (i = 0; i < sizeof FEW / sizeof FEW[0]; i++) {
        h = NULL;
        s = ((ProcessTokenExFn)fn("NtOpenProcessTokenEx"))(GetCurrentProcess(), FEW[i], 0, &h);
        nt_token_line("nt-process-token-ex", FEW[i], s, h);
    }
    h = NULL;
    s = ((ProcessTokenExFn)fn("NtOpenProcessTokenEx"))(GetCurrentProcess(), TOKEN_QUERY, 2, &h);
    nt_token_line("nt-process-token-ex inherit", TOKEN_QUERY, s, h);
    h = NULL;
    s = ((ProcessTokenExFn)fn("NtOpenProcessTokenEx"))(GetCurrentProcess(), TOKEN_QUERY, 0x200, &h);
    nt_token_line("nt-process-token-ex kernel-handle", TOKEN_QUERY, s, h);
    h = NULL;
    s = ((ProcessTokenExFn)fn("NtOpenProcessTokenEx"))(GetCurrentProcess(), TOKEN_QUERY, 0x80000000, &h);
    nt_token_line("nt-process-token-ex bad-attributes", TOKEN_QUERY, s, h);

    /* The thread's token: none, then an impersonation copy's. */
    for (i = 0; i < sizeof FEW / sizeof FEW[0]; i++) {
        h = NULL;
        SetLastError(0xdead);
        ok = OpenThreadToken(GetCurrentThread(), FEW[i], TRUE, &h);
        token_line("thread-token none", FEW[i], ok, h);
        h = NULL;
        s = ((ThreadTokenFn)fn("NtOpenThreadToken"))(GetCurrentThread(), FEW[i], TRUE, &h);
        nt_token_line("nt-thread-token none", FEW[i], s, h);
    }
    say("impersonates %d\n", SetThreadToken(NULL, imp));
    for (i = 0; i < sizeof ACCESSES / sizeof ACCESSES[0]; i++) {
        h = NULL;
        SetLastError(0xdead);
        ok = OpenThreadToken(GetCurrentThread(), ACCESSES[i], TRUE, &h);
        token_line("thread-token", ACCESSES[i], ok, h);
    }
    for (i = 0; i < sizeof ACCESSES / sizeof ACCESSES[0]; i++) {
        h = NULL;
        s = ((ThreadTokenFn)fn("NtOpenThreadToken"))(GetCurrentThread(), ACCESSES[i], TRUE, &h);
        nt_token_line("nt-thread-token", ACCESSES[i], s, h);
    }
    for (i = 0; i < sizeof FEW / sizeof FEW[0]; i++) {
        h = NULL;
        SetLastError(0xdead);
        ok = OpenThreadToken(GetCurrentThread(), FEW[i], FALSE, &h);
        token_line("thread-token not-as-self", FEW[i], ok, h);
        h = NULL;
        s = ((ThreadTokenExFn)fn("NtOpenThreadTokenEx"))(GetCurrentThread(), FEW[i], TRUE, 0, &h);
        nt_token_line("nt-thread-token-ex", FEW[i], s, h);
    }
    h = NULL;
    s = ((ThreadTokenExFn)fn("NtOpenThreadTokenEx"))(GetCurrentThread(), TOKEN_QUERY, TRUE, 2, &h);
    nt_token_line("nt-thread-token-ex inherit", TOKEN_QUERY, s, h);

    /* The thread's handle they need. */
    for (i = 0; i < sizeof THREAD_RIGHTS / sizeof THREAD_RIGHTS[0]; i++) {
        HANDLE thread = OpenThread(THREAD_RIGHTS[i], FALSE, GetCurrentThreadId());
        h = NULL;
        SetLastError(0xdead);
        ok = OpenThreadToken(thread, TOKEN_QUERY, TRUE, &h);
        say("thread-token by a thread handle 0x%08lx: %s\n", THREAD_RIGHTS[i], res(ok));
        if (ok) CloseHandle(h);
        h = NULL;
        s = ((ThreadTokenFn)fn("NtOpenThreadToken"))(thread, TOKEN_QUERY, TRUE, &h);
        say("nt-thread-token by a thread handle 0x%08lx: status=0x%08lx\n", THREAD_RIGHTS[i], (unsigned long)s);
        if (s == 0) CloseHandle(h);
        CloseHandle(thread);
    }
    say("reverts %d\n", RevertToSelf());

    /* The process's handle they need. */
    for (i = 0; i < sizeof PROCESS_RIGHTS / sizeof PROCESS_RIGHTS[0]; i++) {
        HANDLE process = OpenProcess(PROCESS_RIGHTS[i], FALSE, GetCurrentProcessId());
        h = NULL;
        SetLastError(0xdead);
        ok = OpenProcessToken(process, TOKEN_QUERY, &h);
        say("process-token by a process handle 0x%08lx: %s\n", PROCESS_RIGHTS[i], res(ok));
        if (ok) CloseHandle(h);
        h = NULL;
        s = ((ProcessTokenFn)fn("NtOpenProcessToken"))(process, TOKEN_QUERY, &h);
        say("nt-process-token by a process handle 0x%08lx: status=0x%08lx\n", PROCESS_RIGHTS[i], (unsigned long)s);
        if (s == 0) CloseHandle(h);
        CloseHandle(process);
    }

    /* Handles that are no process's or thread's, and no place for the
     * token. */
    for (i = 0; i < 2; i++) {
        DWORD access = i ? 0 : TOKEN_QUERY;
        h = NULL;
        SetLastError(0xdead);
        ok = OpenProcessToken(NULL, access, &h);
        token_line("process-token no handle", access, ok, h);
        h = NULL;
        SetLastError(0xdead);
        ok = OpenProcessToken(event, access, &h);
        token_line("process-token an event", access, ok, h);
        h = NULL;
        s = ((ProcessTokenFn)fn("NtOpenProcessToken"))(NULL, access, &h);
        nt_token_line("nt-process-token no handle", access, s, h);
        h = NULL;
        s = ((ProcessTokenFn)fn("NtOpenProcessToken"))(event, access, &h);
        nt_token_line("nt-process-token an event", access, s, h);
        h = NULL;
        SetLastError(0xdead);
        ok = OpenThreadToken(NULL, access, TRUE, &h);
        token_line("thread-token no handle", access, ok, h);
        h = NULL;
        SetLastError(0xdead);
        ok = OpenThreadToken(event, access, TRUE, &h);
        token_line("thread-token an event", access, ok, h);
        h = NULL;
        s = ((ThreadTokenFn)fn("NtOpenThreadToken"))(NULL, access, TRUE, &h);
        nt_token_line("nt-thread-token no handle", access, s, h);
        h = NULL;
        s = ((ThreadTokenFn)fn("NtOpenThreadToken"))(event, access, TRUE, &h);
        nt_token_line("nt-thread-token an event", access, s, h);
    }
    __try {
        SetLastError(0xdead);
        ok = OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, NULL);
        say("process-token no place: %s\n", res(ok));
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        say("process-token no place: exception\n");
    }
    __try {
        s = ((ProcessTokenFn)fn("NtOpenProcessToken"))(GetCurrentProcess(), TOKEN_QUERY, NULL);
        say("nt-process-token no place: status=0x%08lx\n", (unsigned long)s);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        say("nt-process-token no place: exception\n");
    }

    /* DuplicateTokenEx asked for bits that are none of a token's, or
     * that its source's handle has not. */
    for (i = 0; i < sizeof BITS / sizeof BITS[0]; i++) {
        h = NULL;
        SetLastError(0xdead);
        ok = DuplicateTokenEx(narrow, BITS[i], NULL, SecurityImpersonation, TokenImpersonation, &h);
        token_line("dup-ex", BITS[i], ok, h);
    }
    CloseHandle(all);
    CloseHandle(query);
    CloseHandle(source_only);
    CloseHandle(narrow);
    CloseHandle(imp);
    CloseHandle(primary);
    CloseHandle(event);
}

int main(int argc, char **argv)
{
    out = stdout;
    setvbuf(stdout, NULL, _IONBF, 0);
    if (argc > 2 && !strcmp(argv[1], "child")) return child(argv[2]);
    say("arch %d\n", (int)(sizeof(void *) * 8));
    dirs(argv[0]);
    mutants();
    semaphores();
    tokens();
    say("done\n");
    return 0;
}
