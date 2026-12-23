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
#include <winternl.h>
#include <wchar.h>
#include <wctype.h>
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

static int child1410(void);
static void round1410(const char *program);
static void round1527(void);

int main(int argc, char **argv) {
    if (argc > 1 && strcmp(argv[1], "child1410") == 0) {
        return child1410();
    }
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
    round1410(argv[0]);
    round1527();
    return 0;
}

/* ── Round #1410: the name of what is mapped at an address ──────────────
 * GetMappedFileNameW/A (K32) and NtQueryVirtualMemory's
 * MemoryMappedFilenameInformation (class 2) for an address in the
 * program's image (headers, code, data, its last byte, past it), in
 * kernel32 and ntdll, in a file view (base, middle, last byte, a view at
 * an offset), in a paging-file view (unnamed and named), in private
 * memory, the heap, the stack, at a free address, at 0 and at the top of
 * the address space; the buffer's size (0, 1, 2, the name's length, one
 * more); another process (a child of this program) through a handle with
 * every right and through handles of fewer rights; an invalid handle;
 * QueryDosDevice of the drive letters, to tell what device a name starts
 * with.
 *
 * A name is printed as its shape, never as the runner's own path: the
 * device as `<X:>` when it is what QueryDosDevice(X:) names, then the
 * rest `=w32` when it is the Win32 path's rest (after `X:`) exactly,
 * `~w32` when only up to case, else the rest itself (only for system
 * files); `tail NAME` the last part. */

typedef DWORD(WINAPI *mapped_w_fn)(HANDLE, LPVOID, LPWSTR, DWORD);
typedef DWORD(WINAPI *mapped_a_fn)(HANDLE, LPVOID, LPSTR, DWORD);
typedef LONG(NTAPI *query_vm_fn)(HANDLE, PVOID, int, PVOID, SIZE_T, PSIZE_T);
static mapped_w_fn mapped_w;
static mapped_a_fn mapped_a;
static query_vm_fn query_vm;

/* The device path's shape against `win32`, the Win32 path it should be
 * (NULL: the rest printed as it is). */
static void shape(const wchar_t *nt, size_t chars, const wchar_t *win32) {
    wchar_t name[600], device[600], letter[3] = L"A:";
    if (chars >= 599) chars = 599;
    wmemcpy(name, nt, chars);
    name[chars] = 0;
    DWORD drives = GetLogicalDrives();
    for (int i = 0; i < 26; i++) {
        if (!(drives & (1u << i))) continue;
        letter[0] = (wchar_t)(L'A' + i);
        DWORD n = QueryDosDeviceW(letter, device, 600);
        size_t length = n ? wcslen(device) : 0;
        if (length && wcsncmp(name, device, length) == 0 && (name[length] == L'\\' || name[length] == 0)) {
            const wchar_t *rest = name + length;
            printf(" <%ls>", letter);
            if (win32 && towupper(win32[0]) == letter[0] && win32[1] == L':' && wcscmp(rest, win32 + 2) == 0) {
                printf("=w32");
            } else if (win32 && towupper(win32[0]) == letter[0] && win32[1] == L':' && _wcsicmp(rest, win32 + 2) == 0) {
                printf("~w32");
            } else if (!win32) {
                printf("%ls", rest);
            } else {
                printf("other");
            }
            const wchar_t *slash = wcsrchr(name, L'\\');
            printf(" tail %ls", slash ? slash + 1 : name);
            return;
        }
    }
    printf(" no-drive %.8ls", name);
}

/* W, A and Nt for `at` in `process`; `win32` what the name should be. */
static void names1410(const char *label, HANDLE process, void *at, const wchar_t *win32) {
    static wchar_t w[600];
    static char a[600];
    static BYTE nt[0x1000];
    wmemset(w, 0x2A, 600);
    memset(a, 0x2A, sizeof a);
    SetLastError(0);
    DWORD n = mapped_w(process, at, w, 600);
    printf("; %s w %lu err %lu", label, n, GetLastError());
    if (n) shape(w, n, win32);
    SetLastError(0);
    DWORD na = mapped_a(process, at, a, 600);
    printf(" a %lu err %lu", na, GetLastError());
    if (na && n) printf(" same-length %d", na == n);
    SIZE_T got = 0x5555;
    memset(nt, 0xCC, sizeof nt);
    LONG s = query_vm(process, at, 2, nt, sizeof nt, &got);
    printf(" nt 0x%08lX", (unsigned long)s);
    if (s == 0) {
        UNICODE_STRING *u = (UNICODE_STRING *)nt;
        printf(" same %d", n && u->Length == 2 * n && wmemcmp(u->Buffer, w, n) == 0);
    } else if (got == 0x5555) {
        printf(" returned untouched");
    } else {
        printf(" returned %lld", (long long)got);
    }
}

