/* What compiled C++ and C ask of the C runtime's frame handlers (#2551):
 * __CxxFrameHandler4 (x64 code built with /d2FH4) with throw, catch by
 * value, reference and base class, `catch (...)`, rethrow, nested try,
 * destructors while unwinding, frames of __CxxFrameHandler3 between, and
 * noexcept; __current_exception, __uncaught_exceptions and
 * __ExceptionPtr* in a catch block; and a 32-bit program's
 * _except_handler4_common.
 *
 * The program has no C runtime of its own: what it needs comes from the
 * DLL its import library (made from a .def file) names, msvcrt.dll or
 * ucrtbase.dll, so what is measured is the system's own handler.
 *
 * The `layout_*` functions are never run for their output alone: the
 * compiler's listing of them (/FAs) shows the compressed tables beside
 * the source they come from.
 *
 * One file, its parts (PART): 1 the program, 2 functions built with
 * /d2FH4- (the older handler), 3 with /EHa, 4 with /GS (__try in x86), 6
 * the same with /GS- (_except_handler3), 5 a program of its own.
 *
 * eh2551 SECTION
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>

#ifdef MSVCRT
#define CRT "msvcrt.dll"
#else
#define CRT "ucrtbase.dll"
#endif
#define NOINLINE __declspec(noinline)

typedef void (*Fn)();

void say(const char *format, ...);
int uncaught();

struct D {
    int n;
    NOINLINE D(int n);
    NOINLINE ~D();
};

/* The classes thrown: C is an A (at 0) and a B (at 4 or 8). */
struct A {
    int a;
};
struct B {
    int b;
};
struct C : A, B {
    int id;
    NOINLINE C(int id);
    NOINLINE C(const C &other);
    NOINLINE ~C();
};
struct V : virtual A {
    int v;
};

void old_frame(Fn f);
int old_catch_int(Fn f);
int old_catch_all(Fn f);
void old_rethrow(Fn f);
void old_noexcept(Fn f) noexcept;
int eha_catch_all(Fn f);
int eha_eptr(Fn f, Fn inside);

#if PART == 1

extern "C" int _fltused = 1;
extern "C" void *my_type_info_vtable[4] = {0};
#if defined(_M_X64)
#pragma comment(linker, "/ALTERNATENAME:??_7type_info@@6B@=my_type_info_vtable")
#else
#pragma comment(linker, "/ALTERNATENAME:??_7type_info@@6B@=_my_type_info_vtable")
/* (An import library made from a .def file asks for a __stdcall function
   by its decorated name, which neither DLL exports.) */
#pragma comment(linker, "/ALTERNATENAME:__CxxThrowException@8=_my_throw@8")
extern "C" void *real_throw = 0;
extern "C" __declspec(naked) void __stdcall my_throw(void *, void *)
{
    __asm jmp dword ptr [real_throw]
}
extern "C" UINT_PTR __security_cookie = 0xBB40E64E;
extern "C" void __fastcall __security_check_cookie(UINT_PTR) {}
#endif

static HMODULE crt;

void say(const char *format, ...)
{
    char text[600];
    DWORD done;
    va_list list;
    va_start(list, format);
    int n = wvsprintfA(text, format, list);
    va_end(list);
    text[n++] = '\n';
    WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), text, n, &done, 0);
}

static void *get(const char *name)
{
    return (void *)GetProcAddress(crt, name);
}

int uncaught()
{
    typedef int(__cdecl * Count)();
    typedef bool(__cdecl * Any)();
    if (Count count = (Count)get("__uncaught_exceptions"))
        return count();
    return ((Any)get("__uncaught_exception"))() ? 1 : 0;
}

D::D(int n) : n(n) {}
D::~D() { say("~D(%d) uncaught=%d", n, uncaught()); }
C::C(int id) : id(id) { a = id + 1; b = id + 2; }
C::C(const C &other) : A(other), B(other), id(other.id + 100) { say("C(%d) copied as %d", other.id, id); }
C::~C() { say("~C(%d) uncaught=%d", id, uncaught()); }

void *operator new(size_t n) { return HeapAlloc(GetProcessHeap(), 0, n); }
void operator delete(void *p) { say("operator delete"); HeapFree(GetProcessHeap(), 0, p); }
void operator delete(void *p, size_t) { say("operator delete, sized"); HeapFree(GetProcessHeap(), 0, p); }

/* ── The tables, for the listing ─────────────────────────────────── */

NOINLINE void may_throw(int n);
NOINLINE void take(void *p);
static volatile int sink;
void may_throw(int n)
{
    sink = n;
    if (n == 12345)
        throw n;
}
void take(void *p) { sink = *(int *)p; }

NOINLINE void layout_one() { D d(1); may_throw(1); }
NOINLINE void layout_three()
{
    D a(1);
    may_throw(1);
    D b(2);
    may_throw(2);
    { D c(3); may_throw(3); }
    may_throw(4);
}
/* Objects at growing offsets in the frame, and the code between them of
   growing length: the numbers' encodings of each size. */
