/* What Windows' C runtimes (msvcrt.dll, ucrtbase.dll) do in an
 * ARM64-native process for the floating-point control and status
 * functions (#2426): _controlfp, _control87, _controlfp_s, _statusfp,
 * _clearfp, _fpreset and fenv.h's functions, with FPCR and FPSR read from
 * the processor before and after each call, and what the program's own
 * arithmetic then gives. fp2385.c measured x64 and x86.
 *
 * Each line is `section dll what: values`. A function the DLL does not
 * export prints `absent`.
 *
 * fp2426 SECTION DLL
 * cl /nologo /W3 /MT /Od fp2426.c user32.lib   (ARM64)
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <intrin.h>
#include <setjmp.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>

static HMODULE crt;
static const char *dll, *sec;

static void *get(const char *name)
{
    return (void *)GetProcAddress(crt, name);
}

static void *need(const char *name)
{
    void *p = get(name);
    if (!p)
        printf("%s %s %s: absent\n", sec, dll, name);
    return p;
}

static int invalid;
typedef void (__cdecl *Handler)(const wchar_t *, const wchar_t *, const wchar_t *, unsigned, uintptr_t);
typedef Handler (__cdecl *SetHandler)(Handler);
static void __cdecl on_invalid(const wchar_t *a, const wchar_t *b, const wchar_t *c, unsigned d, uintptr_t e)
{
    (void)a; (void)b; (void)c; (void)d; (void)e;
    invalid++;
}
static void handle_invalid(void)
{
    SetHandler set = (SetHandler)get("_set_invalid_parameter_handler");
    if (set)
        set(on_invalid);
}

/* ── The processor's own words ── */

static unsigned cr(void) { return (unsigned)_ReadStatusReg(ARM64_FPCR); }
static unsigned sr(void) { return (unsigned)_ReadStatusReg(ARM64_FPSR); }
static void set_cr(unsigned v) { _WriteStatusReg(ARM64_FPCR, v); }
static void set_sr(unsigned v) { _WriteStatusReg(ARM64_FPSR, v); }

static void words(unsigned c, unsigned s)
{
    set_cr(c);
    set_sr(s);
}

static void reset(void) { words(0, 0); }

enum { DIV, MUL, ADD };

static double arith(int op, double a, double b)
{
    volatile double x = a, y = b, r;
    if (op == DIV)
        r = x / y;
    else if (op == MUL)
        r = x * y;
    else
        r = x + y;
    return r;
}

static unsigned long long bits(double v)
{
    unsigned long long b;
    memcpy(&b, &v, 8);
    return b;
}

static double from_bits(unsigned long long b)
{
    double v;
    memcpy(&v, &b, 8);
    return v;
}

typedef unsigned (__cdecl *F0)(void);
typedef unsigned (__cdecl *F2)(unsigned, unsigned);
typedef int (__cdecl *ControlS)(unsigned *, unsigned, unsigned);
typedef int (__cdecl *I1)(int);
typedef int (__cdecl *IP)(void *);
typedef int (__cdecl *IPI)(void *, int);

/* ── fpstart: what a thread starts with ── */

static unsigned thread_cr, thread_sr, thread_control;
static F2 controlfp;

static DWORD WINAPI thread_start(void *arg)
{
    (void)arg;
    thread_cr = cr();
    thread_sr = sr();
    thread_control = controlfp ? controlfp(0, 0) : 0;
    return 0;
}

static void a_thread(const char *what)
{
    HANDLE t = CreateThread(NULL, 0, thread_start, NULL, 0, NULL);
    WaitForSingleObject(t, INFINITE);
    CloseHandle(t);
    printf("%s %s %s: fpcr=%08x fpsr=%08x _controlfp(0,0)=%x\n", sec, dll, what, thread_cr, thread_sr, thread_control);
}

