/* raise1703: what a 64-bit program's handlers see of RaiseException,
 * RtlRaiseException, RtlRaiseStatus, a C++ throw, a fault, an
 * OutputDebugStringA ("ods") and a filter continuing a noncontinuable
 * exception ("nc"), on ARM64 (#1703; rtl1445.c round 6 measured x64).
 *
 *   cl /nologo /W3 /MT /Od /GS- /TP /EHsc raise1703.c        (ARM64 or x64)
 *
 * Each case is raised from a function of its own, `raiser`, called in a
 * __try. A vectored handler prints
 *
 *   CASE veh: code C flags F params N [P...] chain R addr A addr-pc D
 *     ctxflags X pc A sp S fp S lr A lr-pc D
 *   CASE frame I: entry E pc A sp S fp S lr A ctxflags X
 *
 * (on ARM64 also "record:", the frame record the context's Fp points at)
 * with an address A as its module ("raiser" within the raising function, "0" or
 * "given" for the values the probe put in a record), S relative to raiser's
 * own stack pointer or frame pointer (ARM64 only: the x64 build does not
 * know them, its sp and fp say nothing), and one line for each RtlVirtualUnwind
 * of the context (at Pc - 4 when the context says it was unwound to a call)
 * until raiser's caller is reached. It then continues the exception
 * ("go" cases: "returned" and what is left in raiser's record) or lets the
 * __except take it.
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <intrin.h>

#define CODE 0xE0001703u

typedef VOID(NTAPI *RtlRaiseException_t)(PEXCEPTION_RECORD);
typedef VOID(NTAPI *RtlRaiseStatus_t)(LONG);
static RtlRaiseException_t p_raise;
static RtlRaiseStatus_t p_status;

static const char *cname;
static int go;
static DWORD64 raiser_sp, raiser_fp;

static void raiser(int how);

#ifdef _M_ARM64
#define SP_NOW() ((DWORD64)__getReg(31))
#define FP_NOW() ((DWORD64)__getReg(29))
#define PC(c) ((c)->Pc)
#define SP(c) ((c)->Sp)
#define FP(c) ((c)->Fp)
#define LR(c) ((c)->Lr)
#define UNWOUND 0x20000000u
#else
#define SP_NOW() 0
#define FP_NOW() 0
#define PC(c) ((c)->Rip)
#define SP(c) ((c)->Rsp)
#define FP(c) ((c)->Rbp)
#define LR(c) ((DWORD64)0)
#define UNWOUND 0u
#endif

static const char *place(DWORD64 a) {
    static char names[8][MAX_PATH + 32];
    static int turn;
    char *out = names[turn++ & 7], path[MAX_PATH], *base;
    HMODULE m = NULL;
    if (a == 0) return "0";
    if (a == 0x5678) return "given";
    if (a - (DWORD64)raiser < 0x600) return "raiser";
    if (!GetModuleHandleExA(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, (LPCSTR)a, &m)) return "none";
    GetModuleFileNameA(m, path, sizeof path);
    base = strrchr(path, '\\');
    strcpy(out, base ? base + 1 : path);
    return out;
}

static LONG CALLBACK veh(EXCEPTION_POINTERS *e) {
    EXCEPTION_RECORD *r = e->ExceptionRecord;
    CONTEXT *c = e->ContextRecord, u;
    DWORD i;
    int f;
    printf("%s veh: code 0x%08lX flags 0x%lX params %lu", cname, r->ExceptionCode, r->ExceptionFlags, r->NumberParameters);
    if (r->ExceptionCode == CODE)
        for (i = 0; i < r->NumberParameters && i < 3; i++) printf(" 0x%llX", (unsigned long long)r->ExceptionInformation[i]);
    printf(" chain %d addr %s addr-pc %+lld ctxflags 0x%lX pc %s sp %+lld fp %+lld lr %s lr-pc %+lld\n",
           r->ExceptionRecord != NULL, place((DWORD64)r->ExceptionAddress), (long long)((DWORD64)r->ExceptionAddress - PC(c)),
           c->ContextFlags, place(PC(c)), (long long)(SP(c) - raiser_sp), (long long)(FP(c) - raiser_fp), place(LR(c)),
           (long long)(LR(c) - PC(c)));
#ifdef _M_ARM64
    printf("%s record: raiser fp-sp %+lld fp-sp %+lld saved fp %+lld lr %s\n", cname, (long long)(raiser_fp - raiser_sp),
           (long long)(c->Fp - c->Sp), (long long)(((DWORD64 *)c->Fp)[0] - raiser_fp), place(((DWORD64 *)c->Fp)[1]));
#endif
    u = *c;
    for (f = 1; f <= 6; f++) {
        DWORD64 base = 0, frame = 0, at = PC(&u);
        void *data = NULL;
        PRUNTIME_FUNCTION entry;
        int inside = at - (DWORD64)raiser < 0x600;
        if (u.ContextFlags & UNWOUND) at -= 4;
        entry = RtlLookupFunctionEntry(at, &base, NULL);
        if (entry) {
            RtlVirtualUnwind(UNW_FLAG_NHANDLER, base, at, entry, &u, &data, &frame, NULL);
        } else {
#ifdef _M_ARM64
            u.Pc = u.Lr;
#else
            u.Rip = *(DWORD64 *)u.Rsp;
            u.Rsp += 8;
#endif
        }
        printf("%s frame %d: entry %d pc %s sp %+lld fp %+lld lr %s ctxflags 0x%lX\n", cname, f, entry != NULL, place(PC(&u)),
               (long long)(SP(&u) - raiser_sp), (long long)(FP(&u) - raiser_fp), place(LR(&u)), u.ContextFlags);
        if (inside) break;
    }
    fflush(stdout);
    return go ? EXCEPTION_CONTINUE_EXECUTION : EXCEPTION_CONTINUE_SEARCH;
}

/* In its own function: a throw and a __try do not mix. */
static __declspec(noinline) void raiser(int how) {
    EXCEPTION_RECORD r, chained;
    ULONG_PTR args[2];
    raiser_sp = SP_NOW();
    raiser_fp = FP_NOW();
    memset(&r, 0, sizeof r);
    memset(&chained, 0, sizeof chained);
    args[0] = 0x11;
    args[1] = 0x22;
    r.ExceptionCode = CODE;
    switch (how) {
    case 0: RaiseException(CODE, 0, 0, NULL); break;
    case 1: RaiseException(CODE, 0xFFFFFFFF, 2, args); break;
    case 2: p_raise(&r); break;
    case 3: r.ExceptionAddress = (void *)0x5678; p_raise(&r); break;
    case 4:
        r.ExceptionFlags = 1;
        chained.ExceptionCode = 0xE0001704u;
        r.ExceptionRecord = &chained;
        p_raise(&r);
        break;
    case 5: p_status((LONG)CODE); break;
    case 6: throw 5;
    case 7: *(volatile int *)0 = 1; break;
    case 8: OutputDebugStringA("raise1703"); break;
    case 9: RaiseException(CODE, 1, 0, NULL); break;
    }
    printf("%s returned: record flags 0x%lX addr %s sp %+lld fp %+lld\n", cname, r.ExceptionFlags, place((DWORD64)r.ExceptionAddress),
           (long long)(SP_NOW() - raiser_sp), (long long)(FP_NOW() - raiser_fp));
}

