// The flags an exception's handlers run with and what its context leaves
// behind (#2348): the direction, alignment check and ID flags set before a
// fault, in the handlers and after they go on; the alignment check's own
// exception; the registers after a 32-bit RtlUnwind whose handler changed
// its context; a thread of the program's own created suspended, read and
// set before it runs; the debug registers of a context given to
// RtlRestoreContext and NtContinue.
//
//   cont2348 flags       a vectored handler's
//   cont2348 frame       a __try frame's filter, and its __except block's
//   cont2348 uef         the unhandled-exception filter's
//   cont2348 align       the alignment check
//   cont2348 unwind      (x86) RtlUnwind
//   cont2348 suspended   the thread created suspended
//   cont2348 restore     RtlRestoreContext (x64), NtContinue
//   cont2348 selectors   the segment registers, and the context's
//   cont2348 privileged  the instructions a program may not run
//   cont2348 prefixes    the same after 1 to 14 prefixes
//   cont2348 floating    the x87's and SSE's exceptions, unmasked
//
// cl /nologo /W3 /MT cont2348.c (x86: /link /SAFESEH:NO)
#include <windows.h>
#include <intrin.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _M_IX86
#define PC(c) ((c)->Eip)
#define SP(c) ((c)->Esp)
#define AX(c) ((c)->Eax)
#define FIRST(c) ((c)->Ebx)
#define ENTRY(c) ((c)->Eax)
#else
#define PC(c) ((c)->Rip)
#define SP(c) ((c)->Rsp)
#define AX(c) ((c)->Rax)
#define FIRST(c) ((c)->Rdx)
#define ENTRY(c) ((c)->Rcx)
#endif
#define DF 0x400
#define AC 0x40000
#define ID 0x200000
#define CLEAN 0x202
#define ALL 0xED7 // every arithmetic flag, IF and DF

typedef LONG(NTAPI *NTCONTINUE)(CONTEXT *, BOOLEAN);
typedef void(NTAPI *RESTORE)(CONTEXT *, EXCEPTION_RECORD *);
static NTCONTINUE nt_continue;

static unsigned char *memory;
static const char *name;
static unsigned at; // where the faulting instruction is in the code
static unsigned length;
static unsigned origin; // what of the code only prepares it (0 but for `floating`)

enum { SKIP = 1, CLEAR = 2, SET = 4, CONTINUE = 8, STAY = 16 };
static int action, seen;

// Flags set, the instruction, the flags after it as the answer.
static ULONG_PTR run(DWORD flags, const char *code, unsigned size) {
    unsigned char *p = memory;
    DWORD clean = CLEAN;
    memset(memory, 0xC3, 0x100);
    *p++ = 0x33, *p++ = 0xC0; // xor eax, eax
    *p++ = 0x68, memcpy(p, &flags, 4), p += 4, *p++ = 0x9D;
    at = (unsigned)(p - memory) + origin;
    length = size - origin;
    memcpy(p, code, size), p += size;
    *p++ = 0x9C, *p++ = 0x58; // pushf; pop eax
    *p++ = 0x68, memcpy(p, &clean, 4), p += 4, *p++ = 0x9D, *p++ = 0xC3;
    FlushInstructionCache(GetCurrentProcess(), memory, 0x100);
    return ((ULONG_PTR(*)(void))memory)();
}

static void where(const char *what, ULONG_PTR address) {
    if (address >= (ULONG_PTR)memory && address < (ULONG_PTR)memory + 0x1000)
        printf(" %s %+d", what, (int)(address - (ULONG_PTR)memory) - (int)at);
    else if (address < 0x10000 || address + 1 == 0) printf(" %s %IX", what, address);
    else printf(" %s other", what);
}

static void show(EXCEPTION_POINTERS *e, const char *who, ULONG_PTR live) {
    EXCEPTION_RECORD *r = e->ExceptionRecord;
    DWORD i;
    printf("%s %s: code %08lX flags %lX", name, who, r->ExceptionCode, r->ExceptionFlags);
    where("addr", (ULONG_PTR)r->ExceptionAddress);
    where("pc", PC(e->ContextRecord));
    printf(" params %lu", r->NumberParameters);
    for (i = 0; i < r->NumberParameters && i < 4; i++) where("p", r->ExceptionInformation[i]);
    printf(" handler-flags %IX context-flags %lX\n", live, e->ContextRecord->EFlags);
}

