/* rtl1445.c (#1445): a 32-bit process's NTDLL exception calls, x86 only.
 *
 * RtlRaiseException of records with flags 0/1/0xFF/2/0x10/0x80, an
 * ExceptionAddress of 0, 0x5678 or a real code address and an
 * ExceptionRecord of 0, 0x9ABC or a real record (a 32-bit round 3 of
 * wait1382.c returned at once for flags 1, address 0x5678, chain 0x9ABC);
 * NtRaiseException with FirstChance TRUE and FALSE; RtlCaptureContext;
 * NtContinue; RtlUnwind to a frame, to NULL (exit unwind), to a frame not
 * on the chain and with a handler answering 0 or 5 while unwinding; an
 * exception raised in a handler (EXCEPTION_NESTED_CALL); a frame handler
 * answering 2, 3 or 5; one continuing a noncontinuable exception.
 *
 * Each case in a child process of its own. Each handler call prints:
 *   CASE WHO: code C flags F n N [pI V] addr A chain C rec same|other eip E esp S
 * WHO: veh (a vectored handler), vch (a vectored continue handler), hN
 * (frame N's raw handler: h1 outermost), uef (the unhandled-exception
 * filter, answering EXCEPTION_EXECUTE_HANDLER). addr/eip: 0, given (the
 * record's own value), caller+0xNN (in the naked function that made the
 * call: +0x11 is the instruction after its call), a module, or hex. esp:
 * ok when the context's Esp is the caller's after the call returned.
 * chain: 0, given, first (the first record a handler saw), or hex, and
 * the chained record's code/flags when it is a real one.
 *
 * cl /nologo /W3 /MT rtl1445.c /link /SAFESEH:NO
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <intrin.h>

#define CODE 0xE0001445

typedef VOID (NTAPI *rtl_raise_t)(PEXCEPTION_RECORD);
typedef LONG (NTAPI *nt_raise_t)(PEXCEPTION_RECORD, PCONTEXT, BOOLEAN);
typedef LONG (NTAPI *nt_continue_t)(PCONTEXT, BOOLEAN);
typedef VOID (NTAPI *capture_t)(PCONTEXT);
typedef DWORD (NTAPI *unwind_t)(PVOID, PVOID, PEXCEPTION_RECORD, PVOID);

static rtl_raise_t p_rtl;
static nt_raise_t p_ntraise;
static nt_continue_t p_ntcontinue;
static capture_t p_capture;
static unwind_t p_unwind;

typedef struct reg { struct reg *next; void *handler; int id; } reg_t;

static const char *cname;
static EXCEPTION_RECORD s_rec, s_other;
static EXCEPTION_RECORD *given_rec, *given_chain, *first_seen;
static void *given_addr;
static DWORD esp_before, expect_eip, expect_esp, g_status;
static int veh_cont, calls[8];
/* What frame N answers for an exception (not an unwind) and while
   unwinding: -1 for the default (continue a continuable exception,
   search on a noncontinuable one; search while unwinding). */
static int answer_exc[4] = { -1, -1, -1, -1 }, answer_unw[4] = { -1, -1, -1, -1 };
static DWORD answer_code; /* answer_exc only for this code (0: any) */
static int nest_in;       /* frame whose first call raises a nested exception */
static int nested_raised;

static void round3_child(const char *c);
#ifdef _WIN64
static void round4_child(const char *c);
extern const char *round4[];
extern const size_t round4_count;
#endif
static void round5_child(const char *c);
static void round5_main(void);
static void round6_child(const char *c);
static void round6_main(void);

#ifndef _WIN64
static void where(const char *what, DWORD a, void *caller) {
    HMODULE m = NULL;
    char name[MAX_PATH], *base;
    if (!a) { printf(" %s 0", what); return; }
    if (given_addr && a == (DWORD)given_addr) { printf(" %s given", what); return; }
    if (caller && a >= (DWORD)caller && a < (DWORD)caller + 0x40) {
        printf(" %s caller+0x%lX", what, a - (DWORD)caller);
        return;
    }
    if (GetModuleHandleExA(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                           (LPCSTR)a, &m) && GetModuleFileNameA(m, name, MAX_PATH)) {
        base = strrchr(name, '\\');
        printf(" %s %s", what, base ? base + 1 : name);
        return;
    }
    printf(" %s 0x%lX", what, a);
}

static void *raiser;   /* the naked function of the case's call */

static void show(const char *who, int slot, EXCEPTION_RECORD *r, CONTEXT *c) {
    EXCEPTION_RECORD *ch = r->ExceptionRecord;
    DWORD i;
    if (++calls[slot] > 6) return;
    printf("%s %s: code 0x%08lX flags 0x%lX n %lu", cname, who, r->ExceptionCode, r->ExceptionFlags, r->NumberParameters);
    for (i = 0; i < r->NumberParameters && i < 3; i++) printf(" p%lu 0x%lX", i, (DWORD)r->ExceptionInformation[i]);
    where("addr", (DWORD)r->ExceptionAddress, raiser);
    if (!ch) printf(" chain 0");
    else if (ch == given_chain) printf(" chain given");
    else if (ch == first_seen) printf(" chain first");
    else printf(" chain 0x%lX", (DWORD)ch);
    if (ch && (DWORD)ch > 0x10000 && !IsBadReadPtr(ch, 8)) printf(" 0x%08lX/0x%lX", ch->ExceptionCode, ch->ExceptionFlags);
    printf(" rec %s", r == given_rec ? "same" : "other");
    if (c) {
        if (expect_eip && c->Eip == expect_eip) printf(" eip ok");
        else where("eip", c->Eip, raiser);
        if (expect_esp) {
            if (c->Esp == expect_esp) printf(" esp ok");
            else printf(" esp %+ld", (long)(c->Esp - expect_esp));
        } else if (esp_before) {
            if (c->Esp == esp_before) printf(" esp ok");
            else printf(" esp %+ld", (long)(c->Esp - esp_before));
        }
    }
    printf("\n");
    if (!first_seen) first_seen = r;
}

static LONG CALLBACK veh(EXCEPTION_POINTERS *e) {
    show("veh", 0, e->ExceptionRecord, e->ContextRecord);
    return veh_cont ? EXCEPTION_CONTINUE_EXECUTION : EXCEPTION_CONTINUE_SEARCH;
}

static LONG CALLBACK vch(EXCEPTION_POINTERS *e) {
    show("vch", 1, e->ExceptionRecord, e->ContextRecord);
    return EXCEPTION_CONTINUE_SEARCH;
}

static LONG WINAPI uef(EXCEPTION_POINTERS *e) {
    show("uef", 2, e->ExceptionRecord, e->ContextRecord);
    return EXCEPTION_EXECUTE_HANDLER;
}

static EXCEPTION_DISPOSITION __cdecl frame_handler(EXCEPTION_RECORD *r, void *frame, CONTEXT *c, void *dc) {
    reg_t *f = (reg_t *)frame;
    char who[8];
    int a;
    (void)dc;
    sprintf(who, "h%d", f->id);
    show(who, 2 + f->id, r, c);
    if (r->ExceptionFlags & 6) {
        a = answer_unw[f->id];
        return a < 0 ? ExceptionContinueSearch : (EXCEPTION_DISPOSITION)a;
    }
    if (nest_in == f->id && !nested_raised) {
        nested_raised = 1;
        printf("%s h%d raises\n", cname, f->id);
        RaiseException(CODE + 1, 0, 0, NULL);
        printf("%s h%d nested returned\n", cname, f->id);
        return ExceptionContinueSearch;
    }
    a = answer_code && r->ExceptionCode != answer_code ? -1 : answer_exc[f->id];
    if (a >= 0) return (EXCEPTION_DISPOSITION)a;
    return (r->ExceptionFlags & EXCEPTION_NONCONTINUABLE) ? ExceptionContinueSearch : ExceptionContinueExecution;
}

static void push_frame(reg_t *f, int id) {
    f->handler = (void *)frame_handler;
    f->id = id;
    f->next = (reg_t *)__readfsdword(0);
    __writefsdword(0, (DWORD)f);
}

static void pop_frame(reg_t *f) { __writefsdword(0, (DWORD)f->next); }

static const char *head_name(reg_t **fs, int n) {
    static char buf[32];
    DWORD h = __readfsdword(0);
    int i;
    if (h == 0xFFFFFFFF) return "end";
    for (i = 0; i < n; i++) if (fs[i] && h == (DWORD)fs[i]) { sprintf(buf, "h%d", fs[i]->id); return buf; }
    return "other";
}

/* ── the calls, each from a naked function at a known place ── */

static __declspec(naked) void __stdcall raise_via_rtl(EXCEPTION_RECORD *r) {
    __asm {
        mov eax, [esp + 4]
        mov esp_before, esp
        push eax
        call dword ptr [p_rtl]
        mov g_status, eax
        ret 4
    }
}