static void fpstart(void)
{
    static const unsigned tried[] = { 0x1F00, 0x8000, 0x9F00, 0x00C00000, 0x01000000, 0x02000000, 0x04000000, 0x00080000, 0x7, 0xFFFFFFFF };
    size_t i;
    controlfp = (F2)need("_controlfp");
    printf("%s %s the first thread, as the program's start left it: fpcr=%08x fpsr=%08x\n", sec, dll, cr(), sr());
    reset();
    a_thread("a new thread (CreateThread)");
    words(0x01C00000, 0x9F);
    a_thread("a new thread of a thread with fpcr=01c00000 fpsr=0000009f");
    printf("%s %s the first thread after it: fpcr=%08x fpsr=%08x\n", sec, dll, cr(), sr());
    reset();
    /* Which bits of the two registers this processor has. */
    for (i = 0; i < sizeof tried / sizeof tried[0]; i++) {
        unsigned c;
        set_cr(tried[i]);
        c = cr();
        reset();
        printf("%s %s the processor's fpcr written %08x: %08x\n", sec, dll, tried[i], c);
    }
    set_sr(0xFFFFFFFF);
    i = sr();
    reset();
    printf("%s %s the processor's fpsr written ffffffff: %08x\n", sec, dll, (unsigned)i);
}

/* ── fpctl: the control functions' masks and words ── */

static const unsigned cases[][2] = {
    { 0, 0 },
    { 0x100, 0x300 }, { 0x200, 0x300 }, { 0x300, 0x300 },
    { 0x10000, 0x30000 }, { 0x20000, 0x30000 }, { 0x30000, 0x30000 },
    { 0x40000, 0x40000 },
    { 0x01000000, 0x03000000 }, { 0x02000000, 0x03000000 }, { 0x03000000, 0x03000000 },
    { 0, 0x1F }, { 0x01, 0x1F }, { 0x02, 0x1F }, { 0x04, 0x1F }, { 0x08, 0x1F }, { 0x10, 0x1F },
    { 0, 0x80000 }, { 0, 0x8001F }, { 0x80000, 0x8001F },
    { 0x20, 0x20 }, { 0x8000, 0x8000 }, { 0x00100000, 0x00100000 }, { 0x80000000, 0x80000000 },
    { 0xFFFFFFFF, 0xFFFFFFFF }, { 0, 0xFFFFFFFF }, { 0x9001F, 0xFFFFFFFF }, { 0x8001F, 0xFFFFFFFF },
    { 0x300, 0xFFFF0300 }, { 0x0301031F, 0x0303031F },
};
#define CASES (sizeof cases / sizeof cases[0])

/* Words the program loads itself. */
static const unsigned raw[] = {
    0, 0x00400000, 0x00800000, 0x00C00000, 0x01000000, 0x02000000, 0x03C00000, 0x04000000, 0x00080000, 0x01080000, 0x00001F00, 0x00009F00, 0x00008000,
};
#define RAWS (sizeof raw / sizeof raw[0])

static void fpctl(void)
{
    static const char *names[] = { "_controlfp", "_control87" };
    ControlS control_s = (ControlS)need("_controlfp_s");
    F0 fpreset = (F0)need("_fpreset");
    size_t i, n;
    need("__control87_2");
    need("_set_controlfp");
    handle_invalid();
    for (n = 0; n < 2; n++) {
        F2 f = (F2)need(names[n]);
        if (!f)
            continue;
        for (i = 0; i < CASES; i++) {
            unsigned r = 0, c, s, after = 0;
            reset();
            r = f(cases[i][0], cases[i][1]);
            c = cr();
            s = sr();
            after = f(0, 0);
            reset();
            printf("%s %s %s(%x,%x): %x then (0,0)=%x fpcr=%08x fpsr=%08x\n", sec, dll, names[n], cases[i][0], cases[i][1], r, after, c, s);
        }
        for (i = 0; i < RAWS; i++) {
            unsigned r, c, s, r2, c2, had;
            words(raw[i], 0x9F);
            had = cr();
            r = f(0, 0);
            c = cr();
            s = sr();
            words(raw[i], 0x9F);
            r2 = f(0x100, 0x300);
            c2 = cr();
            reset();
            printf("%s %s %s(0,0) with fpcr=%08x fpsr=0000009f: %x fpcr=%08x fpsr=%08x; (100,300) there: %x fpcr=%08x\n", sec, dll, names[n], had, r, c, s, r2, c2);
        }
        /* The bits of FPSR that are no exception's. */
        words(0, 0xF800009F);
        i = f(0x300, 0x300);
        {
            unsigned c = cr(), s = sr();
            reset();
            printf("%s %s %s(300,300) with fpsr=f800009f: %x fpcr=%08x fpsr=%08x\n", sec, dll, names[n], (unsigned)i, c, s);
        }
    }
    if (control_s) {
        for (i = 0; i < CASES; i++) {
            unsigned now = 0x5A5A5A5A, c, s;
            int r;
            reset();
            invalid = 0;
            r = control_s(&now, cases[i][0], cases[i][1]);
            c = cr();
            s = sr();
            reset();
            printf("%s %s _controlfp_s(&now,%x,%x): %d now=%x fpcr=%08x fpsr=%08x invalid=%d\n", sec, dll, cases[i][0], cases[i][1], r, now, c, s, invalid);
        }
        {
            int r;
            unsigned c;
            reset();
            r = control_s(NULL, 0x300, 0x300);
            c = cr();
            reset();
            printf("%s %s _controlfp_s(NULL,300,300): %d fpcr=%08x\n", sec, dll, r, c);
        }
    }
    if (fpreset) {
        unsigned c, s;
        words(0x01C80000, 0xF800009F);
        fpreset();
        c = cr();
        s = sr();
        reset();
        printf("%s %s _fpreset with fpcr=01c80000 fpsr=f800009f: fpcr=%08x fpsr=%08x\n", sec, dll, c, s);
    }
}

