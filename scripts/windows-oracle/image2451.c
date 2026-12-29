/* The file of a loaded image, and what LoadLibraryEx as a data file left
 * open (#2451):
 *
 *  open      a file held in one way (nothing, a running exe, a DLL loaded
 *            plainly, as an image resource, as a data file, as an
 *            exclusive one, an image section's handle, an image view, a
 *            data view) opened with each access and share mode;
 *  make      the same with each creation disposition;
 *  change    the same deleted (DeleteFile, FILE_FLAG_DELETE_ON_CLOSE, the
 *            disposition classes), renamed, replaced, copied over, linked,
 *            its attributes and a stream of it written; each on a file and
 *            a holder of its own, with what is at the names after;
 *  after     the holder gone (freed, ended, terminated, crashed): opened
 *            for writing and deleted at once;
 *  before    a writer there first, then the load;
 *  update    what an updater does: the old file renamed, the new one put
 *            in its place, the old one deleted now and later;
 *  names     an API set's name as a data file, a system DLL loaded later
 *            and freed again, LoadString of a view without its bit.
 *
 * One line per case: `HOLDER | CASE: result`, `ok` or `err N`. A name's
 * state is `-` (nothing), `I` (the image), `T` (the other file), `dir` or
 * `?N` (GetFileAttributes failed with N).
 *
 * cl /nologo /W3 /MT image2451.c */
#define _CRT_SECURE_NO_WARNINGS
#define _WIN32_WINNT 0x0A00
#define UNICODE
#include <windows.h>
#include <psapi.h>
#include <shellapi.h>
#include <errno.h>
#include <stdlib.h>
#include <stdio.h>
#include <string.h>
#pragma comment(lib, "user32.lib")
#pragma comment(lib, "advapi32.lib")
#pragma comment(lib, "psapi.lib")
#pragma comment(lib, "shell32.lib")

#define DIR L"C:\\Image2451Dir"
#define ALL (FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)

static wchar_t self[MAX_PATH], dll[MAX_PATH];
static wchar_t target[MAX_PATH], other[MAX_PATH], third[MAX_PATH];

enum Kind { NONE, EXE, DLL_, IMAGE, DATA, EXCLUSIVE, SECTION, VIEW, DATAVIEW, KINDS };
static const char *kinds[] = { "none", "exe", "dll", "image", "data", "exclusive", "section", "view", "dataview" };

static HANDLE child, go;
static HMODULE module;
static HANDLE section;
static void *view;

static const char *said(BOOL ok)
{
    static char text[8][24];
    static int at;
    DWORD error = GetLastError();
    at = (at + 1) & 7;
    if (ok) strcpy(text[at], "ok");
    else sprintf(text[at], "err %lu", error);
    return text[at];
}

static const char *state(const wchar_t *path)
{
    static char text[8][16];
    static int at;
    DWORD attributes = GetFileAttributesW(path);
    at = (at + 1) & 7;
    if (attributes == INVALID_FILE_ATTRIBUTES) {
        DWORD error = GetLastError();
        if (error == ERROR_FILE_NOT_FOUND) return "-";
        sprintf(text[at], "?%lu", error);
    } else if (attributes & FILE_ATTRIBUTE_DIRECTORY) {
        return "dir";
    } else {
        HANDLE file = CreateFileW(path, GENERIC_READ, ALL, NULL, OPEN_EXISTING, 0, NULL);
        char byte = 0;
        DWORD read = 0;
        if (file == INVALID_HANDLE_VALUE) {
            sprintf(text[at], "?%lu", GetLastError());
        } else {
            ReadFile(file, &byte, 1, &read, NULL);
            CloseHandle(file);
            strcpy(text[at], !read ? "empty" : byte == 'M' ? "I" : "T");
        }
    }
    return text[at];
}

static void small_file(const wchar_t *path)
{
    DWORD wrote;
    HANDLE file = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(file, "TTTT", 4, &wrote, NULL);
    CloseHandle(file);
}

/* The folder as it is before a case: the image alone. */
static void fresh(enum Kind kind)
{
    WIN32_FIND_DATAW found;
    HANDLE find;
    int tries;
    CreateDirectoryW(DIR, NULL);
    find = FindFirstFileW(DIR L"\\*", &found);
    if (find != INVALID_HANDLE_VALUE) {
        do {
            wchar_t path[MAX_PATH];
            swprintf(path, MAX_PATH, DIR L"\\%ls", found.cFileName);
            SetFileAttributesW(path, FILE_ATTRIBUTE_NORMAL);
            for (tries = 0; tries < 50 && !DeleteFileW(path) && !(found.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY); tries++) Sleep(20);
        } while (FindNextFileW(find, &found));
        FindClose(find);
    }
    lstrcpyW(target, kind == EXE ? DIR L"\\target.exe" : DIR L"\\target.dll");
    lstrcpyW(other, DIR L"\\other.bin");
    lstrcpyW(third, DIR L"\\third.bin");
    if (!CopyFileW(kind == EXE ? self : dll, target, FALSE)) printf("(no copy: %lu)\n", GetLastError());
}