static LONG go_on(CONTEXT *c) {
    if (++seen > 3) {
        printf("%s: too many\n", name);
        c->EFlags = CLEAN;
        PC(c) = (ULONG_PTR)memory + at + length;
        return EXCEPTION_CONTINUE_EXECUTION;
    }
    if (action & SKIP) PC(c) = (ULONG_PTR)memory + at + length;
    if (action & CLEAR) c->EFlags = CLEAN;
    if (action & SET) c->EFlags = ALL;
    if (action & CONTINUE) printf("NtContinue %08lX\n", nt_continue(c, FALSE));
    return EXCEPTION_CONTINUE_EXECUTION;
}

static LONG CALLBACK vectored(EXCEPTION_POINTERS *e) {
    ULONG_PTR live = __readeflags();
    __writeeflags(CLEAN);
    if (!name || PC(e->ContextRecord) < (ULONG_PTR)memory || PC(e->ContextRecord) >= (ULONG_PTR)memory + 0x1000)
        return EXCEPTION_CONTINUE_SEARCH;
    show(e, "veh", live);
    return go_on(e->ContextRecord);
}

static const struct { const char *name; const char *code; unsigned size; } FAULTS[] = {
    {"cc", "\xCC", 1}, {"ud2", "\x0F\x0B", 2}, {"read0", "\x8B\x00", 2}, {"f1", "\xF1", 1}, {"cd2c", "\xCD\x2C", 2},
};
static const DWORD FLAGS[] = {CLEAN, CLEAN | DF, ALL, CLEAN | AC, CLEAN | ID};

static void flags(void) {
    static const struct { const char *name; int action; } ACTIONS[] = {
        {"unchanged", SKIP}, {"cleared", SKIP | CLEAR}, {"all", SKIP | SET}, {"ntcontinue", SKIP | CONTINUE}, {"ntcontinue-all", SKIP | SET | CONTINUE},
    };
    static char text[80];
    int f, g, a;
    AddVectoredExceptionHandler(1, vectored);
    for (f = 0; f < 5; f++)
        for (g = 0; g < 5; g++)
            for (a = 0; a < (f == 0 ? 5 : 1); a++) {
                ULONG_PTR after;
                sprintf(text, "%s %lX %s", FAULTS[f].name, FLAGS[g], ACTIONS[a].name);
                action = ACTIONS[a].action, seen = 0, name = text;
                after = run(FLAGS[g], FAULTS[f].code, FAULTS[f].size);
                name = NULL;
                printf("%s after: %IX\n", text, after);
            }
}

static LONG filter(EXCEPTION_POINTERS *e, ULONG_PTR live) {
    __writeeflags(CLEAN);
    show(e, "filter", live);
    return action ? go_on(e->ContextRecord) : EXCEPTION_EXECUTE_HANDLER;
}

static void frame(void) {
    static char text[80];
    int g, a;
    for (g = 0; g < 5; g++)
        for (a = 0; a < 2; a++) {
            volatile ULONG_PTR block = 0;
            sprintf(text, "%s %lX", a ? "taken" : "unchanged", FLAGS[g]);
            name = text, action = a ? 0 : SKIP, seen = 0;
            __try {
                ULONG_PTR after = run(FLAGS[g], "\xCC", 1);
                printf("%s after: %IX\n", text, after);
            } __except (filter(GetExceptionInformation(), __readeflags())) {
                block = __readeflags();
                __writeeflags(CLEAN);
                printf("%s block-flags %IX\n", text, block);
            }
        }
}

static LONG CALLBACK unhandled(EXCEPTION_POINTERS *e) {
    ULONG_PTR live = __readeflags();
    __writeeflags(CLEAN);
    show(e, "uef", live);
    return go_on(e->ContextRecord);
}

static void uef(void) {
    SetUnhandledExceptionFilter(unhandled);
    name = "uef 602", action = SKIP, seen = 0;
    printf("uef 602 after: %IX\n", run(CLEAN | DF, "\xCC", 1));
}

