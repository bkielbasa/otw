// Trap instructions and the trap flag (#2301, #2437, #2348): what a
// program's handlers get for CC, CD 03, F1, CD 01, CD 2C and CD 2D in the
// program's image, in memory it allocated and across a page boundary; for
// the trap flag set by popf before each of them, over a call into a system
// DLL and over a `syscall`; and what becomes of the debug registers of a
// context a handler goes on with.
//
//   trap2301 traps         the traps, by place and by what the handler does
//   trap2301 steps         the trap flag
//   trap2301 calls N       the trap flag over a call (one per process)
//   trap2301 debug         debug registers in an exception's context
//   trap2301 order NAME K  one trap with a vectored handler, a __try frame
//                          and the unhandled-exception filter: K 0 all pass
//                          it on, 1 the frame takes it
//   trap2301 bare NAME     one trap and no handler: the exit code
//
// cl /nologo /W3 /MT /EHa- trap2301.c (x86 and x64)
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _M_IX86
#define PC(c) ((c)->Eip)
#define AX(c) ((c)->Eax)
#else
#define PC(c) ((c)->Rip)
#define AX(c) ((c)->Rax)
#endif
#define TF 0x100
#define RF 0x10000
#define DEBUG_BIT 0x10

// What the handler does with an exception, by its number in the case; the
// last one again for those after it.
enum {
    END = 1,       // go on at the code's end
    OVER = 2,      // go on after the trap instruction
    STEP = 4,      // set the trap flag
    RESUME = 8,    // set the resume flag
    ARM = 0x10,    // Dr0 at the trap + 5 and Dr7 1 in the context
    CLEAR = 0x20,  // Dr0 and Dr7 0 in the context
    FAR4 = 0x40,   // Dr0-Dr3 0x42424240.., Dr7 0 in the context
    NODEBUG = 0x80, // CONTEXT_DEBUG_REGISTERS out of ContextFlags
    DEBUG = 0x100, // and into them
    CONT = 0x200,  // go on with NtContinue from the handler
    SELFARM = 0x400,   // SetThreadContext in the handler: as ARM
    SELFCLEAR = 0x800, // SetThreadContext in the handler: as CLEAR
    SIX = 0x1000,  // Dr6 0x4005 in the context
};

typedef LONG(NTAPI *NTCONTINUE)(CONTEXT *, BOOLEAN);

#pragma section(".trap", read, write, execute)
__declspec(allocate(".trap")) static unsigned char image_code[0x3000] = {0};

static unsigned char *trap, *end_at, *lo, *hi;
static int count, length, outside;
static const int *actions;
static int action_count, limit = 8;
static const char *name;
static NTCONTINUE nt_continue;

static void set_debug(ULONG_PTR dr0, ULONG_PTR dr7) {
    CONTEXT c;
    memset(&c, 0, sizeof c);
    c.ContextFlags = CONTEXT_DEBUG_REGISTERS;
    c.Dr0 = dr0;
    c.Dr7 = dr7;
    SetThreadContext(GetCurrentThread(), &c);
}

static void address(const char *what, ULONG_PTR at) {
    if (at >= (ULONG_PTR)lo && at < (ULONG_PTR)hi) printf(" %s %+ld", what, (long)(at - (ULONG_PTR)trap));
    else if (at < 0x10000 || (at >> 16) == 0x4242 || at + 1 == 0) printf(" %s %IX", what, at);
    else printf(" %s outside", what);
}

static void show(EXCEPTION_POINTERS *e, const char *who) {
    CONTEXT *c = e->ContextRecord;
    EXCEPTION_RECORD *r = e->ExceptionRecord;
    DWORD i;
    printf("%s %s %d: code %08lX flags %lX", name, who, count, r->ExceptionCode, r->ExceptionFlags);
    address("addr", (ULONG_PTR)r->ExceptionAddress);
    address("pc", PC(c));
    printf(" params %lu", r->NumberParameters);
    for (i = 0; i < r->NumberParameters && i < 4; i++) address("p", r->ExceptionInformation[i]);
    printf(" tf %d rf %d cf %lX", (c->EFlags & TF) != 0, (c->EFlags & RF) != 0, c->ContextFlags);
    if (c->ContextFlags & DEBUG_BIT) {
        address("dr0", c->Dr0);
        printf(" dr6 %IX dr7 %IX", (ULONG_PTR)c->Dr6, (ULONG_PTR)c->Dr7);
    }
    printf("\n");
}

