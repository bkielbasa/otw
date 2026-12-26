/* pipeimp2210.c: what ImpersonateNamedPipeClient and NTDLL's NtAccessCheck
 * answer (#2210). The MSYS2 runtime's pty master thread impersonates its
 * control pipe's client and asks NtAccessCheck about an event's security
 * before it looks whether the request is "end": without the two, mintty's
 * window never closed after bash's `exit`.
 *
 * Every pipe is this process's own at both ends, so the client is the
 * process itself. No name, SID or path is printed.
 *
 * cl /nologo /W3 /MT pipeimp2210.c advapi32.lib
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>

#define EVENT_QUERY_STATE 0x0001
#define ALL_INFO (OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION)

typedef LONG (NTAPI *check_fn)(PSECURITY_DESCRIPTOR, HANDLE, ACCESS_MASK, PGENERIC_MAPPING, PPRIVILEGE_SET, PULONG, PACCESS_MASK, LONG *);
typedef LONG (NTAPI *query_fn)(HANDLE, ULONG, PVOID, ULONG, PULONG);
static check_fn check;
static query_fn query_sd;
static int serial;
static char pipe_name[64];

static HANDLE server(DWORD open, DWORD mode)
{
    sprintf(pipe_name, "\\\\.\\pipe\\otw-imp2210-%lu-%d", GetCurrentProcessId(), ++serial);
    return CreateNamedPipeA(pipe_name, open, mode, 2, 512, 512, 0, NULL);
}

static HANDLE client(DWORD access, DWORD flags)
{
    return CreateFileA(pipe_name, access, 0, NULL, OPEN_EXISTING, flags, NULL);
}

/* Impersonate the client of `h`; the calling thread's token then (its type
 * and level); back to itself. Printed at the end: what an anonymous or
 * identifying thread writes to a redirected stdout is lost. */
static void imp(const char *label, HANDLE h)
{
    HANDLE t = NULL;
    DWORD type = 99, level = 99, n, gle, open_gle, revert_gle;
    BOOL ret, open, revert;
    SetLastError(0xdead);
    ret = ImpersonateNamedPipeClient(h);
    gle = GetLastError();
    SetLastError(0xdead);
    open = OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, TRUE, &t);
    open_gle = GetLastError();
    if (open) {
        GetTokenInformation(t, TokenType, &type, 4, &n);
        GetTokenInformation(t, TokenImpersonationLevel, &level, 4, &n);
        CloseHandle(t);
    }
    SetLastError(0xdead);
    revert = RevertToSelf();
    revert_gle = GetLastError();
    printf("%s impersonate=%d gle=%lu token=%d gle=%lu", label, ret, gle, open, open_gle);
    if (open)
        printf(" type=%lu level=%lu", type, level);
    printf(" revert=%d gle=%lu\n", revert, revert_gle);
}

static void put(HANDLE h, const char *bytes)
{
    DWORD n;
    WriteFile(h, bytes, (DWORD)strlen(bytes), &n, NULL);
}

static void get(HANDLE h, DWORD len)
{
    char buf[64];
    DWORD n;
    ReadFile(h, buf, len, &n, NULL);
}

/* One pipe, its client opened with `flags`: before a connection, before
 * and after a read, through the client's end, after the client closed and
 * after the disconnect. */