static int filter(EXCEPTION_POINTERS *e) {
    printf("%s filter: code 0x%08lX flags 0x%lX addr %s pc %s\n", cname, e->ExceptionRecord->ExceptionCode,
           e->ExceptionRecord->ExceptionFlags, place((DWORD64)e->ExceptionRecord->ExceptionAddress), place(PC(e->ContextRecord)));
    /* nc: the filter continues a noncontinuable exception. */
    if (!strcmp(cname, "nc") && e->ExceptionRecord->ExceptionCode == CODE) return EXCEPTION_CONTINUE_EXECUTION;
    return EXCEPTION_EXECUTE_HANDLER;
}

static void run(const char *name, int how, int goes_on) {
    cname = name;
    go = goes_on;
    __try {
        raiser(how);
    } __except (filter(GetExceptionInformation())) {
        printf("%s caught 0x%08lX\n", cname, GetExceptionCode());
    }
    fflush(stdout);
}

int main(void) {
    HMODULE ntdll = GetModuleHandleA("ntdll.dll");
    p_raise = (RtlRaiseException_t)GetProcAddress(ntdll, "RtlRaiseException");
    p_status = (RtlRaiseStatus_t)GetProcAddress(ntdll, "RtlRaiseStatus");
    AddVectoredExceptionHandler(1, veh);
    run("kb_go", 0, 1);
    run("kb", 0, 0);
    run("kb_ff", 1, 0);
    run("rtl_0_go", 2, 1);
    run("rtl_0", 2, 0);
    run("rtl_given_go", 3, 1);
    run("rtl_chain", 4, 0);
    run("status", 5, 0);
    run("throw", 6, 0);
    run("av", 7, 0);
    run("ods", 8, 0);
    run("nc", 9, 0);
    return 0;
}
