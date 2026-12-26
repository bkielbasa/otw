// What Windows answers a named pipe's client that opens it too early or
// too late, a server that asks for one instance too many, and a process
// that ends while its threads wait (#2382):
//
//   pipe2382 open      CreateFile, NtOpenFile, NtCreateFile, WaitNamedPipe
//                      and CallNamedPipe of a name no pipe has, of a pipe
//                      that listens, whose only instance is connected, whose
//                      client closed, that was disconnected and whose server
//                      closed; ConnectNamedPipe in each of those states
//   pipe2382 ov        an overlapped ConnectNamedPipe: before a client, with
//                      one there, after it closed, cancelled
//   pipe2382 inst      CreateNamedPipe: no name, a name that is no pipe's,
//                      the instance counts, and a second instance that
//                      differs from the first
//   pipe2382 call      CallNamedPipe and TransactNamedPipe against a thread
//                      that serves a message pipe
//   pipe2382 exits     a process whose main thread returns, calls
//                      ExitProcess or ExitThread while another thread waits
//                      in a console read, a pipe read, ConnectNamedPipe,
//                      WaitNamedPipe or on an event: whether it ends, and
//                      its exit code
//   pipe2382 ctrl      GenerateConsoleCtrlEvent (Ctrl+C, Ctrl+Break; group 0,
//                      the child's id, an id nothing has) and a child
//                      process made with and without
//                      CREATE_NEW_PROCESS_GROUP that left the Ctrl+C
//                      handling alone, turned it on, turned it off or set a
//                      handler: which processes got the event and how the
//                      child ended (in a console of its own)
//   pipe2382 ctrl2     who gets a Ctrl+Break sent to the id of a process of
//                      the console that leads no group: by itself, by its
//                      parent, by a sibling
//
// Every call that may wait runs on a thread of its own; one that does not
// come back in time prints `waits`. A watchdog ends a section that stalls
// (exit 3). Each line: `SECTION case: values`.
//
//   cl /nologo /W3 /MT pipe2382.c
#include <windows.h>
#include <winternl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static DWORD watchdog_ms = 60000;

static DWORD WINAPI watchdog(void *unused) {
    (void)unused;
    Sleep(watchdog_ms);
    printf("watchdog\n");
    fflush(stdout);
    ExitProcess(3);
}

static int serial;

static void new_name(char *name) {
    sprintf(name, "\\\\.\\pipe\\otw-pipe2382-%lu-%d", GetCurrentProcessId(), ++serial);
}

// ── A call on a thread of its own ──

enum { K_WAIT, K_CONNECT, K_CREATE, K_CALL, K_READ, K_READCONSOLE, K_EVENT };

typedef struct {
    int kind;
    const char *name;
    HANDLE h;
    DWORD arg;
    volatile LONG begun;
    BOOL ok;
    DWORD error;
    DWORD count;
    HANDLE made;
    char out[64];
} Call;