static void level(const char *p, DWORD mode, DWORD flags)
{
    char l[64];
    HANDLE s = server(PIPE_ACCESS_DUPLEX, mode), c;
    DWORD n;
    char buf[8];
    sprintf(l, "%s-no-client", p);
    imp(l, s);
    c = client(GENERIC_READ | GENERIC_WRITE, flags);
    sprintf(l, "%s-connected", p);
    imp(l, s);
    put(c, "hello");
    sprintf(l, "%s-written", p);
    imp(l, s);
    PeekNamedPipe(s, buf, 2, &n, NULL, NULL);
    sprintf(l, "%s-peeked", p);
    imp(l, s);
    get(s, 2);
    sprintf(l, "%s-read-part", p);
    imp(l, s);
    get(s, 64);
    sprintf(l, "%s-read", p);
    imp(l, s);
    put(s, "back");
    get(c, 64);
    sprintf(l, "%s-client-end", p);
    imp(l, c);
    CloseHandle(c);
    sprintf(l, "%s-client-closed", p);
    imp(l, s);
    DisconnectNamedPipe(s);
    sprintf(l, "%s-disconnected", p);
    imp(l, s);
    /* The next client, nothing of it read yet. */
    c = client(GENERIC_READ | GENERIC_WRITE, flags);
    if (c == INVALID_HANDLE_VALUE) {
        printf("%s-next open gle=%lu\n", p, GetLastError());
    }
    CloseHandle(s);
    if (c != INVALID_HANDLE_VALUE)
        CloseHandle(c);
}

static void next_client(void)
{
    HANDLE s = server(PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE), c;
    OVERLAPPED o;
    memset(&o, 0, sizeof o);
    c = client(GENERIC_READ | GENERIC_WRITE, 0);
    put(c, "hello");
    get(s, 64);
    DisconnectNamedPipe(s);
    CloseHandle(c);
    /* (PIPE_NOWAIT: the connect listens and comes back.) */
    {
        DWORD m = PIPE_NOWAIT;
        SetNamedPipeHandleState(s, &m, NULL, NULL);
        ConnectNamedPipe(s, NULL);
        imp("next-listening", s);
        c = client(GENERIC_READ | GENERIC_WRITE, 0);
        imp("next-connected", s);
        put(c, "again");
        get(s, 64);
        imp("next-read", s);
    }
    CloseHandle(c);
    CloseHandle(s);
}

static void kinds(void)
{
    HANDLE r, w, h, s, c;
    char path[MAX_PATH], file[MAX_PATH];
    CreatePipe(&r, &w, NULL, 0);
    put(w, "hello");
    get(r, 64);
    imp("anon-read-end", r);
    imp("anon-write-end", w);
    h = CreateEventA(NULL, TRUE, FALSE, NULL);
    imp("event", h);
    CloseHandle(h);
    imp("closed", h);
    imp("null", NULL);
    imp("invalid", INVALID_HANDLE_VALUE);
    imp("thread", GetCurrentThread());
    GetTempPathA(sizeof path, path);
    GetTempFileNameA(path, "otw", 0, file);
    h = CreateFileA(file, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    imp("file", h);
    CloseHandle(h);
    h = CreateFileA(file, GENERIC_READ, 0, NULL, OPEN_EXISTING, 0, NULL);
    imp("file-read-only", h);
    CloseHandle(h);
    DeleteFileA(file);
    /* One-way pipes. */
    s = server(PIPE_ACCESS_INBOUND, PIPE_TYPE_BYTE);
    c = client(GENERIC_WRITE, 0);
    put(c, "hello");
    get(s, 64);
    imp("inbound-read", s);
    CloseHandle(c);
    CloseHandle(s);
    s = server(PIPE_ACCESS_OUTBOUND, PIPE_TYPE_BYTE);
    c = client(GENERIC_READ, 0);
    put(s, "hello");
    get(c, 64);
    imp("outbound-written", s);
    CloseHandle(c);
    CloseHandle(s);
}

/* NTDLL's NtFsControlFile(FSCTL_PIPE_IMPERSONATE), which the runtime calls
 * itself: the status, the IO_STATUS_BLOCK, whether the event is set. */
#define FSCTL_PIPE_IMPERSONATE 0x11001C
struct io { union { LONG status; void *pointer; } u; ULONG_PTR information; };
typedef LONG (NTAPI *fsctl_fn)(HANDLE, HANDLE, PVOID, PVOID, struct io *, ULONG, PVOID, ULONG, PVOID, ULONG);
static fsctl_fn fsctl;

static void ctl_imp(const char *label, HANDLE h)
{
    struct io io;
    HANDLE t = NULL, e = CreateEventA(NULL, TRUE, FALSE, NULL);
    LONG status;
    BOOL open;
    memset(&io, 0xAA, sizeof io);
    status = fsctl(h, e, NULL, NULL, &io, FSCTL_PIPE_IMPERSONATE, NULL, 0, NULL, 0);
    open = OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, TRUE, &t);
    if (open)
        CloseHandle(t);
    RevertToSelf();
    printf("%s fsctl=0x%08lx io=0x%08lx information=0x%lx event=%lu token=%d\n", label, (unsigned long)status, (unsigned long)io.u.status, (unsigned long)io.information,
        WaitForSingleObject(e, 0), open);
    CloseHandle(e);
}