static LONG CALLBACK on_trap(EXCEPTION_POINTERS *e) {
    CONTEXT *c = e->ContextRecord;
    int act;
    if (!name) return EXCEPTION_CONTINUE_SEARCH;
    act = actions[count < action_count ? count : action_count - 1];
    if (PC(c) < (ULONG_PTR)lo || PC(c) >= (ULONG_PTR)hi) {
        // In a system DLL: counted, the trap flag as the case has it.
        if (e->ExceptionRecord->ExceptionCode == EXCEPTION_SINGLE_STEP) {
            outside++;
            if (act & STEP) c->EFlags |= TF;
            return EXCEPTION_CONTINUE_EXECUTION;
        }
        if (e->ExceptionRecord->ExceptionCode != 0xE0002301) return EXCEPTION_CONTINUE_SEARCH;
    }
    count++;
    show(e, "veh");
    if (count > limit) {
        printf("%s: too many\n", name);
        act = END | CLEAR | DEBUG;
    }
    if (act & OVER) PC(c) = (ULONG_PTR)trap + length;
    if (act & END) PC(c) = (ULONG_PTR)end_at;
    if (act & STEP) c->EFlags |= TF;
    if (act & RESUME) c->EFlags |= RF;
    if (act & ARM) c->Dr0 = (ULONG_PTR)trap + 5, c->Dr7 = 1;
    if (act & CLEAR) c->Dr0 = 0, c->Dr7 = 0;
    if (act & FAR4) c->Dr0 = 0x42424240, c->Dr1 = 0x42424241, c->Dr2 = 0x42424242, c->Dr3 = 0x42424243, c->Dr7 = 0;
    if (act & SIX) c->Dr6 = 0x4005;
    if (act & NODEBUG) c->ContextFlags &= ~DEBUG_BIT;
    if (act & DEBUG) c->ContextFlags |= DEBUG_BIT;
    if (act & SELFARM) set_debug((ULONG_PTR)trap + 5, 1);
    if (act & SELFCLEAR) set_debug(0, 0);
    if (act & CONT) printf("NtContinue %08lX\n", nt_continue(c, FALSE));
    return EXCEPTION_CONTINUE_EXECUTION;
}

