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

static void child(const char *c) {
    HMODULE nt = GetModuleHandleA("ntdll.dll");
    p_rtl = (rtl_raise_t)GetProcAddress(nt, "RtlRaiseException");
    p_ntraise = (nt_raise_t)GetProcAddress(nt, "NtRaiseException");
    p_ntcontinue = (nt_continue_t)GetProcAddress(nt, "NtContinue");
    p_capture = (capture_t)GetProcAddress(nt, "RtlCaptureContext");
    p_unwind = (unwind_t)GetProcAddress(nt, "RtlUnwind");
    cname = c;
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
    printf("%s end\n", cname);
}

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
    GetModuleFileNameA(NULL, self, MAX_PATH);
    printf("ptr %u\n", (unsigned)(sizeof(void *) * 8));
    for (i = 0; i < (argc == 2 ? sizeof round2 / sizeof round2[0] : sizeof cases / sizeof cases[0]); i++) {
        const char *name = argc == 2 ? round2[i] : cases[i];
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
    return 0;
}