static __declspec(naked) void __stdcall raise_via_nt(EXCEPTION_RECORD *r, CONTEXT *c, DWORD first) {
    __asm {
        mov eax, [esp + 12]
        mov esp_before, esp
        push eax
        push dword ptr [esp + 12]
        push dword ptr [esp + 12]
        call dword ptr [p_ntraise]
        mov g_status, eax
        ret 12
    }
}

static void fill(EXCEPTION_RECORD *r, DWORD flags, void *addr, EXCEPTION_RECORD *chain) {
    memset(r, 0, sizeof *r);
    r->ExceptionCode = CODE;
    r->ExceptionFlags = flags;
    r->ExceptionAddress = addr;
    r->ExceptionRecord = chain;
    r->NumberParameters = 2;
    r->ExceptionInformation[0] = 0x11;
    r->ExceptionInformation[1] = 0x22;
}

/* rtl_F_A_C[_s]: F flags hex, A 0|g|r, C 0|g|r, _s a static record */
static void case_rtl(const char *spec) {
    EXCEPTION_RECORD rec;
    char f[8], a, c;
    int stat = strstr(spec, "_s") != NULL;
    reg_t h1;
    DWORD flags;
    if (sscanf(spec, "rtl_%7[^_]_%c_%c", f, &a, &c) != 3) { printf("%s bad\n", cname); return; }
    flags = strtoul(f, NULL, 16);
    given_addr = a == 'g' ? (void *)0x5678 : a == 'r' ? (void *)&fill : NULL;
    memset(&s_other, 0, sizeof s_other);
    s_other.ExceptionCode = 0xE0000001;
    given_chain = c == 'g' ? (EXCEPTION_RECORD *)0x9ABC : c == 'r' || c == 'c' ? &s_other : NULL;
    if (c == 'c') s_other.ExceptionRecord = (EXCEPTION_RECORD *)0x9ABC;
    given_rec = stat ? &s_rec : &rec;
    g_status = 0xFFFFFFFF;
    fill(given_rec, flags, given_addr, given_chain);
    raiser = (void *)raise_via_rtl;
    push_frame(&h1, 1);
    raise_via_rtl(given_rec);
    pop_frame(&h1);
    printf("%s returned flags 0x%lX addr", cname, given_rec->ExceptionFlags);
    where("at", (DWORD)given_rec->ExceptionAddress, raiser);
    printf(" chain 0x%lX eax 0x%08lX\n", (DWORD)given_rec->ExceptionRecord, g_status);
}

static volatile int back;
static CONTEXT cap;

/* ntraise0|1[v|h|nc]: FirstChance, v the vectored handler continues, nc flags 1 */
static void case_ntraise(const char *spec) {
    EXCEPTION_RECORD rec;
    reg_t h1;
    BOOLEAN first = spec[7] == '1';
    veh_cont = strchr(spec + 8, 'v') != NULL;
    given_addr = (void *)0x5678;
    given_rec = &rec;
    fill(&rec, strstr(spec, "nc") ? 1 : 0, given_addr, NULL);
    push_frame(&h1, 1);
    back = 0;
    memset(&cap, 0, sizeof cap);
    cap.ContextFlags = CONTEXT_FULL;
    p_capture(&cap);
    if (back) {
        pop_frame(&h1);
        printf("%s continued at the context\n", cname);
        return;
    }
    back = 1;
    expect_eip = cap.Eip;
    expect_esp = cap.Esp;
    raiser = (void *)raise_via_nt;
    raise_via_nt(&rec, &cap, first);
    pop_frame(&h1);
    printf("%s returned 0x%08lX\n", cname, g_status);
}

/* RtlCaptureContext's view of known registers. */
static DWORD g_esp, g_ebp, g_after[4];
static __declspec(naked) void cap_run(void) {
    __asm {
        pushad
        mov g_esp, esp
        push 0x12345678
        push 0x0BADF00D
        mov ebp, esp
        mov g_ebp, ebp
        mov eax, 0xA1
        mov ebx, 0xB1
        mov ecx, 0xC1
        mov edx, 0xD1
        mov esi, 0x51
        mov edi, 0xD7
        push offset cap
        call dword ptr [p_capture]
        mov g_after[0], eax
        mov g_after[4], ecx
        mov g_after[8], edx
        mov g_after[12], esp
        mov esp, g_esp
        popad
        ret
    }
}

static void case_capture(void) {
    memset(&cap, 0xCC, sizeof cap);
    cap.ContextFlags = 0;
    cap_run();
    printf("%s flags 0x%lX eax 0x%lX ebx 0x%lX ecx 0x%lX edx 0x%lX esi 0x%lX edi 0x%lX ebp 0x%lX\n", cname,
           cap.ContextFlags, cap.Eax, cap.Ebx, cap.Ecx, cap.Edx, cap.Esi, cap.Edi, cap.Ebp);
    printf("%s eip %s ebp %s esp ebp%+ld after%+ld eflags 0x%lX cs 0x%lX ss 0x%lX ds 0x%lX es 0x%lX fs 0x%lX gs 0x%lX dr7 0x%lX\n", cname,
           cap.Eip == 0x12345678 ? "[ebp+4]" : "other", cap.Ebp == 0x0BADF00D ? "[ebp]" : cap.Ebp == g_ebp ? "ebp" : "other",
           (long)(cap.Esp - g_ebp), (long)(cap.Esp - g_after[3]), cap.EFlags, cap.SegCs, cap.SegSs,
           cap.SegDs, cap.SegEs, cap.SegFs, cap.SegGs, cap.Dr7);
    printf("%s after the call: eax 0x%lX ecx 0x%lX edx 0x%lX\n", cname, g_after[0], g_after[1], g_after[2]);
}

/* NtContinue to a context of known registers. */
static CONTEXT nc_ctx;
static DWORD g_r[8], g_fl, g_ntc_esp;
static __declspec(naked) void ntc_landing(void) {
    __asm {
        mov g_r[0], eax
        mov g_r[4], ebx
        mov g_r[8], ecx
        mov g_r[12], edx
        mov g_r[16], esi
        mov g_r[20], edi
        mov g_r[24], ebp
        mov g_r[28], esp
        pushfd
        pop eax
        mov g_fl, eax
        cld
        mov esp, g_esp
        popad
        ret
    }
}

static __declspec(naked) void ntc_run(void) {
    __asm {
        pushad
        mov g_esp, esp
        mov eax, esp
        sub eax, 0x200
        mov g_ntc_esp, eax
        mov nc_ctx.Esp, eax
        push 0
        push offset nc_ctx
        call dword ptr [p_ntcontinue]
        mov g_status, eax
        mov esp, g_esp
        popad
        ret
    }
}

static void case_ntcontinue(DWORD flags) {
    memset(&nc_ctx, 0, sizeof nc_ctx);
    nc_ctx.ContextFlags = CONTEXT_FULL;
    p_capture(&nc_ctx);
    nc_ctx.ContextFlags = flags;
    nc_ctx.Eax = 0xA2; nc_ctx.Ebx = 0xB2; nc_ctx.Ecx = 0xC2; nc_ctx.Edx = 0xD2;
    nc_ctx.Esi = 0x52; nc_ctx.Edi = 0xD8; nc_ctx.Ebp = 0xE2;
    nc_ctx.EFlags = 0x202 | 0x1 | 0x40 | 0x400;  /* IF, CF, ZF, DF */
    nc_ctx.Eip = (DWORD)ntc_landing;
    g_status = 0xFFFFFFFF;
    memset(g_r, 0, sizeof g_r);
    ntc_run();
    if (g_status != 0xFFFFFFFF) { printf("%s returned 0x%08lX\n", cname, g_status); return; }
    printf("%s landed eax 0x%lX ebx 0x%lX ecx 0x%lX edx 0x%lX esi 0x%lX edi 0x%lX ebp 0x%lX esp %s eflags 0x%lX\n", cname,
           g_r[0], g_r[1], g_r[2], g_r[3], g_r[4], g_r[5], g_r[6], g_r[7] == g_ntc_esp ? "ok" : "other", g_fl & 0xCD5);
}

/* NtRaiseException(TRUE) of a context below the frames, going on at ntc_landing */
static EXCEPTION_RECORD ntr_rec;
static __declspec(naked) void ntr_run(void) {
    __asm {
        pushad
        mov g_esp, esp
        mov eax, esp
        sub eax, 0x400
        mov g_ntc_esp, eax
        mov expect_esp, eax
        mov nc_ctx.Esp, eax
        push 1
        push offset nc_ctx
        push offset ntr_rec
        call dword ptr [p_ntraise]
        mov g_status, eax
        mov esp, g_esp
        popad
        ret
    }
}

