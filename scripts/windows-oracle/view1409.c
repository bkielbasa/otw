/* Where MapViewOfFile and MapViewOfFileEx put a view, and what they and
 * UnmapViewOfFile refuse, measured for #1409: the offset and the address
 * asked for (each on 64 KiB or not), an address taken already, the
 * address UnmapViewOfFile takes (the view's base only?), and the 64 KiB
 * granule a small view leaves.
 *
 * Every line is `SCENARIO: ...` with `; `-separated parts; addresses are
 * offsets from an address named in the part (`b` the view, `r` a free
 * 64 KiB-aligned address found first). `err N` is GetLastError.
 *
 * cl /nologo /W3 /MT view1409.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define FILE_SIZE 0x30000

static HANDLE file_mapping, paging_mapping;

static void query(const char *label, const char *base_name, char *base, char *at) {
    MEMORY_BASIC_INFORMATION info;
    if (!VirtualQuery(at, &info, sizeof info)) {
        printf("; %s err %lu", label, GetLastError());
        return;
    }
    printf("; %s %s+0x%IX", label, base_name, (SIZE_T)((char *)info.BaseAddress - base));
    if (info.State == MEM_FREE) {
        printf(" free");
        return;
    }
    printf(" a=%s+0x%IX ap 0x%lX size 0x%IX state 0x%lX prot 0x%lX type 0x%lX", base_name, (SIZE_T)((char *)info.AllocationBase - base),
           info.AllocationProtect, info.RegionSize, info.State, info.Protect, info.Type);
}

/* A free address on 64 KiB with `size` bytes free after it. */
static char *free_address(SIZE_T size) {
    char *at = VirtualAlloc(NULL, size, MEM_RESERVE, PAGE_NOACCESS);
    VirtualFree(at, 0, MEM_RELEASE);
    return at;
}

static void offsets(const char *kind, HANDLE mapping) {
    static const DWORD list[] = {0, 0x10, 0x1000, 0x8000, 0x10000, 0x11000, 0x20000};
    printf("offsets %s:", kind);
    for (int i = 0; i < (int)(sizeof list / sizeof list[0]); i++) {
        SetLastError(0);
        char *v = MapViewOfFile(mapping, FILE_MAP_READ, 0, list[i], 0x100);
        if (v) {
            printf("; 0x%lX ok on64k %d", list[i], ((ULONG_PTR)v & 0xFFFF) == 0);
            UnmapViewOfFile(v);
        } else {
            printf("; 0x%lX err %lu", list[i], GetLastError());
        }
    }
    printf("\n");
}

static void addresses(const char *kind, HANDLE mapping) {
    static const DWORD list[] = {0, 0x10, 0x1000, 0x8000, 0x10000};
    printf("addresses %s:", kind);
    for (int i = 0; i < (int)(sizeof list / sizeof list[0]); i++) {
        char *r = free_address(0x40000);
        SetLastError(0);
        char *v = MapViewOfFileEx(mapping, FILE_MAP_READ, 0, 0, 0x100, r + list[i]);
        if (v) {
            printf("; r+0x%lX ok at r+0x%IX", list[i], (SIZE_T)(v - r));
            UnmapViewOfFile(v);
        } else {
            printf("; r+0x%lX err %lu", list[i], GetLastError());
        }
    }
    /* Where something is already. */
    char *r = free_address(0x40000);
    char *taken = VirtualAlloc(r, 0x1000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    SetLastError(0);
    char *v = MapViewOfFileEx(mapping, FILE_MAP_READ, 0, 0, 0x100, r);
    printf("; on a VirtualAlloc %s", taken == r ? "" : "(not placed) ");
    if (v) {
        printf("ok at r+0x%IX", (SIZE_T)(v - r));
        UnmapViewOfFile(v);
    } else {
        printf("err %lu", GetLastError());
    }
    VirtualFree(taken, 0, MEM_RELEASE);
    /* In the granule a small view leaves. */
    char *first = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0x100);
    SetLastError(0);
    v = MapViewOfFileEx(mapping, FILE_MAP_READ, 0, 0, 0x100, first + 0x10000);
    printf("; next granule %s", v == first + 0x10000 ? "ok at b+0x10000" : v ? "ok elsewhere" : "err");
    if (!v) {
        printf(" %lu", GetLastError());
    } else {
        UnmapViewOfFile(v);
    }
    SetLastError(0);
    v = MapViewOfFileEx(mapping, FILE_MAP_READ, 0, 0, 0x100, first);
    printf("; on another view ");
    if (v) {
        printf("ok at b+0x%IX", (SIZE_T)(v - first));
        UnmapViewOfFile(v);
    } else {
        printf("err %lu", GetLastError());
    }
    UnmapViewOfFile(first);
    printf("\n");
}

static void small_view(const char *kind, HANDLE mapping) {
    char *b = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0x100);
    printf("small %s: on64k %d", kind, ((ULONG_PTR)b & 0xFFFF) == 0);
    query("base", "b", b, b);
    query("inner", "b", b, b + 0x80);
    query("after", "b", b, b + 0x1000);
    query("granule end", "b", b, b + 0xF000);
    SetLastError(0);
    char *in = VirtualAlloc(b + 0x2000, 0x1000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    printf("; alloc in granule %s", in ? "ok" : "err");
    if (in) {
        printf(" at b+0x%IX", (SIZE_T)(in - b));
        VirtualFree(in, 0, MEM_RELEASE);
    } else {
        printf(" %lu", GetLastError());
    }
    UnmapViewOfFile(b);
    query("unmapped", "b", b, b);
    printf("\n");
}

