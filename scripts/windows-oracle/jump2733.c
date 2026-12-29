/* jump2733: setjmp and longjmp of the C runtimes in an ARM64-native process
 * (#2733).
 *
 *   cl /nologo /W3 /MD /Od /GS- /TP /EHsc jump2733.c /link user32.lib  (ARM64)
 *   jump2733 SECTION DLL SETJMP
 *
 * One section of one DLL's functions a process, which ends itself after 20
 * seconds. Each line starts "SECTION DLL SETJMP".
 *
 *   exports  which of the names the DLL has; which this program imports
 *   regs     setjmp called with a value of its own in each register the
 *            calling convention keeps and in FPCR and FPSR: the buffer it
 *            filled ("store"), and the registers after a longjmp called with
 *            others in them, the buffer's frame the one setjmp's caller was
 *            entered with ("unwind"; "edited": the buffer changed between),
 *            and the record the language handlers between see ("handler")
 *   value    what setjmp returns for each value given to longjmp
 *   flow     which __finally blocks and destructors run
 *   callback the same out of callbacks of the system's
 *   zero     the same with the buffer's frame 0
 *   compiler the program's own setjmp, as the compiler calls it
 *
 * A register's value shows as its name ("x19") when it is the one it had at
 * setjmp, with ' when the one at longjmp, "e:" when the edited one.
 * The machine code is jump2733.s's.
 */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <malloc.h>
#include <string.h>
#include <setjmp.h>
#include <intrin.h>

typedef unsigned long long u64;

typedef struct {
    u64 x[11]; /* X19-X29 */
    u64 fpcr, fpsr, ret, sp, pad;
    u64 q[8][2]; /* V8-V15 */
} REGS;

typedef u64 (*SETJMP)(void *buffer, u64 frame);
typedef void (*LONGJMP)(void *buffer, int value);
typedef u64 (*ROUND)(void *fn, void *a0, u64 a1, REGS *in, REGS *out, void (*after)(void *), void *ctx);
typedef void (*MID)(void (*fn)(void *), void *arg);
typedef void (*ENTER)(void (*fn)(void), u64 *where);

static const DWORD code[] = {
    /* round */
    0xA9B07BFD, 0xA90153F3, 0xA9025BF5, 0xA90363F7, 0xA9046BF9, 0xA90573FB, 0x6D0627E8, 0x6D072FEA,
    0x6D0837EC, 0x6D093FEE, 0xF90053E4, 0xF90057E5, 0xF9005BE6, 0xD53B4409, 0xD53B442A, 0xA90C2BE9,
    0xAA0003F0, 0xAA0103E0, 0x910403E9, 0xF100045F, 0x9A820121, 0xA9405073, 0xA9415875, 0xA9426077,
    0xA9436879, 0xA944707B, 0xF940287D, 0xAD442468, 0xAD452C6A, 0xAD46346C, 0xAD473C6E, 0xA945A869,
    0xD51B4409, 0xD51B442A, 0xD63F0200, 0xF94053E9, 0xA9005133, 0xA9015935, 0xA9026137, 0xA9036939,
    0xA904713B, 0xF900293D, 0xAD042528, 0xAD052D2A, 0xAD06352C, 0xAD073D2E, 0xD53B440A, 0xD53B442B,
    0xA905AD2A, 0x910003EA, 0xA906A920, 0x91040129, 0xF90053E9, 0xB50000A0, 0xF94057F0, 0xB4000070,
    0xF9405BE0, 0xD63F0200, 0xA94C2BE9, 0xD51B4409, 0xD51B442A, 0x6D493FEE, 0x6D4837EC, 0x6D472FEA,
    0x6D4627E8, 0xA94573FB, 0xA9446BF9, 0xA94363F7, 0xA9425BF5, 0xA94153F3, 0xA8D07BFD, 0xD65F03C0,
    /* mid */
    0xA9BF7BFD, 0xAA0003F0, 0xAA0103E0, 0xD63F0200, 0xA8C17BFD, 0xD65F03C0,
    /* enter */
    0x910003E9, 0xF9000029, 0xD61F0000,
    /* handler */
    0x58000050, 0xD61F0200
};

