/* SSE3, SSSE3, SSE4.1 and SSE4.2 as the CPU runs them (#1330), for OTW's
 * x86 interpreter (crates/otw-x86emu): what QEMU, its differential
 * oracle, gets wrong or does not model. A 64-bit program (x64 tools):
 *
 *   cl /nologo /W3 sse1330.c
 *   sse1330.exe
 *
 * The instructions are bytes in an executable page, run on operands from
 * a struct (rcx). Prints:
 *
 * - `pcmp VARIANT IMM HASH`: for each of pcmpestrm, pcmpestri,
 *   pcmpistrm, pcmpistri (and the first two with REX.W) and each imm8,
 *   an FNV-1a hash of RCX, XMM0 and the six arithmetic flags after
 *   CASES cases from a xorshift64 generator (the replaying test makes
 *   the same ones): strings of a small alphabet, bytes or words, lengths
 *   in RAX/RDX small, large or i32/i64::MIN;
 * - `pcmp.case ...`: the first cases of a few modes in full;
 * - `align NAME BYTES CODE`: the exception (0 for none) of a form whose
 *   memory operand ([r8]) is at a 16-byte boundary + 1;
 * - `mmx NAME sw=.. tw=..`: the status and tag words (fnstenv) after
 *   two `fld1` and an MMX or SSSE3 form on MMX registers;
 * - `fp NAME BYTES a=.. b=.. mxcsr=.. -> XMM0 mxcsr=..`: rounds, dot
 *   products and horizontal sums at their edges (DAZ, denormal
 *   products, two NaNs) on XMM0 and XMM1 as dwords.
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <intrin.h>

typedef unsigned long long u64;
typedef unsigned char u8;

#define CASES 24

/* The operands: xmm0 at 0, xmm1 at 16, rax at 32, rdx at 40; after:
 * rcx at 48, xmm0 at 56, rflags at 72, mxcsr in at 80, out at 84. */
struct ops {
    u8 a[16], b[16];
    u64 rax, rdx, rcx;
    u8 x0[16];
    u64 flags;
    unsigned mxcsr_in, mxcsr_out;
};

static u8 *page;

/* The stub around `insn` (len bytes, operands xmm0, xmm1). */
static void (*build(const u8 *insn, int len))(struct ops *) {
    static const u8 head[] = {
        0x53,                         /* push rbx */
        0x49, 0x89, 0xC8,             /* mov r8, rcx */
        0x41, 0x0F, 0xAE, 0x50, 0x50, /* ldmxcsr [r8+80] */
        0xF3, 0x41, 0x0F, 0x6F, 0x00, /* movdqu xmm0, [r8] */
        0xF3, 0x41, 0x0F, 0x6F, 0x48, 0x10, /* movdqu xmm1, [r8+16] */
        0x49, 0x8B, 0x40, 0x20,       /* mov rax, [r8+32] */
        0x49, 0x8B, 0x50, 0x28,       /* mov rdx, [r8+40] */
        0x48, 0xC7, 0xC1, 0xFF, 0xFF, 0xFF, 0xFF, /* mov rcx, -1 */
    };
    static const u8 tail[] = {
        0x9C,                         /* pushfq */
        0x5B,                         /* pop rbx */
        0x49, 0x89, 0x48, 0x30,       /* mov [r8+48], rcx */
        0xF3, 0x41, 0x0F, 0x7F, 0x40, 0x38, /* movdqu [r8+56], xmm0 */
        0x49, 0x89, 0x58, 0x48,       /* mov [r8+72], rbx */
        0x41, 0x0F, 0xAE, 0x58, 0x54, /* stmxcsr [r8+84] */
        0x5B,                         /* pop rbx */
        0xC3,                         /* ret */
    };
    u8 *p = page;
    memcpy(p, head, sizeof head);
    p += sizeof head;
    memcpy(p, insn, len);
    p += len;
    memcpy(p, tail, sizeof tail);
    FlushInstructionCache(GetCurrentProcess(), page, 4096);
    return (void (*)(struct ops *))page;
}

static u64 rng;
static u64 next(void) {
    rng ^= rng << 13;
    rng ^= rng >> 7;
    rng ^= rng << 17;
    return rng;
}

