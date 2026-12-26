// What Windows answers where three programs hung on OTW (#2300):
//
//   hang2300 con        file calls on the console's input and output handles
//                       (GetFileSize, SetFilePointer, FlushFileBuffers, ...)
//   hang2300 conread    ReadFile / ReadConsole of the console's input for
//                       no bytes and for more bytes than any buffer has
//   hang2300 pipe N     reads, writes and queries of a named pipe's server
//                       end nobody connected to yet, whose client closed,
//                       and that was disconnected; N: 0 byte type, 1
//                       message type, 2 no-wait, 3 overlapped, 4 the
//                       one-way pipes
//   hang2300 step       (x86 build only) the single-step exception after
//                       the trap flag is set: its address, the context's
//                       Eip, EFlags and Dr6, and what resuming does
//   hang2300 raise      the exception of the one-byte debug trap instruction
//                       (F1) and of `int 1`: its code, address and where the
//                       context goes on
//
// A call that does not come back within 8 seconds prints `blocked` for its
// case and ends the process (exit 3). Each line: `SECTION case: values`.
//
//   cl /nologo /W3 /MT hang2300.c
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static const char *now = "start";

static DWORD WINAPI watchdog(void *unused) {
    (void)unused;
    Sleep(8000);
    printf("%s: blocked\n", now);
    fflush(stdout);
    ExitProcess(3);
}