static const char *section, *dll, *setname;
static SETJMP p_setjmp;
static LONGJMP p_longjmp;
static BYTE *page;
static ROUND p_round;
static MID p_mid;
static ENTER p_enter;
static DWORD round_words, mid_words, return_at;
static __declspec(align(16)) u64 buffer[32];
static u64 entered;

static void line(const char *what) { printf("%s %s %s %s: ", section, dll, setname, what); }

static const char *module_at(u64 a) {
    static char names[4][MAX_PATH];
    static int turn;
    char path[MAX_PATH], *base, *out = names[turn++ & 3];
    HMODULE m = NULL;
    if (a == 0) return "0";
    if (a - (u64)page < 0x1000) return "page";
    if (!GetModuleHandleExA(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, (LPCSTR)a, &m)) return "none";
    GetModuleFileNameA(m, path, sizeof path);
    base = strrchr(path, '\\');
    strcpy(out, base ? base + 1 : path);
    return out;
}

/* The language handler of round's and mid's frames. */
static EXCEPTION_DISPOSITION handler(EXCEPTION_RECORD *r, void *frame, CONTEXT *c, DISPATCHER_CONTEXT *d) {
    int in_round = d->ControlPc - (u64)page < round_words * 4;
    line("handler");
    printf("%s code 0x%08lX flags 0x%lX params %lu info0 %s addr %s chain %d targetpc %s frame-Frame %+lld context sp-Frame %+lld fpcr 0x%llX\n",
           in_round ? "round" : "mid", r->ExceptionCode, r->ExceptionFlags, r->NumberParameters,
           r->NumberParameters && r->ExceptionInformation[0] == (u64)buffer ? "buffer" : "other", module_at((u64)r->ExceptionAddress),
           r->ExceptionRecord != NULL, d->TargetPc == buffer[13] ? "Lr" : module_at(d->TargetPc), (long long)((u64)frame - buffer[0]),
           (long long)(c->Sp - buffer[0]), (u64)_ReadStatusReg(ARM64_FPCR));
    fflush(stdout);
    return ExceptionContinueSearch;
}