/* Each buffer size for `at` (this process): what is returned, the error,
 * how many characters were written before the first untouched one, where
 * the first NUL is (-1: none in the written ones). */
static void sizes1410(const char *label, void *at) {
    static wchar_t w[600];
    static char a[600];
    wchar_t whole[600];
    DWORD length = mapped_w(GetCurrentProcess(), at, whole, 600);
    printf("sizes %s: length L", label);
    DWORD list[] = {0, 1, 2, 3, length - 1, length, length + 1};
    for (int i = 0; i < 7; i++) {
        /* Sizes and counts from 4 on are told against the length L. */
        long against = i < 4 ? 0 : (long)length;
        const char *l = i < 4 ? "" : "L";
        wmemset(w, 0x2A, 600);
        memset(a, 0x2A, sizeof a);
        SetLastError(0);
        DWORD n = mapped_w(GetCurrentProcess(), at, w, list[i]);
        DWORD e = GetLastError();
        int written = 0, nul = -1;
        while (written < 600 && w[written] != 0x2A) {
            if (w[written] == 0 && nul < 0) nul = written;
            written++;
        }
        printf("; size %s%+ld w %s%+ld err %lu written %s%+ld nul ", l, (long)list[i] - against, n >= 4 ? "L" : "", (long)n - (n >= 4 ? (long)length : 0), e, l,
               written - against);
        if (nul < 0) printf("none"); else printf("%s%+ld", l, nul - against);
        SetLastError(0);
        n = mapped_a(GetCurrentProcess(), at, a, list[i]);
        e = GetLastError();
        written = 0, nul = -1;
        while (written < 600 && a[written] != 0x2A) {
            if (a[written] == 0 && nul < 0) nul = written;
            written++;
        }
        printf(" a %s%+ld err %lu written %s%+ld nul ", n >= 4 ? "L" : "", (long)n - (n >= 4 ? (long)length : 0), e, l, written - against);
        if (nul < 0) printf("none"); else printf("%s%+ld", l, nul - against);
    }
    /* Nt: the size of the head alone, the name without its NUL, exact. */
    static BYTE nt[0x1000];
    SIZE_T head = sizeof(UNICODE_STRING), needed = head + 2 * length + 2;
    SIZE_T tries[] = {head - 1, head, needed - 2, needed - 1, needed};
    for (int i = 0; i < 5; i++) {
        SIZE_T got = 0x5555;
        memset(nt, 0xCC, sizeof nt);
        LONG s = query_vm(GetCurrentProcess(), at, 2, nt, tries[i], &got);
        UNICODE_STRING *u = (UNICODE_STRING *)nt;
        printf("; nt %s%lld 0x%08lX returned %s%lld", i < 2 ? "head" : "needed", (long long)tries[i] - (long long)(i < 2 ? head : needed), (unsigned long)s,
               got == 0x5555 ? "untouched" : "needed", got == 0x5555 ? 0 : (long long)got - (long long)needed);
        if (s == 0 || s == (LONG)0x80000005) {
            printf(" length %d max %d buffer-after-head %d", u->Length == 0xCCCC ? -1 : (int)u->Length - (int)(2 * length),
                   u->MaximumLength == 0xCCCC ? -1 : (int)u->MaximumLength - (int)(2 * length), (BYTE *)u->Buffer == nt + head);
        }
    }
    /* What a buffer too short for the name gets in it: Length and
     * MaximumLength as they are, whether the text is the name's start and
     * how many bytes after it are zero or untouched. */
    SIZE_T shorts[] = {head + 1, head + 2, head + 3, head + 4, head + 5, head + 8, head + 9, needed - 4, needed - 3};
    for (int i = 0; i < 9; i++) {
        SIZE_T got = 0x5555;
        memset(nt, 0xCC, sizeof nt);
        LONG s = query_vm(GetCurrentProcess(), at, 2, nt, shorts[i], &got);
        UNICODE_STRING *u = (UNICODE_STRING *)nt;
        if (i < 7) printf("; short head+%lld", (long long)(shorts[i] - head)); else printf("; short needed-%lld", (long long)(needed - shorts[i]));
        printf(" 0x%08lX", (unsigned long)s);
        if (u->Length == 0xCCCC) {
            printf(" untouched");
            continue;
        }
        BYTE *text = nt + head;
        int same = memcmp(text, whole, u->Length) == 0, zeros = 0;
        for (BYTE *b = text + u->Length; b < nt + sizeof nt && *b == 0; b++) zeros++;
        /* From needed-4 on, Length and MaximumLength against 2 L. */
        long against = i < 7 ? 0 : (long)(2 * length);
        printf(" length %s%+ld max %s%+ld text-same %d zeros-after %d", i < 7 ? "" : "2L", (long)u->Length - against, i < 7 ? "" : "2L",
               (long)u->MaximumLength - against, same, zeros);
    }
    /* Around the device's own name (D the length of `\Device\X`, the part
     * before the third backslash): is that where a short buffer starts to
     * get the name's start? */
    {
        int device = 0, slashes = 0;
        while (device < (int)length && !(whole[device] == L'\\' && ++slashes == 3)) device++;
        int list[] = {-4, -2, -1, 0, 1, 2, 3, 4, 6, 8};
        for (int i = 0; i < 10; i++) {
            SIZE_T size = head + 2 * device + list[i];
            SIZE_T got = 0x5555;
            memset(nt, 0xCC, sizeof nt);
            LONG s = query_vm(GetCurrentProcess(), at, 2, nt, size, &got);
            UNICODE_STRING *u = (UNICODE_STRING *)nt;
            printf("; device head+2D%+d 0x%08lX", list[i], (unsigned long)s);
            if (u->Length == 0xCCCC) {
                printf(" untouched");
                continue;
            }
            int zeros = 0;
            for (BYTE *b = nt + head + u->Length; b < nt + sizeof nt && *b == 0; b++) zeros++;
            printf(" length 2D%+ld max 2D%+ld text-same %d zeros-after %d", (long)u->Length - 2 * device, (long)u->MaximumLength - 2 * device,
                   memcmp(nt + head, whole, u->Length) == 0, zeros);
        }
    }
    printf("\n");
}

