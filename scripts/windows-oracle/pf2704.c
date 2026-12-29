/* Which processor features Windows tells an x86 and an x64 program of,
 * beside the CPUID bits and the XCR0 the same program reads (#2704).
 *
 * Prints, as KEY=VALUE lines:
 * - `cpuid(LEAF.SUB)`: EAX EBX ECX EDX of leaves 0, 1, 7.0, 7.1, 0xD.0,
 *   0xD.1, 0x80000000, 0x80000001, 0x80000007, 0x80000008;
 * - `xcr0`: XGETBV(0) where CPUID says OSXSAVE;
 * - `features`: the numbers 0 to 127 IsProcessorFeaturePresent answers
 *   with not 0, and the value where it is not 1;
 * - `kuser`: the numbers whose byte in KUSER_SHARED_DATA is not 0;
 * - `xstate`: GetEnabledXStateFeatures;
 * - `rdfsbase`: whether the instruction runs (x64), or its exception.
 *
 *   cl /nologo /W3 /MT pf2704.c
 */
#include <windows.h>
#include <stdio.h>
#include <intrin.h>
#include <immintrin.h>

static void leaf(unsigned l, unsigned s)
{
    int r[4];
    __cpuidex(r, l, s);
    printf("cpuid(0x%08x.%u)=%08x %08x %08x %08x\n", l, s, r[0], r[1], r[2], r[3]);
}

int main(void)
{
    static const unsigned leaves[][2] = {{0, 0}, {1, 0}, {7, 0}, {7, 1}, {0xD, 0}, {0xD, 1},
                                         {0x80000000, 0}, {0x80000001, 0}, {0x80000007, 0}, {0x80000008, 0}};
    const volatile BYTE *ku = (const volatile BYTE *)0x7FFE0000;
    typedef DWORD64(WINAPI * Enabled_t)(void);
    Enabled_t enabled = (Enabled_t)GetProcAddress(GetModuleHandleA("kernel32.dll"), "GetEnabledXStateFeatures");
    unsigned i;
    int r[4];

    printf("width=%u\n", (unsigned)sizeof(void *) * 8);
    for (i = 0; i < sizeof leaves / sizeof leaves[0]; i++)
        leaf(leaves[i][0], leaves[i][1]);
    __cpuid(r, 1);
    if (r[2] & (1 << 27))
        printf("xcr0=0x%016llx\n", (unsigned long long)_xgetbv(0));
    else
        printf("xcr0=none\n");
    printf("features=");
    for (i = 0; i < 128; i++) {
        BOOL told = IsProcessorFeaturePresent(i);
        if (told == 1)
            printf("%u,", i);
        else if (told)
            printf("%u:%d,", i, told);
    }
    printf("\nkuser=");
    for (i = 0; i < 64; i++)
        if (ku[0x274 + i])
            printf("%u,", i);
    printf("\n");
    if (enabled)
        printf("xstate=0x%016llx\n", (unsigned long long)enabled());
#ifdef _WIN64
    __try {
        volatile unsigned long long base = _readfsbase_u64();
        (void)base;
        printf("rdfsbase=runs\n");
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("rdfsbase=0x%08lx\n", GetExceptionCode());
    }
#endif
    return 0;
}
