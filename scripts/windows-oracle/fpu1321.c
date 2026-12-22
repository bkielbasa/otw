/* The x87 and SSE as the CPU runs them (#1321), for OTW's x86
 * interpreter (crates/otw-x86emu): what QEMU, its differential oracle,
 * does not model. A 32-bit program (MSVC inline assembly; built with
 * the x64 tools it is round 1331's 64-bit probe, see `_WIN64` below):
 *
 *   cl /nologo /W3 fpu1321.c        (x86 tools)
 *   fpu1321.exe ..\..\crates\otw-x86emu\src\tests\testdata\x87_transcendental.rs.in
 *
 * Prints: the fnstenv/fnsave/fxsave images (reserved halves, tags,
 * FOP, MXCSR_MASK); the status word after masked exceptions, stack
 * faults, constants under each RC, fprem's steps; OF/SF/AF after fcomi;
 * fisttp and cvtt out of range; whether cvtpi2ps from memory enters MMX
 * mode; minss/maxss under DAZ; rcpps/rsqrtps of a few values; the
 * transcendental instructions on the cases of the file given (each the
 * result next to the correctly rounded one); and from exception
 * handlers, unmasked SSE and x87 exceptions (the context's MXCSR, XMM0,
 * status word, TOP).
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <intrin.h>

#ifdef _WIN64
/* Round 1331, the 64-bit build (x64 tools: `cl /nologo /W3 fpu1321.c`):
 * the images in 64-bit mode. MSVC has no x64 inline assembly, so the
 * instructions are bytes in a page above 4 GiB (the operands' addresses
 * too, to see what is cut to 32 bits). An unmasked zero divide is left
 * pending so that AMD's fxsave writes FIP, FDP and FOP (it stores zeros
 * otherwise). Prints: fxsave and fxsave64 (REX.W) after `fdiv m64` at a
 * known RIP and operand address; fnstenv and fnsave in 64-bit mode;
 * fxsave64 after fxrstor64 and after fxrstor of images whose FIP/FDP
 * fields are patterns (ZE pending in them too); XMM8 in the images;
 * fnstenv and fnsave with REX.W after fld1, fldpi. */
static void dump(const char *name, const unsigned char *p, int n) {
    int i;
    printf("%s:", name);
    for (i = 0; i < n; i++) printf(" %02x", p[i]);
    printf("\n");
}

static const unsigned char stub[] = {
    0xF3, 0x44, 0x0F, 0x7F, 0x81, 0x00, 0x0F, 0x00, 0x00, /* movdqu [rcx+0xF00], xmm8 */
    0xF3, 0x44, 0x0F, 0x6F, 0x42, 0x10,                   /* movdqu xmm8, [rdx+0x10] */
    0xDB, 0xE3,                                           /* fninit */
    0xD9, 0x6A, 0x20,                                     /* fldcw [rdx+0x20] (ZE unmasked) */
    0xDD, 0x02,                                           /* fld qword [rdx] (1.0) */
    0xDC, 0x72, 0x08,                                     /* +0x16: fdiv qword [rdx+8] (0.0): pending */
    0x0F, 0xAE, 0x01,                                     /* fxsave [rcx] */
    0x48, 0x0F, 0xAE, 0x81, 0x00, 0x02, 0x00, 0x00,       /* fxsave64 [rcx+0x200] */
    0xD9, 0xB1, 0x00, 0x04, 0x00, 0x00,                   /* fnstenv [rcx+0x400] */
    0xDD, 0xB1, 0x20, 0x04, 0x00, 0x00,                   /* fnsave [rcx+0x420] */
    0x48, 0x0F, 0xAE, 0x89, 0x00, 0x05, 0x00, 0x00,       /* fxrstor64 [rcx+0x500] */
    0x48, 0x0F, 0xAE, 0x81, 0x00, 0x07, 0x00, 0x00,       /* fxsave64 [rcx+0x700] */
    0x0F, 0xAE, 0x89, 0x00, 0x09, 0x00, 0x00,             /* fxrstor [rcx+0x900] */
    0x48, 0x0F, 0xAE, 0x81, 0x00, 0x0B, 0x00, 0x00,       /* fxsave64 [rcx+0xB00] */
    0x0F, 0xAE, 0x81, 0x00, 0x0D, 0x00, 0x00,             /* fxsave [rcx+0xD00] */
    0xDB, 0xE2,                                           /* fnclex */
    0xD9, 0xE8,                                           /* fld1 */
    0xD9, 0xEB,                                           /* fldpi */
    0x48, 0xD9, 0xB1, 0x40, 0x0E, 0x00, 0x00,             /* REX.W fnstenv [rcx+0xE40] */
    0x48, 0xDD, 0xB1, 0x80, 0x0E, 0x00, 0x00,             /* REX.W fnsave [rcx+0xE80] */
    0xF3, 0x44, 0x0F, 0x6F, 0x81, 0x00, 0x0F, 0x00, 0x00, /* movdqu xmm8, [rcx+0xF00] */
    0xDB, 0xE3,                                           /* fninit */
    0xC3,                                                 /* ret */
};