#define FILL4 sink = 1; sink = 2; sink = 3; sink = 4;
#define FILL16 FILL4 FILL4 FILL4 FILL4
#define FILL64 FILL16 FILL16 FILL16 FILL16
#define FILL256 FILL64 FILL64 FILL64 FILL64
#define FILL1K FILL256 FILL256 FILL256 FILL256
template <int N> struct Pad {
    char bytes[N];
    int n;
    NOINLINE Pad(int n) : n(n) {}
    NOINLINE ~Pad() { say("~Pad<%d>", N); }
};
NOINLINE void layout_sizes()
{
    Pad<40> a(1);
    may_throw(1);
    FILL16
    Pad<400> b(2);
    may_throw(2);
    FILL64
    Pad<20000> c(3);
    may_throw(3);
    FILL256
    Pad<3000000> d(4);
    may_throw(4);
    FILL1K FILL1K FILL1K FILL1K FILL1K FILL1K FILL1K FILL1K
    Pad<8> e(5);
    may_throw(5);
    take(&a); take(&b); take(&c); take(&d); take(&e);
}
/* An object made by `new`, whose constructor may throw. */
struct Throws {
    int n;
    NOINLINE Throws(int n) : n(n) { may_throw(n); }
};
NOINLINE Throws *layout_new(int n) { return new Throws(n); }
/* An object the caller passes the address of (a temporary returned). */
NOINLINE C layout_return(int n)
{
    C c(n);
    may_throw(n);
    return c;
}
NOINLINE void layout_param(D d, int n) { may_throw(n + d.n); }
/* More than 64 and more than 128 states. */
#define D4 { D x(1); may_throw(1); } { D x(2); may_throw(2); } { D x(3); may_throw(3); } { D x(4); may_throw(4); }
#define D16 D4 D4 D4 D4
#define D64 D16 D16 D16 D16
NOINLINE void layout_many()
{
    D whole(0);
    D64 D64 D16
    may_throw(5);
}
NOINLINE int layout_catches(int n)
{
    int r = 0;
    try {
        may_throw(n);
    } catch (int i) {
        r = i;
    } catch (const int *p) {
        r = *p;
    } catch (A a) {
        r = a.a;
    } catch (B &b) {
        r = b.b;
    } catch (const C &) {
        r = 7;
    } catch (volatile long &v) {
        r = v;
    } catch (...) {
        r = 9;
    }
    return r;
}
NOINLINE int layout_nested(int n)
{
    int r = 0;
    D outer(1);
    try {
        D inner(2);
        try {
            may_throw(n);
        } catch (int i) {
            D in_catch(3);
            r = i;
            try {
                may_throw(n + 1);
            } catch (long l) {
                r += l;
            }
        }
        may_throw(n + 2);
    } catch (C c) {
        r = c.id;
    }
    try {
        may_throw(n + 3);
    } catch (...) {
        r++;
        may_throw(n + 4);
    }
    return r;
}
/* A catch with two ways out and one that returns. */
NOINLINE int layout_ways(int n)
{
    int r = 0;
    for (int i = 0; i < n; i++) {
        try {
            may_throw(n + i);
        } catch (int e) {
            if (e == 5)
                continue;
            if (e == 6)
                break;
            if (e == 7)
                return 70;
            r += e;
        }
        r++;
    }
    may_throw(r);
    return r + 1000;
}
/* A catch with two ways out. */
NOINLINE int layout_two(int n)
{
    int r = 0;
    for (int i = 0; i < 3; i++) {
        try {
            may_throw(n);
        } catch (int e) {
            r += 10;
            if (e != 12345 || i == 1)
                break;
            r += 100;
        }
        r++;
    }
    may_throw(r);
    return r;
}
/* An object the caller made and passed the address of. */
NOINLINE int layout_param2(C c, int n) { may_throw(n + c.id); return c.a; }
/* Offsets past 2 to the 21st and the 28th (never called). */
NOINLINE void layout_huge()
{
    Pad<3000000> a(1);
    may_throw(1);
    Pad<3000001> b(2);
    may_throw(2);
    Pad<300000000> c(3);
    may_throw(3);
    Pad<300000001> d(4);
    may_throw(4);
    take(&a); take(&b); take(&c); take(&d);
}
void (*volatile keep_huge)() = layout_huge;
NOINLINE void layout_noexcept(int n) noexcept
{
    D d(1);
    may_throw(n);
}
NOINLINE void layout_noexcept_plain(int n) noexcept { may_throw(n); may_throw(n + 1); }
NOINLINE int layout_far(int n)
{
    char room[3000];
    int r = 0;
    take(room);
    try {
        may_throw(n);
    } catch (C c) {
        r = c.id;
    }
    take(room + 2000);
    return r;
}
static void layouts()
{
    layout_one();
    layout_three();
    layout_sizes();
    delete layout_new(3);
    layout_return(4);
    layout_param(D(5), 1);
    layout_many();
    say("catches %d", layout_catches(12345));
    say("nested %d", layout_nested(12345));
    say("nested %d", layout_nested(12344));
    say("ways %d", layout_ways(3));
    layout_noexcept(1);
    layout_noexcept_plain(1);
    say("far %d", layout_far(1));
}