/* ── fpround: what the program's own arithmetic gives ── */

static void fpround(void)
{
    F2 control = (F2)need("_controlfp");
    I1 setround = (I1)get("fesetround");
    static const unsigned modes[] = { 0, 0x100, 0x200, 0x300 };
    static const unsigned dn[] = { 0, 0x01000000, 0x02000000, 0x03000000 };
    size_t i;
    unsigned long long a, b;
    if (!control)
        return;
    for (i = 0; i < 4; i++) {
        reset();
        control(modes[i], 0x300);
        a = bits(arith(DIV, 1.0, 3.0));
        b = bits(arith(DIV, -1.0, 3.0));
        reset();
        printf("%s %s _controlfp(%x,300): 1/3=%016llx -1/3=%016llx\n", sec, dll, modes[i], a, b);
    }
    for (i = 0; setround && i < 4; i++) {
        reset();
        setround((int)modes[i]);
        a = bits(arith(DIV, 1.0, 3.0));
        b = bits(arith(DIV, -1.0, 3.0));
        reset();
        printf("%s %s fesetround(%x): 1/3=%016llx -1/3=%016llx\n", sec, dll, modes[i], a, b);
    }
    for (i = 0; i < 4; i++) {
        reset();
        control(dn[i], 0x03000000);
        a = bits(arith(DIV, from_bits(0x0010000000000000ull), 2.0));
        b = bits(arith(MUL, from_bits(0x0000000000000001ull), from_bits(0x43B0000000000000ull)));
        reset();
        printf("%s %s _controlfp(%x,3000000): min/2=%016llx denormal*2^60=%016llx\n", sec, dll, dn[i], a, b);
    }
}

/* ── fpstatus: _statusfp and _clearfp after each exception ── */

static void raise_kind(int kind)
{
    switch (kind) {
    case 0: arith(DIV, 1.0, 3.0); break;
    case 1: arith(DIV, 1.0, 0.0); break;
    case 2: arith(DIV, 0.0, 0.0); break;
    case 3: arith(MUL, from_bits(0x7FEFFFFFFFFFFFFFull), from_bits(0x7FEFFFFFFFFFFFFFull)); break;
    case 4: arith(MUL, from_bits(0x0010000000000000ull), from_bits(0x0010000000000000ull)); break;
    case 5: arith(ADD, from_bits(0x0000000000000001ull), 1.0); break;
    default: break;
    }
}

static const char *kinds[] = { "inexact", "division by zero", "invalid", "overflow", "underflow", "denormal operand", "nothing" };

