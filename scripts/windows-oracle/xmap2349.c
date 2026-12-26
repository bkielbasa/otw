/* Views of a section mapped into ANOTHER process, measured for #2349:
 * NtMapViewOfSection / NtUnmapViewOfSection with a child's handle (a
 * paging-file section, a file's, an image's), what VirtualQueryEx says
 * of the view there, what is refused and with which status, KERNELBASE's
 * MapViewOfFile3 / MapViewOfFileNuma2 / UnmapViewOfFile2 with the child's
 * handle, a system DLL as a file (attributes, opening, finding), and
 * ReadProcessMemory / WriteProcessMemory of the child where they fail.
 *
 * The child is this program again, started suspended (it never runs) and
 * terminated at the end. One line per case: `LABEL: part; part`. No
 * address is printed: `on64k` says whether a base is on 64 KiB, `same`
 * whether it is the address asked for.
 *
 * cl /nologo /W3 /MT xmap2349.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef LONG NTSTATUS;
typedef NTSTATUS(NTAPI *MapFn)(HANDLE, HANDLE, PVOID *, ULONG_PTR, SIZE_T, LARGE_INTEGER *, SIZE_T *, DWORD, ULONG, ULONG);
typedef NTSTATUS(NTAPI *UnmapFn)(HANDLE, PVOID);
typedef NTSTATUS(NTAPI *ReadFn)(HANDLE, PVOID, PVOID, SIZE_T, SIZE_T *);
typedef PVOID(WINAPI *Map3Fn)(HANDLE, HANDLE, PVOID, ULONG64, SIZE_T, ULONG, ULONG, void *, ULONG);
typedef PVOID(WINAPI *MapNuma2Fn)(HANDLE, HANDLE, ULONG64, PVOID, SIZE_T, ULONG, ULONG, ULONG);
typedef BOOL(WINAPI *Unmap2Fn)(HANDLE, PVOID, ULONG);

static MapFn nt_map;
static UnmapFn nt_unmap;
static ReadFn nt_read, nt_write;
static HANDLE child;

static void query(HANDLE process, char *at) {
    MEMORY_BASIC_INFORMATION info;
    if (!VirtualQueryEx(process, at, &info, sizeof info)) {
        printf("; query err %lu", GetLastError());
        return;
    }
    if (info.State == MEM_FREE) {
        printf("; query free");
        return;
    }
    printf("; query base+0x%IX alloc+0x%IX ap 0x%lX size 0x%IX state 0x%lX prot 0x%lX type 0x%lX", (SIZE_T)((char *)info.BaseAddress - at),
           (SIZE_T)(at - (char *)info.AllocationBase), info.AllocationProtect, info.RegionSize, info.State, info.Protect, info.Type);
}

/* One NtMapViewOfSection into `process`: the status, the base (on 64
 * KiB? the one asked for?), the size out, the view as the process has
 * it. The view's address (NULL when none). */
static char *map(const char *label, HANDLE section, HANDLE process, char *wanted, ULONGLONG offset, int with_offset, SIZE_T size, ULONG protect) {
    PVOID base = wanted;
    SIZE_T length = size;
    LARGE_INTEGER at;
    at.QuadPart = (LONGLONG)offset;
    NTSTATUS status = nt_map(section, process, &base, 0, 0, with_offset ? &at : NULL, &length, 2, 0, protect);
    printf("%s: status 0x%08lX", label, (ULONG)status);
    if (status < 0) {
        printf("; base %s; size 0x%IX\n", base == (PVOID)wanted ? "unchanged" : "changed", length);
        return NULL;
    }
    printf("; on64k %d; same %d; size 0x%IX; offset 0x%llX", ((ULONG_PTR)base & 0xFFFF) == 0, wanted != NULL && base == (PVOID)wanted, length,
           (ULONGLONG)at.QuadPart);
    query(process, base);
    printf("\n");
    return base;
}

static void unmap(const char *label, HANDLE process, char *at) {
    printf("%s: status 0x%08lX\n", label, (ULONG)nt_unmap(process, at));
}