static void case_ntraise_frames(void) {
    reg_t h1;
    memset(&nc_ctx, 0, sizeof nc_ctx);
    nc_ctx.ContextFlags = CONTEXT_FULL;
    p_capture(&nc_ctx);
    nc_ctx.ContextFlags = CONTEXT_FULL;
    nc_ctx.Eax = 0xA3;
    nc_ctx.Eip = (DWORD)ntc_landing;
    expect_eip = nc_ctx.Eip;
    given_addr = (void *)0x5678;
    given_rec = &ntr_rec;
    fill(&ntr_rec, 0, given_addr, NULL);
    g_status = 0xFFFFFFFF;
    push_frame(&h1, 1);
    ntr_run();
    pop_frame(&h1);
    if (g_status != 0xFFFFFFFF) printf("%s returned 0x%08lX\n", cname, g_status);
    else printf("%s landed eax 0x%lX esp %s\n", cname, g_r[0], g_r[7] == g_ntc_esp ? "ok" : "other");
}

/* ── unwinds ── */

static reg_t *uf[4];
static void went_to_target(void) {
    printf("%s went to TargetIp\n", cname);
    fflush(stdout);
    ExitProcess(0x77);
}

static __declspec(naked) DWORD __stdcall unwind_via(PVOID target, PVOID ip, PEXCEPTION_RECORD r, PVOID value) {
    __asm {
        mov esp_before, esp
        push dword ptr [esp + 16]
        push dword ptr [esp + 16]
        push dword ptr [esp + 16]
        push dword ptr [esp + 16]
        call dword ptr [p_unwind]
        ret 16
    }
}

static void unwind_level3(const char *spec) {
    reg_t h3;
    EXCEPTION_RECORD rec, *r = NULL;
    PVOID target = uf[1];
    DWORD ret;
    push_frame(&h3, 3);
    uf[3] = &h3;
    if (!strcmp(spec, "unwind_rec")) {
        fill(&rec, 0, (void *)0x5678, NULL);
        given_addr = (void *)0x5678;
        r = given_rec = &rec;
    }
    if (!strcmp(spec, "unwind_null")) target = NULL;
    if (!strcmp(spec, "unwind_h2")) target = uf[2];
    if (!strcmp(spec, "unwind_bad")) target = (PVOID)(((DWORD)&h3 - 0x40) & ~3);
    if (!strcmp(spec, "unwind_ret0")) answer_unw[3] = 0;
    if (!strcmp(spec, "unwind_ret5")) answer_unw[3] = 5;
    raiser = (void *)unwind_via;
    ret = unwind_via(target, (PVOID)went_to_target, r, (PVOID)0x77);
    printf("%s returned 0x%lX head %s", cname, ret, head_name(uf, 4));
    if (r) printf(" rec flags 0x%lX", r->ExceptionFlags);
    printf("\n");
    __writefsdword(0, (DWORD)uf[1]->next);
}

static void unwind_level2(const char *spec) {
    reg_t h2;
    push_frame(&h2, 2);
    uf[2] = &h2;
    unwind_level3(spec);
}

static void case_unwind(const char *spec) {
    reg_t h1;
    push_frame(&h1, 1);
    uf[1] = &h1;
    unwind_level2(spec);
    printf("%s end\n", cname);
}

/* ── nested, dispositions ── */

static void disp_level2(const char *spec) {
    reg_t h2;
    push_frame(&h2, 2);
    if (!strcmp(spec, "nested")) { nest_in = 2; answer_exc[2] = 1; answer_exc[1] = 0; }
    else answer_code = CODE;
    if (!strcmp(spec, "disp2")) answer_exc[2] = 2;
    if (!strcmp(spec, "disp3")) answer_exc[2] = 3;
    if (!strcmp(spec, "disp5")) answer_exc[2] = 5;
    if (!strcmp(spec, "contnc")) answer_exc[2] = 0;
    if (!strncmp(spec, "disp", 4) || !strcmp(spec, "contnc")) answer_exc[1] = 1;
    RaiseException(CODE, !strcmp(spec, "contnc") ? 1 : 0, 0, NULL);
    printf("%s returned\n", cname);
    pop_frame(&h2);
}

static void case_disp(const char *spec) {
    reg_t h1;
    push_frame(&h1, 1);
    disp_level2(spec);
    pop_frame(&h1);
}
#endif

static void child(const char *c) {
    HMODULE nt = GetModuleHandleA("ntdll.dll");
    p_rtl = (rtl_raise_t)GetProcAddress(nt, "RtlRaiseException");
    p_ntraise = (nt_raise_t)GetProcAddress(nt, "NtRaiseException");
    p_ntcontinue = (nt_continue_t)GetProcAddress(nt, "NtContinue");
    p_capture = (capture_t)GetProcAddress(nt, "RtlCaptureContext");
    p_unwind = (unwind_t)GetProcAddress(nt, "RtlUnwind");
    cname = c;
    if (!strncmp(c, "r3_", 3)) { round3_child(c); return; }
#ifdef _WIN64
    if (!strncmp(c, "r4_", 3)) { round4_child(c); return; }
#endif
    if (!strncmp(c, "r5_", 3)) { round5_child(c); return; }
    if (!strncmp(c, "r6_", 3)) { round6_child(c); return; }
#ifndef _WIN64
    AddVectoredExceptionHandler(1, veh);
    AddVectoredContinueHandler(1, vch);
    SetUnhandledExceptionFilter(uef);
    if (!strncmp(c, "rtl_", 4)) case_rtl(c);
    else if (!strcmp(c, "ntraise1f")) case_ntraise_frames();
    else if (!strncmp(c, "ntraise", 7)) case_ntraise(c);
    else if (!strcmp(c, "capture")) case_capture();
    else if (!strcmp(c, "ntcontinue")) case_ntcontinue(CONTEXT_FULL);
    else if (!strcmp(c, "ntcontinue_ctl")) case_ntcontinue(CONTEXT_CONTROL);
    else if (!strcmp(c, "ntcontinue_int")) case_ntcontinue(CONTEXT_CONTROL | CONTEXT_INTEGER);
    else if (!strncmp(c, "unwind", 6)) case_unwind(c);
    else case_disp(c);
#endif
    printf("%s end\n", cname);
}

/* ── round 3 (#1562, #1561), plain C, x86 and x64: EFlags through
 * NtContinue (CONTEXT_CONTROL) and through a vectored handler's continue,
 * the trap flag (set by NtContinue, by a handler's continue and by popf),
 * and what follows the unhandled-exception filter's
 * EXCEPTION_EXECUTE_HANDLER (__finally blocks).
 *
 *   r3_fl_HEX: NtContinue to LAND with EFlags HEX; prints
 *     "landed eflags F" (pushf at LAND, raw) or "returned STATUS".
 *   r3_veh_fl: ud2, the handler skips it and ORs 0xCD5|0x40000 in.
 *   r3_step_ntc / r3_step_ud2 / r3_step_popf: TF set by NtContinue, by the
 *     handler continuing past ud2, by popf; each single step prints
 *     "step N: ..." (addr/ip as +offset in the code buffer); the handler
 *     keeps TF for steps 1 and 2 and clears it at 3.
 *   r3_uef / r3_uef_default: RaiseException in two nested __try/__finally,
 *     a filter answering EXCEPTION_EXECUTE_HANDLER / no filter
 *     (SEM_NOGPFAULTERRORBOX).
 */
static unsigned char *code3;
static volatile LONG step_n;
static DWORD veh_or;

#define OFF3(a) ((DWORD_PTR)(a) >= (DWORD_PTR)code3 && (DWORD_PTR)(a) < (DWORD_PTR)code3 + 0x100 \
                 ? (unsigned long)((DWORD_PTR)(a) - (DWORD_PTR)code3) : 0xFFFFFFFFul)
#ifdef _WIN64
#define IP3(c) ((c)->Rip)
#define SP3(c) ((c)->Rsp)
#else
#define IP3(c) ((c)->Eip)
#define SP3(c) ((c)->Esp)
#endif

static void __cdecl landing3(DWORD_PTR flags) {
    __writeeflags(0x202);
    printf("%s landed eflags 0x%lX steps %ld\n", cname, (unsigned long)flags, step_n);
    fflush(stdout);
    ExitProcess(0);
}

/* pushf; pop ax; then landing3(flags) as if called. */
static size_t put_land(unsigned char *p) {
    size_t n = 0;
    DWORD_PTR to = (DWORD_PTR)landing3;
    p[n++] = 0x9C;
    p[n++] = 0x58;
#ifdef _WIN64
    p[n++] = 0x48; p[n++] = 0x89; p[n++] = 0xC1;  /* mov rcx, rax */
    p[n++] = 0x48; p[n++] = 0xB8;                 /* mov rax, imm64 */
#else
    p[n++] = 0x50; p[n++] = 0x50;                 /* push eax (arg); push eax (return) */
    p[n++] = 0xB8;                                /* mov eax, imm32 */
#endif
    memcpy(p + n, &to, sizeof to);
    n += sizeof to;
    p[n++] = 0xFF; p[n++] = 0xE0;                 /* jmp ax */
    return n;
}