static void fpstatus(void)
{
    F0 statusfp = (F0)need("_statusfp");
    F0 clearfp = (F0)need("_clearfp");
    static const unsigned flags[] = { 0x01, 0x02, 0x04, 0x08, 0x10, 0x80, 0x9F, 0x08000000, 0xF8000000, 0xFFFFFFFF };
    static const unsigned controls[] = { 0, 0x01000000 };
    int kind;
    size_t i, n;
    need("_statusfp2");
    if (!statusfp || !clearfp)
        return;
    for (n = 0; n < 2; n++)
        for (kind = 0; kind < 7; kind++) {
            unsigned f, s, c, f2, s2;
            words(controls[n], 0);
            raise_kind(kind);
            f = sr();
            s = statusfp();
            c = clearfp();
            f2 = sr();
            s2 = statusfp();
            reset();
            printf("%s %s %s with fpcr=%08x: fpsr=%08x _statusfp=%x _clearfp=%x then fpsr=%08x _statusfp=%x\n", sec, dll, kinds[kind], controls[n], f, s, c, f2, s2);
        }
    for (i = 0; i < sizeof flags / sizeof flags[0]; i++) {
        unsigned f, s, c, f2, c2;
        words(0x01C00000, flags[i]);
        f = sr();
        s = statusfp();
        c = clearfp();
        f2 = sr();
        c2 = cr();
        reset();
        printf("%s %s loaded with fpcr=01c00000: fpsr=%08x _statusfp=%x _clearfp=%x then fpsr=%08x fpcr=%08x\n", sec, dll, f, s, c, f2, c2);
    }
}

/* ── fenv: the C99 functions (UCRT) ── */

#define ALL 0xF800009F /* every bit of FPSR raised */

static void state_line(const char *what, int r)
{
    unsigned c = cr(), s = sr();
    reset();
    printf("%s %s %s: %d fpcr=%08x fpsr=%08x\n", sec, dll, what, r, c, s);
}