/* ── What happens ────────────────────────────────────────────────── */

NOINLINE void throw_int() { D d(10); throw 42; }
NOINLINE void throw_c() { D d(11); throw C(1); }
NOINLINE void throw_long() { throw 5L; }
NOINLINE void throw_v() { V v; v.a = 31; v.v = 32; throw v; }
NOINLINE void throw_pc() { static C *p; p = new C(6); throw p; }
NOINLINE void nothing() { sink = 1; }
NOINLINE void access() { D d(12); *(volatile int *)8 = 1; }

NOINLINE void between(Fn f) { D d(20); f(); D e(21); }

static void basic()
{
    try { between(throw_int); } catch (int i) { say("int %d uncaught=%d", i, uncaught()); }
    try { between(throw_c); } catch (C c) { say("C %d uncaught=%d", c.id, uncaught()); }
    try { between(throw_c); } catch (const C &c) { say("C& %d", c.id); }
    try { between(throw_c); } catch (B b) { say("B %d", b.b); }
    try { between(throw_c); } catch (B &b) { say("B& %d", b.b); }
    try { between(throw_c); } catch (int) { say("int?"); } catch (...) { say("..."); }
    try { throw_v(); } catch (A &a) { say("A& of V %d", a.a); }
    try { throw_v(); } catch (A a) { say("A of V %d", a.a); }
    try { throw_pc(); } catch (B *b) { say("B* %d", b->b); }
    try { throw_long(); } catch (int) { say("int?"); } catch (long l) { say("long %d", l); }
    say("done uncaught=%d", uncaught());
}

NOINLINE void rethrower()
{
    D d(30);
    try { throw_c(); } catch (...) { D e(31); say("rethrow"); throw; }
}
NOINLINE void changer()
{
    try { throw_c(); } catch (C &c) { D e(32); say("another"); c.id = 9; throw 77; }
}
static void rethrow()
{
    try { rethrower(); } catch (C &c) { say("C& %d a=%d", c.id, c.a); }
    try { rethrower(); } catch (C c) { say("C %d", c.id); }
    try { changer(); } catch (int i) { say("int %d", i); }
    /* A rethrow after a whole exception was thrown and caught inside. */
    try {
        try { throw_c(); } catch (C &) {
            try { throw_int(); } catch (int i) { say("inside %d", i); }
            throw;
        }
    } catch (C &c) { say("C& %d again", c.id); }
    /* The inner one rethrown past the outer catch. */
    try {
        try { throw_c(); } catch (C &) {
            try { throw_int(); } catch (int) { throw; }
        }
    } catch (int i) { say("int %d out of both", i); }
}

NOINLINE int nested_run(int n)
{
    int r = 0;
    D outer(40);
    try {
        D middle(41);
        try {
            D inner(42);
            if (n == 0) throw_int();
            if (n == 1) throw_c();
            if (n == 2) throw_long();
        } catch (int i) {
            D in_catch(43);
            r = i;
            try { D deep(44); throw_long(); } catch (long l) { r += l; say("long in int's catch"); }
            say("on in int's catch");
        }
        say("after the inner try");
        throw_long();
    } catch (C &c) {
        r = 100 + c.id;
    } catch (long l) {
        r += 1000 * l;
    }
    say("after the outer try");
    return r;
}
static void nested()
{
    for (int n = 0; n < 3; n++)
        say("nested_run(%d) = %d", n, nested_run(n));
    say("ways %d", layout_ways(12345 - 2 > 0 ? 4 : 0));
    say("catches %d", layout_catches(12345));
    say("layout_nested %d", layout_nested(12345));
    say("layout_nested %d", layout_nested(12344));
    say("layout_nested %d", layout_nested(12342));
}
/* The ways out of a catch: `continue`, `break`, `return`, its end. */
static volatile int thrown_value;
NOINLINE void throw_value() { throw (int)thrown_value; }
NOINLINE int ways_run(int e)
{
    int r = 0;
    D d(50);
    for (int i = 0; i < 2; i++) {
        thrown_value = e;
        try { throw_value(); } catch (int v) {
            if (v == 5) continue;
            if (v == 6) break;
            if (v == 7) return 70;
            r += v;
        }
        r++;
    }
    say("after the loop");
    return r + 1000;
}
static void ways()
{
    for (int e = 4; e < 8; e++)
        say("ways_run(%d) = %d", e, ways_run(e));
    say("two %d", layout_two(12345));
    say("two %d", layout_two(1));
    try { layout_param2(C(300), 12045); } catch (int i) { say("parameter: int %d", i); }
}

