/* How x64 Windows' processor feature bits follow CPUID (#1361).
 *
 * Prints, as KEY=VALUE lines: SystemProcessorInformation's ProcessorFeatureBits
 * (class 1) and SystemProcessorFeaturesInformation's 64-bit ones (class 154),
 * beside the CPUID leaves that could explain them (0, 1, 6, 7.0, 7.1, 0xD.0,
 * 0xD.1, 0x14, 0x80000001, 0x80000007, 0x80000008, 0x8000001F, 0x80000021,
 * the hypervisor's 0x40000000-3), XCR0, KUSER_SHARED_DATA's ProcessorFeatures
 * and enabled XSTATE features, IsProcessorFeaturePresent 0-95 and every value
 * of the CentralProcessor\0 key (FeatureSet, the microcode update values).
 *
 *   cl /nologo /W3 /MT cpu1361.c advapi32.lib
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <intrin.h>
#include <immintrin.h>

typedef LONG(NTAPI *NtQSI_t)(ULONG, PVOID, ULONG, PULONG);

static void leaf(unsigned l, unsigned s)
{
    int r[4];
    __cpuidex(r, l, s);
    printf("cpuid(0x%08x.%u)=%08x %08x %08x %08x\n", l, s, r[0], r[1], r[2], r[3]);
}

static void registry(void)
{
    HKEY k;
    DWORD i;
    LONG r = RegOpenKeyExA(HKEY_LOCAL_MACHINE, "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0", 0,
                           KEY_READ, &k);
    if (r) {
        printf("reg=<open err=%ld>\n", r);
        return;
    }
    for (i = 0;; i++) {
        char name[256];
        BYTE data[1024];
        DWORD nl = sizeof name, dl = sizeof data, type = 0, j;
        r = RegEnumValueA(k, i, name, &nl, NULL, &type, data, &dl);
        if (r)
            break;
        if (type == REG_SZ || type == REG_EXPAND_SZ)
            printf("reg.%s=REG_SZ:%s\n", name, (char *)data);
        else if (type == REG_DWORD)
            printf("reg.%s=REG_DWORD:0x%08lx\n", name, *(DWORD *)data);
        else if (type == REG_QWORD)
            printf("reg.%s=REG_QWORD:0x%016llx\n", name, *(unsigned long long *)data);
        else {
            printf("reg.%s=type%lu:", name, type);
            for (j = 0; j < dl && j < 96; j++)
                printf("%02x", data[j]);
            printf("\n");
        }
    }
    RegCloseKey(k);
}

int main(void)
{
    HMODULE nt = GetModuleHandleA("ntdll.dll");
    NtQSI_t q = (NtQSI_t)GetProcAddress(nt, "NtQuerySystemInformation");
    const volatile BYTE *ku = (const volatile BYTE *)0x7FFE0000;
    unsigned char buf[64];
    ULONG len = 0, i;
    LONG st;
    int r[4];
    char vendor[13], brand[49];
    static const unsigned basic[][2] = {{0, 0}, {1, 0}, {6, 0}, {7, 0}, {7, 1}, {0xD, 0}, {0xD, 1}, {0x14, 0},
                                        {0x80000000, 0}, {0x80000001, 0}, {0x80000007, 0}, {0x80000008, 0},
                                        {0x8000001F, 0}, {0x80000021, 0}, {0x40000000, 0}, {0x40000001, 0},
                                        {0x40000003, 0}, {0x40000004, 0}};

    memset(buf, 0, sizeof buf);
    st = q(1, buf, 12, &len);
    printf("SystemProcessorInformation=0x%08lx len=%lu arch=%u level=%u rev=0x%04x features=0x%08lx\n",
           st, len, *(USHORT *)buf, *(USHORT *)(buf + 2), *(USHORT *)(buf + 4), *(ULONG *)(buf + 8));
    memset(buf, 0, sizeof buf);
    len = 0;
    st = q(154, buf, 32, &len);
    printf("SystemProcessorFeaturesInformation=0x%08lx len=%lu bits=0x%016llx rest=0x%016llx 0x%016llx 0x%016llx\n",
           st, len, *(unsigned long long *)buf, *(unsigned long long *)(buf + 8),
           *(unsigned long long *)(buf + 16), *(unsigned long long *)(buf + 24));

    for (i = 0; i < sizeof basic / sizeof basic[0]; i++)
        leaf(basic[i][0], basic[i][1]);
    __cpuid(r, 0);
    memcpy(vendor, &r[1], 4);
    memcpy(vendor + 4, &r[3], 4);
    memcpy(vendor + 8, &r[2], 4);
    vendor[12] = 0;
    printf("cpuid.vendor=%s\n", vendor);
    for (i = 0; i < 3; i++) {
        __cpuid(r, 0x80000002 + i);
        memcpy(brand + 16 * i, r, 16);
    }
    brand[48] = 0;
    printf("cpuid.brand=%s\n", brand);
    __cpuid(r, 1);
    if (r[2] & (1 << 27))
        printf("xcr0=0x%016llx\n", (unsigned long long)_xgetbv(0));
    else
        printf("xcr0=<no osxsave>\n");

    printf("KUSER.ProcessorFeatures=");
    for (i = 0; i < 64; i++)
        printf("%u", ku[0x274 + i]);
    printf("\n");
    printf("KUSER.XState.EnabledFeatures=0x%016llx\n", *(const volatile unsigned long long *)(ku + 0x3D8));
    printf("KUSER.XState.EnabledVolatileFeatures=0x%016llx\n", *(const volatile unsigned long long *)(ku + 0x3E0));
    printf("IsProcessorFeaturePresent=");
    for (i = 0; i < 96; i++)
        if (IsProcessorFeaturePresent(i))
            printf("%lu,", i);
    printf("\n");
    registry();
    return 0;
}