static void controls(void)
{
    HANDLE s = server(PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE), c, e;
    char path[MAX_PATH], file[MAX_PATH];
    ctl_imp("ctl-no-client", s);
    c = client(GENERIC_READ | GENERIC_WRITE, 0);
    ctl_imp("ctl-connected", s);
    put(c, "hello");
    get(s, 64);
    ctl_imp("ctl-read", s);
    ctl_imp("ctl-client-end", c);
    CloseHandle(c);
    ctl_imp("ctl-client-closed", s);
    DisconnectNamedPipe(s);
    ctl_imp("ctl-disconnected", s);
    CloseHandle(s);
    e = CreateEventA(NULL, TRUE, FALSE, NULL);
    ctl_imp("ctl-event", e);
    CloseHandle(e);
    ctl_imp("ctl-null", NULL);
    GetTempPathA(sizeof path, path);
    GetTempFileNameA(path, "otw", 0, file);
    c = CreateFileA(file, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    ctl_imp("ctl-file", c);
    CloseHandle(c);
    DeleteFileA(file);
}

static HANDLE own_token(int level, DWORD access)
{
    HANDLE p, t = NULL;
    OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE | TOKEN_QUERY, &p);
    if (level < 0)
        DuplicateTokenEx(p, access, NULL, SecurityImpersonation, TokenPrimary, &t);
    else
        DuplicateTokenEx(p, access, NULL, (SECURITY_IMPERSONATION_LEVEL)level, TokenImpersonation, &t);
    CloseHandle(p);
    return t;
}

static GENERIC_MAPPING map = { EVENT_QUERY_STATE, EVENT_MODIFY_STATE, 0, EVENT_QUERY_STATE | EVENT_MODIFY_STATE };

/* The same question to NtAccessCheck and AccessCheck. */
static void ask(const char *label, PSECURITY_DESCRIPTOR sd, HANDLE t, ACCESS_MASK want, ULONG len, int with_set)
{
    BYTE set[64];
    ULONG n = len;
    ACCESS_MASK granted = 0xAAAAAAAA;
    LONG allow = 0x55555555, status;
    BOOL ret, verdict = 0x55555555;
    memset(set, 0xAA, sizeof set);
    SetLastError(0xdead);
    __try {
        status = check(sd, t, want, &map, with_set ? (PPRIVILEGE_SET)set : NULL, &n, &granted, &allow);
        printf("%s nt=0x%08lx granted=0x%08lx allow=0x%08lx len=%lu set=%08lx %08lx gle=%lu\n", label, (unsigned long)status, granted, (unsigned long)allow, n,
            *(ULONG *)set, *(ULONG *)(set + 4), GetLastError());
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("%s nt raised 0x%08lx\n", label, GetExceptionCode());
    }
    memset(set, 0xAA, sizeof set);
    n = len;
    granted = 0xAAAAAAAA;
    SetLastError(0xdead);
    __try {
        ret = AccessCheck(sd, t, want, &map, with_set ? (PPRIVILEGE_SET)set : NULL, &n, &granted, &verdict);
        printf("%s win32=%d granted=0x%08lx verdict=0x%08x len=%lu set=%08lx %08lx gle=%lu\n", label, ret, granted, verdict, n, *(ULONG *)set, *(ULONG *)(set + 4),
            GetLastError());
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("%s win32 raised 0x%08lx\n", label, GetExceptionCode());
    }
}

