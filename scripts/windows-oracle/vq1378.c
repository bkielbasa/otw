/* What VirtualQuery, VirtualQueryEx and NtQueryVirtualMemory say of a view
 * of a file mapping, and what VirtualProtect, VirtualAlloc and VirtualFree
 * do with one, measured for #1378.
 *
 * Every line is `SCENARIO: ...` with `; `-separated parts. A query part is
 *
 *   LABEL b+0xOFF a=view ap 0xAP size 0xSIZE state 0xSTATE prot 0xPROT type 0xTYPE
 *
 * (BaseAddress as an offset from the view, AllocationBase as `view`, `0` or
 * `other`, then the rest of MEMORY_BASIC_INFORMATION), or for free memory
 * `LABEL b+0xOFF a=0 free prot 0xPROT type 0xTYPE` (its size is wherever the
 * next allocation is), or `LABEL err N`.
 *
 * cl /nologo /W3 vq1378.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

typedef LONG NTSTATUS_;
typedef NTSTATUS_ (NTAPI *map_fn)(HANDLE, HANDLE, PVOID *, ULONG_PTR, SIZE_T, PLARGE_INTEGER, PSIZE_T, DWORD, ULONG, ULONG);
typedef NTSTATUS_ (NTAPI *unmap_fn)(HANDLE, PVOID);
typedef NTSTATUS_ (NTAPI *qvm_fn)(HANDLE, PVOID, int, PVOID, SIZE_T, PSIZE_T);
typedef NTSTATUS_ (NTAPI *pvm_fn)(HANDLE, PVOID *, PSIZE_T, ULONG, PULONG);
typedef DWORD (WINAPI *mapped_name_fn)(HANDLE, LPVOID, LPWSTR, DWORD);

static map_fn map_section;
static unmap_fn unmap_section;
static qvm_fn query_vm;
static pvm_fn protect_vm;
static mapped_name_fn mapped_name;
static HANDLE file;

#define SIZE 0x10000

typedef struct { const char *name; DWORD value; } NAMED;

static const NAMED views[] = {
    {"read", FILE_MAP_READ},
    {"write", FILE_MAP_WRITE},
    {"read|write", FILE_MAP_READ | FILE_MAP_WRITE},
    {"copy", FILE_MAP_COPY},
    {"execute|read", FILE_MAP_EXECUTE | FILE_MAP_READ},
    {"execute", FILE_MAP_EXECUTE},
    {"read|copy", FILE_MAP_READ | FILE_MAP_COPY},
    {"write|copy", FILE_MAP_WRITE | FILE_MAP_COPY},
    {"execute|copy", FILE_MAP_EXECUTE | FILE_MAP_COPY},
    {"execute|write", FILE_MAP_EXECUTE | FILE_MAP_WRITE},
    {"execute|read|write", FILE_MAP_EXECUTE | FILE_MAP_READ | FILE_MAP_WRITE},
    {"all", FILE_MAP_ALL_ACCESS},
    {"none", 0},
};

static const NAMED protects[] = {
    {"readwrite", PAGE_READWRITE},
    {"readonly", PAGE_READONLY},
    {"writecopy", PAGE_WRITECOPY},
    {"execute_readwrite", PAGE_EXECUTE_READWRITE},
    {"execute_read", PAGE_EXECUTE_READ},
    {"execute_writecopy", PAGE_EXECUTE_WRITECOPY},
};

static const DWORD nt_protects[] = {
    PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE, PAGE_WRITECOPY,
    PAGE_EXECUTE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY,
};

/* VirtualProtect's new protections. */
static const DWORD new_protects[] = {
    PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE, PAGE_WRITECOPY,
    PAGE_EXECUTE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY,
    PAGE_READWRITE | PAGE_GUARD, PAGE_READWRITE | PAGE_NOCACHE, PAGE_READWRITE | PAGE_WRITECOMBINE, 0,
};

typedef struct { USHORT Length; USHORT MaximumLength; PWSTR Buffer; } UNI;

static int poke(volatile BYTE *p) {
    __try {
        *p = 1;
        return 1;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0;
    }
}

static BYTE peek(volatile BYTE *p) {
    return *p;
}

