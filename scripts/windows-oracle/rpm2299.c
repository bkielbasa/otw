// What ReadProcessMemory, WriteProcessMemory and their native forms answer
// for a process's own memory (#2299): a whole committed range larger than
// 64 KiB, a range that runs into a reserved, a no-access, a guard or a free
// page, a range that starts in one, no bytes, no count, a destination that
// cannot be written, a source that cannot be read, and what is left in the
// buffer and of the guard afterwards.
//
//   cl /nologo /W3 /MT rpm2299.c
//
// Each line: `rpm FUNCTION case: result error|status count [what the buffer holds]`.
#include <windows.h>
#include <stdio.h>
#include <string.h>

#define PAGE 0x1000

typedef LONG(NTAPI *NtRW)(HANDLE, PVOID, PVOID, SIZE_T, SIZE_T *);
static NtRW nt_read, nt_write;
static BYTE *buffer; // 0x20000 bytes, filled with 0xEE before each call

// How many bytes at the start of the buffer are no longer 0xEE, and whether
// they are the pattern (`fill`) the source holds.
static void tell_buffer(SIZE_T asked, const BYTE *source) {
    SIZE_T changed = 0, same = 0, i;
    for (i = 0; i < asked; i++)
        if (buffer[i] != 0xEE) changed = i + 1;
    __try {
        for (i = 0; i < changed; i++)
            if (buffer[i] == source[i]) same++;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
    }
    printf(" changed=%Ix same=%Ix", changed, same);
}

static void fill(BYTE *at, SIZE_T size) {
    SIZE_T i;
    for (i = 0; i < size; i++) at[i] = (BYTE)(1 + i % 199);
}

static void read_case(const char *what, HANDLE process, BYTE *from, SIZE_T size, int with_count) {
    SIZE_T count = 0xDEAD;
    BOOL ok;
    LONG status;
    memset(buffer, 0xEE, 0x20000);
    SetLastError(0xDEAD);
    ok = ReadProcessMemory(process, from, buffer, size, with_count ? &count : NULL);
    printf("rpm ReadProcessMemory %s: %d error %lu count %Ix", what, ok, GetLastError(), count);
    tell_buffer(size, from);
    printf("\n");
    memset(buffer, 0xEE, 0x20000);
    count = 0xDEAD;
    status = nt_read(process, from, buffer, size, with_count ? &count : NULL);
    printf("rpm NtReadVirtualMemory %s: %08lX count %Ix", what, status, count);
    tell_buffer(size, from);
    printf("\n");
}

static void write_case(const char *what, BYTE *to, SIZE_T size) {
    SIZE_T count = 0xDEAD;
    BOOL ok;
    LONG status;
    MEMORY_BASIC_INFORMATION info;
    fill(buffer, 0x20000);
    SetLastError(0xDEAD);
    ok = WriteProcessMemory(GetCurrentProcess(), to, buffer, size, &count);
    printf("rpm WriteProcessMemory %s: %d error %lu count %Ix", what, ok, GetLastError(), count);
    if (VirtualQuery(to, &info, sizeof info)) printf(" protect-after=%lX", info.Protect);
    printf("\n");
    count = 0xDEAD;
    status = nt_write(GetCurrentProcess(), to, buffer, size, &count);
    printf("rpm NtWriteVirtualMemory %s: %08lX count %Ix\n", what, status, count);
}

static DWORD protect_of(void *at) {
    MEMORY_BASIC_INFORMATION info;
    return VirtualQuery(at, &info, sizeof info) ? info.Protect : 0xBAD;
}

