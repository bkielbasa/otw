/* stack2073.c: how Windows grows a thread's stack (#2073). The MSYS2
 * runtime (msys-2.0.dll's create_new_main_thread_stack) reserves a stack
 * of its own, commits its top with a PAGE_GUARD page below, writes the
 * TEB's StackBase and StackLimit, moves the first thread there and later
 * sets DeallocationStack; a stack probe below the committed part then
 * has to grow the stack. Printed, with addresses relative to the stack's
 * StackBase ("base-0x3000"):
 *   - the TEB's StackBase, StackLimit, DeallocationStack and
 *     GuaranteedStackBytes of the first thread and of CreateThread
 *     threads (default size, a commit size, a reservation size), and the
 *     regions VirtualQuery shows from DeallocationStack to StackBase;
 *   - a read of the guard page below StackLimit (exceptions the program
 *     sees, StackLimit after, the regions after), page by page; a read
 *     below the guard page; a guard page elsewhere in the stack;
 *   - a PAGE_GUARD page outside any stack, read twice;
 *   - a stack the program made itself (reserved, top committed, a guard
 *     page below), described in the TEB or not, run on or not;
 *   - reading down to the end of a stack (STATUS_STACK_OVERFLOW and
 *     after), with and without SetThreadStackGuarantee.
 * Exceptions are seen by a vectored handler, which skips the read (the
 * reads are made by a three-byte thunk that returns to its caller).
 *
 * cl /nologo /W3 /GS- stack2073.c kernel32.lib user32.lib /link /ENTRY:start /SUBSYSTEM:CONSOLE /NODEFAULTLIB
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>

#ifdef _WIN64
#define OFF_BASE 0x8
#define OFF_LIMIT 0x10
#define OFF_DEALLOC 0x1478
#define OFF_GUARANTEE 0x1748
#else
#define OFF_BASE 0x4
#define OFF_LIMIT 0x8
#define OFF_DEALLOC 0xE0C
#define OFF_GUARANTEE 0xF78
#endif

static ULONG_PTR *field(int offset)
{
    return (ULONG_PTR *)((BYTE *)NtCurrentTeb() + offset);
}

#define T_BASE (*field(OFF_BASE))
#define T_LIMIT (*field(OFF_LIMIT))
#define T_DEALLOC (*field(OFF_DEALLOC))
#define T_GUARANTEE (*(ULONG *)((BYTE *)NtCurrentTeb() + OFF_GUARANTEE))

static void say(const char *text)
{
    DWORD written;
    WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), text, lstrlenA(text), &written, NULL);
}

static char *hex(char *at, ULONG_PTR value)
{
    char digits[20];
    int n = 0;
    *at++ = '0';
    *at++ = 'x';
    do {
        digits[n++] = "0123456789abcdef"[value & 15];
        value >>= 4;
    } while (value);
    while (n)
        *at++ = digits[--n];
    *at = 0;
    return at;
}

/* `value` relative to `base`: "base-0x3000", "base", "0" for 0. */
static char *rel(char *at, ULONG_PTR value, ULONG_PTR base)
{
    if (value == 0) {
        *at++ = '0';
        *at = 0;
        return at;
    }
    lstrcpyA(at, "base");
    at += 4;
    if (value < base) {
        *at++ = '-';
        return hex(at, base - value);
    }
    if (value > base) {
        *at++ = '+';
        return hex(at, value - base);
    }
    *at = 0;
    return at;
}

static char *text(char *at, const char *what)
{
    lstrcpyA(at, what);
    return at + lstrlenA(what);
}

/* The vectored handler's log. */
static volatile LONG seen;
static DWORD seen_code[8];
static ULONG_PTR seen_param[8][2];
static ULONG_PTR seen_limit[8];
static BYTE *touch_code;