static BOOL start(const wchar_t *how, const wchar_t *program)
{
    STARTUPINFOW si = { sizeof si };
    PROCESS_INFORMATION pi;
    wchar_t line[3 * MAX_PATH];
    HANDLE ready = CreateEventW(NULL, FALSE, FALSE, L"image2451-ready");
    HANDLE both[2];
    BOOL ok;
    go = CreateEventW(NULL, FALSE, FALSE, L"image2451-go");
    swprintf(line, 3 * MAX_PATH, L"\"%ls\" %ls \"%ls\"", program, how, target);
    ok = CreateProcessW(program, line, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi);
    if (!ok) {
        DWORD error = GetLastError();
        CloseHandle(ready);
        CloseHandle(go);
        SetLastError(error);
        return FALSE;
    }
    CloseHandle(pi.hThread);
    child = pi.hProcess;
    both[0] = ready;
    both[1] = child;
    if (WaitForMultipleObjects(2, both, FALSE, 20000) != WAIT_OBJECT_0) printf("(the child is not ready)\n");
    CloseHandle(ready);
    return TRUE;
}

static BOOL hold(enum Kind kind)
{
    HANDLE file;
    DWORD error;
    switch (kind) {
    case NONE: return TRUE;
    case EXE: return start(L"wait", target);
    case DLL_: return (module = LoadLibraryW(target)) != NULL;
    case IMAGE: return (module = LoadLibraryExW(target, NULL, LOAD_LIBRARY_AS_IMAGE_RESOURCE)) != NULL;
    case DATA: return (module = LoadLibraryExW(target, NULL, LOAD_LIBRARY_AS_DATAFILE)) != NULL;
    case EXCLUSIVE: return (module = LoadLibraryExW(target, NULL, LOAD_LIBRARY_AS_DATAFILE_EXCLUSIVE)) != NULL;
    default: break;
    }
    file = CreateFileW(target, GENERIC_READ, ALL, NULL, OPEN_EXISTING, 0, NULL);
    if (file == INVALID_HANDLE_VALUE) return FALSE;
    section = CreateFileMappingW(file, NULL, PAGE_READONLY | (kind == DATAVIEW ? 0 : SEC_IMAGE), 0, 0, NULL);
    error = GetLastError();
    CloseHandle(file);
    if (!section) {
        SetLastError(error);
        return FALSE;
    }
    if (kind != SECTION) {
        view = MapViewOfFile(section, FILE_MAP_READ, 0, 0, 0);
        CloseHandle(section);
        section = NULL;
    }
    return TRUE;
}

static void let_go(void)
{
    if (child) {
        SetEvent(go);
        WaitForSingleObject(child, 20000);
        CloseHandle(child);
        CloseHandle(go);
    }
    if (module) FreeLibrary(module);
    if (view) UnmapViewOfFile(view);
    if (section) CloseHandle(section);
    child = NULL;
    module = NULL;
    view = NULL;
    section = NULL;
}

static const struct { const char *name; DWORD access; } accesses[] = {
    { "0", 0 },
    { "READ_ATTRIBUTES", FILE_READ_ATTRIBUTES },
    { "WRITE_ATTRIBUTES", FILE_WRITE_ATTRIBUTES },
    { "WRITE_EA", FILE_WRITE_EA },
    { "WRITE_DAC", WRITE_DAC },
    { "GENERIC_READ", GENERIC_READ },
    { "GENERIC_EXECUTE", GENERIC_EXECUTE },
    { "WRITE_DATA", FILE_WRITE_DATA },
    { "APPEND_DATA", FILE_APPEND_DATA },
    { "GENERIC_WRITE", GENERIC_WRITE },
    { "READ|WRITE", GENERIC_READ | GENERIC_WRITE },
    { "DELETE", DELETE },
    { "READ|DELETE", GENERIC_READ | DELETE },
    { "GENERIC_ALL", GENERIC_ALL },
    { "MAXIMUM_ALLOWED", MAXIMUM_ALLOWED },
};

static void opens(enum Kind kind)
{
    static const DWORD shares[] = { 0, FILE_SHARE_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_SHARE_READ | FILE_SHARE_DELETE, ALL };
    int a, s;
    fresh(kind);
    printf("%s | hold: %s\n", kinds[kind], said(hold(kind)));
    for (a = 0; a < sizeof accesses / sizeof *accesses; a++) {
        printf("%s | open %s share 0,R,RW,RD,RWD:", kinds[kind], accesses[a].name);
        for (s = 0; s < 5; s++) {
            HANDLE file = CreateFileW(target, accesses[a].access, shares[s], NULL, OPEN_EXISTING, 0, NULL);
            printf(" %s%s", said(file != INVALID_HANDLE_VALUE), s < 4 ? "," : "\n");
            if (file != INVALID_HANDLE_VALUE) CloseHandle(file);
        }
    }
    let_go();
}