static LONG CALLBACK veh3(EXCEPTION_POINTERS *e) {
    EXCEPTION_RECORD *r = e->ExceptionRecord;
    CONTEXT *c = e->ContextRecord;
    if (r->ExceptionCode == STATUS_ILLEGAL_INSTRUCTION) {
        printf("%s veh: code 0x%08lX addr +0x%lX ip +0x%lX eflags 0x%lX\n", cname, r->ExceptionCode,
               OFF3(r->ExceptionAddress), OFF3(IP3(c)), c->EFlags);
        IP3(c) += 2;
        c->EFlags |= veh_or;
        return EXCEPTION_CONTINUE_EXECUTION;
    }
    if (r->ExceptionCode == EXCEPTION_SINGLE_STEP) {
        LONG n = ++step_n;
        printf("%s step %ld: code 0x%08lX flags 0x%lX n %lu addr +0x%lX ip +0x%lX eflags 0x%lX cflags 0x%lX dr6 0x%lX\n",
               cname, n, r->ExceptionCode, r->ExceptionFlags, r->NumberParameters, OFF3(r->ExceptionAddress),
               OFF3(IP3(c)), c->EFlags, c->ContextFlags, (unsigned long)c->Dr6);
        if (n > 10) ExitProcess(0x5555);
        if (n < 3) c->EFlags |= 0x100;
        else c->EFlags &= ~0x100;
        return EXCEPTION_CONTINUE_EXECUTION;
    }
    printf("%s veh: code 0x%08lX flags 0x%lX\n", cname, r->ExceptionCode, r->ExceptionFlags);
    return EXCEPTION_CONTINUE_SEARCH;
}

static LONG CALLBACK vch3(EXCEPTION_POINTERS *e) {
    printf("%s vch: code 0x%08lX flags 0x%lX\n", cname, e->ExceptionRecord->ExceptionCode,
           e->ExceptionRecord->ExceptionFlags);
    return EXCEPTION_CONTINUE_SEARCH;
}

static LONG WINAPI uef3(EXCEPTION_POINTERS *e) {
    printf("%s uef: code 0x%08lX flags 0x%lX\n", cname, e->ExceptionRecord->ExceptionCode,
           e->ExceptionRecord->ExceptionFlags);
    return EXCEPTION_EXECUTE_HANDLER;
}

static __declspec(align(16)) CONTEXT ctx3;

static void continue3(DWORD eflags, size_t at) {
    char room[64];
    memset(&ctx3, 0, sizeof ctx3);
    ctx3.ContextFlags = CONTEXT_FULL;
    RtlCaptureContext(&ctx3);
    ctx3.ContextFlags = CONTEXT_CONTROL;
    IP3(&ctx3) = (DWORD_PTR)(code3 + at);
    SP3(&ctx3) = ((((DWORD_PTR)room) - 0x1000) & ~(DWORD_PTR)15) - 8;
    ctx3.EFlags = eflags;
    g_status = (DWORD)p_ntcontinue(&ctx3, FALSE);
    printf("%s returned 0x%08lX\n", cname, g_status);
}

static void uef_inner3(void) {
    __try {
        RaiseException(CODE + 2, 0, 0, NULL);
        printf("%s raise returned\n", cname);
    } __finally {
        printf("%s inner finally abnormal %d\n", cname, AbnormalTermination());
    }
}

static void case_uef3(void) {
    __try {
        uef_inner3();
    } __finally {
        printf("%s outer finally abnormal %d\n", cname, AbnormalTermination());
    }
}