static void string(u8 *v) {
    static const u8 bytes[8] = {0x61, 0x62, 0x63, 0x61, 0x62, 0x80, 0xFF, 0x00};
    static const unsigned short words[8] = {0x61, 0x62, 0x0161, 0x8000, 0x7FFF, 0xFFFF, 0x6100, 0};
    int i;
    switch (next() % 8) {
    case 0:
        for (i = 0; i < 16; i++) v[i] = (u8)next();
        break;
    case 1: case 2: case 3:
        for (i = 0; i < 8; i++) {
            unsigned short w = words[next() % 8];
            v[2 * i] = (u8)w;
            v[2 * i + 1] = (u8)(w >> 8);
        }
        break;
    default:
        for (i = 0; i < 16; i++) v[i] = bytes[next() % 8];
    }
}

static u64 length(void) {
    static const u64 edges[5] = {0x80000000ull, 0x8000000000000000ull, 0xFFFFFFFF00000005ull, 16, 17};
    switch (next() % 4) {
    case 0: case 1: return (u64)((long long)(next() % 41) - 20);
    case 2: return next();
    default: return edges[next() % 5];
    }
}

static u64 fnv(u64 h, const void *p, int n) {
    const u8 *b = p;
    int i;
    for (i = 0; i < n; i++) {
        h ^= b[i];
        h *= 0x100000001B3ull;
    }
    return h;
}

static void pcmp(void) {
    /* op, REX.W */
    static const struct { const char *name; u8 op, w; } variants[] = {
        {"pcmpestrm", 0x60, 0}, {"pcmpestri", 0x61, 0}, {"pcmpistrm", 0x62, 0},
        {"pcmpistri", 0x63, 0}, {"pcmpestrm.w", 0x60, 1}, {"pcmpestri.w", 0x61, 1},
    };
    int v, imm, c;
    for (v = 0; v < 6; v++) {
        for (imm = 0; imm < 256; imm++) {
            u8 insn[8];
            int n = 0;
            u64 h = 0xCBF29CE484222325ull;
            void (*f)(struct ops *);
            insn[n++] = 0x66;
            if (variants[v].w) insn[n++] = 0x48;
            insn[n++] = 0x0F;
            insn[n++] = 0x3A;
            insn[n++] = variants[v].op;
            insn[n++] = 0xC1;
            insn[n++] = (u8)imm;
            f = build(insn, n);
            rng = 0x13300000ull + (u64)v * 256 + imm;
            for (c = 0; c < CASES; c++) {
                struct ops o;
                unsigned fl;
                memset(&o, 0, sizeof o);
                string(o.a);
                string(o.b);
                o.rax = length();
                o.rdx = length();
                o.mxcsr_in = 0x1F80;
                f(&o);
                fl = (unsigned)o.flags & 0x8D5;
                h = fnv(h, &o.rcx, 8);
                h = fnv(h, o.x0, 16);
                h = fnv(h, &fl, 4);
                if (c < 2 && (imm == 0x0C || imm == 0x4C || imm == 0x3A || imm == 0x0D)) {
                    int i;
                    printf("pcmp.case %s %02x %d a=", variants[v].name, imm, c);
                    for (i = 0; i < 16; i++) printf("%02x", o.a[i]);
                    printf(" b=");
                    for (i = 0; i < 16; i++) printf("%02x", o.b[i]);
                    printf(" rax=%016llx rdx=%016llx rcx=%016llx flags=%03x x0=", o.rax, o.rdx, o.rcx, fl);
                    for (i = 0; i < 16; i++) printf("%02x", o.x0[i]);
                    printf("\n");
                }
            }
            printf("pcmp %s %02x %016llx\n", variants[v].name, imm, h);
        }
    }
}