// Where the code goes: `where` 0 the image, 1 memory of its own, 2 the trap
// across a page boundary (its first byte the page's last), 3 its last byte
// the page's last with nothing accessible after it. In front of the trap:
// eax, ecx 0x1111, edx 0x2222 and, with `flag`, popf setting the trap flag.
static unsigned char *place(int where, const unsigned char *code, int bytes, DWORD eax, int flag) {
    static unsigned char *memory;
    DWORD old;
    unsigned char *at, *start;
    if (!memory) memory = VirtualAlloc(NULL, 0x3000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    VirtualProtect(memory, 0x3000, PAGE_EXECUTE_READWRITE, &old);
    // (The section is not writable as the loader leaves it.)
    VirtualProtect(image_code, 0x3000, PAGE_EXECUTE_READWRITE, &old);
    lo = where == 0 ? image_code : memory;
    hi = lo + 0x3000;
    memset(lo, 0x90, 0x3000);
    end_at = lo + 0x40;
    memcpy(end_at, "\xB8\x77\x00\x00\x00\xC3", 6);
    if (where == 2) trap = memory + 0x1FFF;
    else if (where == 3) trap = memory + 0x2000 - bytes;
    else trap = lo + 0x100;
    memcpy(trap, code, bytes);
    if (where != 3) trap[40] = 0xC3;
    at = trap;
    if (flag) memcpy(at -= 9, "\x9C\x81\x0C\x24\x00\x01\x00\x00\x9D", 9);
    memcpy(at -= 5, "\xBA\x22\x22\x00\x00", 5);
    memcpy(at -= 5, "\xB9\x11\x11\x00\x00", 5);
    *(at -= 5) = 0xB8;
    memcpy(at + 1, &eax, 4);
    start = at;
    if (where == 3) VirtualProtect(memory + 0x2000, 0x1000, PAGE_NOACCESS, &old);
    FlushInstructionCache(GetCurrentProcess(), lo, 0x3000);
    return start;
}

static DWORD WINAPI watchdog(LPVOID p) {
    (void)p;
    Sleep(20000);
    printf("%s: blocked\n", name ? name : "-");
    ExitProcess(9);
}

static int run(const char *what, int where, const unsigned char *code, int bytes, int len, DWORD eax, int flag, const int *acts, int n) {
    int (*start)(void) = (int (*)(void))place(where, code, bytes, eax, flag);
    int answer;
    count = outside = 0;
    length = len;
    actions = acts;
    action_count = n;
    name = what;
    answer = start();
    name = NULL;
    printf("%s: %d exceptions, eax %X\n", what, count, answer);
    return answer;
}

struct trap {
    const char *name;
    unsigned char code[3];
    int length;
    DWORD eax;
};
static const struct trap TRAPS[] = {
    {"cc", {0xCC}, 1, 0x10},      {"cd03", {0xCD, 0x03}, 2, 0x10}, {"f1", {0xF1}, 1, 0x10},       {"cd01", {0xCD, 0x01}, 2, 0x10},
    {"cd2c", {0xCD, 0x2C}, 2, 0x10}, {"cd2d", {0xCD, 0x2D}, 2, 0x10}, {"cd2d-0", {0xCD, 0x2D}, 2, 0}, {"cd2d-1", {0xCD, 0x2D}, 2, 1},
    {"cd2d-2", {0xCD, 0x2D}, 2, 2}, {"cd2d-3", {0xCD, 0x2D}, 2, 3}, {"cd2d-4", {0xCD, 0x2D}, 2, 4}, {"cd2d-5", {0xCD, 0x2D}, 2, 5},
};
#define TRAP_COUNT (sizeof TRAPS / sizeof *TRAPS)

static void traps(void) {
    static const char *const PLACES[] = {"image", "alloc", "across", "last"};
    static const int END1[] = {END}, AGAIN[] = {0, 0, END}, STEPS[] = {OVER | STEP, STEP, STEP, 0}, NEXT[] = {STEP, STEP, STEP, END};
    char what[64];
    int where;
    size_t i;
    for (where = 0; where < 4; where++) {
        for (i = 0; i < TRAP_COUNT; i++) {
            const struct trap *t = &TRAPS[i];
            sprintf(what, "%s %s", PLACES[where], t->name);
            run(what, where, t->code, t->length, t->length, t->eax, 0, END1, 1);
        }
    }
    for (i = 0; i < 6; i++) {
        const struct trap *t = &TRAPS[i];
        sprintf(what, "again %s", t->name);
        run(what, 1, t->code, t->length, t->length, t->eax, 0, AGAIN, 3);
        sprintf(what, "over+tf %s", t->name);
        run(what, 1, t->code, t->length, t->length, t->eax, 0, STEPS, 4);
        sprintf(what, "tf %s", t->name);
        run(what, 1, t->code, t->length, t->length, t->eax, 0, NEXT, 4);
    }
}

static void steps(void) {
    static const int KEEP3[] = {STEP, STEP, STEP, 0}, ONCE[] = {0}, END1[] = {END}, KEEPEND[] = {STEP, STEP, END};
    static const unsigned char NOPS[] = {0x90, 0x90, 0x90}, PUSHF[] = {0x9C, 0x58, 0x90}, UD2[] = {0x0F, 0x0B};
    // mov eax, 0x01CD: a step after it looks at CD 01.
    static const unsigned char LOOKS[] = {0xB8, 0x00, 0x00, 0xCD, 0x01, 0x90};
    char what[64];
    size_t i;
    run("popf nops", 1, NOPS, 3, 1, 0, 1, KEEP3, 4);
    run("popf nops once", 1, NOPS, 3, 1, 0, 1, ONCE, 1);
    run("popf nops image", 0, NOPS, 3, 1, 0, 1, KEEP3, 4);
    run("popf nops across", 2, NOPS, 3, 1, 0, 1, KEEP3, 4);
    // (The code's end answers 0x77 in eax only from END: eax is what was pushed.)
    printf("popf pushf: pushed tf %d\n", (run("popf pushf", 1, PUSHF, 3, 1, 0, 1, KEEP3, 4) & TF) != 0);
    run("popf mov", 1, LOOKS, 6, 5, 0, 1, KEEP3, 4);
    run("popf ud2", 1, UD2, 2, 2, 0, 1, END1, 1);
    for (i = 0; i < 6; i++) {
        const struct trap *t = &TRAPS[i];
        sprintf(what, "popf %s", t->name);
        run(what, 1, t->code, t->length, t->length, t->eax, 1, END1, 1);
        sprintf(what, "popf %s keep", t->name);
        run(what, 1, t->code, t->length, t->length, t->eax, 1, KEEPEND, 3);
    }
}

// The trap flag over `call`: `which` 0 GetCurrentProcessId, 1 the same with
// the flag not kept in the DLL, 2 NtYieldExecution, 3 (x64) a `syscall`
// with a service number there is none of, 4 the same without keeping it.
static void calls(int which) {
    static const char *const NAMES[] = {"call GetCurrentProcessId", "call GetCurrentProcessId once", "call NtYieldExecution", "syscall", "syscall once"};
#ifdef _M_IX86
    static const int ONCE[] = {STEP, 0};
#else
    static const int ONCE[] = {STEP, STEP, 0};
#endif
    static const int KEEP[] = {STEP, STEP, STEP, STEP, STEP, 0}, NOSTEP[] = {0};
    unsigned char code[40];
    int n = 0, once = which == 1 || which == 4;
    void *function = which == 2 ? (void *)GetProcAddress(GetModuleHandleA("ntdll"), "NtYieldExecution")
                                : (void *)GetProcAddress(GetModuleHandleA("kernel32"), "GetCurrentProcessId");
    limit = 12;
    if (which < 3) {
#ifdef _M_IX86
        // mov eax, function; call eax; nop; nop; nop
        code[n++] = 0xB8;
        memcpy(code + n, &function, 4), n += 4;
        memcpy(code + n, "\xFF\xD0\x90\x90\x90", 5), n += 5;
#else
        memcpy(code + n, "\x48\xB8", 2), n += 2;
        memcpy(code + n, &function, 8), n += 8;
        // sub rsp, 0x28; call rax; add rsp, 0x28; nop; nop
        memcpy(code + n, "\x48\x83\xEC\x28\xFF\xD0\x48\x83\xC4\x28\x90\x90", 12), n += 12;
#endif
    } else {
#ifdef _M_IX86
        printf("%s: x64 only\n", NAMES[which]);
        return;
#else
        // mov eax, 0xFF0; syscall; nop; nop; nop
        memcpy(code, "\xB8\xF0\x0F\x00\x00\x0F\x05\x90\x90\x90", 10), n = 10;
#endif
    }
    {
        int answer = run(NAMES[which], 1, code, n, 1, 0, 1, which == 4 ? NOSTEP : once ? ONCE : KEEP,
                         which == 4 ? 1 : once ? sizeof ONCE / sizeof *ONCE : 6);
        printf("%s: outside %s", NAMES[which], outside == 0 ? "none" : outside == 1 ? "one" : "more");
        if (which < 2) printf(", answer %s", (DWORD)answer == GetCurrentProcessId() ? "right" : "wrong");
        printf("\n");
    }
}

static void read_debug(const char *what) {
    CONTEXT c;
    memset(&c, 0, sizeof c);
    c.ContextFlags = CONTEXT_DEBUG_REGISTERS;
    GetThreadContext(GetCurrentThread(), &c);
    printf("%s after:", what);
    address("dr0", c.Dr0);
    address("dr1", c.Dr1);
    address("dr2", c.Dr2);
    address("dr3", c.Dr3);
    printf(" dr6 %IX dr7 %IX\n", (ULONG_PTR)c.Dr6, (ULONG_PTR)c.Dr7);
}

// The code: the trap, then nops (the breakpoint is at the trap + 5).
static void debug_case(const char *what, const char *code, int bytes, int len, int flag, ULONG_PTR dr0, ULONG_PTR dr7, const int *acts, int n) {
    place(1, (const unsigned char *)code, bytes, 0, flag);
    set_debug(dr0 == 5 ? (ULONG_PTR)trap + 5 : dr0, dr7);
    run(what, 1, (const unsigned char *)code, bytes, len, 0, flag, acts, n);
    read_debug(what);
    set_debug(0, 0);
}

static void CALLBACK raise_it(void) { RaiseException(0xE0002301, 0, 0, NULL); }

static void debug(void) {
#define CASE(what, code, len, flag, dr0, dr7, ...)                                                  \
    do {                                                                                            \
        static const int acts[] = {__VA_ARGS__};                                                    \
        debug_case(what, code, (int)sizeof(code) - 1, len, flag, dr0, dr7, acts, (int)(sizeof acts / sizeof *acts)); \
    } while (0)
    static const int RAISED[] = {FAR4 | DEBUG, 0};
    CASE("arm in handler", "\xCC", 1, 0, 0, 0, OVER | ARM, CLEAR, END);
    CASE("arm in handler no-flag", "\xCC", 1, 0, 0, 0, OVER | ARM | NODEBUG, CLEAR, END);
    CASE("arm by NtContinue", "\xCC", 1, 0, 0, 0, OVER | ARM | CONT, CLEAR | CONT, END);
    CASE("arm by NtContinue no-flag", "\xCC", 1, 0, 0, 0, OVER | ARM | NODEBUG | CONT, CLEAR, END);
    CASE("arm, hit, rf", "\xCC", 1, 0, 0, 0, OVER | ARM, RESUME, END);
    CASE("arm, hit, unchanged", "\xCC", 1, 0, 0, 0, OVER | ARM, 0, 0, CLEAR);
    CASE("clear no-flag", "\xCC", 1, 0, 0, 0, OVER | ARM, CLEAR | NODEBUG, CLEAR);
    CASE("self arm, continue", "\xCC", 1, 0, 0, 0, OVER | SELFARM, CLEAR, END);
    CASE("self arm, continue no-flag", "\xCC", 1, 0, 0, 0, OVER | SELFARM | NODEBUG, CLEAR, END);
    CASE("self clear, continue", "\xCC", 1, 0, 5, 1, OVER | SELFCLEAR, CLEAR, END);
    CASE("self clear, continue no-flag", "\xCC", 1, 0, 5, 1, OVER | SELFCLEAR | NODEBUG, CLEAR, END);
    CASE("far4", "\xCC\x90\xCC", 1, 0, 0, 0, OVER | FAR4, END);
    CASE("far4 then trap", "\xCC\xCC", 1, 0, 0, 0, OVER | FAR4, END);
    CASE("dr6 set", "\xCC\xCC", 1, 0, 0x42424240, 1, OVER | SIX, END);
    CASE("armed far, cc", "\xCC", 1, 0, 0x42424240, 1, END);
    CASE("armed far, f1", "\xF1", 1, 0, 0x42424240, 1, 0);
    CASE("armed far, ud2", "\x0F\x0B", 2, 0, 0x42424240, 1, END);
    CASE("armed far, cd01", "\xCD\x01", 2, 0, 0x42424240, 1, END);
    CASE("armed far, step", "\x90", 1, 1, 0x42424240, 1, STEP, 0);
    CASE("step onto it", "\x90", 1, 1, 5, 1, STEP, STEP, STEP, STEP, STEP, STEP | CLEAR, 0);
    CASE("step onto it, rf", "\x90", 1, 1, 5, 1, STEP, STEP, STEP, STEP, STEP | RESUME, STEP | RESUME, STEP, 0);
    CASE("hit then step", "\xCC", 1, 0, 5, 1, OVER, STEP | CLEAR, STEP, 0);
    CASE("hit then step, armed", "\xCC", 1, 0, 5, 1, OVER, STEP | RESUME, STEP, 0);
    CASE("not in the handler's", "\xCC", 1, 0, 5, 1, OVER | STEP, 0, RESUME, 0);
    // A software exception's context.
    lo = (unsigned char *)1, hi = (unsigned char *)2, trap = lo;
    count = 0, actions = RAISED, action_count = 2, length = 0, name = "RaiseException";
    raise_it();
    name = NULL;
    read_debug("RaiseException");
    set_debug(0, 0);
}

static LONG CALLBACK order_veh(EXCEPTION_POINTERS *e) {
    if (e->ExceptionRecord->ExceptionCode == 0xE06D7363) return EXCEPTION_CONTINUE_SEARCH;
    count++;
    show(e, "veh");
    return EXCEPTION_CONTINUE_SEARCH;
}
static LONG CALLBACK order_uef(EXCEPTION_POINTERS *e) {
    count++;
    show(e, "uef");
    return EXCEPTION_CONTINUE_SEARCH;
}
static int order_filter(EXCEPTION_POINTERS *e, int take) {
    count++;
    show(e, "frame");
    return take ? EXCEPTION_EXECUTE_HANDLER : EXCEPTION_CONTINUE_SEARCH;
}

static const struct trap *find(const char *what) {
    size_t i;
    for (i = 0; i < TRAP_COUNT; i++)
        if (!strcmp(TRAPS[i].name, what)) return &TRAPS[i];
    ExitProcess(2);
    return NULL;
}

static void order(const char *what, int take) {
    const struct trap *t = find(what);
    int (*start)(void) = (int (*)(void))place(1, t->code, t->length, t->eax, 0);
    int answer = 0;
    AddVectoredExceptionHandler(1, order_veh);
    SetUnhandledExceptionFilter(order_uef);
    name = what;
    __try {
        answer = start();
    } __except (order_filter(GetExceptionInformation(), take)) {
        printf("%s: the frame took it, code %08lX\n", what, GetExceptionCode());
    }
    printf("%s: went on, eax %X\n", what, answer);
}

int main(int argc, char **argv) {
    const char *section = argc > 1 ? argv[1] : "";
    setvbuf(stdout, NULL, _IONBF, 0);
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    CreateThread(NULL, 0, watchdog, NULL, 0, NULL);
    nt_continue = (NTCONTINUE)GetProcAddress(GetModuleHandleA("ntdll"), "NtContinue");
    if (!strcmp(section, "order") && argc > 3) {
        order(argv[2], atoi(argv[3]));
        return 0;
    }
    if (!strcmp(section, "bare") && argc > 2) {
        const struct trap *t = find(argv[2]);
        ((int (*)(void))place(1, t->code, t->length, t->eax, 0))();
        return 1;
    }
    AddVectoredExceptionHandler(1, on_trap);
    if (!strcmp(section, "traps")) traps();
    else if (!strcmp(section, "steps")) steps();
    else if (!strcmp(section, "calls") && argc > 2) calls(atoi(argv[2]));
    else if (!strcmp(section, "debug")) debug();
    else {
        printf("usage: trap2301 traps|steps|calls N|debug|order NAME K|bare NAME\n");
        return 2;
    }
    return 0;
}
