/* What Windows' C runtimes (msvcrt.dll, ucrtbase.dll, vcruntime140.dll)
 * do for the floating-point control functions (#2385: _controlfp,
 * _control87, _controlfp_s, __control87_2, _statusfp, _clearfp, _fpreset
 * and the fenv.h functions, with the x87 control word and MXCSR read from
 * the processor after each call, and the arithmetic a program sees), the
 * C++ exception helpers (#2386: __DestructExceptionObject,
 * __CxxExceptionFilter, __CxxRegisterExceptionObject,
 * __CxxUnregisterExceptionObject, __CxxQueryExceptionSize,
 * __CxxDetectRethrow), the complex-number functions (#2399: _Cbuild and
 * the rest of complex.h, and how a _Dcomplex and an _Fcomplex are passed
 * and returned) and _mbstok and its kin (#2401).
 *
 * Each line is `section dll what: values`. A function the DLL does not
 * export prints `absent`.
 *
 * fp2385 SECTION DLL
 * cl /nologo /W3 /MT fp2385.c   (x64, and x86 with /arch:SSE2)
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>
#include <xmmintrin.h>

extern IMAGE_DOS_HEADER __ImageBase;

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

static void hex(const void *at, size_t n)
{
    const unsigned char *b = (const unsigned char *)at;
    size_t i;
    for (i = 0; i < n; i++)
        printf("%02x", b[i]);
}

/* The invalid parameter handler of the DLL under test. */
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
    else
        printf("%s %s _set_invalid_parameter_handler: absent\n", sec, dll);
}

/* ── The processor's own state, by machine code of the probe's own ── */

typedef void (__cdecl *Word)(unsigned short *);
typedef unsigned (__cdecl *Status)(void);
typedef void (__cdecl *Nothing)(void);
typedef void (__cdecl *Binary)(const double *, const double *, double *);

static Word stcw, ldcw;
static Status stsw;
static Nothing clex;
static Binary x87_div, x87_mul, x87_add;

