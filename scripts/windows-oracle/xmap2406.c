/* The leftovers of #2349, measured for #2406:
 *
 *  exports   a system DLL's file read from disk: its machine, its export
 *            directory in numbers (functions, names, forwarders, distinct
 *            addresses, the section they are in), a few names looked up
 *            in the file by hand, and the DLL loaded as a data file
 *            (LoadLibraryEx: the handle's low bits, GetProcAddress on it);
 *  finding   the system folder searched with a wildcard, FindFirstFileEx
 *            and GetFileAttributesEx of a system DLL, and what opening it
 *            for writing, deleting it and changing it answer;
 *  images    views of an image section: a DLL linked for a fixed address
 *            and one the system relocates (xmap2406dll.c), the first view
 *            and the later ones, here and in a suspended child, the base
 *            taken, the protections a PAGE_READONLY | SEC_IMAGE section
 *            allows;
 *  ex        NtMapViewOfSectionEx and MapViewOfFile3's extended
 *            parameters;
 *  errors    the last error after calls that succeed, WriteProcessMemory
 *            and ReadProcessMemory of no bytes.
 *
 * One line per case: `LABEL: part; part`. No address is printed, and no
 * export's name but the few asked for by name.
 *
 * cl /nologo /W3 /MT xmap2406.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef LONG NTSTATUS;
typedef NTSTATUS(NTAPI *MapFn)(HANDLE, HANDLE, PVOID *, ULONG_PTR, SIZE_T, LARGE_INTEGER *, SIZE_T *, DWORD, ULONG, ULONG);
typedef NTSTATUS(NTAPI *MapExFn)(HANDLE, HANDLE, PVOID *, LARGE_INTEGER *, SIZE_T *, ULONG, ULONG, void *, ULONG);
typedef NTSTATUS(NTAPI *UnmapFn)(HANDLE, PVOID);
typedef PVOID(WINAPI *Map3Fn)(HANDLE, HANDLE, PVOID, ULONG64, SIZE_T, ULONG, ULONG, void *, ULONG);
typedef PVOID(WINAPI *MapNuma2Fn)(HANDLE, HANDLE, ULONG64, PVOID, SIZE_T, ULONG, ULONG, ULONG);
typedef PVOID(WINAPI *Alloc2Fn)(HANDLE, PVOID, SIZE_T, ULONG, ULONG, void *, ULONG);

static MapFn nt_map;
static MapExFn nt_map_ex;
static UnmapFn nt_unmap;
static Map3Fn map3;
static MapNuma2Fn map_numa2;
static Alloc2Fn alloc2;
static HANDLE child;
static char system_folder[MAX_PATH];
static char own_folder[MAX_PATH];

/* ---- exports ---------------------------------------------------------- */

static unsigned char *whole_file(const char *path, DWORD *size) {
    HANDLE file = CreateFileA(path, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_DELETE, NULL, OPEN_EXISTING, 0, NULL);
    if (file == INVALID_HANDLE_VALUE) return NULL;
    *size = GetFileSize(file, NULL);
    unsigned char *bytes = malloc(*size ? *size : 1);
    DWORD got = 0;
    ReadFile(file, bytes, *size, &got, NULL);
    CloseHandle(file);
    return bytes;
}

static DWORD u32_at(const unsigned char *bytes, DWORD at) {
    DWORD value;
    memcpy(&value, bytes + at, 4);
    return value;
}

static WORD u16_at(const unsigned char *bytes, DWORD at) {
    WORD value;
    memcpy(&value, bytes + at, 2);
    return value;
}

/* The section header (file offset) an RVA is in, 0 for none. */
static DWORD section_of(const unsigned char *bytes, DWORD rva) {
    DWORD pe = u32_at(bytes, 0x3C);
    WORD count = u16_at(bytes, pe + 6);
    DWORD first = pe + 24 + u16_at(bytes, pe + 20);
    for (WORD i = 0; i < count; i++) {
        DWORD header = first + 40 * i;
        DWORD start = u32_at(bytes, header + 12), size = u32_at(bytes, header + 8);
        if (size < u32_at(bytes, header + 16)) size = u32_at(bytes, header + 16);
        if (rva >= start && rva < start + size) return header;
    }
    return 0;
}

static DWORD file_offset(const unsigned char *bytes, DWORD rva) {
    DWORD header = section_of(bytes, rva);
    if (!header) return rva;
    return rva - u32_at(bytes, header + 12) + u32_at(bytes, header + 20);
}

static int compare_u32(const void *a, const void *b) {
    DWORD x = *(const DWORD *)a, y = *(const DWORD *)b;
    return x < y ? -1 : x > y;
}