static void align(void) {
    // Of the stack pointer + 1 (aligned to 4 at least there), but the last
    // three.
    static const struct { const char *name; const char *code; unsigned size; } CASES[] = {
        {"read4", "\x8B\x44\x24\x01", 4},
        {"write4", "\x89\x44\x24\xF1", 4},
        {"read2", "\x66\x8B\x44\x24\x01", 5},
        {"add4", "\x01\x44\x24\xF1", 4},
        {"movups", "\x0F\x10\x44\x24\x01", 5},
        {"movdqu", "\xF3\x0F\x6F\x44\x24\x01", 6},
        {"movsd8", "\xF2\x0F\x10\x44\x24\x01", 6},
        {"fld8", "\xDD\x44\x24\x01\xDD\xD8", 6},
        {"read1", "\x8A\x44\x24\x01", 4},
        {"aligned4", "\x8B\x44\x24\x04", 4},
        {"read0-2", "\x8B\x40\x02", 3},
    };
    static char text[80];
    int i, a;
    AddVectoredExceptionHandler(1, vectored);
    for (i = 0; i < (int)(sizeof CASES / sizeof *CASES); i++)
        for (a = 0; a < 4; a++) {
            ULONG_PTR after;
            // Skipped; the flags cleared and made again; made again as it is;
            // with the direction flag too.
            static const int ACTS[] = {SKIP, CLEAR, STAY, SKIP};
            static const char *const NAMES[] = {"skipped", "cleared", "again", "df"};
            if (i && a) break;
            sprintf(text, "%s %s", CASES[i].name, NAMES[a]);
            action = i == 10 ? SKIP : ACTS[a], seen = 0, name = text;
            after = run(CLEAN | AC | (a == 3 ? DF : 0), CASES[i].code, CASES[i].size);
            name = NULL;
            printf("%s after: %IX seen %d\n", text, after, seen);
        }
}

#ifdef _M_IX86
typedef struct reg { struct reg *next; void *handler; } reg_t;
typedef DWORD(NTAPI *UNWIND)(PVOID, PVOID, PEXCEPTION_RECORD, PVOID);
static UNWIND p_unwind;
static const char *change;
static DWORD out[8], out_flags, saved_esp, saved_ebp, elsewhere;
static reg_t *target;

static int __cdecl changes(EXCEPTION_RECORD *r, void *f, CONTEXT *c, void *d) {
    printf("%s handler: code %08lX flags %lX cf %lX eax %lX ebx %lX ecx-kept %d edx-kept %d esi %lX edi %lX\n", change, r->ExceptionCode,
           r->ExceptionFlags, c->ContextFlags, c->Eax, c->Ebx, c->Ecx == 0xC1, c->Edx == 0xD1, c->Esi, c->Edi);
    if (!strcmp(change, "eax")) c->Eax++;
    if (!strcmp(change, "ebx")) c->Ebx++;
    if (!strcmp(change, "ecx")) c->Ecx = 0xC2;
    if (!strcmp(change, "edx")) c->Edx = 0xD2;
    if (!strcmp(change, "esi")) c->Esi++;
    if (!strcmp(change, "edi")) c->Edi++;
    if (!strcmp(change, "ebp")) c->Ebp++;
    if (!strcmp(change, "eflags")) c->EFlags = 0x203;
    if (!strcmp(change, "eip")) c->Eip = elsewhere;
    if (!strcmp(change, "no-integer")) c->ContextFlags &= ~2, c->Eax++, c->Ebx++;
    return ExceptionContinueSearch;
}

// Where unwind_now's call returns to, and where a context's Eip may go.
static __declspec(naked) void landed(void) {
    __asm {
        mov out[0], eax
        mov out[4], ebx
        mov out[8], ecx
        mov out[12], edx
        mov out[16], esi
        mov out[20], edi
        pushfd
        pop out_flags
        sub ebp, saved_ebp
        mov out[24], ebp
        mov esp, saved_esp
        pop ebp
        pop edi
        pop esi
        pop ebx
        ret
    }
}

static __declspec(naked) void landed_elsewhere(void) {
    __asm {
        mov out[28], 1
        jmp landed
    }
}

static __declspec(naked) void unwind_now(void) {
    __asm {
        push ebx
        push esi
        push edi
        push ebp
        mov saved_esp, esp
        mov saved_ebp, ebp
        mov out[28], 0
        push 0x77
        push 0
        push 0
        push target
        mov eax, 0xA1
        mov ebx, 0xB1
        mov ecx, 0xC1
        mov edx, 0xD1
        mov esi, 0x51
        mov edi, 0xD0
        call dword ptr [p_unwind]
        jmp landed
    }
}