/* Frames of the older handler between, above and below. */
NOINLINE void new_rethrow_int() { D d(60); try { throw_int(); } catch (...) { throw; } }
static void through_old_c() { old_frame(throw_c); }
static void through_new_c() { between(throw_c); }
static void old_rethrow_c() { old_rethrow(throw_c); }
static void old_mixed_c() { old_frame(old_rethrow_c); }
static void mixed()
{
    try { old_frame(throw_c); } catch (C &c) { say("new catches %d", c.id); }
    say("old catches %d", old_catch_int(new_rethrow_int));
    say("old catches all %d", old_catch_all(through_new_c));
    try { old_rethrow(throw_c); } catch (B b) { say("new catches old's rethrow %d", b.b); }
    try { between(old_mixed_c); } catch (C &c) { say("through both %d", c.id); }
    say("old catches %d", old_catch_all(through_old_c));
}

/* A structured exception. */
#pragma warning(disable : 4535)
NOINLINE void ehs_catch_all(Fn f)
{
    try { f(); } catch (...) { say("/EHs catch (...) took it"); }
}
static void structured_ehs() { ehs_catch_all(access); }
static void structured()
{
    say("/EHa catch (...) %d", eha_catch_all(access));
    say("/EHa over /EHs %d", eha_catch_all(structured_ehs));
}

/* ── __current_exception ─────────────────────────────────────────── */

static void current(const char *where)
{
    typedef void **(__cdecl * Word)();
    typedef int *(__cdecl * Int)();
    Word exception = (Word)get("__current_exception"), context = (Word)get("__current_exception_context");
    Int processing = (Int)get("__processing_throw");
    if (!exception || !context || !processing) {
        say("%s: __current_exception absent", where);
        return;
    }
    EXCEPTION_RECORD *r = (EXCEPTION_RECORD *)*exception();
    if (!r)
        say("%s: exception=0 context=%d processing=%d", where, *context() != 0, *processing());
    else
        say("%s: exception code=%x flags=%x parameters=%d throwinfo=%d context=%d processing=%d uncaught=%d", where, r->ExceptionCode, r->ExceptionFlags,
            r->NumberParameters, r->NumberParameters > 2 ? r->ExceptionInformation[2] != 0 : 0, *context() != 0, *processing(), uncaught());
}
struct Current {
    const char *where;
    NOINLINE Current(const char *where) : where(where) {}
    NOINLINE ~Current() { current(where); }
};
NOINLINE void current_thrower() { Current c("in a destructor of the unwind"); throw_c(); }
static void currents()
{
    current("before");
    try { current_thrower(); } catch (C &) {
        current("in the catch");
        try { throw_int(); } catch (int) { current("in a catch inside"); }
        current("after it");
        try { throw; } catch (...) { current("in a rethrow's catch"); }
        current("after the rethrow's");
    }
    current("after");
}
/* std::uncaught_exceptions in a destructor that itself throws and catches. */
struct Busy {
    NOINLINE ~Busy()
    {
        say("busy uncaught=%d", uncaught());
        try { D d(70); throw_int(); } catch (int) { say("busy's catch uncaught=%d", uncaught()); }
        say("busy done uncaught=%d", uncaught());
    }
};
NOINLINE void busy_thrower() { Busy b; throw_c(); }
static void counting()
{
    try { busy_thrower(); } catch (C &) { say("caught uncaught=%d", uncaught()); }
    say("after uncaught=%d", uncaught());
}

/* ── terminate ───────────────────────────────────────────────────── */

typedef void(__cdecl *Terminate)();
static void __cdecl on_terminate()
{
    say("terminate handler uncaught=%d", uncaught());
    current("terminate handler");
    ExitProcess(77);
}
static void set_terminate_handler()
{
    typedef Terminate(__cdecl * Set)(Terminate);
    Set set = (Set)get("set_terminate");
    if (!set)
        set = (Set)get("?set_terminate@@YAP6AXXZP6AXXZ@Z");
    set(on_terminate);
}
NOINLINE void no_throw(Fn f) noexcept { D d(80); f(); }
NOINLINE int no_throw_catches(Fn f) noexcept
{
    D d(81);
    try { f(); } catch (int i) { return i; }
    return 0;
}
NOINLINE void no_throw_rethrows(Fn f) noexcept
{
    try { f(); } catch (int) { D d(82); throw; }
}
static void noexcept1()
{
    set_terminate_handler();
    say("caught inside %d", no_throw_catches(throw_int));
    try { no_throw(throw_int); } catch (...) { say("caught outside?"); }
}
static void noexcept2()
{
    set_terminate_handler();
    try { no_throw_catches(throw_c); } catch (...) { say("caught outside?"); }
}
static void noexcept3()
{
    set_terminate_handler();
    try { no_throw_rethrows(throw_int); } catch (...) { say("caught outside?"); }
}
static void noexcept4()
{
    set_terminate_handler();
    try { between([] { no_throw(access); }); } catch (...) { say("caught outside?"); }
}
static void noexcept5()
{
    set_terminate_handler();
    try { old_noexcept(throw_int); } catch (...) { say("caught outside?"); }
}
static void noexcept6() { no_throw(throw_int); }
static LONG CALLBACK outer_filter(EXCEPTION_POINTERS *p)
{
    say("top-level filter code=%x", p->ExceptionRecord->ExceptionCode);
    ExitProcess(78);
}
static void noexcept7()
{
    /* A structured exception through a noexcept function, no C++ catch. */
    set_terminate_handler();
    SetUnhandledExceptionFilter(outer_filter);
    no_throw(access);
}
static void uncaught_throw()
{
    set_terminate_handler();
    SetUnhandledExceptionFilter(outer_filter);
    between(throw_int);
}
struct Bad {
    NOINLINE ~Bad() { say("~Bad throws"); throw_long(); }
};
struct BadFalse {
    NOINLINE ~BadFalse() noexcept(false) { say("~BadFalse throws"); throw_long(); }
};
static void dtor1()
{
    set_terminate_handler();
    try { Bad b; throw_int(); } catch (...) { say("caught?"); }
}
static void dtor2()
{
    set_terminate_handler();
    try { BadFalse b; throw_int(); } catch (long) { say("long?"); } catch (int) { say("int?"); }
}
static void nocurrent()
{
    set_terminate_handler();
    try { throw; } catch (...) { say("caught?"); }
}