/* A form with its memory operand at [r8] = a 16-byte boundary + 1. */
static void misaligned(const char *name, const u8 *insn, int len) {
    static const u8 head[] = {0x49, 0x89, 0xC8}; /* mov r8, rcx */
    static __declspec(align(16)) u8 data[64];
    u8 *p = page;
    DWORD code = 0;
    memcpy(p, head, 3);
    memcpy(p + 3, insn, len);
    p[3 + len] = 0xC3;
    FlushInstructionCache(GetCurrentProcess(), page, 4096);
    memset(data, 0x41, sizeof data);
    __try {
        ((void (*)(void *))page)(data + 1);
    } __except (code = GetExceptionCode(), EXCEPTION_EXECUTE_HANDLER) {
    }
    {
        int i;
        printf("align %s ", name);
        for (i = 0; i < len; i++) printf("%02x", insn[i]);
        printf(" %08lx\n", code);
    }
}

static void misaligneds(void) {
    /* Each with ModRM 00 000 000 + REX.B: [r8]. */
#define A(name, ...) do { static const u8 b[] = {__VA_ARGS__}; misaligned(name, b, sizeof b); } while (0)
    A("haddps", 0xF2, 0x41, 0x0F, 0x7C, 0x00);
    A("addsubpd", 0x66, 0x41, 0x0F, 0xD0, 0x00);
    A("movsldup", 0xF3, 0x41, 0x0F, 0x12, 0x00);
    A("movddup", 0xF2, 0x41, 0x0F, 0x12, 0x00);
    A("lddqu", 0xF2, 0x41, 0x0F, 0xF0, 0x00);
    A("pshufb", 0x66, 0x41, 0x0F, 0x38, 0x00, 0x00);
    A("pshufb.mm", 0x41, 0x0F, 0x38, 0x00, 0x00);
    A("palignr", 0x66, 0x41, 0x0F, 0x3A, 0x0F, 0x00, 0x03);
    A("pabsd", 0x66, 0x41, 0x0F, 0x38, 0x1E, 0x00);
    A("pblendvb", 0x66, 0x41, 0x0F, 0x38, 0x10, 0x00);
    A("ptest", 0x66, 0x41, 0x0F, 0x38, 0x17, 0x00);
    A("pmovsxbw", 0x66, 0x41, 0x0F, 0x38, 0x20, 0x00);
    A("pmovzxbq", 0x66, 0x41, 0x0F, 0x38, 0x32, 0x00);
    A("pmuldq", 0x66, 0x41, 0x0F, 0x38, 0x28, 0x00);
    A("movntdqa", 0x66, 0x41, 0x0F, 0x38, 0x2A, 0x00);
    A("packusdw", 0x66, 0x41, 0x0F, 0x38, 0x2B, 0x00);
    A("pcmpgtq", 0x66, 0x41, 0x0F, 0x38, 0x37, 0x00);
    A("phminposuw", 0x66, 0x41, 0x0F, 0x38, 0x41, 0x00);
    A("roundps", 0x66, 0x41, 0x0F, 0x3A, 0x08, 0x00, 0x00);
    A("roundss", 0x66, 0x41, 0x0F, 0x3A, 0x0A, 0x00, 0x00);
    A("blendps", 0x66, 0x41, 0x0F, 0x3A, 0x0C, 0x00, 0x05);
    A("insertps", 0x66, 0x41, 0x0F, 0x3A, 0x21, 0x00, 0x10);
    A("dpps", 0x66, 0x41, 0x0F, 0x3A, 0x40, 0x00, 0xFF);
    A("mpsadbw", 0x66, 0x41, 0x0F, 0x3A, 0x42, 0x00, 0x00);
    A("pcmpestri", 0x66, 0x41, 0x0F, 0x3A, 0x61, 0x00, 0x00);
    A("pcmpistrm", 0x66, 0x41, 0x0F, 0x3A, 0x62, 0x00, 0x00);
    A("pcmpistri", 0x66, 0x41, 0x0F, 0x3A, 0x63, 0x00, 0x00);
    A("crc32", 0xF2, 0x41, 0x0F, 0x38, 0xF1, 0x00);
#undef A
}