static void unmaps(const char *kind, HANDLE mapping) {
    static const DWORD list[] = {0x10, 0x1000, 0x8000};
    printf("unmap %s:", kind);
    for (int i = 0; i < (int)(sizeof list / sizeof list[0]); i++) {
        char *b = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0x10000);
        SetLastError(0);
        BOOL done = UnmapViewOfFile(b + list[i]);
        printf("; b+0x%lX %s", list[i], done ? "ok" : "err");
        if (!done) {
            printf(" %lu", GetLastError());
        }
        query("then", "b", b, b);
        if (!done) {
            UnmapViewOfFile(b);
        }
    }
    char *b = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0x10000);
    SetLastError(0);
    printf("; past end %s", UnmapViewOfFile(b + 0x10000) ? "ok" : "err");
    printf(" %lu", GetLastError());
    UnmapViewOfFile(b);
    SetLastError(0);
    printf("; null %s %lu", UnmapViewOfFile(NULL) ? "ok" : "err", GetLastError());
    char *heap = malloc(64);
    SetLastError(0);
    printf("; heap block %s %lu", UnmapViewOfFile(heap) ? "ok" : "err", GetLastError());
    free(heap);
    char *private_memory = VirtualAlloc(NULL, 0x1000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    SetLastError(0);
    printf("; virtualalloc %s %lu", UnmapViewOfFile(private_memory) ? "ok" : "err", GetLastError());
    VirtualFree(private_memory, 0, MEM_RELEASE);
    printf("\n");
}

/* Many small views: each on 64 KiB, none sharing a granule. */
static void many(const char *kind, HANDLE mapping) {
    enum { COUNT = 1000 };
    static char *views[COUNT];
    int mapped = 0, aligned = 0, same_granule = 0;
    for (int i = 0; i < COUNT; i++) {
        views[i] = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0x40);
        if (views[i]) {
            mapped++;
            aligned += ((ULONG_PTR)views[i] & 0xFFFF) == 0;
        }
    }
    for (int i = 0; i < COUNT; i++) {
        for (int j = i + 1; j < COUNT; j++) {
            if (views[i] && views[j] && ((ULONG_PTR)views[i] >> 16) == ((ULONG_PTR)views[j] >> 16)) {
                same_granule++;
            }
        }
    }
    int unmapped = 0;
    for (int i = 0; i < COUNT; i++) {
        unmapped += views[i] && UnmapViewOfFile(views[i]);
    }
    printf("many %s: mapped %d on64k %d same-granule %d unmapped %d\n", kind, mapped, aligned, same_granule, unmapped);
}

int main(void) {
    char path[MAX_PATH];
    GetTempPathA(MAX_PATH, path);
    strcat(path, "view1409.bin");
    HANDLE file = CreateFileA(path, GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    static char bytes[FILE_SIZE];
    memset(bytes, 'x', sizeof bytes);
    DWORD written;
    WriteFile(file, bytes, sizeof bytes, &written, NULL);
    file_mapping = CreateFileMappingA(file, NULL, PAGE_READWRITE, 0, 0, NULL);
    paging_mapping = CreateFileMappingA(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, FILE_SIZE, NULL);
    /* (#1482) A named section of the paging file, as processes share. */
    HANDLE named_mapping = CreateFileMappingA(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, FILE_SIZE, "Local\\view1482");
    SYSTEM_INFO system;
    GetSystemInfo(&system);
    printf("system: page 0x%lX granularity 0x%lX\n", system.dwPageSize, system.dwAllocationGranularity);
    const char *kinds[] = {"file", "paging", "named"};
    HANDLE mappings[] = {file_mapping, paging_mapping, named_mapping};
    for (int k = 0; k < 3; k++) {
        offsets(kinds[k], mappings[k]);
        addresses(kinds[k], mappings[k]);
        small_view(kinds[k], mappings[k]);
        unmaps(kinds[k], mappings[k]);
        many(kinds[k], mappings[k]);
    }
    /* (#1482) The named section mapped twice, once through a handle of
     * OpenFileMapping: two views, each on 64 KiB, the same memory. */
    HANDLE opened = OpenFileMappingA(FILE_MAP_ALL_ACCESS, FALSE, "Local\\view1482");
    char *one = MapViewOfFile(named_mapping, FILE_MAP_WRITE, 0, 0, 0x100);
    char *two = MapViewOfFile(opened, FILE_MAP_WRITE, 0, 0, 0x100);
    int shared = 0;
    if (one && two) {
        one[0x10] = 'Q';
        shared = two[0x10] == 'Q';
    }
    printf("twice named: one on64k %d two on64k %d apart %d shared %d\n", one && ((ULONG_PTR)one & 0xFFFF) == 0, two && ((ULONG_PTR)two & 0xFFFF) == 0, one && two && one != two, shared);
    if (one) UnmapViewOfFile(one);
    if (two) UnmapViewOfFile(two);
    CloseHandle(opened);
    CloseHandle(named_mapping);
    CloseHandle(paging_mapping);
    CloseHandle(file_mapping);
    CloseHandle(file);
    DeleteFileA(path);
    return 0;
}