static void round3_child(const char *c) {
    size_t n = 0;
    code3 = (unsigned char *)VirtualAlloc(NULL, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    AddVectoredExceptionHandler(1, veh3);
    AddVectoredContinueHandler(1, vch3);
    if (!strncmp(c, "r3_fl_", 6)) {
        put_land(code3);
        continue3(strtoul(c + 6, NULL, 16), 0);
    } else if (!strcmp(c, "r3_veh_fl")) {
        code3[n++] = 0x0F; code3[n++] = 0x0B;          /* ud2 */
        put_land(code3 + n);
        veh_or = 0xCD5 | 0x40000;
        ((void (*)(void))code3)();
    } else if (!strcmp(c, "r3_step_ntc")) {
        code3[n++] = 0x90;                                /* +0 nop */
        code3[n++] = 0xB8; code3[n++] = 1; code3[n++] = 0; code3[n++] = 0; code3[n++] = 0; /* +1 mov eax, 1 */
        code3[n++] = 0x01; code3[n++] = 0xC0;             /* +6 add eax, eax */
        code3[n++] = 0x90;                                /* +8 nop */
        put_land(code3 + n);                              /* +9 */
        continue3(0x302, 0);
    } else if (!strcmp(c, "r3_step_ud2")) {
        code3[n++] = 0x0F; code3[n++] = 0x0B;             /* +0 ud2 */
        code3[n++] = 0x90; code3[n++] = 0x90; code3[n++] = 0x90; code3[n++] = 0x90; /* +2..+5 nop */
        put_land(code3 + n);                              /* +6 */
        veh_or = 0x100;
        ((void (*)(void))code3)();
    } else if (!strcmp(c, "r3_step_popf")) {
        code3[n++] = 0x9C;                                /* +0 pushf */
        code3[n++] = 0x81; code3[n++] = 0x0C; code3[n++] = 0x24;
        code3[n++] = 0x00; code3[n++] = 0x01; code3[n++] = 0x00; code3[n++] = 0x00; /* +1 or dword [sp], 0x100 */
        code3[n++] = 0x9D;                                /* +8 popf */
        code3[n++] = 0x90; code3[n++] = 0x90; code3[n++] = 0x90; code3[n++] = 0x90; /* +9..+0xC nop */
        put_land(code3 + n);                              /* +0xD */
        ((void (*)(void))code3)();
    } else if (!strcmp(c, "r3_uef")) {
        SetUnhandledExceptionFilter(uef3);
        case_uef3();
    } else if (!strcmp(c, "r3_uef_default")) {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
        case_uef3();
    } else {
        printf("%s bad\n", cname);
    }
    printf("%s end\n", cname);
}

static const char *round3[] = {
    "r3_fl_ed7", "r3_fl_40202", "r3_fl_200202", "r3_fl_4202", "r3_fl_3202", "r3_fl_10202", "r3_fl_20202",
    "r3_fl_180202", "r3_fl_3", "r3_fl_0", "r3_fl_fffffeff", "r3_veh_fl", "r3_step_ntc", "r3_step_ud2",
    "r3_step_popf", "r3_uef", "r3_uef_default",
};

static const char *round2[] = { "capture", "rtl_0_0_c", "rtl_1_0_c", "rtl_0_0_g", "rtl_0_0_r", "ntraise1f" };

static const char *cases[] = {
    "rtl_0_0_0", "rtl_1_0_0", "rtl_0_g_0", "rtl_1_g_0", "rtl_0_r_0", "rtl_1_r_0",
    "rtl_0_0_g", "rtl_1_0_g", "rtl_0_g_g", "rtl_1_g_g", "rtl_0_r_g", "rtl_1_r_g",
    "rtl_0_0_r", "rtl_1_0_r", "rtl_0_g_r", "rtl_1_g_r", "rtl_0_r_r", "rtl_1_r_r",
    "rtl_ff_g_g", "rtl_ff_0_0", "rtl_2_0_0", "rtl_10_0_0", "rtl_80_0_0", "rtl_1_g_g_s", "rtl_0_0_0_s",
    "ntraise1", "ntraise1v", "ntraise1nc", "ntraise0", "ntraise0v",
    "capture", "ntcontinue", "ntcontinue_ctl", "ntcontinue_int",
    "unwind_h1", "unwind_h2", "unwind_rec", "unwind_null", "unwind_bad", "unwind_ret0", "unwind_ret5",
    "nested", "disp2", "disp3", "disp5", "contnc",
};

int main(int argc, char **argv) {
    char self[MAX_PATH], cmd[MAX_PATH + 64];
    size_t i;
    setvbuf(stdout, NULL, _IONBF, 0);
    if (argc == 3 && !strcmp(argv[1], "case")) {
        child(argv[2]);
        fflush(stdout);
        ExitProcess(0);
    }
    if (argc == 2 && !strcmp(argv[1], "round5")) { round5_main(); return 0; }
    if (argc == 2 && !strcmp(argv[1], "round6")) { round6_main(); return 0; }
    GetModuleFileNameA(NULL, self, MAX_PATH);
    printf("ptr %u\n", (unsigned)(sizeof(void *) * 8));
    {
#ifdef _WIN64
    int r4 = argc == 2 && !strcmp(argv[1], "round4");
    const char **list = r4 ? round4 : round3;
    size_t count = r4 ? round4_count : sizeof round3 / sizeof round3[0];
#else
    int r3 = argc == 2 && !strcmp(argv[1], "round3");
    const char **list = r3 ? round3 : argc == 2 ? round2 : cases;
    size_t count = r3 ? sizeof round3 / sizeof round3[0]
                 : argc == 2 ? sizeof round2 / sizeof round2[0] : sizeof cases / sizeof cases[0];
#endif
    for (i = 0; i < count; i++) {
        const char *name = list[i];
        STARTUPINFOA si;
        PROCESS_INFORMATION pi;
        DWORD code = 0;
        memset(&si, 0, sizeof si);
        si.cb = sizeof si;
        sprintf(cmd, "\"%s\" case %s", self, name);
        if (!CreateProcessA(NULL, cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
            printf("%s exit: start err %lu\n", name, GetLastError());
            continue;
        }
        if (WaitForSingleObject(pi.hProcess, 20000) != WAIT_OBJECT_0) {
            TerminateProcess(pi.hProcess, 0xDEAD);
            printf("%s exit: hung\n", name);
        } else {
            GetExitCodeProcess(pi.hProcess, &code);
            printf("%s exit: 0x%lX\n", name, code);
        }
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
    }
    }
    return 0;
}

#ifdef _WIN64
/* ── round 4 (#1573), x64 only (`rtl1445 round4`): what a 64-bit
 * process's frames see after the unhandled-exception filter's
 * EXCEPTION_EXECUTE_HANDLER. A generated function F (sub rsp,28h; call
 * rcx; nop; add rsp,28h; ret) with a function table entry whose
 * UNWIND_INFO has UNW_FLAG_EHANDLER|UNW_FLAG_UHANDLER and a language
 * handler H (a thunk to h4) that prints each call:
 *   CASE h: code C flags F n N rec first|other chain C target T ip I addr A
 * (target: the DispatcherContext's TargetIp; ip: the context's Rip;
 * addr: the record's ExceptionAddress; each 0, +off in F's buffer, or the
 * module it is in) and answers ExceptionContinueSearch. The stack:
 * case -> outer __try/__finally -> F -> inner __try/__finally ->
 * RaiseException(0xE0001449).
 *
 *   r4_lang / r4_lang_default: a filter answering EXCEPTION_EXECUTE_HANDLER
 *     / no filter (SEM_NOGPFAULTERRORBOX).
 *   r4_raise / r4_raise_default: the inner __finally raises 0xE000144A
 *     (once) when run abnormally.
 *   r4_av: the inner __finally writes to address 0 (once).
 *   r4_hret0: H answers ExceptionContinueExecution (0) while unwinding.
 *   r4_hloop: H never returns while unwinding (a 3 s sleep, then
 *     ExitProcess(0x4444) from another thread).
 */
static unsigned char *code4;
static EXCEPTION_RECORD *first4;
static volatile LONG h4_n, uef4_n, fin4_n;
static int mode4;

static void where4(char *out, size_t size, DWORD64 a) {
    HMODULE m = NULL;
    char path[MAX_PATH], *base;
    if (!a) { _snprintf(out, size, "0"); return; }
    if (a >= (DWORD64)code4 && a < (DWORD64)code4 + 0x1000) {
        _snprintf(out, size, "+0x%llX", a - (DWORD64)code4);
        return;
    }
    if (GetModuleHandleExA(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                           (LPCSTR)a, &m) && m && GetModuleFileNameA(m, path, MAX_PATH)) {
        base = strrchr(path, '\\');
        _snprintf(out, size, "%s", base ? base + 1 : path);
        return;
    }
    _snprintf(out, size, "other");
}

static EXCEPTION_DISPOSITION h4(EXCEPTION_RECORD *r, void *frame, CONTEXT *c, DISPATCHER_CONTEXT *dc) {
    char target[64], ip[64], addr[64];
    LONG n = InterlockedIncrement(&h4_n);
    (void)frame;
    if (!first4) first4 = r;
    where4(target, sizeof target, dc->TargetIp);
    where4(ip, sizeof ip, c->Rip);
    where4(addr, sizeof addr, (DWORD64)r->ExceptionAddress);
    printf("%s h: code 0x%08lX flags 0x%lX n %lu rec %s chain 0x%08lX target %s ip %s addr %s\n", cname,
           r->ExceptionCode, r->ExceptionFlags, r->NumberParameters, r == first4 ? "first" : "other",
           r->ExceptionRecord ? r->ExceptionRecord->ExceptionCode : 0ul, target, ip, addr);
    if (n > 12) ExitProcess(0x6666);
    if (r->ExceptionFlags & EXCEPTION_UNWINDING) {
        if (mode4 == 5) return ExceptionContinueExecution;
        if (mode4 == 6) for (;;) Sleep(1000);
    }
    return ExceptionContinueSearch;
}

static LONG CALLBACK veh4(EXCEPTION_POINTERS *e) {
    printf("%s veh: code 0x%08lX flags 0x%lX\n", cname, e->ExceptionRecord->ExceptionCode,
           e->ExceptionRecord->ExceptionFlags);
    return EXCEPTION_CONTINUE_SEARCH;
}

static LONG CALLBACK vch4(EXCEPTION_POINTERS *e) {
    printf("%s vch: code 0x%08lX flags 0x%lX\n", cname, e->ExceptionRecord->ExceptionCode,
           e->ExceptionRecord->ExceptionFlags);
    return EXCEPTION_CONTINUE_SEARCH;
}

static LONG WINAPI uef4(EXCEPTION_POINTERS *e) {
    LONG n = InterlockedIncrement(&uef4_n);
    printf("%s uef %ld: code 0x%08lX flags 0x%lX chain 0x%08lX\n", cname, n, e->ExceptionRecord->ExceptionCode,
           e->ExceptionRecord->ExceptionFlags,
           e->ExceptionRecord->ExceptionRecord ? e->ExceptionRecord->ExceptionRecord->ExceptionCode : 0ul);
    if (n > 4) ExitProcess(0x7777);
    return EXCEPTION_EXECUTE_HANDLER;
}

static DWORD WINAPI killer4(void *p) {
    (void)p;
    Sleep(3000);
    printf("%s still unwinding after 3 s\n", cname);
    ExitProcess(0x4444);
    return 0;
}

static void __cdecl inner4(void) {
    __try {
        RaiseException(CODE + 4, 0, 0, NULL);
        printf("%s raise returned\n", cname);
    } __finally {
        LONG n = InterlockedIncrement(&fin4_n);
        printf("%s inner finally abnormal %d\n", cname, AbnormalTermination());
        if (n == 1 && AbnormalTermination() && mode4 == 2) RaiseException(CODE + 5, 0, 0, NULL);
        if (n == 1 && AbnormalTermination() && mode4 == 3) *(volatile int *)0 = 1;
        printf("%s inner finally done\n", cname);
    }
}

static void case4(void) {
    __try {
        ((void (*)(void (__cdecl *)(void)))code4)(inner4);
        printf("%s F returned\n", cname);
    } __finally {
        printf("%s outer finally abnormal %d\n", cname, AbnormalTermination());
    }
}

static void round4_child(const char *c) {
    unsigned char *p;
    DWORD64 to = (DWORD64)h4;
    RUNTIME_FUNCTION *rf;
    code4 = (unsigned char *)VirtualAlloc(NULL, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    p = code4;
    /* +0 F */
    memcpy(p, "\x48\x83\xEC\x28" "\xFF\xD1" "\x90" "\x48\x83\xC4\x28" "\xC3", 12);
    /* +0x20 H: mov rax, h4; jmp rax */
    p[0x20] = 0x48; p[0x21] = 0xB8; memcpy(p + 0x22, &to, 8); p[0x2A] = 0xFF; p[0x2B] = 0xE0;
    /* +0x40 UNWIND_INFO: version 1, EHANDLER|UHANDLER, prolog 4, one code
       (at 4: UWOP_ALLOC_SMALL 0x28), the handler's RVA, no data. */
    p[0x40] = 0x01 | (UNW_FLAG_EHANDLER | UNW_FLAG_UHANDLER) << 3; p[0x41] = 4; p[0x42] = 1; p[0x43] = 0;
    p[0x44] = 4; p[0x45] = 0x42; p[0x46] = 0; p[0x47] = 0;
    *(DWORD *)(p + 0x48) = 0x20;
    rf = (RUNTIME_FUNCTION *)(p + 0x60);
    rf->BeginAddress = 0; rf->EndAddress = 12; rf->UnwindData = 0x40;
    if (!RtlAddFunctionTable(rf, 1, (DWORD64)code4)) { printf("%s no table\n", c); return; }
    AddVectoredExceptionHandler(1, veh4);
    AddVectoredContinueHandler(1, vch4);
    if (!strcmp(c, "r4_lang")) mode4 = 1;
    else if (!strcmp(c, "r4_lang_default")) mode4 = -1;
    else if (!strcmp(c, "r4_raise")) mode4 = 2;
    else if (!strcmp(c, "r4_raise_default")) mode4 = -2;
    else if (!strcmp(c, "r4_av")) mode4 = 3;
    else if (!strcmp(c, "r4_hret0")) mode4 = 5;
    else if (!strcmp(c, "r4_hloop")) mode4 = 6;
    else { printf("%s bad\n", c); return; }
    if (mode4 > 0) SetUnhandledExceptionFilter(uef4);
    else { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX); mode4 = -mode4; }
    if (mode4 == 6) CloseHandle(CreateThread(NULL, 0, killer4, NULL, 0, NULL));
    case4();
    printf("%s end\n", c);
}

const char *round4[] = {
    "r4_lang", "r4_lang_default", "r4_raise", "r4_raise_default", "r4_av", "r4_hret0", "r4_hloop",
};
const size_t round4_count = sizeof round4 / sizeof round4[0];
#endif

/* ── round 5 (#1564, #1563): where a raised exception's address and
 * context are, and a registration record the dispatch cannot take.
 *
 *   r5_kb: RaiseException from a naked function with a frame (push ebp;
 *     mov ebp, esp); the vectored handler continues. Each handler prints
 *     "addr A eip E same S esp D ebp D [ebp] X [ebp+4] Y": modules as
 *     where() names them, esp/ebp relative to the stack pointer at the
 *     call (before the arguments), [ebp] "callers" when it is the naked
 *     function's EBP. Then "returned esp D ebp ok|other".
 *   r5_disp5 / r5_contnc: h2 answers 5 / continues a noncontinuable
 *     exception: NTDLL's STATUS_INVALID_DISPOSITION / NONCONTINUABLE seen
 *     the same way; r5_disp5v / r5_contncv: the vectored handler
 *     continues that one (only that one): what follows.
 *   r5_kb64 (x64): RaiseException; the handler prints the record's and
 *     the context's modules and whether they are the same, and continues.
 *   r5_ok, r5_heap, r5_mis, r5_hstack, r5_hheap: frames h3 (head) and h1
 *     (outermost), between them record 2: a frame of the probe's (ok), in
 *     the heap (heap, the line says whether above or below the stack), on
 *     the stack misaligned by 1 (mis), aligned on the stack with its
 *     handler an address on the stack (hstack) or in VirtualAlloc'd
 *     PAGE_EXECUTE_READWRITE memory jumping to the handler (hheap). Every
 *     frame searches on. Each run once as is and once under a copy of the
 *     program with SEHOP off (Set-ProcessMitigation -Disable SEHOP), the
 *     workflow's files say which.
 */
static void *p_raise_exc;
static const char *mod5(DWORD_PTR a) {
    static char buf[2][MAX_PATH];
    static int n;
    HMODULE m = NULL;
    char *name = buf[n++ & 1], *base;
    if (!a) return "0";
    if (GetModuleHandleExA(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                           (LPCSTR)a, &m) && GetModuleFileNameA(m, name, MAX_PATH)) {
        base = strrchr(name, '\\');
        return base ? base + 1 : name;
    }
    return "none";
}

#ifdef _WIN64
static LONG CALLBACK veh5_64(EXCEPTION_POINTERS *e) {
    EXCEPTION_RECORD *r = e->ExceptionRecord;
    CONTEXT *c = e->ContextRecord;
    printf("%s veh: code 0x%08lX flags 0x%lX addr %s", cname, r->ExceptionCode, r->ExceptionFlags,
           mod5((DWORD_PTR)r->ExceptionAddress));
    printf(" rip %s same %d\n", mod5(c->Rip), (DWORD_PTR)r->ExceptionAddress == c->Rip);
    return r->ExceptionCode == CODE ? EXCEPTION_CONTINUE_EXECUTION : EXCEPTION_CONTINUE_SEARCH;
}

static void round5_child(const char *c) {
    AddVectoredExceptionHandler(1, veh5_64);
    if (!strcmp(c, "r5_kb64")) {
        RaiseException(CODE, 0, 0, NULL);
        printf("%s returned\n", cname);
    } else {
        printf("%s bad\n", cname);
    }
    printf("%s end\n", cname);
}

static const char *round5[] = { "r5_kb64" };
#else
static DWORD r5_ebp, r5_after_esp, r5_after_ebp, first_esp5;
static DWORD veh5_code;  /* the code the vectored handler continues (0: none) */

static __declspec(naked) void r5_raise(DWORD flags) {
    __asm {
        push ebp
        mov ebp, esp
        mov r5_ebp, ebp
        mov eax, [ebp + 8]
        mov esp_before, esp
        push 0
        push 0
        push eax
        push CODE
        call dword ptr [p_raise_exc]
        mov r5_after_esp, esp
        mov r5_after_ebp, ebp
        pop ebp
        ret
    }
}

static void show5(const char *who, int slot, EXCEPTION_RECORD *r, CONTEXT *c) {
    DWORD at;
    if (++calls[slot] > 6) return;
    printf("%s %s: code 0x%08lX flags 0x%lX", cname, who, r->ExceptionCode, r->ExceptionFlags);
    where("addr", (DWORD)r->ExceptionAddress, raiser);
    where("eip", c->Eip, raiser);
    printf(" same %d esp %+ld ebp %+ld", (DWORD)r->ExceptionAddress == c->Eip, (long)(c->Esp - esp_before),
           (long)(c->Ebp - esp_before));
    if (first_esp5) printf(" esp-first %+ld", (long)(c->Esp - first_esp5));
    if (!IsBadReadPtr((void *)c->Ebp, 8)) {
        at = *(DWORD *)c->Ebp;
        if (at == r5_ebp) printf(" [ebp] callers");
        else where("[ebp]", at, raiser);
        where("[ebp+4]", *(DWORD *)(c->Ebp + 4), raiser);
    } else {
        printf(" [ebp] unreadable");
    }
    printf("\n");
    if (r->ExceptionCode == CODE && !first_esp5) first_esp5 = c->Esp;
}

static LONG CALLBACK veh5(EXCEPTION_POINTERS *e) {
    show5("veh", 0, e->ExceptionRecord, e->ContextRecord);
    return veh5_code && e->ExceptionRecord->ExceptionCode == veh5_code ? EXCEPTION_CONTINUE_EXECUTION
                                                                      : EXCEPTION_CONTINUE_SEARCH;
}

static LONG CALLBACK vch5(EXCEPTION_POINTERS *e) {
    show5("vch", 1, e->ExceptionRecord, e->ContextRecord);
    return EXCEPTION_CONTINUE_SEARCH;
}

static LONG WINAPI uef5(EXCEPTION_POINTERS *e) {
    show5("uef", 2, e->ExceptionRecord, e->ContextRecord);
    return EXCEPTION_EXECUTE_HANDLER;
}

static EXCEPTION_DISPOSITION __cdecl frame5(EXCEPTION_RECORD *r, void *frame, CONTEXT *c, void *dc) {
    reg_t *f = (reg_t *)frame;
    char who[8];
    int a;
    (void)dc;
    sprintf(who, "h%d", f->id);
    show5(who, 2 + f->id, r, c);
    if (r->ExceptionFlags & 6) return ExceptionContinueSearch;
    a = answer_code && r->ExceptionCode != answer_code ? -1 : answer_exc[f->id];
    if (a >= 0) return (EXCEPTION_DISPOSITION)a;
    return ExceptionContinueSearch;
}

static void push5(reg_t *f, int id) {
    f->handler = (void *)frame5;
    f->id = id;
    f->next = (reg_t *)__readfsdword(0);
    __writefsdword(0, (DWORD)f);
}

static void report5(void) {
    printf("%s returned esp %+ld ebp %s\n", cname, (long)(r5_after_esp - esp_before),
           r5_after_ebp == r5_ebp ? "ok" : "other");
}

/* h2 answering, under h1 */
static void case_disp5(const char *c) {
    reg_t h1, h2;
    push5(&h1, 1);
    push5(&h2, 2);
    answer_code = CODE;
    answer_exc[1] = 1;
    if (!strncmp(c, "r5_disp5", 8)) answer_exc[2] = 5;
    else answer_exc[2] = 0;
    if (!strcmp(c, "r5_disp5v")) veh5_code = STATUS_INVALID_DISPOSITION;
    if (!strcmp(c, "r5_contncv")) veh5_code = STATUS_NONCONTINUABLE_EXCEPTION;
    r5_raise(strncmp(c, "r5_contnc", 9) ? 0 : 1);
    report5();
    pop_frame(&h2);
    pop_frame(&h1);
}

/* h3 -> record 2 -> h1 */
static void case_chain5(const char *c) {
    reg_t h1, h3, ok2, *bad = &ok2;
    DWORD room[16];
    unsigned char *code;
    char *misal = (char *)room + 1;
    NT_TIB *tib = (NT_TIB *)NtCurrentTeb();
    push5(&h1, 1);
    answer_exc[1] = answer_exc[2] = answer_exc[3] = 1;
    memset(room, 0, sizeof room);
    if (!strcmp(c, "r5_heap")) {
        bad = (reg_t *)HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, 64);
        printf("%s record %s the stack\n", cname, (DWORD)bad < (DWORD)tib->StackLimit ? "below" : "above");
    }
    if (!strcmp(c, "r5_mis")) bad = (reg_t *)misal;
    bad->id = 2;
    bad->handler = (void *)frame5;
    if (!strcmp(c, "r5_hstack")) { room[0] = 0xC3C3C3C3; bad->handler = (void *)&room[0]; }
    if (!strcmp(c, "r5_hheap")) {
        code = (unsigned char *)VirtualAlloc(NULL, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
        code[0] = 0xB8;
        *(DWORD *)(code + 1) = (DWORD)frame5;
        code[5] = 0xFF; code[6] = 0xE0;     /* mov eax, frame5; jmp eax */
        bad->handler = code;
    }
    bad->next = (reg_t *)__readfsdword(0);
    __writefsdword(0, (DWORD)bad);
    push5(&h3, 3);
    raiser = (void *)r5_raise;
    r5_raise(0);
    report5();
    __writefsdword(0, (DWORD)h1.next);
}

static void round5_child(const char *c) {
    p_raise_exc = (void *)RaiseException;
    AddVectoredExceptionHandler(1, veh5);
    AddVectoredContinueHandler(1, vch5);
    SetUnhandledExceptionFilter(uef5);
    raiser = (void *)r5_raise;
    if (!strcmp(c, "r5_kb")) {
        reg_t h1;
        push5(&h1, 1);
        veh5_code = CODE;
        r5_raise(0);
        report5();
        pop_frame(&h1);
    } else if (!strncmp(c, "r5_disp5", 8) || !strncmp(c, "r5_contnc", 9)) {
        case_disp5(c);
    } else {
        case_chain5(c);
    }
    printf("%s end\n", cname);
}

static const char *round5[] = {
    "r5_kb", "r5_disp5", "r5_disp5v", "r5_contnc", "r5_contncv",
    "r5_ok", "r5_heap", "r5_mis", "r5_hstack", "r5_hheap",
};
#endif

static void run_list(const char **list, size_t count) {
    char self[MAX_PATH], cmd[MAX_PATH + 64];
    size_t i;
    const char **round5 = list;
    GetModuleFileNameA(NULL, self, MAX_PATH);
    printf("ptr %u\n", (unsigned)(sizeof(void *) * 8));
    for (i = 0; i < count; i++) {
        STARTUPINFOA si;
        PROCESS_INFORMATION pi;
        DWORD code = 0;
        memset(&si, 0, sizeof si);
        si.cb = sizeof si;
        sprintf(cmd, "\"%s\" case %s", self, round5[i]);
        if (!CreateProcessA(NULL, cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
            printf("%s exit: start err %lu\n", round5[i], GetLastError());
            continue;
        }
        if (WaitForSingleObject(pi.hProcess, 20000) != WAIT_OBJECT_0) {
            TerminateProcess(pi.hProcess, 0xDEAD);
            printf("%s exit: hung\n", round5[i]);
        } else {
            GetExitCodeProcess(pi.hProcess, &code);
            printf("%s exit: 0x%lX\n", round5[i], code);
        }
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
    }
}

static void round5_main(void) { run_list(round5, sizeof round5 / sizeof round5[0]); }

/* ── round 6 (#1591, #1592, #1593): where a 64-bit raise's address and
 * context are and what unwinds from it; what SEHOP checks of the chain;
 * which handlers a 32-bit dispatch and RtlUnwind refuse, by DEP policy and
 * image flags.
 *
 *   x64 r6_kb64 / r6_rtl64_0 / r6_rtl64_g / r6_av64: RaiseException,
 *     RtlRaiseException of a record with ExceptionAddress 0 or 0x5678 (g)
 *     and a write to address 0, from a function F. The vectored handler
 *     prints "addr A [kb+0xN] rip R same S rsp D entry E unwound U+0xN
 *     rsp D": modules (mod5), the address's offset from KERNELBASE's
 *     RaiseException, the context's Rsp relative to F's return-address
 *     slot, whether RtlLookupFunctionEntry found the Rip, where one
 *     RtlVirtualUnwind (or a leaf's Rip = [Rsp]) goes (its offset from F)
 *     and its Rsp, the same way.
 *   x86, each child first prints its DEP policy ("dep: flags F perm P exec
 *     X", GetProcessDEPPolicy and ProcessExecuteFlags):
 *   r6_chain: the FS:[0] chain of the main thread and of a new thread,
 *     each record as [top-0xN MODULE]: its distance below StackBase and
 *     its handler's module.
 *   r6_ok, r6_asc, r6_desc: frames h3 (head, a deeper function) and h1
 *     (an outer function's), between them records of the middle
 *     function: one (ok), two of one array linked to ascending addresses
 *     (asc: lower -> higher) or descending (desc).
 *   r6_end: h3 is the whole chain (its next 0xFFFFFFFF); r6_fakeend: h3 ->
 *     a record of the middle function with next 0xFFFFFFFF and the chain's
 *     real last handler.
 *   r6_hheap, r6_hrw: record 2's handler a stub jumping to the handler in
 *     VirtualAlloc'd PAGE_EXECUTE_READWRITE memory / in the heap; _off:
 *     after SetProcessDEPPolicy(0); _xde: after ProcessExecuteFlags |=
 *     MEM_EXECUTE_OPTION_EXECUTE_DISPATCH_ENABLE (0x10).
 *   r6_uw_ok, r6_uw_heap, r6_uw_mis, r6_uw_hstack, r6_uw_hheap: h3 calls
 *     RtlUnwind(&h1, ..., NULL, 0x77) over record 2 (a frame, in the heap,
 *     misaligned, its handler on the stack, its handler in RWX memory):
 *     "returned 0xV head H" if it returns.
 * The workflow runs the x86 cases as built (/SAFESEH:NO), with SEHOP off,
 * linked /NXCOMPAT:NO, linked /SAFESEH (frame5 not a registered handler)
 * and with IMAGE_DLLCHARACTERISTICS_NO_SEH set in a copy.
 */
#ifdef _WIN64
static DWORD_PTR ret_slot6;

static LONG CALLBACK veh6_64(EXCEPTION_POINTERS *e);

static __declspec(noinline) void raise6(int how) {
    EXCEPTION_RECORD r;
    ret_slot6 = (DWORD_PTR)_AddressOfReturnAddress();
    memset(&r, 0, sizeof r);
    r.ExceptionCode = CODE;
    if (how == 0) RaiseException(CODE, 0, 0, NULL);
    else if (how == 1 || how == 2) {
        r.ExceptionAddress = how == 2 ? (void *)0x5678 : NULL;
        p_rtl(&r);
    } else {
        *(volatile int *)0 = 1;
    }
    printf("%s returned\n", cname);
}

static LONG CALLBACK veh6_64(EXCEPTION_POINTERS *e) {
    EXCEPTION_RECORD *r = e->ExceptionRecord;
    CONTEXT *c = e->ContextRecord, u = *c;
    DWORD_PTR kb = (DWORD_PTR)GetProcAddress(GetModuleHandleA("kernelbase.dll"), "RaiseException");
    DWORD64 base = 0, frame = 0;
    void *data = NULL;
    PRUNTIME_FUNCTION f;
    printf("%s veh: code 0x%08lX flags 0x%lX addr %s", cname, r->ExceptionCode, r->ExceptionFlags,
           mod5((DWORD_PTR)r->ExceptionAddress));
    if ((DWORD_PTR)r->ExceptionAddress == 0x5678) printf(" given");
    if ((DWORD_PTR)r->ExceptionAddress - kb < 0x1000) printf(" kb+0x%llX", (unsigned long long)((DWORD_PTR)r->ExceptionAddress - kb));
    printf(" rip %s same %d rsp %+lld", mod5(c->Rip), (DWORD_PTR)r->ExceptionAddress == c->Rip,
           (long long)(c->Rsp - ret_slot6));
    f = RtlLookupFunctionEntry(c->Rip, &base, NULL);
    if (f) {
        RtlVirtualUnwind(UNW_FLAG_NHANDLER, base, c->Rip, f, &u, &data, &frame, NULL);
    } else {
        u.Rip = *(DWORD64 *)u.Rsp;
        u.Rsp += 8;
    }
    printf(" entry %d unwound %s", f != NULL, mod5(u.Rip));
    if (u.Rip - (DWORD64)raise6 < 0x200) printf("+0x%llX", (unsigned long long)(u.Rip - (DWORD64)raise6));
    printf(" rsp %+lld\n", (long long)(u.Rsp - ret_slot6));
    return r->ExceptionCode == CODE ? EXCEPTION_CONTINUE_EXECUTION : EXCEPTION_CONTINUE_SEARCH;
}

static void round6_child(const char *c) {
    SetErrorMode(SEM_NOGPFAULTERRORBOX);
    AddVectoredExceptionHandler(1, veh6_64);
    if (!strcmp(c, "r6_kb64")) raise6(0);
    else if (!strcmp(c, "r6_rtl64_0")) raise6(1);
    else if (!strcmp(c, "r6_rtl64_g")) raise6(2);
    else if (!strcmp(c, "r6_av64")) raise6(3);
    else printf("%s bad\n", cname);
    printf("%s end\n", cname);
}

static const char *round6[] = { "r6_kb64", "r6_rtl64_0", "r6_rtl64_g", "r6_av64" };
#else
typedef LONG (NTAPI *ntqip_t)(HANDLE, ULONG, PVOID, ULONG, PULONG);
typedef LONG (NTAPI *ntsip_t)(HANDLE, ULONG, PVOID, ULONG);

static void dep6(const char *when) {
    DWORD flags = 0, exec = 0;
    BOOL perm = 0;
    HMODULE nt = GetModuleHandleA("ntdll.dll");
    ntqip_t q = (ntqip_t)GetProcAddress(nt, "NtQueryInformationProcess");
    LONG st = q(GetCurrentProcess(), 34, &exec, sizeof exec, NULL);
    GetProcessDEPPolicy(GetCurrentProcess(), &flags, &perm);
    printf("%s dep%s: flags %lu perm %d exec 0x%lX (0x%lX)\n", cname, when, flags, perm, exec, (DWORD)st);
}

static void chain6(const char *who) {
    NT_TIB *tib = (NT_TIB *)NtCurrentTeb();
    reg_t *r = (reg_t *)__readfsdword(0);
    int i = 0;
    printf("%s chain %s:", cname, who);
    while ((DWORD)r != 0xFFFFFFFF && i++ < 16) {
        printf(" [top-0x%lX %s]", (DWORD)tib->StackBase - (DWORD)r, mod5((DWORD_PTR)r->handler));
        r = r->next;
    }
    printf(" end\n");
}

static DWORD WINAPI thread6(void *p) {
    (void)p;
    chain6("thread");
    return 0;
}

static reg_t *last6(void) {
    reg_t *r = (reg_t *)__readfsdword(0), *last = NULL;
    while ((DWORD)r != 0xFFFFFFFF) { last = r; r = r->next; }
    return last;
}

static void *stub6(int heap) {
    unsigned char *code = heap ? (unsigned char *)HeapAlloc(GetProcessHeap(), 0, 16)
                               : (unsigned char *)VirtualAlloc(NULL, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    code[0] = 0xB8;
    *(DWORD *)(code + 1) = (DWORD)frame5;
    code[5] = 0xFF; code[6] = 0xE0;         /* mov eax, frame5; jmp eax */
    return code;
}

static reg_t *h1_6;

static __declspec(noinline) void inner6(const char *c, reg_t *end) {
    reg_t h3;
    push5(&h3, 3);
    if (end) h3.next = end;
    raiser = (void *)r5_raise;
    if (!strncmp(c, "r6_uw_", 6)) {
        DWORD ret;
        raiser = (void *)unwind_via;
        ret = unwind_via(h1_6, (PVOID)went_to_target, NULL, (PVOID)0x77);
        printf("%s returned 0x%lX head %s\n", cname, ret,
               __readfsdword(0) == (DWORD)h1_6 ? "h1" : __readfsdword(0) == (DWORD)&h3 ? "h3" : "other");
    } else {
        r5_raise(0);
        report5();
    }
    __writefsdword(0, (DWORD)h1_6->next);
}

static __declspec(noinline) void mid6(const char *c) {
    reg_t two[2], fake;
    DWORD room[16];
    reg_t *bad = &two[0];
    memset(room, 0, sizeof room);
    two[0].id = 2; two[0].handler = (void *)frame5;
    two[1].id = 4; two[1].handler = (void *)frame5;
    if (!strcmp(c, "r6_end")) { inner6(c, (reg_t *)0xFFFFFFFF); return; }
    if (!strcmp(c, "r6_fakeend")) {
        fake.id = 5;
        fake.handler = last6()->handler;
        fake.next = (reg_t *)0xFFFFFFFF;
        inner6(c, &fake);
        return;
    }
    if (!strcmp(c, "r6_asc")) {
        two[1].next = (reg_t *)__readfsdword(0);
        two[0].next = &two[1];
        __writefsdword(0, (DWORD)&two[0]);
        inner6(c, NULL);
        return;
    }
    if (!strcmp(c, "r6_desc")) {
        two[0].next = (reg_t *)__readfsdword(0);
        two[1].next = &two[0];
        __writefsdword(0, (DWORD)&two[1]);
        inner6(c, NULL);
        return;
    }
    if (!strcmp(c, "r6_uw_heap")) bad = (reg_t *)HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, 64);
    if (!strcmp(c, "r6_uw_mis")) bad = (reg_t *)((char *)room + 1);
    bad->id = 2;
    bad->handler = (void *)frame5;
    if (!strcmp(c, "r6_uw_hstack")) { room[8] = 0xC3C3C3C3; bad->handler = (void *)&room[8]; }
    if (!strcmp(c, "r6_uw_hheap") || !strncmp(c, "r6_hheap", 8)) bad->handler = stub6(0);
    if (!strncmp(c, "r6_hrw", 6)) bad->handler = stub6(1);
    bad->next = (reg_t *)__readfsdword(0);
    __writefsdword(0, (DWORD)bad);
    inner6(c, NULL);
}

static void round6_child(const char *c) {
    reg_t h1;
    size_t n = strlen(c);
    p_raise_exc = (void *)RaiseException;
    dep6("");
    if (!strcmp(c, "r6_chain")) {
        HANDLE t;
        chain6("main");
        t = CreateThread(NULL, 0, thread6, NULL, 0, NULL);
        WaitForSingleObject(t, INFINITE);
        printf("%s end\n", cname);
        return;
    }
    if (n > 4 && !strcmp(c + n - 4, "_off")) {
        BOOL ok = SetProcessDEPPolicy(0);
        printf("%s SetProcessDEPPolicy(0) %d err %lu\n", cname, ok, ok ? 0 : GetLastError());
        dep6(" now");
    }
    if (n > 4 && !strcmp(c + n - 4, "_xde")) {
        HMODULE nt = GetModuleHandleA("ntdll.dll");
        ntqip_t q = (ntqip_t)GetProcAddress(nt, "NtQueryInformationProcess");
        ntsip_t s = (ntsip_t)GetProcAddress(nt, "NtSetInformationProcess");
        DWORD exec = 0;
        LONG st;
        q(GetCurrentProcess(), 34, &exec, sizeof exec, NULL);
        exec |= 0x10;
        st = s(GetCurrentProcess(), 34, &exec, sizeof exec);
        printf("%s set exec 0x%lX: 0x%lX\n", cname, exec, (DWORD)st);
        dep6(" now");
    }
    AddVectoredExceptionHandler(1, veh5);
    AddVectoredContinueHandler(1, vch5);
    SetUnhandledExceptionFilter(uef5);
    answer_exc[1] = answer_exc[2] = answer_exc[3] = 1;
    push5(&h1, 1);
    h1_6 = &h1;
    mid6(c);
    printf("%s end\n", cname);
}

static const char *round6[] = {
    "r6_chain", "r6_ok", "r6_asc", "r6_desc", "r6_end", "r6_fakeend",
    "r6_hheap", "r6_hrw", "r6_hheap_off", "r6_hrw_off", "r6_hheap_xde", "r6_hrw_xde",
    "r6_uw_ok", "r6_uw_heap", "r6_uw_mis", "r6_uw_hstack", "r6_uw_hheap",
};
#endif

static void round6_main(void) { run_list(round6, sizeof round6 / sizeof round6[0]); }