/* Round 1335 (`fpu1321.exe canon1335`): accesses that start canonical
 * and run past the end of the lower half (or start below the upper
 * half, or wrap at 2^64), as the CPU faults them and Windows reports
 * them. Each case loads RAX, RCX, RDX, RBX, RBP, RSI, RDI, XMM0 and XMM1
 * from a block, runs one instruction, and a vectored handler prints the
 * exception code, its parameters and RIP's offset from the instruction,
 * then resumes at the stub's end (which restores RSP). */
typedef struct {
    unsigned long long rax, rcx, rdx, rbx, unused, rbp, rsi, rdi;
    unsigned long long xmm0[2], xmm1[2];
} Regs;

static unsigned char *canon_code;
static unsigned long long canon_insn, canon_done;
static volatile int canon_hit;

static LONG CALLBACK canon_handler(EXCEPTION_POINTERS *e) {
    EXCEPTION_RECORD *r = e->ExceptionRecord;
    CONTEXT *c = e->ContextRecord;
    if (c->Rip < (ULONG_PTR)canon_code || c->Rip >= (ULONG_PTR)canon_code + 0x1000) return EXCEPTION_CONTINUE_SEARCH;
    canon_hit = 1;
    printf(" code %08lx params %lu", r->ExceptionCode, r->NumberParameters);
    if (r->NumberParameters >= 2) printf(" info %llx %llx", (unsigned long long)r->ExceptionInformation[0], (unsigned long long)r->ExceptionInformation[1]);
    printf(" rip %+lld\n", (long long)(c->Rip - canon_insn));
    c->Rip = canon_done;
    return EXCEPTION_CONTINUE_EXECUTION;
}

static void canon_case(const char *name, const unsigned char *insn, int n, Regs *regs) {
    static const unsigned char head[] = {
        0x53, 0x55, 0x56, 0x57,                         /* push rbx, rbp, rsi, rdi */
        0x49, 0xBB, 0, 0, 0, 0, 0, 0, 0, 0,             /* mov r11, &saved */
        0x49, 0x89, 0x23,                               /* mov [r11], rsp */
        0xF3, 0x0F, 0x6F, 0x41, 0x40,                   /* movdqu xmm0, [rcx+0x40] */
        0xF3, 0x0F, 0x6F, 0x49, 0x50,                   /* movdqu xmm1, [rcx+0x50] */
        0x48, 0x8B, 0x01,                               /* mov rax, [rcx] */
        0x48, 0x8B, 0x51, 0x10,                         /* mov rdx, [rcx+0x10] */
        0x48, 0x8B, 0x59, 0x18,                         /* mov rbx, [rcx+0x18] */
        0x48, 0x8B, 0x69, 0x28,                         /* mov rbp, [rcx+0x28] */
        0x48, 0x8B, 0x71, 0x30,                         /* mov rsi, [rcx+0x30] */
        0x48, 0x8B, 0x79, 0x38,                         /* mov rdi, [rcx+0x38] */
        0x48, 0x8B, 0x49, 0x08,                         /* mov rcx, [rcx+8] */
    };
    static const unsigned char tail[] = {
        0x49, 0xBB, 0, 0, 0, 0, 0, 0, 0, 0,             /* done: mov r11, &saved */
        0x49, 0x8B, 0x23,                               /* mov rsp, [r11] */
        0x0F, 0x77,                                     /* emms */
        0x5F, 0x5E, 0x5D, 0x5B,                         /* pop rdi, rsi, rbp, rbx */
        0xC3,                                           /* ret */
    };
    unsigned char *p = canon_code;
    unsigned long long saved = (unsigned long long)(canon_code + 0xF00);
    memcpy(p, head, sizeof head);
    memcpy(p + 6, &saved, 8);
    p += sizeof head;
    canon_insn = (unsigned long long)p;
    memcpy(p, insn, n);
    p += n;
    canon_done = (unsigned long long)p;
    memcpy(p, tail, sizeof tail);
    memcpy(p + 2, &saved, 8);
    FlushInstructionCache(GetCurrentProcess(), canon_code, 0x1000);
    printf("%s:", name);
    canon_hit = 0;
    ((void (*)(Regs *))canon_code)(regs);
    if (!canon_hit) printf(" no exception\n");
}