/* ── exception_ptr (msvcrt.dll's functions, void * for the pointer) ─ */

typedef void(__cdecl *P1)(void *);
typedef void(__cdecl *P2)(void *, const void *);
typedef void(__cdecl *P3)(void *, const void *, const void *);
typedef bool(__cdecl *Q1)(const void *);
typedef bool(__cdecl *Q2)(const void *, const void *);
static P1 create, destroy, now;
static P2 copy, assign, swap;
static P1 rethrow_ptr;
static P3 copy_exception;
static Q1 to_bool;
static Q2 compare;
struct Ptr {
    void *word[2];
};
static bool eptr_functions()
{
    create = (P1)get("__ExceptionPtrCreate");
    destroy = (P1)get("__ExceptionPtrDestroy");
    now = (P1)get("__ExceptionPtrCurrentException");
    copy = (P2)get("__ExceptionPtrCopy");
    assign = (P2)get("__ExceptionPtrAssign");
    swap = (P2)get("__ExceptionPtrSwap");
    rethrow_ptr = (P1)get("__ExceptionPtrRethrow");
    copy_exception = (P3)get("__ExceptionPtrCopyException");
    to_bool = (Q1)get("__ExceptionPtrToBool");
    compare = (Q2)get("__ExceptionPtrCompare");
    if (!create)
        say("absent");
    return create != 0;
}
namespace std {
class bad_exception {
public:
    virtual const char *what() const;
};
class bad_alloc {
public:
    virtual const char *what() const;
};
class exception {
public:
    virtual const char *what() const;
};
}
/* (The compiler's: the ThrowInfo of an object's type.) */
template <class T> void *__GetExceptionInfo(T);
static Ptr kept;
NOINLINE static void rethrow_kept() { D d(90); rethrow_ptr(&kept); }
static void eptr()
{
    if (!eptr_functions())
        return;
    Ptr p, q;
    p.word[0] = p.word[1] = (void *)-1;
    create(&p);
    say("created %d %d bool=%d", p.word[0] != 0, p.word[1] != 0, to_bool(&p));
    now(&p);
    say("current outside a catch bool=%d", to_bool(&p));
    create(&kept);
    try { throw_c(); } catch (C &c) {
        say("caught C %d", c.id);
        now(&p);
        say("current bool=%d", to_bool(&p));
        EXCEPTION_RECORD *r = (EXCEPTION_RECORD *)p.word[0];
        say("its record code=%x flags=%x next=%d address=%d parameters=%d magic=%x object=%d", r->ExceptionCode, r->ExceptionFlags,
            r->ExceptionRecord != 0, r->ExceptionAddress != 0, r->NumberParameters, (int)r->ExceptionInformation[0],
            ((C *)r->ExceptionInformation[1])->id);
        now(&kept);
        say("two currents equal=%d", compare(&p, &kept));
    }
    copy(&q, &p);
    say("copied equal=%d", compare(&p, &q));
    destroy(&p);
    say("first destroyed bool=%d", to_bool(&q));
    say("words after destroy %d %d", p.word[0] != 0, p.word[1] != 0);
    create(&p);
    swap(&p, &q);
    say("swapped bool=%d %d", to_bool(&p), to_bool(&q));
    assign(&q, &p);
    say("assigned equal=%d", compare(&p, &q));
    destroy(&q);
    destroy(&p);
    say("both destroyed");
    try { rethrow_kept(); } catch (C &c) { say("rethrown C& %d a=%d", c.id, c.a); }
    try { rethrow_kept(); } catch (B b) { say("rethrown B %d", b.b); }
    create(&p);
    assign(&kept, &p);
    say("assigned none bool=%d", to_bool(&kept));
    try { rethrow_kept(); } catch (std::bad_exception &) { say("null rethrown: bad_exception"); } catch (std::exception &) { say("null rethrown: exception"); } catch (...) { say("null rethrown: another"); }
    try { throw_int(); } catch (int) { now(&kept); }
    try { rethrow_kept(); } catch (int i) { say("rethrown int %d", i); }
    destroy(&kept);
    {
        C c(200);
        copy_exception(&p, &c, __GetExceptionInfo(c));
        say("copy_exception bool=%d", to_bool(&p));
    }
    kept = p;
    try { rethrow_kept(); } catch (C &c) { say("rethrown C& %d", c.id); }
    destroy(&p);
    say("done");
}
static void keep_now() { create(&kept); now(&kept); }
static void eptr_seh()
{
    if (!eptr_functions())
        return;
    say("caught %d", eha_eptr(access, keep_now));
    say("bool=%d", to_bool(&kept));
    EXCEPTION_RECORD *r = (EXCEPTION_RECORD *)kept.word[0];
    say("its record code=%x flags=%x parameters=%d", r->ExceptionCode, r->ExceptionFlags, r->NumberParameters);
    say("rethrown: /EHa caught %d", eha_catch_all(rethrow_kept));
    destroy(&kept);
}
struct Uncopied {
    int n;
    Uncopied(int n) : n(n) {}
    NOINLINE Uncopied(const Uncopied &) { say("the copy throws"); throw_long(); }
};
static void eptr_copythrows()
{
    if (!eptr_functions())
        return;
    create(&kept);
    Uncopied u(1);
    copy_exception(&kept, &u, __GetExceptionInfo(u));
    say("bool=%d", to_bool(&kept));
    try { rethrow_kept(); } catch (long l) { say("rethrown long %d", l); } catch (std::bad_exception &) { say("rethrown bad_exception"); } catch (...) { say("rethrown another"); }
}