int main(void) {
    HMODULE ntdll = GetModuleHandleA("ntdll.dll");
    HANDLE self = GetCurrentProcess(), opened, limited;
    BYTE *big, *region, *readonly, *exec;
    SIZE_T count;
    DWORD old;
    BOOL ok;

    nt_read = (NtRW)GetProcAddress(ntdll, "NtReadVirtualMemory");
    nt_write = (NtRW)GetProcAddress(ntdll, "NtWriteVirtualMemory");
    buffer = VirtualAlloc(NULL, 0x20000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);

    // A whole committed range.
    big = VirtualAlloc(NULL, 0x11000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    fill(big, 0x11000);
    read_case("whole 11000", self, big, 0x11000, 1);
    read_case("whole 11000 no count", self, big, 0x11000, 0);
    read_case("inside 10 at 7", self, big + 7, 0x10, 1);
    read_case("no bytes", self, big, 0, 1);
    read_case("no bytes at null", self, NULL, 0, 1);
    read_case("at null", self, NULL, 0x10, 1);
    read_case("at 10000 below the lowest", self, (BYTE *)0x1000, 0x10, 1);

    // Two committed pages, then a reserved one.
    region = VirtualAlloc(NULL, 4 * PAGE, MEM_RESERVE, PAGE_NOACCESS);
    VirtualAlloc(region, 2 * PAGE, MEM_COMMIT, PAGE_READWRITE);
    fill(region, 2 * PAGE);
    read_case("into reserved 3000", self, region, 3 * PAGE, 1);
    read_case("into reserved 2000 at 800", self, region + 0x800, 2 * PAGE, 1);
    read_case("up to reserved 2000", self, region, 2 * PAGE, 1);
    read_case("starts reserved", self, region + 2 * PAGE, 0x10, 1);
    read_case("one byte over", self, region + 2 * PAGE - 0x10, 0x11, 1);
    write_case("into reserved 3000", region, 3 * PAGE);
    printf("rpm first byte after the short write: %02X\n", region[0]);

    // Two committed pages, then a no-access one.
    region = VirtualAlloc(NULL, 3 * PAGE, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    fill(region, 3 * PAGE);
    VirtualProtect(region + 2 * PAGE, PAGE, PAGE_NOACCESS, &old);
    read_case("into noaccess 3000", self, region, 3 * PAGE, 1);
    read_case("starts noaccess", self, region + 2 * PAGE, 0x10, 1);
    write_case("into noaccess 3000", region, 3 * PAGE);
    write_case("starts noaccess", region + 2 * PAGE, 0x10);

    // Two committed pages, then a guard page.
    region = VirtualAlloc(NULL, 3 * PAGE, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    fill(region, 3 * PAGE);
    VirtualProtect(region + 2 * PAGE, PAGE, PAGE_READWRITE | PAGE_GUARD, &old);
    read_case("into guard 3000", self, region, 3 * PAGE, 1);
    printf("rpm guard after the reads: %lX\n", protect_of(region + 2 * PAGE));
    read_case("starts guard", self, region + 2 * PAGE, 0x10, 1);
    printf("rpm guard after reads of it: %lX\n", protect_of(region + 2 * PAGE));
    write_case("starts guard", region + 2 * PAGE, 0x10);
    printf("rpm guard after writes to it: %lX\n", protect_of(region + 2 * PAGE));

    // A committed page with a free one after it (the last page of a region
    // whose neighbour is released).
    region = VirtualAlloc(NULL, 2 * PAGE, MEM_RESERVE, PAGE_NOACCESS);
    VirtualFree(region, 0, MEM_RELEASE);
    region = VirtualAlloc(region, PAGE, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    if (region && protect_of(region + PAGE) == 0) {
        fill(region, PAGE);
        read_case("into free 2000", self, region, 2 * PAGE, 1);
    } else {
        printf("rpm into free: not set up\n");
    }

    // Pages that cannot be written.
    readonly = VirtualAlloc(NULL, 2 * PAGE, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    fill(readonly, 2 * PAGE);
    VirtualProtect(readonly, 2 * PAGE, PAGE_READONLY, &old);
    read_case("readonly source", self, readonly, 0x10, 1);
    write_case("readonly", readonly, 0x10);
    exec = VirtualAlloc(NULL, 2 * PAGE, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READ);
    write_case("execute-read", exec, 0x10);
    printf("rpm execute-read first byte after: %02X\n", exec[0]);
    exec = VirtualAlloc(NULL, 2 * PAGE, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE);
    read_case("execute only source", self, exec, 0x10, 1);

    // A destination that cannot be written, and none.
    count = 0xDEAD;
    SetLastError(0xDEAD);
    ok = ReadProcessMemory(self, big, readonly, 0x10, &count);
    printf("rpm ReadProcessMemory readonly destination: %d error %lu count %Ix\n", ok, GetLastError(), count);
    count = 0xDEAD;
    printf("rpm NtReadVirtualMemory readonly destination: %08lX", nt_read(self, big, readonly, 0x10, &count));
    printf(" count %Ix\n", count);
    count = 0xDEAD;
    SetLastError(0xDEAD);
    ok = ReadProcessMemory(self, big, NULL, 0x10, &count);
    printf("rpm ReadProcessMemory null destination: %d error %lu count %Ix\n", ok, GetLastError(), count);
    count = 0xDEAD;
    SetLastError(0xDEAD);
    ok = WriteProcessMemory(self, big, NULL, 0x10, &count);
    printf("rpm WriteProcessMemory null source: %d error %lu count %Ix\n", ok, GetLastError(), count);
    count = 0xDEAD;
    printf("rpm NtWriteVirtualMemory null source: %08lX", nt_write(self, big, NULL, 0x10, &count));
    printf(" count %Ix\n", count);

    // Handles: one opened for reading, one that may not read, none.
    opened = OpenProcess(PROCESS_VM_READ, FALSE, GetCurrentProcessId());
    read_case("opened handle whole 11000", opened, big, 0x11000, 1);
    limited = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, GetCurrentProcessId());
    read_case("handle without the right", limited, big, 0x10, 1);
    read_case("no handle", NULL, big, 0x10, 1);
    read_case("a closed handle", (HANDLE)(ULONG_PTR)0x7FFC, big, 0x10, 1);
    fflush(stdout);
    return 0;
}