static void exports_of(const char *name, const char **asked) {
    char path[MAX_PATH];
    sprintf(path, "%s\\%s", system_folder, name);
    DWORD size = 0;
    unsigned char *bytes = whole_file(path, &size);
    if (!bytes) {
        printf("%s file: not read, err %lu\n", name, GetLastError());
        return;
    }
    DWORD pe = u32_at(bytes, 0x3C);
    WORD magic = u16_at(bytes, pe + 24);
    DWORD directories = pe + 24 + (magic == 0x20B ? 112 : 96);
    DWORD export_rva = u32_at(bytes, directories), export_size = u32_at(bytes, directories + 4);
    printf("%s file: machine 0x%04X; magic 0x%03X; characteristics 0x%04X; dll characteristics 0x%04X; sections %u; export directory %d\n", name,
           u16_at(bytes, pe + 4), magic, u16_at(bytes, pe + 22), u16_at(bytes, pe + 24 + 70), u16_at(bytes, pe + 6), export_rva != 0);
    if (!export_rva) {
        free(bytes);
        return;
    }
    DWORD dir = file_offset(bytes, export_rva);
    DWORD base = u32_at(bytes, dir + 16), functions = u32_at(bytes, dir + 20), names = u32_at(bytes, dir + 24);
    DWORD function_table = file_offset(bytes, u32_at(bytes, dir + 28));
    DWORD name_table = file_offset(bytes, u32_at(bytes, dir + 32));
    DWORD ordinal_table = file_offset(bytes, u32_at(bytes, dir + 36));
    DWORD forwarders = 0, empty = 0, executable = 0, kept = 0, sorted = 1;
    DWORD *addresses = malloc(sizeof(DWORD) * (functions ? functions : 1));
    for (DWORD i = 0; i < functions; i++) {
        DWORD rva = u32_at(bytes, function_table + 4 * i);
        if (rva == 0) {
            empty++;
        } else if (rva >= export_rva && rva < export_rva + export_size) {
            forwarders++;
        } else {
            DWORD header = section_of(bytes, rva);
            if (header && (u32_at(bytes, header + 36) & 0x20000000)) executable++;
            addresses[kept++] = rva;
        }
    }
    qsort(addresses, kept, sizeof(DWORD), compare_u32);
    DWORD distinct = 0;
    for (DWORD i = 0; i < kept; i++) {
        if (i == 0 || addresses[i] != addresses[i - 1]) distinct++;
    }
    for (DWORD i = 1; i < names; i++) {
        const char *before = (const char *)bytes + file_offset(bytes, u32_at(bytes, name_table + 4 * (i - 1)));
        const char *after = (const char *)bytes + file_offset(bytes, u32_at(bytes, name_table + 4 * i));
        if (strcmp(before, after) >= 0) sorted = 0;
    }
    DWORD dir_section = section_of(bytes, export_rva);
    char section_name[9] = {0};
    if (dir_section) memcpy(section_name, bytes + dir_section, 8);
    const char *dll_name = (const char *)bytes + file_offset(bytes, u32_at(bytes, dir + 12));
    printf("%s exports: name \"%s\"; flags 0x%lX; base %lu; functions %lu; names %lu; forwarders %lu; empty %lu; addresses %lu distinct %lu in executable sections %lu; "
           "names sorted %lu; directory in \"%s\" section characteristics 0x%08lX\n",
           name, dll_name, u32_at(bytes, dir), base, functions, names, forwarders, empty, kept, distinct, executable, sorted, section_name,
           dir_section ? u32_at(bytes, dir_section + 36) : 0);
    for (; asked && *asked; asked++) {
        int found = 0;
        for (DWORD i = 0; i < names; i++) {
            const char *export = (const char *)bytes + file_offset(bytes, u32_at(bytes, name_table + 4 * i));
            if (strcmp(export, *asked)) continue;
            DWORD rva = u32_at(bytes, function_table + 4 * u16_at(bytes, ordinal_table + 2 * i));
            found = 1;
            if (rva >= export_rva && rva < export_rva + export_size) {
                printf("%s!%s: forwarder \"%s\"\n", name, *asked, (const char *)bytes + file_offset(bytes, rva));
            } else {
                DWORD header = section_of(bytes, rva);
                printf("%s!%s: code; executable section %d\n", name, *asked, header && (u32_at(bytes, header + 36) & 0x20000000));
            }
        }
        if (!found) printf("%s!%s: not exported\n", name, *asked);
    }
    free(addresses);
    free(bytes);
}

static void data_file(const char *name, const char *function) {
    char path[MAX_PATH];
    sprintf(path, "%s\\%s", system_folder, name);
    static const struct {
        const char *label;
        DWORD flags;
    } cases[] = {
        {"datafile", LOAD_LIBRARY_AS_DATAFILE},
        {"image resource", LOAD_LIBRARY_AS_IMAGE_RESOURCE},
        {"datafile exclusive", LOAD_LIBRARY_AS_DATAFILE_EXCLUSIVE},
        {"datafile + image resource", LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE},
    };
    printf("%s loaded before: %d\n", name, GetModuleHandleA(name) != NULL);
    for (int i = 0; i < 4; i++) {
        SetLastError(0xDEAD);
        HMODULE module = LoadLibraryExA(path, NULL, cases[i].flags);
        printf("%s as %s: loaded %d err %lu; low bits %u", name, cases[i].label, module != NULL, GetLastError(), (unsigned)((ULONG_PTR)module & 3));
        if (module) {
            unsigned char *at = (unsigned char *)((ULONG_PTR)module & ~(ULONG_PTR)3);
            MEMORY_BASIC_INFORMATION info = {0};
            VirtualQuery(at, &info, sizeof info);
            printf("; starts \"%c%c\"; type 0x%lX prot 0x%lX; pe at 0x%lX is \"%c%c\"", at[0], at[1], info.Type, info.Protect, u32_at(at, 0x3C),
                   at[u32_at(at, 0x3C)], at[u32_at(at, 0x3C) + 1]);
            SetLastError(0xDEAD);
            FARPROC found = GetProcAddress(module, function);
            printf("; GetProcAddress %d err %lu", found != NULL, GetLastError());
            SetLastError(0xDEAD);
            found = GetProcAddress((HMODULE)at, function);
            printf("; without the bits %d err %lu", found != NULL, GetLastError());
            if (found) printf(" inside %d", (char *)found > (char *)at && (char *)found < (char *)at + 0x4000000);
            printf("; GetModuleHandle %d", GetModuleHandleA(name) != NULL);
            char file[MAX_PATH] = {0};
            SetLastError(0xDEAD);
            DWORD length = GetModuleFileNameA(module, file, MAX_PATH);
            printf("; GetModuleFileName %d err %lu", length != 0, GetLastError());
            SetLastError(0xDEAD);
            BOOL freed = FreeLibrary(module);
            printf("; FreeLibrary %d err %lu", freed, GetLastError());
        }
        printf("\n");
    }
}

/* ---- finding ---------------------------------------------------------- */