/* A catch by value whose object's copy constructor throws. */
struct CopyThrows {
    int n;
    CopyThrows(int n) : n(n) {}
    NOINLINE CopyThrows(const CopyThrows &) { say("the catch's copy throws uncaught=%d", uncaught()); current("in the copy"); throw_long(); }
    NOINLINE ~CopyThrows() { say("~CopyThrows uncaught=%d", uncaught()); }
};
NOINLINE void throw_copy_throws() { D d(95); throw CopyThrows(1); }
static void copy_throws()
{
    set_terminate_handler();
    try {
        try { between(throw_copy_throws); } catch (CopyThrows c) { say("caught %d?", c.n); } catch (long) { say("long, beside?"); }
    } catch (long l) { say("long %d, outside", l); } catch (...) { say("another, outside"); }
    say("after uncaught=%d", uncaught());
    current("after");
}

/* A structured exception raised by a call: through frames of /EHs code
   with an object to destroy, and out of a catch block. */
NOINLINE void raise_seh() { RaiseException(0xE0000009, 0, 0, 0); }
static void seh_between() { between(raise_seh); }
static void seh_old_frame() { old_frame(raise_seh); }
static void seh_out_of_catch() { try { throw_c(); } catch (C &) { D d(96); raise_seh(); } }
static void seh_through()
{
    say("new frame %d", eha_catch_all(seh_between));
    say("old frame %d", eha_catch_all(seh_old_frame));
    say("out of a catch %d", eha_catch_all(seh_out_of_catch));
}
/* An exception out of a catch block in a destructor an unwind runs. */
struct Leaving {
    NOINLINE ~Leaving()
    {
        try { changer(); } catch (int) { say("in the destructor uncaught=%d", uncaught()); }
    }
};
NOINLINE void leaving_thrower() { Leaving l; throw_long(); }
static void leaving() { try { leaving_thrower(); } catch (long) { say("caught uncaught=%d", uncaught()); } }

#if defined(_M_IX86)
int seh3_run(int n);
int seh4_run(int n);
void seh4_direct();
extern "C" int check_calls;
static void seh4()
{
    for (int n = 0; n < 7; n++) {
        check_calls = 0;
        int r = seh4_run(n);
        say("seh4_run(%d) = %d, cookies checked: %d", n, r, check_calls);
    }
    seh4_direct();
}
/* The same functions built with /GS-: _except_handler3 (#2585). */
static void seh3()
{
    for (int n = 0; n < 7; n++)
        say("seh3_run(%d) = %d", n, seh3_run(n));
}
#endif