static void canon1335(void) {
    static const unsigned char mov_rax_m[] = {0x48, 0x8B, 0x01};          /* mov rax, [rcx] */
    static const unsigned char mov_eax_m[] = {0x8B, 0x01};                /* mov eax, [rcx] */
    static const unsigned char mov_m_rax[] = {0x48, 0x89, 0x01};          /* mov [rcx], rax */
    static const unsigned char mov_rax_bp[] = {0x48, 0x8B, 0x45, 0x00};   /* mov rax, [rbp] (SS) */
    static const unsigned char mov_bp_rax[] = {0x48, 0x89, 0x45, 0x00};   /* mov [rbp], rax (SS) */
    static const unsigned char ds_rax_bp[] = {0x3E, 0x48, 0x8B, 0x45, 0x00}; /* mov rax, ds:[rbp] */
    static const unsigned char ss_rax_m[] = {0x36, 0x48, 0x8B, 0x01};     /* mov rax, ss:[rcx] */
    static const unsigned char add_m_rax[] = {0x48, 0x01, 0x01};          /* add [rcx], rax */
    static const unsigned char movdqu_ld[] = {0xF3, 0x0F, 0x6F, 0x01};    /* movdqu xmm0, [rcx] */
    static const unsigned char movdqu_st[] = {0xF3, 0x0F, 0x7F, 0x01};    /* movdqu [rcx], xmm0 */
    static const unsigned char fld_m80[] = {0xDB, 0x29};                  /* fld tbyte [rcx] */
    static const unsigned char fxsave_m[] = {0x0F, 0xAE, 0x01};           /* fxsave [rcx] */
    static const unsigned char fxrstor_m[] = {0x0F, 0xAE, 0x09};          /* fxrstor [rcx] */
    static const unsigned char fnsave_m[] = {0xDD, 0x31};                 /* fnsave [rcx] (108 bytes) */
    static const unsigned char lodsq[] = {0x48, 0xAD};
    static const unsigned char ss_lodsq[] = {0x36, 0x48, 0xAD};
    static const unsigned char stosq[] = {0x48, 0xAB};
    static const unsigned char push_m[] = {0xFF, 0x31};                   /* push qword [rcx] */
    static const unsigned char cmpxchg16b_m[] = {0x48, 0x0F, 0xC7, 0x09}; /* cmpxchg16b [rcx] */
    static const unsigned char maskmovdqu[] = {0x66, 0x0F, 0xF7, 0xC1};   /* maskmovdqu xmm0, xmm1 */
    static const unsigned char ss_maskmovdqu[] = {0x36, 0x66, 0x0F, 0xF7, 0xC1};
    static const unsigned char maskmovq[] = {0xF2, 0x0F, 0xD6, 0xC0, 0xF2, 0x0F, 0xD6, 0xC9, 0x0F, 0xF7, 0xC1}; /* movdq2q mm0, xmm0; movdq2q mm1, xmm1; maskmovq mm0, mm1 */
    const unsigned long long top = 0x00007FFFFFFFFFFFULL + 1;
    Regs r;
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("round 1335: rip offsets from the faulting instruction's first byte\n");
    canon_code = VirtualAlloc((void *)0x123456790000ULL, 0x1000, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE_READWRITE);
    if (!canon_code) canon_code = VirtualAlloc(NULL, 0x1000, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE_READWRITE);
    if (!canon_code) { printf("VirtualAlloc failed\n"); return; }
    AddVectoredExceptionHandler(1, canon_handler);
#define CASE(name, insn, reg, value) do { memset(&r, 0, sizeof r); r.reg = (value); canon_case(name, insn, sizeof insn, &r); } while (0)
    CASE("mov rax,[top-8] (ends at the top)", mov_rax_m, rcx, top - 8);
    CASE("mov rax,[top-4] (crosses)", mov_rax_m, rcx, top - 4);
    CASE("mov rax,[top-1] (crosses)", mov_rax_m, rcx, top - 1);
    CASE("mov eax,[top-4] (ends at the top)", mov_eax_m, rcx, top - 4);
    CASE("mov [top-4],rax (crosses)", mov_m_rax, rcx, top - 4);
    CASE("add [top-4],rax (crosses)", add_m_rax, rcx, top - 4);
    CASE("mov rax,[top] (non-canonical)", mov_rax_m, rcx, top);
    CASE("mov rax,[rbp=top-4] (SS, crosses)", mov_rax_bp, rbp, top - 4);
    CASE("mov [rbp=top-4],rax (SS, crosses)", mov_bp_rax, rbp, top - 4);
    CASE("mov rax,[rbp=top] (SS, non-canonical)", mov_rax_bp, rbp, top);
    CASE("mov rax,[rbp=top-8] (SS, ends at the top)", mov_rax_bp, rbp, top - 8);
    CASE("mov rax,ds:[rbp=top-4] (DS override, crosses)", ds_rax_bp, rbp, top - 4);
    CASE("mov rax,ss:[rcx=top-4] (SS override, crosses)", ss_rax_m, rcx, top - 4);
    CASE("mov rax,[-4] (wraps at 2^64)", mov_rax_m, rcx, 0xFFFFFFFFFFFFFFFCULL);
    CASE("mov rax,[-8] (ends at 2^64)", mov_rax_m, rcx, 0xFFFFFFFFFFFFFFF8ULL);
    CASE("mov rax,[-0x1000] (kernel page)", mov_rax_m, rcx, 0xFFFFFFFFFFFFF000ULL);
    CASE("mov rax,[0xFFFF7FFFFFFFFFFC] (starts below the upper half)", mov_rax_m, rcx, 0xFFFF7FFFFFFFFFFCULL);
    CASE("mov rax,[0xFFFF800000000000] (upper half's first byte)", mov_rax_m, rcx, 0xFFFF800000000000ULL);
    CASE("movdqu xmm0,[top-8] (crosses)", movdqu_ld, rcx, top - 8);
    CASE("movdqu xmm0,[top-16] (ends at the top)", movdqu_ld, rcx, top - 16);
    CASE("movdqu [top-1],xmm0 (crosses)", movdqu_st, rcx, top - 1);
    CASE("fld tbyte [top-8] (crosses)", fld_m80, rcx, top - 8);
    CASE("fld tbyte [top-10] (ends at the top)", fld_m80, rcx, top - 10);
    CASE("fxsave [top-0x1F0] (crosses)", fxsave_m, rcx, top - 0x1F0);
    CASE("fxsave [top-0x200] (ends at the top)", fxsave_m, rcx, top - 0x200);
    CASE("fxrstor [top-0x1F0] (crosses)", fxrstor_m, rcx, top - 0x1F0);
    CASE("fnsave [top-0x60] (crosses)", fnsave_m, rcx, top - 0x60);
    CASE("fnsave [top-0x6C] (ends at the top)", fnsave_m, rcx, top - 0x6C);
    CASE("lodsq rsi=top-4 (crosses)", lodsq, rsi, top - 4);
    CASE("ss: lodsq rsi=top-4 (crosses)", ss_lodsq, rsi, top - 4);
    CASE("stosq rdi=top-4 (crosses)", stosq, rdi, top - 4);
    CASE("push qword [top-4] (crosses)", push_m, rcx, top - 4);
    CASE("cmpxchg16b [top-16] (ends at the top)", cmpxchg16b_m, rcx, top - 16);
    /* maskmovdqu: xmm0 the data, xmm1 the mask (top bit of each byte). */
    memset(&r, 0, sizeof r); r.rdi = top - 8; r.xmm1[0] = 0x80;
    canon_case("maskmovdqu rdi=top-8 mask byte 0 (in the lower half)", maskmovdqu, sizeof maskmovdqu, &r);
    memset(&r, 0, sizeof r); r.rdi = top - 8; r.xmm1[0] = 0x80ULL << 56;
    canon_case("maskmovdqu rdi=top-8 mask byte 7 (the last byte below the top)", maskmovdqu, sizeof maskmovdqu, &r);
    memset(&r, 0, sizeof r); r.rdi = top - 8; r.xmm1[1] = 0x80ULL << 56;
    canon_case("maskmovdqu rdi=top-8 mask byte 15 (non-canonical)", maskmovdqu, sizeof maskmovdqu, &r);
    memset(&r, 0, sizeof r); r.rdi = top - 8;
    canon_case("maskmovdqu rdi=top-8 mask 0", maskmovdqu, sizeof maskmovdqu, &r);
    memset(&r, 0, sizeof r); r.rdi = top;
    canon_case("maskmovdqu rdi=top mask 0", maskmovdqu, sizeof maskmovdqu, &r);
    memset(&r, 0, sizeof r); r.rdi = top; r.xmm1[0] = 0x80;
    canon_case("maskmovdqu rdi=top mask byte 0", maskmovdqu, sizeof maskmovdqu, &r);
    memset(&r, 0, sizeof r); r.rdi = top - 8; r.xmm1[1] = 0x80ULL << 56;
    canon_case("ss: maskmovdqu rdi=top-8 mask byte 15", ss_maskmovdqu, sizeof ss_maskmovdqu, &r);
    memset(&r, 0, sizeof r); r.rdi = top - 8; r.xmm1[0] = 0x80;
    canon_case("ss: maskmovdqu rdi=top-8 mask byte 0", ss_maskmovdqu, sizeof ss_maskmovdqu, &r);
    memset(&r, 0, sizeof r); r.rdi = top; r.xmm1[0] = 0x80;
    canon_case("ss: maskmovdqu rdi=top mask byte 0", ss_maskmovdqu, sizeof ss_maskmovdqu, &r);
    memset(&r, 0, sizeof r); r.rdi = top - 4; r.xmm1[0] = 0x80;
    canon_case("maskmovq rdi=top-4 mask byte 0", maskmovq, sizeof maskmovq, &r);
    memset(&r, 0, sizeof r); r.rdi = top - 4; r.xmm1[0] = 0x80ULL << 56;
    canon_case("maskmovq rdi=top-4 mask byte 7 (non-canonical)", maskmovq, sizeof maskmovq, &r);
    memset(&r, 0, sizeof r); r.rdi = top - 4;
    canon_case("maskmovq rdi=top-4 mask 0", maskmovq, sizeof maskmovq, &r);
    /* Which segment a fault is #SS for, and the pieces of the x87
     * images and m80 (a piece wholly below the top page faults there
     * first: #PF at its address; one that crosses is #GP). */
    {
        static const unsigned char fs_rax_bp[] = {0x64, 0x48, 0x8B, 0x45, 0x00};      /* mov rax, fs:[rbp] */
        static const unsigned char gs_rax_bp[] = {0x65, 0x48, 0x8B, 0x45, 0x00};      /* mov rax, gs:[rbp] */
        static const unsigned char rax_rcx_rbp[] = {0x48, 0x8B, 0x04, 0x29};          /* mov rax, [rcx+rbp] */
        static const unsigned char rax_rbp_rcx[] = {0x48, 0x8B, 0x44, 0x0D, 0x00};    /* mov rax, [rbp+rcx+0] */
        static const unsigned char fstp_m80[] = {0xD9, 0xE8, 0xDB, 0x39};             /* fld1; fstp tbyte [rcx] */
        static const unsigned char fbld_m80[] = {0xDF, 0x21};                         /* fbld [rcx] */
        static const unsigned char fbstp_m80[] = {0xD9, 0xE8, 0xDF, 0x31};            /* fld1; fbstp [rcx] */
        static const unsigned char fnstenv_m[] = {0xD9, 0x31};                        /* fnstenv [rcx] (28 bytes) */
        static const unsigned char o16_fnstenv_m[] = {0x66, 0xD9, 0x31};              /* fnstenv [rcx] (14 bytes) */
        static const unsigned char fldenv_m[] = {0xD9, 0x21};                         /* fldenv [rcx] */
        static const unsigned char frstor_m[] = {0xDD, 0x21};                         /* frstor [rcx] */
        unsigned long long gs = __readgsqword(0x30);
        printf("gs base %llx\n", gs);
        CASE("mov rax,fs:[rbp=top-4] (FS override, crosses)", fs_rax_bp, rbp, top - 4);
        CASE("mov rax,gs:[rbp=top-4-gs] (GS override, crosses)", gs_rax_bp, rbp, top - 4 - gs);
        memset(&r, 0, sizeof r); r.rcx = top - 4;
        canon_case("mov rax,[rcx=top-4+rbp=0] (index RBP, crosses)", rax_rcx_rbp, sizeof rax_rcx_rbp, &r);
        memset(&r, 0, sizeof r); r.rbp = top - 4;
        canon_case("mov rax,[rbp=top-4+rcx=0] (base RBP in a SIB, crosses)", rax_rbp_rcx, sizeof rax_rbp_rcx, &r);
        CASE("fld tbyte [top-4] (crosses)", fld_m80, rcx, top - 4);
        CASE("fld tbyte [top-2] (crosses)", fld_m80, rcx, top - 2);
        CASE("fstp tbyte [top-8] (crosses)", fstp_m80, rcx, top - 8);
        CASE("fstp tbyte [top-4] (crosses)", fstp_m80, rcx, top - 4);
        CASE("fbld [top-8] (crosses)", fbld_m80, rcx, top - 8);
        CASE("fbstp [top-8] (crosses)", fbstp_m80, rcx, top - 8);
        CASE("fnstenv [top-4] (crosses)", fnstenv_m, rcx, top - 4);
        CASE("fnstenv [top-2] (crosses)", fnstenv_m, rcx, top - 2);
        CASE("fnstenv [top-0x10] (crosses)", fnstenv_m, rcx, top - 0x10);
        CASE("o16 fnstenv [top-2] (crosses)", o16_fnstenv_m, rcx, top - 2);
        CASE("o16 fnstenv [top-1] (crosses)", o16_fnstenv_m, rcx, top - 1);
        CASE("fldenv [top-4] (crosses)", fldenv_m, rcx, top - 4);
        CASE("fldenv [top-2] (crosses)", fldenv_m, rcx, top - 2);
        CASE("fldenv [top-0x10] (crosses)", fldenv_m, rcx, top - 0x10);
        CASE("fnsave [top-4] (crosses)", fnsave_m, rcx, top - 4);
        CASE("fnsave [top-2] (crosses)", fnsave_m, rcx, top - 2);
        CASE("frstor [top-4] (crosses)", frstor_m, rcx, top - 4);
        CASE("frstor [top-0x60] (crosses)", frstor_m, rcx, top - 0x60);
        CASE("fxsave [top-0x10] (crosses)", fxsave_m, rcx, top - 0x10);
    }
#undef CASE
}