static void paging_file(void) {
    char buffer[16] = {0};
    SIZE_T done = 0xDEAD;
    HANDLE section = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 0x23000, NULL);
    char *mine = MapViewOfFile(section, FILE_MAP_WRITE, 0, 0, 0);
    char *whole = map("paging rw whole", section, child, NULL, 0, 0, 0, PAGE_READWRITE);
    strcpy(mine + 0x10, "from the parent");
    BOOL read = ReadProcessMemory(child, whole + 0x10, buffer, 16, &done);
    printf("paging shared: read %d \"%s\" %Iu", read, buffer, done);
    BOOL wrote = WriteProcessMemory(child, whole + 0x40, "from the child", 15, &done);
    printf("; write %d %Iu \"%s\"\n", wrote, done, mine + 0x40);

    char *part = map("paging ro 0x800 bytes", section, child, NULL, 0, 1, 0x800, PAGE_READONLY);
    map("paging offset 0x1000", section, child, NULL, 0x1000, 1, 0x1000, PAGE_READWRITE);
    char *second = map("paging offset 0x10000 rest", section, child, NULL, 0x10000, 1, 0, PAGE_READWRITE);
    map("paging offset past the end", section, child, NULL, 0x30000, 1, 0, PAGE_READWRITE);
    map("paging size past the end", section, child, NULL, 0, 1, 0x24000, PAGE_READWRITE);
    map("paging execute of rw", section, child, NULL, 0, 0, 0, PAGE_EXECUTE_READ);
    map("paging writecopy", section, child, NULL, 0, 0, 0x1000, PAGE_WRITECOPY);
    map("paging noaccess", section, child, NULL, 0, 0, 0x1000, PAGE_NOACCESS);
    map("paging protection 0", section, child, NULL, 0, 0, 0x1000, 0);
    map("paging at a view", section, child, whole, 0, 0, 0x1000, PAGE_READWRITE);
    map("paging at base+0x1000", section, child, whole + 0x1000, 0, 0, 0x1000, PAGE_READWRITE);

    /* Unmapping there. */
    unmap("unmap inside", child, second + 0x1000);
    unmap("unmap inside again", child, second + 0x1000);
    unmap("unmap base", child, part);
    unmap("unmap base again", child, part);
    unmap("unmap null", child, NULL);
    char *private = VirtualAllocEx(child, NULL, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    unmap("unmap private memory", child, private);
    unmap("unmap handle 0x12344", (HANDLE)(ULONG_PTR)0x12344, whole);
    unmap("unmap handle null", NULL, whole);

    /* At an address that is free there (the view unmapped a moment ago). */
    char *again = map("paging at a free address", section, child, part, 0, 0, 0x1000, PAGE_READWRITE);
    if (again) nt_unmap(child, again);

    /* The process handle. */
    HANDLE event = CreateEventW(NULL, TRUE, FALSE, NULL);
    map("process handle 0x12344", section, (HANDLE)(ULONG_PTR)0x12344, NULL, 0, 0, 0, PAGE_READWRITE);
    map("process handle null", section, NULL, NULL, 0, 0, 0, PAGE_READWRITE);
    map("process handle an event", section, event, NULL, 0, 0, 0, PAGE_READWRITE);
    static const struct {
        const char *label;
        DWORD access;
    } rights[] = {{"process query only", PROCESS_QUERY_INFORMATION},
                  {"process vm_operation", PROCESS_VM_OPERATION | PROCESS_QUERY_INFORMATION},
                  {"process vm_read vm_write", PROCESS_VM_READ | PROCESS_VM_WRITE | PROCESS_QUERY_INFORMATION}};
    for (int i = 0; i < 3; i++) {
        HANDLE limited = NULL;
        DuplicateHandle(GetCurrentProcess(), child, GetCurrentProcess(), &limited, rights[i].access, FALSE, 0);
        char *view = map(rights[i].label, section, limited, NULL, 0, 0, 0x1000, PAGE_READWRITE);
        if (view) {
            char label[64];
            sprintf(label, "unmap %s", rights[i].label);
            unmap(label, limited, view);
            nt_unmap(child, view);
        }
        CloseHandle(limited);
    }

    /* The section handle. */
    map("section handle 0x12344", (HANDLE)(ULONG_PTR)0x12344, child, NULL, 0, 0, 0, PAGE_READWRITE);
    map("section handle an event", event, child, NULL, 0, 0, 0, PAGE_READWRITE);
    HANDLE reader = NULL;
    DuplicateHandle(GetCurrentProcess(), section, GetCurrentProcess(), &reader, SECTION_MAP_READ, FALSE, 0);
    map("section map_read rw", reader, child, NULL, 0, 0, 0x1000, PAGE_READWRITE);
    char *read_only = map("section map_read ro", reader, child, NULL, 0, 0, 0x1000, PAGE_READONLY);
    if (read_only) nt_unmap(child, read_only);

    /* The view outlives the section's handles. */
    CloseHandle(reader);
    UnmapViewOfFile(mine);
    CloseHandle(section);
    memset(buffer, 0, sizeof buffer);
    read = ReadProcessMemory(child, whole + 0x10, buffer, 16, &done);
    printf("paging section closed: read %d \"%s\"\n", read, buffer);
    unmap("unmap after close", child, whole);
    CloseHandle(event);
}