static void finding(const char *name) {
    char path[MAX_PATH], pattern[MAX_PATH];
    sprintf(path, "%s\\%s", system_folder, name);
    sprintf(pattern, "%s\\*.dll", system_folder);
    WIN32_FIND_DATAA found;
    int listed = 0, many = 0, files = 0;
    HANDLE search = FindFirstFileA(pattern, &found);
    if (search != INVALID_HANDLE_VALUE) {
        do {
            files++;
            if (!_stricmp(found.cFileName, name)) listed = 1;
        } while (FindNextFileA(search, &found));
        many = files > 100;
        printf("wildcard *.dll: more than 100 files %d; %s listed %d; last err %lu\n", many, name, listed, GetLastError());
        FindClose(search);
    } else {
        printf("wildcard *.dll: err %lu\n", GetLastError());
    }
    sprintf(pattern, "%s\\%.4s*", system_folder, name);
    listed = 0;
    search = FindFirstFileA(pattern, &found);
    if (search != INVALID_HANDLE_VALUE) {
        do {
            if (!_stricmp(found.cFileName, name)) listed = 1;
        } while (FindNextFileA(search, &found));
        FindClose(search);
    }
    printf("wildcard %.4s*: %s listed %d\n", name, name, listed);

    static const struct {
        const char *label;
        int level;
        DWORD flags;
    } levels[] = {{"standard", FindExInfoStandard, 0}, {"basic", FindExInfoBasic, 0}, {"basic large fetch", FindExInfoBasic, FIND_FIRST_EX_LARGE_FETCH},
                  {"standard case sensitive", FindExInfoStandard, FIND_FIRST_EX_CASE_SENSITIVE}};
    for (int i = 0; i < 4; i++) {
        WIN32_FIND_DATAA a;
        WIN32_FIND_DATAW w;
        WCHAR wide[MAX_PATH];
        MultiByteToWideChar(CP_ACP, 0, path, -1, wide, MAX_PATH);
        memset(&a, 0x55, sizeof a);
        memset(&w, 0x55, sizeof w);
        SetLastError(0xDEAD);
        HANDLE ha = FindFirstFileExA(path, levels[i].level, &a, FindExSearchNameMatch, NULL, levels[i].flags);
        DWORD ea = GetLastError();
        SetLastError(0xDEAD);
        HANDLE hw = FindFirstFileExW(wide, levels[i].level, &w, FindExSearchNameMatch, NULL, levels[i].flags);
        DWORD ew = GetLastError();
        printf("FindFirstFileEx %s: A %d err %lu", levels[i].label, ha != INVALID_HANDLE_VALUE, ea);
        if (ha != INVALID_HANDLE_VALUE) {
            printf(" attributes 0x%lX size nonzero %d name same %d short name first 0x%02X", a.dwFileAttributes, a.nFileSizeLow != 0, !_stricmp(a.cFileName, name),
                   (unsigned char)a.cAlternateFileName[0]);
            FindClose(ha);
        }
        printf("; W %d err %lu", hw != INVALID_HANDLE_VALUE, ew);
        if (hw != INVALID_HANDLE_VALUE) {
            printf(" attributes 0x%lX size nonzero %d short name first 0x%04X", w.dwFileAttributes, w.nFileSizeLow != 0, w.cAlternateFileName[0]);
            FindClose(hw);
        }
        printf("\n");
    }
    WIN32_FILE_ATTRIBUTE_DATA data;
    memset(&data, 0x55, sizeof data);
    SetLastError(0xDEAD);
    BOOL ok = GetFileAttributesExA(path, GetFileExInfoStandard, &data);
    printf("GetFileAttributesExA: %d err %lu; attributes 0x%lX; size nonzero %d; times set %d %d %d\n", ok, GetLastError(), data.dwFileAttributes,
           data.nFileSizeLow != 0 && data.nFileSizeHigh == 0, data.ftCreationTime.dwHighDateTime != 0x55555555 && data.ftCreationTime.dwHighDateTime != 0,
           data.ftLastAccessTime.dwHighDateTime != 0x55555555 && data.ftLastAccessTime.dwHighDateTime != 0,
           data.ftLastWriteTime.dwHighDateTime != 0x55555555 && data.ftLastWriteTime.dwHighDateTime != 0);

    static const struct {
        const char *label;
        DWORD access, disposition;
    } opens[] = {
        {"GENERIC_READ", GENERIC_READ, OPEN_EXISTING},
        {"GENERIC_WRITE", GENERIC_WRITE, OPEN_EXISTING},
        {"GENERIC_READ|GENERIC_WRITE", GENERIC_READ | GENERIC_WRITE, OPEN_EXISTING},
        {"GENERIC_EXECUTE", GENERIC_EXECUTE, OPEN_EXISTING},
        {"GENERIC_READ|GENERIC_EXECUTE", GENERIC_READ | GENERIC_EXECUTE, OPEN_EXISTING},
        {"GENERIC_ALL", GENERIC_ALL, OPEN_EXISTING},
        {"MAXIMUM_ALLOWED", MAXIMUM_ALLOWED, OPEN_EXISTING},
        {"access 0", 0, OPEN_EXISTING},
        {"FILE_READ_ATTRIBUTES", FILE_READ_ATTRIBUTES, OPEN_EXISTING},
        {"FILE_WRITE_ATTRIBUTES", FILE_WRITE_ATTRIBUTES, OPEN_EXISTING},
        {"FILE_WRITE_DATA", FILE_WRITE_DATA, OPEN_EXISTING},
        {"FILE_APPEND_DATA", FILE_APPEND_DATA, OPEN_EXISTING},
        {"FILE_WRITE_EA", FILE_WRITE_EA, OPEN_EXISTING},
        {"DELETE", DELETE, OPEN_EXISTING},
        {"READ_CONTROL", READ_CONTROL, OPEN_EXISTING},
        {"WRITE_DAC", WRITE_DAC, OPEN_EXISTING},
        {"WRITE_OWNER", WRITE_OWNER, OPEN_EXISTING},
        {"SYNCHRONIZE", SYNCHRONIZE, OPEN_EXISTING},
        {"GENERIC_READ OPEN_ALWAYS", GENERIC_READ, OPEN_ALWAYS},
        {"GENERIC_READ CREATE_NEW", GENERIC_READ, CREATE_NEW},
        {"GENERIC_READ TRUNCATE_EXISTING", GENERIC_READ, TRUNCATE_EXISTING},
        {"GENERIC_WRITE TRUNCATE_EXISTING", GENERIC_WRITE, TRUNCATE_EXISTING},
        {"GENERIC_READ CREATE_ALWAYS", GENERIC_READ, CREATE_ALWAYS},
        {"GENERIC_WRITE OPEN_ALWAYS", GENERIC_WRITE, OPEN_ALWAYS},
    };
    for (int i = 0; i < (int)(sizeof opens / sizeof opens[0]); i++) {
        SetLastError(0xDEAD);
        HANDLE file = CreateFileA(path, opens[i].access, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, opens[i].disposition, 0, NULL);
        printf("open %s: %d err %lu\n", opens[i].label, file != INVALID_HANDLE_VALUE, GetLastError());
        if (file != INVALID_HANDLE_VALUE) CloseHandle(file);
    }
    SetLastError(0xDEAD);
    ok = DeleteFileA(path);
    printf("DeleteFile: %d err %lu", ok, GetLastError());
    SetLastError(0xDEAD);
    ok = SetFileAttributesA(path, FILE_ATTRIBUTE_ARCHIVE);
    printf("; SetFileAttributes: %d err %lu", ok, GetLastError());
    char other[MAX_PATH];
    sprintf(other, "%s\\otw-probe-2406.tmp", system_folder);
    SetLastError(0xDEAD);
    ok = MoveFileA(path, other);
    printf("; MoveFile: %d err %lu", ok, GetLastError());
    if (ok) MoveFileA(other, path);
    printf("; still there %d\n", GetFileAttributesA(path) != INVALID_FILE_ATTRIBUTES);
}

/* ---- images ----------------------------------------------------------- */

static ULONGLONG linked_base(const char *path) {
    DWORD size = 0;
    unsigned char *bytes = whole_file(path, &size);
    if (!bytes) return 0;
    DWORD pe = u32_at(bytes, 0x3C);
    ULONGLONG base;
    if (u16_at(bytes, pe + 24) == 0x20B) {
        memcpy(&base, bytes + pe + 24 + 24, 8);
    } else {
        base = u32_at(bytes, pe + 24 + 28);
    }
    free(bytes);
    return base;
}

/* One view of an image: the status, whether it is where the file was
 * linked for, where an earlier view was (`first`), the address asked. */