static void unwind_one(const char *what) {
    // (The chain goes up the stack.)
    reg_t frames[2];
    change = what;
    frames[1].next = (reg_t *)__readfsdword(0), frames[1].handler = changes;
    frames[0].next = &frames[1], frames[0].handler = changes;
    __writefsdword(0, (DWORD)&frames[0]);
    target = &frames[1];
    elsewhere = (DWORD)landed_elsewhere;
    unwind_now();
    printf("%s after: eax %lX ebx %lX ecx %lX edx %lX esi %lX edi %lX ebp %+ld elsewhere %lu cf %d\n", what, out[0], out[1],
           out[2] < 0x10000 ? out[2] : 0xFFFFFFFF, out[3] < 0x10000 ? out[3] : 0xFFFFFFFF, out[4], out[5], (long)out[6], out[7], (int)(out_flags & 1));
    __writefsdword(0, (DWORD)frames[1].next);
}

static void unwind(void) {
    static const char *const CHANGES[] = {"nothing", "eax", "ebx", "ecx", "edx", "esi", "edi", "ebp", "eflags", "eip", "no-integer"};
    int i;
    p_unwind = (UNWIND)GetProcAddress(GetModuleHandleA("ntdll"), "RtlUnwind");
    for (i = 0; i < 11; i++) unwind_one(CHANGES[i]);
}
#else
static void unwind(void) { printf("x86 only\n"); }
#endif

static volatile LONG ran, hits;
static DWORD WINAPI first(void *arg) {
    ran = 100 + (LONG)(ULONG_PTR)arg;
    ((void (*)(void))(memory + 0x800))();
    return 1;
}
static DWORD WINAPI second(void *arg) {
    ran = 200 + (LONG)(ULONG_PTR)arg;
    return 2;
}

static LONG CALLBACK breakpoint(EXCEPTION_POINTERS *e) {
    CONTEXT *c = e->ContextRecord;
    if (e->ExceptionRecord->ExceptionCode != EXCEPTION_SINGLE_STEP) return EXCEPTION_CONTINUE_SEARCH;
    at = 0x800;
    where("  hit pc", PC(c));
    printf(" dr6 %IX dr7 %IX\n", (ULONG_PTR)c->Dr6, (ULONG_PTR)c->Dr7);
    if (++hits > 4) c->Dr7 = 0;
    c->EFlags |= 0x10000;
    return EXCEPTION_CONTINUE_EXECUTION;
}

static void debug_of(HANDLE thread, const char *who) {
    CONTEXT c;
    memset(&c, 0xCC, sizeof c);
    c.ContextFlags = CONTEXT_DEBUG_REGISTERS;
    printf("%s get %d", who, GetThreadContext(thread, &c));
    at = 0x800;
    where("dr0", c.Dr0);
    printf(" dr1 %IX dr6 %IX dr7 %IX cf %lX\n", (ULONG_PTR)c.Dr1, (ULONG_PTR)c.Dr6, (ULONG_PTR)c.Dr7, c.ContextFlags);
}

static void suspended(void) {
    static const char *const CASES[] = {"nothing", "same", "debug", "debug-cleared", "entry", "argument", "floating"};
    CONTEXT c;
    int i;
    memset(memory + 0x800, 0x90, 8);
    memory[0x808] = 0xC3;
    AddVectoredExceptionHandler(1, breakpoint);
    for (i = 0; i < 7; i++) {
        const char *what = CASES[i];
        DWORD code = 0, wait;
        BOOL set = 0;
        HANDLE thread = CreateThread(NULL, 0, first, (void *)7, CREATE_SUSPENDED, NULL);
        ran = hits = 0;
        memset(&c, 0, sizeof c);
        c.ContextFlags = CONTEXT_FULL;
        printf("%s: get %d", what, GetThreadContext(thread, &c));
        printf(" entry-is-start %d argument %IX flags %lX\n", ENTRY(&c) == (ULONG_PTR)first, (ULONG_PTR)FIRST(&c), c.EFlags);
        debug_of(thread, what);
        SetLastError(0);
        if (i == 1) set = SetThreadContext(thread, &c);
        if (i == 2 || i == 3) {
            c.ContextFlags = CONTEXT_DEBUG_REGISTERS;
            c.Dr0 = (ULONG_PTR)memory + 0x802, c.Dr1 = 0x1234, c.Dr7 = 1;
            set = SetThreadContext(thread, &c);
            debug_of(thread, what);
            if (i == 3) c.Dr0 = c.Dr1 = c.Dr7 = 0, set = SetThreadContext(thread, &c), debug_of(thread, what);
        }
        if (i == 4) ENTRY(&c) = (ULONG_PTR)second, set = SetThreadContext(thread, &c);
        if (i == 5) FIRST(&c) = 9, set = SetThreadContext(thread, &c);
        if (i == 6) c.ContextFlags = CONTEXT_FLOATING_POINT, set = GetThreadContext(thread, &c) && SetThreadContext(thread, &c);
        printf("%s: set %d error %lu", what, set, GetLastError());
        printf(" resume %lu\n", ResumeThread(thread));
        wait = WaitForSingleObject(thread, 3000);
        GetExitCodeThread(thread, &code);
        printf("%s: wait %lX exit %lX ran %ld hits %ld\n", what, wait, code, ran, hits);
        if (wait) TerminateThread(thread, 9);
        CloseHandle(thread);
    }
}