int main(int argc, char **argv) {
    int info[4];
    char brand[49] = {0};
    unsigned char *page, *data, *img;
    double one = 1.0, zero = 0.0;
    unsigned short cw = 0x037B;
    unsigned long long v;
    unsigned int d;
    unsigned short w;
    __cpuid(info, 0x80000002); memcpy(brand, info, 16);
    __cpuid(info, 0x80000003); memcpy(brand + 16, info, 16);
    __cpuid(info, 0x80000004); memcpy(brand + 32, info, 16);
    printf("cpu: %s\n", brand);
    __cpuidex(info, 7, 0);
    printf("fdp_excptn_only %d fcs_fds_deprecated %d\n", (info[1] >> 6) & 1, (info[1] >> 13) & 1);
    if (argc > 1 && strcmp(argv[1], "canon1335") == 0) {
        canon1335();
        return 0;
    }
    page =VirtualAlloc((void *)0x123456780000ULL, 0x4000, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE_READWRITE);
    if (!page) page = VirtualAlloc(NULL, 0x4000, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE_READWRITE);
    if (!page) { printf("VirtualAlloc failed\n"); return 1; }
    data = page + 0x1000;
    img = page + 0x2000;
    memcpy(page, stub, sizeof stub);
    memcpy(data, &one, 8);
    memcpy(data + 8, &zero, 8);
    for (d = 0; d < 16; d++) data[0x10 + d] = (unsigned char)(0xA0 + d);
    memcpy(data + 0x20, &cw, 2);
    printf("code %p fdiv at %p operand at %p image at %p\n", page, page + 0x16, data + 8, img);
    /* The images to load: the current state, ES and ZE pending, the
     * FIP/FDP fields patterns. */
    _fxsave64(img + 0x500);
    memcpy(img + 0x500, &cw, 2);
    w = 0x8084;
    memcpy(img + 0x502, &w, 2);
    w = 0x0123;
    memcpy(img + 0x506, &w, 2);
    v = 0x1122334455667788ULL; memcpy(img + 0x508, &v, 8);
    v = 0x99AABBCCDDEEFF00ULL; memcpy(img + 0x510, &v, 8);
    memcpy(img + 0x900, img + 0x500, 512);
    d = 0x11223344; memcpy(img + 0x908, &d, 4);
    w = 0x5566; memcpy(img + 0x90C, &w, 2);
    w = 0x7788; memcpy(img + 0x90E, &w, 2);
    d = 0x99AABBCC; memcpy(img + 0x910, &d, 4);
    w = 0xDDEE; memcpy(img + 0x914, &w, 2);
    w = 0xFF00; memcpy(img + 0x916, &w, 2);
    __try {
        ((void (*)(unsigned char *, unsigned char *))page)(img, data);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("stub: exception %08lx\n", GetExceptionCode());
    }
    dump("fxsave", img, 32);
    dump("fxsave xmm8", img + 288, 16);
    dump("fxsave64", img + 0x200, 32);
    dump("fxsave64 xmm8", img + 0x200 + 288, 16);
    dump("fnstenv", img + 0x400, 28);
    dump("fnsave", img + 0x420, 28);
    dump("fxsave64 after fxrstor64", img + 0x700, 32);
    dump("fxsave64 after fxrstor", img + 0xB00, 32);
    dump("fxsave after fxrstor", img + 0xD00, 32);
    dump("REX.W fnstenv", img + 0xE40, 28);
    dump("REX.W fnsave", img + 0xE80, 108);
    return 0;
}
#else

