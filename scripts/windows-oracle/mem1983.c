/* What a process is told of its address space (#1983): GlobalMemoryStatusEx's
 * ullTotalVirtual and ullAvailVirtual, GlobalMemoryStatus's dwTotalVirtual,
 * and GetSystemInfo's lowest and highest application address. Built as a
 * 64-bit program, a 32-bit one and a large-address-aware 32-bit one.
 * Chromium's V8 sizes its code range from ullTotalVirtual / 8. */
#include <windows.h>
#include <stdio.h>

int main(void)
{
    MEMORYSTATUSEX ms;
    MEMORYSTATUS old;
    SYSTEM_INFO si;
    ms.dwLength = sizeof ms;
    GlobalMemoryStatusEx(&ms);
    printf("pointer=%u\n", (unsigned)sizeof(void *));
    printf("GlobalMemoryStatusEx.dwLength=%lu\n", ms.dwLength);
    printf("GlobalMemoryStatusEx.ullTotalVirtual=%016llX\n", ms.ullTotalVirtual);
    printf("GlobalMemoryStatusEx.ullAvailVirtual<=total=%d\n", ms.ullAvailVirtual <= ms.ullTotalVirtual);
    printf("GlobalMemoryStatusEx.ullAvailVirtual>total/2=%d\n", ms.ullAvailVirtual > ms.ullTotalVirtual / 2);
    printf("GlobalMemoryStatusEx.ullAvailExtendedVirtual=%llu\n", ms.ullAvailExtendedVirtual);
    old.dwLength = sizeof old;
    GlobalMemoryStatus(&old);
    printf("GlobalMemoryStatus.dwTotalVirtual=%016llX\n", (unsigned long long)old.dwTotalVirtual);
    GetSystemInfo(&si);
    printf("GetSystemInfo.lpMinimumApplicationAddress=%p\n", si.lpMinimumApplicationAddress);
    printf("GetSystemInfo.lpMaximumApplicationAddress=%p\n", si.lpMaximumApplicationAddress);
    printf("GetSystemInfo.dwAllocationGranularity=%lu\n", si.dwAllocationGranularity);
    return 0;
}