#ifdef _M_IX86
// (x86's describes its caller once that returns: this function.)
static __declspec(noinline) void capture(CONTEXT *c) { RtlCaptureContext(c); }
#else
#define capture RtlCaptureContext
#endif

static void restore(void) {
    RESTORE rtl_restore = (RESTORE)GetProcAddress(GetModuleHandleA("ntdll"), "RtlRestoreContext");
    static const char *const CASES[] = {"ntcontinue", "ntcontinue no-flag", "restore", "restore no-flag"};
    volatile int i;
    for (i = 0; i < (rtl_restore ? 4 : 2); i++) {
        volatile int back = 0;
        __declspec(align(16)) CONTEXT c;
        CONTEXT none;
        memset(&c, 0, sizeof c);
        c.ContextFlags = CONTEXT_FULL;
        capture(&c);
        if (!back) {
            back = 1;
            if (i & 1) c.ContextFlags &= ~0x10;
            else c.ContextFlags |= CONTEXT_DEBUG_REGISTERS;
            c.Dr0 = (ULONG_PTR)memory + 0x802, c.Dr1 = c.Dr2 = c.Dr3 = c.Dr6 = 0, c.Dr7 = 1;
            if (i < 2) printf("NtContinue %08lX\n", nt_continue(&c, FALSE));
            else rtl_restore(&c, NULL);
        }
        debug_of(GetCurrentThread(), CASES[i]);
        memset(&none, 0, sizeof none);
        none.ContextFlags = CONTEXT_DEBUG_REGISTERS;
        SetThreadContext(GetCurrentThread(), &none);
    }
}

static LONG CALLBACK selectors_of(EXCEPTION_POINTERS *e) {
    CONTEXT *c = e->ContextRecord;
    printf("context: cs %lX ds %lX es %lX fs %lX gs %lX ss %lX\n", (DWORD)c->SegCs & 0xFFFF, (DWORD)c->SegDs & 0xFFFF, (DWORD)c->SegEs & 0xFFFF,
           (DWORD)c->SegFs & 0xFFFF, (DWORD)c->SegGs & 0xFFFF, (DWORD)c->SegSs & 0xFFFF);
    PC(c) += 1;
    return EXCEPTION_CONTINUE_EXECUTION;
}

static void selectors(void) {
    static const struct { const char *name; char code; } REGISTERS[] = {{"cs", '\xC8'}, {"ds", '\xD8'}, {"es", '\xC0'}, {"fs", '\xE0'}, {"gs", '\xE8'}, {"ss", '\xD0'}};
    int i;
    printf("live:");
    for (i = 0; i < 6; i++) {
        memory[0] = 0x33, memory[1] = 0xC0, memory[2] = 0x8C, memory[3] = REGISTERS[i].code, memory[4] = 0xC3;
        FlushInstructionCache(GetCurrentProcess(), memory, 5);
        printf(" %s %X", REGISTERS[i].name, ((unsigned (*)(void))memory)() & 0xFFFF);
    }
    printf("\n");
    AddVectoredExceptionHandler(1, selectors_of);
    memory[0] = 0xCC, memory[1] = 0xC3;
    ((void (*)(void))memory)();
}