#pragma pack(push, 1)
typedef struct { unsigned long long sig; unsigned short se; } X80;
#pragma pack(pop)

static unsigned char img[512 + 16];
static unsigned char *aligned(void) { return (unsigned char *)(((ULONG_PTR)img + 15) & ~(ULONG_PTR)15); }

static void dump(const char *name, const unsigned char *p, int n) {
    int i;
    printf("%s:", name);
    for (i = 0; i < n; i++) printf(" %02x", p[i]);
    printf("\n");
}

static void images(void) {
    unsigned short cw = 0x360;
    unsigned char *a = aligned();
    __asm {
        fninit
        fldcw cw
        fld1
        mov eax, a
        fnstenv [eax]
    }
    dump("fnstenv after fld1 cw 0x360", a, 28);
    {
        /* (Run 50929157449 printed 0360 here from a version that
           reloaded the control word first: not a measurement.) */
        unsigned short cw2;
        __asm fnstcw cw2
        printf("cw after fnstenv: %04x\n", cw2);
    }
    __asm {
        fninit
        fld1
        fldpi
        mov eax, a
        fnsave [eax]
    }
    dump("fnsave after fld1 fldpi", a, 48);
    __asm {
        fninit
        fld1
        fldz
        mov eax, a
        fxsave [eax]
    }
    dump("fxsave after fld1 fldz", a, 64);
    __asm fninit
}

