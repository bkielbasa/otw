/*
 * muldiv2889: what KERNEL32's and KERNELBASE's MulDiv return at 32-bit
 * signed bounds, INT_MIN, half-way fractions, negative divisors and
 * zero divisors, and whether GetLastError changes (#2889).
 *
 *   cl /nologo /W3 /MT muldiv2889.c kernel32.lib
 */
#include <windows.h>
#include <limits.h>
#include <stdio.h>

typedef int (WINAPI *muldiv_fn)(int, int, int);
#ifdef _M_X64
typedef UINT64 (*muldiv_wide_fn)(UINT64, UINT64, UINT64);
#endif

static volatile muldiv_fn p_k32;
static volatile muldiv_fn p_kbase;
#ifdef _M_X64
static volatile muldiv_wide_fn p_wide;
#endif

static int total_cases;
static int err_changed;
static int kbase_diff;
static int high_bits_diff;

static void check(int a, int b, int c)
{
    int r1, r2, rb;
    DWORD e1, e2, eb;

    total_cases++;

    SetLastError(0x13579BDFu);
    r1 = p_k32(a, b, c);
    e1 = GetLastError();

    SetLastError(0);
    r2 = p_k32(a, b, c);
    e2 = GetLastError();

    if (e1 != 0x13579BDFu || e2 != 0 || r1 != r2) {
        err_changed++;
        printf("# err %d %d %d -> %d/%d err=%08lx/%08lx\n",
               a, b, c, r1, r2, (unsigned long)e1, (unsigned long)e2);
    }

    if (p_kbase) {
        SetLastError(0x13579BDFu);
        rb = p_kbase(a, b, c);
        eb = GetLastError();
        if (rb != r1 || eb != 0x13579BDFu) {
            kbase_diff++;
            printf("# kbase %d %d %d -> %d (k32 %d) err=%08lx\n",
                   a, b, c, rb, r1, (unsigned long)eb);
        }
    }

#ifdef _M_X64
    if (p_wide) {
        UINT64 wa = 0xAAAA555500000000ULL | (UINT32)a;
        UINT64 wb = 0xBBBB666600000000ULL | (UINT32)b;
        UINT64 wc = 0xCCCC777700000000ULL | (UINT32)c;
        UINT64 wr = p_wide(wa, wb, wc);
        if ((int)(UINT32)wr != r1) {
            high_bits_diff++;
            printf("# high %d %d %d -> %016llx (k32 %d)\n",
                   a, b, c, (unsigned long long)wr, r1);
        }
    }
#endif

    printf("%d %d %d -> %d\n", a, b, c, r1);
}

static void signs(int a, int b, int c)
{
    int sa, sb, sc;
    for (sa = 1; sa >= -1; sa -= 2)
        for (sb = 1; sb >= -1; sb -= 2)
            for (sc = 1; sc >= -1; sc -= 2)
                check(sa * a, sb * b, sc * c);
}