// Instructions a program may not run, and others that are general
// protection faults: [eax] is address 0.
static void privileged(void) {
    static const struct { const char *name; const char *code; unsigned size; int only; } CASES[] = {
        {"cli", "\xFA", 1}, {"sti", "\xFB", 1}, {"hlt", "\xF4", 1},
        {"in-al-imm", "\xE4\x60", 2}, {"in-eax-imm", "\xE5\x60", 2}, {"out-imm-al", "\xE6\x60", 2}, {"out-imm-eax", "\xE7\x60", 2},
        {"in-al-dx", "\xEC", 1}, {"in-eax-dx", "\xED", 1}, {"out-dx-al", "\xEE", 1}, {"out-dx-eax", "\xEF", 1},
        {"insb", "\x6C", 1}, {"insd", "\x6D", 1}, {"outsb", "\x6E", 1}, {"outsd", "\x6F", 1},
        {"in-ax-dx", "\x66\xED", 2}, {"66-cli", "\x66\xFA", 2}, {"f3-cli", "\xF3\xFA", 2}, {"2e-cli", "\x2E\xFA", 2}, {"67-cli", "\x67\xFA", 2},
        {"four-prefixes-cli", "\x66\x2E\xF3\x67\xFA", 5}, {"14-prefixes-cli", "\x66\x66\x66\x66\x66\x66\x66\x66\x66\x66\x66\x66\x66\x66\xFA", 15},
        {"15-prefixes-cli", "\x66\x66\x66\x66\x66\x66\x66\x66\x66\x66\x66\x66\x66\x66\x66\xFA", 16},
        {"rex-cli", "\x48\xFA", 2, 64}, {"rex-hlt", "\x41\xF4", 2, 64},
        {"clts", "\x0F\x06", 2}, {"invd", "\x0F\x08", 2}, {"wbinvd", "\x0F\x09", 2}, {"66-wbinvd", "\x66\x0F\x09", 3},
        {"wrmsr", "\x0F\x30", 2}, {"rdmsr", "\x0F\x32", 2}, {"rdpmc", "\x0F\x33", 2}, {"sysexit", "\x0F\x35", 2}, {"sysret", "\x0F\x07", 2, 64},
        {"mov-eax-cr0", "\x0F\x20\xC0", 3}, {"mov-eax-cr2", "\x0F\x20\xD0", 3}, {"mov-eax-cr3", "\x0F\x20\xD8", 3}, {"mov-eax-cr4", "\x0F\x20\xE0", 3},
        {"mov-cr0-eax", "\x0F\x22\xC0", 3}, {"mov-eax-dr0", "\x0F\x21\xC0", 3}, {"mov-eax-dr7", "\x0F\x21\xF8", 3}, {"mov-dr0-eax", "\x0F\x23\xC0", 3},
        {"mov-dr7-eax", "\x0F\x23\xF8", 3},
        {"lgdt", "\x0F\x01\x10", 3}, {"lidt", "\x0F\x01\x18", 3}, {"lmsw", "\x0F\x01\xF0", 3}, {"lmsw-m", "\x0F\x01\x30", 3}, {"invlpg", "\x0F\x01\x38", 3},
        {"swapgs", "\x0F\x01\xF8", 3, 64}, {"xsetbv", "\x0F\x01\xD1", 3}, {"lldt", "\x0F\x00\xD0", 3}, {"ltr", "\x0F\x00\xD8", 3},
        {"mov-ds-bad", "\x66\xB8\x08\x01\x8E\xD8", 6}, {"mov-ss-0", "\x8E\xD0", 2}, {"far-call-0", "\x0E\x0E\x9A\x00\x00\x00\x00\x00\x00", 9, 32},
        {"noncanonical", "\x48\xB8\x00\x00\x00\x00\x00\x00\x00\x80\x8B\x00", 12, 64},
        {"movaps-misaligned", "\x0F\x28\x44\x24\x01", 5},
        {"into", "\xCE", 1, 32}, {"int-20", "\xCD\x20", 2}, {"cs-write", "\x2E\x89\x04\x25\x00\x00\x00\x00", 8, 64},
    };
    static char text[80];
    int i, bits = sizeof(void *) * 8;
    AddVectoredExceptionHandler(1, vectored);
    for (i = 0; i < (int)(sizeof CASES / sizeof *CASES); i++) {
        ULONG_PTR after;
        int two;
        // The direction flag too, for the one that leaves it to see.
        for (two = 0; two < (i == 0 ? 2 : 1); two++) {
            if (CASES[i].only && CASES[i].only != bits) continue;
            sprintf(text, "%s%s", CASES[i].name, two ? "-df" : "");
            action = SKIP, seen = 0, name = text;
            after = run(CLEAN | (two ? DF : 0), CASES[i].code, CASES[i].size);
            name = NULL;
            printf("%s after: %IX seen %d\n", text, after & ~(ULONG_PTR)0x8D5, seen);
        }
    }
}