static unsigned short sw_of(const X80 *x, const X80 *y, int op, unsigned short cw, X80 *out) {
    unsigned short sw;
    X80 r;
    __asm {
        fninit
        fldcw cw
        mov eax, x
        fld tbyte ptr [eax]
        mov eax, y
        fld tbyte ptr [eax]
        mov ecx, op
        cmp ecx, 0
        jne l1
        fdivp st(1), st
        jmp done
    l1: cmp ecx, 1
        jne l2
        fmulp st(1), st
        jmp done
    l2: faddp st(1), st
    done:
        fnstsw sw
        fstp tbyte ptr r
        fninit
    }
    *out = r;
    return sw;
}

static X80 mk(unsigned short se, unsigned long long sig) { X80 x; x.se = se; x.sig = sig; return x; }

static void masked(void) {
    struct { const char *name; X80 a, b; int op; } c[] = {
        {"1/0", {1ull << 63, 0x3FFF}, {0, 0}, 0},
        {"0/0", {0, 0}, {0, 0}, 0},
        {"max*2", {~0ull, 0x7FFE}, {1ull << 63, 0x4000}, 1},
        {"tiny/3", {1ull << 63, 0x0001}, {3ull << 62, 0x4000}, 0},
        {"denormal/1", {1ull << 40, 0}, {1ull << 63, 0x3FFF}, 0},
        {"1/3", {1ull << 63, 0x3FFF}, {3ull << 62, 0x4000}, 0},
        {"inf+-inf", {1ull << 63, 0x7FFF}, {1ull << 63, 0xFFFF}, 2},
        {"snan+1", {1ull << 63 | 1, 0x7FFF}, {1ull << 63, 0x3FFF}, 2},
        {"unnormal+1", {5, 0x3FFF}, {1ull << 63, 0x3FFF}, 2},
    };
    int i, rc;
    for (i = 0; i < sizeof c / sizeof c[0]; i++)
        for (rc = 0; rc < 4; rc++) {
            X80 r;
            unsigned short sw = sw_of(&c[i].a, &c[i].b, c[i].op, (unsigned short)(0x37F | rc << 10), &r);
            printf("masked %s rc %d: sw %04x st0 %04x:%016llx\n", c[i].name, rc, sw, r.se, r.sig);
        }
    /* precision control on 1/3 */
    for (i = 0; i < 4; i++) {
        X80 r;
        unsigned short sw = sw_of(&c[5].a, &c[5].b, 0, (unsigned short)(0x07F | i << 8), &r);
        printf("pc %d 1/3: sw %04x st0 %04x:%016llx\n", i, sw, r.se, r.sig);
    }
}