static void makes(enum Kind kind)
{
    static const char *names[] = { "", "CREATE_NEW", "CREATE_ALWAYS", "OPEN_EXISTING", "OPEN_ALWAYS", "TRUNCATE_EXISTING" };
    static const struct { const char *name; DWORD access; } how[] = { { "GENERIC_WRITE", GENERIC_WRITE }, { "GENERIC_READ", GENERIC_READ }, { "0", 0 } };
    int d, a;
    for (d = 1; d <= 5; d++) {
        if (d == OPEN_EXISTING) continue;
        for (a = 0; a < 3; a++) {
            HANDLE file;
            const char *result;
            fresh(kind);
            hold(kind);
            file = CreateFileW(target, how[a].access, ALL, NULL, d, 0, NULL);
            result = said(file != INVALID_HANDLE_VALUE);
            if (file != INVALID_HANDLE_VALUE) CloseHandle(file);
            printf("%s | %s %s: %s; %s\n", kinds[kind], names[d], how[a].name, result, state(target));
            let_go();
        }
    }
}

/* FileDispositionInfo, FileDispositionInfoEx, FileRenameInfo(Ex). */
static const char *dispose(int class, DWORD flags)
{
    HANDLE file = CreateFileW(target, DELETE, ALL, NULL, OPEN_EXISTING, 0, NULL);
    const char *result;
    if (file == INVALID_HANDLE_VALUE) return "no handle";
    result = said(class == FileDispositionInfo ? SetFileInformationByHandle(file, class, &(BOOLEAN){ 1 }, 1) : SetFileInformationByHandle(file, class, &flags, sizeof flags));
    CloseHandle(file);
    return result;
}

static const char *rename_by_handle(const wchar_t *from, const wchar_t *to, int class, DWORD flags)
{
    union { FILE_RENAME_INFO info; char room[sizeof(FILE_RENAME_INFO) + 2 * MAX_PATH]; } all;
    HANDLE file = CreateFileW(from, DELETE, ALL, NULL, OPEN_EXISTING, 0, NULL);
    const char *result;
    if (file == INVALID_HANDLE_VALUE) return "no handle";
    memset(&all, 0, sizeof all);
    all.info.Flags = flags;
    all.info.FileNameLength = 2 * lstrlenW(to);
    lstrcpyW(all.info.FileName, to);
    result = said(SetFileInformationByHandle(file, class, &all, sizeof all));
    CloseHandle(file);
    return result;
}