static void con(void) {
    HANDLE in = CreateFileA("CONIN$", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
    HANDLE out = CreateFileA("CONOUT$", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
    HANDLE handles[2];
    const char *names[2] = {"in", "out"};
    int i;
    handles[0] = in;
    handles[1] = out;
    printf("con open: in=%d out=%d error %lu\n", in != INVALID_HANDLE_VALUE, out != INVALID_HANDLE_VALUE, GetLastError());
    for (i = 0; i < 2; i++) {
        HANDLE h = handles[i];
        DWORD high = 0xAAAA, low, mode = 0xAAAA;
        LARGE_INTEGER size, zero;
        BY_HANDLE_FILE_INFORMATION info;
        BOOL ok;
        zero.QuadPart = 0;
        size.QuadPart = 0x5555;
        SetLastError(0xDEAD);
        printf("con GetFileType %s: %lu error %lu\n", names[i], GetFileType(h), GetLastError());
        SetLastError(0xDEAD);
        low = GetFileSize(h, NULL);
        printf("con GetFileSize %s: %lX error %lu\n", names[i], low, GetLastError());
        SetLastError(0xDEAD);
        low = GetFileSize(h, &high);
        printf("con GetFileSize high %s: %lX high %lX error %lu\n", names[i], low, high, GetLastError());
        SetLastError(0xDEAD);
        ok = GetFileSizeEx(h, &size);
        printf("con GetFileSizeEx %s: %d size %I64X error %lu\n", names[i], ok, size.QuadPart, GetLastError());
        SetLastError(0xDEAD);
        low = SetFilePointer(h, 0, NULL, FILE_CURRENT);
        printf("con SetFilePointer %s: %lX error %lu\n", names[i], low, GetLastError());
        SetLastError(0xDEAD);
        ok = SetFilePointerEx(h, zero, &size, FILE_BEGIN);
        printf("con SetFilePointerEx %s: %d error %lu\n", names[i], ok, GetLastError());
        SetLastError(0xDEAD);
        ok = SetEndOfFile(h);
        printf("con SetEndOfFile %s: %d error %lu\n", names[i], ok, GetLastError());
        SetLastError(0xDEAD);
        ok = FlushFileBuffers(h);
        printf("con FlushFileBuffers %s: %d error %lu\n", names[i], ok, GetLastError());
        SetLastError(0xDEAD);
        ok = GetFileInformationByHandle(h, &info);
        printf("con GetFileInformationByHandle %s: %d error %lu\n", names[i], ok, GetLastError());
        SetLastError(0xDEAD);
        ok = LockFile(h, 0, 0, 1, 0);
        printf("con LockFile %s: %d error %lu\n", names[i], ok, GetLastError());
        SetLastError(0xDEAD);
        ok = GetConsoleMode(h, &mode);
        printf("con GetConsoleMode %s: %d mode %lX error %lu\n", names[i], ok, mode, GetLastError());
    }
}

static void conread(void) {
    HANDLE in = CreateFileA("CONIN$", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
    HANDLE out = CreateFileA("CONOUT$", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
    char buffer[256];
    DWORD count, events = 0xAAAA;
    BOOL ok;
    printf("conread open: in=%d error %lu\n", in != INVALID_HANDLE_VALUE, GetLastError());
    ok = GetNumberOfConsoleInputEvents(in, &events);
    printf("conread events waiting: %d %lu\n", ok, events);

    now = "conread ReadFile huge";
    count = 0xAAAA;
    SetLastError(0xDEAD);
    ok = ReadFile(in, buffer, 0xFFFFFF80, &count, NULL);
    printf("conread ReadFile huge: %d error %lu count %lX\n", ok, GetLastError(), count);
    now = "conread ReadConsoleA huge";
    count = 0xAAAA;
    SetLastError(0xDEAD);
    ok = ReadConsoleA(in, buffer, 0xFFFFFF80, &count, NULL);
    printf("conread ReadConsoleA huge: %d error %lu count %lX\n", ok, GetLastError(), count);
    now = "conread ReadFile from output";
    count = 0xAAAA;
    SetLastError(0xDEAD);
    ok = ReadFile(out, buffer, 16, &count, NULL);
    printf("conread ReadFile from output: %d error %lu count %lX\n", ok, GetLastError(), count);
    now = "conread WriteFile to input";
    count = 0xAAAA;
    SetLastError(0xDEAD);
    ok = WriteFile(in, "x", 1, &count, NULL);
    printf("conread WriteFile to input: %d error %lu count %lX\n", ok, GetLastError(), count);
    now = "conread ReadFile no buffer";
    count = 0xAAAA;
    SetLastError(0xDEAD);
    ok = ReadFile(in, NULL, 16, &count, NULL);
    printf("conread ReadFile no buffer: %d error %lu count %lX\n", ok, GetLastError(), count);
    fflush(stdout);
    // Last: these wait for a line when Windows takes them as reads.
    now = "conread ReadFile no bytes";
    count = 0xAAAA;
    SetLastError(0xDEAD);
    ok = ReadFile(in, buffer, 0, &count, NULL);
    printf("conread ReadFile no bytes: %d error %lu count %lX\n", ok, GetLastError(), count);
    fflush(stdout);
    now = "conread ReadFile 16";
    count = 0xAAAA;
    SetLastError(0xDEAD);
    ok = ReadFile(in, buffer, 16, &count, NULL);
    printf("conread ReadFile 16: %d error %lu count %lX\n", ok, GetLastError(), count);
}

static void pipe_calls(const char *what, HANDLE h, int overlapped) {
    char buffer[64];
    DWORD count, available, left, state, instances;
    OVERLAPPED ov;
    BOOL ok;
    char label[128];

    sprintf(label, "pipe %s WriteFile", what);
    now = label;
    memset(&ov, 0, sizeof ov);
    count = 0xAAAA;
    SetLastError(0xDEAD);
    ok = WriteFile(h, "hello", 5, &count, overlapped ? &ov : NULL);
    printf("pipe %s WriteFile: %d error %lu count %lX\n", what, ok, GetLastError(), count);
    sprintf(label, "pipe %s WriteFile no bytes", what);
    memset(&ov, 0, sizeof ov);
    count = 0xAAAA;
    SetLastError(0xDEAD);
    ok = WriteFile(h, "hello", 0, &count, overlapped ? &ov : NULL);
    printf("pipe %s WriteFile no bytes: %d error %lu count %lX\n", what, ok, GetLastError(), count);
    sprintf(label, "pipe %s ReadFile", what);
    memset(&ov, 0, sizeof ov);
    count = 0xAAAA;
    SetLastError(0xDEAD);
    ok = ReadFile(h, buffer, 32, &count, overlapped ? &ov : NULL);
    printf("pipe %s ReadFile: %d error %lu count %lX\n", what, ok, GetLastError(), count);
    if (overlapped && !ok && GetLastError() == ERROR_IO_PENDING) CancelIo(h);
    sprintf(label, "pipe %s ReadFile no bytes", what);
    memset(&ov, 0, sizeof ov);
    count = 0xAAAA;
    SetLastError(0xDEAD);
    ok = ReadFile(h, buffer, 0, &count, overlapped ? &ov : NULL);
    printf("pipe %s ReadFile no bytes: %d error %lu count %lX\n", what, ok, GetLastError(), count);
    if (overlapped && !ok && GetLastError() == ERROR_IO_PENDING) CancelIo(h);
    sprintf(label, "pipe %s PeekNamedPipe", what);
    count = available = left = 0xAAAA;
    SetLastError(0xDEAD);
    ok = PeekNamedPipe(h, buffer, 32, &count, &available, &left);
    printf("pipe %s PeekNamedPipe: %d error %lu count %lX available %lX left %lX\n", what, ok, GetLastError(), count, available, left);
    sprintf(label, "pipe %s FlushFileBuffers", what);
    SetLastError(0xDEAD);
    ok = FlushFileBuffers(h);
    printf("pipe %s FlushFileBuffers: %d error %lu\n", what, ok, GetLastError());
    state = instances = 0xAAAA;
    SetLastError(0xDEAD);
    ok = GetNamedPipeHandleStateA(h, &state, &instances, NULL, NULL, NULL, 0);
    printf("pipe %s GetNamedPipeHandleState: %d error %lu state %lX instances %lX\n", what, ok, GetLastError(), state, instances);
    SetLastError(0xDEAD);
    printf("pipe %s GetFileSize: %lX error %lu\n", what, GetFileSize(h, NULL), GetLastError());
    fflush(stdout);
}

// `only`: one kind (0 to 3), or 4 for the one-way pipes; each in a
// process of its own, so that one that blocks does not hide the rest.
static void pipes(int only) {
    static const struct {
        const char *what;
        DWORD open, mode;
    } KINDS[] = {
        {"byte", PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE | PIPE_WAIT},
        {"message", PIPE_ACCESS_DUPLEX, PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT},
        {"nowait", PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE | PIPE_NOWAIT},
        {"overlapped", PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED, PIPE_TYPE_BYTE | PIPE_WAIT},
    };
    int i;
    for (i = 0; i < 4; i++) {
        char name[64], label[96];
        HANDLE server, client;
        DWORD count;
        BOOL ok;
        int overlapped = (KINDS[i].open & FILE_FLAG_OVERLAPPED) != 0;
        if (i != only) continue;
        sprintf(name, "\\\\.\\pipe\\otw-hang2300-%d-%lu", i, GetCurrentProcessId());
        server = CreateNamedPipeA(name, KINDS[i].open, KINDS[i].mode, 1, 1024, 1024, 0, NULL);
        printf("pipe %s create: %d error %lu\n", KINDS[i].what, server != INVALID_HANDLE_VALUE, GetLastError());
        sprintf(label, "%s listening", KINDS[i].what);
        pipe_calls(label, server, overlapped);

        client = CreateFileA(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
        printf("pipe %s client: %d error %lu\n", KINDS[i].what, client != INVALID_HANDLE_VALUE, GetLastError());
        count = 0xAAAA;
        SetLastError(0xDEAD);
        ok = WriteFile(client, "abc", 3, &count, NULL);
        printf("pipe %s client WriteFile: %d error %lu count %lX\n", KINDS[i].what, ok, GetLastError(), count);
        CloseHandle(client);
        // The client's three bytes are still there: read them, then ask again.
        sprintf(label, "%s client closed with data", KINDS[i].what);
        pipe_calls(label, server, overlapped);
        sprintf(label, "%s client closed", KINDS[i].what);
        pipe_calls(label, server, overlapped);
        SetLastError(0xDEAD);
        ok = DisconnectNamedPipe(server);
        printf("pipe %s DisconnectNamedPipe: %d error %lu\n", KINDS[i].what, ok, GetLastError());
        sprintf(label, "%s disconnected", KINDS[i].what);
        pipe_calls(label, server, overlapped);
        CloseHandle(server);
    }
    if (only == 4) {
        // A pipe the server may only read, written; one it may only write, read.
        HANDLE inbound = CreateNamedPipeA("\\\\.\\pipe\\otw-hang2300-in", PIPE_ACCESS_INBOUND, PIPE_TYPE_BYTE, 1, 1024, 1024, 0, NULL);
        HANDLE outbound = CreateNamedPipeA("\\\\.\\pipe\\otw-hang2300-out", PIPE_ACCESS_OUTBOUND, PIPE_TYPE_BYTE, 1, 1024, 1024, 0, NULL);
        char buffer[16];
        DWORD count = 0xAAAA;
        BOOL ok;
        SetLastError(0xDEAD);
        ok = WriteFile(inbound, "x", 1, &count, NULL);
        printf("pipe inbound listening WriteFile: %d error %lu count %lX\n", ok, GetLastError(), count);
        count = 0xAAAA;
        SetLastError(0xDEAD);
        ok = ReadFile(outbound, buffer, 1, &count, NULL);
        printf("pipe outbound listening ReadFile: %d error %lu count %lX\n", ok, GetLastError(), count);
    }
}

#ifdef _M_IX86
static int steps;
static LONG CALLBACK on_step(EXCEPTION_POINTERS *e) {
    CONTEXT *c = e->ContextRecord;
    EXCEPTION_RECORD *r = e->ExceptionRecord;
    if (r->ExceptionCode != EXCEPTION_SINGLE_STEP) return EXCEPTION_CONTINUE_SEARCH;
    steps++;
    if (steps > 6) {
        printf("step: more than six\n");
        fflush(stdout);
        ExitProcess(4);
    }
    printf("step %d: code %08lX flags %lX params %lu address=eip %d eip-after-popfd %ld trap %d dr6 %lX dr7 %lX contextflags %lX\n", steps,
           r->ExceptionCode, r->ExceptionFlags, r->NumberParameters, (DWORD)(ULONG_PTR)r->ExceptionAddress == c->Eip,
           (long)(c->Eip - c->Eax), (c->EFlags & 0x100) != 0, c->Dr6, c->Dr7, c->ContextFlags);
    // The second run of the code keeps stepping: the handler sets the trap
    // flag again four times.
    if (c->Ecx == 2 && steps < 5) c->EFlags |= 0x100;
    return EXCEPTION_CONTINUE_EXECUTION;
}

// Sets the trap flag and runs a few one-byte instructions. eax holds the
// address of the instruction after popfd, so the handler can say how far
// past it the exception was raised.
static __declspec(naked) void __cdecl run_step(int again) {
    __asm {
        mov ecx, [esp + 4]
        call here
    here:
        pop eax
        add eax, 13
        pushfd
        or dword ptr [esp], 0x100
        popfd
        nop
        nop
        nop
        nop
        nop
        nop
        ret
    }
}

static void step(void) {
    void *handler = AddVectoredExceptionHandler(1, on_step);
    steps = 0;
    run_step(1);
    printf("step: %d exceptions for one trap flag\n", steps);
    steps = 0;
    run_step(2);
    printf("step: %d exceptions when the handler sets it again four times\n", steps);
    RemoveVectoredExceptionHandler(handler);
}
#else
static void step(void) {
    printf("step: x86 only\n");
}
#endif

// Instructions that raise an exception by themselves, in memory of their
// own: `base` is where they start, base + 8 a `ret`.
static unsigned char *base;
static int raised, step_on;
#ifdef _M_IX86
#define PC(c) ((c)->Eip)
#else
#define PC(c) ((c)->Rip)
#endif
static LONG CALLBACK on_raise(EXCEPTION_POINTERS *e) {
    CONTEXT *c = e->ContextRecord;
    EXCEPTION_RECORD *r = e->ExceptionRecord;
    ULONG_PTR pc = (ULONG_PTR)PC(c);
    if (pc < (ULONG_PTR)base || pc > (ULONG_PTR)base + 16) return EXCEPTION_CONTINUE_SEARCH;
    raised++;
    if (raised > 6) {
        printf("raise: more than six\n");
        fflush(stdout);
        ExitProcess(4);
    }
    printf("raise %d: code %08lX flags %lX params %lu address +%ld pc +%ld trap %d dr6 %lX dr7 %lX\n", raised, r->ExceptionCode,
           r->ExceptionFlags, r->NumberParameters, (long)((ULONG_PTR)r->ExceptionAddress - (ULONG_PTR)base), (long)(pc - (ULONG_PTR)base),
           (c->EFlags & 0x100) != 0, (unsigned long)c->Dr6, (unsigned long)c->Dr7);
    if (r->ExceptionCode != EXCEPTION_SINGLE_STEP) {
        // Not a step: go on at the `ret`.
        PC(c) = (ULONG_PTR)base + 8;
    } else if (step_on && raised == 1) {
        c->EFlags |= 0x100;
    }
    return EXCEPTION_CONTINUE_EXECUTION;
}

static void raise_case(const char *what, const unsigned char *code, int length, int stepping) {
    memset(base, 0x90, 8);
    memcpy(base, code, length);
    base[8] = 0xC3;
    FlushInstructionCache(GetCurrentProcess(), base, 16);
    raised = 0;
    step_on = stepping;
    now = what;
    ((void (*)(void))base)();
    printf("raise %s: %d exceptions\n", what, raised);
}

// `raise`: the one-byte debug trap instruction (F1) and `int 1`, alone and
// with the handler setting the trap flag at the first exception.
static void raises(void) {
    static const unsigned char trap[] = {0xF1}, int1[] = {0xCD, 0x01};
    void *handler = AddVectoredExceptionHandler(1, on_raise);
    base = VirtualAlloc(NULL, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    raise_case("F1", trap, 1, 0);
    raise_case("F1, then the trap flag", trap, 1, 1);
    raise_case("int 1", int1, 2, 0);
    RemoveVectoredExceptionHandler(handler);
}

int main(int argc, char **argv) {
    const char *section = argc > 1 ? argv[1] : "";
    setvbuf(stdout, NULL, _IONBF, 0);
    CreateThread(NULL, 0, watchdog, NULL, 0, NULL);
    if (!strcmp(section, "con")) con();
    else if (!strcmp(section, "conread")) conread();
    else if (!strcmp(section, "pipe")) pipes(argc > 2 ? atoi(argv[2]) : 0);
    else if (!strcmp(section, "step")) step();
    else if (!strcmp(section, "raise")) raises();
    else {
        printf("usage: hang2300 con|conread|pipe|step|raise\n");
        return 2;
    }
    fflush(stdout);
    return 0;
}