static void file_backed(void) {
    char path[MAX_PATH], buffer[16] = {0};
    SIZE_T done = 0;
    GetTempPathA(MAX_PATH, path);
    strcat(path, "xmap2349.bin");
    HANDLE file = CreateFileA(path, GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, CREATE_ALWAYS, 0, NULL);
    char *bytes = calloc(1, 0x12800);
    DWORD written = 0;
    strcpy(bytes + 0x20, "in the file");
    strcpy(bytes + 0x10020, "second part");
    WriteFile(file, bytes, 0x12800, &written, NULL);
    HANDLE read_only = CreateFileMappingW(file, NULL, PAGE_READONLY, 0, 0, NULL);
    char *view = map("file ro whole", read_only, child, NULL, 0, 0, 0, PAGE_READONLY);
    BOOL read = view && ReadProcessMemory(child, view + 0x20, buffer, 12, &done);
    printf("file shared: read %d \"%s\"\n", read, buffer);
    map("file ro mapped rw", read_only, child, NULL, 0, 0, 0, PAGE_READWRITE);
    map("file ro writecopy", read_only, child, NULL, 0, 0, 0x1000, PAGE_WRITECOPY);
    char *second = map("file ro offset 0x10000", read_only, child, NULL, 0x10000, 1, 0, PAGE_READONLY);
    memset(buffer, 0, sizeof buffer);
    read = second && ReadProcessMemory(child, second + 0x20, buffer, 12, &done);
    printf("file offset: read %d \"%s\"\n", read, buffer);
    if (view) unmap("unmap file view", child, view);
    if (second) nt_unmap(child, second);
    CloseHandle(read_only);

    HANDLE writable = CreateFileMappingW(file, NULL, PAGE_READWRITE, 0, 0, NULL);
    view = map("file rw whole", writable, child, NULL, 0, 0, 0, PAGE_READWRITE);
    BOOL wrote = view && WriteProcessMemory(child, view + 0x60, "by the child", 13, &done);
    char *mine = MapViewOfFile(writable, FILE_MAP_READ, 0, 0, 0);
    printf("file written there: write %d; my view \"%s\"", wrote, mine ? mine + 0x60 : "");
    if (view) nt_unmap(child, view);
    if (mine) UnmapViewOfFile(mine);
    CloseHandle(writable);
    DWORD got = 0;
    memset(buffer, 0, sizeof buffer);
    SetFilePointer(file, 0x60, NULL, FILE_BEGIN);
    ReadFile(file, buffer, 13, &got, NULL);
    printf("; the file \"%s\"\n", buffer);
    CloseHandle(file);
    DeleteFileA(path);
    free(bytes);
}