int main(void)
{
    static const int triples[][3] = {
        /* Exact quotients and halves/thirds/quarters/fifths/tenths. */
        { 1, 1, 1 },
        { 6, 7, 2 },
        { 96, 120, 96 },
        { 1, 1, 2 },
        { 7, 1, 2 },
        { 1, 1, 4 },
        { 2, 1, 4 },
        { 3, 1, 4 },
        { 5, 1, 4 },
        { 6, 1, 4 },
        { 7, 1, 4 },
        { 1, 1, 3 },
        { 2, 1, 3 },
        { 4, 1, 3 },
        { 5, 1, 3 },
        { 5, 3, 10 },
        { 5, 7, 10 },
        { 1, 7, 10 },
        { 2, 123, 10 },
        { 13, 96, 72 },
        { 10, 120, 72 },
        { 1000, 1000, 3 },

        /* 64-bit products carrying across 2^32 that fit after division. */
        { 65535, 65537, 4 },
        { 14329, 599479, 8 },
        { INT_MAX, INT_MAX, INT_MAX },
        { INT_MAX, 100, 100 },

        /* Around 0x7FFFFFFF (2147483647) and 0x80000000 (2147483648). */
        { 1, INT_MAX, 1 },
        { 29, 296204641, 4 },        /* 0x7FFFFFFF + 1/4 */
        { 862, 7473841, 3 },         /* 0x7FFFFFFF + 1/3 */
        { 41483, 258839, 5 },        /* 0x7FFFFFFF + 2/5 */
        { 65535, 65537, 2 },         /* 0x7FFFFFFF + 1/2 */
        { 958, 11208161, 5 },        /* 0x7FFFFFFF + 3/5 */
        { 101, 63786643, 3 },        /* 0x7FFFFFFF + 2/3 */
        { 14329, 599479, 4 },        /* 0x7FFFFFFF + 3/4 */
        { 32768, 65536, 1 },         /* 0x80000000 */
        { 1073741824, 2, 1 },        /* 0x80000000 */
        { 1073741824, 4, 2 },        /* 0x80000000 */
        { INT_MAX, INT_MAX, INT_MAX - 1 }, /* 0x80000000 + 1/(2^31 - 2) */
        { 62571, 137283, 4 },        /* 0x80000000 + 1/4 */
        { 35, 184070027, 3 },        /* 0x80000000 + 1/3 */
        { 6, 1789569707, 5 },        /* 0x80000000 + 2/5 */
        { 641, 6700417, 2 },         /* 0x80000000 + 1/2 */
        { 6751, 1590493, 5 },        /* 0x80000000 + 3/5 */
        { 69817, 123035, 4 },        /* 0x80000000 + 3/4 */
        { 14329, 599479, 2 },        /* 0xFFFFFFFF + 1/2 */
        { INT_MAX, 2, 1 },           /* 0xFFFFFFFE */
        { 65536, 65536, 1 },         /* 0x100000000 */
        { INT_MAX, INT_MAX, 1 },
        { INT_MAX, INT_MAX, 2 },
    };
    static const int direct[][3] = {
        /* Zero numerator, multiplier or divisor. */
        { 0, 0, 1 },
        { 0, 0, -1 },
        { 0, 0, INT_MAX },
        { 0, 0, INT_MIN },
        { 0, 1, 1 },
        { 0, -1, 1 },
        { 0, 1, -1 },
        { 0, -1, -1 },
        { 0, INT_MAX, 1 },
        { 0, INT_MIN, 1 },
        { 0, INT_MIN, -1 },
        { 0, INT_MIN, INT_MIN },
        { 0, INT_MAX, INT_MIN },
        { 1, 0, 1 },
        { -1, 0, 1 },
        { 1, 0, -1 },
        { INT_MAX, 0, 1 },
        { INT_MIN, 0, 1 },
        { INT_MIN, 0, -1 },
        { INT_MIN, 0, INT_MIN },
        { 0, 0, 0 },
        { 1, 0, 0 },
        { 0, 1, 0 },
        { 1, 1, 0 },
        { -1, 1, 0 },
        { 1, -1, 0 },
        { -1, -1, 0 },
        { 5, 3, 0 },
        { INT_MAX, 1, 0 },
        { INT_MAX, INT_MAX, 0 },
        { INT_MIN, 1, 0 },
        { INT_MIN, -1, 0 },
        { INT_MIN, INT_MIN, 0 },

        /* INT_MIN as a or b. */
        { INT_MIN, 1, 1 },
        { 1, INT_MIN, 1 },
        { INT_MIN, -1, -1 },
        { -1, INT_MIN, -1 },
        { INT_MIN, 2, 2 },
        { 2, INT_MIN, 2 },
        { INT_MIN, -2, -2 },
        { INT_MIN, INT_MAX, INT_MAX },
        { INT_MAX, INT_MIN, INT_MAX },
        { INT_MIN, -INT_MAX, -INT_MAX },
        { INT_MIN, 1, -1 },
        { INT_MIN, -1, 1 },
        { -1, INT_MIN, 1 },
        { 1, INT_MIN, -1 },
        { INT_MIN, 2, -2 },
        { INT_MIN, -2, 2 },
        { INT_MIN, 1, 2 },
        { 1, INT_MIN, 2 },
        { INT_MIN, 1, -2 },
        { INT_MIN, -1, 2 },
        { INT_MIN, -1, -2 },
        { INT_MIN, 1, 3 },
        { INT_MIN, 2, 3 },
        { INT_MIN, -1, 3 },
        { INT_MIN, 1, -3 },
        { INT_MIN, -1, -3 },
        { INT_MIN, 3, 4 },
        { INT_MIN, -3, 4 },
        { INT_MIN, 3, -4 },
        { INT_MIN, -3, -4 },
        { INT_MIN, INT_MAX - 1, INT_MAX },
        { INT_MIN, -(INT_MAX - 1), INT_MAX },
        { INT_MIN, 1073741824, INT_MAX },
        { INT_MIN, -1073741824, INT_MAX },
        { INT_MIN, INT_MAX, 1073741824 },
        { INT_MIN, INT_MAX, -1073741824 },
        { INT_MIN, INT_MAX, 1 },
        { INT_MIN, INT_MAX, -1 },

        /* INT_MIN * INT_MIN (2^62). */
        { INT_MIN, INT_MIN, 1 },
        { INT_MIN, INT_MIN, -1 },
        { INT_MIN, INT_MIN, 2 },
        { INT_MIN, INT_MIN, -2 },
        { INT_MIN, INT_MIN, 1073741824 },
        { INT_MIN, INT_MIN, -1073741824 },
        { INT_MIN, INT_MIN, INT_MAX },
        { INT_MIN, INT_MIN, -INT_MAX },
        { INT_MIN, INT_MIN, INT_MIN },

        /* INT_MIN as divisor c. */
        { 1, 1, INT_MIN },
        { -1, 1, INT_MIN },
        { 1, -1, INT_MIN },
        { -1, -1, INT_MIN },
        { 1073741823, 1, INT_MIN },
        { -1073741823, 1, INT_MIN },
        { 1073741824, 1, INT_MIN },
        { -1073741824, 1, INT_MIN },
        { 1073741825, 1, INT_MIN },
        { -1073741825, 1, INT_MIN },
        { 1073741824, 3, INT_MIN },
        { -1073741824, 3, INT_MIN },
        { 1073741824, 5, INT_MIN },
        { -1073741824, 5, INT_MIN },
        { INT_MAX, 1, INT_MIN },
        { -INT_MAX, 1, INT_MIN },
        { INT_MAX, 2, INT_MIN },
        { -INT_MAX, 2, INT_MIN },
        { INT_MAX, INT_MAX, INT_MIN },
        { -INT_MAX, INT_MAX, INT_MIN },
        { INT_MIN, 1, INT_MIN },
        { 1, INT_MIN, INT_MIN },
        { INT_MIN, -1, INT_MIN },
        { -1, INT_MIN, INT_MIN },
        { INT_MIN, 2, INT_MIN },
        { INT_MIN, -2, INT_MIN },
        { INT_MIN, INT_MAX, INT_MIN },
        { INT_MIN, -INT_MAX, INT_MIN },
    };
    HMODULE kbase;
    int i;

    p_k32 = MulDiv;
    kbase = GetModuleHandleA("kernelbase.dll");
    if (!kbase)
        kbase = LoadLibraryA("kernelbase.dll");
    p_kbase = kbase ? (muldiv_fn)GetProcAddress(kbase, "MulDiv") : NULL;
#ifdef _M_X64
    p_wide = (muldiv_wide_fn)GetProcAddress(GetModuleHandleA("kernel32.dll"), "MulDiv");
#endif

    for (i = 0; i < (int)(sizeof triples / sizeof triples[0]); i++)
        signs(triples[i][0], triples[i][1], triples[i][2]);
    for (i = 0; i < (int)(sizeof direct / sizeof direct[0]); i++)
        check(direct[i][0], direct[i][1], direct[i][2]);

    printf("summary cases=%d kbase=%d err_changed=%d kbase_diff=%d high_bits_diff=%d\n",
           total_cases, p_kbase != NULL, err_changed, kbase_diff, high_bits_diff);
    return 0;
}