static char *image_view(const char *label, HANDLE section, HANDLE process, char *wanted, ULONG protect, ULONGLONG linked, char *first) {
    PVOID base = wanted;
    SIZE_T length = 0;
    NTSTATUS status = nt_map(section, process, &base, 0, 0, NULL, &length, 2, 0, protect);
    printf("%s: status 0x%08lX", label, (ULONG)status);
    if (status < 0) {
        printf("\n");
        return NULL;
    }
    printf("; at linked base %d", (ULONGLONG)(ULONG_PTR)base == linked);
    if (first) printf("; where the first was %d", (char *)base == first);
    if (wanted) printf("; where asked %d", (char *)base == wanted);
    MEMORY_BASIC_INFORMATION info = {0};
    if (VirtualQueryEx(process, base, &info, sizeof info)) printf("; type 0x%lX prot 0x%lX ap 0x%lX", info.Type, info.Protect, info.AllocationProtect);
    printf("; above 4 GiB %d\n", (ULONGLONG)(ULONG_PTR)base >> 32 != 0);
    return base;
}

static void images(const char *kind) {
    char path[MAX_PATH], label[160];
    sprintf(path, "%s\\%s-x%d.dll", own_folder, kind, sizeof(void *) == 8 ? 64 : 86);
    ULONGLONG linked = linked_base(path);
    HANDLE file = CreateFileA(path, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    SetLastError(0xDEAD);
    HANDLE section = CreateFileMappingW(file, NULL, PAGE_READONLY | SEC_IMAGE, 0, 0, NULL);
    printf("%s: file %d; linked base 0x%llX; section %d err %lu\n", kind, file != INVALID_HANDLE_VALUE, linked, section != NULL, GetLastError());
    if (!section) return;
    HANDLE here = GetCurrentProcess();
    sprintf(label, "%s first here", kind);
    char *first = image_view(label, section, here, NULL, PAGE_READONLY, linked, NULL);
    sprintf(label, "%s second here", kind);
    char *second = image_view(label, section, here, NULL, PAGE_READONLY, linked, first);
    sprintf(label, "%s first in the child", kind);
    char *there = image_view(label, section, child, NULL, PAGE_READONLY, linked, first);
    sprintf(label, "%s second in the child", kind);
    char *there2 = image_view(label, section, child, NULL, PAGE_READONLY, linked, first);
    if (second) nt_unmap(here, second);
    if (first) nt_unmap(here, first);
    sprintf(label, "%s here after both were unmapped", kind);
    char *third = image_view(label, section, here, NULL, PAGE_READONLY, linked, first);
    if (third) nt_unmap(here, third);
    /* A second section of the same file. */
    HANDLE another = CreateFileMappingW(file, NULL, PAGE_READONLY | SEC_IMAGE, 0, 0, NULL);
    sprintf(label, "%s another section of the file", kind);
    char *fourth = image_view(label, another, here, NULL, PAGE_READONLY, linked, first);
    if (fourth) nt_unmap(here, fourth);
    CloseHandle(another);
    /* The base taken by something else. */
    if (first) {
        char *taken = VirtualAlloc(first, 0x1000, MEM_RESERVE, PAGE_NOACCESS);
        sprintf(label, "%s with the first view's address reserved (%d)", kind, taken != NULL);
        char *fifth = image_view(label, section, here, NULL, PAGE_READONLY, linked, first);
        if (fifth) nt_unmap(here, fifth);
        if (taken) VirtualFree(taken, 0, MEM_RELEASE);
        /* An address asked for: the base itself, and another. */
        sprintf(label, "%s asked at the first view's address", kind);
        char *sixth = image_view(label, section, here, first, PAGE_READONLY, linked, first);
        if (sixth) nt_unmap(here, sixth);
        char *free_place = VirtualAlloc(NULL, 0x100000, MEM_RESERVE, PAGE_NOACCESS);
        VirtualFree(free_place, 0, MEM_RELEASE);
        sprintf(label, "%s asked at another free address", kind);
        char *seventh = image_view(label, section, here, free_place, PAGE_READONLY, linked, first);
        if (seventh) nt_unmap(here, seventh);
    }
    if (there) nt_unmap(child, there);
    if (there2) nt_unmap(child, there2);

    /* The protections of a view. */
    static const struct {
        const char *label;
        ULONG protect;
    } protections[] = {{"noaccess", PAGE_NOACCESS},     {"readonly", PAGE_READONLY},          {"readwrite", PAGE_READWRITE},
                       {"writecopy", PAGE_WRITECOPY},   {"execute", PAGE_EXECUTE},            {"execute_read", PAGE_EXECUTE_READ},
                       {"execute_readwrite", PAGE_EXECUTE_READWRITE}, {"execute_writecopy", PAGE_EXECUTE_WRITECOPY}};
    static const struct {
        const char *label;
        ULONG protect;
    } sections[] = {{"readonly", PAGE_READONLY}, {"execute_read", PAGE_EXECUTE_READ}, {"writecopy", PAGE_WRITECOPY}, {"readwrite", PAGE_READWRITE},
                    {"execute_readwrite", PAGE_EXECUTE_READWRITE}, {"execute_writecopy", PAGE_EXECUTE_WRITECOPY}};
    for (int s = 0; s < 6; s++) {
        SetLastError(0xDEAD);
        HANDLE made = CreateFileMappingW(file, NULL, sections[s].protect | SEC_IMAGE, 0, 0, NULL);
        printf("%s section %s: made %d err %lu;", kind, sections[s].label, made != NULL, GetLastError());
        if (!made) {
            printf("\n");
            continue;
        }
        for (int p = 0; p < 8; p++) {
            PVOID base = NULL;
            SIZE_T length = 0;
            NTSTATUS status = nt_map(made, here, &base, 0, 0, NULL, &length, 2, 0, protections[p].protect);
            printf(" %s 0x%08lX", protections[p].label, (ULONG)status);
            if (status >= 0) nt_unmap(here, base);
        }
        printf("\n");
        static const struct {
            const char *label;
            DWORD access;
        } wins[] = {{"FILE_MAP_READ", FILE_MAP_READ},
                    {"FILE_MAP_WRITE", FILE_MAP_WRITE},
                    {"FILE_MAP_COPY", FILE_MAP_COPY},
                    {"FILE_MAP_EXECUTE", FILE_MAP_EXECUTE},
                    {"FILE_MAP_READ|FILE_MAP_EXECUTE", FILE_MAP_READ | FILE_MAP_EXECUTE},
                    {"FILE_MAP_ALL_ACCESS", FILE_MAP_ALL_ACCESS},
                    {"access 0", 0}};
        printf("%s section %s MapViewOfFile:", kind, sections[s].label);
        for (int w = 0; w < 7; w++) {
            SetLastError(0xDEAD);
            char *view = MapViewOfFile(made, wins[w].access, 0, 0, 0);
            printf(" %s %d err %lu;", wins[w].label, view != NULL, GetLastError());
            if (view) UnmapViewOfFile(view);
        }
        printf("\n");
        CloseHandle(made);
    }
    CloseHandle(section);
    CloseHandle(file);
}

static void other_views(void) {
    /* A view at an address that is free in the child. */
    HANDLE section = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 0x20000, NULL);
    char *place = VirtualAllocEx(child, NULL, 0x100000, MEM_RESERVE, PAGE_NOACCESS);
    VirtualFreeEx(child, place, 0, MEM_RELEASE);
    PVOID base = place;
    SIZE_T length = 0x1000;
    NTSTATUS status = nt_map(section, child, &base, 0, 0, NULL, &length, 2, 0, PAGE_READWRITE);
    printf("paging at a free address in the child: status 0x%08lX; where asked %d; size 0x%IX\n", (ULONG)status, base == (PVOID)place, length);
    /* Unmapping through handles with fewer rights. */
    static const struct {
        const char *label;
        DWORD access;
    } rights[] = {{"PROCESS_VM_OPERATION", PROCESS_VM_OPERATION},
                  {"PROCESS_QUERY_INFORMATION", PROCESS_QUERY_INFORMATION},
                  {"PROCESS_VM_READ|PROCESS_VM_WRITE", PROCESS_VM_READ | PROCESS_VM_WRITE},
                  {"SYNCHRONIZE", SYNCHRONIZE}};
    for (int i = 0; i < 4; i++) {
        HANDLE weak = NULL;
        DuplicateHandle(GetCurrentProcess(), child, GetCurrentProcess(), &weak, rights[i].access, FALSE, 0);
        PVOID view = NULL;
        SIZE_T size = 0x1000;
        nt_map(section, child, &view, 0, 0, NULL, &size, 2, 0, PAGE_READWRITE);
        printf("unmap through %s: status 0x%08lX\n", rights[i].label, (ULONG)nt_unmap(weak, view));
        nt_unmap(child, view);
        CloseHandle(weak);
    }
#ifdef _WIN64
    /* Above 4 GiB. */
    char *high = VirtualAlloc((PVOID)0x230000000ull, 0x100000, MEM_RESERVE, PAGE_NOACCESS);
    if (high) VirtualFree(high, 0, MEM_RELEASE);
    base = (PVOID)0x230000000ull;
    length = 0x1000;
    status = nt_map(section, GetCurrentProcess(), &base, 0, 0, NULL, &length, 2, 0, PAGE_READWRITE);
    printf("paging asked at 0x230000000 (free %d): status 0x%08lX; where asked %d\n", high != NULL, (ULONG)status, base == (PVOID)0x230000000ull);
    if (status >= 0) nt_unmap(GetCurrentProcess(), base);
    base = NULL;
    length = 0x1000;
    status = nt_map(section, GetCurrentProcess(), &base, 0, 0, NULL, &length, 2, 0, PAGE_READWRITE);
    printf("paging anywhere: status 0x%08lX; above 4 GiB %d\n", (ULONG)status, (ULONG_PTR)base >> 32 != 0);
    if (status >= 0) nt_unmap(GetCurrentProcess(), base);
    /* Zero bits: a view below 4 GiB / 2 GiB asked for. */
    static const ULONG_PTR zero_bits[] = {1, 31, 32, 33, 0x7FFFFFFF, 0xFFFFFFFF};
    for (int i = 0; i < 6; i++) {
        base = NULL;
        length = 0x1000;
        status = nt_map(section, GetCurrentProcess(), &base, zero_bits[i], 0, NULL, &length, 2, 0, PAGE_READWRITE);
        printf("paging zero bits 0x%IX: status 0x%08lX; above 4 GiB %d; above 2 GiB %d\n", zero_bits[i], (ULONG)status, (ULONG_PTR)base >> 32 != 0,
               (ULONG_PTR)base >> 31 != 0);
        if (status >= 0) nt_unmap(GetCurrentProcess(), base);
    }
#endif
    CloseHandle(section);
}