static void *blob(const unsigned char *code, size_t n)
{
    static unsigned char *page;
    static size_t used;
    void *at;
    if (!page)
        page = (unsigned char *)VirtualAlloc(NULL, 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    at = page + used;
    memcpy(at, code, n);
    used += (n + 15) & ~(size_t)15;
    return at;
}

static void make_blobs(void)
{
#ifdef _WIN64
    static const unsigned char c_stcw[] = { 0xD9, 0x39, 0xC3 };           /* fnstcw [rcx]; ret */
    static const unsigned char c_ldcw[] = { 0xD9, 0x29, 0xC3 };           /* fldcw [rcx]; ret */
    /* fld qword [rcx]; fld qword [rdx]; f<op>p st1; fstp qword [r8]; ret */
    unsigned char c_op[] = { 0xDD, 0x01, 0xDD, 0x02, 0xDE, 0xF9, 0x41, 0xDD, 0x18, 0xC3 };
    const int at = 5;
#else
    static const unsigned char c_stcw[] = { 0x8B, 0x44, 0x24, 0x04, 0xD9, 0x38, 0xC3 };
    static const unsigned char c_ldcw[] = { 0x8B, 0x44, 0x24, 0x04, 0xD9, 0x28, 0xC3 };
    unsigned char c_op[] = { 0x8B, 0x44, 0x24, 0x04, 0xDD, 0x00, 0x8B, 0x44, 0x24, 0x08, 0xDD, 0x00,
                             0xDE, 0xF9, 0x8B, 0x44, 0x24, 0x0C, 0xDD, 0x18, 0xC3 };
    const int at = 13;
#endif
    static const unsigned char c_stsw[] = { 0xDF, 0xE0, 0xC3 };           /* fnstsw ax; ret */
    static const unsigned char c_clex[] = { 0xDB, 0xE2, 0xC3 };           /* fnclex; ret */
    stcw = (Word)blob(c_stcw, sizeof c_stcw);
    ldcw = (Word)blob(c_ldcw, sizeof c_ldcw);
    stsw = (Status)blob(c_stsw, sizeof c_stsw);
    clex = (Nothing)blob(c_clex, sizeof c_clex);
    c_op[at] = 0xF9;
    x87_div = (Binary)blob(c_op, sizeof c_op);
    c_op[at] = 0xC9;
    x87_mul = (Binary)blob(c_op, sizeof c_op);
    c_op[at] = 0xC1;
    x87_add = (Binary)blob(c_op, sizeof c_op);
}

static unsigned cw(void)
{
    unsigned short w = 0;
    stcw(&w);
    return w;
}

static void set_cw(unsigned value)
{
    unsigned short w = (unsigned short)value;
    ldcw(&w);
}

static unsigned sw(void)
{
    return stsw() & 0xFFFF;
}

/* Both units as a Windows thread starts with them, no exception raised. */
static void reset(void)
{
    clex();
    set_cw(0x27F);
    _mm_setcsr(0x1F80);
}

enum { DIV, MUL, ADD };

static double sse(int op, double a, double b)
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

static double x87(int op, double a, double b)
{
    double r = 0;
    (op == DIV ? x87_div : op == MUL ? x87_mul : x87_add)(&a, &b, &r);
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
typedef unsigned (__cdecl *F1)(unsigned);
typedef unsigned (__cdecl *F2)(unsigned, unsigned);
typedef int (__cdecl *ControlS)(unsigned *, unsigned, unsigned);
typedef int (__cdecl *Control2)(unsigned, unsigned, unsigned *, unsigned *);
typedef void (__cdecl *Status2)(unsigned *, unsigned *);
typedef int (__cdecl *I1)(int);
typedef int (__cdecl *IP)(void *);
typedef int (__cdecl *IPI)(void *, int);

/* ── fpstart: what a thread starts with ── */

static unsigned thread_cw, thread_mxcsr, thread_control;
static F2 controlfp;

static DWORD WINAPI thread_start(void *arg)
{
    (void)arg;
    thread_cw = cw();
    thread_mxcsr = _mm_getcsr();
    thread_control = controlfp ? controlfp(0, 0) : 0;
    return 0;
}

static unsigned __stdcall thread_start_crt(void *arg)
{
    return thread_start(arg);
}

static void fpstart(void)
{
    F0 statusfp = (F0)need("_statusfp");
    HANDLE t;
    typedef uintptr_t (__cdecl *Begin)(void *, unsigned, unsigned (__stdcall *)(void *), void *, unsigned, unsigned *);
    Begin begin = (Begin)need("_beginthreadex");
    controlfp = (F2)need("_controlfp");
    printf("%s %s the first thread, as the program's start left it: x87=%04x mxcsr=%04x\n", sec, dll, cw(), _mm_getcsr());
    reset();
    if (controlfp)
        printf("%s %s _controlfp(0,0) with x87=027f mxcsr=1f80: %x\n", sec, dll, controlfp(0, 0));
    if (statusfp)
        printf("%s %s _statusfp: %x\n", sec, dll, statusfp());
    t = CreateThread(NULL, 0, thread_start, NULL, 0, NULL);
    WaitForSingleObject(t, INFINITE);
    CloseHandle(t);
    printf("%s %s a new thread (CreateThread): x87=%04x mxcsr=%04x _controlfp(0,0)=%x\n", sec, dll, thread_cw, thread_mxcsr, thread_control);
    /* The first thread rounds toward zero, 24 bits, with flags raised: a
     * thread made now. */
    set_cw(0x0C7F);
    _mm_setcsr(0x7F80 | 0x3F);
    t = CreateThread(NULL, 0, thread_start, NULL, 0, NULL);
    WaitForSingleObject(t, INFINITE);
    CloseHandle(t);
    printf("%s %s a new thread of a thread with x87=0c7f mxcsr=7fbf: x87=%04x mxcsr=%04x _controlfp(0,0)=%x\n", sec, dll, thread_cw, thread_mxcsr, thread_control);
    if (begin) {
        t = (HANDLE)begin(NULL, 0, thread_start_crt, NULL, 0, NULL);
        WaitForSingleObject(t, INFINITE);
        CloseHandle(t);
        printf("%s %s a new thread of it (_beginthreadex): x87=%04x mxcsr=%04x _controlfp(0,0)=%x\n", sec, dll, thread_cw, thread_mxcsr, thread_control);
    }
    printf("%s %s the first thread after them: x87=%04x mxcsr=%04x\n", sec, dll, cw(), _mm_getcsr());
    reset();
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

static void fpctl(void)
{
    static const char *names[] = { "_controlfp", "_control87" };
    ControlS control_s = (ControlS)need("_controlfp_s");
    Control2 control_2 = (Control2)need("__control87_2");
    F0 fpreset = (F0)need("_fpreset");
    size_t i, n;
    handle_invalid();
    for (n = 0; n < 2; n++) {
        F2 f = (F2)need(names[n]);
        if (!f)
            continue;
        for (i = 0; i < CASES; i++) {
            unsigned r = 0, c, m, after = 0, fault = 0;
            reset();
            invalid = 0;
            __try {
                r = f(cases[i][0], cases[i][1]);
                after = f(0, 0);
            } __except (EXCEPTION_EXECUTE_HANDLER) {
                fault = GetExceptionCode();
            }
            c = cw();
            m = _mm_getcsr();
            reset();
            printf("%s %s %s(%x,%x): %x then (0,0)=%x x87=%04x mxcsr=%04x invalid=%d fault=%x\n", sec, dll, names[n],
                   cases[i][0], cases[i][1], r, after, c, m, invalid, fault);
        }
        /* What it answers for words the program loaded itself. */
        {
            static const unsigned raw[][2] = {
                { 0x0C7F, 0x1F80 }, { 0x027F, 0x7F80 }, { 0x037F, 0x1F80 }, { 0x007F, 0x1F80 }, { 0x127F, 0x1F80 },
                { 0x0240, 0x1F80 }, { 0x027F, 0x0000 }, { 0x027F, 0x9FC0 }, { 0x027F, 0x1FBF }, { 0x0A7F, 0x5F80 },
                { 0x027E, 0x1F80 }, { 0x027F, 0x1F00 }, { 0x027D, 0x1F80 }, { 0x027F, 0x1E80 }, { 0x017F, 0x1F80 },
            };
            for (i = 0; i < sizeof raw / sizeof raw[0]; i++) {
                unsigned r;
                reset();
                set_cw(raw[i][0]);
                _mm_setcsr(raw[i][1]);
                r = f(0, 0);
                reset();
                printf("%s %s %s(0,0) with x87=%04x mxcsr=%04x: %x\n", sec, dll, names[n], raw[i][0], raw[i][1], r);
            }
        }
    }
    if (control_s) {
        unsigned fault = 0;
        int r = -1;
        for (i = 0; i < CASES; i++) {
            unsigned now = 0x5A5A5A5A, c, m;
            fault = 0;
            reset();
            invalid = 0;
            __try {
                r = control_s(&now, cases[i][0], cases[i][1]);
            } __except (EXCEPTION_EXECUTE_HANDLER) {
                fault = GetExceptionCode();
            }
            c = cw();
            m = _mm_getcsr();
            reset();
            printf("%s %s _controlfp_s(&now,%x,%x): %d now=%x x87=%04x mxcsr=%04x invalid=%d fault=%x\n", sec, dll,
                   cases[i][0], cases[i][1], r, now, c, m, invalid, fault);
        }
        reset();
        invalid = 0;
        fault = 0;
        __try {
            r = control_s(NULL, 0x300, 0x300);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            fault = GetExceptionCode();
        }
        i = cw();
        n = _mm_getcsr();
        reset();
        printf("%s %s _controlfp_s(NULL,300,300): %d x87=%04x mxcsr=%04x invalid=%d fault=%x\n", sec, dll, r, (unsigned)i, (unsigned)n, invalid, fault);
    }
    if (control_2) {
        for (i = 0; i < CASES; i++) {
            unsigned x = 0x5A5A5A5A, s = 0x5A5A5A5A, c, m, fault = 0;
            int r = -1;
            reset();
            invalid = 0;
            __try {
                r = control_2(cases[i][0], cases[i][1], &x, &s);
            } __except (EXCEPTION_EXECUTE_HANDLER) {
                fault = GetExceptionCode();
            }
            c = cw();
            m = _mm_getcsr();
            reset();
            printf("%s %s __control87_2(%x,%x,&x87,&sse): %d x87 word=%x sse word=%x x87=%04x mxcsr=%04x invalid=%d fault=%x\n", sec, dll,
                   cases[i][0], cases[i][1], r, x, s, c, m, invalid, fault);
        }
        {
            unsigned x = 0x5A5A5A5A, s = 0x5A5A5A5A, c, m;
            int r;
            reset();
            r = control_2(0x300, 0x300, &x, NULL);
            c = cw();
            m = _mm_getcsr();
            reset();
            printf("%s %s __control87_2(300,300,&x87,NULL): %d x87 word=%x x87=%04x mxcsr=%04x\n", sec, dll, r, x, c, m);
            r = control_2(0x300, 0x300, NULL, &s);
            c = cw();
            m = _mm_getcsr();
            reset();
            printf("%s %s __control87_2(300,300,NULL,&sse): %d sse word=%x x87=%04x mxcsr=%04x\n", sec, dll, r, s, c, m);
            r = control_2(0x300, 0x300, NULL, NULL);
            c = cw();
            m = _mm_getcsr();
            reset();
            printf("%s %s __control87_2(300,300,NULL,NULL): %d x87=%04x mxcsr=%04x\n", sec, dll, r, c, m);
        }
    }
    if (fpreset) {
        unsigned c, m, s, r;
        reset();
        set_cw(0x0C7F);
        _mm_setcsr(0x7F80);
        sse(DIV, 1.0, 0.0);
        x87(DIV, 1.0, 0.0);
        r = fpreset();
        c = cw();
        m = _mm_getcsr();
        s = sw();
        reset();
        printf("%s %s _fpreset with x87=0c7f mxcsr=7f80 and a division by zero in both: x87=%04x mxcsr=%04x x87 status=%04x\n", sec, dll, c, m, s);
        (void)r;
    }
}

/* ── fpround: what the program's own arithmetic gives ── */

static void fpround(void)
{
    F2 control = (F2)need("_controlfp");
    I1 setround = (I1)get("fesetround");
    static const unsigned modes[] = { 0, 0x100, 0x200, 0x300 };
    size_t i;
    if (!control)
        return;
    for (i = 0; i < 4; i++) {
        unsigned long long a, b, c, d;
        reset();
        control(modes[i], 0x300);
        a = bits(sse(DIV, 1.0, 3.0));
        b = bits(sse(DIV, -1.0, 3.0));
        c = bits(x87(DIV, 1.0, 3.0));
        d = bits(x87(DIV, -1.0, 3.0));
        reset();
        printf("%s %s _controlfp(%x,300): sse 1/3=%016llx -1/3=%016llx x87 1/3=%016llx -1/3=%016llx\n", sec, dll, modes[i], a, b, c, d);
    }
    for (i = 0; setround && i < 4; i++) {
        unsigned long long a, b, c, d;
        reset();
        setround((int)modes[i]);
        a = bits(sse(DIV, 1.0, 3.0));
        b = bits(sse(DIV, -1.0, 3.0));
        c = bits(x87(DIV, 1.0, 3.0));
        d = bits(x87(DIV, -1.0, 3.0));
        reset();
        printf("%s %s fesetround(%x): sse 1/3=%016llx -1/3=%016llx x87 1/3=%016llx -1/3=%016llx\n", sec, dll, modes[i], a, b, c, d);
    }
    /* Precision: 1 + (2^-53 + 2^-105) is 1 + 2^-52 in 53 bits, 1 in 64
     * bits stored as a double; 1/3 in 24 bits. */
    {
        static const unsigned pc[] = { 0, 0x10000, 0x20000 };
        for (i = 0; i < 3; i++) {
            unsigned long long a, b, c, d;
            reset();
            control(pc[i], 0x30000);
            a = bits(x87(ADD, 1.0, from_bits(0x3CA0000000000001ull)));
            b = bits(x87(DIV, 1.0, 3.0));
            c = bits(sse(ADD, 1.0, from_bits(0x3CA0000000000001ull)));
            d = bits(sse(DIV, 1.0, 3.0));
            reset();
            printf("%s %s _controlfp(%x,30000): x87 1+tiny=%016llx 1/3=%016llx sse 1+tiny=%016llx 1/3=%016llx\n", sec, dll, pc[i], a, b, c, d);
        }
    }
    /* Denormals: the smallest normal halved, and a denormal times 2^60. */
    {
        static const unsigned dn[] = { 0, 0x01000000, 0x02000000, 0x03000000 };
        for (i = 0; i < 4; i++) {
            unsigned long long a, b, c, d;
            reset();
            control(dn[i], 0x03000000);
            a = bits(sse(DIV, from_bits(0x0010000000000000ull), 2.0));
            b = bits(sse(MUL, from_bits(0x0000000000000001ull), from_bits(0x43B0000000000000ull)));
            c = bits(x87(DIV, from_bits(0x0010000000000000ull), 2.0));
            d = bits(x87(MUL, from_bits(0x0000000000000001ull), from_bits(0x43B0000000000000ull)));
            reset();
            printf("%s %s _controlfp(%x,3000000): sse min/2=%016llx denormal*2^60=%016llx x87 min/2=%016llx denormal*2^60=%016llx\n", sec, dll, dn[i], a, b, c, d);
        }
    }
}

/* ── fpstatus: _statusfp and _clearfp after each exception ── */

static void raise_kind(int kind, int unit)
{
    double (*op)(int, double, double) = unit ? x87 : sse;
    switch (kind) {
    case 0: op(DIV, 1.0, 3.0); break;                                       /* inexact */
    case 1: op(DIV, 1.0, 0.0); break;                                       /* division by zero */
    case 2: op(DIV, 0.0, 0.0); break;                                       /* invalid */
    case 3: op(MUL, from_bits(0x7FEFFFFFFFFFFFFFull), from_bits(0x7FEFFFFFFFFFFFFFull)); break; /* overflow */
    case 4: op(MUL, from_bits(0x0010000000000000ull), from_bits(0x0010000000000000ull)); break; /* underflow */
    case 5: op(ADD, from_bits(0x0000000000000001ull), 1.0); break;          /* a denormal operand */
    default: break;                                                         /* nothing */
    }
}

static const char *kinds[] = { "inexact", "division by zero", "invalid", "overflow", "underflow", "denormal operand", "nothing" };

static void fpstatus(void)
{
    F0 statusfp = (F0)need("_statusfp");
    F0 clearfp = (F0)need("_clearfp");
    Status2 statusfp2 = (Status2)need("_statusfp2");
    int kind, unit;
    for (unit = 0; unit < 2; unit++) {
        for (kind = 0; kind < 7; kind++) {
            unsigned s = 0, x = 0, m = 0, c = 0, s2 = 0, x2 = 0, m2 = 0, a = 0x5A5A5A5A, b = 0x5A5A5A5A;
            reset();
            raise_kind(kind, unit);
            x = sw() & 0xFF;
            m = _mm_getcsr() & 0x3F;
            if (statusfp)
                s = statusfp();
            if (statusfp2)
                statusfp2(&a, &b);
            if (clearfp)
                c = clearfp();
            x2 = sw() & 0xFF;
            m2 = _mm_getcsr() & 0x3F;
            if (statusfp)
                s2 = statusfp();
            reset();
            printf("%s %s %s in %s: x87 status=%02x mxcsr flags=%02x _statusfp=%x _clearfp=%x then x87 status=%02x mxcsr flags=%02x _statusfp=%x",
                   sec, dll, kinds[kind], unit ? "x87" : "sse", x, m, s, c, x2, m2, s2);
            if (statusfp2)
                printf(" _statusfp2 x87=%x sse=%x", a, b);
            printf("\n");
        }
    }
}

/* ── fenv: the C99 functions (UCRT) ── */

static void state_line(const char *what, int r)
{
    F0 statusfp = (F0)get("_statusfp");
    unsigned c = cw(), m = _mm_getcsr(), s = sw() & 0xFF, st = 0, fault = 0;
    __try {
        st = statusfp ? statusfp() : 0;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        fault = GetExceptionCode();
    }
    reset();
    printf("%s %s %s: %d x87=%04x status=%02x mxcsr=%04x _statusfp=%x", sec, dll, what, r, c, s, m, st);
    if (fault)
        printf(" fault=%x", fault);
    printf("\n");
}

static void raise_both(void)
{
    sse(DIV, 1.0, 0.0);
    x87(DIV, 1.0, 0.0);
    sse(DIV, 1.0, 3.0);
    x87(DIV, 1.0, 3.0);
}

static void fenv(void)
{
    F0 getround = (F0)need("fegetround");
    I1 setround = (I1)need("fesetround");
    IP getenv_ = (IP)need("fegetenv");
    IP setenv_ = (IP)need("fesetenv");
    IP hold = (IP)need("feholdexcept");
    IP update = (IP)need("feupdateenv");
    I1 clear = (I1)need("feclearexcept");
    I1 test = (I1)need("fetestexcept");
    I1 raise_ = (I1)need("feraiseexcept");
    IPI getflag = (IPI)need("fegetexceptflag");
    IPI setflag = (IPI)need("fesetexceptflag");
    unsigned char *dfl = (unsigned char *)need("_Fenv1");
    unsigned char env[32];
    char what[256];
    size_t i;
    if (dfl) {
        printf("%s %s _Fenv1: ", sec, dll);
        hex(dfl, 8);
        printf("\n");
    }
    if (getround) {
        reset();
        printf("%s %s fegetround: %x\n", sec, dll, getround());
        set_cw(0x0E7F);
        printf("%s %s fegetround with x87=0e7f mxcsr=1f80: %x\n", sec, dll, getround());
        reset();
        _mm_setcsr(0x5F80);
        printf("%s %s fegetround with x87=027f mxcsr=5f80: %x\n", sec, dll, getround());
        reset();
    }
    if (setround) {
        static const int values[] = { 0, 0x100, 0x200, 0x300, 0x400, 1, 0x301, -1 };
        for (i = 0; i < sizeof values / sizeof values[0]; i++) {
            int r;
            reset();
            r = setround(values[i]);
            sprintf(what, "fesetround(%x)", values[i]);
            state_line(what, r);
        }
    }
    if (getenv_) {
        int r;
        reset();
        memset(env, 0x5A, sizeof env);
        r = getenv_(env);
        printf("%s %s fegetenv: %d ", sec, dll, r);
        hex(env, 16);
        printf("\n");
        reset();
        set_cw(0x0E7E);
        _mm_setcsr(0x5F00);
        raise_both();
        memset(env, 0x5A, sizeof env);
        r = getenv_(env);
        reset();
        printf("%s %s fegetenv with x87=0e7e mxcsr=5f00, a division by zero and an inexact result in both: %d ", sec, dll, r);
        hex(env, 16);
        printf("\n");
        reset();
        set_cw(0x0A7F);
        memset(env, 0x5A, sizeof env);
        r = getenv_(env);
        reset();
        printf("%s %s fegetenv with x87=0a7f mxcsr=1f80: %d ", sec, dll, r);
        hex(env, 16);
        printf("\n");
        _mm_setcsr(0x3F80);
        memset(env, 0x5A, sizeof env);
        r = getenv_(env);
        reset();
        printf("%s %s fegetenv with x87=027f mxcsr=3f80: %d ", sec, dll, r);
        hex(env, 16);
        printf("\n");
    }
    if (setenv_) {
        static const unsigned envs[][2] = {
            { 0x3F00003F, 0 }, { 0x3F00033F, 0 }, { 0x3F00013F, 0x08000008 }, { 0x3F00003F, 0x1F00001F },
            { 0x3F00003E, 0 }, { 0x3E00003F, 0 }, { 0x0000003F, 0 }, { 0x3F000000, 0 }, { 0, 0 },
            { 0x3F00023F, 0x00000001 }, { 0x3F00003F, 0x01000000 }, { 0xFFFFFFFF, 0 },
        };
        int r;
        for (i = 0; i < sizeof envs / sizeof envs[0]; i++) {
            reset();
            set_cw(0x067F);
            raise_both();
            memcpy(env, envs[i], 8);
            r = -99;
            __try {
                r = setenv_(env);
            } __except (EXCEPTION_EXECUTE_HANDLER) {
                r = -98;
            }
            sprintf(what, "fesetenv({%x,%x}) with x87=067f, a division by zero and an inexact result in both", envs[i][0], envs[i][1]);
            state_line(what, r);
        }
        if (dfl) {
            reset();
            set_cw(0x0E7E);
            _mm_setcsr(0x7F00);
            raise_both();
            r = setenv_(dfl);
            state_line("fesetenv(&_Fenv1) with x87=0e7e mxcsr=7f00, a division by zero and an inexact result in both", r);
        }
    }
    if (hold) {
        int r;
        reset();
        set_cw(0x0E7E);
        _mm_setcsr(0x5F00);
        raise_both();
        memset(env, 0x5A, sizeof env);
        r = hold(env);
        printf("%s %s feholdexcept's block: ", sec, dll);
        hex(env, 16);
        printf("\n");
        state_line("feholdexcept with x87=0e7e mxcsr=5f00, a division by zero and an inexact result in both", r);
        {
            static const unsigned raw[][2] = { { 0x027F, 0x1F80 }, { 0x0E7F, 0x7F80 }, { 0x027F, 0x1F00 }, { 0x027E, 0x1F80 }, { 0x027F, 0x7F80 },
                                               { 0x027D, 0x1E80 }, { 0x027D, 0x1F80 }, { 0x027F, 0x1E80 }, { 0x027F, 0x9FC0 } };
            for (i = 0; i < sizeof raw / sizeof raw[0]; i++) {
                reset();
                set_cw(raw[i][0]);
                _mm_setcsr(raw[i][1]);
                raise_both();
                memset(env, 0x5A, sizeof env);
                r = -99;
                __try {
                    r = hold(env);
                } __except (EXCEPTION_EXECUTE_HANDLER) {
                    r = -98;
                }
                sprintf(what, "feholdexcept with x87=%04x mxcsr=%04x, a division by zero and an inexact result in both", raw[i][0], raw[i][1]);
                state_line(what, r);
                printf("%s %s its block: ", sec, dll);
                hex(env, 16);
                printf("\n");
            }
        }
    }
    /* Where each part of the two words is in the block, and what a
     * block with one bit changed sets. */
    if (getenv_) {
        static const unsigned raw[][2] = {
            { 0x027F, 0x9FC0 }, { 0x027F, 0x1FC0 }, { 0x027F, 0x9F80 }, { 0x127F, 0x1F80 }, { 0x007F, 0x1F80 }, { 0x037F, 0x1F80 },
            { 0x017F, 0x1F80 }, { 0x027D, 0x1E80 }, { 0x067F, 0x3F80 }, { 0x0E7F, 0x7F80 }, { 0x0A7F, 0x5F80 }, { 0x0240, 0x0000 },
        };
        int r;
        for (i = 0; i < sizeof raw / sizeof raw[0]; i++) {
            reset();
            set_cw(raw[i][0]);
            _mm_setcsr(raw[i][1]);
            memset(env, 0x5A, sizeof env);
            r = getenv_(env);
            reset();
            printf("%s %s fegetenv with x87=%04x mxcsr=%04x and nothing raised: %d ", sec, dll, raw[i][0], raw[i][1], r);
            hex(env, 16);
            printf("\n");
            if (setenv_) {
                /* And back, from the first state with exceptions raised. */
                raise_both();
                r = -99;
                __try {
                    r = setenv_(env);
                } __except (EXCEPTION_EXECUTE_HANDLER) {
                    r = -98;
                }
                sprintf(what, "fesetenv(that block of x87=%04x mxcsr=%04x) after a division by zero and an inexact result in both", raw[i][0], raw[i][1]);
                state_line(what, r);
            }
        }
        if (setenv_) {
            unsigned first[2];
            int bit;
            reset();
            getenv_(env);
            memcpy(first, env, 8);
            for (bit = 0; bit < 32; bit++) {
                unsigned changed[2];
                changed[0] = first[0] ^ (1u << bit);
                changed[1] = first[1];
                reset();
                r = -99;
                __try {
                    r = setenv_(changed);
                } __except (EXCEPTION_EXECUTE_HANDLER) {
                    r = -98;
                }
                sprintf(what, "fesetenv(the first state's block with control bit %d changed)", bit);
                state_line(what, r);
            }
            for (bit = 0; bit < 32; bit++) {
                unsigned changed[2];
                changed[0] = first[0];
                changed[1] = first[1] ^ (1u << bit);
                reset();
                r = -99;
                __try {
                    r = setenv_(changed);
                } __except (EXCEPTION_EXECUTE_HANDLER) {
                    r = -98;
                }
                sprintf(what, "fesetenv(the first state's block with status bit %d changed)", bit);
                state_line(what, r);
            }
        }
    }
    if (getflag && setflag) {
        static const int masks[] = { 0x1F, 0x08, 0x3F };
        for (i = 0; i < sizeof masks / sizeof masks[0]; i++) {
            unsigned flag = 0x5A5A5A5A;
            int r;
            reset();
            raise_both();
            getflag(&flag, 0x1F);
            reset();
            r = -99;
            __try {
                r = setflag(&flag, masks[i]);
            } __except (EXCEPTION_EXECUTE_HANDLER) {
                r = -98;
            }
            sprintf(what, "fesetexceptflag(&%x as fegetexceptflag gave it,%x)", flag, masks[i]);
            state_line(what, r);
        }
    }
    if (update && getenv_) {
        int r;
        reset();
        getenv_(env);
        set_cw(0x0E7F);
        _mm_setcsr(0x5F80);
        raise_both();
        r = update(env);
        state_line("feupdateenv(the first state) with x87=0e7f mxcsr=5f80, a division by zero and an inexact result in both", r);
    }
    if (clear) {
        static const int masks[] = { 0x08, 0x01, 0x1F, 0, 0x20, 0x3F };
        for (i = 0; i < sizeof masks / sizeof masks[0]; i++) {
            int r;
            reset();
            raise_both();
            r = clear(masks[i]);
            sprintf(what, "feclearexcept(%x) after a division by zero and an inexact result in both", masks[i]);
            state_line(what, r);
        }
    }
    if (test) {
        static const int masks[] = { 0x1F, 0x08, 0x01, 0x10, 0x3F, 0 };
        int unit;
        for (unit = 0; unit < 2; unit++) {
            for (i = 0; i < sizeof masks / sizeof masks[0]; i++) {
                int r;
                reset();
                raise_kind(1, unit);
                raise_kind(0, unit);
                r = test(masks[i]);
                reset();
                printf("%s %s fetestexcept(%x) after a division by zero and an inexact result in %s: %x\n", sec, dll, masks[i], unit ? "x87" : "sse", r);
            }
        }
    }
    if (raise_) {
        static const int masks[] = { 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F, 0x20, 0 };
        for (i = 0; i < sizeof masks / sizeof masks[0]; i++) {
            int r;
            reset();
            r = raise_(masks[i]);
            sprintf(what, "feraiseexcept(%x)", masks[i]);
            state_line(what, r);
        }
    }
    if (getflag && setflag) {
        static const int masks[] = { 0x1F, 0x08, 0x01, 0x10 };
        for (i = 0; i < sizeof masks / sizeof masks[0]; i++) {
            unsigned flag = 0x5A5A5A5A;
            int r;
            reset();
            raise_both();
            r = getflag(&flag, masks[i]);
            reset();
            printf("%s %s fegetexceptflag(&flag,%x) after a division by zero and an inexact result in both: %d flag=%x\n", sec, dll, masks[i], r, flag);
            flag = 0x1F;
            r = setflag(&flag, masks[i]);
            sprintf(what, "fesetexceptflag(&1f,%x)", masks[i]);
            state_line(what, r);
            raise_both();
            flag = 0;
            r = setflag(&flag, masks[i]);
            sprintf(what, "fesetexceptflag(&0,%x) after a division by zero and an inexact result in both", masks[i]);
            state_line(what, r);
        }
    }
}

/* ── complex: _Cbuild and the complex.h functions ── */

typedef struct { double v[2]; } DC;
typedef struct { float v[2]; } FC;

static unsigned fbits(float v)
{
    unsigned b;
    memcpy(&b, &v, 4);
    return b;
}

static void show_dc(const char *name, const char *args, DC z)
{
    printf("%s %s %s(%s): re=%016llx im=%016llx\n", sec, dll, name, args, bits(z.v[0]), bits(z.v[1]));
}

static void show_fc(const char *name, const char *args, FC z)
{
    printf("%s %s %s(%s): re=%08x im=%08x\n", sec, dll, name, args, fbits(z.v[0]), fbits(z.v[1]));
}

static void complex_(void)
{
    static const char *to_complex[] = { "cacos", "cacosh", "casin", "casinh", "catan", "catanh", "ccos", "ccosh", "cexp", "clog",
                                        "clog10", "conj", "cproj", "csin", "csinh", "csqrt", "ctan", "ctanh" };
    static const char *to_real[] = { "cabs", "carg", "cimag", "creal", "norm" };
    static const double points[][2] = { { 1.5, -2.25 }, { -0.5, 0.75 }, { 0.0, 0.0 }, { 3.0, 4.0 } };
    char name[32], args[64];
    size_t i, k;
    int variant;
    /* How the structures travel, by calls that do not use them. */
    {
        void *build = need("_Cbuild"), *fbuild = need("_FCbuild"), *lbuild = need("_LCbuild");
        void *cabs_ = get("cabs"), *cabsf_ = get("cabsf"), *conjf_ = get("conjf"), *conj_ = get("conj");
        DC z = { { 0, 0 } }, in = { { 3.0, 4.0 } };
        FC fin = { { 3.0f, 4.0f } };
        uint64_t raw;
        unsigned char frame[32];
        memset(frame, 0x5A, sizeof frame);
        printf("%s %s sizes: _Dcomplex=%u _Fcomplex=%u\n", sec, dll, (unsigned)sizeof(DC), (unsigned)sizeof(FC));
        if (build) {
            uintptr_t r = ((uintptr_t (__cdecl *)(void *, double, double))build)(frame, 1.5, -2.25);
            printf("%s %s _Cbuild(1.5,-2.25) called as (hidden, re, im): returns %s, the block ", sec, dll, r == (uintptr_t)frame ? "the hidden pointer" : "something else");
            hex(frame, 24);
            printf("\n");
            z = ((DC (__cdecl *)(double, double))build)(1.5, -2.25);
            show_dc("_Cbuild", "1.5,-2.25", z);
        }
        if (lbuild) {
            z = ((DC (__cdecl *)(double, double))lbuild)(1.5, -2.25);
            show_dc("_LCbuild", "1.5,-2.25", z);
        }
        if (fbuild) {
            raw = ((uint64_t (__cdecl *)(float, float))fbuild)(1.5f, -2.25f);
            printf("%s %s _FCbuild(1.5,-2.25) called as returning a 64-bit integer: %016llx\n", sec, dll, (unsigned long long)raw);
            show_fc("_FCbuild", "1.5,-2.25", ((FC (__cdecl *)(float, float))fbuild)(1.5f, -2.25f));
        }
#ifdef _WIN64
        if (cabs_)
            printf("%s %s cabs called with a pointer to {3,4}: %016llx\n", sec, dll, bits(((double (__cdecl *)(void *))cabs_)(&in)));
        if (cabsf_) {
            memcpy(&raw, &fin, 8);
            printf("%s %s cabsf called with {3,4} as a 64-bit integer: %08x\n", sec, dll, fbits(((float (__cdecl *)(uint64_t))cabsf_)(raw)));
        }
        if (conj_) {
            uintptr_t r;
            memset(frame, 0x5A, sizeof frame);
            r = ((uintptr_t (__cdecl *)(void *, void *))conj_)(frame, &in);
            printf("%s %s conj called as (hidden, pointer to {3,4}): returns %s, the block ", sec, dll, r == (uintptr_t)frame ? "the hidden pointer" : "something else");
            hex(frame, 24);
            printf("\n");
        }
        if (conjf_) {
            memcpy(&raw, &fin, 8);
            printf("%s %s conjf called with {3,4} as a 64-bit integer, returning one: %016llx\n", sec, dll, (unsigned long long)((uint64_t (__cdecl *)(uint64_t))conjf_)(raw));
        }
#else
        if (cabs_)
            printf("%s %s cabs called with two doubles on the stack: %016llx\n", sec, dll, bits(((double (__cdecl *)(double, double))cabs_)(3.0, 4.0)));
        if (cabsf_)
            printf("%s %s cabsf called with two floats on the stack: %08x\n", sec, dll, fbits(((float (__cdecl *)(float, float))cabsf_)(3.0f, 4.0f)));
        if (conj_) {
            uintptr_t r;
            memset(frame, 0x5A, sizeof frame);
            r = ((uintptr_t (__cdecl *)(void *, double, double))conj_)(frame, 3.0, 4.0);
            printf("%s %s conj called as (hidden, two doubles): returns %s, the block ", sec, dll, r == (uintptr_t)frame ? "the hidden pointer" : "something else");
            hex(frame, 24);
            printf("\n");
        }
        if (conjf_)
            printf("%s %s conjf called with two floats on the stack, returning a 64-bit integer: %016llx\n", sec, dll, (unsigned long long)((uint64_t (__cdecl *)(float, float))conjf_)(3.0f, 4.0f));
        (void)in; (void)fin;
#endif
    }
    /* The values. variant 0: double, 1: float (f), 2: long double (l). */
    for (variant = 0; variant < 3; variant++) {
        const char *suffix = variant == 1 ? "f" : variant == 2 ? "l" : "";
        for (i = 0; i < sizeof to_complex / sizeof to_complex[0]; i++) {
            void *f;
            sprintf(name, "%s%s", to_complex[i], suffix);
            f = need(name);
            for (k = 0; f && k < 4; k++) {
                sprintf(args, "%g,%g", points[k][0], points[k][1]);
                if (variant == 1) {
                    FC z = { { (float)points[k][0], (float)points[k][1] } };
                    show_fc(name, args, ((FC (__cdecl *)(FC))f)(z));
                } else {
                    DC z = { { points[k][0], points[k][1] } };
                    show_dc(name, args, ((DC (__cdecl *)(DC))f)(z));
                }
            }
        }
        for (i = 0; i < sizeof to_real / sizeof to_real[0]; i++) {
            void *f;
            sprintf(name, "%s%s", to_real[i], suffix);
            f = need(name);
            for (k = 0; f && k < 4; k++) {
                sprintf(args, "%g,%g", points[k][0], points[k][1]);
                if (variant == 1) {
                    FC z = { { (float)points[k][0], (float)points[k][1] } };
                    printf("%s %s %s(%s): %08x\n", sec, dll, name, args, fbits(((float (__cdecl *)(FC))f)(z)));
                } else {
                    DC z = { { points[k][0], points[k][1] } };
                    printf("%s %s %s(%s): %016llx\n", sec, dll, name, args, bits(((double (__cdecl *)(DC))f)(z)));
                }
            }
        }
        {
            void *f;
            sprintf(name, "cpow%s", suffix);
            f = need(name);
            for (k = 0; f && k < 3; k++) {
                sprintf(args, "%g,%g to %g,%g", points[k][0], points[k][1], points[k + 1][0], points[k + 1][1]);
                if (variant == 1) {
                    FC x = { { (float)points[k][0], (float)points[k][1] } }, y = { { (float)points[k + 1][0], (float)points[k + 1][1] } };
                    show_fc(name, args, ((FC (__cdecl *)(FC, FC))f)(x, y));
                } else {
                    DC x = { { points[k][0], points[k][1] } }, y = { { points[k + 1][0], points[k + 1][1] } };
                    show_dc(name, args, ((DC (__cdecl *)(DC, DC))f)(x, y));
                }
            }
            sprintf(name, "_%sCmulcc", variant == 1 ? "F" : variant == 2 ? "L" : "");
            f = need(name);
            for (k = 0; f && k < 3; k++) {
                sprintf(args, "%g,%g by %g,%g", points[k][0], points[k][1], points[k + 1][0], points[k + 1][1]);
                if (variant == 1) {
                    FC x = { { (float)points[k][0], (float)points[k][1] } }, y = { { (float)points[k + 1][0], (float)points[k + 1][1] } };
                    show_fc(name, args, ((FC (__cdecl *)(FC, FC))f)(x, y));
                } else {
                    DC x = { { points[k][0], points[k][1] } }, y = { { points[k + 1][0], points[k + 1][1] } };
                    show_dc(name, args, ((DC (__cdecl *)(DC, DC))f)(x, y));
                }
            }
            sprintf(name, "_%sCmulcr", variant == 1 ? "F" : variant == 2 ? "L" : "");
            f = need(name);
            for (k = 0; f && k < 3; k++) {
                sprintf(args, "%g,%g by -3.5", points[k][0], points[k][1]);
                if (variant == 1) {
                    FC x = { { (float)points[k][0], (float)points[k][1] } };
                    show_fc(name, args, ((FC (__cdecl *)(FC, float))f)(x, -3.5f));
                } else {
                    DC x = { { points[k][0], points[k][1] } };
                    show_dc(name, args, ((DC (__cdecl *)(DC, double))f)(x, -3.5));
                }
            }
        }
    }
    /* Infinities and NaNs through the ones that only move parts. */
    {
        void *proj = get("cproj"), *abs_ = get("cabs"), *conj_ = get("conj"), *norm_ = get("norm"), *arg_ = get("carg");
        static const unsigned long long special[][2] = {
            { 0x7FF0000000000000ull, 0x3FF0000000000000ull }, { 0x3FF0000000000000ull, 0xFFF0000000000000ull },
            { 0x7FF8000000000000ull, 0x7FF0000000000000ull }, { 0x7FF8000000000000ull, 0x3FF0000000000000ull },
            { 0x8000000000000000ull, 0x8000000000000000ull }, { 0xFFF0000000000000ull, 0x8000000000000000ull },
            { 0x7FEFFFFFFFFFFFFFull, 0x7FEFFFFFFFFFFFFFull }, { 0x0000000000000001ull, 0x0000000000000001ull },
        };
        for (k = 0; k < sizeof special / sizeof special[0]; k++) {
            DC z = { { from_bits(special[k][0]), from_bits(special[k][1]) } };
            sprintf(args, "%016llx,%016llx", special[k][0], special[k][1]);
            if (proj)
                show_dc("cproj", args, ((DC (__cdecl *)(DC))proj)(z));
            if (conj_)
                show_dc("conj", args, ((DC (__cdecl *)(DC))conj_)(z));
            if (abs_)
                printf("%s %s cabs(%s): %016llx\n", sec, dll, args, bits(((double (__cdecl *)(DC))abs_)(z)));
            if (norm_)
                printf("%s %s norm(%s): %016llx\n", sec, dll, args, bits(((double (__cdecl *)(DC))norm_)(z)));
            if (arg_)
                printf("%s %s carg(%s): %016llx\n", sec, dll, args, bits(((double (__cdecl *)(DC))arg_)(z)));
        }
    }
}

/* ── mbstok ── */

typedef unsigned char *(__cdecl *Tok)(unsigned char *, const unsigned char *);
typedef unsigned char *(__cdecl *TokS)(unsigned char *, const unsigned char *, unsigned char **);
typedef unsigned char *(__cdecl *TokL)(unsigned char *, const unsigned char *, void *);
typedef unsigned char *(__cdecl *TokSL)(unsigned char *, const unsigned char *, unsigned char **, void *);

static const struct {
    const char *text, *delims;
} toks[] = {
    { "ab,cd;;ef", ",;" },
    { ",,ab,,", "," },
    { "", "," },
    { ",;,", ",;" },
    { "abc", "" },
    { "\x83\x5C,\x83\x41\\x", "\\," },
    { "a\x81\x40" "b\x81\x40\x81\x40" "c", "\x81\x40" },
    { "a\x81\x40" "b@c\x81", "@" },
    { "a\x81\x40" "b@c\x81", "\x81" },
    { "ab\x81", "," },
    { "a,\x81", "," },
    { "a\x81,b,c", "," },
    { "a\x81,b,c", "\x81," },
    { "a\x82\xA0" "b\x82\xA1" "c", "\x82\xA1" },
    { "a\xA0" "b\xE9" "c", "\xE9" },
    { "a b\tc", " \t" },
};
#define TOKS (sizeof toks / sizeof toks[0])

static void show_tokens(const char *what, int page, size_t i, unsigned char *buf, size_t len, unsigned char **tokens, int count, unsigned fault)
{
    int k;
    printf("%s %s %s page %d \"", sec, dll, what, page);
    hex(toks[i].text, strlen(toks[i].text));
    printf("\" by \"");
    hex(toks[i].delims, strlen(toks[i].delims));
    printf("\":");
    for (k = 0; k < count; k++) {
        if (!tokens[k]) {
            printf(" NULL");
        } else {
            printf(" %d=", (int)(tokens[k] - buf));
            hex(tokens[k], strlen((char *)tokens[k]));
        }
    }
    printf(" left ");
    hex(buf, len + 1);
    if (fault)
        printf(" fault=%x", fault);
    printf("\n");
}

static void mbstok(void)
{
    Tok tok = (Tok)need("_mbstok");
    TokS tok_s = (TokS)need("_mbstok_s");
    TokL tok_l = (TokL)need("_mbstok_l");
    TokSL tok_s_l = (TokSL)need("_mbstok_s_l");
    I1 setmbcp = (I1)need("_setmbcp");
    F0 getmbcp = (F0)need("_getmbcp");
    int *(__cdecl *errno_)(void) = (int *(__cdecl *)(void))need("_errno");
    void *(__cdecl *create_locale)(int, const char *) = (void *(__cdecl *)(int, const char *))need("_create_locale");
    char *(__cdecl *strtok_)(char *, const char *) = (char *(__cdecl *)(char *, const char *))need("strtok");
    static const int pages[] = { 1252, 932, 936, 949, 950 };
    unsigned char buf[64], *tokens[10], *context;
    size_t i, p;
    int count;
    handle_invalid();
    /* Before any text was given. */
    if (tok && errno_) {
        unsigned char *r = (unsigned char *)1;
        unsigned fault = 0;
        *errno_() = 0;
        __try {
            r = tok(NULL, (const unsigned char *)",");
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            fault = GetExceptionCode();
        }
        printf("%s %s _mbstok(NULL, \",\") first of all: %s errno=%d invalid=%d fault=%x\n", sec, dll, r == NULL ? "NULL" : r == (unsigned char *)1 ? "nothing" : "a token", *errno_(), invalid, fault);
    }
    for (p = 0; p < sizeof pages / sizeof pages[0]; p++) {
        int r = setmbcp ? setmbcp(pages[p]) : -2;
        printf("%s %s _setmbcp(%d): %d _getmbcp=%d\n", sec, dll, pages[p], r, getmbcp ? (int)getmbcp() : -1);
        for (i = 0; i < TOKS; i++) {
            size_t len = strlen(toks[i].text);
            unsigned fault = 0;
            if (tok) {
                memset(buf, 0, sizeof buf);
                memcpy(buf, toks[i].text, len);
                count = 0;
                __try {
                    tokens[count] = tok(buf, (const unsigned char *)toks[i].delims);
                    while (tokens[count++] && count < 8)
                        tokens[count] = tok(NULL, (const unsigned char *)toks[i].delims);
                    if (count < 9)
                        tokens[count++] = tok(NULL, (const unsigned char *)toks[i].delims);
                } __except (EXCEPTION_EXECUTE_HANDLER) {
                    fault = GetExceptionCode();
                }
                show_tokens("_mbstok", pages[p], i, buf, len, tokens, count, fault);
            }
            if (tok_s) {
                memset(buf, 0, sizeof buf);
                memcpy(buf, toks[i].text, len);
                count = 0;
                fault = 0;
                context = NULL;
                __try {
                    tokens[count] = tok_s(buf, (const unsigned char *)toks[i].delims, &context);
                    while (tokens[count++] && count < 8)
                        tokens[count] = tok_s(NULL, (const unsigned char *)toks[i].delims, &context);
                    if (count < 9)
                        tokens[count++] = tok_s(NULL, (const unsigned char *)toks[i].delims, &context);
                } __except (EXCEPTION_EXECUTE_HANDLER) {
                    fault = GetExceptionCode();
                }
                show_tokens("_mbstok_s", pages[p], i, buf, len, tokens, count, fault);
                printf("%s %s _mbstok_s page %d case %d: the context ends at %d\n", sec, dll, pages[p], (int)i, context ? (int)(context - buf) : -1);
            }
        }
    }
    /* The locale given, with another page set by _setmbcp. */
    if (setmbcp && create_locale) {
        void *japanese = create_locale(0, ".932"), *western = create_locale(0, ".1252");
        printf("%s %s _create_locale(.932): %s, (.1252): %s\n", sec, dll, japanese ? "a locale" : "NULL", western ? "a locale" : "NULL");
        for (p = 0; p < 2; p++) {
            setmbcp(p ? 932 : 1252);
            for (i = 5; i < 8; i++) {
                size_t len = strlen(toks[i].text);
                int which;
                for (which = 0; which < 3; which++) {
                    void *locale = which == 0 ? NULL : which == 1 ? japanese : western;
                    const char *label = which == 0 ? "NULL" : which == 1 ? ".932" : ".1252";
                    char what[64];
                    unsigned fault = 0;
                    if (which && !locale)
                        continue;
                    if (tok_l) {
                        memset(buf, 0, sizeof buf);
                        memcpy(buf, toks[i].text, len);
                        count = 0;
                        __try {
                            tokens[count] = tok_l(buf, (const unsigned char *)toks[i].delims, locale);
                            while (tokens[count++] && count < 8)
                                tokens[count] = tok_l(NULL, (const unsigned char *)toks[i].delims, locale);
                        } __except (EXCEPTION_EXECUTE_HANDLER) {
                            fault = GetExceptionCode();
                        }
                        sprintf(what, "_mbstok_l(%s)", label);
                        show_tokens(what, p ? 932 : 1252, i, buf, len, tokens, count, fault);
                    }
                    if (tok_s_l) {
                        memset(buf, 0, sizeof buf);
                        memcpy(buf, toks[i].text, len);
                        count = 0;
                        fault = 0;
                        context = NULL;
                        __try {
                            tokens[count] = tok_s_l(buf, (const unsigned char *)toks[i].delims, &context, locale);
                            while (tokens[count++] && count < 8)
                                tokens[count] = tok_s_l(NULL, (const unsigned char *)toks[i].delims, &context, locale);
                        } __except (EXCEPTION_EXECUTE_HANDLER) {
                            fault = GetExceptionCode();
                        }
                        sprintf(what, "_mbstok_s_l(%s)", label);
                        show_tokens(what, p ? 932 : 1252, i, buf, len, tokens, count, fault);
                    }
                }
            }
        }
    }
    if (setmbcp)
        setmbcp(1252);
    /* Whose place _mbstok(NULL) goes on from. */
    if (tok && strtok_) {
        char a[16] = "a b c", b[16] = "x y z";
        unsigned char *t;
        char *s;
        strtok_(a, " ");
        t = tok((unsigned char *)b, (const unsigned char *)" ");
        s = strtok_(NULL, " ");
        printf("%s %s strtok(\"a b c\"), _mbstok(\"x y z\"), strtok(NULL): %s\n", sec, dll, s ? s : "NULL");
        t = tok(NULL, (const unsigned char *)" ");
        printf("%s %s then _mbstok(NULL): %s\n", sec, dll, t ? (char *)t : "NULL");
    }
    /* The arguments the bounded forms refuse. */
    if (tok_s && errno_) {
        unsigned char text[8] = "a,b";
        unsigned char *r = (unsigned char *)1;
        unsigned fault = 0;
        int e;
#define REFUSED(label, call) \
        invalid = 0; fault = 0; *errno_() = 0; r = (unsigned char *)1; context = NULL; \
        __try { r = call; } __except (EXCEPTION_EXECUTE_HANDLER) { fault = GetExceptionCode(); } \
        e = *errno_(); \
        printf("%s %s %s: %s errno=%d invalid=%d fault=%x\n", sec, dll, label, r == NULL ? "NULL" : r == (unsigned char *)1 ? "nothing" : "a token", e, invalid, fault);
        REFUSED("_mbstok_s(NULL, \",\", &NULL)", tok_s(NULL, (const unsigned char *)",", &context))
        REFUSED("_mbstok_s(text, NULL, &context)", tok_s(text, NULL, &context))
        REFUSED("_mbstok_s(text, \",\", NULL)", tok_s(text, (const unsigned char *)",", NULL))
        if (tok) {
            REFUSED("_mbstok(text, NULL)", tok(text, NULL))
        }
        if (tok_s_l) {
            REFUSED("_mbstok_s_l(NULL, \",\", &NULL, NULL)", tok_s_l(NULL, (const unsigned char *)",", &context, NULL))
        }
    }
}

/* ── cxx: the C++ exception helpers ── */

/* The tables of a throw: 32-bit fields that are addresses in a 32-bit
 * program and offsets from the image in a 64-bit one. */
#ifdef _WIN64
#define REF(x) ((uint32_t)((char *)(x) - (char *)&__ImageBase))
#define PARAMS 4
#else
#define REF(x) ((uint32_t)(uintptr_t)(x))
#define PARAMS 3
#endif

typedef struct { void *vtable; void *spare; char name[24]; } Descriptor;
typedef struct { uint32_t properties, type; int32_t mdisp, pdisp, vdisp; uint32_t size, copy; } Catchable;
typedef struct { uint32_t count, types[2]; } Catchables;
typedef struct { uint32_t attributes, unwind, forward, catchables; } ThrowInfo;

static Descriptor d_int = { 0, 0, ".H" }, d_int_twin = { 0, 0, ".H" }, d_obj = { 0, 0, ".?AUObj@@" }, d_base = { 0, 0, ".?AUBase@@" },
                  d_other = { 0, 0, ".?AUOther@@" };
static Catchable c_int, c_obj, c_base, c_obj_copied;
static Catchables ca_int, ca_obj, ca_obj_copied;
static ThrowInfo t_int, t_obj, t_obj_plain, t_obj_const, t_obj_copied;

static int destroyed, copied;
static void *destroyed_this, *copied_this, *copied_from;
static int destructor_raises;

#ifdef _WIN64
static void destructor(void *self)
#else
static void __fastcall destructor(void *self, void *edx)
#endif
{
#ifndef _WIN64
    (void)edx;
#endif
    destroyed++;
    destroyed_this = self;
    if (destructor_raises)
        RaiseException(0xE0000001, 0, 0, NULL);
}

#ifdef _WIN64
static void *copier(void *self, void *from)
#else
static void *__fastcall copier(void *self, void *edx, void *from)
#endif
{
#ifndef _WIN64
    (void)edx;
#endif
    copied++;
    copied_this = self;
    copied_from = from;
    memcpy(self, from, 8);
    return self;
}

static void make_tables(void)
{
    c_int.properties = 1;
    c_int.type = REF(&d_int);
    c_int.pdisp = -1;
    c_int.size = 4;
    ca_int.count = 1;
    ca_int.types[0] = REF(&c_int);
    t_int.catchables = REF(&ca_int);

    c_obj.type = REF(&d_obj);
    c_obj.pdisp = -1;
    c_obj.size = 8;
    c_base.type = REF(&d_base);
    c_base.mdisp = 4;
    c_base.pdisp = -1;
    c_base.size = 4;
    ca_obj.count = 2;
    ca_obj.types[0] = REF(&c_obj);
    ca_obj.types[1] = REF(&c_base);
    t_obj.unwind = REF(destructor);
    t_obj.catchables = REF(&ca_obj);
    t_obj_plain.catchables = REF(&ca_obj);
    t_obj_const.attributes = 1;
    t_obj_const.unwind = REF(destructor);
    t_obj_const.catchables = REF(&ca_obj);

    c_obj_copied = c_obj;
    c_obj_copied.copy = REF(copier);
    ca_obj_copied.count = 1;
    ca_obj_copied.types[0] = REF(&c_obj_copied);
    t_obj_copied.unwind = REF(destructor);
    t_obj_copied.catchables = REF(&ca_obj_copied);
}

static void fill_record(EXCEPTION_RECORD *record, DWORD code, ULONG_PTR magic, void *object, ThrowInfo *info)
{
    memset(record, 0, sizeof *record);
    record->ExceptionCode = code;
    record->ExceptionFlags = EXCEPTION_NONCONTINUABLE;
    record->NumberParameters = PARAMS;
    record->ExceptionInformation[0] = magic;
    record->ExceptionInformation[1] = (ULONG_PTR)object;
    record->ExceptionInformation[2] = (ULONG_PTR)info;
#ifdef _WIN64
    record->ExceptionInformation[3] = info ? (ULONG_PTR)&__ImageBase : 0;
#endif
}

typedef void (__cdecl *Destruct)(void *, int);
typedef int (__cdecl *Filter)(void *, void *, int, void *);
typedef int (__cdecl *Register)(void *, void *);
typedef void (__cdecl *Unregister)(void *, int);
typedef int (__cdecl *Detect)(void *);
typedef void **(__cdecl *Current)(void);
typedef int *(__cdecl *Processing)(void);

static unsigned long long object[4];

static void destruct_case(Destruct f, const char *what, EXCEPTION_RECORD *record, int not_allowed)
{
    unsigned fault = 0;
    destroyed = 0;
    destroyed_this = NULL;
    __try {
        f(record, not_allowed);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        fault = GetExceptionCode();
    }
    printf("%s %s __DestructExceptionObject(%s, %d): destructor calls=%d this=%s fault=%x\n", sec, dll, what, not_allowed, destroyed,
           destroyed_this == NULL ? "NULL" : destroyed_this == (void *)object ? "the object" : "something else", fault);
}

static void destruct(void)
{
    Destruct f = (Destruct)need("__DestructExceptionObject");
    EXCEPTION_RECORD record;
    if (!f)
        return;
    make_tables();
    fill_record(&record, 0xE06D7363, 0x19930520, object, &t_obj);
    destruct_case(f, "a C++ exception with a destructor", &record, 0);
    destruct_case(f, "a C++ exception with a destructor", &record, 1);
    fill_record(&record, 0xE06D7363, 0x19930520, object, &t_obj_plain);
    destruct_case(f, "a C++ exception without a destructor", &record, 0);
    fill_record(&record, 0xE06D7363, 0x19930520, object, &t_int);
    destruct_case(f, "a C++ exception that is an int", &record, 0);
    fill_record(&record, 0xE06D7363, 0x19930520, object, NULL);
    destruct_case(f, "a C++ exception with no throw information", &record, 0);
    fill_record(&record, 0xE06D7363, 0x19930520, NULL, &t_obj);
    destruct_case(f, "a C++ exception with no object", &record, 0);
    fill_record(&record, 0xC0000005, 0x19930520, object, &t_obj);
    destruct_case(f, "an access violation with the same parameters", &record, 0);
    fill_record(&record, 0xE06D7363, 0x19930521, object, &t_obj);
    destruct_case(f, "magic 19930521", &record, 0);
    fill_record(&record, 0xE06D7363, 0x19930522, object, &t_obj);
    destruct_case(f, "magic 19930522", &record, 0);
    fill_record(&record, 0xE06D7363, 0x01994000, object, &t_obj);
    destruct_case(f, "magic 01994000", &record, 0);
    fill_record(&record, 0xE06D7363, 0x19930523, object, &t_obj);
    destruct_case(f, "magic 19930523", &record, 0);
    fill_record(&record, 0xE06D7363, 0x12345678, object, &t_obj);
    destruct_case(f, "magic 12345678", &record, 0);
    fill_record(&record, 0xE06D7363, 0x19930520, object, &t_obj);
    record.NumberParameters = PARAMS - 1;
    destruct_case(f, "one parameter fewer", &record, 0);
    record.NumberParameters = PARAMS + 1;
    destruct_case(f, "one parameter more", &record, 0);
    record.NumberParameters = 0;
    destruct_case(f, "no parameters", &record, 0);
    destruct_case(f, "NULL", NULL, 0);
}

/* A destructor that raises: its own process (it may end it). */
static void destruct_raising(int not_allowed)
{
    Destruct f = (Destruct)need("__DestructExceptionObject");
    EXCEPTION_RECORD record;
    if (!f)
        return;
    make_tables();
    destructor_raises = 1;
    fill_record(&record, 0xE06D7363, 0x19930520, object, &t_obj);
    printf("%s %s before\n", sec, dll);
    fflush(stdout);
    destruct_case(f, "a C++ exception whose destructor raises 0xE0000001", &record, not_allowed);
    fflush(stdout);
}

static const char *word_name(uintptr_t word, EXCEPTION_RECORD *a, CONTEXT *ac, EXCEPTION_RECORD *b, CONTEXT *bc, char *text)
{
    if (word == (uintptr_t)a) return "record A";
    if (word == (uintptr_t)ac) return "context A";
    if (word == (uintptr_t)b) return "record B";
    if (word == (uintptr_t)bc) return "context B";
    if (word == 0) return "0";
    if (word == (uintptr_t)0x5A5A5A5A5A5A5A5Aull) return "untouched";
    if (word == (uintptr_t)object) return "A's object";
    sprintf(text, "%llx", (unsigned long long)word);
    return text;
}

/* The inner registration, in a frame below the outer one's (where a
 * catch block inside a catch block has it). */
static __declspec(noinline) void nested(Register reg, Unregister unreg, EXCEPTION_POINTERS *pa, EXCEPTION_POINTERS *pb, void *object_b,
                                        uintptr_t *outer, unsigned words, Current current, Processing processing)
{
    uintptr_t storage_b[16];
    char text[32];
    unsigned i, fault = 0;
    int r = -1;
    memset(storage_b, 0x5A, sizeof storage_b);
    destroyed = 0;
    destroyed_this = NULL;
    __try {
        r = reg(pb, storage_b);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        fault = GetExceptionCode();
    }
    printf("%s %s __CxxRegisterExceptionObject(B, storage B) in a frame %s the first's: %d storage B=", sec, dll,
           (uintptr_t)storage_b < (uintptr_t)outer ? "below" : "above", r);
    for (i = 0; i < words; i++) {
        if (storage_b[i] == (uintptr_t)outer)
            printf("[the first storage]");
        else if (storage_b[i] == (uintptr_t)object_b)
            printf("[B's object]");
        else
            printf("[%s]", word_name(storage_b[i], pa->ExceptionRecord, pa->ContextRecord, pb->ExceptionRecord, pb->ContextRecord, text));
    }
    if (current)
        printf(" current=%s", word_name((uintptr_t)*current(), pa->ExceptionRecord, pa->ContextRecord, pb->ExceptionRecord, pb->ContextRecord, text));
    if (processing)
        printf(" processing=%d", *processing());
    printf(" destructor calls=%d fault=%x\n", destroyed, fault);
    fault = 0;
    __try {
        unreg(storage_b, 0);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        fault = GetExceptionCode();
    }
    printf("%s %s __CxxUnregisterExceptionObject(storage B, 0): destroyed %s", sec, dll,
           destroyed_this == object_b ? "B's object" : destroyed_this ? "something else" : "nothing");
    if (current)
        printf(" current=%s", word_name((uintptr_t)*current(), pa->ExceptionRecord, pa->ContextRecord, pb->ExceptionRecord, pb->ContextRecord, text));
    if (processing)
        printf(" processing=%d", *processing());
    printf(" destructor calls=%d fault=%x\n", destroyed, fault);
}

/* part 0: __CxxDetectRethrow, registering and unregistering; 1: a rethrow
 * seen while an exception is registered; 100 + N: case N of
 * __CxxExceptionFilter (each in a process of its own). */
static void cxx(int part)
{
    Filter filter = (Filter)need("__CxxExceptionFilter");
    Register reg = (Register)need("__CxxRegisterExceptionObject");
    Unregister unreg = (Unregister)need("__CxxUnregisterExceptionObject");
    F0 size = (F0)need("__CxxQueryExceptionSize");
    Detect detect = (Detect)need("__CxxDetectRethrow");
    Current current = (Current)get("__current_exception");
    Current current_context = (Current)get("__current_exception_context");
    Processing processing = (Processing)get("__processing_throw");
    static EXCEPTION_RECORD a, b, plain, rethrow;
    static CONTEXT ac, bc;
    EXCEPTION_POINTERS pa = { &a, &ac }, pb = { &b, &bc }, pplain = { &plain, &ac }, prethrow = { &rethrow, &bc };
    static unsigned long long object_b[4];
    uintptr_t storage[16], storage_b[16];
    char text[32], text2[32];
    unsigned i, words = 0, fault;
    int r;
    make_tables();
    object[0] = 0x1111111122222222ull;
    object[1] = 0x3333333344444444ull;
    object_b[0] = 0x5555555566666666ull;
    fill_record(&a, 0xE06D7363, 0x19930520, object, &t_obj);
    fill_record(&b, 0xE06D7363, 0x19930520, object_b, &t_obj);
    fill_record(&plain, 0xC0000005, 0, NULL, NULL);
    plain.NumberParameters = 2;
    fill_record(&rethrow, 0xE06D7363, 0x19930520, NULL, NULL);
#define SEEN() do { \
        if (current) printf(" current=%s", word_name((uintptr_t)*current(), &a, &ac, &b, &bc, text)); \
        if (current_context) printf(" context=%s", word_name((uintptr_t)*current_context(), &a, &ac, &b, &bc, text2)); \
        if (processing) printf(" processing=%d", *processing()); \
        printf(" destructor calls=%d fault=%x\n", destroyed, fault); \
    } while (0)
    if (size) {
        words = size() / sizeof(uintptr_t);
        printf("%s %s __CxxQueryExceptionSize: %u\n", sec, dll, size());
        if (words > 16)
            words = 16;
    }
    if (detect && part == 0) {
        static const char *names[] = { "a C++ exception", "a rethrow", "an access violation", "NULL" };
        EXCEPTION_POINTERS *all[4];
        all[0] = &pa; all[1] = &prethrow; all[2] = &pplain; all[3] = NULL;
        for (i = 0; i < 4; i++) {
            fault = 0;
            destroyed = 0;
            r = -1;
            __try {
                r = detect(all[i]);
            } __except (EXCEPTION_EXECUTE_HANDLER) {
                fault = GetExceptionCode();
            }
            printf("%s %s __CxxDetectRethrow(%s): %d", sec, dll, names[i], r);
            SEEN();
        }
        if (processing)
            *processing() = 0;
    }
    if (filter && part >= 100) {
        struct {
            const char *what;
            EXCEPTION_POINTERS *pointers;
            Descriptor *type;
            int flags;
            ThrowInfo *info;
        } cases[] = {
            { "NULL, catch (Obj)", NULL, &d_obj, 0, &t_obj },
            { "an access violation, catch (...)", &pplain, NULL, 0, NULL },
            { "an access violation, catch (...) flagged 0x40", &pplain, NULL, 0x40, NULL },
            { "an access violation, catch (Obj)", &pplain, &d_obj, 0, NULL },
            { "an Obj, catch (...)", &pa, NULL, 0, &t_obj },
            { "an Obj, catch (...) flagged 0x40", &pa, NULL, 0x40, &t_obj },
            { "an Obj, catch (Obj)", &pa, &d_obj, 0, &t_obj },
            { "an Obj, catch (Obj &)", &pa, &d_obj, 8, &t_obj },
            { "an Obj, catch (Base)", &pa, &d_base, 0, &t_obj },
            { "an Obj, catch (Base &)", &pa, &d_base, 8, &t_obj },
            { "an Obj, catch (Other)", &pa, &d_other, 0, &t_obj },
            { "an Obj, catch (int)", &pa, &d_int, 0, &t_obj },
            { "an Obj with a copy constructor, catch (Obj)", &pa, &d_obj, 0, &t_obj_copied },
            { "an Obj with a copy constructor, catch (Obj &)", &pa, &d_obj, 8, &t_obj_copied },
            { "a const Obj, catch (Obj &)", &pa, &d_obj, 8, &t_obj_const },
            { "a const Obj, catch (const Obj &)", &pa, &d_obj, 9, &t_obj_const },
            { "an int, catch (int)", &pa, &d_int, 0, &t_int },
            { "an int, catch (int) of another descriptor with the name", &pa, &d_int_twin, 0, &t_int },
            { "an int, catch (int &)", &pa, &d_int, 8, &t_int },
            { "an int, catch (Obj)", &pa, &d_obj, 0, &t_int },
            { "a rethrow with nothing being handled, catch (...)", &prethrow, NULL, 0, NULL },
            { "a rethrow with nothing being handled, catch (Obj)", &prethrow, &d_obj, 0, NULL },
        };
        for (i = (unsigned)part - 100; i == (unsigned)part - 100 && i < sizeof cases / sizeof cases[0]; i++) {
            uintptr_t copy[4];
            fault = 0;
            destroyed = 0;
            copied = 0;
            copied_this = copied_from = NULL;
            memset(copy, 0x5A, sizeof copy);
            if (cases[i].info)
                fill_record(&a, 0xE06D7363, 0x19930520, object, cases[i].info);
            r = -1;
            __try {
                r = filter(cases[i].pointers, cases[i].type, cases[i].flags, copy);
            } __except (EXCEPTION_EXECUTE_HANDLER) {
                fault = GetExceptionCode();
            }
            printf("%s %s __CxxExceptionFilter(%s): %d copy=", sec, dll, cases[i].what, r);
            if (copy[0] == (uintptr_t)0x5A5A5A5A5A5A5A5Aull)
                printf("untouched");
            else if (copy[0] == (uintptr_t)object)
                printf("the object's address");
            else if (copy[0] == (uintptr_t)object + 4)
                printf("the object's address + 4");
            else
                hex(copy, 8);
            printf(" copy constructor calls=%d (%s from %s)", copied, copied_this == (void *)copy ? "the copy" : copied_this ? "something else" : "nothing",
                   copied_from == (void *)object ? "the object" : copied_from ? "something else" : "nothing");
            SEEN();
            if (processing)
                *processing() = 0;
        }
        fill_record(&a, 0xE06D7363, 0x19930520, object, &t_obj);
    }
    if (reg && unreg && part < 100) {
        fault = 0;
        destroyed = 0;
        memset(storage, 0x5A, sizeof storage);
        memset(storage_b, 0x5A, sizeof storage_b);
        r = -1;
        __try {
            r = reg(&pa, storage);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            fault = GetExceptionCode();
        }
        printf("%s %s __CxxRegisterExceptionObject(A, storage): %d storage=", sec, dll, r);
        for (i = 0; i < words; i++)
            printf("[%s]", word_name(storage[i], &a, &ac, &b, &bc, text));
        SEEN();
        if (filter && part == 1) {
            uintptr_t copy[4];
            memset(copy, 0x5A, sizeof copy);
            r = -1;
            __try {
                r = filter(&prethrow, &d_obj, 8, copy);
            } __except (EXCEPTION_EXECUTE_HANDLER) {
                fault = GetExceptionCode();
            }
            printf("%s %s __CxxExceptionFilter(a rethrow while A is handled, catch (Obj &)): %d copy=%s", sec, dll, r,
                   copy[0] == (uintptr_t)object ? "the object's address" : copy[0] == (uintptr_t)0x5A5A5A5A5A5A5A5Aull ? "untouched" : "something else");
            SEEN();
        }
        if (detect && part == 1) {
            r = -1;
            __try {
                r = detect(&prethrow);
            } __except (EXCEPTION_EXECUTE_HANDLER) {
                fault = GetExceptionCode();
            }
            printf("%s %s __CxxDetectRethrow(a rethrow while A is handled): %d", sec, dll, r);
            SEEN();
            if (processing)
                *processing() = 0;
        }
        nested(reg, unreg, &pa, &pb, object_b, storage, words, current, processing);
        fault = 0;
        destroyed = 0;
        destroyed_this = NULL;
        __try {
            unreg(storage, 0);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            fault = GetExceptionCode();
        }
        printf("%s %s __CxxUnregisterExceptionObject(storage, 0): destroyed %s", sec, dll,
               destroyed_this == (void *)object_b ? "B's object" : destroyed_this == (void *)object ? "A's object" : "nothing");
        SEEN();
        /* Leaving by a rethrow. */
        destroyed = 0;
        destroyed_this = NULL;
        memset(storage, 0x5A, sizeof storage);
        __try {
            r = reg(&pa, storage);
            unreg(storage, 1);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            fault = GetExceptionCode();
        }
        printf("%s %s register A, __CxxUnregisterExceptionObject(storage, 1): destroyed %s", sec, dll,
               destroyed_this == (void *)object ? "A's object" : destroyed_this ? "something else" : "nothing");
        SEEN();
        /* A structured exception, and no exception. */
        destroyed = 0;
        destroyed_this = NULL;
        memset(storage, 0x5A, sizeof storage);
        r = -1;
        __try {
            r = reg(&pplain, storage);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            fault = GetExceptionCode();
        }
        printf("%s %s __CxxRegisterExceptionObject(an access violation, storage): %d current is %s, storage=", sec, dll, r,
               current && *current() == (void *)&plain ? "its record" : "not its record");
        for (i = 0; i < words; i++)
            printf("[%s]", word_name(storage[i], &a, &ac, &b, &bc, text));
        SEEN();
        __try {
            unreg(storage, 0);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            fault = GetExceptionCode();
        }
        printf("%s %s then __CxxUnregisterExceptionObject(storage, 0):", sec, dll);
        SEEN();
        memset(storage, 0x5A, sizeof storage);
        r = -1;
        __try {
            r = reg(NULL, storage);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            fault = GetExceptionCode();
        }
        printf("%s %s __CxxRegisterExceptionObject(NULL, storage): %d storage=", sec, dll, r);
        for (i = 0; i < words; i++)
            printf("[%s]", word_name(storage[i], &a, &ac, &b, &bc, text));
        SEEN();
        __try {
            unreg(storage, 0);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            fault = GetExceptionCode();
        }
        printf("%s %s then __CxxUnregisterExceptionObject(storage, 0):", sec, dll);
        SEEN();
    }
}

/* A destructor that raises inside __CxxUnregisterExceptionObject (#2427):
 * its own process. */
static void unregister_raising(void)
{
    Register reg = (Register)need("__CxxRegisterExceptionObject");
    Unregister unreg = (Unregister)need("__CxxUnregisterExceptionObject");
    Current current = (Current)get("__current_exception");
    Current current_context = (Current)get("__current_exception_context");
    Processing processing = (Processing)get("__processing_throw");
    static EXCEPTION_RECORD a, b;
    static CONTEXT ac, bc;
    EXCEPTION_POINTERS pa = { &a, &ac };
    uintptr_t storage[16];
    char text[32], text2[32];
    unsigned fault = 0;
    int r = -1;
    if (!reg || !unreg)
        return;
    make_tables();
    fill_record(&a, 0xE06D7363, 0x19930520, object, &t_obj);
    memset(storage, 0x5A, sizeof storage);
    __try {
        r = reg(&pa, storage);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        fault = GetExceptionCode();
    }
    printf("%s %s __CxxRegisterExceptionObject(A, storage): %d", sec, dll, r);
    SEEN();
    destructor_raises = 1;
    destroyed = 0;
    fault = 0;
    fflush(stdout);
    __try {
        unreg(storage, 0);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        fault = GetExceptionCode();
    }
    printf("%s %s __CxxUnregisterExceptionObject(storage, 0) whose destructor raises 0xE0000001:", sec, dll);
    SEEN();
    fflush(stdout);
}

/* ── exports ── */

static void exports(void)
{
    static const char *names[] = {
        "_controlfp", "_control87", "_controlfp_s", "__control87_2", "_statusfp", "_statusfp2", "_clearfp", "_fpreset",
        "fegetround", "fesetround", "fegetenv", "fesetenv", "feholdexcept", "feupdateenv", "feclearexcept", "fetestexcept",
        "feraiseexcept", "fegetexceptflag", "fesetexceptflag", "_Fenv0", "_Fenv1",
        "__DestructExceptionObject", "__CxxExceptionFilter", "__CxxRegisterExceptionObject", "__CxxUnregisterExceptionObject",
        "__CxxQueryExceptionSize", "__CxxDetectRethrow", "_CxxThrowException", "__CxxFrameHandler", "__CxxFrameHandler2",
        "__CxxFrameHandler3", "__CxxFrameHandler4", "__current_exception", "__current_exception_context", "__processing_throw",
        "__uncaught_exception", "__uncaught_exceptions", "_IsExceptionObjectToBeDestroyed", "__AdjustPointer", "__BuildCatchObject",
        "__BuildCatchObjectHelper", "__TypeMatch", "__FrameUnwindFilter", "__GetPlatformExceptionInfo", "__std_exception_copy",
        "__std_exception_destroy", "__std_terminate", "_SetWinRTOutOfMemoryExceptionCallback", "__CxxLongjmpUnwind", "_CxxExceptionFilter",
        "_Cbuild", "_FCbuild", "_LCbuild", "_Cmulcc", "_Cmulcr", "_FCmulcc", "_FCmulcr", "_LCmulcc", "_LCmulcr",
        "cabs", "cabsf", "cabsl", "cacos", "cacosf", "cacosl", "cacosh", "cacoshf", "cacoshl", "carg", "cargf", "cargl",
        "casin", "casinf", "casinl", "casinh", "casinhf", "casinhl", "catan", "catanf", "catanl", "catanh", "catanhf", "catanhl",
        "ccos", "ccosf", "ccosl", "ccosh", "ccoshf", "ccoshl", "cexp", "cexpf", "cexpl", "cimag", "cimagf", "cimagl",
        "clog", "clogf", "clogl", "clog10", "clog10f", "clog10l", "conj", "conjf", "conjl", "cpow", "cpowf", "cpowl",
        "cproj", "cprojf", "cprojl", "creal", "crealf", "creall", "csin", "csinf", "csinl", "csinh", "csinhf", "csinhl",
        "csqrt", "csqrtf", "csqrtl", "ctan", "ctanf", "ctanl", "ctanh", "ctanhf", "ctanhl", "norm", "normf", "norml",
        "_cabs", "_mbstok", "_mbstok_l", "_mbstok_s", "_mbstok_s_l", "strtok", "strtok_s", "_strtok_s_l", "wcstok", "wcstok_s",
    };
    size_t i;
    for (i = 0; i < sizeof names / sizeof names[0]; i++)
        printf("%s %s %s: %s\n", sec, dll, names[i], get(names[i]) ? "exported" : "absent");
}

int main(int argc, char **argv)
{
    if (argc < 3)
        return 2;
    sec = argv[1];
    dll = argv[2];
    crt = LoadLibraryA(dll);
    if (!crt) {
        printf("%s %s: not loaded (%lu)\n", sec, dll, GetLastError());
        return 1;
    }
    /* (Unbuffered: what was printed before a section's process is ended
     * is in the file.) */
    setvbuf(stdout, NULL, _IONBF, 0);
    make_blobs();
    if (!strcmp(sec, "exports")) exports();
    else if (!strcmp(sec, "fpstart")) fpstart();
    else if (!strcmp(sec, "fpctl")) fpctl();
    else if (!strcmp(sec, "fpround")) fpround();
    else if (!strcmp(sec, "fpstatus")) fpstatus();
    else if (!strcmp(sec, "fenv")) fenv();
    else if (!strcmp(sec, "complex")) complex_();
    else if (!strcmp(sec, "mbstok")) mbstok();
    else if (!strcmp(sec, "destruct")) destruct();
    else if (!strcmp(sec, "destructraising0")) destruct_raising(0);
    else if (!strcmp(sec, "destructraising1")) destruct_raising(1);
    else if (!strcmp(sec, "unregisterraising")) unregister_raising();
    else if (!strcmp(sec, "cxx")) cxx(0);
    else if (!strcmp(sec, "cxxnested")) cxx(1);
    else if (!strcmp(sec, "cxxfilter")) cxx(100 + (argc > 3 ? atoi(argv[3]) : 0));
    else return 2;
    fflush(stdout);
    return 0;
}