/* `op xmm0, xmm1` on a and b (dwords) under mxcsr: XMM0 and MXCSR. */
static void fp(const char *name, const u8 *insn, int len, const unsigned a[4], const unsigned b[4], unsigned mxcsr) {
    struct ops o;
    void (*f)(struct ops *) = build(insn, len);
    int i;
    memset(&o, 0, sizeof o);
    memcpy(o.a, a, 16);
    memcpy(o.b, b, 16);
    o.mxcsr_in = mxcsr;
    f(&o);
    printf("fp %s ", name);
    for (i = 0; i < len; i++) printf("%02x", insn[i]);
    printf(" a=%08x,%08x,%08x,%08x b=%08x,%08x,%08x,%08x mxcsr=%04x ->", a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3], mxcsr);
    for (i = 0; i < 4; i++) printf(" %08x", ((unsigned *)o.x0)[i]);
    printf(" mxcsr=%04x\n", o.mxcsr_out);
}

static void fps(void) {
#define F(name, a0, a1, a2, a3, b0, b1, b2, b3, m, ...) do { \
        static const u8 code[] = {__VA_ARGS__}; \
        static const unsigned a[4] = {a0, a1, a2, a3}, b[4] = {b0, b1, b2, b3}; \
        fp(name, code, sizeof code, a, b, m); } while (0)
    /* roundss/roundps on a denormal (1): up, with and without DAZ; an
     * SNaN, a QNaN; the inexact with PE masked and not suppressed. */
    F("roundss.up.denormal", 0, 0, 0, 0, 1, 0, 0, 0, 0x1F80, 0x66, 0x0F, 0x3A, 0x0A, 0xC1, 0x02);
    F("roundss.up.denormal.daz", 0, 0, 0, 0, 1, 0, 0, 0, 0x1FC0, 0x66, 0x0F, 0x3A, 0x0A, 0xC1, 0x02);
    F("roundss.snan", 0, 0, 0, 0, 0x7F800001, 0, 0, 0, 0x1F80, 0x66, 0x0F, 0x3A, 0x0A, 0xC1, 0x00);
    F("roundss.qnan", 0, 0, 0, 0, 0xFFC00005, 0, 0, 0, 0x1F80, 0x66, 0x0F, 0x3A, 0x0A, 0xC1, 0x00);
    F("roundps.half", 0, 0, 0, 0, 0x40200000, 0xC0200000, 0x3F000000, 0xBF000000, 0x1F80, 0x66, 0x0F, 0x3A, 0x08, 0xC1, 0x00);
    F("roundps.half.mxcsr.down", 0, 0, 0, 0, 0x40200000, 0xC0200000, 0x3F000000, 0xBF000000, 0x3F80, 0x66, 0x0F, 0x3A, 0x08, 0xC1, 0x04);
    F("roundps.half.nope", 0, 0, 0, 0, 0x40200000, 0xC0200000, 0x3F000000, 0xBF000000, 0x1F80, 0x66, 0x0F, 0x3A, 0x08, 0xC1, 0x08);
    /* dpps: denormal products (1e-20 * 1e-20), with FTZ, with DAZ; two
     * NaN products; an infinity minus an infinity. */
    F("dpps.tiny", 0x1E3CE508, 0x1E3CE508, 0, 0, 0x1E3CE508, 0x1E3CE508, 0, 0, 0x1F80, 0x66, 0x0F, 0x3A, 0x40, 0xC1, 0xFF);
    F("dpps.tiny.ftz", 0x1E3CE508, 0x1E3CE508, 0, 0, 0x1E3CE508, 0x1E3CE508, 0, 0, 0x9F80, 0x66, 0x0F, 0x3A, 0x40, 0xC1, 0xFF);
    F("dpps.denormal.daz", 1, 0x3F800000, 0, 0, 0x3F800000, 0x3F800000, 0, 0, 0x1FC0, 0x66, 0x0F, 0x3A, 0x40, 0xC1, 0xFF);
    F("dpps.denormal", 1, 0x3F800000, 0, 0, 0x3F800000, 0x3F800000, 0, 0, 0x1F80, 0x66, 0x0F, 0x3A, 0x40, 0xC1, 0xFF);
    F("dpps.nans", 0x7FC00001, 0x3F800000, 0x7FC00002, 0, 0x3F800000, 0x7FC00003, 0x3F800000, 0, 0x1F80, 0x66, 0x0F, 0x3A, 0x40, 0xC1, 0xFF);
    F("dpps.nans2", 0x3F800000, 0x7FC00001, 0, 0x7FC00002, 0x3F800000, 0x3F800000, 0, 0x3F800000, 0x1F80, 0x66, 0x0F, 0x3A, 0x40, 0xC1, 0xFF);
    F("dpps.infs", 0x7F800000, 0xFF800000, 0, 0, 0x3F800000, 0x3F800000, 0, 0, 0x1F80, 0x66, 0x0F, 0x3A, 0x40, 0xC1, 0xF3);
    F("dpps.masked.nan", 0x7FC00001, 0x3F800000, 0, 0, 0x3F800000, 0x3F800000, 0, 0, 0x1F80, 0x66, 0x0F, 0x3A, 0x40, 0xC1, 0xE1);
    /* haddps/hsubps/addsubps: two NaNs in one sum (which wins), an SNaN. */
    F("haddps.nans", 0x7FC00001, 0x7FC00002, 0xFFC00003, 0x7F800004, 0x7FC00005, 0x3F800000, 0, 0, 0x1F80, 0xF2, 0x0F, 0x7C, 0xC1);
    F("hsubps.nans", 0x7FC00001, 0x7FC00002, 0xFFC00003, 0x7F800004, 0x7FC00005, 0x3F800000, 0, 0, 0x1F80, 0xF2, 0x0F, 0x7D, 0xC1);
    F("addsubps.nans", 0x7FC00001, 0x7FC00002, 0, 0, 0x7FC00005, 0x7FC00006, 0, 0, 0x1F80, 0xF2, 0x0F, 0xD0, 0xC1);
    F("haddps.daz", 1, 1, 0x3F800000, 0x80000001, 0, 0, 0, 0, 0x1FC0, 0xF2, 0x0F, 0x7C, 0xC1);
    F("haddps.denormal", 1, 1, 0x3F800000, 0x80000001, 0, 0, 0, 0, 0x1F80, 0xF2, 0x0F, 0x7C, 0xC1);