/* A system DLL: as a file, and its image mapped into the child. */
static void system_dll(const char *name) {
    char path[MAX_PATH], label[96];
    GetSystemDirectoryA(path, MAX_PATH);
    strcat(path, "\\");
    strcat(path, name);
    DWORD attributes = GetFileAttributesA(path);
    printf("%s file: attributes 0x%lX", name, attributes);
    WIN32_FIND_DATAA found;
    HANDLE find = FindFirstFileA(path, &found);
    printf("; find %d \"%s\" attributes 0x%lX nonempty %d", find != INVALID_HANDLE_VALUE, find != INVALID_HANDLE_VALUE ? found.cFileName : "",
           find != INVALID_HANDLE_VALUE ? found.dwFileAttributes : 0, find != INVALID_HANDLE_VALUE && (found.nFileSizeLow | found.nFileSizeHigh) != 0);
    if (find != INVALID_HANDLE_VALUE) FindClose(find);
    SetLastError(0);
    HANDLE writer = CreateFileA(path, GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    printf("; open for writing %d err %lu", writer != INVALID_HANDLE_VALUE, GetLastError());
    if (writer != INVALID_HANDLE_VALUE) CloseHandle(writer);
    SetLastError(0);
    HANDLE file = CreateFileA(path, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    printf("; open for reading %d err %lu", file != INVALID_HANDLE_VALUE, GetLastError());
    char head[2] = {0};
    DWORD got = 0;
    ReadFile(file, head, 2, &got, NULL);
    printf("; starts \"%c%c\"", head[0] ? head[0] : '?', head[1] ? head[1] : '?');
    DWORD ignored = 0;
    DWORD version_size = GetFileVersionInfoSizeA(path, &ignored);
    printf("; version info %d\n", version_size != 0);

    SetLastError(0);
    HANDLE image = CreateFileMappingW(file, NULL, PAGE_READONLY | SEC_IMAGE, 0, 0, NULL);
    printf("%s image section: %d err %lu\n", name, image != NULL, GetLastError());
    sprintf(label, "%s image ro", name);
    char *view = map(label, image, child, NULL, 0, 0, 0, PAGE_READONLY);
    if (view) {
        char start[2] = {0};
        SIZE_T done = 0;
        BOOL read = ReadProcessMemory(child, view, start, 2, &done);
        printf("%s image there: read %d \"%c%c\"\n", name, read, start[0], start[1]);
    }
    sprintf(label, "%s image ro again", name);
    char *again = map(label, image, child, NULL, 0, 0, 0, PAGE_READONLY);
    sprintf(label, "%s image rw", name);
    char *writable = map(label, image, child, NULL, 0, 0, 0, PAGE_READWRITE);
    sprintf(label, "%s image execute_read", name);
    char *executable = map(label, image, child, NULL, 0, 0, 0, PAGE_EXECUTE_READ);
    sprintf(label, "%s image 0x1000 bytes", name);
    char *part = map(label, image, child, NULL, 0, 0, 0x1000, PAGE_READONLY);
    sprintf(label, "%s image here", name);
    char *mine = map(label, image, GetCurrentProcess(), NULL, 0, 0, 0, PAGE_READONLY);
    if (view) {
        sprintf(label, "unmap %s image", name);
        unmap(label, child, view);
    }
    if (again) nt_unmap(child, again);
    if (writable) nt_unmap(child, writable);
    if (executable) nt_unmap(child, executable);
    if (part) nt_unmap(child, part);
    if (mine) nt_unmap(GetCurrentProcess(), mine);
    CloseHandle(image);

    /* The same file as data. */
    HANDLE data = CreateFileMappingW(file, NULL, PAGE_READONLY, 0, 0, NULL);
    sprintf(label, "%s data ro", name);
    view = map(label, data, child, NULL, 0, 0, 0x1000, PAGE_READONLY);
    if (view) nt_unmap(child, view);
    CloseHandle(data);
    CloseHandle(file);
}

static void win32_forms(void) {
    HMODULE base = GetModuleHandleA("kernelbase.dll");
    Map3Fn map3 = (Map3Fn)GetProcAddress(base, "MapViewOfFile3");
    MapNuma2Fn numa2 = (MapNuma2Fn)GetProcAddress(base, "MapViewOfFileNuma2");
    Unmap2Fn unmap2 = (Unmap2Fn)GetProcAddress(base, "UnmapViewOfFile2");
    printf("kernelbase: MapViewOfFile3 %d MapViewOfFileNuma2 %d UnmapViewOfFile2 %d\n", map3 != NULL, numa2 != NULL, unmap2 != NULL);
    if (!map3 || !numa2 || !unmap2) return;
    HANDLE section = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 0x23000, NULL);
    SetLastError(0xDEAD);
    char *view = numa2(section, child, 0, NULL, 0, 0, PAGE_READWRITE, 0xFFFFFFFF);
    printf("numa2 whole: %d on64k %d err %lu", view != NULL, ((ULONG_PTR)view & 0xFFFF) == 0, GetLastError());
    query(child, view);
    printf("\n");
    SetLastError(0xDEAD);
    char *third = map3(section, child, NULL, 0x10000, 0x800, 0, PAGE_READONLY, NULL, 0);
    printf("map3 offset 0x10000 0x800 bytes ro: %d on64k %d err %lu", third != NULL, ((ULONG_PTR)third & 0xFFFF) == 0, GetLastError());
    query(child, third);
    printf("\n");
    static const struct {
        const char *label;
        ULONG64 offset;
        SIZE_T size;
        ULONG protect;
        int process; /* 0 the child, 1 a value that is no handle, 2 NULL */
        int section; /* 0 the section, 1 a value that is no handle */
        int at; /* 0 anywhere, 1 at the first view, 2 at it + 0x1000 */
    } refused[] = {
        {"offset 0x1000", 0x1000, 0x1000, PAGE_READWRITE, 0, 0, 0},
        {"size past the end", 0, 0x24000, PAGE_READWRITE, 0, 0, 0},
        {"execute of rw", 0, 0, PAGE_EXECUTE_READ, 0, 0, 0},
        {"process 0x12344", 0, 0, PAGE_READWRITE, 1, 0, 0},
        {"process null", 0, 0, PAGE_READWRITE, 2, 0, 0},
        {"section 0x12344", 0, 0, PAGE_READWRITE, 0, 1, 0},
        {"at a view", 0, 0x1000, PAGE_READWRITE, 0, 0, 1},
        {"at base+0x1000", 0, 0x1000, PAGE_READWRITE, 0, 0, 2},
    };
    for (int i = 0; i < (int)(sizeof refused / sizeof refused[0]); i++) {
        HANDLE process = refused[i].process == 0 ? child : refused[i].process == 1 ? (HANDLE)(ULONG_PTR)0x12344 : NULL;
        HANDLE mapping = refused[i].section == 0 ? section : (HANDLE)(ULONG_PTR)0x12344;
        char *at = refused[i].at == 0 ? NULL : refused[i].at == 1 ? view : view + 0x1000;
        SetLastError(0xDEAD);
        char *a = numa2(mapping, process, refused[i].offset, at, refused[i].size, 0, refused[i].protect, 0xFFFFFFFF);
        printf("numa2 %s: %d err %lu", refused[i].label, a != NULL, GetLastError());
        if (a) unmap2(process, a, 0);
        SetLastError(0xDEAD);
        char *b = map3(mapping, process, at, refused[i].offset, refused[i].size, 0, refused[i].protect, NULL, 0);
        printf("; map3 %d err %lu\n", b != NULL, GetLastError());
        if (b) unmap2(process, b, 0);
    }
    SetLastError(0xDEAD);
    BOOL done = unmap2(child, third + 0x400, 0);
    printf("unmap2 inside: %d err %lu", done, GetLastError());
    SetLastError(0xDEAD);
    done = unmap2(child, third + 0x400, 0);
    printf("; again %d err %lu", done, GetLastError());
    SetLastError(0xDEAD);
    done = unmap2((HANDLE)(ULONG_PTR)0x12344, view, 0);
    printf("; handle 0x12344 %d err %lu", done, GetLastError());
    SetLastError(0xDEAD);
    done = unmap2(child, view, 0);
    printf("; base %d err %lu\n", done, GetLastError());
    CloseHandle(section);
}

/* ReadProcessMemory and WriteProcessMemory of the child where the memory
 * is not all there: one committed page, then a reserved one. */
static void remote_memory(void) {
    char *page = VirtualAllocEx(child, NULL, 0x20000, MEM_RESERVE, PAGE_READWRITE);
    VirtualAllocEx(child, page, 0x1000, MEM_COMMIT, PAGE_READWRITE);
    static char buffer[0x3000];
    static const struct {
        const char *label;
        SIZE_T from, size;
        int null_buffer;
    } cases[] = {{"committed", 0, 0x1000, 0},   {"across the end", 0x800, 0x1000, 0}, {"reserved", 0x1000, 0x10, 0},
                 {"no bytes", 0, 0, 0},         {"no bytes reserved", 0x1000, 0, 0},  {"null buffer", 0, 0x10, 1},
                 {"null buffer no bytes", 0, 0, 1}};
    for (int i = 0; i < (int)(sizeof cases / sizeof cases[0]); i++) {
        char *to = cases[i].null_buffer ? NULL : buffer;
        SIZE_T done = 0xDEAD;
        SetLastError(0xDEAD);
        BOOL ok = ReadProcessMemory(child, page + cases[i].from, to, cases[i].size, &done);
        printf("read %s: %d err %lu count 0x%IX", cases[i].label, ok, GetLastError(), done);
        done = 0xDEAD;
        NTSTATUS status = nt_read(child, page + cases[i].from, to, cases[i].size, &done);
        printf("; nt 0x%08lX count 0x%IX", (ULONG)status, done);
        done = 0xDEAD;
        SetLastError(0xDEAD);
        ok = WriteProcessMemory(child, page + cases[i].from, to, cases[i].size, &done);
        printf("; write %d err %lu count 0x%IX", ok, GetLastError(), done);
        done = 0xDEAD;
        status = nt_write(child, page + cases[i].from, to, cases[i].size, &done);
        printf("; nt 0x%08lX count 0x%IX\n", (ULONG)status, done);
    }
    SIZE_T done = 0xDEAD;
    SetLastError(0xDEAD);
    BOOL ok = ReadProcessMemory(child, NULL, buffer, 0x10, &done);
    printf("read address null: %d err %lu count 0x%IX", ok, GetLastError(), done);
    done = 0xDEAD;
    SetLastError(0xDEAD);
    ok = ReadProcessMemory((HANDLE)(ULONG_PTR)0x12344, page, buffer, 0x10, &done);
    printf("; handle 0x12344 %d err %lu count 0x%IX", ok, GetLastError(), done);
    done = 0xDEAD;
    printf("; nt 0x%08lX count 0x%IX\n", (ULONG)nt_read((HANDLE)(ULONG_PTR)0x12344, page, buffer, 0x10, &done), done);
    VirtualFreeEx(child, page, 0, MEM_RELEASE);
}

int main(void) {
    HMODULE ntdll = GetModuleHandleA("ntdll.dll");
    nt_map = (MapFn)GetProcAddress(ntdll, "NtMapViewOfSection");
    nt_unmap = (UnmapFn)GetProcAddress(ntdll, "NtUnmapViewOfSection");
    nt_read = (ReadFn)GetProcAddress(ntdll, "NtReadVirtualMemory");
    nt_write = (ReadFn)GetProcAddress(ntdll, "NtWriteVirtualMemory");
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("pointer %d\n", (int)sizeof(void *));

    char program[MAX_PATH];
    GetModuleFileNameA(NULL, program, MAX_PATH);
    STARTUPINFOA startup = {sizeof startup};
    PROCESS_INFORMATION started;
    if (!CreateProcessA(program, NULL, NULL, NULL, FALSE, CREATE_SUSPENDED, NULL, NULL, &startup, &started)) {
        printf("no child: err %lu\n", GetLastError());
        return 1;
    }
    child = started.hProcess;
    paging_file();
    file_backed();
    system_dll("version.dll");
    system_dll("ntdll.dll");
    win32_forms();
    remote_memory();
    TerminateProcess(child, 0);
    CloseHandle(started.hThread);
    CloseHandle(child);
    return 0;
}