static LONG CALLBACK handler(PEXCEPTION_POINTERS info)
{
    PCONTEXT c = info->ContextRecord;
    PEXCEPTION_RECORD r = info->ExceptionRecord;
#ifdef _WIN64
    ULONG_PTR pc = c->Rip;
#else
    ULONG_PTR pc = c->Eip;
#endif
#ifdef _WIN64
    if (pc != (ULONG_PTR)touch_code)
#else
    if (pc != (ULONG_PTR)touch_code + 4)
#endif
        return EXCEPTION_CONTINUE_SEARCH;
    if (seen < 8) {
        seen_code[seen] = r->ExceptionCode;
        seen_param[seen][0] = r->NumberParameters > 0 ? r->ExceptionInformation[0] : 0xdead;
        seen_param[seen][1] = r->NumberParameters > 1 ? r->ExceptionInformation[1] : 0xdead;
        seen_limit[seen] = T_LIMIT;
    }
    seen++;
    /* Skip the read: return to the thunk's caller. */
#ifdef _WIN64
    c->Rip = *(DWORD64 *)c->Rsp;
    c->Rsp += 8;
#else
    c->Eip = *(DWORD *)c->Esp;
    c->Esp += 4;
#endif
    return EXCEPTION_CONTINUE_EXECUTION;
}

typedef void (*touch_t)(ULONG_PTR);
typedef void (*body_t)(void *);
typedef void (*call_on_t)(ULONG_PTR sp, body_t body, void *arg);
static touch_t touch;
static call_on_t call_on;

