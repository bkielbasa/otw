/* What access a file mapping (section) handle is granted and what each
 * right lets it do, measured for #1368.
 *
 * Mappings of 64 KiB: in the paging file (named and not) and of a file
 * (opened for read, write and execute), each made PAGE_READWRITE,
 * PAGE_READONLY, PAGE_WRITECOPY, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_READ
 * and PAGE_EXECUTE_WRITECOPY. Handles to
 * each: CreateFileMapping's, OpenFileMapping's with each right (named
 * ones), DuplicateHandle's with each right and with DUPLICATE_SAME_ACCESS.
 * One line per handle:
 *
 *   MAPPING | HANDLE: open ok (or open err N), granted 0xMASK
 *   (NtQueryObject's ObjectBasicInformation); then for each desired access
 *   of MapViewOfFile `ACCESS ok 0xPROTECT` (VirtualQuery's Protect of the
 *   view) or `ACCESS err N`; `dib ok` or `dib err N` (CreateDIBSection,
 *   16x16 32 bpp at offset 0); for each page protection of
 *   NtMapViewOfSection `nPROTECT ok 0xPROTECT` or `nPROTECT 0xSTATUS`.
 *
 * GetLastError is set to 0 before each call.
 *
 * cl /nologo /W3 map1368.c gdi32.lib */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <string.h>

typedef LONG NTSTATUS_;
typedef NTSTATUS_ (NTAPI *query_fn)(HANDLE, ULONG, PVOID, ULONG, PULONG);
typedef NTSTATUS_ (NTAPI *map_fn)(HANDLE, HANDLE, PVOID *, ULONG_PTR, SIZE_T, PLARGE_INTEGER, PSIZE_T, DWORD, ULONG, ULONG);
typedef NTSTATUS_ (NTAPI *unmap_fn)(HANDLE, PVOID);

static query_fn query_object;
static map_fn map_section;
static unmap_fn unmap_section;

#define SIZE 0x10000

typedef struct { const char *name; DWORD mask; } RIGHT;

static const RIGHT rights[] = {
    {"none", 0},
    {"read", FILE_MAP_READ},
    {"write", FILE_MAP_WRITE},
    {"query", SECTION_QUERY}, /* == FILE_MAP_COPY */
    {"execute", SECTION_MAP_EXECUTE},
    {"execute|read", FILE_MAP_EXECUTE | FILE_MAP_READ},
    {"explicit execute", FILE_MAP_EXECUTE},
    {"read|write", FILE_MAP_READ | FILE_MAP_WRITE},
    {"copy|read", FILE_MAP_COPY | FILE_MAP_READ},
    {"all", FILE_MAP_ALL_ACCESS},
    {"generic read", GENERIC_READ},
    {"generic write", GENERIC_WRITE},
    {"generic execute", GENERIC_EXECUTE},
    {"generic all", GENERIC_ALL},
    {"maximum allowed", MAXIMUM_ALLOWED},
};