static void fenv(void)
{
    F0 getround = (F0)need("fegetround");
    I1 setround = (I1)need("fesetround");
    IP getenv_ = (IP)need("fegetenv");
    IP setenv_ = (IP)need("fesetenv");
    IP hold = (IP)need("feholdexcept");
    I1 clear = (I1)need("feclearexcept");
    I1 test = (I1)need("fetestexcept");
    IPI getflag = (IPI)need("fegetexceptflag");
    IPI setflag = (IPI)need("fesetexceptflag");
    static const unsigned states[] = { 0, 1, 2, 4, 8, 0x10, 0x80, 0x9F, 0x12, 0xF8000000 };
    unsigned env[8];
    char what[256];
    size_t i, k;
    int r;
    need("feupdateenv");
    need("feraiseexcept");
    need("_Fenv1");
    handle_invalid();
    if (!getround || !setround || !getenv_ || !setenv_ || !hold || !clear || !test || !getflag || !setflag)
        return;
    for (i = 0; i < RAWS; i++) {
        unsigned had;
        words(raw[i], 0);
        had = cr();
        r = (int)getround();
        reset();
        printf("%s %s fegetround with fpcr=%08x: %x\n", sec, dll, had, r);
    }
    {
        static const int values[] = { 0, 0x100, 0x200, 0x300, 0x400, 1, 0x301, -1 };
        for (i = 0; i < sizeof values / sizeof values[0]; i++) {
            words(0x01000000, 0x12);
            r = setround(values[i]);
            sprintf(what, "fesetround(%x) with fpcr=01000000 fpsr=00000012", values[i]);
            state_line(what, r);
        }
    }
    for (i = 0; i < RAWS + sizeof states / sizeof states[0]; i++) {
        unsigned c = i < RAWS ? raw[i] : 0, s = i < RAWS ? 0 : states[i - RAWS];
        memset(env, 0x5A, sizeof env);
        words(c, s);
        c = cr();
        s = sr();
        r = getenv_(env);
        reset();
        printf("%s %s fegetenv with fpcr=%08x fpsr=%08x: %d block=%08x,%08x,%08x\n", sec, dll, c, s, r, env[0], env[1], env[2]);
        words(0x00400000, ALL);
        r = setenv_(env);
        sprintf(what, "fesetenv({%x,%x}) with fpcr=00400000 fpsr=f800009f", env[0], env[1]);
        state_line(what, r);
        memset(env, 0x5A, sizeof env);
        words(c, s);
        r = hold(env);
        k = cr();
        s = sr();
        reset();
        printf("%s %s feholdexcept with fpcr=%08x fpsr=%08x: %d fpcr=%08x fpsr=%08x block=%08x,%08x,%08x\n", sec, dll, c,
               i < RAWS ? 0 : states[i - RAWS], r, (unsigned)k, s, env[0], env[1], env[2]);
    }
    /* What each bit of the block sets, from the first state and from 0. */
    for (k = 0; k < 2; k++) {
        unsigned first[2] = { 0, 0 };
        int bit;
        reset();
        if (k == 0)
            getenv_(first);
        for (bit = 0; bit < 64; bit++) {
            unsigned changed[2];
            changed[0] = first[0];
            changed[1] = first[1];
            changed[bit / 32] ^= 1u << bit % 32;
            words(0, 0);
            r = setenv_(changed);
            sprintf(what, "fesetenv({%x,%x})", changed[0], changed[1]);
            state_line(what, r);
        }
        words(0x01C00000, ALL);
        r = setenv_(first);
        sprintf(what, "fesetenv({%x,%x}) with fpcr=01c00000 fpsr=f800009f", first[0], first[1]);
        state_line(what, r);
    }
    {
        static const unsigned both[][2] = {
            { 0xFFFFFFFF, 0 }, { 0xFFFFFFFF, 0xFFFFFFFF }, { 0x3F00003F, 0x1F00001F }, { 0x3F00033F, 0 }, { 0x3F00013F, 0x08000008 },
            { 0xFF0000FF, 0 }, { 0x7F01007F, 0x09000009 },
        };
        for (i = 0; i < sizeof both / sizeof both[0]; i++) {
            words(0, 0);
            r = setenv_((void *)both[i]);
            sprintf(what, "fesetenv({%x,%x})", both[i][0], both[i][1]);
            state_line(what, r);
        }
    }
    {
        static const int masks[] = { 0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x3F, 0x80000, 0, -1 };
        static const unsigned flags[] = { 0, 0x1F, 0x3F, 0x09000009, 0x3F00003F, 0x01000000, 0x00000001, 0xFFFFFFFF };
        for (i = 0; i < sizeof masks / sizeof masks[0]; i++) {
            unsigned flag = 0x5A5A5A5A;
            words(0x01C00000, ALL);
            r = clear(masks[i]);
            sprintf(what, "feclearexcept(%x) with fpcr=01c00000 fpsr=f800009f", masks[i]);
            state_line(what, r);
            words(0, ALL);
            r = test(masks[i]);
            reset();
            printf("%s %s fetestexcept(%x) with fpsr=f800009f: %x\n", sec, dll, masks[i], r);
            words(0, ALL);
            r = getflag(&flag, masks[i]);
            reset();
            printf("%s %s fegetexceptflag(&flag,%x) with fpsr=f800009f: %d flag=%x\n", sec, dll, masks[i], r, flag);
            for (k = 0; k < sizeof flags / sizeof flags[0]; k++) {
                flag = flags[k];
                reset();
                r = setflag(&flag, masks[i]);
                sprintf(what, "fesetexceptflag(&%x,%x) with fpsr=00000000", flags[k], masks[i]);
                state_line(what, r);
                words(0, ALL);
                r = setflag(&flag, masks[i]);
                sprintf(what, "fesetexceptflag(&%x,%x) with fpsr=f800009f", flags[k], masks[i]);
                state_line(what, r);
            }
        }
    }
}

/* ── callback: the words in a callback and after it ── */

static unsigned in_cr, in_sr;

static void in_callback(void)
{
    in_cr = cr();
    in_sr = sr();
    words(0x00400000, 0x02);
}

static int __cdecl compare(const void *a, const void *b)
{
    in_callback();
    return *(const int *)a - *(const int *)b;
}

static LRESULT CALLBACK window(HWND w, UINT m, WPARAM a, LPARAM b)
{
    if (m == WM_APP) {
        in_callback();
        return 7;
    }
    return DefWindowProcW(w, m, a, b);
}

