/* The x87 and SSE as the CPU runs them (#1321), for OTW's x86
 * interpreter (crates/otw-x86emu): what QEMU, its differential oracle,
 * does not model. A 32-bit program (MSVC inline assembly):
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