/* ---- NtMapViewOfSectionEx and the extended parameters ----------------- */

static void ex_line(const char *label, HANDLE section, HANDLE process, char *wanted, int with_offset, ULONGLONG offset, SIZE_T size, ULONG type, ULONG protect,
                    void *parameters, ULONG count) {
    PVOID base = wanted;
    SIZE_T length = size;
    LARGE_INTEGER at;
    at.QuadPart = (LONGLONG)offset;
    NTSTATUS status = nt_map_ex(section, process, &base, with_offset ? &at : NULL, &length, type, protect, parameters, count);
    printf("ex %s: status 0x%08lX", label, (ULONG)status);
    if (status < 0) {
        printf("; base %s; size 0x%IX", base == (PVOID)wanted ? "unchanged" : "changed", length);
    } else {
        MEMORY_BASIC_INFORMATION info = {0};
        VirtualQueryEx(process, base, &info, sizeof info);
        printf("; on64k %d; size 0x%IX; offset 0x%llX; state 0x%lX prot 0x%lX type 0x%lX; below 2 GiB %d; where asked %d", ((ULONG_PTR)base & 0xFFFF) == 0, length,
               (ULONGLONG)at.QuadPart, info.State, info.Protect, info.Type, (ULONG_PTR)base >> 31 == 0, wanted != NULL && base == (PVOID)wanted);
        nt_unmap(process, base);
    }
    if (map3) {
        SetLastError(0xDEAD);
        char *view = map3(section, process, wanted, offset, size, type, protect, parameters, count);
        printf("; MapViewOfFile3 %d err %lu", view != NULL, GetLastError());
        if (view) {
            printf(" below 2 GiB %d", (ULONG_PTR)view >> 31 == 0);
            nt_unmap(process, view);
        }
    }
    printf("\n");
}