static void make_thunks(void)
{
#ifdef _WIN64
    /* mov al, [rcx]; ret */
    static const BYTE read[] = {0x8A, 0x01, 0xC3};
    /* push rbp; mov rbp, rsp; mov rsp, rcx; sub rsp, 0x20; mov rcx, r8;
       call rdx; mov rsp, rbp; pop rbp; ret */
    static const BYTE on[] = {0x55, 0x48, 0x89, 0xE5, 0x48, 0x89, 0xCC, 0x48, 0x83, 0xEC, 0x20,
                              0x4C, 0x89, 0xC1, 0xFF, 0xD2, 0x48, 0x89, 0xEC, 0x5D, 0xC3};
#else
    /* mov ecx, [esp+4]; mov al, [ecx]; ret */
    static const BYTE read[] = {0x8B, 0x4C, 0x24, 0x04, 0x8A, 0x01, 0xC3};
    /* push ebp; mov ebp, esp; mov esp, [ebp+8]; push dword [ebp+16];
       call [ebp+12]; mov esp, ebp; pop ebp; ret */
    static const BYTE on[] = {0x55, 0x89, 0xE5, 0x8B, 0x65, 0x08, 0xFF, 0x75, 0x10, 0xFF, 0x55, 0x0C,
                              0x89, 0xEC, 0x5D, 0xC3};
#endif
    BYTE *code = (BYTE *)VirtualAlloc(NULL, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    unsigned i;
    for (i = 0; i < sizeof read; i++)
        code[i] = read[i];
    for (i = 0; i < sizeof on; i++)
        code[0x40 + i] = on[i];
    touch_code = code;
    touch = (touch_t)code;
    call_on = (call_on_t)(code + 0x40);
}

/* Read `address`; print what the program saw (and StackLimit after). */
static void probe(const char *what, ULONG_PTR address, ULONG_PTR base)
{
    char line[512];
    char *at = line;
    LONG i, before = 0;
    seen = 0;
    touch(address);
    at = text(at, "  read ");
    at = text(at, what);
    at = text(at, " at ");
    at = rel(at, address, base);
    at = text(at, ": ");
    if (seen == before)
        at = text(at, "no exception");
    for (i = before; i < seen && i < 8; i++) {
        at = text(at, "exception ");
        at = hex(at, seen_code[i]);
        at = text(at, " [");
        at = hex(at, seen_param[i][0]);
        at = text(at, ", ");
        at = rel(at, seen_param[i][1], base);
        at = text(at, "] limit-in-handler ");
        at = rel(at, seen_limit[i], base);
        at = text(at, "; ");
    }
    at = text(at, "; limit after ");
    at = rel(at, T_LIMIT, base);
    text(at, "\r\n");
    say(line);
}

static const char *state_name(DWORD state)
{
    return state == MEM_COMMIT ? "commit" : state == MEM_RESERVE ? "reserve" : state == MEM_FREE ? "free" : "?";
}

/* The regions VirtualQuery shows in [from, to). */
static void walk(const char *what, ULONG_PTR from, ULONG_PTR to, ULONG_PTR base)
{
    char line[256];
    char *at;
    MEMORY_BASIC_INFORMATION mbi;
    ULONG_PTR p = from;
    say("  regions ");
    say(what);
    say(":\r\n");
    while (p < to && VirtualQuery((void *)p, &mbi, sizeof mbi)) {
        at = text(line, "    [");
        at = rel(at, (ULONG_PTR)mbi.BaseAddress, base);
        at = text(at, ", ");
        at = rel(at, (ULONG_PTR)mbi.BaseAddress + mbi.RegionSize, base);
        at = text(at, ") ");
        at = text(at, state_name(mbi.State));
        at = text(at, " protect ");
        at = hex(at, mbi.Protect);
        at = text(at, " allocation ");
        at = rel(at, (ULONG_PTR)mbi.AllocationBase, base);
        at = text(at, " allocprotect ");
        at = hex(at, mbi.AllocationProtect);
        text(at, "\r\n");
        say(line);
        p = (ULONG_PTR)mbi.BaseAddress + mbi.RegionSize;
    }
}

static void fields(const char *what)
{
    char line[256];
    char *at;
    ULONG_PTR base = T_BASE;
    MEMORY_BASIC_INFORMATION mbi;
    VirtualQuery(&mbi, &mbi, sizeof mbi);
    at = text(line, what);
    at = text(at, ": limit ");
    at = rel(at, T_LIMIT, base);
    at = text(at, " dealloc ");
    at = rel(at, T_DEALLOC, base);
    at = text(at, " guarantee ");
    at = hex(at, T_GUARANTEE);
    at = text(at, " allocation-of-sp ");
    at = rel(at, (ULONG_PTR)mbi.AllocationBase, base);
    at = text(at, " base-mod-page ");
    at = hex(at, base & 0xFFF);
    text(at, "\r\n");
    say(line);
}

/* Read the page below StackLimit (the guard page) `count` times, then
   once two pages below (past the guard page). */
static void grow(int count)
{
    ULONG_PTR base = T_BASE;
    int i;
    for (i = 0; i < count; i++)
        probe("below limit", T_LIMIT - 8, base);
    walk("after growing", T_LIMIT - 0x4000, T_LIMIT + 0x1000, base);
    probe("past the guard page", T_LIMIT - 0x1000 - 8, base);
    walk("after reading past", T_LIMIT - 0x4000, T_LIMIT + 0x3000, base);
    probe("past the guard pages", T_LIMIT - 0x5000 - 8, base);
    walk("after reading past them", T_LIMIT - 0x8000, T_LIMIT + 0x1000, base);
}

/* Read the page below StackLimit until an exception; then twice more,
   then at the very bottom. */
static void overflow(void)
{
    char line[256];
    char *at;
    ULONG_PTR base = T_BASE, dealloc = T_DEALLOC;
    LONG before = 0;
    int steps = 0;
    seen = 0;
    while (seen == before && steps < 100000) {
        touch(T_LIMIT - 8);
        steps++;
    }
    at = text(line, "  read below limit: ");
    at = hex(at, steps - 1);
    at = text(at, " silent growths, then the next read at limit ");
    at = rel(at, seen_limit[before], base);
    at = text(at, " (dealloc+");
    at = hex(at, seen_limit[before] - dealloc);
    text(at, ")\r\n");
    say(line);
    at = text(line, "    exception ");
    at = hex(at, seen_code[before]);
    at = text(at, " [");
    at = hex(at, seen_param[before][0]);
    at = text(at, ", dealloc+");
    at = hex(at, seen_param[before][1] - dealloc);
    at = text(at, "] limit after dealloc+");
    at = hex(at, T_LIMIT - dealloc);
    text(at, "\r\n");
    say(line);
    walk("at the end", dealloc, dealloc + 0x10000, base);
    probe("below limit again", T_LIMIT - 8, base);
    probe("below limit again", T_LIMIT - 8, base);
    probe("the bottom page", dealloc + 8, base);
    walk("at the end after", dealloc, dealloc + 0x10000, base);
}

/* A PAGE_GUARD page of the stack above StackLimit (committed, in use
   by none), and one committed with PAGE_GUARD well below StackLimit. */
static void guards_in_stack(void)
{
    ULONG_PTR base = T_BASE, limit = T_LIMIT, dealloc = T_DEALLOC;
    DWORD old;
    ULONG_PTR above = limit + 0x2000;
    ULONG_PTR below = dealloc + 0x8000;
    say("  a guard page above the limit (VirtualProtect):\r\n");
    VirtualProtect((void *)above, 0x1000, PAGE_READWRITE | PAGE_GUARD, &old);
    walk("before", limit, limit + 0x4000, base);
    probe("the page", above + 8, base);
    probe("the page again", above + 8, base);
    walk("after", limit, limit + 0x4000, base);
    say("  a guard page committed near the bottom:\r\n");
    VirtualAlloc((void *)below, 0x1000, MEM_COMMIT, PAGE_READWRITE | PAGE_GUARD);
    walk("before", dealloc, dealloc + 0xC000, base);
    probe("the page", below + 8, base);
    probe("the page again", below + 8, base);
    walk("after", dealloc, dealloc + 0xC000, base);
}

static DWORD WINAPI thread_fields(void *what)
{
    fields((const char *)what);
    walk("of the stack", T_DEALLOC, T_BASE, T_BASE);
    return 0;
}

static DWORD WINAPI thread_grow(void *unused)
{
    (void)unused;
    fields("thread (0x40000 reservation) before growing");
    grow(4);
    return 0;
}

static DWORD WINAPI thread_guards(void *unused)
{
    (void)unused;
    fields("thread (0x20000 commit) for guard pages in its stack");
    guards_in_stack();
    return 0;
}

static DWORD WINAPI thread_overflow(void *unused)
{
    (void)unused;
    fields("thread (0x40000 reservation) to its end");
    overflow();
    return 0;
}

static DWORD WINAPI thread_guarantee(void *unused)
{
    char line[160];
    char *at;
    ULONG size = 0;
    BOOL ok;
    (void)unused;
    fields("thread (0x40000 reservation) for SetThreadStackGuarantee");
    ok = SetThreadStackGuarantee(&size);
    at = text(line, "  SetThreadStackGuarantee(0): ");
    at = hex(at, ok);
    at = text(at, " size ");
    at = hex(at, size);
    text(at, "\r\n");
    say(line);
    size = 0x5000;
    ok = SetThreadStackGuarantee(&size);
    at = text(line, "  SetThreadStackGuarantee(0x5000): ");
    at = hex(at, ok);
    at = text(at, " previous ");
    at = hex(at, size);
    at = text(at, " error ");
    at = hex(at, ok ? 0 : GetLastError());
    text(at, "\r\n");
    say(line);
    size = 0x3000;
    ok = SetThreadStackGuarantee(&size);
    at = text(line, "  SetThreadStackGuarantee(0x3000): ");
    at = hex(at, ok);
    at = text(at, " previous ");
    at = hex(at, size);
    text(at, "\r\n");
    say(line);
    fields("  after");
    walk("after the guarantee", T_LIMIT - 0x8000, T_LIMIT + 0x1000, T_BASE);
    probe("below limit", T_LIMIT - 8, T_BASE);
    walk("after growing", T_LIMIT - 0x8000, T_LIMIT + 0x1000, T_BASE);
    overflow();
    return 0;
}

static void run_thread(LPTHREAD_START_ROUTINE start, SIZE_T size, DWORD flags, void *arg)
{
    HANDLE thread = CreateThread(NULL, size, start, arg, flags, NULL);
    WaitForSingleObject(thread, INFINITE);
    CloseHandle(thread);
}

/* A stack the program made. */
struct made {
    ULONG_PTR reservation, base, limit;
    int describe; /* 0 nothing, 1 base and limit, 2 all three */
};

static void on_made(void *arg)
{
    struct made *m = (struct made *)arg;
    ULONG_PTR sp = (ULONG_PTR)&m;
    char line[160];
    char *at = text(line, "  running at sp ");
    at = rel(at, sp, m->base);
    at = text(at, " teb base ");
    at = rel(at, T_BASE, m->base);
    at = text(at, " limit ");
    at = rel(at, T_LIMIT, m->base);
    at = text(at, " dealloc ");
    at = rel(at, T_DEALLOC, m->base);
    text(at, "\r\n");
    say(line);
    probe("below the committed part (the guard page)", m->limit - 8, m->base);
    probe("below limit", T_LIMIT - 8, m->base);
    probe("below limit", T_LIMIT - 8, m->base);
    walk("after", m->limit - 0x5000, m->limit + 0x1000, m->base);
    probe("past the guard page", T_LIMIT - 0x1000 - 8, m->base);
}

static void made_stack(const char *what, ULONG_PTR at, int describe, int switched)
{
    struct made m;
    ULONG_PTR saved_base = T_BASE, saved_limit = T_LIMIT, saved_dealloc = T_DEALLOC;
    char line[200];
    char *p;
    m.reservation = (ULONG_PTR)VirtualAlloc((void *)at, 0x100000, MEM_RESERVE, PAGE_READWRITE);
    p = text(line, what);
    p = text(p, ": reserved at ");
    p = hex(p, m.reservation);
    text(p, "\r\n");
    say(line);
    if (!m.reservation)
        return;
    m.base = m.reservation + 0x100000;
    m.limit = m.base - 0x10000;
    m.describe = describe;
    VirtualAlloc((void *)(m.limit - 0x1000), 0x1000, MEM_COMMIT, PAGE_READWRITE | PAGE_GUARD);
    VirtualAlloc((void *)m.limit, 0x10000, MEM_COMMIT, PAGE_READWRITE);
    walk("made", m.reservation, m.base, m.base);
    if (describe >= 1) {
        T_BASE = m.base;
        T_LIMIT = m.limit;
    }
    if (describe >= 2)
        T_DEALLOC = m.reservation;
    if (switched)
        call_on(m.base - 0x40, on_made, &m);
    else
        on_made(&m);
    T_BASE = saved_base;
    T_LIMIT = saved_limit;
    T_DEALLOC = saved_dealloc;
    VirtualFree((void *)m.reservation, 0, MEM_RELEASE);
}

/* The round named by the command line's last word. */
static const char *round_name(void)
{
    const char *line = GetCommandLineA();
    const char *last = line;
    for (; *line; line++)
        if (*line == ' ' && line[1] && line[1] != ' ')
            last = line + 1;
    return last;
}

/* `round` is `name` (cmd leaves a space after the last word). */
static int is(const char *round, const char *name)
{
    int n = lstrlenA(name), i;
    for (i = 0; i < n; i++)
        if (round[i] != name[i])
            return 0;
    return round[n] == 0 || round[n] == ' ';
}

void start(void)
{
    PIMAGE_DOS_HEADER dos = (PIMAGE_DOS_HEADER)GetModuleHandleA(NULL);
    PIMAGE_NT_HEADERS nt = (PIMAGE_NT_HEADERS)((BYTE *)dos + dos->e_lfanew);
    const char *round = round_name();
    char line[160];
    char *at;
    make_thunks();
    AddVectoredExceptionHandler(1, handler);
    say("round ");
    say(round);
    say("\r\n");
    if (is(round, "made1")) {
        made_stack("described whole, run on", 0, 2, 1);
        ExitProcess(0);
    }
    if (is(round, "made2")) {
        made_stack("described whole, not run on", 0, 2, 0);
        ExitProcess(0);
    }
    if (is(round, "made3")) {
        made_stack("base and limit described, run on", 0, 1, 1);
        ExitProcess(0);
    }
    if (is(round, "made4")) {
        made_stack("not described, run on", 0, 0, 1);
        ExitProcess(0);
    }
#ifdef _WIN64
    if (is(round, "made5")) {
        made_stack("above 4 GiB, described whole, run on", 0x600000000, 2, 1);
        ExitProcess(0);
    }
    if (is(round, "made6")) {
        made_stack("above 4 GiB, base and limit described, run on", 0x600000000, 1, 1);
        ExitProcess(0);
    }
#endif
    if (is(round, "overflow")) {
        say("reading to the end of a thread's stack\r\n");
        run_thread(thread_overflow, 0x40000, STACK_SIZE_PARAM_IS_A_RESERVATION, NULL);
        ExitProcess(0);
    }
    if (is(round, "guarantee")) {
        say("with SetThreadStackGuarantee\r\n");
        run_thread(thread_guarantee, 0x40000, STACK_SIZE_PARAM_IS_A_RESERVATION, NULL);
        ExitProcess(0);
    }
    at = text(line, "image stack reserve ");
    at = hex(at, nt->OptionalHeader.SizeOfStackReserve);
    at = text(at, " commit ");
    at = hex(at, nt->OptionalHeader.SizeOfStackCommit);
    text(at, "\r\n");
    say(line);
    fields("first thread");
    walk("of the first thread's stack", T_DEALLOC, T_BASE, T_BASE);

    run_thread(thread_fields, 0, 0, "thread (size 0)");
    run_thread(thread_fields, 0x10000, 0, "thread (0x10000 commit)");
    run_thread(thread_fields, 0x20000, 0, "thread (0x20000 commit)");
    run_thread(thread_fields, 0x40000, STACK_SIZE_PARAM_IS_A_RESERVATION, "thread (0x40000 reservation)");
    run_thread(thread_fields, 0x200000, STACK_SIZE_PARAM_IS_A_RESERVATION, "thread (0x200000 reservation)");

    say("growing a thread's own stack\r\n");
    run_thread(thread_grow, 0x40000, STACK_SIZE_PARAM_IS_A_RESERVATION, NULL);
    say("guard pages elsewhere in a thread's stack\r\n");
    run_thread(thread_guards, 0x20000, 0, NULL);

    {
        BYTE *block = (BYTE *)VirtualAlloc(NULL, 0x10000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        DWORD old;
        ULONG_PTR b = (ULONG_PTR)block + 0x10000;
        say("a guard page outside the stack (VirtualProtect)\r\n");
        VirtualProtect(block + 0x2000, 0x1000, PAGE_READWRITE | PAGE_GUARD, &old);
        walk("before", (ULONG_PTR)block, b, b);
        probe("the page", (ULONG_PTR)block + 0x2010, b);
        probe("the page again", (ULONG_PTR)block + 0x2010, b);
        walk("after", (ULONG_PTR)block, b, b);
        say("a guard page outside the stack (VirtualAlloc MEM_COMMIT)\r\n");
        VirtualFree(block, 0, MEM_RELEASE);
        block = (BYTE *)VirtualAlloc(NULL, 0x10000, MEM_RESERVE, PAGE_READWRITE);
        b = (ULONG_PTR)block + 0x10000;
        VirtualAlloc(block + 0x8000, 0x8000, MEM_COMMIT, PAGE_READWRITE);
        VirtualAlloc(block + 0x7000, 0x1000, MEM_COMMIT, PAGE_READWRITE | PAGE_GUARD);
        walk("before", (ULONG_PTR)block, b, b);
        probe("the page", (ULONG_PTR)block + 0x7ff8, b);
        probe("the page again", (ULONG_PTR)block + 0x7ff8, b);
        probe("below it", (ULONG_PTR)block + 0x6ff8, b);
        walk("after", (ULONG_PTR)block, b, b);
        VirtualFree(block, 0, MEM_RELEASE);
    }

    say("done\r\n");
    ExitProcess(0);
}