static void checks(void)
{
    static ULONG sd[1024];
    ULONG n = 0;
    /* (Named, as the runtime's: an unnamed event has no owner.) */
    HANDLE unnamed = CreateEventA(NULL, TRUE, FALSE, NULL), e = CreateEventA(NULL, TRUE, FALSE, "otw-imp2210");
    HANDLE t = own_token(SecurityImpersonation, TOKEN_QUERY), other;
    SECURITY_DESCRIPTOR own;
    ACL empty;
    BYTE owner[128];
    LONG status = query_sd(unnamed, ALL_INFO, sd, sizeof sd, &n);
    printf("unnamed-event-sd status=0x%08lx owner=%d group=%d dacl=%d\n", (unsigned long)status, sd[1] != 0, sd[2] != 0, sd[4] != 0);
    ask("unnamed-event", sd, t, EVENT_MODIFY_STATE, 64, 1);
    status = query_sd(e, ALL_INFO, NULL, 0, &n);
    printf("event-sd size status=0x%08lx some=%d\n", (unsigned long)status, n > 0);
    status = query_sd(e, ALL_INFO, sd, sizeof sd, &n);
    printf("event-sd status=0x%08lx owner=%d group=%d dacl=%d\n", (unsigned long)status, sd[1] != 0, sd[2] != 0, sd[4] != 0);
    ask("modify", sd, t, EVENT_MODIFY_STATE, 64, 1);
    ask("both", sd, t, EVENT_MODIFY_STATE | EVENT_QUERY_STATE, 64, 1);
    ask("nothing", sd, t, 0, 64, 1);
    ask("maximum", sd, t, MAXIMUM_ALLOWED, 64, 1);
    ask("generic", sd, t, GENERIC_READ, 64, 1);
    ask("len20", sd, t, EVENT_MODIFY_STATE, 20, 1);
    ask("len19", sd, t, EVENT_MODIFY_STATE, 19, 1);
    ask("len8", sd, t, EVENT_MODIFY_STATE, 8, 1);
    ask("len0", sd, t, EVENT_MODIFY_STATE, 0, 1);
    ask("no-set", sd, t, EVENT_MODIFY_STATE, 0, 0);
    ask("no-sd", NULL, t, EVENT_MODIFY_STATE, 64, 1);
    other = own_token(-1, TOKEN_QUERY);
    ask("primary-token", sd, other, EVENT_MODIFY_STATE, 64, 1);
    CloseHandle(other);
    other = own_token(SecurityIdentification, TOKEN_QUERY);
    ask("identification-token", sd, other, EVENT_MODIFY_STATE, 64, 1);
    CloseHandle(other);
    other = own_token(SecurityAnonymous, TOKEN_QUERY);
    ask("anonymous-token", sd, other, EVENT_MODIFY_STATE, 64, 1);
    CloseHandle(other);
    other = own_token(SecurityImpersonation, TOKEN_IMPERSONATE);
    ask("token-no-query", sd, other, EVENT_MODIFY_STATE, 64, 1);
    CloseHandle(other);
    ask("event-as-token", sd, e, EVENT_MODIFY_STATE, 64, 1);
    ask("null-token", sd, NULL, EVENT_MODIFY_STATE, 64, 1);
    /* No owner and no group; then the two; no DACL, a NULL and an empty one. */
    InitializeSecurityDescriptor(&own, SECURITY_DESCRIPTOR_REVISION);
    ask("sd-no-owner", &own, t, EVENT_MODIFY_STATE, 64, 1);
    {
        HANDLE p;
        DWORD len;
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &p);
        GetTokenInformation(p, TokenUser, owner, sizeof owner, &len);
        CloseHandle(p);
    }
    SetSecurityDescriptorOwner(&own, ((TOKEN_USER *)owner)->User.Sid, FALSE);
    ask("sd-no-group", &own, t, EVENT_MODIFY_STATE, 64, 1);
    SetSecurityDescriptorGroup(&own, ((TOKEN_USER *)owner)->User.Sid, FALSE);
    ask("sd-no-dacl", &own, t, EVENT_MODIFY_STATE, 64, 1);
    SetSecurityDescriptorDacl(&own, TRUE, NULL, FALSE);
    ask("sd-null-dacl", &own, t, EVENT_MODIFY_STATE, 64, 1);
    InitializeAcl(&empty, sizeof empty, ACL_REVISION);
    SetSecurityDescriptorDacl(&own, TRUE, &empty, FALSE);
    ask("sd-empty-dacl", &own, t, EVENT_MODIFY_STATE, 64, 1);
    ask("sd-empty-dacl-owner-right", &own, t, READ_CONTROL, 64, 1);
}