static void extended(void) {
    HMODULE ntdll = GetModuleHandleA("ntdll.dll");
    printf("exported: NtMapViewOfSectionEx %d ZwMapViewOfSectionEx %d NtUnmapViewOfSectionEx %d; kernelbase MapViewOfFile3 %d VirtualAlloc2 %d; kernel32 MapViewOfFile3 %d\n",
           nt_map_ex != NULL, GetProcAddress(ntdll, "ZwMapViewOfSectionEx") != NULL, GetProcAddress(ntdll, "NtUnmapViewOfSectionEx") != NULL, map3 != NULL,
           alloc2 != NULL, GetProcAddress(GetModuleHandleA("kernel32.dll"), "MapViewOfFile3") != NULL);
    if (!nt_map_ex) return;
    HANDLE here = GetCurrentProcess();
    HANDLE section = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 0x23000, NULL);
    HANDLE event = CreateEventW(NULL, TRUE, FALSE, NULL);
    ex_line("whole", section, here, NULL, 0, 0, 0, 0, PAGE_READWRITE, NULL, 0);
    ex_line("in the child", section, child, NULL, 0, 0, 0, 0, PAGE_READWRITE, NULL, 0);
    ex_line("0x800 bytes read-only", section, here, NULL, 1, 0, 0x800, 0, PAGE_READONLY, NULL, 0);
    ex_line("offset 0x10000 rest", section, here, NULL, 1, 0x10000, 0, 0, PAGE_READWRITE, NULL, 0);
    ex_line("offset 0x1000", section, here, NULL, 1, 0x1000, 0x1000, 0, PAGE_READWRITE, NULL, 0);
    ex_line("offset past the end", section, here, NULL, 1, 0x30000, 0, 0, PAGE_READWRITE, NULL, 0);
    ex_line("size past the end", section, here, NULL, 1, 0, 0x24000, 0, PAGE_READWRITE, NULL, 0);
    ex_line("protection 0", section, here, NULL, 0, 0, 0x1000, 0, 0, NULL, 0);
    ex_line("execute of rw", section, here, NULL, 0, 0, 0, 0, PAGE_EXECUTE_READ, NULL, 0);
    ex_line("section handle 0x12344", (HANDLE)(ULONG_PTR)0x12344, here, NULL, 0, 0, 0, 0, PAGE_READWRITE, NULL, 0);
    ex_line("section an event", event, here, NULL, 0, 0, 0, 0, PAGE_READWRITE, NULL, 0);
    ex_line("process handle 0x12344", section, (HANDLE)(ULONG_PTR)0x12344, NULL, 0, 0, 0, 0, PAGE_READWRITE, NULL, 0);
    ex_line("process null", section, NULL, NULL, 0, 0, 0, 0, PAGE_READWRITE, NULL, 0);
    char *place = VirtualAlloc(NULL, 0x100000, MEM_RESERVE, PAGE_NOACCESS);
    ex_line("at reserved memory", section, here, place, 0, 0, 0x1000, 0, PAGE_READWRITE, NULL, 0);
    VirtualFree(place, 0, MEM_RELEASE);
    ex_line("at a free address", section, here, place, 0, 0, 0x1000, 0, PAGE_READWRITE, NULL, 0);
    ex_line("at a free address + 0x1000", section, here, place + 0x1000, 0, 0, 0x1000, 0, PAGE_READWRITE, NULL, 0);
    /* Allocation types. */
    ex_line("MEM_TOP_DOWN", section, here, NULL, 0, 0, 0x1000, MEM_TOP_DOWN, PAGE_READWRITE, NULL, 0);
    ex_line("MEM_RESERVE", section, here, NULL, 0, 0, 0x1000, MEM_RESERVE, PAGE_READWRITE, NULL, 0);
    ex_line("MEM_COMMIT", section, here, NULL, 0, 0, 0x1000, MEM_COMMIT, PAGE_READWRITE, NULL, 0);
    ex_line("MEM_LARGE_PAGES", section, here, NULL, 0, 0, 0x1000, MEM_LARGE_PAGES, PAGE_READWRITE, NULL, 0);
    ex_line("MEM_REPLACE_PLACEHOLDER without one", section, here, NULL, 0, 0, 0x1000, 0x4000, PAGE_READWRITE, NULL, 0);
    ex_line("type 0x1", section, here, NULL, 0, 0, 0x1000, 1, PAGE_READWRITE, NULL, 0);
    /* Extended parameters. */
    MEM_EXTENDED_PARAMETER parameter;
    MEM_ADDRESS_REQUIREMENTS requirements;
    memset(&parameter, 0, sizeof parameter);
    memset(&requirements, 0, sizeof requirements);
    ex_line("count 1 without parameters", section, here, NULL, 0, 0, 0x1000, 0, PAGE_READWRITE, NULL, 1);
    ex_line("parameters with count 0", section, here, NULL, 0, 0, 0x1000, 0, PAGE_READWRITE, &parameter, 0);
    ex_line("parameter type 0", section, here, NULL, 0, 0, 0x1000, 0, PAGE_READWRITE, &parameter, 1);
    parameter.Type = 63;
    ex_line("parameter type 63", section, here, NULL, 0, 0, 0x1000, 0, PAGE_READWRITE, &parameter, 1);
    parameter.Type = MemExtendedParameterAddressRequirements;
    parameter.Pointer = &requirements;
    ex_line("requirements all 0", section, here, NULL, 0, 0, 0x1000, 0, PAGE_READWRITE, &parameter, 1);
    requirements.HighestEndingAddress = (PVOID)(ULONG_PTR)0x7FFFFFFF;
    ex_line("highest 0x7FFFFFFF", section, here, NULL, 0, 0, 0x1000, 0, PAGE_READWRITE, &parameter, 1);
    ex_line("highest 0x7FFFFFFF with a base", section, here, place, 0, 0, 0x1000, 0, PAGE_READWRITE, &parameter, 1);
    requirements.HighestEndingAddress = (PVOID)(ULONG_PTR)0x7FFF0000;
    ex_line("highest 0x7FFF0000 (not a page's end)", section, here, NULL, 0, 0, 0x1000, 0, PAGE_READWRITE, &parameter, 1);
    requirements.HighestEndingAddress = (PVOID)(ULONG_PTR)0x3FFFFFFF;
    requirements.LowestStartingAddress = (PVOID)(ULONG_PTR)0x30000000;
    ex_line("0x30000000 to 0x3FFFFFFF", section, here, NULL, 0, 0, 0x1000, 0, PAGE_READWRITE, &parameter, 1);
    requirements.LowestStartingAddress = (PVOID)(ULONG_PTR)0x30001000;
    ex_line("lowest 0x30001000 (not on 64 KiB)", section, here, NULL, 0, 0, 0x1000, 0, PAGE_READWRITE, &parameter, 1);
    requirements.LowestStartingAddress = (PVOID)(ULONG_PTR)0x40000000;
    ex_line("lowest above highest", section, here, NULL, 0, 0, 0x1000, 0, PAGE_READWRITE, &parameter, 1);
    requirements.LowestStartingAddress = NULL;
    requirements.HighestEndingAddress = NULL;
    requirements.Alignment = 0x200000;
    ex_line("alignment 0x200000", section, here, NULL, 0, 0, 0x1000, 0, PAGE_READWRITE, &parameter, 1);
    requirements.Alignment = 0x8000;
    ex_line("alignment 0x8000", section, here, NULL, 0, 0, 0x1000, 0, PAGE_READWRITE, &parameter, 1);
    requirements.Alignment = 0x30000;
    ex_line("alignment 0x30000", section, here, NULL, 0, 0, 0x1000, 0, PAGE_READWRITE, &parameter, 1);
    requirements.Alignment = 0;
    requirements.HighestEndingAddress = (PVOID)(ULONG_PTR)0x7FFFFFFF;
    ex_line("highest 0x7FFFFFFF in the child", section, child, NULL, 0, 0, 0x1000, 0, PAGE_READWRITE, &parameter, 1);
    MEM_EXTENDED_PARAMETER two[2];
    memset(two, 0, sizeof two);
    two[0] = parameter;
    two[1] = parameter;
    ex_line("the requirements twice", section, here, NULL, 0, 0, 0x1000, 0, PAGE_READWRITE, two, 2);
    two[1].Type = MemExtendedParameterNumaNode;
    two[1].ULong = 0;
    ex_line("requirements and node 0", section, here, NULL, 0, 0, 0x1000, 0, PAGE_READWRITE, two, 2);
    two[1].ULong = 200;
    ex_line("requirements and node 200", section, here, NULL, 0, 0, 0x1000, 0, PAGE_READWRITE, two, 2);
    /* A placeholder replaced by a view. */
    if (alloc2 && map3) {
        SetLastError(0xDEAD);
        char *holder = alloc2(here, NULL, 0x20000, MEM_RESERVE | 0x00040000, PAGE_NOACCESS, NULL, 0);
        printf("placeholder: reserved %d err %lu", holder != NULL, GetLastError());
        if (holder) {
            MEMORY_BASIC_INFORMATION info = {0};
            VirtualQuery(holder, &info, sizeof info);
            printf("; state 0x%lX prot 0x%lX type 0x%lX size 0x%IX", info.State, info.Protect, info.Type, info.RegionSize);
            SetLastError(0xDEAD);
            char *plain = map3(section, here, holder, 0, 0x20000, 0, PAGE_READWRITE, NULL, 0);
            printf("; a plain view there %d err %lu", plain != NULL, GetLastError());
            SetLastError(0xDEAD);
            char *view = map3(section, here, holder, 0, 0x20000, 0x4000, PAGE_READWRITE, NULL, 0);
            printf("; replaced %d err %lu same %d", view != NULL, GetLastError(), view == holder);
            if (view) {
                VirtualQuery(view, &info, sizeof info);
                printf(" state 0x%lX prot 0x%lX type 0x%lX size 0x%IX", info.State, info.Protect, info.Type, info.RegionSize);
                SetLastError(0xDEAD);
                BOOL kept = UnmapViewOfFileEx(view, 0x2);
                printf("; unmapped keeping the placeholder %d err %lu", kept, GetLastError());
                VirtualQuery(holder, &info, sizeof info);
                printf(" state 0x%lX type 0x%lX", info.State, info.Type);
            }
            SetLastError(0xDEAD);
            BOOL freed = VirtualFree(holder, 0, MEM_RELEASE);
            printf("; released %d err %lu", freed, GetLastError());
        }
        printf("\n");
    }
    /* An image. */
    char path[MAX_PATH];
    sprintf(path, "%s\\fixed-x%d.dll", own_folder, sizeof(void *) == 8 ? 64 : 86);
    HANDLE file = CreateFileA(path, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    HANDLE image = CreateFileMappingW(file, NULL, PAGE_READONLY | SEC_IMAGE, 0, 0, NULL);
    ex_line("image first", image, here, NULL, 0, 0, 0, 0, PAGE_READONLY, NULL, 0);
    PVOID held = NULL;
    SIZE_T length = 0;
    nt_map(image, here, &held, 0, 0, NULL, &length, 2, 0, PAGE_READONLY);
    ex_line("image second", image, here, NULL, 0, 0, 0, 0, PAGE_READONLY, NULL, 0);
    ex_line("image readwrite", image, here, NULL, 0, 0, 0, 0, PAGE_READWRITE, NULL, 0);
    if (held) nt_unmap(here, held);
    CloseHandle(image);
    CloseHandle(file);
    CloseHandle(event);
    CloseHandle(section);
}

