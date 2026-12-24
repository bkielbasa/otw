/* PSAPI's driver and module functions, as WinSCP's JCL (JclSysInfo,
 * JclPsapi) loads them by name at start (#1850): EnumDeviceDrivers with
 * a NULL, a small and a big buffer; GetDeviceDriverBaseNameW/A and
 * GetDeviceDriverFileNameW/A of the first driver, of a bogus address and
 * of a short buffer; GetModuleInformation of the program, of KERNEL32,
 * of NULL and of a bogus module and process; EmptyWorkingSet and
 * InitializeProcessForWsWatch of the process; and whether KERNEL32 has
 * the K32 names.
 *
 * Built: cl /nologo /W3 psapi1850.c psapi.lib
 */
#define PSAPI_VERSION 1
#include <windows.h>
#include <psapi.h>
#include <stdio.h>

int main(void)
{
    LPVOID drivers[1024];
    DWORD needed = 0x5555, i;
    BOOL ret;
    DWORD n;
    WCHAR wname[MAX_PATH];
    char aname[MAX_PATH];
    MODULEINFO mi;
    HMODULE k32 = GetModuleHandleW(L"kernel32.dll");
    const char *names[] = {"K32EnumDeviceDrivers", "K32GetDeviceDriverBaseNameW", "K32GetDeviceDriverBaseNameA", "K32GetDeviceDriverFileNameW",
                           "K32GetDeviceDriverFileNameA", "K32GetModuleInformation", "K32EmptyWorkingSet", "K32InitializeProcessForWsWatch"};
    setvbuf(stdout, NULL, _IONBF, 0);
    for (i = 0; i < sizeof names / sizeof names[0]; i++)
        printf("kernel32 %s %s\n", names[i], GetProcAddress(k32, names[i]) ? "exported" : "missing");

    SetLastError(0);
    ret = EnumDeviceDrivers(NULL, 0, &needed);
    printf("EnumDeviceDrivers(NULL, 0) -> ret=%d err=%u needed=%u\n", ret, GetLastError(), needed);
    needed = 0x5555;
    drivers[0] = drivers[1] = (LPVOID)0x5555;
    SetLastError(0);
    ret = EnumDeviceDrivers(drivers, sizeof(LPVOID), &needed);
    printf("EnumDeviceDrivers(1 slot) -> ret=%d err=%u needed=%u first=%s second=%s\n", ret, GetLastError(), needed,
           drivers[0] == (LPVOID)0x5555 ? "untouched" : drivers[0] ? "address" : "NULL", drivers[1] == (LPVOID)0x5555 ? "untouched" : "written");
    needed = 0x5555;
    SetLastError(0);
    ret = EnumDeviceDrivers(drivers, sizeof drivers, &needed);
    printf("EnumDeviceDrivers(1024 slots) -> ret=%d err=%u needed>0=%d slot=%u\n", ret, GetLastError(), needed > 0, (unsigned)sizeof(LPVOID));
    for (i = 0; ret && i < 3 && i < needed / sizeof(LPVOID); i++) {
        SetLastError(0);
        wname[0] = 0x5555;
        n = GetDeviceDriverBaseNameW(drivers[i], wname, MAX_PATH);
        printf("  driver %u address=%s base W -> n=%u err=%u name=%ls\n", i, drivers[i] ? "nonzero" : "zero", n, GetLastError(), n ? wname : L"-");
        SetLastError(0);
        n = GetDeviceDriverBaseNameA(drivers[i], aname, MAX_PATH);
        printf("  driver %u base A -> n=%u err=%u name=%s\n", i, n, GetLastError(), n ? aname : "-");
        SetLastError(0);
        n = GetDeviceDriverFileNameW(drivers[i], wname, MAX_PATH);
        printf("  driver %u file W -> n=%u err=%u name=%ls\n", i, n, GetLastError(), n ? wname : L"-");
        SetLastError(0);
        n = GetDeviceDriverFileNameA(drivers[i], aname, MAX_PATH);
        printf("  driver %u file A -> n=%u err=%u name=%s\n", i, n, GetLastError(), n ? aname : "-");
        SetLastError(0);
        wname[0] = wname[1] = wname[2] = wname[3] = 0x5555;
        n = GetDeviceDriverBaseNameW(drivers[i], wname, 3);
        printf("  driver %u base W, 3 chars -> n=%u err=%u units=%04x %04x %04x %04x\n", i, n, GetLastError(), wname[0], wname[1], wname[2], wname[3]);
    }
    SetLastError(0);
    n = GetDeviceDriverBaseNameW((LPVOID)0x1234, wname, MAX_PATH);
    printf("GetDeviceDriverBaseNameW(bogus) -> n=%u err=%u\n", n, GetLastError());
    SetLastError(0);
    n = GetDeviceDriverFileNameA((LPVOID)0x1234, aname, MAX_PATH);
    printf("GetDeviceDriverFileNameA(bogus) -> n=%u err=%u\n", n, GetLastError());
    SetLastError(0);
    n = GetDeviceDriverBaseNameW(NULL, wname, MAX_PATH);
    printf("GetDeviceDriverBaseNameW(NULL) -> n=%u err=%u\n", n, GetLastError());

    SetLastError(0);
    ret = GetModuleInformation(GetCurrentProcess(), NULL, &mi, sizeof mi);
    printf("GetModuleInformation(NULL) -> ret=%d err=%u base=exe:%d size>0=%d entry=%s\n", ret, GetLastError(), mi.lpBaseOfDll == (LPVOID)GetModuleHandleW(NULL),
           mi.SizeOfImage > 0, mi.EntryPoint ? "set" : "NULL");
    SetLastError(0);
    ret = GetModuleInformation(GetCurrentProcess(), GetModuleHandleW(NULL), &mi, sizeof mi);
    printf("GetModuleInformation(exe) -> ret=%d err=%u base=exe:%d size>0=%d entry in image=%d\n", ret, GetLastError(), mi.lpBaseOfDll == (LPVOID)GetModuleHandleW(NULL),
           mi.SizeOfImage > 0, (char *)mi.EntryPoint > (char *)mi.lpBaseOfDll && (char *)mi.EntryPoint < (char *)mi.lpBaseOfDll + mi.SizeOfImage);
    SetLastError(0);
    ret = GetModuleInformation(GetCurrentProcess(), k32, &mi, sizeof mi);
    printf("GetModuleInformation(kernel32) -> ret=%d err=%u base=k32:%d size>0=%d\n", ret, GetLastError(), mi.lpBaseOfDll == (LPVOID)k32, mi.SizeOfImage > 0);
    SetLastError(0);
    ret = GetModuleInformation(GetCurrentProcess(), k32, &mi, sizeof mi - 1);
    printf("GetModuleInformation(kernel32, short) -> ret=%d err=%u\n", ret, GetLastError());
    SetLastError(0);
    ret = GetModuleInformation(GetCurrentProcess(), (HMODULE)0x12340000, &mi, sizeof mi);
    printf("GetModuleInformation(bogus module) -> ret=%d err=%u\n", ret, GetLastError());
    SetLastError(0);
    ret = GetModuleInformation((HANDLE)0x1234, k32, &mi, sizeof mi);
    printf("GetModuleInformation(bogus process) -> ret=%d err=%u\n", ret, GetLastError());

    SetLastError(0);
    ret = EmptyWorkingSet(GetCurrentProcess());
    printf("EmptyWorkingSet(self) -> ret=%d err=%u\n", ret, GetLastError());
    SetLastError(0);
    ret = EmptyWorkingSet((HANDLE)0x1234);
    printf("EmptyWorkingSet(bogus) -> ret=%d err=%u\n", ret, GetLastError());
    SetLastError(0);
    ret = InitializeProcessForWsWatch(GetCurrentProcess());
    printf("InitializeProcessForWsWatch(self) -> ret=%d err=%u\n", ret, GetLastError());
    SetLastError(0);
    ret = InitializeProcessForWsWatch((HANDLE)0x1234);
    printf("InitializeProcessForWsWatch(bogus) -> ret=%d err=%u\n", ret, GetLastError());
    return 0;
}