/* The runtime's pty master: a thread answers requests on the control pipe
 * until its own process asks it to end; the closer asks, then closes. */
static HANDLE ctl;
static DWORD WINAPI master(LPVOID arg)
{
    int go = 1, turns = 0;
    (void)arg;
    while (go && (ConnectNamedPipe(ctl, NULL) || GetLastError() == ERROR_PIPE_CONNECTED)) {
        DWORD req = 0, n, pid = 0;
        turns++;
        ReadFile(ctl, &req, 4, &n, NULL);
        GetNamedPipeClientProcessId(ctl, &pid);
        if (ImpersonateNamedPipeClient(ctl)) {
            RevertToSelf();
            go = !(req == 2 && pid == GetCurrentProcessId());
        }
        WriteFile(ctl, &req, 4, &n, NULL);
        FlushFileBuffers(ctl);
        DisconnectNamedPipe(ctl);
    }
    return turns;
}

static void session(void)
{
    DWORD req = 1, repl = 0, n = 0, code = 0;
    BOOL ret;
    HANDLE t;
    ctl = server(PIPE_ACCESS_DUPLEX, PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE);
    t = CreateThread(NULL, 0, master, NULL, 0, NULL);
    Sleep(200);
    ret = CallNamedPipeA(pipe_name, &req, 4, &repl, 4, &n, 500);
    printf("session call=%d reply=%lu read=%lu\n", ret, repl, n);
    Sleep(200);
    req = 2;
    ret = CallNamedPipeA(pipe_name, &req, 4, &repl, 4, &n, 500);
    printf("session end=%d reply=%lu read=%lu\n", ret, repl, n);
    ret = CloseHandle(ctl);
    printf("session close=%d wait=%lu", ret, WaitForSingleObject(t, 5000));
    GetExitCodeThread(t, &code);
    printf(" turns=%lu\n", code);
}

int main(void)
{
    HMODULE nt = GetModuleHandleW(L"ntdll.dll");
    setvbuf(stdout, NULL, _IONBF, 0);
    check = (check_fn)GetProcAddress(nt, "NtAccessCheck");
    query_sd = (query_fn)GetProcAddress(nt, "NtQuerySecurityObject");
    printf("arch %d found %d %d\n", (int)(sizeof(void *) * 8), check != NULL, query_sd != NULL);
    level("byte", PIPE_TYPE_BYTE, 0);
    level("message", PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE, 0);
    level("anonymous", PIPE_TYPE_BYTE, SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS);
    level("identification", PIPE_TYPE_BYTE, SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION);
    level("impersonation", PIPE_TYPE_BYTE, SECURITY_SQOS_PRESENT | SECURITY_IMPERSONATION);
    level("delegation", PIPE_TYPE_BYTE, SECURITY_SQOS_PRESENT | SECURITY_DELEGATION);
    next_client();
    kinds();
    fsctl = (fsctl_fn)GetProcAddress(nt, "NtFsControlFile");
    controls();
    checks();
    session();
    return 0;
}