static const char *change(int which, const char **name)
{
    HANDLE file;
    const char *result;
    wchar_t stream[MAX_PATH];
    switch (which) {
    case 0: *name = "DeleteFile"; return said(DeleteFileW(target));
    case 1:
        *name = "DELETE_ON_CLOSE READ";
        file = CreateFileW(target, GENERIC_READ, ALL, NULL, OPEN_EXISTING, FILE_FLAG_DELETE_ON_CLOSE, NULL);
        result = said(file != INVALID_HANDLE_VALUE);
        if (file != INVALID_HANDLE_VALUE) CloseHandle(file);
        return result;
    case 2: *name = "FileDispositionInfo"; return dispose(FileDispositionInfo, 0);
    case 3: *name = "FileDispositionInfoEx 1 (delete)"; return dispose(FileDispositionInfoEx, 1);
    case 4: *name = "FileDispositionInfoEx 3 (posix)"; return dispose(FileDispositionInfoEx, 3);
    case 5: *name = "FileDispositionInfoEx 5 (image check)"; return dispose(FileDispositionInfoEx, 5);
    case 6: *name = "FileDispositionInfoEx 7 (posix, image check)"; return dispose(FileDispositionInfoEx, 7);
    case 7: *name = "MoveFile away"; return said(MoveFileW(target, third));
    case 8: *name = "FileRenameInfo away"; return rename_by_handle(target, third, FileRenameInfo, 0);
    case 9: *name = "MoveFileEx REPLACE over it"; small_file(other); return said(MoveFileExW(other, target, MOVEFILE_REPLACE_EXISTING));
    case 10: *name = "MoveFileEx REPLACE|COPY_ALLOWED over it"; small_file(other); return said(MoveFileExW(other, target, MOVEFILE_REPLACE_EXISTING | MOVEFILE_COPY_ALLOWED));
    case 11: *name = "FileRenameInfo over it"; small_file(other); return rename_by_handle(other, target, FileRenameInfo, 1);
    case 12: *name = "FileRenameInfoEx 3 (posix) over it"; small_file(other); return rename_by_handle(other, target, FileRenameInfoEx, 3);
    case 13: *name = "CopyFile over it"; small_file(other); return said(CopyFileW(other, target, FALSE));
    case 14: *name = "CopyFile of it"; return said(CopyFileW(target, third, FALSE));
    case 15: *name = "ReplaceFile it, backup"; small_file(other); return said(ReplaceFileW(target, other, third, 0, NULL, NULL));
    case 16: *name = "ReplaceFile it, no backup"; small_file(other); return said(ReplaceFileW(target, other, NULL, 0, NULL, NULL));
    case 17: *name = "MoveFileEx it over a file"; small_file(third); return said(MoveFileExW(target, third, MOVEFILE_REPLACE_EXISTING));
    case 18: *name = "SetFileAttributes READONLY"; return said(SetFileAttributesW(target, FILE_ATTRIBUTE_READONLY));
    case 19:
        *name = "a stream made and written";
        swprintf(stream, MAX_PATH, L"%ls:Zone.Identifier", target);
        file = CreateFileW(stream, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
        result = said(file != INVALID_HANDLE_VALUE);
        if (file != INVALID_HANDLE_VALUE) CloseHandle(file);
        return result;
    case 20: *name = "CreateHardLink"; return said(CreateHardLinkW(third, target, NULL));
    case 21: *name = "a hard link made before deleted"; return said(DeleteFileW(third));
    case 22: *name = "its name deleted, a hard link left"; return said(DeleteFileW(target));
    case 23:
        *name = "a hard link of it opened to write";
        file = CreateFileW(third, GENERIC_WRITE, ALL, NULL, OPEN_EXISTING, 0, NULL);
        result = said(file != INVALID_HANDLE_VALUE);
        if (file != INVALID_HANDLE_VALUE) CloseHandle(file);
        return result;
    case 24: *name = "MoveFileEx DELAY_UNTIL_REBOOT delete"; return said(MoveFileExW(target, NULL, MOVEFILE_DELAY_UNTIL_REBOOT));
    case 25:
        *name = "its folder renamed";
        result = said(MoveFileW(DIR, DIR L"2"));
        MoveFileW(DIR L"2", DIR);
        return result;
    default: return NULL;
    }
}

static void changes(enum Kind kind)
{
    int which;
    for (which = 0;; which++) {
        const char *name = "", *result;
        fresh(kind);
        if (which >= 21 && which <= 23) CreateHardLinkW(third, target, NULL);
        hold(kind);
        result = change(which, &name);
        if (!result) {
            let_go();
            break;
        }
        printf("%s | %s: %s; target %s", kinds[kind], name, result, state(target));
        printf(", other %s", state(other));
        printf(", third %s\n", state(third));
        let_go();
    }
}

static void try_both(const char *kind, const char *when)
{
    HANDLE file = CreateFileW(target, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    const char *write = said(file != INVALID_HANDLE_VALUE);
    if (file != INVALID_HANDLE_VALUE) CloseHandle(file);
    printf("%s | %s: write %s", kind, when, write);
    printf(", delete %s", said(DeleteFileW(target)));
    printf("; %s\n", state(target));
}

static void afters(void)
{
    static const wchar_t *ends[] = { L"wait", L"exit", L"terminate", L"crash" };
    static const char *names[] = { "", "ended", "terminated", "crashed" };
    enum Kind kind;
    HANDLE kept;
    HMODULE twice;
    int e;
    for (kind = EXE; kind < KINDS; kind++) {
        fresh(kind);
        hold(kind);
        let_go();
        try_both(kinds[kind], "let go");
    }
    fresh(DLL_);
    module = LoadLibraryW(target);
    twice = LoadLibraryW(target);
    FreeLibrary(twice);
    try_both("dll", "loaded twice, freed once");
    let_go();
    /* An exe, and a DLL a child has loaded; the process handle kept. */
    for (e = 1; e < 4; e++) {
        int of_dll;
        for (of_dll = 0; of_dll < 2; of_dll++) {
            wchar_t how[40];
            char label[80];
            swprintf(how, 40, L"%ls%ls", ends[e], of_dll ? L"-dll" : L"");
            fresh(of_dll ? DLL_ : EXE);
            start(how, of_dll ? self : target);
            sprintf(label, "in a child before it %s", names[e]);
            try_both(of_dll ? "dll" : "exe", label);
            if (e == 2) TerminateProcess(child, 7);
            else SetEvent(go);
            WaitForSingleObject(child, 20000);
            kept = child;
            child = NULL;
            CloseHandle(go);
            sprintf(label, "the child %s, its handle kept", names[e]);
            try_both(of_dll ? "dll" : "exe", label);
            CloseHandle(kept);
        }
    }
}

static void befores(void)
{
    static const DWORD shares[] = { 0, FILE_SHARE_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, ALL };
    static const struct { const char *name; DWORD access; } how[] = { { "READ", GENERIC_READ }, { "READ|WRITE", GENERIC_READ | GENERIC_WRITE }, { "DELETE", DELETE } };
    enum Kind kind;
    int a, s;
    for (kind = EXE; kind < KINDS; kind++) {
        for (a = 0; a < 3; a++) {
            printf("%s | held after an open %s share 0,R,RW,RWD:", kinds[kind], how[a].name);
            for (s = 0; s < 4; s++) {
                HANDLE file;
                fresh(kind);
                file = CreateFileW(target, how[a].access, shares[s], NULL, OPEN_EXISTING, 0, NULL);
                printf(" %s", said(hold(kind)));
                if (how[a].access == DELETE && s == 3) {
                    printf(", then FileDispositionInfo %s", said(SetFileInformationByHandle(file, FileDispositionInfo, &(BOOLEAN){ 1 }, 1)));
                }
                if (how[a].access != DELETE && how[a].access != GENERIC_READ && s == 3) {
                    DWORD wrote;
                    SetFilePointer(file, 0, NULL, FILE_END);
                    printf(", then WriteFile %s", said(WriteFile(file, "x", 1, &wrote, NULL)));
                    printf(", SetEndOfFile shorter %s", said(SetFilePointer(file, 512, NULL, FILE_BEGIN) == 512 && SetEndOfFile(file)));
                }
                printf("%s", s < 3 ? "," : "\n");
                CloseHandle(file);
                let_go();
            }
        }
    }
}

static void updates(void)
{
    enum Kind kind;
    for (kind = EXE; kind <= IMAGE; kind++) {
        HANDLE file;
        HMODULE again;
        wchar_t name[MAX_PATH] = L"";
        fresh(kind);
        hold(kind);
        printf("%s | update: rename %s", kinds[kind], said(MoveFileW(target, third)));
        printf(", write by the new name");
        file = CreateFileW(third, GENERIC_WRITE, ALL, NULL, OPEN_EXISTING, 0, NULL);
        printf(" %s", said(file != INVALID_HANDLE_VALUE));
        if (file != INVALID_HANDLE_VALUE) CloseHandle(file);
        printf(", delete by the new name %s", said(DeleteFileW(third)));
        printf(", the old name made anew %s", said(CopyFileW(kind == EXE ? self : dll, target, TRUE)));
        file = CreateFileW(target, GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
        printf(", written %s", said(file != INVALID_HANDLE_VALUE));
        if (file != INVALID_HANDLE_VALUE) CloseHandle(file);
        if (kind == DLL_) {
            GetModuleFileNameW(module, name, MAX_PATH);
            printf(", the module's name %s", !lstrcmpiW(name, target) ? "old" : !lstrcmpiW(name, third) ? "new" : "another");
            again = LoadLibraryW(target);
            printf(", loaded by the old name %s", again == module ? "the same module" : again ? "another module" : said(FALSE));
            if (again) FreeLibrary(again);
            again = LoadLibraryW(third);
            printf(", by the new name %s", again == module ? "the same module" : again ? "another module" : said(FALSE));
            if (again) FreeLibrary(again);
        }
        printf(", the new file deleted %s", said(DeleteFileW(target)));
        printf(", moved back %s", said(MoveFileW(third, target)));
        printf(", delete %s", said(DeleteFileW(target)));
        let_go();
        printf(", let go, delete %s\n", said(DeleteFileW(target)));
    }
}

static BOOL CALLBACK count_types(HMODULE from, LPWSTR type, LONG_PTR at)
{
    (void)from;
    if (IS_INTRESOURCE(type)) printf(" %u", (unsigned)(ULONG_PTR)type);
    else printf(" a name");
    ++*(int *)at;
    return TRUE;
}

static void show_name(const char *label, const wchar_t *name, DWORD flags)
{
    HMODULE got;
    wchar_t mapped[MAX_PATH] = L"";
    SetLastError(0xBEEF);
    got = LoadLibraryExW(name, NULL, flags);
    printf("names | %s flags %#lx: ", label, flags);
    if (!got) {
        printf("%s\n", said(FALSE));
        return;
    }
    printf("bits %u, last error %lu", (unsigned)((ULONG_PTR)got & 3), GetLastError());
    if ((ULONG_PTR)got & 3) {
        MEMORY_BASIC_INFORMATION about;
        void *base = (void *)((ULONG_PTR)got & ~(ULONG_PTR)3);
        int types = 0;
        const wchar_t *tail;
        VirtualQuery(base, &about, sizeof about);
        printf(", %s", about.Type == MEM_IMAGE ? "image" : about.Type == MEM_MAPPED ? "mapped" : "other");
        GetMappedFileNameW(GetCurrentProcess(), base, mapped, MAX_PATH);
        tail = wcsstr(mapped, L"\\Windows\\");
        printf(", file %ls, types", tail ? tail : L"elsewhere");
        EnumResourceTypesW(got, count_types, (LONG_PTR)&types);
        printf(" (%d), version %s", types, said(FindResourceW(got, MAKEINTRESOURCEW(1), MAKEINTRESOURCEW(16)) != NULL));
    } else {
        GetModuleFileNameW(got, mapped, MAX_PATH);
        printf(", module %ls", wcsrchr(mapped, L'\\') ? wcsrchr(mapped, L'\\') + 1 : mapped);
    }
    printf(", freed %s\n", said(FreeLibrary(got)));
}

static void names(void)
{
    static const wchar_t *sets[] = {
        L"api-ms-win-core-synch-l1-2-0.dll", L"api-ms-win-core-synch-l1-2-0", L"API-MS-WIN-CORE-FILE-L1-1-0.dll", L"api-ms-win-core-nothere-l1-1-0.dll",
        L"api-ms-win-core-synch-l9-9-9.dll", L"ext-ms-win-ntuser-window-l1-1-0.dll", L"api-ms-win-crt-runtime-l1-1-0.dll",
    };
    static const DWORD flags[] = { 2, 0x20, 0x40, 0x22, 0x802, 0 };
    wchar_t folder[MAX_PATH], path[MAX_PATH], text[80];
    HMODULE later, twice;
    int i, f;
    GetSystemDirectoryW(folder, MAX_PATH);
    for (i = 0; i < 7; i++) {
        char label[80];
        sprintf(label, "%ls", sets[i]);
        for (f = 0; f < 6; f++) show_name(label, sets[i], flags[f]);
        swprintf(path, MAX_PATH, L"%ls\\%ls", folder, sets[i]);
        sprintf(label, "SYSTEM\\%ls", sets[i]);
        show_name(label, path, 2);
        swprintf(path, MAX_PATH, L"%ls\\downlevel\\%ls", folder, sets[i]);
        sprintf(label, "SYSTEM\\downlevel\\%ls", sets[i]);
        show_name(label, path, 2);
    }
    /* A system DLL the program loads later, and what it needs. */
    printf("names | winmm.dll in the process %s\n", GetModuleHandleW(L"winmm.dll") ? "yes" : "no");
    show_name("winmm.dll not loaded", L"winmm.dll", 2);
    later = LoadLibraryW(L"winmm.dll");
    twice = LoadLibraryW(L"winmm.dll");
    show_name("winmm.dll loaded twice", L"winmm.dll", 2);
    swprintf(path, MAX_PATH, L"%ls\\winmm.dll", folder);
    show_name("winmm.dll loaded, by its path", path, 2);
    show_name("winmm.dll loaded, as an image", L"winmm.dll", 0x20);
    show_name("winmm.dll loaded, exclusive", L"winmm.dll", 0x40);
    FreeLibrary(twice);
    show_name("winmm.dll freed once", L"winmm.dll", 2);
    FreeLibrary(later);
    printf("names | winmm.dll freed twice, in the process %s\n", GetModuleHandleW(L"winmm.dll") ? "yes" : "no");
    show_name("winmm.dll freed twice", L"winmm.dll", 2);
    later = LoadLibraryExW(L"winmm.dll", NULL, 2);
    printf("names | winmm.dll as a data file, in the process %s", GetModuleHandleW(L"winmm.dll") ? "yes" : "no");
    twice = LoadLibraryW(L"winmm.dll");
    printf(", loaded meanwhile %s", said(twice != NULL && !((ULONG_PTR)twice & 3)));
    FreeLibrary(twice);
    printf(", freed again, in the process %s\n", GetModuleHandleW(L"winmm.dll") ? "yes" : "no");
    FreeLibrary(later);
    /* LoadString of a view's address, with the bit and without. */
    for (f = 0; f < 3; f++) {
        ULONG_PTR base;
        int got;
        swprintf(path, MAX_PATH, L"%ls\\shell32.dll", folder);
        later = LoadLibraryExW(path, NULL, flags[f]);
        base = (ULONG_PTR)later & ~(ULONG_PTR)3;
        for (i = 0; i < 2; i++) {
            const wchar_t *pointer = NULL;
            HMODULE from = i ? (HMODULE)base : later;
            SetLastError(0xBEEF);
            got = LoadStringW(from, 0xFFF0, text, 80);
            printf("names | LoadString %s, flags %#lx, no such string: W %s %lu", i ? "without the bit" : "with it", flags[f], got ? "text" : "0", GetLastError());
            SetLastError(0xBEEF);
            got = LoadStringA(from, 0xFFF0, (char *)text, 80);
            printf(", A %s %lu", got ? "text" : "0", GetLastError());
            SetLastError(0xBEEF);
            got = LoadStringW(from, 0xFFF0, (wchar_t *)&pointer, 0);
            printf(", pointer %s %lu\n", got ? "text" : "0", GetLastError());
        }
        FreeLibrary(later);
    }
}

/* What the first run left open: a held file with a second name (a hard
 * link, `third`) deleted and replaced, the shell's file operations, the C
 * library's calls, and an API set's name with nothing on the PATH. */
static void more(void)
{
    static const enum Kind held[] = { NONE, EXE, DLL_, IMAGE, DATA };
    static const char *linked[] = { "DELETE_ON_CLOSE READ", "FileDispositionInfo", "FileDispositionInfoEx 1", "FileDispositionInfoEx 5", "FileDispositionInfoEx 7",
        "MoveFileEx REPLACE over it", "FileRenameInfoEx 3 over it" };
    int k, w;
    for (k = 0; k < 5; k++) {
        const char *name = kinds[held[k]];
        for (w = 0; w < 7; w++) {
            const char *result = "";
            HANDLE file;
            fresh(held[k]);
            CreateHardLinkW(third, target, NULL);
            hold(held[k]);
            if (w >= 5) small_file(other);
            switch (w) {
            case 0:
                file = CreateFileW(target, GENERIC_READ, ALL, NULL, OPEN_EXISTING, FILE_FLAG_DELETE_ON_CLOSE, NULL);
                result = said(file != INVALID_HANDLE_VALUE);
                if (file != INVALID_HANDLE_VALUE) CloseHandle(file);
                break;
            case 1: result = dispose(FileDispositionInfo, 0); break;
            case 2: result = dispose(FileDispositionInfoEx, 1); break;
            case 3: result = dispose(FileDispositionInfoEx, 5); break;
            case 4: result = dispose(FileDispositionInfoEx, 7); break;
            case 5: result = said(MoveFileExW(other, target, MOVEFILE_REPLACE_EXISTING)); break;
            case 6: result = rename_by_handle(other, target, FileRenameInfoEx, 3); break;
            }
            printf("%s | two names, %s: %s; target %s", name, linked[w], result, state(target));
            printf(", third %s\n", state(third));
            let_go();
        }
        for (w = 0; w < 4; w++) {
            static const char *functions[] = { "delete", "copy over it", "move over it", "rename" };
            SHFILEOPSTRUCTW op = { 0 };
            wchar_t from[MAX_PATH + 1] = L"", to[MAX_PATH + 1] = L"";
            int result;
            fresh(held[k]);
            hold(held[k]);
            small_file(other);
            lstrcpyW(from, w == 1 || w == 2 ? other : target);
            lstrcpyW(to, w == 3 ? third : target);
            op.wFunc = w == 0 ? FO_DELETE : w == 1 ? FO_COPY : w == 2 ? FO_MOVE : FO_RENAME;
            op.pFrom = from;
            op.pTo = w ? to : NULL;
            op.fFlags = FOF_SILENT | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_NOCONFIRMMKDIR;
            result = SHFileOperationW(&op);
            printf("%s | SHFileOperation %s: %#x aborted %d; target %s", name, functions[w], result, op.fAnyOperationsAborted, state(target));
            printf(", other %s", state(other));
            printf(", third %s\n", state(third));
            let_go();
        }
        fresh(held[k]);
        hold(held[k]);
        for (w = 0; w < 5; w++) {
            static const wchar_t *modes[] = { L"rb", L"r+b", L"ab", L"wb", L"w+b" };
            FILE *file;
            _doserrno = 0;
            errno = 0;
            file = _wfopen(target, modes[w]);
            printf("%s | _wfopen %ls: %s errno %d dos %lu\n", name, modes[w], file ? "ok" : "NULL", file ? 0 : errno, file ? 0 : _doserrno);
            if (file) fclose(file);
        }
        errno = 0;
        w = _wremove(target);
        printf("%s | _wremove: %d errno %d dos %lu\n", name, w, w ? errno : 0, w ? _doserrno : 0);
        let_go();
    }
    {
        wchar_t found[MAX_PATH] = L"";
        printf("names | on the PATH before: %s\n", SearchPathW(NULL, L"api-ms-win-core-synch-l1-2-0.dll", NULL, MAX_PATH, found, NULL) ? "yes" : "no");
        SetEnvironmentVariableW(L"PATH", L"");
        show_name("api-ms-win-core-synch-l1-2-0.dll, PATH empty", L"api-ms-win-core-synch-l1-2-0.dll", 2);
        show_name("api-ms-win-core-synch-l1-2-0.dll, PATH empty", L"api-ms-win-core-synch-l1-2-0.dll", 0x20);
    }
}

/* What else is in the folder, the hex digits of a made-up name as x. */
static void others(void)
{
    WIN32_FIND_DATAW found;
    HANDLE find = FindFirstFileW(DIR L"\\*", &found);
    int count = 0;
    printf(", besides:");
    if (find != INVALID_HANDLE_VALUE) {
        do {
            wchar_t path[MAX_PATH], *at;
            swprintf(path, MAX_PATH, DIR L"\\%ls", found.cFileName);
            if (found.cFileName[0] == '.' || !lstrcmpiW(path, target) || !lstrcmpiW(path, other) || !lstrcmpiW(path, third)) continue;
            printf(" %s", state(path));
            printf(" attributes %#lx", found.dwFileAttributes);
            at = wcschr(found.cFileName, '~');
            for (at = at ? at + 3 : found.cFileName; *at && *at != '.'; at++) *at = 'x';
            printf(" %ls", found.cFileName);
            count++;
        } while (FindNextFileW(find, &found));
        FindClose(find);
    }
    printf("%s\n", count ? "" : " nothing");
}

/* ReplaceFile: where the file that is replaced goes, what refuses it. */
static void replaces(void)
{
    static const enum Kind held[] = { NONE, EXE, DLL_, IMAGE, DATA, EXCLUSIVE };
    static const char *cases[] = { "no backup", "no backup, twice", "a backup there already", "a loaded file as the backup", "with a loaded file", "of a file not there, with it",
        "by a file not there", "by a file not there, backup", "read-only", "read by a handle sharing R", "read by a handle sharing RD", "read by a handle sharing RWD",
        "read by a handle sharing RWD, backup", "the new one read by a handle sharing R", "the new one read by a handle sharing RWD" };
    static const DWORD shares[] = { FILE_SHARE_READ, FILE_SHARE_READ | FILE_SHARE_DELETE, ALL, ALL, FILE_SHARE_READ, ALL };
    int k, w;
    for (k = 0; k < 6; k++) {
        for (w = 0; w < 15; w++) {
            HANDLE file = INVALID_HANDLE_VALUE;
            const char *result;
            wchar_t missing[MAX_PATH];
            lstrcpyW(missing, DIR L"\\missing.bin");
            if (held[k] != NONE && w >= 9 && held[k] != DLL_) continue;
            fresh(held[k]);
            hold(held[k]);
            small_file(other);
            if (w == 2) small_file(third);
            if (w == 3) small_file(third);
            if (w == 8) SetFileAttributesW(target, FILE_ATTRIBUTE_READONLY);
            if (w >= 9) file = CreateFileW(w >= 13 ? other : target, GENERIC_READ, shares[w - 9], NULL, OPEN_EXISTING, 0, NULL);
            switch (w) {
            case 1:
                ReplaceFileW(target, other, NULL, 0, NULL, NULL);
                small_file(other);
                result = said(ReplaceFileW(target, other, NULL, 0, NULL, NULL));
                break;
            case 2: case 7: case 12: result = said(ReplaceFileW(target, w == 7 ? missing : other, third, 0, NULL, NULL)); break;
            case 3: result = said(ReplaceFileW(third, other, target, 0, NULL, NULL)); break;
            case 4: result = said(ReplaceFileW(other, target, NULL, 0, NULL, NULL)); break;
            case 5: result = said(ReplaceFileW(missing, target, NULL, 0, NULL, NULL)); break;
            case 6: result = said(ReplaceFileW(target, missing, NULL, 0, NULL, NULL)); break;
            default: result = said(ReplaceFileW(target, other, NULL, 0, NULL, NULL)); break;
            }
            if (file != INVALID_HANDLE_VALUE) CloseHandle(file);
            printf("%s | ReplaceFile %s: %s; target %s", kinds[held[k]], cases[w], result, state(target));
            printf(", other %s", state(other));
            printf(", third %s", state(third));
            others();
            let_go();
        }
    }
}

/* The child: `HOW[-dll] TARGET`. */
static int as_child(const wchar_t *how, const wchar_t *path)
{
    HANDLE ready = OpenEventW(EVENT_MODIFY_STATE, FALSE, L"image2451-ready");
    HANDLE wait = OpenEventW(SYNCHRONIZE, FALSE, L"image2451-go");
    if (wcsstr(how, L"-dll") && !LoadLibraryW(path)) return 3;
    SetEvent(ready);
    CloseHandle(ready);
    WaitForSingleObject(wait, 60000);
    if (!wcsncmp(how, L"crash", 5)) *(volatile int *)0 = 1;
    return 0;
}

int wmain(int argc, wchar_t **argv)
{
    enum Kind kind;
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
    if (argc == 3) return as_child(argv[1], argv[2]);
    setvbuf(stdout, NULL, _IONBF, 0);
    GetModuleFileNameW(NULL, self, MAX_PATH);
    lstrcpyW(dll, argv[1]);
    for (kind = NONE; kind < KINDS; kind++) {
        opens(kind);
        makes(kind);
        changes(kind);
    }
    afters();
    befores();
    updates();
    names();
    more();
    replaces();
    fresh(NONE);
    DeleteFileW(target);
    RemoveDirectoryW(DIR);
    return 0;
}