/* ---- the last error after a call that succeeds ------------------------- */

static void last_errors(void) {
    HANDLE here = GetCurrentProcess();
    SetLastError(0xDEAD);
    HANDLE section = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 0x20000, NULL);
    printf("last error after: CreateFileMapping (no name) %lu", GetLastError());
    SetLastError(0xDEAD);
    HANDLE named = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 0x20000, L"otw-probe-2406-section");
    printf("; CreateFileMapping (a new name) %lu", GetLastError());
    SetLastError(0xDEAD);
    HANDLE opened = OpenFileMappingW(FILE_MAP_READ, FALSE, L"otw-probe-2406-section");
    printf("; OpenFileMapping %lu", GetLastError());
    SetLastError(0xDEAD);
    char *view = MapViewOfFile(section, FILE_MAP_WRITE, 0, 0, 0);
    printf("; MapViewOfFile %lu", GetLastError());
    SetLastError(0xDEAD);
    char *view_ex = MapViewOfFileEx(section, FILE_MAP_READ, 0, 0, 0x1000, NULL);
    printf("; MapViewOfFileEx %lu", GetLastError());
    char *view3 = NULL, *view_numa = NULL, *view_child = NULL;
    if (map3) {
        SetLastError(0xDEAD);
        view3 = map3(section, here, NULL, 0, 0x1000, 0, PAGE_READWRITE, NULL, 0);
        printf("; MapViewOfFile3 %lu", GetLastError());
        SetLastError(0xDEAD);
        view_child = map3(section, child, NULL, 0, 0x1000, 0, PAGE_READWRITE, NULL, 0);
        printf("; MapViewOfFile3 in the child %lu", GetLastError());
    }
    if (map_numa2) {
        SetLastError(0xDEAD);
        view_numa = map_numa2(section, here, 0, NULL, 0x1000, 0, PAGE_READWRITE, 0xFFFFFFFF);
        printf("; MapViewOfFileNuma2 %lu", GetLastError());
    }
    SetLastError(0xDEAD);
    FlushViewOfFile(view, 0);
    printf("; FlushViewOfFile %lu", GetLastError());
    MEMORY_BASIC_INFORMATION info;
    SetLastError(0xDEAD);
    VirtualQuery(view, &info, sizeof info);
    printf("; VirtualQuery %lu", GetLastError());
    SetLastError(0xDEAD);
    VirtualQueryEx(child, view_child, &info, sizeof info);
    printf("; VirtualQueryEx %lu", GetLastError());
    DWORD old = 0;
    SetLastError(0xDEAD);
    VirtualProtect(view, 0x1000, PAGE_READONLY, &old);
    printf("; VirtualProtect %lu", GetLastError());
    SetLastError(0xDEAD);
    char *memory = VirtualAlloc(NULL, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    printf("; VirtualAlloc %lu", GetLastError());
    SetLastError(0xDEAD);
    char *there = VirtualAllocEx(child, NULL, 0x2000, MEM_RESERVE, PAGE_READWRITE);
    printf("; VirtualAllocEx %lu", GetLastError());
    VirtualAllocEx(child, there, 0x1000, MEM_COMMIT, PAGE_READWRITE);
    char buffer[16] = {0};
    SIZE_T done = 0;
    SetLastError(0xDEAD);
    BOOL ok = ReadProcessMemory(child, there, buffer, 16, &done);
    printf("; ReadProcessMemory (%d) %lu", ok, GetLastError());
    SetLastError(0xDEAD);
    ok = WriteProcessMemory(child, there, buffer, 16, &done);
    printf("; WriteProcessMemory (%d) %lu", ok, GetLastError());
    SetLastError(0xDEAD);
    ok = ReadProcessMemory(here, memory, buffer, 16, &done);
    printf("; ReadProcessMemory of itself (%d) %lu", ok, GetLastError());
    SetLastError(0xDEAD);
    UnmapViewOfFile(view_ex);
    printf("; UnmapViewOfFile %lu", GetLastError());
    SetLastError(0xDEAD);
    VirtualFree(memory, 0, MEM_RELEASE);
    printf("; VirtualFree %lu", GetLastError());
    SetLastError(0xDEAD);
    CloseHandle(opened);
    printf("; CloseHandle %lu\n", GetLastError());

    /* No bytes. */
    char *free_place = VirtualAllocEx(child, NULL, 0x10000, MEM_RESERVE, PAGE_NOACCESS);
    VirtualFreeEx(child, free_place, 0, MEM_RELEASE);
    char *read_only = VirtualAllocEx(child, NULL, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_READONLY);
    char *no_access = VirtualAllocEx(child, NULL, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_NOACCESS);
    static const char *const labels[] = {"committed", "reserved", "free", "read-only", "no access", "null", "a view"};
    char *places[7];
    places[0] = there;
    places[1] = there + 0x1000;
    places[2] = free_place;
    places[3] = read_only;
    places[4] = no_access;
    places[5] = NULL;
    places[6] = view_child;
    for (int i = 0; i < 7; i++) {
        done = 0xDEAD;
        SetLastError(0xDEAD);
        ok = WriteProcessMemory(child, places[i], buffer, 0, &done);
        printf("no bytes to %s: write %d err %lu count 0x%IX", labels[i], ok, GetLastError(), done);
        done = 0xDEAD;
        SetLastError(0xDEAD);
        ok = ReadProcessMemory(child, places[i], buffer, 0, &done);
        printf("; read %d err %lu count 0x%IX", ok, GetLastError(), done);
        done = 0xDEAD;
        SetLastError(0xDEAD);
        ok = WriteProcessMemory(child, places[i], buffer, 1, &done);
        printf("; one byte: write %d err %lu count 0x%IX", ok, GetLastError(), done);
        done = 0xDEAD;
        SetLastError(0xDEAD);
        ok = ReadProcessMemory(child, places[i], buffer, 1, &done);
        printf("; read %d err %lu count 0x%IX\n", ok, GetLastError(), done);
    }
    /* The same of the caller's own process. */
    char *mine = VirtualAlloc(NULL, 0x2000, MEM_RESERVE, PAGE_READWRITE);
    VirtualAlloc(mine, 0x1000, MEM_COMMIT, PAGE_READWRITE);
    for (int i = 0; i < 2; i++) {
        done = 0xDEAD;
        SetLastError(0xDEAD);
        ok = WriteProcessMemory(here, mine + 0x1000 * i, buffer, 0, &done);
        printf("no bytes to its own %s: write %d err %lu count 0x%IX", labels[i], ok, GetLastError(), done);
        done = 0xDEAD;
        SetLastError(0xDEAD);
        ok = ReadProcessMemory(here, mine + 0x1000 * i, buffer, 0, &done);
        printf("; read %d err %lu count 0x%IX\n", ok, GetLastError(), done);
    }
    if (view3) UnmapViewOfFile(view3);
    if (view_numa) UnmapViewOfFile(view_numa);
    UnmapViewOfFile(view);
    CloseHandle(named);
    CloseHandle(section);
}