// How many prefixes an instruction may have to be a privileged one, and
// reads through a null and past the end of a segment.
static void prefixes(void) {
    static char text[80];
    char code[16];
    int n, kind;
    AddVectoredExceptionHandler(1, vectored);
    for (kind = 0; kind < 2; kind++)
        for (n = 1; n < 15 - kind; n++) {
            memset(code, 0x66, sizeof code);
            if (kind) code[n] = 0x0F, code[n + 1] = 0x09;
            else code[n] = '\xFA';
            sprintf(text, "%s-%d", kind ? "wbinvd" : "cli", n);
            action = SKIP, seen = 0, name = text;
            run(CLEAN, code, n + 1 + kind);
            name = NULL;
        }
#ifdef _M_IX86
    action = SKIP, seen = 0, name = "null-gs";
    run(CLEAN, "\x8E\xE8\x65\x8B\x00", 5);
    seen = 0, name = "past-fs";
    run(CLEAN, "\x64\xA1\x00\x00\x00\x10", 6);
#endif
    name = NULL;
}

// The control words, the operands and the instructions of the floating
// point faults. The words go below the stack pointer.
#define WORD_AT(offset, b0, b1, b2, b3) "\xC7\x44\x24" offset b0 b1 b2 b3
#define X87(low) WORD_AT("\xF0", low, "\x03", "\x00", "\x00") "\xDB\xE3\xD9\x6C\x24\xF0"
#define SSE(low, high) WORD_AT("\xF0", low, high, "\x00", "\x00") "\x0F\xAE\x54\x24\xF0"
#define OPERANDS(a, b) "\xC7\x44\x24\xE0" a "\xC7\x44\x24\xE4" b "\xF3\x0F\x10\x44\x24\xE0\xF3\x0F\x10\x4C\x24\xE4"
#define ONE "\x00\x00\x80\x3F"
#define ZERO "\x00\x00\x00\x00"
#define DIV "\xF3\x0F\x5E\xC1"
#define MUL "\xF3\x0F\x59\xC1"
#define CASE(name, setup, code) {name, setup code, sizeof(setup) - 1, sizeof(code) - 1}

static LONG CALLBACK floating_handler(EXCEPTION_POINTERS *e) {
    CONTEXT *c = e->ContextRecord;
    ULONG_PTR live = __readeflags();
    ((void (*)(void))(memory + 0xF00))(); // fninit
    _mm_setcsr(0x1F80);
    if (!name || PC(c) < (ULONG_PTR)memory || PC(c) >= (ULONG_PTR)memory + 0x1000) return EXCEPTION_CONTINUE_SEARCH;
#ifdef _M_IX86
    printf("fsw %lX mxcsr %lX ", c->FloatSave.StatusWord & 0xFFFF, *(DWORD *)(c->ExtendedRegisters + 24));
    c->FloatSave.ControlWord = 0xFFFF027F, c->FloatSave.StatusWord = 0xFFFF0000, c->FloatSave.TagWord = 0xFFFFFFFF;
    *(WORD *)c->ExtendedRegisters = 0x27F, *(WORD *)(c->ExtendedRegisters + 2) = 0;
    *(DWORD *)(c->ExtendedRegisters + 24) = 0x1F80;
#else
    printf("fsw %X mxcsr %lX ", c->FltSave.StatusWord, c->MxCsr);
    c->FltSave.ControlWord = 0x27F, c->FltSave.StatusWord = 0, c->FltSave.TagWord = 0;
    c->MxCsr = c->FltSave.MxCsr = 0x1F80;
#endif
    show(e, "veh", live);
    return go_on(c);
}