static int child1410(void) {
    HANDLE shared = OpenFileMappingA(FILE_MAP_ALL_ACCESS, FALSE, "Local\\view1410sh");
    HANDLE ready = OpenEventA(EVENT_MODIFY_STATE, FALSE, "Local\\view1410ready");
    HANDLE quit = OpenEventA(SYNCHRONIZE, FALSE, "Local\\view1410quit");
    if (!shared || !ready || !quit) return 3;
    void **slots = MapViewOfFile(shared, FILE_MAP_WRITE, 0, 0, 0x100);
    char path[MAX_PATH];
    GetTempPathA(MAX_PATH, path);
    strcat(path, "view1410c.bin");
    HANDLE file = CreateFileA(path, GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    static char bytes[0x20000];
    DWORD written;
    WriteFile(file, bytes, sizeof bytes, &written, NULL);
    HANDLE mapping = CreateFileMappingA(file, NULL, PAGE_READONLY, 0, 0, NULL);
    slots[0] = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
    slots[1] = VirtualAlloc(NULL, 0x1000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    slots[2] = GetModuleHandleW(NULL);
    HANDLE paging = CreateFileMappingA(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 0x10000, NULL);
    slots[3] = MapViewOfFile(paging, FILE_MAP_READ, 0, 0, 0);
    SetEvent(ready);
    WaitForSingleObject(quit, 60000);
    UnmapViewOfFile(slots[0]);
    UnmapViewOfFile(slots[3]);
    CloseHandle(mapping);
    CloseHandle(paging);
    CloseHandle(file);
    DeleteFileA(path);
    return 0;
}

static void round1410(const char *program) {
    HMODULE k32 = GetModuleHandleA("kernel32.dll"), ntdll = GetModuleHandleA("ntdll.dll");
    mapped_w = (mapped_w_fn)GetProcAddress(k32, "K32GetMappedFileNameW");
    mapped_a = (mapped_a_fn)GetProcAddress(k32, "K32GetMappedFileNameA");
    query_vm = (query_vm_fn)GetProcAddress(ntdll, "NtQueryVirtualMemory");
    if (!mapped_w || !mapped_a || !query_vm) {
        printf("mapped1410: functions missing\n");
        return;
    }
    /* What each drive letter names. */
    printf("mapped1410 dosdevice:");
    static const char *asked[] = {"C:", "c:", "C:\\", "C", "Q:"};
    for (int i = 0; i < 5; i++) {
        wchar_t w[300], wide_name[8];
        char a[300];
        MultiByteToWideChar(CP_ACP, 0, asked[i], -1, wide_name, 8);
        wmemset(w, 0x2A, 300);
        SetLastError(0);
        DWORD n = QueryDosDeviceW(wide_name, w, 300);
        DWORD e = GetLastError();
        printf("; %s w %s%lu err %lu", asked[i], n ? "len+" : "", n ? n - (DWORD)wcslen(w) : 0, e);
        if (n) {
            wchar_t digits[300];
            int shaped = swscanf(w, L"\\Device\\HarddiskVolume%[0-9]", digits) == 1;
            printf(" %s second-nul %d", shaped ? "\\Device\\HarddiskVolume<N>" : "other", w[wcslen(w) + 1] == 0);
        }
        memset(a, 0x2A, sizeof a);
        SetLastError(0);
        n = QueryDosDeviceA(asked[i], a, 300);
        printf(" a %s%lu err %lu", n ? "len+" : "", n ? n - (DWORD)strlen(a) : 0, GetLastError());
    }
    {
        wchar_t w[300];
        DWORD full = QueryDosDeviceW(L"C:", w, 300);
        DWORD tries[] = {0, 1, full - 2, full - 1, full};
        for (int i = 0; i < 5; i++) {
            wmemset(w, 0x2A, 300);
            SetLastError(0);
            DWORD n = QueryDosDeviceW(L"C:", w, tries[i]);
            DWORD e = GetLastError();
            int written = 0;
            while (written < 300 && w[written] != 0x2A) written++;
            printf("; C: size %s%ld w %lu err %lu written %s%d", i < 2 ? "" : "full", (long)tries[i] - (long)(i < 2 ? 0 : full), n, e, i < 2 ? "" : "full",
                   written - (int)(i < 2 ? 0 : full));
        }
    }
    printf("\n");

    wchar_t exe[MAX_PATH], k32_path[MAX_PATH], ntdll_path[MAX_PATH];
    GetModuleFileNameW(NULL, exe, MAX_PATH);
    GetModuleFileNameW(k32, k32_path, MAX_PATH);
    GetModuleFileNameW(ntdll, ntdll_path, MAX_PATH);
    BYTE *base = (BYTE *)GetModuleHandleW(NULL);
    IMAGE_NT_HEADERS *headers = (IMAGE_NT_HEADERS *)(base + ((IMAGE_DOS_HEADER *)base)->e_lfanew);
    DWORD image_size = headers->OptionalHeader.SizeOfImage;
    static int data_word = 1;
    HANDLE me = GetCurrentProcess();
    printf("mapped1410 image:");
    names1410("base", me, base, exe);
    names1410("code", me, base + headers->OptionalHeader.AddressOfEntryPoint, exe);
    names1410("data", me, &data_word, exe);
    names1410("last", me, base + image_size - 1, exe);
    names1410("past", me, base + image_size, exe);
    names1410("kernel32", me, k32, NULL);
    names1410("kernel32 code", me, (BYTE *)GetProcAddress(k32, "GetTickCount"), NULL);
    names1410("ntdll", me, ntdll, NULL);
    printf("; w32 kernel32 %s", wcsstr(k32_path, L"\\") ? "" : "no-slash");
    printf("\n");

    wchar_t path[MAX_PATH];
    GetTempPathW(MAX_PATH, path);
    wcscat(path, L"view1410.bin");
    wchar_t long_path[MAX_PATH];
    GetLongPathNameW(path, long_path, MAX_PATH);
    HANDLE file = CreateFileW(path, GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    static char bytes[0x30000];
    DWORD written;
    WriteFile(file, bytes, sizeof bytes, &written, NULL);
    GetLongPathNameW(path, long_path, MAX_PATH);
    HANDLE mapping = CreateFileMappingW(file, NULL, PAGE_READWRITE, 0, 0, NULL);
    BYTE *v = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
    BYTE *at_offset = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0x10000, 0x10000);
    HANDLE paging = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 0x10000, NULL);
    BYTE *pv = MapViewOfFile(paging, FILE_MAP_READ, 0, 0, 0);
    HANDLE named = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 0x10000, L"Local\\view1410named");
    BYTE *nv = MapViewOfFile(named, FILE_MAP_READ, 0, 0, 0);
    BYTE *private_memory = VirtualAlloc(NULL, 0x1000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    BYTE *reserved = VirtualAlloc(NULL, 0x10000, MEM_RESERVE, PAGE_NOACCESS);
    char *heap = malloc(64);
    int local = 0;
    BYTE *free_at = (BYTE *)free_address(0x10000);
    printf("mapped1410 views:");
    names1410("file base", me, v, long_path);
    names1410("file mid", me, v + 0x8010, long_path);
    names1410("file last", me, v + 0x2FFFF, long_path);
    names1410("file offset", me, at_offset, long_path);
    names1410("file offset mid", me, at_offset + 0x1234, long_path);
    names1410("paging", me, pv, NULL);
    names1410("named paging", me, nv, NULL);
    names1410("private", me, private_memory, NULL);
    names1410("reserved", me, reserved, NULL);
    names1410("heap", me, heap, NULL);
    names1410("stack", me, &local, NULL);
    names1410("free", me, free_at, NULL);
    names1410("null", me, NULL, NULL);
    names1410("top", me, (void *)(~(ULONG_PTR)0 - 0xFFFF), NULL);
    names1410("invalid handle", NULL, v, long_path);
    names1410("bad handle", (HANDLE)(ULONG_PTR)0x1234, v, long_path);
    printf("\n");
    sizes1410("file", v);
    sizes1410("image", base);
    free(heap);

    /* Another process: a child of this program. */
    HANDLE shared = CreateFileMappingA(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 0x100, "Local\\view1410sh");
    HANDLE ready = CreateEventA(NULL, TRUE, FALSE, "Local\\view1410ready");
    HANDLE quit = CreateEventA(NULL, TRUE, FALSE, "Local\\view1410quit");
    void **slots = MapViewOfFile(shared, FILE_MAP_READ, 0, 0, 0x100);
    char command[MAX_PATH + 32];
    char self[MAX_PATH];
    GetModuleFileNameA(NULL, self, MAX_PATH);
    (void)program;
    sprintf(command, "\"%s\" child1410", self);
    STARTUPINFOA startup = {sizeof startup};
    PROCESS_INFORMATION child;
    printf("mapped1410 other:");
    if (!CreateProcessA(NULL, command, NULL, NULL, FALSE, 0, NULL, NULL, &startup, &child) || WaitForSingleObject(ready, 30000) != WAIT_OBJECT_0) {
        printf(" child err %lu\n", GetLastError());
        return;
    }
    wchar_t child_temp[MAX_PATH], child_file[MAX_PATH];
    GetTempPathW(MAX_PATH, child_temp);
    wcscat(child_temp, L"view1410c.bin");
    GetLongPathNameW(child_temp, child_file, MAX_PATH);
    printf(" same-image-base %d", slots[2] == (void *)base);
    names1410("image", child.hProcess, slots[2], exe);
    names1410("image code", child.hProcess, (BYTE *)slots[2] + headers->OptionalHeader.AddressOfEntryPoint, exe);
    names1410("kernel32", child.hProcess, k32, NULL);
    names1410("file", child.hProcess, slots[0], child_file);
    names1410("file mid", child.hProcess, (BYTE *)slots[0] + 0x8010, child_file);
    names1410("paging", child.hProcess, slots[3], NULL);
    names1410("private", child.hProcess, slots[1], NULL);
    names1410("free", child.hProcess, free_at, NULL);
    static const struct {
        const char *name;
        DWORD rights;
    } handles[] = {
        {"limited", PROCESS_QUERY_LIMITED_INFORMATION},
        {"query", PROCESS_QUERY_INFORMATION},
        {"vm-read", PROCESS_VM_READ},
        {"query+vm-read", PROCESS_QUERY_INFORMATION | PROCESS_VM_READ},
        {"synchronize", SYNCHRONIZE},
    };
    for (int i = 0; i < 5; i++) {
        HANDLE h = OpenProcess(handles[i].rights, FALSE, child.dwProcessId);
        char label[64];
        sprintf(label, "%s image", handles[i].name);
        names1410(label, h, slots[2], exe);
        sprintf(label, "%s file", handles[i].name);
        names1410(label, h, slots[0], child_file);
        CloseHandle(h);
    }
    SetEvent(quit);
    WaitForSingleObject(child.hProcess, 30000);
    DWORD code = 0;
    GetExitCodeProcess(child.hProcess, &code);
    names1410("exited image", child.hProcess, slots[2], exe);
    printf("; child exit %lu\n", code);
    CloseHandle(child.hProcess);
    CloseHandle(child.hThread);
    UnmapViewOfFile(slots);
    CloseHandle(shared);
    CloseHandle(ready);
    CloseHandle(quit);
    UnmapViewOfFile(v);
    UnmapViewOfFile(at_offset);
    UnmapViewOfFile(pv);
    UnmapViewOfFile(nv);
    CloseHandle(mapping);
    CloseHandle(paging);
    CloseHandle(named);
    VirtualFree(private_memory, 0, MEM_RELEASE);
    VirtualFree(reserved, 0, MEM_RELEASE);
    CloseHandle(file);
    DeleteFileW(path);
}

/* ── Round #1527: QueryDosDevice with no name, and the A form ───────────
 * The list of every MS-DOS device name is printed as shapes only (the
 * count, which drive letters and which standard names it holds), never
 * the raw list: it names the runner's hardware. */
#define LIST1527 65536

static const char *standard1527[] = {"NUL", "CON", "PRN", "AUX", "COM1", "LPT1", "PIPE", "MAILSLOT", "UNC", "GLOBALROOT", "PhysicalDrive0", "C:"};

/* Characters written: up to the last one that is not the fill. */
static int written_w(const wchar_t *w, int size) {
    int n = size;
    while (n > 0 && w[n - 1] == 0x2A2A) n--;
    return n;
}

static int written_a(const char *a, int size) {
    int n = size;
    while (n > 0 && a[n - 1] == 0x2A) n--;
    return n;
}

/* A count of characters: 0, or against the whole list's. */
static const char *rel1527(char *text, long n, long full) {
    if (n == 0 || full == 0) sprintf(text, "%ld", n);
    else sprintf(text, "full%+ld", n - full);
    return text;
}

static int names_of(const wchar_t *list, wchar_t names[][64], int max) {
    int count = 0;
    while (*list && count < max) {
        wcsncpy(names[count], list, 63);
        names[count][63] = 0;
        count++;
        list += wcslen(list) + 1;
    }
    return count;
}

static void target1527(const char *label, const wchar_t *name) {
    wchar_t w[1024];
    SetLastError(0);
    DWORD n = QueryDosDeviceW(name, w, 1024);
    if (!n) {
        printf("; %s err %lu", label, GetLastError());
        return;
    }
    int targets = 0;
    for (wchar_t *t = w; *t; t += wcslen(t) + 1) targets++;
    wchar_t digits[64];
    if (swscanf(w, L"\\Device\\HarddiskVolume%[0-9]", digits) == 1)
        printf("; %s \\Device\\HarddiskVolume<N> targets %d len+%lu", label, targets, n - (DWORD)wcslen(w));
    else if (swscanf(w, L"\\Device\\Harddisk%[0-9]\\DR%[0-9]", digits, digits) == 2)
        printf("; %s \\Device\\Harddisk<N>\\DR<N> targets %d len+%lu", label, targets, n - (DWORD)wcslen(w));
    else if (wcsncmp(w, L"\\Device\\HarddiskVolume", 22) == 0)
        printf("; %s \\Device\\HarddiskVolume? targets %d len+%lu", label, targets, n - (DWORD)wcslen(w));
    else
        printf("; %s %ls targets %d len+%lu", label, w, targets, n - (DWORD)wcslen(w));
}

static void round1527(void) {
    static wchar_t list[LIST1527], other[LIST1527];
    static char alist[LIST1527];
    static wchar_t names[2048][64];
    SetLastError(0);
    DWORD full = QueryDosDeviceW(NULL, list, LIST1527);
    DWORD e = GetLastError();
    int count = names_of(list, names, 2048);
    printf("dosdevices1527 list:; w full %s err %lu; names %s; ends-double-nul %d", full ? "ok" : "0", e, count >= 20 ? "20+" : "few", full >= 2 && list[full - 1] == 0 && list[full - 2] == 0);
    int is_len = 0, total = 0;
    for (int i = 0; i < count; i++) total += (int)wcslen(names[i]) + 1;
    is_len = (total + 1 == (int)full);
    printf("; return=sum-of-names+1 %d", is_len);
    DWORD drives = GetLogicalDrives();
    printf("; drives:");
    for (int l = 0; l < 26; l++) {
        wchar_t drive[3] = {(wchar_t)(L'A' + l), L':', 0};
        int listed = 0;
        for (int i = 0; i < count; i++) listed |= wcscmp(names[i], drive) == 0;
        int has = (drives >> l) & 1;
        if (has || listed) printf(" %c has %d listed %d", 'A' + l, has, listed);
    }
    printf("; standard:");
    for (int i = 0; i < 12; i++) {
        wchar_t w[32];
        MultiByteToWideChar(CP_ACP, 0, standard1527[i], -1, w, 32);
        int listed = 0;
        for (int j = 0; j < count; j++) listed |= wcscmp(names[j], w) == 0;
        printf(" %s %s", standard1527[i], listed ? "yes" : "no");
    }
    int volumes = 0, failing = 0, upper = 0, others = 0;
    for (int i = 0; i < count; i++) {
        if (wcsncmp(names[i], L"Volume{", 7) == 0) volumes++;
        wchar_t t[1024];
        if (!QueryDosDeviceW(names[i], t, 1024)) failing++;
        if (wcscmp(names[i], L"NUL") == 0 || wcscmp(names[i], L"CON") == 0) upper++;
        if (wcslen(names[i]) == 2 && names[i][1] == L':') continue;
        others++;
    }
    printf(" Volume{GUID} %s; each-alone-fails %d; has-nonletter-names %d", volumes ? "yes" : "no", failing, others > 0);
    (void)upper;
    printf("\n");

    /* NULL name and buffers of several sizes. */
    DWORD tries[] = {0, 1, 2, 3, full - 3, full - 2, full - 1, full, full + 1, full + 100};
    printf("dosdevices1527 sizes w:");
    for (int i = 0; i < 10; i++) {
        wmemset(other, 0x2A2A, LIST1527);
        SetLastError(0);
        DWORD n = QueryDosDeviceW(NULL, other, tries[i]);
        DWORD er = GetLastError();
        int w = written_w(other, LIST1527);
        int whole = 0;
        while (whole < w && other[whole]) {
            whole += (int)wcslen(other + whole) + 1;
        }
        int complete_names = 0;
        for (int k = 0; k < w; k++) complete_names += other[k] == 0 && k > 0 && other[k - 1] != 0;
        char rel[32];
        printf("; size %s%ld ret %s%ld err %lu written %s nuls-at-end %d complete-names %d/%d", i < 4 ? "" : "full", (long)tries[i] - (long)(i < 4 ? 0 : full),
               n == full ? "full" : "", n == full ? 0L : (long)n, er, rel1527(rel, w, full),
               w >= 2 && other[w - 1] == 0 && other[w - 2] == 0, complete_names, count);
    }
    printf("\n");

    SetLastError(0);
    DWORD afull = QueryDosDeviceA(NULL, alist, LIST1527);
    DWORD ae = GetLastError();
    wchar_t wide[LIST1527];
    int same = 0;
    if (afull) {
        MultiByteToWideChar(CP_ACP, 0, alist, afull, wide, LIST1527);
        same = afull == full && memcmp(wide, list, full * sizeof(wchar_t)) == 0;
    }
    printf("dosdevices1527 sizes a: full %s err %lu; same-as-w %d", afull ? "ok" : "0", ae, same);
    DWORD atries[] = {0, 1, 2, 3, afull - 3, afull - 2, afull - 1, afull, afull + 1, afull + 100};
    for (int i = 0; i < 10; i++) {
        memset(alist, 0x2A, LIST1527);
        SetLastError(0);
        DWORD n = QueryDosDeviceA(NULL, alist, atries[i]);
        DWORD er = GetLastError();
        int w = written_a(alist, LIST1527);
        int complete_names = 0;
        for (int k = 0; k < w; k++) complete_names += alist[k] == 0 && k > 0 && alist[k - 1] != 0;
        char rel[32];
        printf("; size %s%ld ret %s%ld err %lu written %s nuls-at-end %d complete-names %d/%d", i < 4 ? "" : "full", (long)atries[i] - (long)(i < 4 ? 0 : afull),
               n == afull ? "full" : "", n == afull ? 0L : (long)n, er, rel1527(rel, w, afull),
               w >= 2 && alist[w - 1] == 0 && alist[w - 2] == 0, complete_names, count);
    }
    printf("\n");

    /* Partial buffers: what is written, against the full list. */
    {
        int last = (int)wcslen(names[count - 1]);
        printf("dosdevices1527 partial:; names longer than 63: %d; last name length %d; first name length %d", total + 1 != (int)full, last, (int)wcslen(names[0]));
        DWORD wsizes[] = {5, 20, 100, 1000, full / 2, full - 200, full - 130, full - 126, full - 125, full - 124, full - 123, full - 122};
        for (int i = 0; i < 12; i++) {
            wmemset(other, 0x2A2A, LIST1527);
            SetLastError(0);
            DWORD n = QueryDosDeviceW(NULL, other, wsizes[i]);
            DWORD er = GetLastError();
            int w = written_w(other, LIST1527);
            int nuls = 0;
            for (int k = 0; k < w; k++) nuls += other[k] == 0;
            char rel[32];
            printf("; w size %s%ld ret %lu err %lu written %s prefix-of-list %d nuls %d ends-nul %d", i < 4 ? "" : (i < 5 ? "half" : "full"),
                   (long)wsizes[i] - (long)(i < 4 ? 0 : (i < 5 ? full / 2 : full)), n, er, rel1527(rel, i < 5 ? w : w, i < 5 ? 0 : full),
                   memcmp(other, list, w * sizeof(wchar_t)) == 0, nuls, w > 0 && other[w - 1] == 0);
        }
        DWORD asizes[] = {5, 20, 100, 1000, afull / 2, afull - 200, afull - 130, afull - 126, afull - 125, afull - 124, afull - 123, afull - 122};
        for (int i = 0; i < 12; i++) {
            memset(alist, 0x2A, LIST1527);
            SetLastError(0);
            DWORD n = QueryDosDeviceA(NULL, alist, asizes[i]);
            DWORD er = GetLastError();
            int w = written_a(alist, LIST1527);
            int nuls = 0;
            for (int k = 0; k < w; k++) nuls += alist[k] == 0;
            char *whole = malloc(afull);
            QueryDosDeviceA(NULL, whole, afull);
            char rel[32];
            printf("; a size %s%ld ret %lu err %lu written %s prefix-of-list %d nuls %d ends-nul %d", i < 4 ? "" : (i < 5 ? "half" : "full"),
                   (long)asizes[i] - (long)(i < 4 ? 0 : (i < 5 ? afull / 2 : afull)), n, er, rel1527(rel, w, afull),
                   memcmp(alist, whole, w) == 0, nuls, w > 0 && alist[w - 1] == 0);
            free(whole);
        }
        printf("\n");
    }

    /* Each name asked alone, W and A, with short buffers. */
    printf("dosdevices1527 named:");
    static const char *asked[] = {"C:", "c:", "C:\\", "C", "Q:", "NUL", "nul", "PIPE"};
    for (int i = 0; i < 8; i++) {
        wchar_t w[300], wide_name[16];
        char a[300];
        MultiByteToWideChar(CP_ACP, 0, asked[i], -1, wide_name, 16);
        SetLastError(0);
        DWORD wf = QueryDosDeviceW(wide_name, w, 300);
        DWORD wfe = GetLastError();
        SetLastError(0);
        DWORD af = QueryDosDeviceA(asked[i], a, 300);
        DWORD afe = GetLastError();
        printf("; %s full w %lu err %lu a %lu err %lu", asked[i], wf, wfe, af, afe);
        if (!wf) continue;
        DWORD ts[] = {0, 1, wf - 2, wf - 1};
        for (int t = 0; t < 4; t++) {
            wmemset(w, 0x2A2A, 300);
            SetLastError(0);
            DWORD n = QueryDosDeviceW(wide_name, w, ts[t]);
            DWORD er = GetLastError();
            int ww = written_w(w, 300);
            memset(a, 0x2A, sizeof a);
            SetLastError(0);
            DWORD an = QueryDosDeviceA(asked[i], a, ts[t]);
            DWORD aer = GetLastError();
            int aw = written_a(a, 300);
            printf("; %s size %s%ld w %lu err %lu written %s%ld a %lu err %lu written %s%ld", asked[i], t < 2 ? "" : "full", (long)ts[t] - (long)(t < 2 ? 0 : wf), n, er,
                   t < 2 ? "" : "full", (long)ww - (long)(t < 2 ? 0 : wf), an, aer, t < 2 ? "" : "full", (long)aw - (long)(t < 2 ? 0 : wf));
        }
    }
    printf("\n");

    /* What the standard names are. */
    printf("dosdevices1527 targets:");
    static const wchar_t *fixed[] = {L"NUL", L"CON", L"PRN", L"AUX", L"COM1", L"LPT1", L"PIPE", L"MAILSLOT", L"UNC", L"GLOBALROOT", L"PhysicalDrive0", L"C:", L"CONIN$", L"CONOUT$", L"COM2", L"LPT2", L"SystemRoot", L"Global", L"Local"};
    for (int i = 0; i < 19; i++) {
        char label[32];
        wcstombs(label, fixed[i], sizeof label);
        target1527(label, fixed[i]);
    }
    for (int i = 0; i < count; i++) {
        if (wcsncmp(names[i], L"Volume{", 7) == 0) {
            target1527("Volume{GUID}", names[i]);
            break;
        }
    }
    printf("\n");
}