static void stack_and_constants(void) {
    unsigned short sw;
    X80 r;
    int i;
    __asm {
        fninit
        fld1
        fld1
        fld1
        fld1
        fld1
        fld1
        fld1
        fld1
        fld1
        fnstsw sw
        fstp tbyte ptr r
        fninit
    }
    printf("nine fld1: sw %04x st0 %04x:%016llx\n", sw, r.se, r.sig);
    __asm {
        fninit
        fadd st, st(1)
        fnstsw sw
        fstp tbyte ptr r
        fninit
    }
    printf("fadd empty: sw %04x st0 %04x:%016llx\n", sw, r.se, r.sig);
    for (i = 0; i < 4; i++) {
        unsigned short cw = (unsigned short)(0x37F | i << 10);
        X80 k[5];
        __asm {
            fninit
            fldcw cw
            fldpi
            fstp tbyte ptr k
            fldl2e
            fstp tbyte ptr k + 10
            fldl2t
            fstp tbyte ptr k + 20
            fldln2
            fstp tbyte ptr k + 30
            fldlg2
            fnstsw sw
            fstp tbyte ptr k + 40
        }
        printf("constants rc %d: pi %016llx l2e %016llx l2t %016llx ln2 %016llx lg2 %016llx sw %04x\n",
               i, k[0].sig, k[1].sig, k[2].sig, k[3].sig, k[4].sig, sw);
    }
    {
        X80 three = mk(0x4000, 3ull << 62), big = mk(0x3FFF + 100, 1ull << 63);
        int steps = 0;
        __asm {
            fninit
            fld tbyte ptr three
            fld tbyte ptr big
        again:
            inc steps
            fprem
            fnstsw sw
            test sw, 0x400
            jnz again
            fstp tbyte ptr r
            fninit
        }
        printf("fprem 2^100 mod 3: %d steps sw %04x st0 %04x:%016llx\n", steps, sw, r.se, r.sig);
    }
}

static void flags_and_conversions(void) {
    unsigned int ef;
    int v32;
    unsigned short sw;
    double big = 1e10, half = 2.5;
    __asm {
        fninit
        fld1
        fld1
        fadd st, st(0)
        mov eax, 0x8D5
        push eax
        popfd
        fcomi st, st(1)
        pushfd
        pop eax
        mov ef, eax
        fninit
    }
    printf("fcomi 2>1 from eflags 0x8d5: %08x\n", ef);
    __asm {
        fninit
        fld big
        fisttp v32
        fnstsw sw
        fninit
    }
    printf("fisttp m32 of 1e10: %08x sw %04x\n", v32, sw);
    __asm {
        fninit
        fld half
        fistp v32
        fnstsw sw
    }
    printf("fistp m32 of 2.5: %d sw %04x\n", v32, sw);
    {
        unsigned int mx;
        __asm {
            cvttsd2si eax, big
            mov v32, eax
            stmxcsr mx
        }
        printf("cvttsd2si 1e10: %08x mxcsr %08x\n", v32, mx);
    }
    {
        unsigned long long m = 0x0000000200000001ull;
        unsigned short s1, s2;
        __asm {
            fninit
            fld1
            fld1
            fld1
            fld1
            fld1
            cvtpi2ps xmm0, m
            fnstsw s1
            fnstenv img
            fninit
            fld1
            fld1
            fld1
            fld1
            fld1
            movq mm1, m
            fninit
            fld1
            fld1
            fld1
            fld1
            fld1
            cvtpi2ps xmm0, mm1
            fnstsw s2
            emms
            fninit
        }
        printf("cvtpi2ps: from memory sw %04x tags %02x%02x, from mm1 sw %04x\n", s1, img[9], img[8], s2);
    }
}

static void daz_and_estimates(void) {
    unsigned int den = 5, one = 0x3F800000, r1, r2, mx = 0x1FC0, mx0;
    float xs[6] = {1.0f, 3.0f, 0.7f, 1234.5f, 1e-20f, 7e30f};
    unsigned int out[2][4];
    int i;
    __asm {
        stmxcsr mx0
        ldmxcsr mx
        movss xmm0, den
        movss xmm1, one
        minss xmm0, xmm1
        movd r1, xmm0
        movss xmm0, one
        movss xmm1, den
        maxss xmm0, xmm1
        movd r2, xmm0
        ldmxcsr mx0
    }
    printf("daz: minss(den, 1) %08x maxss(1, den) %08x\n", r1, r2);
    for (i = 0; i < 6; i += 4) {
        float *p = xs + i;
        __asm {
            mov eax, p
            movups xmm1, [eax]
            rcpps xmm0, xmm1
            movups out, xmm0
            rsqrtps xmm0, xmm1
            movups out + 16, xmm0
        }
        {
            int j;
            for (j = 0; j < 4 && i + j < 6; j++)
                printf("rcp/rsqrt %08x: %08x %08x\n", *(unsigned int *)&xs[i + j], out[0][j], out[1][j]);
        }
    }
}