static void put(const char *label, BYTE *view, const MEMORY_BASIC_INFORMATION *m) {
    const char *ab = m->AllocationBase == NULL ? "0" : (BYTE *)m->AllocationBase == view ? "view" : "other";
    long long off = (long long)((BYTE *)m->BaseAddress - view);
    printf("; %s b%s0x%llX a=%s", label, off < 0 ? "-" : "+", off < 0 ? -off : off, ab);
    if (m->State == MEM_FREE)
        printf(" free prot 0x%lX type 0x%lX", m->Protect, m->Type);
    else
        printf(" ap 0x%lX size 0x%llX state 0x%lX prot 0x%lX type 0x%lX", m->AllocationProtect,
               (unsigned long long)m->RegionSize, m->State, m->Protect, m->Type);
}

static void q(const char *label, BYTE *view, BYTE *at) {
    MEMORY_BASIC_INFORMATION m;
    memset(&m, 0, sizeof m);
    SetLastError(0);
    if (!VirtualQuery(at, &m, sizeof m)) {
        printf("; %s err %lu", label, GetLastError());
        return;
    }
    put(label, view, &m);
}

static HANDLE make(HANDLE f, DWORD protect, DWORD size) {
    return CreateFileMappingW(f, NULL, protect, 0, size, NULL);
}

static BYTE *nt_map(HANDLE h, DWORD protect, NTSTATUS_ *status) {
    PVOID base = NULL;
    SIZE_T size = 0;
    LARGE_INTEGER offset;
    offset.QuadPart = 0;
    *status = map_section(h, GetCurrentProcess(), &base, 0, 0, &offset, &size, 2 /* ViewUnmap */, 0, protect);
    return *status >= 0 ? (BYTE *)base : NULL;
}

/* Each desired access and NtMapViewOfSection protection on a 64 KiB
 * mapping: the view at its base and in its middle. */
static void matrix(const char *kind, HANDLE f) {
    size_t i, j;
    for (i = 0; i < sizeof protects / sizeof protects[0]; i++) {
        HANDLE h = make(f, protects[i].value, SIZE);
        printf("matrix %s %s", kind, protects[i].name);
        if (!h) {
            printf(": create err %lu\n", GetLastError());
            continue;
        }
        printf(":");
        for (j = 0; j < sizeof views / sizeof views[0]; j++) {
            BYTE *v;
            SetLastError(0);
            v = MapViewOfFile(h, views[j].value, 0, 0, 0);
            if (!v) {
                printf("; %s err %lu", views[j].name, GetLastError());
                continue;
            }
            printf("; %s ok", views[j].name);
            q("base", v, v);
            q("mid", v, v + 0x8000 + 0x10);
            UnmapViewOfFile(v);
        }
        for (j = 0; j < sizeof nt_protects / sizeof nt_protects[0]; j++) {
            NTSTATUS_ s;
            BYTE *v = nt_map(h, nt_protects[j], &s);
            if (!v) {
                printf("; n%02lX 0x%08lX", nt_protects[j], (unsigned long)s);
                continue;
            }
            printf("; n%02lX ok", nt_protects[j]);
            q("base", v, v);
            unmap_section(GetCurrentProcess(), v);
        }
        printf("\n");
        CloseHandle(h);
    }
}

/* A view of part of a mapping, a view shorter than a page multiple, a
 * mapping shorter than one. */
static void parts(const char *kind, HANDLE f) {
    HANDLE h;
    BYTE *v;
    h = make(f, PAGE_READWRITE, 0x30000);
    v = MapViewOfFile(h, FILE_MAP_WRITE, 0, 0x10000, 0x10000);
    printf("offset %s: %s", kind, v ? "ok" : "err");
    if (v) {
        q("base", v, v);
        q("mid", v, v + 0x8000);
        q("last", v, v + 0xF000);
        UnmapViewOfFile(v);
    }
    v = MapViewOfFile(h, FILE_MAP_READ, 0, 0x20000, 0);
    printf("; to the end %s", v ? "ok" : "err");
    if (v) {
        q("base", v, v);
        UnmapViewOfFile(v);
    }
    v = MapViewOfFile(h, FILE_MAP_WRITE, 0, 0, 0x1234);
    printf("; short view %s", v ? "ok" : "err");
    if (v) {
        q("base", v, v);
        q("last byte", v, v + 0x1FFF);
        q("end", v, v + 0x2000);
        UnmapViewOfFile(v);
    }
    printf("\n");
    CloseHandle(h);
    h = make(f, PAGE_READWRITE, 0x1234);
    v = h ? MapViewOfFile(h, FILE_MAP_WRITE, 0, 0, 0) : NULL;
    printf("short mapping %s: %s", kind, v ? "ok" : "err");
    if (v) {
        q("base", v, v);
        q("end", v, v + 0x2000);
        UnmapViewOfFile(v);
    }
    printf("\n");
    if (h) CloseHandle(h);
}