static const struct {
    const char *name;
    void (*run)();
} SECTIONS[] = {
    {"layouts", layouts}, {"basic", basic}, {"rethrow", rethrow}, {"nested", nested}, {"ways", ways}, {"mixed", mixed},
    {"structured", structured}, {"currents", currents}, {"counting", counting}, {"noexcept1", noexcept1}, {"noexcept2", noexcept2},
    {"noexcept3", noexcept3}, {"noexcept4", noexcept4}, {"noexcept5", noexcept5}, {"noexcept6", noexcept6}, {"noexcept7", noexcept7},
    {"uncaught", uncaught_throw}, {"dtor1", dtor1}, {"dtor2", dtor2}, {"nocurrent", nocurrent}, {"eptr", eptr}, {"eptrseh", eptr_seh},
    {"eptrcopythrows", eptr_copythrows}, {"copythrows", copy_throws},
    {"sehthrough", seh_through}, {"leaving", leaving},
#if defined(_M_IX86)
    {"seh4", seh4}, {"seh3", seh3},
#endif
};

extern "C" void __cdecl start()
{
    const char *line = GetCommandLineA(), *word = line;
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    crt = LoadLibraryA(CRT);
#if defined(_M_IX86)
    real_throw = get("_CxxThrowException");
#endif
    /* The last word (cmd.exe leaves the space before a `>>`). */
    char name[40];
    int length = 0;
    for (; *line; line++)
        if (*line == ' ' && line[1] && line[1] != ' ')
            word = line + 1;
    while (word[length] && word[length] != ' ' && length < 39) {
        name[length] = word[length];
        length++;
    }
    name[length] = 0;
    for (int i = 0; i < sizeof SECTIONS / sizeof *SECTIONS; i++)
        if (!lstrcmpA(SECTIONS[i].name, name)) {
            SECTIONS[i].run();
            ExitProcess(0);
        }
    say("no section %s", word);
    ExitProcess(2);
}

#elif PART == 2

void old_frame(Fn f) { D d(1000); f(); D e(1001); }
int old_catch_int(Fn f)
{
    D d(1002);
    try { f(); } catch (int i) { return i; }
    return 0;
}
int old_catch_all(Fn f)
{
    try { f(); } catch (...) { return 1; }
    return 0;
}
void old_rethrow(Fn f)
{
    try { D d(1003); f(); } catch (...) { D e(1004); throw; }
}
void old_noexcept(Fn f) noexcept { D d(1005); f(); }

#elif PART == 3

int eha_catch_all(Fn f)
{
    D d(2000);
    try { f(); } catch (...) { return 1; }
    return 0;
}
int eha_eptr(Fn f, Fn inside)
{
    try { f(); } catch (...) { inside(); return 1; }
    return 0;
}

#elif (PART == 4 || PART == 6) && defined(_M_IX86)

#if PART == 6
#define seh4_run seh3_run
#else
/* A 32-bit program's _except_handler4 is a few lines of its own that
   give the common part its security cookie and its check. */
extern "C" {
extern UINT_PTR __security_cookie;
int check_calls;
typedef void(__fastcall *Check)(UINT_PTR);
int __cdecl _except_handler4_common(UINT_PTR *, Check, EXCEPTION_RECORD *, void *, CONTEXT *, void *);
void __fastcall __security_check_cookie(UINT_PTR);
static void __fastcall counted_check(UINT_PTR value)
{
    check_calls++;
    if (value != __security_cookie)
        say("another cookie: xor %x", value ^ __security_cookie);
}
int __cdecl _except_handler4(EXCEPTION_RECORD *record, void *frame, CONTEXT *context, void *dispatcher)
{
    return _except_handler4_common(&__security_cookie, counted_check, record, frame, context, dispatcher);
}
}
#endif

static volatile int *nowhere = (int *)8;
static int good;
static int filter(const char *name, EXCEPTION_POINTERS *p, int answer)
{
    say("filter %s code=%x answers %d", name, p->ExceptionRecord->ExceptionCode, answer);
    return answer;
}
static int repair(EXCEPTION_POINTERS *p)
{
    say("filter goes on");
    p->ContextRecord->Eax = p->ContextRecord->Ecx = p->ContextRecord->Edx = (DWORD)&good;
    nowhere = &good;
    return EXCEPTION_CONTINUE_EXECUTION;
}
NOINLINE static void below(int n)
{
    __try {
        if (n == 3)
            RaiseException(0xE0000003, 0, 0, 0);
        *nowhere = n;
    } __finally {
        say("below's finally abnormal=%d", AbnormalTermination() != 0);
    }
}
NOINLINE static void fill(char *p, int n) { for (int i = 0; i < n; i++) p[i] = (char)i; }