static const RIGHT views[] = {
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

static const DWORD protections[] = {
    PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE, PAGE_WRITECOPY,
    PAGE_EXECUTE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY,
};

static void line(const char *mapping, const char *what, HANDLE h, DWORD open_error) {
    ULONG info[16];
    ULONG got = 0;
    NTSTATUS_ s;
    size_t i;
    BITMAPINFO bmi;
    void *bits;
    HBITMAP bm;
    printf("%s | %s: ", mapping, what);
    if (!h) {
        printf("open err %lu\n", open_error);
        return;
    }
    memset(info, 0, sizeof info);
    s = query_object(h, 0, info, 56, &got);
    if (s == 0) printf("open ok, granted 0x%08lX", info[1]);
    else printf("open ok, granted ? 0x%08lX", (unsigned long)s);
    for (i = 0; i < sizeof views / sizeof views[0]; i++) {
        void *view;
        SetLastError(0);
        view = MapViewOfFile(h, views[i].mask, 0, 0, 0);
        if (view) {
            MEMORY_BASIC_INFORMATION mbi;
            memset(&mbi, 0, sizeof mbi);
            VirtualQuery(view, &mbi, sizeof mbi);
            printf("; %s ok 0x%lX", views[i].name, mbi.Protect);
            UnmapViewOfFile(view);
        } else {
            printf("; %s err %lu", views[i].name, GetLastError());
        }
    }
    memset(&bmi, 0, sizeof bmi);
    bmi.bmiHeader.biSize = sizeof bmi.bmiHeader;
    bmi.bmiHeader.biWidth = 16;
    bmi.bmiHeader.biHeight = -16;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    bits = NULL;
    SetLastError(0);
    bm = CreateDIBSection(NULL, &bmi, DIB_RGB_COLORS, &bits, h, 0);
    if (bm) {
        printf("; dib ok");
        DeleteObject(bm);
    } else {
        printf("; dib err %lu", GetLastError());
    }
    for (i = 0; i < sizeof protections / sizeof protections[0]; i++) {
        PVOID base = NULL;
        SIZE_T size = 0;
        LARGE_INTEGER offset;
        offset.QuadPart = 0;
        s = map_section(h, GetCurrentProcess(), &base, 0, 0, &offset, &size, 2 /* ViewUnmap */, 0, protections[i]);
        if (s >= 0 && base) {
            MEMORY_BASIC_INFORMATION mbi;
            memset(&mbi, 0, sizeof mbi);
            VirtualQuery(base, &mbi, sizeof mbi);
            printf("; n%02lX ok 0x%lX", protections[i], mbi.Protect);
            unmap_section(GetCurrentProcess(), base);
        } else {
            printf("; n%02lX 0x%08lX", protections[i], (unsigned long)s);
        }
    }
    printf("\n");
}

static HANDLE dup(HANDLE from, DWORD access, DWORD options, DWORD *error) {
    HANDLE to = NULL;
    SetLastError(0);
    if (!DuplicateHandle(GetCurrentProcess(), from, GetCurrentProcess(), &to, access, FALSE, options)) {
        *error = GetLastError();
        return NULL;
    }
    *error = 0;
    return to;
}

typedef struct { const char *name; DWORD protect; } PROTECT;

static void mapping(const char *kind, HANDLE file, const wchar_t *name, DWORD protect, const char *protect_name) {
    char label[64];
    char what[64];
    HANDLE created, h, read;
    DWORD error;
    size_t i;
    _snprintf(label, sizeof label, "%s %s", kind, protect_name);
    SetLastError(0);
    created = CreateFileMappingW(file, NULL, protect, 0, SIZE, name);
    error = GetLastError();
    line(label, "create", created, error);
    if (!created) return;
    if (name) {
        for (i = 0; i < sizeof rights / sizeof rights[0]; i++) {
            SetLastError(0);
            h = OpenFileMappingW(rights[i].mask, FALSE, name);
            error = GetLastError();
            _snprintf(what, sizeof what, "open %s", rights[i].name);
            line(label, what, h, error);
            if (h) CloseHandle(h);
        }
    }
    for (i = 0; i < sizeof rights / sizeof rights[0]; i++) {
        h = dup(created, rights[i].mask, 0, &error);
        _snprintf(what, sizeof what, "dup %s", rights[i].name);
        line(label, what, h, error);
        if (h) CloseHandle(h);
    }
    h = dup(created, 0, DUPLICATE_SAME_ACCESS, &error);
    line(label, "dup same", h, error);
    if (h) CloseHandle(h);
    read = dup(created, FILE_MAP_READ, 0, &error);
    if (read) {
        h = dup(read, 0, DUPLICATE_SAME_ACCESS, &error);
        line(label, "dup read, then same", h, error);
        if (h) CloseHandle(h);
        h = dup(read, FILE_MAP_ALL_ACCESS, 0, &error);
        line(label, "dup read, then all", h, error);
        if (h) CloseHandle(h);
        CloseHandle(read);
    }
    CloseHandle(created);
}

int main(void) {
    static const PROTECT protects[] = {
        {"readwrite", PAGE_READWRITE},
        {"readonly", PAGE_READONLY},
        {"writecopy", PAGE_WRITECOPY},
        {"execute_readwrite", PAGE_EXECUTE_READWRITE},
        {"execute_read", PAGE_EXECUTE_READ},
        {"execute_writecopy", PAGE_EXECUTE_WRITECOPY},
    };
    HMODULE ntdll = GetModuleHandleA("ntdll.dll");
    static char zeros[SIZE];
    DWORD written;
    HANDLE file;
    size_t i;
    wchar_t name[64];
    query_object = (query_fn)GetProcAddress(ntdll, "NtQueryObject");
    map_section = (map_fn)GetProcAddress(ntdll, "NtMapViewOfSection");
    unmap_section = (unmap_fn)GetProcAddress(ntdll, "NtUnmapViewOfSection");
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("pointer size %u\n", (unsigned)sizeof(void *));

    for (i = 0; i < sizeof protects / sizeof protects[0]; i++) {
        mapping("paging", INVALID_HANDLE_VALUE, NULL, protects[i].protect, protects[i].name);
        _snwprintf(name, 64, L"map1368-%u-%u", GetCurrentProcessId(), (unsigned)i);
        mapping("paging named", INVALID_HANDLE_VALUE, name, protects[i].protect, protects[i].name);
    }
    file = CreateFileA("map1368.bin", GENERIC_READ | GENERIC_WRITE | GENERIC_EXECUTE, FILE_SHARE_READ | FILE_SHARE_WRITE,
                       NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    if (file == INVALID_HANDLE_VALUE) {
        printf("file err %lu\n", GetLastError());
        return 1;
    }
    WriteFile(file, zeros, SIZE, &written, NULL);
    for (i = 0; i < sizeof protects / sizeof protects[0]; i++) {
        _snwprintf(name, 64, L"map1368-file-%u-%u", GetCurrentProcessId(), (unsigned)i);
        mapping("file named", file, name, protects[i].protect, protects[i].name);
    }
    CloseHandle(file);
    DeleteFileA("map1368.bin");
    return 0;
}