static DWORD WINAPI run_call(void *param) {
    Call *c = (Call *)param;
    char in[4] = "abc";
    SetLastError(0xDEAD);
    InterlockedExchange(&c->begun, 1);
    switch (c->kind) {
    case K_WAIT:
        c->ok = WaitNamedPipeA(c->name, c->arg);
        break;
    case K_CONNECT:
        c->ok = ConnectNamedPipe(c->h, NULL);
        break;
    case K_CREATE:
        c->made = CreateFileA(c->name, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
        c->ok = c->made != INVALID_HANDLE_VALUE;
        break;
    case K_CALL:
        c->count = 0xAAAA;
        c->ok = CallNamedPipeA(c->name, in, 3, c->out, c->arg, &c->count, 200);
        break;
    case K_READ:
        c->count = 0xAAAA;
        c->ok = ReadFile(c->h, c->out, 16, &c->count, NULL);
        break;
    case K_READCONSOLE:
        c->count = 0xAAAA;
        c->ok = ReadConsoleA(c->h, c->out, 16, &c->count, NULL);
        break;
    case K_EVENT:
        c->ok = WaitForSingleObject(c->h, INFINITE) == WAIT_OBJECT_0;
        break;
    }
    c->error = GetLastError();
    return 0;
}

// (Never freed: a call that waits on outlives the one who made it.)
static Call *new_call(int kind) {
    Call *c = (Call *)calloc(1, sizeof(Call));
    c->kind = kind;
    return c;
}

static HANDLE begin(Call *c) {
    HANDLE t;
    c->begun = 0;
    t = CreateThread(NULL, 0, run_call, c, 0, NULL);
    while (!c->begun)
        Sleep(1);
    return t;
}

// Whether the call came back within `ms`.
static int ended(HANDLE t, DWORD ms) {
    return WaitForSingleObject(t, ms) == WAIT_OBJECT_0;
}

static void print_call(const char *label, Call *c) {
    printf("%s: %d error %lu\n", label, c->ok, c->error);
    fflush(stdout);
}

// The call, given `ms` to come back; when it does not: `waits`, and it is
// cancelled (CancelSynchronousIo), its end printed as `LABEL cancelled`.
static void timed(const char *label, Call *c, DWORD ms) {
    HANDLE t = begin(c);
    if (ended(t, ms)) {
        print_call(label, c);
    } else {
        BOOL cancelled;
        printf("%s: waits\n", label);
        cancelled = CancelSynchronousIo(t);
        if (ended(t, 3000))
            printf("%s cancelled: %d, %d error %lu\n", label, cancelled, c->ok, c->error);
        else
            printf("%s cancelled: %d, waits on\n", label, cancelled);
        fflush(stdout);
    }
    CloseHandle(t);
}

static void wait_pipe(const char *state, const char *name) {
    static const DWORD timeouts[3] = {0, 1, NMPWAIT_WAIT_FOREVER};
    static const char *shown[3] = {"default", "1 ms", "for ever"};
    int i;
    for (i = 0; i < 3; i++) {
        Call *c = new_call(K_WAIT);
        char label[96];
        c->name = name;
        c->arg = timeouts[i];
        sprintf(label, "open %s WaitNamedPipeA %s", state, shown[i]);
        timed(label, c, 1500);
    }
}

// ── NtOpenFile and NtCreateFile of the pipe's name ──

typedef NTSTATUS(NTAPI *NtOpenFileFn)(HANDLE *, ACCESS_MASK, OBJECT_ATTRIBUTES *, IO_STATUS_BLOCK *, ULONG, ULONG);
typedef NTSTATUS(NTAPI *NtCreateFileFn)(HANDLE *, ACCESS_MASK, OBJECT_ATTRIBUTES *, IO_STATUS_BLOCK *, LARGE_INTEGER *, ULONG, ULONG, ULONG, ULONG, void *, ULONG);

static void nt_opens(const char *state, const char *name) {
    HMODULE ntdll = GetModuleHandleA("ntdll.dll");
    NtOpenFileFn open_file = (NtOpenFileFn)GetProcAddress(ntdll, "NtOpenFile");
    NtCreateFileFn create_file = (NtCreateFileFn)GetProcAddress(ntdll, "NtCreateFile");
    WCHAR path[128];
    UNICODE_STRING text;
    OBJECT_ATTRIBUTES attributes;
    IO_STATUS_BLOCK io;
    HANDLE h;
    NTSTATUS status;
    int n;
    // \\.\pipe\NAME as the object manager's \??\pipe\NAME.
    n = swprintf(path, 128, L"\\??\\pipe\\%hs", name + 9);
    text.Buffer = path;
    text.Length = (USHORT)(n * sizeof(WCHAR));
    text.MaximumLength = (USHORT)(text.Length + sizeof(WCHAR));
    memset(&attributes, 0, sizeof attributes);
    attributes.Length = sizeof attributes;
    attributes.ObjectName = &text;
    attributes.Attributes = 0x40; // OBJ_CASE_INSENSITIVE

    h = (HANDLE)(ULONG_PTR)0xAAAA;
    memset(&io, 0x55, sizeof io);
    // FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_SYNCHRONOUS_IO_NONALERT
    status = open_file(&h, GENERIC_READ | GENERIC_WRITE | SYNCHRONIZE, &attributes, &io, 3, 0x20);
    printf("open %s NtOpenFile: status %08lX handle %s information %lX\n", state, (unsigned long)status, h == (HANDLE)(ULONG_PTR)0xAAAA ? "untouched" : h ? "set" : "0",
           (unsigned long)(io.Information & 0xFFFFFFFF));
    if (status == 0)
        CloseHandle(h);
    h = (HANDLE)(ULONG_PTR)0xAAAA;
    memset(&io, 0x55, sizeof io);
    // FILE_OPEN (1)
    status = create_file(&h, GENERIC_READ | GENERIC_WRITE | SYNCHRONIZE, &attributes, &io, NULL, 0, 3, 1, 0x20, NULL, 0);
    printf("open %s NtCreateFile: status %08lX handle %s information %lX\n", state, (unsigned long)status, h == (HANDLE)(ULONG_PTR)0xAAAA ? "untouched" : h ? "set" : "0",
           (unsigned long)(io.Information & 0xFFFFFFFF));
    if (status == 0)
        CloseHandle(h);
    fflush(stdout);
}

static HANDLE client_open(const char *label, const char *name) {
    HANDLE h;
    SetLastError(0xDEAD);
    h = CreateFileA(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    printf("%s: %d error %lu\n", label, h != INVALID_HANDLE_VALUE, GetLastError());
    fflush(stdout);
    return h;
}

static void connect_now(const char *label, HANDLE server) {
    Call *c = new_call(K_CONNECT);
    c->h = server;
    timed(label, c, 1500);
}

static void call_pipe(const char *label, const char *name, DWORD out_size) {
    Call *c = new_call(K_CALL);
    HANDLE t;
    c->name = name;
    c->arg = out_size;
    t = begin(c);
    if (ended(t, 4000))
        printf("%s: %d error %lu count %lX bytes '%s'\n", label, c->ok, c->error, c->count, c->out);
    else
        printf("%s: waits\n", label);
    fflush(stdout);
    CloseHandle(t);
}

static void section_open(void) {
    char name[96];
    HANDLE server, client, client2, t;
    Call connect = {K_CONNECT};
    char buffer[16];
    DWORD count;
    BOOL ok;
    new_name(name);

    client_open("open none CreateFileA", name);
    nt_opens("none", name);
    wait_pipe("none", name);
    call_pipe("open none CallNamedPipeA", name, 16);

    SetLastError(0xDEAD);
    server = CreateNamedPipeA(name, PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE | PIPE_WAIT, 1, 1024, 1024, 0, NULL);
    printf("open create: %d error %lu\n", server != INVALID_HANDLE_VALUE, GetLastError());
    wait_pipe("listening", name);
    client = client_open("open listening CreateFileA", name);

    // Its only instance has its client.
    wait_pipe("connected", name);
    client_open("open connected CreateFileA", name);
    nt_opens("connected", name);
    connect_now("open connected ConnectNamedPipe", server);
    connect_now("open connected ConnectNamedPipe again", server);

    CloseHandle(client);
    connect_now("open client closed ConnectNamedPipe", server);
    connect_now("open client closed ConnectNamedPipe again", server);
    client_open("open client closed CreateFileA", name);
    wait_pipe("client closed", name);

    SetLastError(0xDEAD);
    ok = DisconnectNamedPipe(server);
    printf("open DisconnectNamedPipe: %d error %lu\n", ok, GetLastError());
    client_open("open disconnected CreateFileA", name);
    nt_opens("disconnected", name);
    wait_pipe("disconnected", name);
    SetLastError(0xDEAD);
    ok = DisconnectNamedPipe(server);
    printf("open DisconnectNamedPipe again: %d error %lu\n", ok, GetLastError());

    // A blocking ConnectNamedPipe, then the client.
    connect.h = server;
    t = begin(&connect);
    printf("open reconnect ConnectNamedPipe before the client: %s\n", ended(t, 500) ? "came back" : "waits");
    wait_pipe("reconnecting", name);
    client = client_open("open reconnecting CreateFileA", name);
    if (ended(t, 3000))
        print_call("open reconnect ConnectNamedPipe", &connect);
    else
        printf("open reconnect ConnectNamedPipe: waits on\n");
    CloseHandle(t);
    count = 0xAAAA;
    SetLastError(0xDEAD);
    ok = WriteFile(client, "abc", 3, &count, NULL);
    printf("open reconnected client WriteFile: %d error %lu count %lX\n", ok, GetLastError(), count);
    count = 0xAAAA;
    memset(buffer, 0, sizeof buffer);
    SetLastError(0xDEAD);
    ok = ReadFile(server, buffer, sizeof buffer - 1, &count, NULL);
    printf("open reconnected server ReadFile: %d error %lu count %lX bytes '%s'\n", ok, GetLastError(), count, buffer);
    connect_now("open reconnected ConnectNamedPipe", server);

    // The client came before a ConnectNamedPipe (a new instance of
    // another name).
    {
        char other[96];
        HANDLE second;
        new_name(other);
        second = CreateNamedPipeA(other, PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE | PIPE_WAIT, 1, 1024, 1024, 0, NULL);
        client2 = client_open("open early client CreateFileA", other);
        connect_now("open early client ConnectNamedPipe", second);
        CloseHandle(client2);
        CloseHandle(second);
        client_open("open both closed CreateFileA", other);
    }

    // The server closes; its client stays.
    CloseHandle(server);
    client_open("open server closed CreateFileA", name);
    nt_opens("server closed", name);
    wait_pipe("server closed", name);
    count = 0xAAAA;
    SetLastError(0xDEAD);
    ok = ReadFile(client, buffer, sizeof buffer, &count, NULL);
    printf("open server closed client ReadFile: %d error %lu count %lX\n", ok, GetLastError(), count);
    count = 0xAAAA;
    SetLastError(0xDEAD);
    ok = WriteFile(client, "abc", 3, &count, NULL);
    printf("open server closed client WriteFile: %d error %lu count %lX\n", ok, GetLastError(), count);
    CloseHandle(client);

    // A new server of the name its last client still... has closed: free.
    SetLastError(0xDEAD);
    server = CreateNamedPipeA(name, PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE | PIPE_WAIT, 1, 1024, 1024, 0, NULL);
    printf("open create again: %d error %lu\n", server != INVALID_HANDLE_VALUE, GetLastError());
    CloseHandle(server);
}

// ── Overlapped ConnectNamedPipe ──

static void ov_connect(const char *label, HANDLE server, OVERLAPPED *ov, int event_set_before) {
    BOOL ok;
    DWORD error, count = 0xAAAA, result_error;
    BOOL result;
    if (event_set_before)
        SetEvent(ov->hEvent);
    else
        ResetEvent(ov->hEvent);
    ov->Internal = 0x5555;
    ov->InternalHigh = 0x5555;
    SetLastError(0xDEAD);
    ok = ConnectNamedPipe(server, ov);
    error = GetLastError();
    printf("%s: %d error %lu event %d (was %d) internal %lX\n", label, ok, error, WaitForSingleObject(ov->hEvent, 0) == WAIT_OBJECT_0, event_set_before,
           (unsigned long)(ov->Internal & 0xFFFFFFFF));
    SetLastError(0xDEAD);
    result = GetOverlappedResult(server, ov, &count, FALSE);
    result_error = GetLastError();
    printf("%s GetOverlappedResult: %d error %lu count %lX\n", label, result, result_error, count);
    fflush(stdout);
}

static void ov_result(const char *label, HANDLE server, OVERLAPPED *ov) {
    DWORD count = 0xAAAA, error;
    BOOL result;
    DWORD waited = WaitForSingleObject(ov->hEvent, 2000);
    SetLastError(0xDEAD);
    result = GetOverlappedResult(server, ov, &count, FALSE);
    error = GetLastError();
    printf("%s: event %d, GetOverlappedResult %d error %lu count %lX internal %lX\n", label, waited == WAIT_OBJECT_0, result, error, count, (unsigned long)(ov->Internal & 0xFFFFFFFF));
    fflush(stdout);
}

static void section_ov(void) {
    char name[96];
    HANDLE server, client;
    OVERLAPPED ov;
    BOOL ok;
    new_name(name);
    memset(&ov, 0, sizeof ov);
    ov.hEvent = CreateEventA(NULL, TRUE, FALSE, NULL);
    server = CreateNamedPipeA(name, PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, PIPE_TYPE_BYTE | PIPE_WAIT, 1, 1024, 1024, 0, NULL);
    printf("ov create: %d error %lu\n", server != INVALID_HANDLE_VALUE, GetLastError());

    // Nobody there: pending; the event it was given set is reset.
    ov_connect("ov listening ConnectNamedPipe", server, &ov, 1);
    client = client_open("ov listening CreateFileA", name);
    ov_result("ov listening then the client", server, &ov);

    ov_connect("ov connected ConnectNamedPipe", server, &ov, 0);
    ov_connect("ov connected ConnectNamedPipe event set", server, &ov, 1);
    CloseHandle(client);
    ov_connect("ov client closed ConnectNamedPipe", server, &ov, 0);
    SetLastError(0xDEAD);
    ok = DisconnectNamedPipe(server);
    printf("ov DisconnectNamedPipe: %d error %lu\n", ok, GetLastError());

    // Pending again, then cancelled.
    ov_connect("ov disconnected ConnectNamedPipe", server, &ov, 0);
    SetLastError(0xDEAD);
    ok = CancelIo(server);
    printf("ov CancelIo: %d error %lu\n", ok, GetLastError());
    ov_result("ov cancelled", server, &ov);
    client_open("ov cancelled CreateFileA", name);

    // Pending, then the client; the client came first on the next.
    ov_connect("ov again ConnectNamedPipe", server, &ov, 0);
    client = client_open("ov again CreateFileA", name);
    ov_result("ov again then the client", server, &ov);
    CloseHandle(client);
    DisconnectNamedPipe(server);
    client = client_open("ov not listening CreateFileA", name);

    // Pending, and the server end closes.
    ov_connect("ov last ConnectNamedPipe", server, &ov, 0);
    CloseHandle(server);
    printf("ov closed while pending: event %d internal %lX\n", WaitForSingleObject(ov.hEvent, 1000) == WAIT_OBJECT_0, (unsigned long)(ov.Internal & 0xFFFFFFFF));

    // An early client, then the overlapped ConnectNamedPipe.
    new_name(name);
    server = CreateNamedPipeA(name, PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, PIPE_TYPE_BYTE | PIPE_WAIT, 1, 1024, 1024, 0, NULL);
    client = client_open("ov early client CreateFileA", name);
    ov_connect("ov early client ConnectNamedPipe", server, &ov, 0);
    ov_connect("ov early client ConnectNamedPipe event set", server, &ov, 1);
    CloseHandle(client);
    CloseHandle(server);
}

// ── CreateNamedPipe's arguments ──

static HANDLE make(const char *label, const char *name, DWORD open, DWORD mode, DWORD instances, DWORD out_size, DWORD in_size, DWORD timeout) {
    HANDLE h;
    SetLastError(0xDEAD);
    h = CreateNamedPipeA(name, open, mode, instances, out_size, in_size, timeout, NULL);
    printf("%s: %d error %lu\n", label, h != INVALID_HANDLE_VALUE && h != NULL, GetLastError());
    fflush(stdout);
    return h;
}

// A first instance (duplex, byte type, up to 4, 1024 bytes each way) and a
// second one with other arguments.
static void second(const char *what, DWORD first_open, DWORD first_mode, DWORD open, DWORD mode, DWORD instances, DWORD out_size, DWORD in_size, DWORD timeout) {
    char name[96], label[96];
    HANDLE a, b;
    new_name(name);
    a = CreateNamedPipeA(name, first_open, first_mode, 4, 1024, 1024, 100, NULL);
    sprintf(label, "inst second %s", what);
    b = make(label, name, open, mode, instances, out_size, in_size, timeout);
    if (b != INVALID_HANDLE_VALUE) {
        DWORD flags = 0xAAAA, out = 0xAAAA, in = 0xAAAA, max = 0xAAAA;
        BOOL ok = GetNamedPipeInfo(b, &flags, &out, &in, &max);
        printf("inst second %s info: %d flags %lX out %lu in %lu instances %lu\n", what, ok, flags, out, in, max);
        CloseHandle(b);
    }
    CloseHandle(a);
}

static void section_inst(void) {
    char name[96];
    HANDLE a, b, c, client;
    const DWORD duplex = PIPE_ACCESS_DUPLEX;

    make("inst no name", NULL, duplex, 0, 1, 1024, 1024, 0);
    make("inst empty name", "", duplex, 0, 1, 1024, 1024, 0);
    make("inst a name that is no pipe's", "not a named pipe", duplex, 0, 1, 1024, 1024, 0);
    make("inst the pipes' folder alone", "\\\\.\\pipe\\", duplex, 0, 1, 1024, 1024, 0);
    new_name(name);
    make("inst no instances", name, duplex, 0, 0, 1024, 1024, 0);
    new_name(name);
    make("inst 256 instances", name, duplex, 0, 256, 1024, 1024, 0);
    new_name(name);
    a = make("inst 255 instances", name, duplex, 0, PIPE_UNLIMITED_INSTANCES, 1024, 1024, 0);
    CloseHandle(a);
    new_name(name);
    make("inst no access", name, 0, 0, 1, 1024, 1024, 0);
    new_name(name);
    a = make("inst sizes 0", name, duplex, 0, 1, 0, 0, 0);
    CloseHandle(a);

    // One instance allowed.
    new_name(name);
    a = make("inst one of 1", name, duplex, 0, 1, 1024, 1024, 0);
    make("inst two of 1", name, duplex, 0, 1, 1024, 1024, 0);
    make("inst two of 1 asking for 2", name, duplex, 0, 2, 1024, 1024, 0);
    make("inst two of 1, inbound", name, PIPE_ACCESS_INBOUND, 0, 1, 1024, 1024, 0);
    make("inst two of 1, first instance flag", name, duplex | FILE_FLAG_FIRST_PIPE_INSTANCE, 0, 1, 1024, 1024, 0);
    client = client_open("inst one of 1 client", name);
    make("inst two of 1, the first connected", name, duplex, 0, 1, 1024, 1024, 0);
    CloseHandle(a);
    // (Its client still open.)
    a = make("inst one of 1 again, the old client open", name, duplex, 0, 1, 1024, 1024, 0);
    CloseHandle(client);
    CloseHandle(a);

    // Two allowed.
    new_name(name);
    a = make("inst one of 2", name, duplex, 0, 2, 1024, 1024, 0);
    b = make("inst two of 2", name, duplex, 0, 2, 1024, 1024, 0);
    make("inst three of 2", name, duplex, 0, 2, 1024, 1024, 0);
    make("inst three of 2 asking for 3", name, duplex, 0, 3, 1024, 1024, 0);
    CloseHandle(b);
    c = make("inst two of 2 again", name, duplex, 0, 2, 1024, 1024, 0);
    CloseHandle(c);
    CloseHandle(a);

    // The second differs from the first.
    second("the same", duplex, 0, duplex, 0, 4, 1024, 1024, 100);
    second("asking for 1", duplex, 0, duplex, 0, 1, 1024, 1024, 100);
    second("asking for 2", duplex, 0, duplex, 0, 2, 1024, 1024, 100);
    second("asking for 8", duplex, 0, duplex, 0, 8, 1024, 1024, 100);
    second("asking for 255", duplex, 0, duplex, 0, 255, 1024, 1024, 100);
    second("asking for 0", duplex, 0, duplex, 0, 0, 1024, 1024, 100);
    second("inbound of duplex", duplex, 0, PIPE_ACCESS_INBOUND, 0, 4, 1024, 1024, 100);
    second("outbound of duplex", duplex, 0, PIPE_ACCESS_OUTBOUND, 0, 4, 1024, 1024, 100);
    second("duplex of inbound", PIPE_ACCESS_INBOUND, 0, duplex, 0, 4, 1024, 1024, 100);
    second("outbound of inbound", PIPE_ACCESS_INBOUND, 0, PIPE_ACCESS_OUTBOUND, 0, 4, 1024, 1024, 100);
    second("message type of byte", duplex, 0, duplex, PIPE_TYPE_MESSAGE, 4, 1024, 1024, 100);
    second("byte type of message", duplex, PIPE_TYPE_MESSAGE, duplex, 0, 4, 1024, 1024, 100);
    second("message read mode of message", duplex, PIPE_TYPE_MESSAGE, duplex, PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE, 4, 1024, 1024, 100);
    second("no wait", duplex, 0, duplex, PIPE_NOWAIT, 4, 1024, 1024, 100);
    second("overlapped", duplex, 0, duplex | FILE_FLAG_OVERLAPPED, 0, 4, 1024, 1024, 100);
    second("other sizes", duplex, 0, duplex, 0, 4, 100, 5000, 100);
    second("other timeout", duplex, 0, duplex, 0, 4, 1024, 1024, 7000);
    second("first instance flag", duplex, 0, duplex | FILE_FLAG_FIRST_PIPE_INSTANCE, 0, 4, 1024, 1024, 100);
    second("reject remote clients", duplex, 0, duplex, PIPE_REJECT_REMOTE_CLIENTS, 4, 1024, 1024, 100);
}

// ── CallNamedPipe and TransactNamedPipe ──

typedef struct {
    HANDLE pipe;
    int rounds;
    int reply_twice;
} Serve;

// Serves `rounds` clients: reads a message, answers "re:" and it, waits
// for the client to go, disconnects.
static DWORD WINAPI serve(void *param) {
    Serve *s = (Serve *)param;
    int i;
    for (i = 0; i < s->rounds; i++) {
        char in[32], out[48];
        DWORD count = 0, written;
        if (!ConnectNamedPipe(s->pipe, NULL) && GetLastError() != ERROR_PIPE_CONNECTED)
            break;
        for (;;) {
            if (!ReadFile(s->pipe, in, sizeof in - 1, &count, NULL))
                break;
            in[count] = 0;
            sprintf(out, "re:%s", in);
            WriteFile(s->pipe, out, (DWORD)strlen(out), &written, NULL);
        }
        DisconnectNamedPipe(s->pipe);
    }
    return 0;
}

// The serving thread's rounds left are used up by clients that come and
// go, so that its pipe is not closed under a ConnectNamedPipe.
static void let_go(HANDLE thread, const char *name) {
    int i;
    for (i = 0; i < 8 && !ended(thread, 300); i++) {
        HANDLE h = CreateFileA(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
        if (h != INVALID_HANDLE_VALUE)
            CloseHandle(h);
    }
}

static void transact(const char *label, HANDLE client, DWORD out_size) {
    char out[64];
    DWORD count = 0xAAAA;
    BOOL ok;
    memset(out, 0, sizeof out);
    SetLastError(0xDEAD);
    ok = TransactNamedPipe(client, "abc", 3, out, out_size, &count, NULL);
    printf("%s: %d error %lu count %lX bytes '%s'\n", label, ok, GetLastError(), count, out);
    fflush(stdout);
}

static void section_call(void) {
    char name[96];
    Serve s;
    HANDLE thread, client, busy;
    DWORD mode;
    BOOL ok;

    // A message pipe.
    new_name(name);
    s.pipe = CreateNamedPipeA(name, PIPE_ACCESS_DUPLEX, PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT, 1, 1024, 1024, 0, NULL);
    s.rounds = 6;
    thread = CreateThread(NULL, 0, serve, &s, 0, NULL);
    call_pipe("call message CallNamedPipeA", name, 16);
    call_pipe("call message CallNamedPipeA again", name, 16);
    call_pipe("call message CallNamedPipeA, 4 bytes for the answer", name, 4);
    call_pipe("call message CallNamedPipeA, no bytes for the answer", name, 0);

    // TransactNamedPipe of a client in byte read mode, then message's.
    Sleep(200);
    client = client_open("call transact client", name);
    transact("call transact, byte read mode", client, 16);
    mode = PIPE_READMODE_MESSAGE;
    SetLastError(0xDEAD);
    ok = SetNamedPipeHandleState(client, &mode, NULL, NULL);
    printf("call transact SetNamedPipeHandleState: %d error %lu\n", ok, GetLastError());
    transact("call transact, message read mode", client, 16);
    transact("call transact again", client, 16);
    transact("call transact, 4 bytes for the answer", client, 4);
    transact("call transact after the short one", client, 16);
    // Its only instance busy: CallNamedPipe waits its 200 ms.
    call_pipe("call busy CallNamedPipeA", name, 16);
    CloseHandle(client);
    Sleep(200);
    call_pipe("call free again CallNamedPipeA", name, 16);
    let_go(thread, name);
    CloseHandle(s.pipe);

    // A byte pipe.
    new_name(name);
    s.pipe = CreateNamedPipeA(name, PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE | PIPE_WAIT, 1, 1024, 1024, 0, NULL);
    s.rounds = 2;
    thread = CreateThread(NULL, 0, serve, &s, 0, NULL);
    call_pipe("call byte CallNamedPipeA", name, 16);
    Sleep(200);
    client = client_open("call byte transact client", name);
    transact("call byte transact", client, 16);
    CloseHandle(client);
    let_go(thread, name);
    CloseHandle(s.pipe);

    // A pipe whose server never connects or reads: the call's 200 ms.
    new_name(name);
    busy = CreateNamedPipeA(name, PIPE_ACCESS_DUPLEX, PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT, 1, 1024, 1024, 0, NULL);
    call_pipe("call no reader CallNamedPipeA", name, 16);
    CloseHandle(busy);
}

// ── A process that ends while a thread of it waits ──

static Call child_call;

static DWORD WINAPI short_thread(void *unused) {
    (void)unused;
    Sleep(700);
    return 45;
}

// `pipe2382 exitchild KIND HOW`.
static int exit_child(const char *kind, const char *how) {
    char name[96];
    HANDLE server = NULL, client = NULL, thread;
    new_name(name);
    if (!strcmp(kind, "conin") || !strcmp(kind, "conrc")) {
        child_call.kind = !strcmp(kind, "conin") ? K_READ : K_READCONSOLE;
        child_call.h = CreateFileA("CONIN$", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
        if (child_call.h == INVALID_HANDLE_VALUE)
            return 90;
    } else if (!strcmp(kind, "pipe")) {
        server = CreateNamedPipeA(name, PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE | PIPE_WAIT, 1, 1024, 1024, 0, NULL);
        client = CreateFileA(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
        if (server == INVALID_HANDLE_VALUE || client == INVALID_HANDLE_VALUE)
            return 90;
        child_call.kind = K_READ;
        child_call.h = server;
    } else if (!strcmp(kind, "connect")) {
        server = CreateNamedPipeA(name, PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE | PIPE_WAIT, 1, 1024, 1024, 0, NULL);
        if (server == INVALID_HANDLE_VALUE)
            return 90;
        child_call.kind = K_CONNECT;
        child_call.h = server;
    } else if (!strcmp(kind, "waitpipe")) {
        server = CreateNamedPipeA(name, PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE | PIPE_WAIT, 1, 1024, 1024, 0, NULL);
        client = CreateFileA(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
        if (server == INVALID_HANDLE_VALUE || client == INVALID_HANDLE_VALUE)
            return 90;
        child_call.kind = K_WAIT;
        child_call.name = name;
        child_call.arg = NMPWAIT_WAIT_FOREVER;
    } else if (!strcmp(kind, "event")) {
        child_call.kind = K_EVENT;
        child_call.h = CreateEventA(NULL, TRUE, FALSE, NULL);
    } else if (!strcmp(kind, "short")) {
        // A thread that ends by itself with 45, after the main thread.
        thread = CreateThread(NULL, 0, short_thread, NULL, 0, NULL);
        Sleep(100);
        ExitThread(44);
    } else {
        return 91;
    }
    thread = begin(&child_call);
    Sleep(400);
    if (ended(thread, 0))
        return 92; // it did not wait
    if (!strcmp(how, "exit"))
        ExitProcess(42);
    if (!strcmp(how, "terminate"))
        TerminateProcess(GetCurrentProcess(), 43);
    if (!strcmp(how, "thread"))
        ExitThread(44);
    return 41; // "return"
}

static void section_exits(const char *self) {
    static const char *kinds[] = {"conin", "conrc", "pipe", "connect", "waitpipe", "event"};
    static const char *hows[] = {"return", "exit", "terminate", "thread"};
    int k, h;
    for (k = 0; k < 7; k++) {
        for (h = 0; h < 4; h++) {
            char cmd[600];
            STARTUPINFOA si;
            PROCESS_INFORMATION pi;
            DWORD code = 0xAAAA, waited;
            const char *kind = k < 6 ? kinds[k] : "short";
            if (k == 6 && h > 0)
                break;
            // (ExitThread of the main thread: once, with the event.)
            if (h == 3 && strcmp(kind, "event") && strcmp(kind, "conin"))
                continue;
            memset(&si, 0, sizeof si);
            si.cb = sizeof si;
            sprintf(cmd, "\"%s\" exitchild %s %s", self, kind, k < 6 ? hows[h] : "thread");
            if (!CreateProcessA(NULL, cmd, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi)) {
                printf("exits %s %s: not started, error %lu\n", kind, hows[h], GetLastError());
                continue;
            }
            waited = WaitForSingleObject(pi.hProcess, 4000);
            if (waited == WAIT_OBJECT_0) {
                GetExitCodeProcess(pi.hProcess, &code);
                printf("exits %s %s: ended, exit code %lu\n", kind, k < 6 ? hows[h] : "thread", code);
            } else {
                GetExitCodeProcess(pi.hProcess, &code);
                printf("exits %s %s: runs on, exit code %lu\n", kind, k < 6 ? hows[h] : "thread", code);
                TerminateProcess(pi.hProcess, 99);
                WaitForSingleObject(pi.hProcess, 2000);
            }
            fflush(stdout);
            CloseHandle(pi.hThread);
            CloseHandle(pi.hProcess);
        }
    }
}

// ── Ctrl events and a child process ──

static volatile LONG seen[2];

static BOOL WINAPI count_handler(DWORD event) {
    if (event < 2)
        InterlockedIncrement(&seen[event]);
    return TRUE;
}

// `pipe2382 ctrlchild MODE READY`: sets its Ctrl+C handling as MODE says
// (d: left alone; e: SetConsoleCtrlHandler(NULL, FALSE); i: (NULL, TRUE);
// h: a handler that counts and takes the event), says it is ready and
// ends by itself with 7 (+16 for each Ctrl+C its handler saw, +64 for
// each Ctrl+Break).
static int ctrl_child(const char *mode, const char *ready_name, const char *target) {
    HANDLE ready = OpenEventA(EVENT_MODIFY_STATE, FALSE, ready_name);
    if (mode[0] == 'e')
        SetConsoleCtrlHandler(NULL, FALSE);
    if (mode[0] == 'i')
        SetConsoleCtrlHandler(NULL, TRUE);
    if (mode[0] == 'h')
        SetConsoleCtrlHandler(count_handler, TRUE);
    if (!ready)
        return 90;
    if (mode[0] == 't') {
        // The sender: Ctrl+Break to the group `target` names (its own id
        // for 0), +256 when the call fails.
        DWORD to = strtoul(target, NULL, 10);
        BOOL ok;
        SetConsoleCtrlHandler(count_handler, TRUE);
        SetEvent(ready);
        Sleep(300);
        ok = GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, to ? to : GetCurrentProcessId());
        Sleep(800);
        return 7 + 64 * seen[1] + (ok ? 0 : 256);
    }
    SetEvent(ready);
    Sleep(1500);
    return 7 + 16 * seen[0] + 64 * seen[1];
}

static HANDLE ctrl_start(const char *self, HANDLE ready, const char *ready_name, char mode, DWORD target, DWORD flags, DWORD *pid) {
    char cmd[600];
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    sprintf(cmd, "\"%s\" ctrlchild %c %s %lu", self, mode, ready_name, target);
    if (!CreateProcessA(NULL, cmd, NULL, NULL, FALSE, flags, NULL, NULL, &si, &pi)) {
        printf("ctrl2: child not started, error %lu\n", GetLastError());
        return NULL;
    }
    if (WaitForSingleObject(ready, 5000) != WAIT_OBJECT_0)
        printf("ctrl2: the child is not ready\n");
    CloseHandle(pi.hThread);
    *pid = pi.dwProcessId;
    return pi.hProcess;
}

static DWORD ctrl_end(HANDLE process) {
    DWORD code = 0xAAAA;
    if (WaitForSingleObject(process, 4000) == WAIT_OBJECT_0)
        GetExitCodeProcess(process, &code);
    else
        TerminateProcess(process, 99);
    CloseHandle(process);
    return code;
}

// `pipe2382 ctrlhost2`: who gets a Ctrl+Break sent to the id of a process
// of the console that leads no group. Every process counts in a handler
// (a child ends with 7, +0x40 for each Ctrl+Break it saw, +0x100 when its
// own GenerateConsoleCtrlEvent failed).
static void ctrl_host2(const char *self) {
    char ready_name[64];
    HANDLE ready, a, b;
    DWORD pid_a, pid_b, code_a, code_b, error;
    BOOL ok;
    int round;
    sprintf(ready_name, "otw-pipe2382-ready-%lu", GetCurrentProcessId());
    ready = CreateEventA(NULL, FALSE, FALSE, ready_name);
    SetConsoleCtrlHandler(count_handler, TRUE);

    // A child sends to its own id; a sibling watches.
    a = ctrl_start(self, ready, ready_name, 't', 0, 0, &pid_a);
    b = ctrl_start(self, ready, ready_name, 'h', 0, 0, &pid_b);
    code_a = ctrl_end(a);
    code_b = ctrl_end(b);
    printf("ctrl2 a child to its own id: child %lX, its sibling %lX, their parent saw Break %ld\n", code_a, code_b, seen[1]);
    seen[1] = 0;

    // A child sends to its parent's id.
    a = ctrl_start(self, ready, ready_name, 't', GetCurrentProcessId(), 0, &pid_a);
    b = ctrl_start(self, ready, ready_name, 'h', 0, 0, &pid_b);
    code_a = ctrl_end(a);
    code_b = ctrl_end(b);
    printf("ctrl2 a child to its parent's id: child %lX, its sibling %lX, their parent saw Break %ld\n", code_a, code_b, seen[1]);
    seen[1] = 0;

    // A child sends to its sibling's id.
    b = ctrl_start(self, ready, ready_name, 'h', 0, 0, &pid_b);
    a = ctrl_start(self, ready, ready_name, 't', pid_b, 0, &pid_a);
    code_a = ctrl_end(a);
    code_b = ctrl_end(b);
    printf("ctrl2 a child to its sibling's id: child %lX, its sibling %lX, their parent saw Break %ld\n", code_a, code_b, seen[1]);
    seen[1] = 0;

    // The parent sends to one of two children's id, twice.
    a = ctrl_start(self, ready, ready_name, 'h', 0, 0, &pid_a);
    b = ctrl_start(self, ready, ready_name, 'h', 0, 0, &pid_b);
    for (round = 0; round < 2; round++) {
        SetLastError(0xDEAD);
        ok = GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, pid_a);
        error = GetLastError();
        Sleep(300);
        printf("ctrl2 the parent to a child's id, time %d: %d error %lu\n", round + 1, ok, error);
    }
    code_a = ctrl_end(a);
    code_b = ctrl_end(b);
    printf("ctrl2 the parent to a child's id: child %lX, its sibling %lX, their parent saw Break %ld\n", code_a, code_b, seen[1]);
    seen[1] = 0;

    // The parent sends to its own id, and to a group leader's with a
    // sibling outside the group.
    a = ctrl_start(self, ready, ready_name, 'h', 0, 0, &pid_a);
    SetLastError(0xDEAD);
    ok = GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, GetCurrentProcessId());
    error = GetLastError();
    code_a = ctrl_end(a);
    printf("ctrl2 the parent to its own id: %d error %lu, child %lX, the parent saw Break %ld\n", ok, error, code_a, seen[1]);
    seen[1] = 0;
    a = ctrl_start(self, ready, ready_name, 'h', 0, CREATE_NEW_PROCESS_GROUP, &pid_a);
    b = ctrl_start(self, ready, ready_name, 'h', 0, 0, &pid_b);
    SetLastError(0xDEAD);
    ok = GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, pid_a);
    error = GetLastError();
    code_a = ctrl_end(a);
    code_b = ctrl_end(b);
    printf("ctrl2 the parent to a group's leader: %d error %lu, leader %lX, its sibling %lX, their parent saw Break %ld\n", ok, error, code_a, code_b, seen[1]);
    seen[1] = 0;
    // A member of a new group sends to its own (it leads it).
    a = ctrl_start(self, ready, ready_name, 't', 0, CREATE_NEW_PROCESS_GROUP, &pid_a);
    b = ctrl_start(self, ready, ready_name, 'h', 0, 0, &pid_b);
    code_a = ctrl_end(a);
    code_b = ctrl_end(b);
    printf("ctrl2 a leader to its own group: leader %lX, its sibling %lX, their parent saw Break %ld\n", code_a, code_b, seen[1]);
    fflush(stdout);
}

static void ctrl_case(const char *self, HANDLE ready, const char *ready_name, DWORD flags, char mode, DWORD event, int group, int parent_ignores) {
    char cmd[600];
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    DWORD code = 0xAAAA, error, to;
    BOOL ok;
    static const char *groups[3] = {"0", "the child", "nothing's"};
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    sprintf(cmd, "\"%s\" ctrlchild %c %s", self, mode, ready_name);
    if (parent_ignores)
        SetConsoleCtrlHandler(NULL, TRUE);
    ok = CreateProcessA(NULL, cmd, NULL, NULL, FALSE, flags, NULL, NULL, &si, &pi);
    if (parent_ignores)
        SetConsoleCtrlHandler(NULL, FALSE);
    if (!ok) {
        printf("ctrl: child not started, error %lu\n", GetLastError());
        return;
    }
    if (WaitForSingleObject(ready, 5000) != WAIT_OBJECT_0)
        printf("ctrl: the child is not ready\n");
    Sleep(100);
    seen[0] = seen[1] = 0;
    to = group == 0 ? 0 : group == 1 ? pi.dwProcessId : 0x7FFFFFF0;
    SetLastError(0xDEAD);
    ok = GenerateConsoleCtrlEvent(event, to);
    error = GetLastError();
    if (WaitForSingleObject(pi.hProcess, 4000) == WAIT_OBJECT_0)
        GetExitCodeProcess(pi.hProcess, &code);
    else
        TerminateProcess(pi.hProcess, 99);
    Sleep(200);
    printf("ctrl %s child %c%s, %s to group %s: %d error %lu, child ended %lX, sender saw C %ld Break %ld\n", flags ? "new group" : "same group", mode, parent_ignores ? " (parent ignored Ctrl+C)" : "",
           event == CTRL_C_EVENT ? "Ctrl+C" : "Ctrl+Break", groups[group], ok, error, code, seen[0], seen[1]);
    fflush(stdout);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
}

// `pipe2382 ctrlhost`: in a console of its own (the events of group 0
// reach every process of the console).
static void ctrl_host(const char *self) {
    static const char modes[3] = {'d', 'e', 'h'};
    char ready_name[64];
    HANDLE ready;
    int f, m, e, g;
    sprintf(ready_name, "otw-pipe2382-ready-%lu", GetCurrentProcessId());
    ready = CreateEventA(NULL, FALSE, FALSE, ready_name);
    SetConsoleCtrlHandler(count_handler, TRUE);
    for (f = 0; f < 2; f++)
        for (m = 0; m < 3; m++)
            for (e = 0; e < 2; e++)
                for (g = 0; g < 2; g++)
                    ctrl_case(self, ready, ready_name, f ? CREATE_NEW_PROCESS_GROUP : 0, modes[m], e, g, 0);
    ctrl_case(self, ready, ready_name, 0, 'i', CTRL_C_EVENT, 0, 0);
    ctrl_case(self, ready, ready_name, 0, 'i', CTRL_BREAK_EVENT, 0, 0);
    ctrl_case(self, ready, ready_name, 0, 'd', CTRL_C_EVENT, 2, 0);
    ctrl_case(self, ready, ready_name, 0, 'd', CTRL_BREAK_EVENT, 2, 0);
    ctrl_case(self, ready, ready_name, 0, 'd', CTRL_C_EVENT, 0, 1);
    ctrl_case(self, ready, ready_name, 0, 'e', CTRL_C_EVENT, 0, 1);
    ctrl_case(self, ready, ready_name, 0, 'd', CTRL_BREAK_EVENT, 0, 1);
    {
        BOOL ok;
        SetLastError(0xDEAD);
        ok = GenerateConsoleCtrlEvent(2, 0);
        printf("ctrl event 2: %d error %lu\n", ok, GetLastError());
        SetLastError(0xDEAD);
        ok = GenerateConsoleCtrlEvent(7, 0);
        printf("ctrl event 7: %d error %lu\n", ok, GetLastError());
    }
}

// The host, started in a new console with this process's output.
static void section_ctrl(const char *self, const char *host) {
    char cmd[600];
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    DWORD code = 0xAAAA;
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    si.dwFlags = STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW;
    si.wShowWindow = SW_HIDE;
    si.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
    si.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
    si.hStdError = GetStdHandle(STD_ERROR_HANDLE);
    sprintf(cmd, "\"%s\" %s", self, host);
    fflush(stdout);
    if (!CreateProcessA(NULL, cmd, NULL, NULL, TRUE, CREATE_NEW_CONSOLE, NULL, NULL, &si, &pi)) {
        printf("ctrl: host not started, error %lu\n", GetLastError());
        return;
    }
    if (WaitForSingleObject(pi.hProcess, 170000) != WAIT_OBJECT_0) {
        printf("ctrl: the host runs on\n");
        TerminateProcess(pi.hProcess, 99);
    }
    GetExitCodeProcess(pi.hProcess, &code);
    printf("ctrl host ended: %lu\n", code);
}

int main(int argc, char **argv) {
    char self[400];
    const char *section = argc > 1 ? argv[1] : "";
    GetModuleFileNameA(NULL, self, sizeof self);
    if (!strcmp(section, "exitchild") && argc > 3)
        return exit_child(argv[2], argv[3]);
    if (!strcmp(section, "ctrlchild") && argc > 3)
        return ctrl_child(argv[2], argv[3], argc > 4 ? argv[4] : "0");
    if (!strcmp(section, "ctrl") || !strcmp(section, "ctrlhost") || !strcmp(section, "exits"))
        watchdog_ms = 180000;
    CloseHandle(CreateThread(NULL, 0, watchdog, NULL, 0, NULL));
    if (!strcmp(section, "open"))
        section_open();
    else if (!strcmp(section, "ov"))
        section_ov();
    else if (!strcmp(section, "inst"))
        section_inst();
    else if (!strcmp(section, "call"))
        section_call();
    else if (!strcmp(section, "exits"))
        section_exits(self);
    else if (!strcmp(section, "ctrl"))
        section_ctrl(self, "ctrlhost");
    else if (!strcmp(section, "ctrl2"))
        section_ctrl(self, "ctrlhost2");
    else if (!strcmp(section, "ctrlhost"))
        ctrl_host(self);
    else if (!strcmp(section, "ctrlhost2"))
        ctrl_host2(self);
    else {
        printf("usage: pipe2382 open|ov|inst|call|exits|ctrl|ctrl2\n");
        return 2;
    }
    fflush(stdout);
    return 0;
}