int main(void) {
    HMODULE ntdll = GetModuleHandleA("ntdll.dll");
    HMODULE kernelbase = GetModuleHandleA("kernelbase.dll");
    nt_map = (MapFn)GetProcAddress(ntdll, "NtMapViewOfSection");
    nt_map_ex = (MapExFn)GetProcAddress(ntdll, "NtMapViewOfSectionEx");
    nt_unmap = (UnmapFn)GetProcAddress(ntdll, "NtUnmapViewOfSection");
    map3 = (Map3Fn)GetProcAddress(kernelbase, "MapViewOfFile3");
    map_numa2 = (MapNuma2Fn)GetProcAddress(kernelbase, "MapViewOfFileNuma2");
    alloc2 = (Alloc2Fn)GetProcAddress(kernelbase, "VirtualAlloc2");
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("pointer %d\n", (int)sizeof(void *));

    char program[MAX_PATH];
    GetModuleFileNameA(NULL, program, MAX_PATH);
    strcpy(own_folder, program);
    *strrchr(own_folder, '\\') = 0;
    GetSystemDirectoryA(system_folder, MAX_PATH);
    STARTUPINFOA startup = {sizeof startup};
    PROCESS_INFORMATION started;
    if (!CreateProcessA(program, NULL, NULL, NULL, FALSE, CREATE_SUSPENDED, NULL, NULL, &startup, &started)) {
        printf("no child: err %lu\n", GetLastError());
        return 1;
    }
    child = started.hProcess;

    static const char *kernel32_names[] = {"AddVectoredExceptionHandler", "RemoveVectoredExceptionHandler", "AddVectoredContinueHandler",
                                           "RemoveVectoredContinueHandler", "HeapAlloc", "HeapFree", "CreateFileW", "GetLastError", "ExitProcess", NULL};
    static const char *ntdll_names[] = {"NtClose", "NtMapViewOfSection", "ZwMapViewOfSection", "RtlAllocateHeap", "memcpy", NULL};
    static const char *version_names[] = {"GetFileVersionInfoW", "VerQueryValueW", NULL};
    static const char *user32_names[] = {"MessageBoxW", "DefWindowProcW", NULL};
    static const char *advapi32_names[] = {"RegOpenKeyExW", "EventRegister", NULL};
    exports_of("kernel32.dll", kernel32_names);
    exports_of("ntdll.dll", ntdll_names);
    exports_of("kernelbase.dll", kernel32_names);
    exports_of("version.dll", version_names);
    exports_of("user32.dll", user32_names);
    exports_of("advapi32.dll", advapi32_names);
    data_file("version.dll", "GetFileVersionInfoW");
    data_file("kernel32.dll", "CreateFileW");
    finding("version.dll");
    images("fixed");
    images("aslr");
    other_views();
    extended();
    last_errors();
    TerminateProcess(child, 0);
    CloseHandle(started.hThread);
    CloseHandle(child);
    return 0;
}
