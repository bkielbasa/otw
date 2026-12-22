/* What arch1339.c left out (#1345): KUSER_SHARED_DATA's ImageNumberLow and
 * ImageNumberHigh, the firmware's (SMBIOS type 4) processor beside the
 * CentralProcessor key's vendor, name and clock, the session manager's
 * processor variables, and SystemProcessorInformation's answers to short
 * and long buffers. Built for x86, x64 and ARM64, run on Windows on ARM
 * and on x64 Windows. Prints KEY=VALUE lines.
 *
 *   cl /nologo /W3 arch1345.c advapi32.lib
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>

typedef LONG(NTAPI *NtQSI_t)(ULONG, PVOID, ULONG, PULONG);

static void reg_value(const char *tag, HKEY root, const char *path, const char *name)
{
    HKEY key;
    BYTE data[512];
    DWORD type = 0, size = sizeof data;
    LONG r = RegOpenKeyExA(root, path, 0, KEY_READ, &key);
    if (r) {
        printf("%s=<open %ld>\n", tag, r);
        return;
    }
    r = RegQueryValueExA(key, name, NULL, &type, data, &size);
    RegCloseKey(key);
    if (r)
        printf("%s=<%ld>\n", tag, r);
    else if (type == REG_SZ)
        printf("%s=REG_SZ:%.*s\n", tag, (int)size, (char *)data);
    else if (type == REG_DWORD)
        printf("%s=REG_DWORD:0x%08lx\n", tag, *(DWORD *)data);
    else
        printf("%s=type%lu:%lu bytes\n", tag, type, size);
}

/* The string number `n` after an SMBIOS structure's formatted part. */
static const char *smbios_string(const BYTE *s, BYTE n)
{
    const char *p = (const char *)s + s[1];
    if (n == 0)
        return "";
    while (--n && *p)
        p += strlen(p) + 1;
    return p;
}

static void smbios(void)
{
    static BYTE buf[1 << 16];
    UINT n = GetSystemFirmwareTable('RSMB', 0, buf, sizeof buf);
    printf("smbios.size=%u\n", n);
    if (n < 8)
        return;
    {
        DWORD len = *(DWORD *)(buf + 4);
        const BYTE *p = buf + 8, *end = buf + 8 + len;
        int index = 0;
        printf("smbios.version=%u.%u\n", buf[1], buf[2]);
        while (p + 4 <= end && p[0] != 127) {
            const BYTE *q = p + p[1];
            if (p[0] == 4) {
                printf("smbios.4.%d.length=%u\n", index, p[1]);
                printf("smbios.4.%d.socket=%s\n", index, smbios_string(p, p[4]));
                printf("smbios.4.%d.type=%u\n", index, p[5]);
                printf("smbios.4.%d.family=%u\n", index, p[6]);
                printf("smbios.4.%d.manufacturer=%s\n", index, smbios_string(p, p[7]));
                printf("smbios.4.%d.id=%08lx%08lx\n", index, *(DWORD *)(p + 12), *(DWORD *)(p + 8));
                printf("smbios.4.%d.version=%s\n", index, smbios_string(p, p[0x10]));
                printf("smbios.4.%d.maxSpeed=%u\n", index, *(WORD *)(p + 0x14));
                printf("smbios.4.%d.currentSpeed=%u\n", index, *(WORD *)(p + 0x16));
                if (p[1] > 0x28)
                    printf("smbios.4.%d.family2=%u\n", index, *(WORD *)(p + 0x28));
                index++;
            }
            while (q + 1 < end && (q[0] || q[1]))
                q++;
            p = q + 2;
        }
    }
}

int main(void)
{
    const volatile BYTE *k = (const volatile BYTE *)0x7FFE0000;
    NtQSI_t qsi = (NtQSI_t)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtQuerySystemInformation");
    ULONG sizes[] = {0, 8, 11, 12, 16};
    int i;
#if defined(_M_IX86)
    printf("build=x86\n");
#elif defined(_M_X64)
    printf("build=x64\n");
#else
    printf("build=arm64\n");
#endif
    printf("KUSER.ImageNumberLow=0x%04x\n", *(const volatile USHORT *)(k + 0x2C));
    printf("KUSER.ImageNumberHigh=0x%04x\n", *(const volatile USHORT *)(k + 0x2E));
    for (i = 0; i < 5; i++) {
        BYTE out[32];
        ULONG len = 0xDEAD;
        LONG st;
        memset(out, 0xCC, sizeof out);
        st = qsi(1, sizes[i] ? out : NULL, sizes[i], &len);
        printf("NtQuerySystemInformation(1,%lu)=0x%08lx len=%lu bytes=", sizes[i], (unsigned long)st, len);
        {
            int j;
            for (j = 0; j < 16; j++)
                printf("%02x", out[j]);
        }
        printf("\n");
    }
    reg_value("cp.VendorIdentifier", HKEY_LOCAL_MACHINE, "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0", "VendorIdentifier");
    reg_value("cp.ProcessorNameString", HKEY_LOCAL_MACHINE, "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0", "ProcessorNameString");
    reg_value("cp.~MHz", HKEY_LOCAL_MACHINE, "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0", "~MHz");
    reg_value("cp1.Identifier", HKEY_LOCAL_MACHINE, "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\1", "Identifier");
    reg_value("system.Identifier", HKEY_LOCAL_MACHINE, "HARDWARE\\DESCRIPTION\\System", "Identifier");
    {
        const char *env = "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment";
        reg_value("sm.PROCESSOR_ARCHITECTURE", HKEY_LOCAL_MACHINE, env, "PROCESSOR_ARCHITECTURE");
        reg_value("sm.PROCESSOR_IDENTIFIER", HKEY_LOCAL_MACHINE, env, "PROCESSOR_IDENTIFIER");
        reg_value("sm.PROCESSOR_LEVEL", HKEY_LOCAL_MACHINE, env, "PROCESSOR_LEVEL");
        reg_value("sm.PROCESSOR_REVISION", HKEY_LOCAL_MACHINE, env, "PROCESSOR_REVISION");
    }
    smbios();
    return 0;
}