#undef F
}

/* fninit, fld1 twice (TOP 6), the MMX form, fnstenv [r8]: whether it
 * entered MMX mode (TOP 0, every tag valid). */
static void mmx(const char *name, const u8 *insn, int len) {
    static const u8 head[] = {0x49, 0x89, 0xC8, 0xDB, 0xE3, 0xD9, 0xE8, 0xD9, 0xE8};
    static const u8 tail[] = {0x41, 0xD9, 0x30, 0xDB, 0xE3, 0xC3}; /* fnstenv [r8]; fninit; ret */
    unsigned env[7];
    u8 *p = page;
    memcpy(p, head, sizeof head);
    p += sizeof head;
    memcpy(p, insn, len);
    p += len;
    memcpy(p, tail, sizeof tail);
    FlushInstructionCache(GetCurrentProcess(), page, 4096);
    ((void (*)(void *))page)(env);
    printf("mmx %s sw=%04x tw=%04x\n", name, env[1] & 0xFFFF, env[2] & 0xFFFF);
}

static void mmxs(void) {
#define M(name, ...) do { static const u8 b[] = {__VA_ARGS__}; mmx(name, b, sizeof b); } while (0)
    M("nop", 0x90);
    M("paddb", 0x0F, 0xFC, 0xC1);
    M("pshufb", 0x0F, 0x38, 0x00, 0xC1);
    M("phaddw", 0x0F, 0x38, 0x01, 0xC1);
    M("pabsb", 0x0F, 0x38, 0x1C, 0xC1);
    M("palignr", 0x0F, 0x3A, 0x0F, 0xC1, 0x03);
#undef M
}

int main(void) {
    int cpu[4];
    char brand[49] = {0};
    page = VirtualAlloc(NULL, 4096, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    __cpuid(cpu, 0x80000002);
    memcpy(brand, cpu, 16);
    __cpuid(cpu, 0x80000003);
    memcpy(brand + 16, cpu, 16);
    __cpuid(cpu, 0x80000004);
    memcpy(brand + 32, cpu, 16);
    printf("cpu %s\n", brand);
    misaligneds();
    mmxs();
    fps();
    pcmp();
    return 0;
}