static void transcendental(const char *path) {
    FILE *f = fopen(path, "r");
    char line[256];
    int exact = 0, n = 0;
    if (!f) { printf("no %s\n", path); return; }
    while (fgets(line, sizeof line, f)) {
        unsigned int op, ase, bse, rse;
        unsigned long long asig, bsig, rsig;
        X80 a, b, r0, r1;
        unsigned short sw;
        unsigned char code[8];
        if (sscanf(line, " (0x%x, 0x%x, 0x%llx, 0x%x, 0x%llx, 0x%x, 0x%llx)", &op, &ase, &asig, &bse, &bsig, &rse, &rsig) != 7) continue;
        a = mk((unsigned short)ase, asig);
        b = mk((unsigned short)bse, bsig);
        code[0] = (unsigned char)op;
        __asm {
            fninit
            fld tbyte ptr b
            fld tbyte ptr a
            mov al, code
            cmp al, 0xFE
            jne n1
            fsin
            jmp d
        n1: cmp al, 0xFF
            jne n2
            fcos
            jmp d
        n2: cmp al, 0xF2
            jne n3
            fptan
            jmp d
        n3: cmp al, 0xF3
            jne n4
            fpatan
            jmp d
        n4: cmp al, 0xF1
            jne n5
            fyl2x
            jmp d
        n5: cmp al, 0xF9
            jne n6
            fyl2xp1
            jmp d
        n6: f2xm1
        d:  fnstsw sw
            fstp tbyte ptr r0
            fstp tbyte ptr r1
            fninit
        }
        if (op == 0xF2) r0 = r1;
        n++;
        exact += r0.se == rse && r0.sig == rsig;
        printf("D9 %02X %04x:%016llx %04x:%016llx: %04x:%016llx want %04x:%016llx sw %04x%s\n", op, ase, asig, bse, bsig,
               r0.se, r0.sig, rse, rsig, sw, r0.se == rse && r0.sig == rsig ? "" : " DIFF");
    }
    fclose(f);
    printf("transcendental: %d of %d correctly rounded\n", exact, n);
}

static int sse_filter(EXCEPTION_POINTERS *e, const char *what) {
    CONTEXT *c = e->ContextRecord;
    unsigned char *x = c->ExtendedRegisters;
    printf("%s: code %08x eip+%d mxcsr %08x xmm0 ", what, e->ExceptionRecord->ExceptionCode,
           (int)(c->Eip - (DWORD)(ULONG_PTR)e->ExceptionRecord->ExceptionAddress), *(unsigned int *)(x + 24));
    {
        int i;
        for (i = 15; i >= 0; i--) printf("%02x", x[160 + i]);
    }
    printf(" fsw %04x ftw %02x\n", *(unsigned short *)(x + 2), x[4]);
    return EXCEPTION_EXECUTE_HANDLER;
}

static void unmasked(void) {
    static float a1[4] = {1.0f, 0.0f, 1.0f, 1.0f}, b1[4] = {0.0f, 1.0f, 3.0f, 1.0f};
    static float a2[4] = {0.0f, 1.0f, 1.0f, 1.0f}, b2[4] = {0.0f, 3.0f, 1.0f, 1.0f};
    unsigned int mz = 0x1F80 & ~(4 << 7), mp = 0x1F80 & ~(0x20 << 7), m0 = 0x1F80;
    unsigned short cw = 0x37B, cwo = 0x377;
    X80 max = mk(0x7FFE, ~0ull), r;
    __try {
        __asm {
            movups xmm0, a1
            movups xmm1, b1
            ldmxcsr mz
            divps xmm0, xmm1
        }
        printf("divps ZE unmasked: no exception\n");
    } __except (sse_filter(GetExceptionInformation(), "divps ZE unmasked")) {}
    __asm ldmxcsr m0
    __try {
        __asm {
            movups xmm0, a2
            movups xmm1, b2
            ldmxcsr mp
            divps xmm0, xmm1
        }
        printf("divps PE unmasked, IE masked: no exception\n");
    } __except (sse_filter(GetExceptionInformation(), "divps PE unmasked, IE masked")) {}
    __asm ldmxcsr m0
    __try {
        __asm {
            fninit
            fldcw cw
            fld1
            fldz
            fdivp st(1), st
            nop
            fwait
        }
        printf("fdiv ZE unmasked: no exception\n");
    } __except (sse_filter(GetExceptionInformation(), "fdiv ZE unmasked, fwait")) {}
    __asm fninit
    __try {
        __asm {
            fninit
            fldcw cwo
            fld tbyte ptr max
            fmul st, st(0)
            fnstsw ax
            fnclex
            fstp tbyte ptr r
            fninit
            mov cwo, ax
        }
        printf("fmul OE unmasked: sw %04x st0 %04x:%016llx\n", cwo, r.se, r.sig);
    } __except (sse_filter(GetExceptionInformation(), "fmul OE unmasked")) {}
    __asm fninit
}

int main(int argc, char **argv) {
    int info[4];
    char brand[49] = {0};
    __cpuid(info, 0x80000002); memcpy(brand, info, 16);
    __cpuid(info, 0x80000003); memcpy(brand + 16, info, 16);
    __cpuid(info, 0x80000004); memcpy(brand + 32, info, 16);
    printf("cpu: %s\n", brand);
    images();
    masked();
    stack_and_constants();
    flags_and_conversions();
    daz_and_estimates();
    unmasked();
    if (argc > 1) transcendental(argv[1]);
    return 0;
}
#endif