int seh4_run(int n)
{
    volatile int r = 0;
    nowhere = (int *)8;
    if (n == 0) {
        __try { *nowhere = 1; } __except (filter("0", GetExceptionInformation(), 1)) { r = GetExceptionCode() == 0xC0000005 ? 10 : 11; }
        return r + 1;
    }
    if (n == 1) {
        __try {
            __try { *nowhere = 1; } __except (filter("inner", GetExceptionInformation(), 0)) { r = 1; }
        } __except (filter("outer", GetExceptionInformation(), 1)) { r = 20; }
        return r;
    }
    if (n == 2) {
        __try {
            __try { below(n); } __finally { say("own finally"); r = 1; }
        } __except (filter("2", GetExceptionInformation(), 1)) { r = r + 30; }
        return r;
    }
    if (n == 3) {
        __try { below(n); } __except (filter("3", GetExceptionInformation(), 1)) { r = 40; }
        /* And again in the same frame. */
        __try { below(n); } __except (filter("3 again", GetExceptionInformation(), 1)) { r = r + 1; }
        return r;
    }
    if (n == 4) {
        __try { __try { RaiseException(0xE0000004, 0, 0, 0); r = 50; } __except (filter("4", GetExceptionInformation(), -1)) { r = 1; } } __finally { say("4's finally abnormal=%d", AbnormalTermination() != 0); }
        return r;
    }
    if (n == 5) {
        /* A buffer: the frame has a GS cookie as well. */
        char room[64];
        __try { fill(room, 64); below(n); } __except (filter("5", GetExceptionInformation(), 1)) { r = 60 + room[3]; }
        return r;
    }
    if (n == 6) {
        /* An __except block that raises, caught by the __try round it. */
        __try {
            __try { *nowhere = 1; } __except (1) { say("raises again"); RaiseException(0xE0000006, 0, 0, 0); }
        } __except (filter("6", GetExceptionInformation(), 1)) { r = 70; }
        return r;
    }
    return -1;
}

#if PART == 4
/* The function on a frame and scope tables made here: which cookies it
   checks, and when. */
static int __cdecl table_filter() { say("table's filter"); return 0; }
static void __cdecl table_finally() { say("table's finally"); }
static DWORD expected;
static void __fastcall told(UINT_PTR value) { say("check of the %s cookie%s", (value & 0xF) == 1 ? "GS" : (value & 0xF) == 2 ? "EH" : "?", (value & ~0xFu) == 0x1000 ? "" : ", another value"); }
void seh4_direct()
{
    static UINT_PTR cookie = 0xBB40E64E;
    static struct { int gs, gsxor, eh, ehxor; struct { int to; void *filter, *handler; } scope[2]; } table;
    /* The words of a frame: [ebp-0x40] .. [ebp]. */
    static DWORD words[24];
    DWORD ebp = (DWORD)&words[20];
    for (int n = 0; n < 6; n++) {
        for (int i = 0; i < 24; i++) words[i] = 0;
        table.gs = n == 1 || n == 3 ? -0x20 : -2;
        table.gsxor = n == 3 ? 8 : 0;
        table.eh = -0x1C;
        table.ehxor = n == 3 ? 4 : 0;
        table.scope[0].to = -2;
        table.scope[0].filter = n == 2 || n == 3 ? (void *)table_filter : 0;
        table.scope[0].handler = (void *)table_finally;
        *(DWORD *)(ebp - 0x20) = 0x1001 ^ (ebp + table.gsxor);
        *(DWORD *)(ebp - 0x1C) = 0x1002 ^ (ebp + table.ehxor);
        *(DWORD *)(ebp - 0x08) = (DWORD)&table ^ cookie;
        *(DWORD *)(ebp - 0x04) = n == 0 || n == 1 ? (DWORD)-2 : 0;
        EXCEPTION_RECORD record = {0xE0000001, n == 4 ? 2u : n == 5 ? 0x22u : 0u};
        CONTEXT context = {0};
        int r = _except_handler4_common(&cookie, told, &record, (void *)(ebp - 0x10), &context, 0);
        say("direct %d: %d, level %d, pointers %d", n, r, *(int *)(ebp - 4), *(DWORD *)(ebp - 0x14) != 0);
    }
}
#endif

#elif PART == 5

/* A program of its own, with the compiler's C runtime, for a function in
   two pieces: built with a profile (/GENPROFILE, a run, /USEPROFILE), in
   which one path is never taken. */
#include <stdio.h>
#include <stdlib.h>
static int ends;
struct S {
    int n;
    NOINLINE S(int n) : n(n) {}
    NOINLINE ~S() { ends += n; }
};
NOINLINE int step(int n)
{
    if (n < 0)
        throw n;
    return n + 1;
}
NOINLINE int split(int n)
{
    int r = 0;
    S a(1);
    for (int i = 0; i < 100; i++)
        r += step(i + n);
    if (n == 123456) {
        S b(2);
        r += step(n) * 3;
        printf("cold %d\n", r);
        {
            S c(3);
            r += step(n + 1) * 5;
            printf("cold %d\n", r);
        }
        r += step(n + 2) * 7;
        printf("cold %d\n", r);
    }
    try {
        r += step(n);
    } catch (int e) {
        S d(4);
        r += step(-e);
    }
    return r;
}
int main(int argc, char **)
{
    long long sum = 0;
    for (int i = 0; i < 100000; i++)
        sum += split(i & 1023);
    printf("sum %lld ends %d\n", sum, ends);
    if (argc > 1) {
        printf("%d\n", split(123456));
        try { split(-5); } catch (int e) { printf("caught %d\n", e); }
        printf("ends %d\n", ends);
    }
    return 0;
}

#endif