static BOOL CALLBACK each(HWND w, LPARAM a)
{
    (void)w; (void)a;
    in_callback();
    return FALSE;
}

static BOOL CALLBACK monitor(HMONITOR m, HDC dc, RECT *r, LPARAM a)
{
    (void)m; (void)dc; (void)r; (void)a;
    in_callback();
    return FALSE;
}

static void callback_line(const char *what)
{
    unsigned c = cr(), s = sr();
    reset();
    printf("%s %s %s with fpcr=00c00000 fpsr=00000010: in it fpcr=%08x fpsr=%08x, which sets 00400000 and 00000002; after it fpcr=%08x fpsr=%08x\n", sec, dll, what, in_cr, in_sr, c, s);
    in_cr = in_sr = 0xEEEEEEEE;
}

static void callback(void)
{
    typedef void (__cdecl *Sort)(void *, size_t, size_t, int (__cdecl *)(const void *, const void *));
    Sort sort = (Sort)need("qsort");
    WNDCLASSW cls;
    HWND w;
    MSG msg;
    int pair[2] = { 2, 1 };
    memset(&cls, 0, sizeof cls);
    cls.lpfnWndProc = window;
    cls.lpszClassName = L"fp2426";
    cls.hInstance = GetModuleHandleW(NULL);
    RegisterClassW(&cls);
    w = CreateWindowW(L"fp2426", L"", WS_OVERLAPPEDWINDOW, 0, 0, 100, 100, NULL, NULL, cls.hInstance, NULL);
    in_cr = in_sr = 0xEEEEEEEE;
    if (sort) {
        words(0x00C00000, 0x10);
        sort(pair, 2, sizeof pair[0], compare);
        callback_line("qsort");
    }
    words(0x00C00000, 0x10);
    SendMessageW(w, WM_APP, 0, 0);
    callback_line("SendMessageW");
    PostMessageW(w, WM_APP, 0, 0);
    while (PeekMessageW(&msg, w, WM_APP, WM_APP, PM_REMOVE)) {
        words(0x00C00000, 0x10);
        DispatchMessageW(&msg);
        callback_line("DispatchMessageW");
    }
    words(0x00C00000, 0x10);
    EnumThreadWindows(GetCurrentThreadId(), each, 0);
    callback_line("EnumThreadWindows");
    words(0x00C00000, 0x10);
    EnumDisplayMonitors(NULL, NULL, monitor, 0);
    callback_line("EnumDisplayMonitors");
    {
        /* A call that only enters the kernel, and one that waits. */
        unsigned c, s;
        words(0x01C00000, ALL);
        SwitchToThread();
        c = cr();
        s = sr();
        words(0x01C00000, ALL);
        Sleep(20);
        printf("%s %s SwitchToThread with fpcr=01c00000 fpsr=f800009f: fpcr=%08x fpsr=%08x, Sleep: fpcr=%08x fpsr=%08x\n", sec, dll, c, s, cr(), sr());
        reset();
    }
}

/* ── fpkeep: when a call writes FPCR anew, seen by the bits no function
 * names (default NaN, the half-precision ones), and FZ turned on and off ── */