static void floating(void) {
    static const struct { const char *name; const char *code; unsigned setup, size; } CASES[] = {
        CASE("x87-zero", X87("\x7B") "\xD9\xE8\xD9\xEE", "\xDE\xF9\x9B"),
        CASE("x87-invalid", X87("\x7E") "\xD9\xEE\xD9\xEE", "\xDE\xF9\x9B"),
        CASE("x87-stack-under", X87("\x7E"), "\xD9\xE0\x9B"),
        CASE("x87-stack-over", X87("\x7E") "\xD9\xE8\xD9\xE8\xD9\xE8\xD9\xE8\xD9\xE8\xD9\xE8\xD9\xE8\xD9\xE8", "\xD9\xE8\x9B"),
        CASE("x87-denormal", X87("\x7D") "\xC7\x44\x24\xE0\x01\x00\x00\x00", "\xD9\x44\x24\xE0\x9B"),
        CASE("x87-over", X87("\x77") "\xC7\x44\x24\xE0\x20\x4E\x00\x00\xDB\x44\x24\xE0\xD9\xE8", "\xD9\xFD\x9B"),
        CASE("x87-under", X87("\x6F") "\xC7\x44\x24\xE0\xE0\xB1\xFF\xFF\xDB\x44\x24\xE0\xD9\xE8", "\xD9\xFD\x9B"),
        CASE("x87-inexact", X87("\x5F") "\xC7\x44\x24\xE0\x03\x00\x00\x00\xD9\xE8", "\xDA\x74\x24\xE0\x9B"),
        CASE("x87-zero-all", X87("\x40") "\xD9\xE8\xD9\xEE", "\xDE\xF9\x9B"),
        CASE("x87-over-all", X87("\x40") "\xC7\x44\x24\xE0\x20\x4E\x00\x00\xDB\x44\x24\xE0\xD9\xE8", "\xD9\xFD\x9B"),
        CASE("x87-later", X87("\x7B") "\xD9\xE8\xD9\xEE", "\xDE\xF9\x90\x90\xD9\xE8"),
        CASE("sse-zero", SSE("\x80", "\x1D") OPERANDS(ONE, ZERO), DIV),
        CASE("sse-invalid", SSE("\x00", "\x1F") OPERANDS(ZERO, ZERO), DIV),
        CASE("sse-denormal", SSE("\x80", "\x1E") OPERANDS("\x01\x00\x00\x00", ONE), MUL),
        CASE("sse-over", SSE("\x80", "\x1B") OPERANDS("\x00\x00\x00\x7F", "\x00\x00\x00\x7F"), MUL),
        CASE("sse-under", SSE("\x80", "\x17") OPERANDS("\x00\x00\x80\x00", "\x00\x00\x80\x00"), MUL),
        CASE("sse-inexact", SSE("\x80", "\x0F") OPERANDS(ONE, "\x00\x00\x40\x40"), DIV),
        CASE("sse-zero-all", SSE("\x00", "\x00") OPERANDS(ONE, ZERO), DIV),
        CASE("sse-over-all", SSE("\x00", "\x00") OPERANDS("\x00\x00\x00\x7F", "\x00\x00\x00\x7F"), MUL),
    };
    int i;
    memcpy(memory + 0xF00, "\xDB\xE3\xC3", 3);
    AddVectoredExceptionHandler(1, floating_handler);
    for (i = 0; i < (int)(sizeof CASES / sizeof *CASES); i++) {
        // (Counted from the instruction itself.)
        action = SKIP, seen = 0, name = CASES[i].name;
        origin = CASES[i].setup;
        run(CLEAN, CASES[i].code, CASES[i].setup + CASES[i].size);
        name = NULL;
        ((void (*)(void))(memory + 0xF00))();
        _mm_setcsr(0x1F80);
        printf("%s seen %d\n", CASES[i].name, seen);
    }
}

static DWORD WINAPI watchdog(void *arg) {
    Sleep(40000);
    printf("watchdog\n");
    ExitProcess(3);
    return 0;
}

int main(int argc, char **argv) {
    const char *section = argc > 1 ? argv[1] : "";
    setvbuf(stdout, NULL, _IONBF, 0);
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    memory = VirtualAlloc(NULL, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    nt_continue = (NTCONTINUE)GetProcAddress(GetModuleHandleA("ntdll"), "NtContinue");
    CreateThread(NULL, 0, watchdog, NULL, 0, NULL);
    if (!strcmp(section, "flags")) flags();
    else if (!strcmp(section, "frame")) frame();
    else if (!strcmp(section, "uef")) uef();
    else if (!strcmp(section, "align")) align();
    else if (!strcmp(section, "unwind")) unwind();
    else if (!strcmp(section, "suspended")) suspended();
    else if (!strcmp(section, "restore")) restore();
    else if (!strcmp(section, "selectors")) selectors();
    else if (!strcmp(section, "privileged")) privileged();
    else if (!strcmp(section, "prefixes")) prefixes();
    else if (!strcmp(section, "floating")) floating();
    else {
        printf("usage: cont2348 flags|frame|uef|align|unwind|suspended|restore|selectors|privileged|prefixes|floating\n");
        return 2;
    }
    return 0;
}