static void make_page(void) {
    static RUNTIME_FUNCTION table[2];
    DWORD at = 0, i, *words, unwind, stub;
    DWORD old;
    page = (BYTE *)VirtualAlloc(NULL, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    words = (DWORD *)page;
    memcpy(page, code, sizeof code);
    /* round, mid and enter each end at their last word: a ret, a ret, a br. */
    while (words[at] != 0xD65F03C0) {
        if (words[at] == 0xD63F0200 && !return_at) return_at = (at + 1) * 4;
        at++;
    }
    round_words = ++at;
    while (words[at] != 0xD65F03C0) at++;
    mid_words = ++at - round_words;
    p_round = (ROUND)page;
    p_mid = (MID)(page + round_words * 4);
    p_enter = (ENTER)(page + at * 4);
    stub = (at + 3) * 4;
    /* The handler's address after its two words. */
    *(u64 *)(page + stub + 8) = (u64)handler;
    unwind = 0x400;
    {
        static const BYTE round_codes[20] = {0xD9, 0x92, 0xD9, 0x10, 0xD8, 0x8E, 0xD8, 0x0C, 0xCA, 0x0A,
                                             0xC9, 0x88, 0xC9, 0x06, 0xC8, 0x84, 0xC8, 0x02, 0x9F, 0xE4};
        static const BYTE mid_codes[4] = {0x81, 0xE4, 0xE3, 0xE3};
        DWORD *u = (DWORD *)(page + unwind);
        /* A handler (X), one epilog at the end (E) with the prolog's codes. */
        u[0] = round_words | 1u << 20 | 1u << 21 | 5u << 27;
        memcpy(u + 1, round_codes, 20);
        u[6] = stub;
        u[8] = mid_words | 1u << 20 | 1u << 21 | 1u << 27;
        memcpy(u + 9, mid_codes, 4);
        u[10] = stub;
    }
    for (i = 0; i < 2; i++) {
        table[i].BeginAddress = i ? round_words * 4 : 0;
        table[i].UnwindData = unwind + i * 0x20;
    }
    VirtualProtect(page, 0x1000, PAGE_EXECUTE_READ, &old);
    FlushInstructionCache(GetCurrentProcess(), page, 0x1000);
    RtlAddFunctionTable(table, 2, (u64)page);
}

static DWORD WINAPI watchdog(void *p) {
    Sleep(20000);
    printf("%s %s %s: time\n", section, dll, setname);
    fflush(stdout);
    TerminateProcess(GetCurrentProcess(), 99);
    return 0;
}

/* ---- regs ---- */

static REGS at_set, at_jump, out[4];
static int mode;

static void pattern(REGS *r, u64 top, u64 fpcr, u64 fpsr) {
    int i;
    memset(r, 0, sizeof *r);
    for (i = 0; i < 11; i++) r->x[i] = top << 60 | 0x0001000000000000ull | (19 + i);
    for (i = 0; i < 8; i++) {
        r->q[i][0] = (top + 1) << 60 | 0x0002000000000000ull | (8 + i);
        r->q[i][1] = (top + 2) << 60 | 0x0003000000000000ull | (8 + i);
    }
    r->fpcr = fpcr;
    r->fpsr = fpsr;
}

static const char *named(u64 v) {
    static char texts[8][40];
    static int turn;
    char *t = texts[turn++ & 7];
    const char *kinds[] = {"?", "x", "d", "h"};
    unsigned top = (unsigned)(v >> 60), kind = (unsigned)(v >> 48 & 0xFFF), n = (unsigned)(v & 0xFF);
    if (v == 0xCCCCCCCCCCCCCCCCull) return "untouched";
    if ((v >> 8 & 0xFFFFFFFFFF) == 0 && kind >= 1 && kind <= 3) {
        if (top == 8 + kind - 1) { sprintf(t, "%s%u", kinds[kind], n); return t; }
        if (top == 12 + kind - 1) { sprintf(t, "%s%u'", kinds[kind], n); return t; }
        if (top == 1) { sprintf(t, "e:%s%u", kinds[kind], n); return t; }
    }
    sprintf(t, "0x%llX", v);
    return t;
}

static void show_buffer(void) {
    int i;
    line("store");
    for (i = 0; i < 32; i++) {
        u64 v = buffer[i];
        printf("%s%02X=", i ? " " : "", i * 8);
        if (v == (u64)page + return_at) printf("return");
        else if (v == out[0].sp) printf("sp");
        else if (v == out[0].sp + 0x100) printf("entry");
        else printf("%s", named(v));
    }
    printf("\n");
}

static void show_regs(const char *what, REGS *r) {
    int i;
    line(what);
    printf("returned 0x%llX sp %+lld", r->ret, (long long)(r->sp - out[0].sp));
    for (i = 0; i < 11; i++) printf(" %s", named(r->x[i]));
    for (i = 0; i < 8; i++) printf(" %s/%s", named(r->q[i][0]), named(r->q[i][1]));
    printf(" fpcr 0x%llX fpsr 0x%llX\n", r->fpcr, r->fpsr);
}

static void jump(void *value) {
    /* (Its return's registers go to a place of their own.) */
    static REGS unused[4];
    p_round((void *)p_longjmp, buffer, (u64)value, &at_jump, unused, NULL, NULL);
    line("jump");
    printf("longjmp returned\n");
}

static void after_set(void *value) {
    if (mode == 2) {
        buffer[3] = 0x1001000000000014ull;  /* X20 */
        buffer[17] = 0x1002000000000009ull; /* D9 */
        buffer[15] = 0x0000000801000000ull; /* FPCR FZ, FPSR UFC */
    }
    if (mode == 0) jump(value);
    else p_mid(jump, value);
}

static void round_trip(const char *what, int how, u64 frame, u64 value) {
    mode = how;
    memset(buffer, 0xCC, sizeof buffer);
    memset(out, 0, sizeof out);
    p_round((void *)p_setjmp, buffer, frame, &at_set, out, after_set, (void *)value);
    if (!strcmp(section, "regs")) {
        if (how != 2) show_buffer();
        if (how != 2) show_regs("set", &out[0]);
        show_regs(what, &out[1]);
    } else {
        line(what);
        printf("longjmp 0x%llX: setjmp 0x%llX\n", value, out[1].ret);
    }
    fflush(stdout);
}

static void regs(void) {
    pattern(&at_set, 8, 0x00400000, 0x00000010);
    pattern(&at_jump, 12, 0x01800000, 0x08000002);
    /* A frame that is none: stored as it is. */
    memset(buffer, 0xCC, sizeof buffer);
    memset(out, 0, sizeof out);
    p_round((void *)p_setjmp, buffer, 0x1234, &at_set, out, NULL, NULL);
    line("frame 0x1234");
    printf("00=0x%llX\n", buffer[0]);
    fflush(stdout);
    round_trip("unwind", 1, 1, 5);
    round_trip("edited", 2, 1, 5);
    mode = 0;
}

static void values(void) {
    static const u64 given[] = {0, 1, 2, 0xFFFFFFFF, 0x100000000ull, 0x700000003ull};
    int i;
    for (i = 0; i < 6; i++) round_trip("value", 0, 1, given[i]);
}

/* ---- flow ---- */

static char order[512];

static void say(const char *what) {
    strcat(order, " ");
    strcat(order, what);
}

struct Thing {
    const char *name;
    Thing(const char *n) : name(n) {}
    ~Thing() { say(name); }
};

static int depth_jumps;
static int own_setjmp;
static jmp_buf own_buffer;

static __declspec(noinline) void leap(void) {
    say("leap");
    if (own_setjmp) longjmp(own_buffer, 7);
    p_longjmp(buffer, 7);
    say("returned?");
}

static __declspec(noinline) void with_destructor(void (*next)(void)) {
    Thing thing("destructor");
    next();
    say("after-destructor?");
}

static __declspec(noinline) void with_finally(void (*next)(void)) {
    __try {
        next();
        say("after-finally?");
    } __finally {
        say(AbnormalTermination() ? "finally:abnormal" : "finally");
    }
}

static __declspec(noinline) void with_except(void (*next)(void)) {
    __try {
        next();
        say("after-except?");
    } __except (say("filter?"), EXCEPTION_EXECUTE_HANDLER) {
        say("except?");
    }
}

static void d_leap(void) { with_destructor(leap); }
static void f_d_leap(void) { with_finally(d_leap); }
static void e_f_d_leap(void) { with_except(f_d_leap); }
static void nested(void *unused) { with_finally(e_f_d_leap); }

static int CALLBACK compare(const void *a, const void *b) {
    with_finally(leap);
    return 0;
}
static int __cdecl compare_c(const void *a, const void *b) { return compare(a, b); }
static BOOL CALLBACK window_seen(HWND w, LPARAM l) {
    with_finally(leap);
    return FALSE;
}
static LRESULT CALLBACK procedure(HWND w, UINT m, WPARAM wp, LPARAM lp) {
    if (m == WM_USER) with_finally(leap);
    return DefWindowProcA(w, m, wp, lp);
}
static HWND window;

static void through(void *how) {
    int items[2] = {2, 1};
    switch ((int)(u64)how) {
    case 1: with_finally(leap); break;
    case 2: qsort(items, 2, sizeof items[0], compare_c); break;
    case 3: EnumThreadWindows(GetCurrentThreadId(), window_seen, 0); break;
    case 4: SendMessageA(window, WM_USER, 0, 0); break;
    }
    say("came back?");
}

static u64 flow_frame;
static void (*flow_body)(void *);
static void *flow_arg;
static const char *flow_name;

static void report(int r, int local) {
    line(flow_name);
    printf("setjmp %d local %d order%s\n", r, local, order);
    fflush(stdout);
}

/* setjmp called through a pointer, with the frame the compiler gives (the
 * stack pointer the function was entered with) or 0. */
static __declspec(noinline) void target(void) {
    volatile int local = 1;
    volatile int r;
    volatile u64 frame = flow_frame ? entered : 0;
    order[0] = 0;
    r = (int)p_setjmp(buffer, frame);
    if (r == 0) {
        local = 2;
        flow_body(flow_arg);
        local = 3;
    }
    report(r, local);
}

/* setjmp and a __finally in one function. */
static __declspec(noinline) void same_function(void) {
    volatile int r;
    volatile u64 frame = flow_frame ? entered : 0;
    order[0] = 0;
    r = (int)p_setjmp(buffer, frame);
    if (r == 0) {
        __try {
            leap();
        } __finally {
            say(AbnormalTermination() ? "own-finally:abnormal" : "own-finally");
        }
    }
    report(r, 0);
}

/* The buffer jumped to three times. */
static __declspec(noinline) void again(void) {
    volatile int times = 0;
    volatile u64 frame = flow_frame ? entered : 0;
    order[0] = 0;
    p_setjmp(buffer, frame);
    if (times < 3) {
        times++;
        with_finally(leap);
    }
    report(7, times);
}

static void flow(const char *name, u64 frame, void (*body)(void *), void *arg) {
    flow_name = name;
    flow_frame = frame;
    flow_body = body;
    flow_arg = arg;
    p_enter(target, &entered);
}

static void flows(void) {
    flow("nested", 1, nested, NULL);
    flow_name = "same function"; flow_frame = 1;
    p_enter(same_function, &entered);
    flow_name = "again"; flow_frame = 1;
    p_enter(again, &entered);
}

static void callbacks(void) {
    static const char *names[3] = {"qsort", "EnumThreadWindows", "SendMessageA"};
    WNDCLASSA c;
    int i;
    memset(&c, 0, sizeof c);
    c.lpfnWndProc = procedure;
    c.hInstance = GetModuleHandleA(NULL);
    c.lpszClassName = "jump2733";
    RegisterClassA(&c);
    window = CreateWindowA("jump2733", "", 0, 0, 0, 10, 10, NULL, NULL, c.hInstance, NULL);
    for (i = 0; i < 3; i++) flow(names[i], 1, through, (void *)(u64)(i + 2));
}

static LONG CALLBACK seen(EXCEPTION_POINTERS *e) {
    line("exception");
    printf("code 0x%08lX flags 0x%lX params %lu addr %s, before it%s\n", e->ExceptionRecord->ExceptionCode, e->ExceptionRecord->ExceptionFlags,
           e->ExceptionRecord->NumberParameters, module_at((u64)e->ExceptionRecord->ExceptionAddress), order);
    fflush(stdout);
    return EXCEPTION_CONTINUE_SEARCH;
}

/* The buffer's frame 0, `nested`'s __except between. */
static void zero(void) {
    AddVectoredExceptionHandler(1, seen);
    flow("nested, frame 0", 0, nested, NULL);
}

/* ---- compiler ---- */

static u64 own_word(int i) { return ((u64 *)own_buffer)[i]; }

static void own_report(const char *what, int r, int local) {
    line(what);
    printf("sizeof %d Frame-entry %+lld Sp-entry %+lld setjmp %d local %d order%s\n", (int)sizeof own_buffer,
           (long long)(own_word(0) - entered), (long long)(own_word(14) - entered), r, local, order);
    fflush(stdout);
}

static __declspec(noinline) void own_plain(void) {
    volatile int local = 1;
    int r;
    order[0] = 0;
    r = setjmp(own_buffer);
    if (r == 0) {
        local = 2;
        nested(NULL);
    }
    own_report("plain", r, local);
}

static __declspec(noinline) void own_large(void) {
    volatile char large[20000];
    volatile int local = 1;
    int r;
    order[0] = 0;
    large[0] = 1;
    r = setjmp(own_buffer);
    if (r == 0) {
        local = 2;
        nested(NULL);
    }
    own_report("large frame", r, local + large[0] - 1);
}

static __declspec(noinline) void own_alloca(void) {
    volatile int local = 1;
    volatile char *more = (volatile char *)_alloca(100 * local);
    int r;
    order[0] = 0;
    more[0] = 1;
    r = setjmp(own_buffer);
    if (r == 0) {
        local = 2;
        nested(NULL);
    }
    own_report("alloca", r, local);
}

static __declspec(noinline) void own_finally(void) {
    int r;
    order[0] = 0;
    r = setjmp(own_buffer);
    if (r == 0) {
        __try {
            leap();
        } __finally {
            say(AbnormalTermination() ? "own-finally:abnormal" : "own-finally");
        }
    }
    own_report("same function", r, 0);
}

static void compiler(void) {
    own_setjmp = 1;
    p_enter(own_plain, &entered);
    p_enter(own_large, &entered);
    p_enter(own_alloca, &entered);
    p_enter(own_finally, &entered);
}

/* ---- exports ---- */

static void exports(void) {
    static const char *names[] = {"setjmp", "setjmpex", "_setjmp", "_setjmpex", "_setjmp3", "__intrinsic_setjmp", "__intrinsic_setjmpex",
                                  "longjmp", "_longjmpex", "__longjmp_internal", "__setjmp_internal"};
    HMODULE m = LoadLibraryA(dll);
    u64 seen[11];
    int i, j;
    line("exports");
    for (i = 0; i < 11; i++) {
        seen[i] = m ? (u64)GetProcAddress(m, names[i]) : 0;
        if (!seen[i]) continue;
        for (j = 0; j < i && seen[j] != seen[i]; j++) {}
        printf("%s", names[i]);
        if (j < i) printf("=%s", names[j]);
        else if (_stricmp(module_at(seen[i]), dll)) printf("(%s)", module_at(seen[i]));
        printf(" ");
    }
    printf("\n");
}

static void imports(void) {
    BYTE *base = (BYTE *)GetModuleHandleA(NULL);
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)(base + ((IMAGE_DOS_HEADER *)base)->e_lfanew);
    IMAGE_IMPORT_DESCRIPTOR *d = (IMAGE_IMPORT_DESCRIPTOR *)(base + nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT].VirtualAddress);
    for (; d->Name; d++) {
        IMAGE_THUNK_DATA *t = (IMAGE_THUNK_DATA *)(base + d->OriginalFirstThunk);
        for (; t->u1.AddressOfData; t++) {
            const char *name = (const char *)base + t->u1.AddressOfData + 2;
            if (!IMAGE_SNAP_BY_ORDINAL(t->u1.Ordinal) && strstr(name, "jmp")) {
                line("import");
                printf("%s %s\n", (const char *)base + d->Name, name);
            }
        }
    }
}

int main(int argc, char **argv) {
    HMODULE m;
    if (argc < 4) return 2;
    section = argv[1];
    dll = argv[2];
    setname = argv[3];
    CreateThread(NULL, 0, watchdog, NULL, 0, NULL);
    make_page();
    if (!strcmp(section, "exports")) {
        exports();
        return 0;
    }
    if (!strcmp(section, "compiler")) {
        imports();
        compiler();
        return 0;
    }
    m = LoadLibraryA(dll);
    p_setjmp = (SETJMP)GetProcAddress(m, setname);
    p_longjmp = (LONGJMP)GetProcAddress(m, "longjmp");
    if (!p_setjmp || !p_longjmp) {
        line("missing");
        printf("\n");
        return 0;
    }
    if (!strcmp(section, "regs")) regs();
    if (!strcmp(section, "value")) { pattern(&at_set, 8, 0, 0); pattern(&at_jump, 12, 0, 0); values(); }
    if (!strcmp(section, "flow")) flows();
    if (!strcmp(section, "callback")) callbacks();
    if (!strcmp(section, "zero")) zero();
    return 0;
}