static void fpkeep(void)
{
    static const unsigned from[] = { 0x02000000, 0x04000000, 0x00080000, 0x07C80000 };
    static const unsigned args[][2] = {
        { 0, 0 }, { 1, 0 }, { 0, 0x300 }, { 0x300, 0x300 }, { 0x1F, 0x1F }, { 0, 0x1F }, { 0x10, 0x10 }, { 0, 0x80000 }, { 0x80000, 0x80000 },
        { 0x30000, 0x30000 }, { 0, 0x40000 }, { 0, 0x20 }, { 0, 0x80000000 }, { 0, 0x01000000 }, { 0x01000000, 0x01000000 },
        { 0, 0x02000000 }, { 0x02000000, 0x02000000 }, { 0, 0x03000000 }, { 0x03000000, 0x03000000 },
    };
    F2 control = (F2)get("_controlfp"), control87 = (F2)get("_control87");
    ControlS control_s = (ControlS)get("_controlfp_s");
    F0 statusfp = (F0)get("_statusfp"), clearfp = (F0)get("_clearfp"), getround = (F0)get("fegetround");
    I1 setround = (I1)get("fesetround"), clear = (I1)get("feclearexcept"), test = (I1)get("fetestexcept");
    IP getenv_ = (IP)get("fegetenv"), setenv_ = (IP)get("fesetenv"), hold = (IP)get("feholdexcept");
    IPI setflag = (IPI)get("fesetexceptflag");
    size_t i, k;
    char what[160];
    handle_invalid();
    for (k = 0; k < sizeof from / sizeof from[0]; k++) {
        unsigned f = from[k], now = 0, env[4];
        int r;
#define SHOW(call, text) \
    do { \
        words(f, ALL); \
        r = (int)(call); \
        { \
            unsigned c = cr(), s = sr(); \
            reset(); \
            printf("%s %s %s with fpcr=%08x fpsr=f800009f: %x fpcr=%08x fpsr=%08x\n", sec, dll, text, f, r, c, s); \
        } \
    } while (0)
        for (i = 0; i < sizeof args / sizeof args[0]; i++) {
            unsigned a = args[i][0], b = args[i][1];
            sprintf(what, "_controlfp(%x,%x)", a, b);
            SHOW(control(a, b), what);
            sprintf(what, "_control87(%x,%x)", a, b);
            SHOW(control87(a, b), what);
            sprintf(what, "_controlfp_s(&now,%x,%x)", a, b);
            SHOW(control_s(&now, a, b), what);
        }
        SHOW(control_s(&now, 0x20, 0x20), "_controlfp_s(&now,20,20)");
        SHOW(statusfp(), "_statusfp()");
        SHOW(clearfp(), "_clearfp()");
        if (!setround)
            continue;
        SHOW(getround(), "fegetround()");
        SHOW(setround(0), "fesetround(0)");
        SHOW(setround(0x100), "fesetround(100)");
        SHOW(setround(0x300), "fesetround(300)");
        SHOW(setround(0x400), "fesetround(400)");
        SHOW(clear(0x1F), "feclearexcept(1f)");
        SHOW(clear(0), "feclearexcept(0)");
        SHOW(test(0x1F), "fetestexcept(1f)");
        SHOW(getenv_(env), "fegetenv(&env)");
        SHOW(setenv_(env), "fesetenv(&env as fegetenv gave it)");
        SHOW(hold(env), "feholdexcept(&env)");
        now = 0;
        SHOW(setflag(&now, 0x1F), "fesetexceptflag(&0,1f)");
        SHOW(setflag(&now, 0), "fesetexceptflag(&0,0)");
    }
}

static void exports(void)
{
    static const char *names[] = { "_controlfp", "_control87", "_controlfp_s", "__control87_2", "_set_controlfp", "_statusfp", "_statusfp2",
                                   "_clearfp", "_fpreset", "fegetround", "fesetround", "fegetenv", "fesetenv", "feholdexcept", "feupdateenv",
                                   "feclearexcept", "fetestexcept", "feraiseexcept", "fegetexceptflag", "fesetexceptflag" };
    size_t i;
    for (i = 0; i < sizeof names / sizeof names[0]; i++)
        printf("%s %s %s: %s\n", sec, dll, names[i], get(names[i]) ? "exported" : "absent");
}

int main(int argc, char **argv)
{
    setvbuf(stdout, NULL, _IONBF, 0);
    if (argc < 3)
        return 2;
    sec = argv[1];
    dll = argv[2];
    crt = LoadLibraryA(dll);
    if (!crt) {
        printf("%s %s: no such DLL\n", sec, dll);
        return 1;
    }
    if (!strcmp(sec, "exports")) exports();
    else if (!strcmp(sec, "fpstart")) fpstart();
    else if (!strcmp(sec, "fpctl")) fpctl();
    else if (!strcmp(sec, "fpround")) fpround();
    else if (!strcmp(sec, "fpstatus")) fpstatus();
    else if (!strcmp(sec, "fenv")) fenv();
    else if (!strcmp(sec, "callback")) callback();
    else if (!strcmp(sec, "fpkeep")) fpkeep();
    else return 2;
    return 0;
}