static void alloc(const char *label, BYTE *view, BYTE *at, SIZE_T size, DWORD type, DWORD protect) {
    BYTE *got;
    SetLastError(0);
    got = VirtualAlloc(at, size, type, protect);
    if (got) printf("; %s ok b+0x%llX", label, (unsigned long long)(got - view));
    else printf("; %s err %lu", label, GetLastError());
}

static void vfree(const char *label, BYTE *at, SIZE_T size, DWORD type) {
    SetLastError(0);
    if (VirtualFree(at, size, type)) printf("; %s ok", label);
    else printf("; %s err %lu", label, GetLastError());
}

/* A SEC_RESERVE mapping's view, before and after VirtualAlloc commits in
 * it. */
static void reserve(void) {
    HANDLE h = make(INVALID_HANDLE_VALUE, PAGE_READWRITE | SEC_RESERVE, 0x40000);
    BYTE *v = MapViewOfFile(h, FILE_MAP_WRITE, 0, 0, 0);
    printf("reserve write view: %s", v ? "ok" : "err");
    if (v) {
        q("base", v, v);
        q("in", v, v + 0x10000);
        alloc("commit rw", v, v + 0x10000, 0x2000, MEM_COMMIT, PAGE_READWRITE);
        q("base", v, v);
        q("committed", v, v + 0x10000);
        q("after", v, v + 0x12000);
        alloc("commit ro", v, v + 0x20000, 0x1000, MEM_COMMIT, PAGE_READONLY);
        q("ro", v, v + 0x20000);
        alloc("commit erw", v, v + 0x30000, 0x1000, MEM_COMMIT, PAGE_EXECUTE_READWRITE);
        alloc("commit wc", v, v + 0x31000, 0x1000, MEM_COMMIT, PAGE_WRITECOPY);
        alloc("commit|reserve", v, v + 0x32000, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        alloc("reserve", v, v + 0x33000, 0x1000, MEM_RESERVE, PAGE_READWRITE);
        alloc("commit unaligned", v, v + 0x34010, 0x10, MEM_COMMIT, PAGE_READWRITE);
        q("unaligned", v, v + 0x34000);
        alloc("commit past end", v, v + 0x3F000, 0x2000, MEM_COMMIT, PAGE_READWRITE);
        vfree("decommit", v + 0x10000, 0x1000, MEM_DECOMMIT);
        q("decommitted", v, v + 0x10000);
        q("still", v, v + 0x11000);
        vfree("release", v, 0, MEM_RELEASE);
        UnmapViewOfFile(v);
    }
    printf("\n");
    v = MapViewOfFile(h, FILE_MAP_READ, 0, 0, 0);
    printf("reserve read view: %s", v ? "ok" : "err");
    if (v) {
        q("base", v, v);
        q("committed before", v, v + 0x11000);
        alloc("commit rw", v, v + 0x30000, 0x1000, MEM_COMMIT, PAGE_READWRITE);
        alloc("commit ro", v, v + 0x30000, 0x1000, MEM_COMMIT, PAGE_READONLY);
        q("ro", v, v + 0x30000);
        UnmapViewOfFile(v);
    }
    printf("\n");
    CloseHandle(h);
    h = make(INVALID_HANDLE_VALUE, PAGE_READWRITE, 0x10000);
    v = MapViewOfFile(h, FILE_MAP_WRITE, 0, 0, 0);
    printf("commit write view: %s", v ? "ok" : "err");
    if (v) {
        alloc("commit ro", v, v + 0x1000, 0x1000, MEM_COMMIT, PAGE_READONLY);
        q("page", v, v + 0x1000);
        alloc("commit rw", v, v, 0x1000, MEM_COMMIT, PAGE_READWRITE);
        vfree("decommit", v, 0x1000, MEM_DECOMMIT);
        vfree("release", v, 0, MEM_RELEASE);
        q("base", v, v);
        UnmapViewOfFile(v);
        q("unmapped", v, v);
    }
    printf("\n");
    CloseHandle(h);
}

/* Copy-on-write views, written. */
static void copy(const char *kind, HANDLE f, DWORD protect, DWORD desired) {
    HANDLE h = make(f, protect, SIZE);
    BYTE *v = h ? MapViewOfFile(h, desired, 0, 0, 0) : NULL;
    printf("copy %s 0x%lX 0x%lX: %s", kind, protect, desired, v ? "ok" : "err");
    if (v) {
        q("before", v, v);
        printf("; write %s", poke(v + 0x1000) ? "ok" : "faults");
        q("base", v, v);
        q("written", v, v + 0x1000);
        q("after", v, v + 0x2000);
        printf("; read %u", (unsigned)peek(v + 0x2000));
        q("read", v, v + 0x2000);
        UnmapViewOfFile(v);
    }
    printf("\n");
    if (h) CloseHandle(h);
}

/* VirtualProtect of pages of a view: the region splits. */
static void split(void) {
    HANDLE h = make(INVALID_HANDLE_VALUE, PAGE_READWRITE, SIZE);
    BYTE *v = MapViewOfFile(h, FILE_MAP_WRITE, 0, 0, 0);
    DWORD old = 0;
    printf("split:");
    SetLastError(0);
    if (VirtualProtect(v + 0x1000, 0x2000, PAGE_READONLY, &old)) printf(" protect ok old 0x%lX", old);
    else printf(" protect err %lu", GetLastError());
    q("base", v, v);
    q("protected", v, v + 0x1000);
    q("rest", v, v + 0x3000);
    SetLastError(0);
    if (VirtualProtect(v + 0x1800, 0x10, PAGE_NOACCESS, &old)) printf("; part ok old 0x%lX", old);
    else printf("; part err %lu", GetLastError());
    q("part", v, v + 0x1000);
    q("next", v, v + 0x2000);
    SetLastError(0);
    old = 0;
    if (VirtualProtect(v + 0x800, 0x3000, PAGE_READWRITE, &old)) printf("; across ok old 0x%lX", old);
    else printf("; across err %lu", GetLastError());
    q("base", v, v);
    SetLastError(0);
    if (VirtualProtect(v + 0xF000, 0x2000, PAGE_READONLY, &old)) printf("; past end ok old 0x%lX", old);
    else printf("; past end err %lu", GetLastError());
    q("last", v, v + 0xF000);
    UnmapViewOfFile(v);
    printf("\n");
    CloseHandle(h);
}

/* Which protections VirtualProtect gives a view, by the view's own. */
static void protect_matrix(const char *kind, HANDLE f, DWORD protect, const NAMED *desired, size_t count) {
    size_t i, j;
    HANDLE h = make(f, protect, SIZE);
    for (i = 0; i < count; i++) {
        printf("protect %s 0x%lX %s:", kind, protect, desired[i].name);
        for (j = 0; j < sizeof new_protects / sizeof new_protects[0]; j++) {
            BYTE *v = MapViewOfFile(h, desired[i].value, 0, 0, 0);
            DWORD old = 0;
            MEMORY_BASIC_INFORMATION m;
            if (!v) {
                printf(" map err %lu", GetLastError());
                break;
            }
            SetLastError(0);
            if (VirtualProtect(v, 0x1000, new_protects[j], &old)) {
                memset(&m, 0, sizeof m);
                VirtualQuery(v, &m, sizeof m);
                printf("; 0x%lX ok old 0x%lX now 0x%lX ap 0x%lX", new_protects[j], old, m.Protect, m.AllocationProtect);
            } else {
                DWORD error = GetLastError();
                PVOID base = v;
                SIZE_T size = 0x1000;
                ULONG nold = 0;
                NTSTATUS_ s = protect_vm(GetCurrentProcess(), &base, &size, new_protects[j], &nold);
                printf("; 0x%lX err %lu nt 0x%08lX", new_protects[j], error, (unsigned long)s);
            }
            UnmapViewOfFile(v);
        }
        printf("\n");
    }
    CloseHandle(h);
}

/* The last part of an NT path. */
static const wchar_t *tail(const wchar_t *path, size_t chars) {
    static wchar_t buf[512];
    const wchar_t *slash;
    if (chars >= 511) chars = 511;
    wmemcpy(buf, path, chars);
    buf[chars] = 0;
    slash = wcsrchr(buf, L'\\');
    return slash ? slash + 1 : buf;
}

static void name_of(const char *label, void *at, SIZE_T length) {
    static BYTE buf[0x1000];
    SIZE_T got = 0x5555;
    NTSTATUS_ s;
    UNI *u = (UNI *)buf;
    memset(buf, 0xCC, sizeof buf);
    s = query_vm(GetCurrentProcess(), at, 2 /* MemoryMappedFilenameInformation */, buf, length, &got);
    printf("; %s 0x%08lX", label, (unsigned long)s);
    if (s == 0 && (BYTE *)u->Buffer == buf + sizeof(UNI)) {
        size_t room = (sizeof buf - sizeof(UNI)) / 2;
        printf(" device %d name %ls nul %d max-length %d returned-head-max %lld", wcsncmp(u->Buffer, L"\\Device\\", 8) == 0,
               tail(u->Buffer, u->Length / 2), u->Length == 2 * wcsnlen(u->Buffer, room), (int)(u->MaximumLength - u->Length),
               (long long)got - (long long)sizeof(UNI) - u->MaximumLength);
    } else if (s == 0) {
        printf(" buffer elsewhere");
    } else if (got == 0x5555) {
        printf(" returned untouched");
    } else {
        printf(" returned %lld", (long long)got);
    }
}

static void mapped(const char *label, void *at, DWORD chars) {
    static wchar_t buf[512];
    DWORD n;
    wmemset(buf, 0x2A, 512);
    SetLastError(0);
    n = mapped_name(GetCurrentProcess(), at, buf, chars);
    printf("; %s %lu err %lu", label, n, GetLastError());
    if (n) printf(" name %ls nul %d", tail(buf, n < 511 ? n : 511), n < 512 && buf[n] == 0);
}

static void names(HANDLE f) {
    HANDLE h = make(f, PAGE_READWRITE, SIZE);
    BYTE *v = MapViewOfFile(h, FILE_MAP_READ, 0, 0, 0);
    HANDLE p = make(INVALID_HANDLE_VALUE, PAGE_READWRITE, SIZE);
    BYTE *pv = MapViewOfFile(p, FILE_MAP_READ, 0, 0, 0);
    void *heap = malloc(64);
    printf("names:");
    name_of("file base", v, 0x1000);
    name_of("file mid", v + 0x8010, 0x1000);
    name_of("file head only", v, sizeof(UNI));
    name_of("file short", v, sizeof(UNI) + 8);
    name_of("file none", v, 0);
    name_of("paging", pv, 0x1000);
    name_of("heap", heap, 0x1000);
    name_of("image", GetModuleHandleW(NULL), 0x1000);
    mapped("mapped file", v, 512);
    mapped("mapped file short", v, 5);
    mapped("mapped paging", pv, 512);
    mapped("mapped heap", heap, 512);
    mapped("mapped image", GetModuleHandleW(NULL), 512);
    UnmapViewOfFile(pv);
    name_of("unmapped", pv, 0x1000);
    UnmapViewOfFile(v);
    printf("\n");
    free(heap);
    CloseHandle(h);
    CloseHandle(p);
}

/* VirtualQueryEx and NtQueryVirtualMemory's MemoryBasicInformation. */
static void others(void) {
    HANDLE h = make(INVALID_HANDLE_VALUE, PAGE_READWRITE, SIZE);
    BYTE *v = MapViewOfFile(h, FILE_MAP_READ, 0, 0, 0);
    MEMORY_BASIC_INFORMATION m;
    SIZE_T got = 0;
    NTSTATUS_ s;
    printf("others:");
    memset(&m, 0, sizeof m);
    if (VirtualQueryEx(GetCurrentProcess(), v + 0x10, &m, sizeof m)) put("ex", v, &m);
    else printf("; ex err %lu", GetLastError());
    memset(&m, 0, sizeof m);
    s = query_vm(GetCurrentProcess(), v + 0x10, 0, &m, sizeof m, &got);
    printf("; nt 0x%08lX returned-size %lld", (unsigned long)s, (long long)got - (long long)sizeof m);
    put("nt", v, &m);
    UnmapViewOfFile(v);
    printf("\n");
    CloseHandle(h);
}

/* A SEC_IMAGE view of this program's file: each section. */
static void image(void) {
    wchar_t path[MAX_PATH];
    HANDLE f, h;
    BYTE *v;
    IMAGE_NT_HEADERS *nt;
    IMAGE_SECTION_HEADER *s;
    WORD i;
    DWORD old;
    GetModuleFileNameW(NULL, path, MAX_PATH);
    f = CreateFileW(path, GENERIC_READ | GENERIC_EXECUTE, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    h = CreateFileMappingW(f, NULL, PAGE_READONLY | SEC_IMAGE, 0, 0, NULL);
    v = h ? MapViewOfFile(h, FILE_MAP_READ, 0, 0, 0) : NULL;
    printf("image: %s", v ? "ok" : "err");
    if (!v) {
        printf(" %lu\n", GetLastError());
        return;
    }
    nt = (IMAGE_NT_HEADERS *)(v + ((IMAGE_DOS_HEADER *)v)->e_lfanew);
    s = IMAGE_FIRST_SECTION(nt);
    q("headers", v, v);
    for (i = 0; i < nt->FileHeader.NumberOfSections; i++) {
        char label[64];
        _snprintf(label, sizeof label, "section %.8s 0x%08lX pages 0x%lX", s[i].Name, s[i].Characteristics,
                  (s[i].Misc.VirtualSize + 0xFFF) & ~0xFFFu);
        q(label, v, v + s[i].VirtualAddress);
    }
    q("end", v, v + nt->OptionalHeader.SizeOfImage);
    SetLastError(0);
    old = 0;
    if (VirtualProtect(v + s[0].VirtualAddress, 0x1000, PAGE_READWRITE, &old)) printf("; protect rw ok old 0x%lX", old);
    else printf("; protect rw err %lu", GetLastError());
    q("protected", v, v + s[0].VirtualAddress);
    SetLastError(0);
    if (VirtualProtect(v + s[0].VirtualAddress, 0x1000, PAGE_EXECUTE_READWRITE, &old)) printf("; protect erw ok old 0x%lX", old);
    else printf("; protect erw err %lu", GetLastError());
    q("protected", v, v + s[0].VirtualAddress);
    UnmapViewOfFile(v);
    q("unmapped", v, v);
    printf("\n");
    CloseHandle(h);
    CloseHandle(f);
}

int main(void) {
    HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
    HMODULE k32 = GetModuleHandleW(L"kernel32.dll");
    static const NAMED rw_views[] = {
        {"read", FILE_MAP_READ}, {"write", FILE_MAP_WRITE}, {"copy", FILE_MAP_COPY}, {"none", 0},
    };
    static const NAMED erw_views[] = {
        {"execute|read", FILE_MAP_EXECUTE | FILE_MAP_READ}, {"execute|write", FILE_MAP_EXECUTE | FILE_MAP_WRITE},
        {"execute|copy", FILE_MAP_EXECUTE | FILE_MAP_COPY}, {"read", FILE_MAP_READ},
    };
    static const NAMED ro_views[] = {
        {"read", FILE_MAP_READ}, {"copy", FILE_MAP_COPY}, {"execute|read", FILE_MAP_EXECUTE | FILE_MAP_READ},
    };
    static BYTE zeros[0x30000];
    DWORD written;
    setvbuf(stdout, NULL, _IONBF, 0);
    map_section = (map_fn)GetProcAddress(ntdll, "NtMapViewOfSection");
    unmap_section = (unmap_fn)GetProcAddress(ntdll, "NtUnmapViewOfSection");
    query_vm = (qvm_fn)GetProcAddress(ntdll, "NtQueryVirtualMemory");
    protect_vm = (pvm_fn)GetProcAddress(ntdll, "NtProtectVirtualMemory");
    mapped_name = (mapped_name_fn)GetProcAddress(k32, "K32GetMappedFileNameW");
    file = CreateFileW(L"vq1378.bin", GENERIC_READ | GENERIC_WRITE | GENERIC_EXECUTE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL,
                       CREATE_ALWAYS, 0, NULL);
    WriteFile(file, zeros, sizeof zeros, &written, NULL);
    matrix("paging", INVALID_HANDLE_VALUE);
    matrix("file", file);
    parts("paging", INVALID_HANDLE_VALUE);
    parts("file", file);
    reserve();
    copy("paging", INVALID_HANDLE_VALUE, PAGE_READWRITE, FILE_MAP_COPY);
    copy("paging", INVALID_HANDLE_VALUE, PAGE_EXECUTE_READWRITE, FILE_MAP_COPY | FILE_MAP_EXECUTE);
    copy("paging", INVALID_HANDLE_VALUE, PAGE_READONLY, FILE_MAP_READ);
    copy("file", file, PAGE_READWRITE, FILE_MAP_COPY);
    copy("file", file, PAGE_WRITECOPY, FILE_MAP_COPY);
    split();
    protect_matrix("paging", INVALID_HANDLE_VALUE, PAGE_READWRITE, rw_views, 4);
    protect_matrix("paging", INVALID_HANDLE_VALUE, PAGE_EXECUTE_READWRITE, erw_views, 4);
    protect_matrix("file", file, PAGE_READONLY, ro_views, 2);
    protect_matrix("file", file, PAGE_EXECUTE_READ, ro_views, 3);
    names(file);
    others();
    image();
    CloseHandle(file);
    DeleteFileW(L"vq1378.bin");
    return 0;
}
