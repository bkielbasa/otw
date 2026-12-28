/* LoadLibraryEx as a data file (#2420) and the leftovers of the extended
 * views (#2421):
 *
 *  own       the probe's own DLL and exe (datafile2420dll.c with
 *            datafile2420dll.rc), a copy per case, of this process's
 *            width and of the other one, loaded with each of
 *            LOAD_LIBRARY_AS_DATAFILE, _AS_IMAGE_RESOURCE,
 *            _AS_DATAFILE_EXCLUSIVE, their combinations, plainly and
 *            with DONT_RESOLVE_DLL_REFERENCES: the handle's low bits and
 *            the view, what the resource calls, the user32 loaders, the
 *            enumerations, GetProcAddress, GetModuleHandle(Ex),
 *            GetModuleFileName and FreeLibrary answer for the handle, and
 *            how the file opens meanwhile;
 *  loaded    the same flags for a DLL that is loaded already;
 *  odd       files that are no PE, names without a path;
 *  system    a few system DLLs as data files: which resource types they
 *            show (booleans), whether a string of the .mui loads through
 *            the main file's handle;
 *  ex        NtMapViewOfSectionEx's other extended parameters, an
 *            alignment of 64 KiB, and NtUnmapViewOfSectionEx.
 *
 * `datafile2420.exe make FOLDER` writes the icon, the bitmap and the
 * message table the resource script includes (the probe's own bytes).
 *
 * One line per case: `LABEL: part; part`. No address is printed and no
 * resource's contents: counts, sizes, booleans and error codes.
 *
 * cl /nologo /W3 /MT datafile2420.c */
#define _CRT_SECURE_NO_WARNINGS
#define UNICODE
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#pragma comment(lib, "user32.lib")
#pragma comment(lib, "gdi32.lib")

typedef LONG NTSTATUS;
typedef NTSTATUS(NTAPI *MapFn)(HANDLE, HANDLE, PVOID *, ULONG_PTR, SIZE_T, LARGE_INTEGER *, SIZE_T *, DWORD, ULONG, ULONG);
typedef NTSTATUS(NTAPI *MapExFn)(HANDLE, HANDLE, PVOID *, LARGE_INTEGER *, SIZE_T *, ULONG, ULONG, void *, ULONG);
typedef NTSTATUS(NTAPI *UnmapFn)(HANDLE, PVOID);
typedef NTSTATUS(NTAPI *UnmapExFn)(HANDLE, PVOID, ULONG);
typedef PVOID(WINAPI *Map3Fn)(HANDLE, HANDLE, PVOID, ULONG64, SIZE_T, ULONG, ULONG, void *, ULONG);
typedef PVOID(WINAPI *Alloc2Fn)(HANDLE, PVOID, SIZE_T, ULONG, ULONG, void *, ULONG);

static MapFn nt_map;
static MapExFn nt_map_ex;
static UnmapFn nt_unmap;
static UnmapExFn nt_unmap_ex;
static Map3Fn map3;
static Alloc2Fn alloc2;
static HANDLE child;
static int width;
static wchar_t own_folder[MAX_PATH];
static wchar_t work[MAX_PATH];
static wchar_t system_folder[MAX_PATH];
static int serial;

#define STRIP(h) ((unsigned char *)((ULONG_PTR)(h) & ~(ULONG_PTR)3))
#define GUARDED(...) \
    __try { \
        __VA_ARGS__; \
    } __except (EXCEPTION_EXECUTE_HANDLER) { \
        printf(" raised 0x%08lX", GetExceptionCode()); \
    }

/* ---- the files the resource script includes --------------------------- */

static void put(const wchar_t *folder, const wchar_t *name, const unsigned char *bytes, DWORD size) {
    wchar_t path[MAX_PATH];
    swprintf(path, MAX_PATH, L"%ls\\%ls", folder, name);
    HANDLE file = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    DWORD written = 0;
    WriteFile(file, bytes, size, &written, NULL);
    CloseHandle(file);
}

static void put32(unsigned char *at, DWORD value) { memcpy(at, &value, 4); }
static void put16(unsigned char *at, WORD value) { memcpy(at, &value, 2); }

static int make(const wchar_t *folder) {
    /* A 16x16 icon of 32 bits. */
    static unsigned char icon[22 + 40 + 1024 + 64];
    put16(icon + 2, 1);
    put16(icon + 4, 1);
    icon[6] = 16;
    icon[7] = 16;
    put16(icon + 10, 1);
    put16(icon + 12, 32);
    put32(icon + 14, 40 + 1024 + 64);
    put32(icon + 18, 22);
    put32(icon + 22, 40);
    put32(icon + 26, 16);
    put32(icon + 30, 32);
    put16(icon + 34, 1);
    put16(icon + 36, 32);
    for (int i = 0; i < 256; i++) put32(icon + 62 + 4 * i, 0xFF2040C0);
    put(folder, L"probe.ico", icon, sizeof icon);
    /* A 4x4 bitmap of 24 bits. */
    static unsigned char bitmap[14 + 40 + 48];
    bitmap[0] = 'B';
    bitmap[1] = 'M';
    put32(bitmap + 2, sizeof bitmap);
    put32(bitmap + 10, 54);
    put32(bitmap + 14, 40);
    put32(bitmap + 18, 4);
    put32(bitmap + 22, 4);
    put16(bitmap + 26, 1);
    put16(bitmap + 28, 24);
    put32(bitmap + 34, 48);
    memset(bitmap + 54, 0x80, 48);
    put(folder, L"probe.bmp", bitmap, sizeof bitmap);
    /* A message table: messages 1 ("first\r\n") and 2 ("second %1\r\n"). */
    static unsigned char messages[16 + 20 + 28];
    static const wchar_t first[] = L"first\r\n", second[] = L"second %1\r\n";
    put32(messages, 1);
    put32(messages + 4, 1);
    put32(messages + 8, 2);
    put32(messages + 12, 16);
    put16(messages + 16, 20);
    put16(messages + 18, 1);
    memcpy(messages + 20, first, sizeof first);
    put16(messages + 36, 28);
    put16(messages + 38, 1);
    memcpy(messages + 40, second, sizeof second);
    put(folder, L"probe-msg.bin", messages, sizeof messages);
    return 0;
}

/* ---- helpers ---------------------------------------------------------- */

static DWORD file_numbers(const wchar_t *path, DWORD *image_size) {
    *image_size = 0;
    HANDLE file = CreateFileW(path, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, OPEN_EXISTING, 0, NULL);
    if (file == INVALID_HANDLE_VALUE) return 0;
    DWORD size = GetFileSize(file, NULL), got = 0;
    unsigned char head[0x400] = {0};
    ReadFile(file, head, sizeof head, &got, NULL);
    CloseHandle(file);
    DWORD pe = 0;
    memcpy(&pe, head + 0x3C, 4);
    if (got >= 0x100 && pe < 0x300 && head[pe] == 'P' && head[pe + 1] == 'E') memcpy(image_size, head + pe + 24 + 56, 4);
    return size;
}

/* The bytes of the allocation `at` starts, and its first region. */
static SIZE_T view_size(unsigned char *at, MEMORY_BASIC_INFORMATION *first) {
    MEMORY_BASIC_INFORMATION info;
    SIZE_T total = 0;
    unsigned char *next = at;
    memset(first, 0, sizeof *first);
    if (!VirtualQuery(at, first, sizeof *first)) return 0;
    for (;;) {
        if (!VirtualQuery(next, &info, sizeof info)) break;
        if (info.State == MEM_FREE || info.AllocationBase != first->AllocationBase) break;
        total += info.RegionSize;
        next += info.RegionSize;
    }
    return total;
}

static DWORD state_at(unsigned char *at) {
    MEMORY_BASIC_INFORMATION info = {0};
    VirtualQuery(at, &info, sizeof info);
    return info.State;
}

static int inside(const void *pointer, unsigned char *base, SIZE_T size) {
    return (const unsigned char *)pointer >= base && (const unsigned char *)pointer < base + size;
}

static void view_line(const char *label, HMODULE module, const wchar_t *path) {
    unsigned char *at = STRIP(module);
    MEMORY_BASIC_INFORMATION info;
    SIZE_T size = view_size(at, &info);
    DWORD image_size = 0, file_size = file_numbers(path, &image_size);
    printf("%s view: type 0x%lX prot 0x%lX state 0x%lX; starts the allocation %d; is the file's size up to a page %d; is the image's size %d", label, info.Type,
           info.Protect, info.State, info.AllocationBase == (PVOID)at, size == (((SIZE_T)file_size + 0xFFF) & ~(SIZE_T)0xFFF), image_size != 0 && size == image_size);
    GUARDED(printf("; starts \"%c%c\"", at[0], at[1]))
    printf("\n");
}

/* ---- the resource calls ----------------------------------------------- */

struct counted {
    int count;
    DWORD ids;
    int mui;
    wchar_t first[64];
    ULONG_PTR first_id;
};

static BOOL CALLBACK count_types(HMODULE module, LPWSTR type, LONG_PTR param) {
    struct counted *counted = (struct counted *)param;
    counted->count++;
    if (IS_INTRESOURCE(type)) {
        if ((ULONG_PTR)type < 32) counted->ids |= 1u << (ULONG_PTR)type;
    } else if (!_wcsicmp(type, L"MUI")) {
        counted->mui = 1;
    }
    return TRUE;
}

static BOOL CALLBACK count_names(HMODULE module, LPCWSTR type, LPWSTR name, LONG_PTR param) {
    struct counted *counted = (struct counted *)param;
    if (!counted->count++) {
        if (IS_INTRESOURCE(name)) {
            counted->first_id = (ULONG_PTR)name;
        } else {
            wcsncpy(counted->first, name, 63);
        }
    }
    return TRUE;
}

static BOOL CALLBACK count_languages(HMODULE module, LPCWSTR type, LPCWSTR name, WORD language, LONG_PTR param) {
    struct counted *counted = (struct counted *)param;
    counted->count++;
    counted->ids = language;
    return TRUE;
}

static INT_PTR CALLBACK dialog_proc(HWND window, UINT message, WPARAM wparam, LPARAM lparam) { return FALSE; }

static void found_part(const char *what, HMODULE module, LPCWSTR type, LPCWSTR name, unsigned char *base, SIZE_T size) {
    SetLastError(0xDEAD);
    HRSRC found = NULL;
    printf("; %s", what);
    GUARDED(found = FindResourceW(module, name, type))
    printf(" %d err %lu", found != NULL, GetLastError());
    if (found) {
        DWORD length = 0;
        HGLOBAL loaded = NULL;
        void *locked = NULL;
        GUARDED(length = SizeofResource(module, found))
        GUARDED(loaded = LoadResource(module, found))
        GUARDED(locked = loaded ? LockResource(loaded) : NULL)
        printf(" entry inside %d size %lu loaded %d bytes inside %d", inside(found, base, size), length, loaded != NULL, locked && inside(locked, base, size));
    }
}

static void resources_line(const char *label, HMODULE module) {
    unsigned char *base = STRIP(module);
    MEMORY_BASIC_INFORMATION info;
    SIZE_T size = view_size(base, &info);
    printf("%s resources: view found %d", label, size != 0);
    found_part("rcdata 7", module, RT_RCDATA, MAKEINTRESOURCEW(7), base, size);
    {
        HRSRC found = NULL;
        const char *bytes = NULL;
        GUARDED(found = FindResourceW(module, MAKEINTRESOURCEW(7), RT_RCDATA))
        GUARDED(bytes = found ? LockResource(LoadResource(module, found)) : NULL)
        GUARDED(printf(" are the resource's %d", bytes && !memcmp(bytes, "OTW-2420-RCDATA", 15)))
    }
    found_part("rcdata NAMED", module, RT_RCDATA, L"NAMED", base, size);
    found_part("rcdata \"named\"", module, RT_RCDATA, L"named", base, size);
    found_part("rcdata \"#7\"", module, RT_RCDATA, L"#7", base, size);
    found_part("type \"#10\" 7", module, L"#10", MAKEINTRESOURCEW(7), base, size);
    found_part("rcdata 8", module, RT_RCDATA, MAKEINTRESOURCEW(8), base, size);
    found_part("type 77", module, MAKEINTRESOURCEW(77), MAKEINTRESOURCEW(7), base, size);
    found_part("version 1", module, RT_VERSION, MAKEINTRESOURCEW(1), base, size);
    found_part("string block 1", module, RT_STRING, MAKEINTRESOURCEW(1), base, size);
    found_part("group icon 1", module, RT_GROUP_ICON, MAKEINTRESOURCEW(1), base, size);
    printf("\n");
    printf("%s languages:", label);
    static const struct {
        const char *label;
        WORD language;
    } languages[] = {{"0", 0}, {"0x409", 0x409}, {"0x415", 0x415}, {"0x400", 0x400}, {"0x800", 0x800}, {"0x9", 0x9}};
    for (int i = 0; i < 6; i++) {
        HRSRC found = NULL;
        SetLastError(0xDEAD);
        GUARDED(found = FindResourceExW(module, RT_RCDATA, MAKEINTRESOURCEW(7), languages[i].language))
        printf("%s FindResourceEx %s %d err %lu", i ? ";" : "", languages[i].label, found != NULL, GetLastError());
    }
    printf("\n");
    /* The handle without its low bits. */
    if ((ULONG_PTR)module & 3) {
        printf("%s without the bits:", label);
        HRSRC found = NULL;
        SetLastError(0xDEAD);
        GUARDED(found = FindResourceW((HMODULE)base, MAKEINTRESOURCEW(7), RT_RCDATA))
        printf(" FindResource %d err %lu", found != NULL, GetLastError());
        wchar_t text[64] = {0};
        int length = 0;
        SetLastError(0xDEAD);
        GUARDED(length = LoadStringW((HINSTANCE)base, 1, text, 64))
        printf("; LoadString %d err %lu", length, GetLastError());
        printf("\n");
    }
}

static void strings_line(const char *label, HMODULE module) {
    unsigned char *base = STRIP(module);
    MEMORY_BASIC_INFORMATION info;
    SIZE_T size = view_size(base, &info);
    static const UINT ids[] = {1, 2, 17, 4096, 3, 99};
    printf("%s strings:", label);
    for (int i = 0; i < 6; i++) {
        wchar_t text[64] = {0};
        int length = 0;
        SetLastError(0xDEAD);
        GUARDED(length = LoadStringW((HINSTANCE)module, ids[i], text, 64))
        printf("%s LoadStringW %u -> %d err %lu", i ? ";" : "", ids[i], length, GetLastError());
    }
    {
        wchar_t *pointer = NULL;
        int length = 0;
        SetLastError(0xDEAD);
        GUARDED(length = LoadStringW((HINSTANCE)module, 17, (LPWSTR)&pointer, 0))
        printf("; LoadStringW 17 by pointer -> %d err %lu inside %d", length, GetLastError(), pointer && inside(pointer, base, size));
        char narrow[64] = {0};
        SetLastError(0xDEAD);
        GUARDED(length = LoadStringA((HINSTANCE)module, 2, narrow, 64))
        printf("; LoadStringA 2 -> %d err %lu", length, GetLastError());
        wchar_t little[4] = {0};
        SetLastError(0xDEAD);
        GUARDED(length = LoadStringW((HINSTANCE)module, 17, little, 4))
        printf("; LoadStringW 17 in 4 -> %d err %lu", length, GetLastError());
        wchar_t message[64] = {0};
        DWORD count = 0;
        SetLastError(0xDEAD);
        GUARDED(count = FormatMessageW(FORMAT_MESSAGE_FROM_HMODULE | FORMAT_MESSAGE_IGNORE_INSERTS, module, 1, 0, message, 64, NULL))
        printf("; FormatMessage 1 -> %lu err %lu", count, GetLastError());
        SetLastError(0xDEAD);
        GUARDED(count = FormatMessageW(FORMAT_MESSAGE_FROM_HMODULE | FORMAT_MESSAGE_IGNORE_INSERTS, module, 5, 0, message, 64, NULL))
        printf("; FormatMessage 5 -> %lu err %lu", count, GetLastError());
    }
    printf("\n");
}

static void user_line(const char *label, HMODULE module) {
    HINSTANCE instance = (HINSTANCE)module;
    HANDLE made = NULL;
    printf("%s user:", label);
    SetLastError(0xDEAD);
    GUARDED(made = LoadIconW(instance, MAKEINTRESOURCEW(1)))
    printf(" LoadIcon %d err %lu", made != NULL, GetLastError());
    SetLastError(0xDEAD);
    made = NULL;
    GUARDED(made = LoadIconW(instance, MAKEINTRESOURCEW(2)))
    printf("; LoadIcon 2 %d err %lu", made != NULL, GetLastError());
    SetLastError(0xDEAD);
    made = NULL;
    GUARDED(made = LoadImageW(instance, MAKEINTRESOURCEW(1), IMAGE_ICON, 0, 0, 0))
    printf("; LoadImage icon %d err %lu", made != NULL, GetLastError());
    if (made) DestroyIcon(made);
    SetLastError(0xDEAD);
    made = NULL;
    GUARDED(made = LoadImageW(instance, MAKEINTRESOURCEW(1), IMAGE_ICON, 0, 0, LR_SHARED))
    printf("; LoadImage icon shared %d err %lu", made != NULL, GetLastError());
    SetLastError(0xDEAD);
    made = NULL;
    GUARDED(made = LoadBitmapW(instance, MAKEINTRESOURCEW(1)))
    printf("; LoadBitmap %d err %lu", made != NULL, GetLastError());
    if (made) DeleteObject(made);
    SetLastError(0xDEAD);
    made = NULL;
    GUARDED(made = LoadImageW(instance, MAKEINTRESOURCEW(1), IMAGE_BITMAP, 0, 0, LR_CREATEDIBSECTION))
    printf("; LoadImage bitmap %d err %lu", made != NULL, GetLastError());
    if (made) DeleteObject(made);
    SetLastError(0xDEAD);
    made = NULL;
    GUARDED(made = LoadCursorW(instance, MAKEINTRESOURCEW(1)))
    printf("; LoadCursor (none there) %d err %lu", made != NULL, GetLastError());
    SetLastError(0xDEAD);
    made = NULL;
    GUARDED(made = LoadMenuW(instance, MAKEINTRESOURCEW(1)))
    printf("; LoadMenu %d err %lu", made != NULL, GetLastError());
    if (made) DestroyMenu(made);
    SetLastError(0xDEAD);
    made = NULL;
    GUARDED(made = LoadAcceleratorsW(instance, MAKEINTRESOURCEW(1)))
    printf("; LoadAccelerators %d err %lu", made != NULL, GetLastError());
    SetLastError(0xDEAD);
    made = NULL;
    GUARDED(made = CreateDialogParamW(instance, MAKEINTRESOURCEW(1), NULL, dialog_proc, 0))
    printf("; CreateDialog %d err %lu", made != NULL, GetLastError());
    if (made) DestroyWindow(made);
    printf("\n");
}

static void enum_line(const char *label, HMODULE module) {
    struct counted counted;
    BOOL ok = FALSE;
    printf("%s enum:", label);
    memset(&counted, 0, sizeof counted);
    SetLastError(0xDEAD);
    GUARDED(ok = EnumResourceTypesW(module, count_types, (LONG_PTR)&counted))
    printf(" types %d count %d ids 0x%lX err %lu", ok, counted.count, counted.ids, GetLastError());
    memset(&counted, 0, sizeof counted);
    SetLastError(0xDEAD);
    GUARDED(ok = EnumResourceNamesW(module, RT_RCDATA, count_names, (LONG_PTR)&counted))
    printf("; rcdata names %d count %d first \"%ls\" %lu err %lu", ok, counted.count, counted.first, (DWORD)counted.first_id, GetLastError());
    memset(&counted, 0, sizeof counted);
    SetLastError(0xDEAD);
    GUARDED(ok = EnumResourceNamesW(module, RT_STRING, count_names, (LONG_PTR)&counted))
    printf("; string names %d count %d first %lu err %lu", ok, counted.count, (DWORD)counted.first_id, GetLastError());
    memset(&counted, 0, sizeof counted);
    SetLastError(0xDEAD);
    GUARDED(ok = EnumResourceNamesW(module, RT_CURSOR, count_names, (LONG_PTR)&counted))
    printf("; cursor names (none there) %d count %d err %lu", ok, counted.count, GetLastError());
    memset(&counted, 0, sizeof counted);
    SetLastError(0xDEAD);
    GUARDED(ok = EnumResourceLanguagesW(module, RT_RCDATA, MAKEINTRESOURCEW(7), count_languages, (LONG_PTR)&counted))
    printf("; languages of rcdata 7 %d count %d last 0x%lX err %lu", ok, counted.count, counted.ids, GetLastError());
    printf("\n");
}

static void module_line(const char *label, HMODULE module, const wchar_t *path) {
    unsigned char *base = STRIP(module);
    const wchar_t *name = wcsrchr(path, L'\\') + 1;
    FARPROC found = NULL;
    HMODULE other = NULL;
    BOOL ok = FALSE;
    printf("%s module:", label);
    SetLastError(0xDEAD);
    GUARDED(found = GetProcAddress(module, "otw_probe_2420"))
    printf(" GetProcAddress %d err %lu", found != NULL, GetLastError());
    SetLastError(0xDEAD);
    found = NULL;
    GUARDED(found = GetProcAddress(module, (LPCSTR)1))
    printf("; ordinal 1 %d err %lu", found != NULL, GetLastError());
    SetLastError(0xDEAD);
    found = NULL;
    GUARDED(found = GetProcAddress((HMODULE)base, "otw_probe_2420"))
    printf("; without the bits %d err %lu", found != NULL, GetLastError());
    SetLastError(0xDEAD);
    other = GetModuleHandleW(name);
    printf("; GetModuleHandle of the name %d err %lu", other != NULL, GetLastError());
    SetLastError(0xDEAD);
    other = GetModuleHandleW(path);
    printf("; of the path %d err %lu is the handle %d", other != NULL, GetLastError(), other == module);
    other = NULL;
    SetLastError(0xDEAD);
    ok = GetModuleHandleExW(0, path, &other);
    printf("; GetModuleHandleEx of the path %d err %lu", ok, GetLastError());
    if (ok) FreeLibrary(other);
    other = NULL;
    SetLastError(0xDEAD);
    ok = GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, (LPCWSTR)(base + 0x40), &other);
    printf("; from an address inside %d err %lu is the handle %d is the base %d", ok, GetLastError(), other == module, other == (HMODULE)base);
    other = NULL;
    SetLastError(0xDEAD);
    ok = GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, (LPCWSTR)module, &other);
    printf("; from the handle as an address %d err %lu is the handle %d", ok, GetLastError(), other == module);
    wchar_t file[MAX_PATH] = {0};
    DWORD length = 0;
    SetLastError(0xDEAD);
    GUARDED(length = GetModuleFileNameW(module, file, MAX_PATH))
    printf("; GetModuleFileName %d err %lu is the path %d", length != 0, GetLastError(), !_wcsicmp(file, path));
    SetLastError(0xDEAD);
    length = 0;
    GUARDED(length = GetModuleFileNameW((HMODULE)base, file, MAX_PATH))
    printf("; without the bits %d err %lu", length != 0, GetLastError());
    SetLastError(0xDEAD);
    ok = FALSE;
    GUARDED(ok = DisableThreadLibraryCalls(module))
    printf("; DisableThreadLibraryCalls %d err %lu", ok, GetLastError());
    printf("\n");
}

static void open_part(const char *what, const wchar_t *path, DWORD access, DWORD share) {
    SetLastError(0xDEAD);
    HANDLE file = CreateFileW(path, access, share, NULL, OPEN_EXISTING, 0, NULL);
    printf("%s %d err %lu", what, file != INVALID_HANDLE_VALUE, GetLastError());
    if (file != INVALID_HANDLE_VALUE) CloseHandle(file);
}

static void file_line(const char *label, const wchar_t *path) {
    const DWORD all = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    wchar_t moved[MAX_PATH];
    swprintf(moved, MAX_PATH, L"%ls.moved", path);
    printf("%s file meanwhile:", label);
    open_part(" read sharing all", path, GENERIC_READ, all);
    open_part("; read sharing read", path, GENERIC_READ, FILE_SHARE_READ);
    open_part("; read sharing nothing", path, GENERIC_READ, 0);
    open_part("; write sharing all", path, GENERIC_WRITE, all);
    open_part("; delete access sharing all", path, DELETE, all);
    SetLastError(0xDEAD);
    BOOL ok = MoveFileW(path, moved);
    printf("; renamed %d err %lu", ok, GetLastError());
    if (ok) MoveFileW(moved, path);
    printf("\n");
}

static void free_line(const char *label, HMODULE module, const wchar_t *path, DWORD flags) {
    unsigned char *base = STRIP(module);
    const wchar_t *name = wcsrchr(path, L'\\') + 1;
    BOOL ok = FALSE;
    printf("%s free:", label);
    SetLastError(0xDEAD);
    HMODULE second = LoadLibraryExW(path, NULL, flags);
    printf(" loaded again %d err %lu the same handle %d low bits %u", second != NULL, GetLastError(), second == module, (unsigned)((ULONG_PTR)second & 3));
    if (second) {
        SetLastError(0xDEAD);
        ok = FreeLibrary(second);
        printf(" freed %d err %lu", ok, GetLastError());
    }
    SetLastError(0xDEAD);
    HMODULE plain = LoadLibraryW(path);
    printf("; loaded plainly meanwhile %d err %lu at the handle's place %d GetModuleHandle %d", plain != NULL, GetLastError(), plain == (HMODULE)base,
           GetModuleHandleW(name) != NULL);
    if (plain) {
        SetLastError(0xDEAD);
        HMODULE again = LoadLibraryExW(path, NULL, flags);
        printf("; with the flags once it is loaded %d err %lu low bits %u is the module %d", again != NULL, GetLastError(), (unsigned)((ULONG_PTR)again & 3),
               again == plain);
        if (again) FreeLibrary(again);
        SetLastError(0xDEAD);
        ok = FreeLibrary(plain);
        printf("; the plain one freed %d err %lu GetModuleHandle %d", ok, GetLastError(), GetModuleHandleW(name) != NULL);
    }
    SetLastError(0xDEAD);
    ok = FALSE;
    GUARDED(ok = FreeLibrary(module))
    printf("; FreeLibrary %d err %lu state after 0x%lX", ok, GetLastError(), state_at(base));
    SetLastError(0xDEAD);
    ok = FALSE;
    GUARDED(ok = FreeLibrary(module))
    printf("; FreeLibrary again %d err %lu", ok, GetLastError());
    if ((ULONG_PTR)module & 3) {
        HMODULE third = LoadLibraryExW(path, NULL, flags);
        if (third) {
            unsigned char *at = STRIP(third);
            SetLastError(0xDEAD);
            ok = FALSE;
            GUARDED(ok = FreeLibrary((HMODULE)at))
            printf("; FreeLibrary without the bits %d err %lu state after 0x%lX", ok, GetLastError(), state_at(at));
            SetLastError(0xDEAD);
            ok = DeleteFileW(path);
            printf("; deleted while loaded %d err %lu", ok, GetLastError());
            if (state_at(at) != MEM_FREE) FreeLibrary(third);
        }
    }
    SetLastError(0xDEAD);
    ok = DeleteFileW(path);
    printf("; deleted afterwards %d err %lu", ok, GetLastError());
    printf("\n");
}

static void fresh_copy(const wchar_t *source, const wchar_t *extension, wchar_t *path) {
    swprintf(path, MAX_PATH, L"%ls\\c%d%ls", work, ++serial, extension);
    CopyFileW(source, path, FALSE);
}

static void own_case(const char *target, const wchar_t *source, const wchar_t *extension, DWORD flags, int user) {
    wchar_t path[MAX_PATH];
    char label[128];
    fresh_copy(source, extension, path);
    sprintf(label, "%s flags 0x%lX", target, flags);
    SetLastError(0xDEAD);
    HMODULE module = LoadLibraryExW(path, NULL, flags);
    printf("%s: loaded %d err %lu; low bits %u\n", label, module != NULL, GetLastError(), (unsigned)((ULONG_PTR)module & 3));
    if (!module) {
        DeleteFileW(path);
        return;
    }
    view_line(label, module, path);
    resources_line(label, module);
    strings_line(label, module);
    if (user) user_line(label, module);
    enum_line(label, module);
    module_line(label, module, path);
    file_line(label, path);
    free_line(label, module, path, flags);
    fflush(stdout);
}

static void own(void) {
    static const DWORD flags[] = {0, 0x2, 0x20, 0x40, 0x22, 0x42, 0x60, 0x62, 0x1, 0x3};
    wchar_t dll[MAX_PATH], other_dll[MAX_PATH], exe[MAX_PATH], other_exe[MAX_PATH];
    int other = width == 64 ? 86 : 64;
    swprintf(dll, MAX_PATH, L"%ls\\dll2420-x%d.dll", own_folder, width);
    swprintf(other_dll, MAX_PATH, L"%ls\\dll2420-x%d.dll", own_folder, other);
    swprintf(exe, MAX_PATH, L"%ls\\exe2420-x%d.exe", own_folder, width);
    swprintf(other_exe, MAX_PATH, L"%ls\\exe2420-x%d.exe", own_folder, other);
    for (int i = 0; i < 10; i++) own_case("dll", dll, L".dll", flags[i], 1);
    for (int i = 0; i < 10; i++) own_case("other width dll", other_dll, L".dll", flags[i], 1);
    for (int i = 0; i < 4; i++) own_case("exe", exe, L".exe", flags[i], 1);
    for (int i = 0; i < 4; i++) own_case("other width exe", other_exe, L".exe", flags[i], 1);
    own_case("dll named .dat", dll, L".dat", 0x2, 0);
    own_case("dll named .dat", dll, L".dat", 0x20, 0);
    own_case("dll with no extension", dll, L"", 0x2, 0);
    /* The A call. */
    wchar_t path[MAX_PATH];
    char narrow[MAX_PATH];
    fresh_copy(dll, L".dll", path);
    WideCharToMultiByte(CP_ACP, 0, path, -1, narrow, MAX_PATH, NULL, NULL);
    for (int i = 0; i < 4; i++) {
        SetLastError(0xDEAD);
        HMODULE module = LoadLibraryExA(narrow, NULL, flags[i]);
        printf("LoadLibraryExA flags 0x%lX: loaded %d err %lu; low bits %u", flags[i], module != NULL, GetLastError(), (unsigned)((ULONG_PTR)module & 3));
        if (module) {
            HRSRC found = FindResourceA(module, MAKEINTRESOURCEA(7), (LPCSTR)RT_RCDATA);
            char text[32] = {0};
            printf("; FindResourceA %d; LoadStringA %d", found != NULL, LoadStringA((HINSTANCE)module, 1, text, 32));
            SetLastError(0xDEAD);
            BOOL ok = FreeLibrary(module);
            printf("; FreeLibrary %d err %lu", ok, GetLastError());
        }
        printf("\n");
    }
    /* A file handle given, and flags Windows does not take together. */
    static const DWORD odd[] = {0x2, 0x4, 0x10, 0x80, 0x200, 0x2000, 0x4000, 0x8000, 0x10000, 0x802, 0xA, 0x102, 0x1002};
    for (int i = 0; i < 13; i++) {
        SetLastError(0xDEAD);
        HMODULE module = LoadLibraryExW(path, i ? NULL : (HANDLE)(ULONG_PTR)4, odd[i]);
        printf("dll flags 0x%lX%s: loaded %d err %lu; low bits %u\n", odd[i], i ? "" : " with a file handle of 4", module != NULL, GetLastError(),
               (unsigned)((ULONG_PTR)module & 3));
        if (module) FreeLibrary(module);
    }
    DeleteFileW(path);
}

/* ---- a DLL that is loaded --------------------------------------------- */

static void loaded(void) {
    static const DWORD flags[] = {0x2, 0x20, 0x40, 0x22, 0x62, 0x1};
    wchar_t dll[MAX_PATH], path[MAX_PATH], folder[MAX_PATH], twin[MAX_PATH];
    swprintf(dll, MAX_PATH, L"%ls\\dll2420-x%d.dll", own_folder, width);
    swprintf(path, MAX_PATH, L"%ls\\held.dll", work);
    swprintf(folder, MAX_PATH, L"%ls\\twin", work);
    swprintf(twin, MAX_PATH, L"%ls\\held.dll", folder);
    CreateDirectoryW(folder, NULL);
    CopyFileW(dll, path, FALSE);
    CopyFileW(dll, twin, FALSE);
    HMODULE held = LoadLibraryW(path);
    printf("held: loaded %d\n", held != NULL);
    for (int i = 0; i < 6; i++) {
        SetLastError(0xDEAD);
        HMODULE module = LoadLibraryExW(path, NULL, flags[i]);
        printf("held flags 0x%lX by its path: loaded %d err %lu; low bits %u; is the module %d", flags[i], module != NULL, GetLastError(),
               (unsigned)((ULONG_PTR)module & 3), module == held);
        if (module) FreeLibrary(module);
        SetLastError(0xDEAD);
        module = LoadLibraryExW(L"held.dll", NULL, flags[i]);
        printf("; by its name: loaded %d err %lu; low bits %u; is the module %d", module != NULL, GetLastError(), (unsigned)((ULONG_PTR)module & 3), module == held);
        if (module) FreeLibrary(module);
        SetLastError(0xDEAD);
        module = LoadLibraryExW(twin, NULL, flags[i]);
        printf("; a file of the same name in another folder: loaded %d err %lu; low bits %u; is the module %d", module != NULL, GetLastError(),
               (unsigned)((ULONG_PTR)module & 3), module == held);
        if (module) FreeLibrary(module);
        printf("\n");
    }
    printf("held still loaded: %d\n", GetModuleHandleW(L"held.dll") == held);
    FreeLibrary(held);
    DeleteFileW(path);
    DeleteFileW(twin);
    RemoveDirectoryW(folder);
}

/* ---- files that are no PE, names without a path ----------------------- */

static void light_case(const char *label, const wchar_t *path, DWORD flags) {
    SetLastError(0xDEAD);
    HMODULE module = NULL;
    printf("%s flags 0x%lX:", label, flags);
    GUARDED(module = LoadLibraryExW(path, NULL, flags))
    printf(" loaded %d err %lu; low bits %u", module != NULL, GetLastError(), (unsigned)((ULONG_PTR)module & 3));
    if (module) {
        unsigned char *at = STRIP(module);
        MEMORY_BASIC_INFORMATION info;
        struct counted counted;
        BOOL ok = FALSE;
        HRSRC found = NULL;
        view_size(at, &info);
        printf("; type 0x%lX prot 0x%lX", info.Type, info.Protect);
        const wchar_t *name = wcsrchr(path, L'\\') ? wcsrchr(path, L'\\') + 1 : path;
        printf("; is the module of that name %d", GetModuleHandleW(name) == module);
        SetLastError(0xDEAD);
        GUARDED(found = FindResourceW(module, MAKEINTRESOURCEW(7), RT_RCDATA))
        printf("; FindResource rcdata 7 %d err %lu", found != NULL, GetLastError());
        SetLastError(0xDEAD);
        found = NULL;
        GUARDED(found = FindResourceW(module, MAKEINTRESOURCEW(1), RT_VERSION))
        printf("; version %d err %lu", found != NULL, GetLastError());
        memset(&counted, 0, sizeof counted);
        SetLastError(0xDEAD);
        GUARDED(ok = EnumResourceTypesW(module, count_types, (LONG_PTR)&counted))
        printf("; types %d some %d err %lu", ok, counted.count > 0, GetLastError());
        SetLastError(0xDEAD);
        ok = FALSE;
        GUARDED(ok = FreeLibrary(module))
        printf("; FreeLibrary %d err %lu", ok, GetLastError());
    }
    printf("\n");
    fflush(stdout);
}

static void odd(void) {
    static const DWORD flags[] = {0, 0x2, 0x20, 0x40};
    wchar_t path[MAX_PATH], dll[MAX_PATH];
    swprintf(dll, MAX_PATH, L"%ls\\dll2420-x%d.dll", own_folder, width);
    static unsigned char stub[0x200];
    memset(stub, 0, sizeof stub);
    stub[0] = 'M';
    stub[1] = 'Z';
    put32(stub + 0x3C, 0x80);
    static unsigned char far_stub[0x200];
    memset(far_stub, 0, sizeof far_stub);
    far_stub[0] = 'M';
    far_stub[1] = 'Z';
    put32(far_stub + 0x3C, 0x10000);
    static unsigned char marked[0x200];
    memset(marked, 0, sizeof marked);
    marked[0] = 'M';
    marked[1] = 'Z';
    put32(marked + 0x3C, 0x80);
    marked[0x80] = 'P';
    marked[0x81] = 'E';
    put(work, L"text.dll", (const unsigned char *)"this is no program\r\n", 20);
    put(work, L"empty.dll", (const unsigned char *)"", 0);
    put(work, L"one.dll", (const unsigned char *)"M", 1);
    put(work, L"mz.dll", stub, sizeof stub);
    put(work, L"mzfar.dll", far_stub, sizeof far_stub);
    put(work, L"mzpe.dll", marked, sizeof marked);
    static const struct {
        const char *label;
        const wchar_t *name;
    } files[] = {{"a text file", L"text.dll"},
                 {"an empty file", L"empty.dll"},
                 {"a file of one byte", L"one.dll"},
                 {"MZ without PE", L"mz.dll"},
                 {"MZ with a header past the end", L"mzfar.dll"},
                 {"MZ and PE and zeros", L"mzpe.dll"},
                 {"a file that is not there", L"nosuch.dll"},
                 {"a folder", L"."}};
    for (int f = 0; f < 8; f++) {
        swprintf(path, MAX_PATH, L"%ls\\%ls", work, files[f].name);
        for (int i = 0; i < 4; i++) light_case(files[f].label, path, flags[i]);
    }
    static const wchar_t *gone[] = {L"text.dll", L"empty.dll", L"one.dll", L"mz.dll", L"mzfar.dll", L"mzpe.dll"};
    for (int f = 0; f < 6; f++) {
        swprintf(path, MAX_PATH, L"%ls\\%ls", work, gone[f]);
        DeleteFileW(path);
    }
    /* Names: the search, the extension, what is loaded already. */
    swprintf(path, MAX_PATH, L"%ls\\named2420.dll", own_folder);
    CopyFileW(dll, path, FALSE);
    static const struct {
        const char *label;
        const wchar_t *name;
    } names[] = {{"version.dll", L"version.dll"},
                 {"version", L"version"},
                 {"VERSION.DLL", L"VERSION.DLL"},
                 {"version.", L"version."},
                 {"named2420.dll (the program's folder)", L"named2420.dll"},
                 {"named2420", L"named2420"},
                 {"nosuch2420.dll", L"nosuch2420.dll"},
                 {"kernel32.dll", L"kernel32.dll"},
                 {"kernel32", L"kernel32"},
                 {"ntdll.dll", L"ntdll.dll"},
                 {"user32.dll", L"user32.dll"},
                 {"api-ms-win-core-synch-l1-2-0.dll", L"api-ms-win-core-synch-l1-2-0.dll"},
                 {"api-ms-win-crt-runtime-l1-1-0.dll", L"api-ms-win-crt-runtime-l1-1-0.dll"},
                 {"an empty name", L""}};
    printf("loaded before: version.dll %d shell32.dll %d comctl32.dll %d ucrtbase.dll %d\n", GetModuleHandleW(L"version.dll") != NULL,
           GetModuleHandleW(L"shell32.dll") != NULL, GetModuleHandleW(L"comctl32.dll") != NULL, GetModuleHandleW(L"ucrtbase.dll") != NULL);
    for (int n = 0; n < 14; n++) {
        for (int i = 1; i < 4; i++) light_case(names[n].label, names[n].name, flags[i]);
    }
    DeleteFileW(path);
    /* A loaded system DLL by its path, and the other width's file. */
    swprintf(path, MAX_PATH, L"%ls\\kernel32.dll", system_folder);
    for (int i = 1; i < 4; i++) light_case("kernel32.dll by its path", path, flags[i]);
    wchar_t windows[MAX_PATH];
    GetWindowsDirectoryW(windows, MAX_PATH);
    swprintf(path, MAX_PATH, L"%ls\\%ls\\kernel32.dll", windows, width == 64 ? L"SysWOW64" : L"Sysnative");
    for (int i = 0; i < 4; i++) light_case("the other width's kernel32.dll by its path", path, flags[i]);
    swprintf(path, MAX_PATH, L"%ls\\%ls\\version.dll", windows, width == 64 ? L"SysWOW64" : L"Sysnative");
    for (int i = 0; i < 4; i++) light_case("the other width's version.dll by its path", path, flags[i]);
}

/* ---- system DLLs ------------------------------------------------------ */

static void system_case(const wchar_t *name, DWORD flags) {
    wchar_t path[MAX_PATH], mui_path[MAX_PATH];
    swprintf(path, MAX_PATH, L"%ls\\%ls", system_folder, name);
    swprintf(mui_path, MAX_PATH, L"%ls\\en-US\\%ls.mui", system_folder, name);
    int before = GetModuleHandleW(name) != NULL;
    SetLastError(0xDEAD);
    HMODULE module = LoadLibraryExW(path, NULL, flags);
    printf("system %ls flags 0x%lX: loaded before %d; loaded %d err %lu; low bits %u", name, flags, before, module != NULL, GetLastError(),
           (unsigned)((ULONG_PTR)module & 3));
    if (!module) {
        printf("\n");
        return;
    }
    struct counted counted;
    BOOL ok = FALSE;
    memset(&counted, 0, sizeof counted);
    GUARDED(ok = EnumResourceTypesW(module, count_types, (LONG_PTR)&counted))
    DWORD ids = counted.ids;
    printf("; types %d: cursor %d bitmap %d icon %d menu %d dialog %d string %d accelerator %d rcdata %d message table %d group cursor %d group icon %d version %d "
           "manifest %d MUI %d",
           ok, !!(ids & 1 << 1), !!(ids & 1 << 2), !!(ids & 1 << 3), !!(ids & 1 << 4), !!(ids & 1 << 5), !!(ids & 1 << 6), !!(ids & 1 << 9), !!(ids & 1 << 10),
           !!(ids & 1 << 11), !!(ids & 1 << 12), !!(ids & 1 << 14), !!(ids & 1 << 16), !!(ids & 1 << 24), counted.mui);
    HRSRC found = NULL;
    SetLastError(0xDEAD);
    GUARDED(found = FindResourceW(module, MAKEINTRESOURCEW(1), RT_VERSION))
    printf("; version 1 %d err %lu", found != NULL, GetLastError());
    /* The first icon group loads as an icon. */
    memset(&counted, 0, sizeof counted);
    GUARDED(EnumResourceNamesW(module, RT_GROUP_ICON, count_names, (LONG_PTR)&counted))
    if (counted.count) {
        HANDLE icon = NULL;
        SetLastError(0xDEAD);
        GUARDED(icon = LoadImageW((HINSTANCE)module, counted.first[0] ? counted.first : MAKEINTRESOURCEW(counted.first_id), IMAGE_ICON, 0, 0, 0))
        printf("; its first icon group loads %d err %lu", icon != NULL, GetLastError());
        if (icon) DestroyIcon(icon);
    }
    /* A string of the .mui file through the main file's handle. */
    HMODULE mui = LoadLibraryExW(mui_path, NULL, LOAD_LIBRARY_AS_DATAFILE);
    printf("; en-US .mui there %d", mui != NULL);
    if (mui) {
        memset(&counted, 0, sizeof counted);
        GUARDED(EnumResourceNamesW(mui, RT_STRING, count_names, (LONG_PTR)&counted))
        printf(" with strings %d", counted.count > 0);
        if (counted.count && !counted.first[0]) {
            HRSRC block = FindResourceW(mui, MAKEINTRESOURCEW(counted.first_id), RT_STRING);
            const WORD *text = block ? LockResource(LoadResource(mui, block)) : NULL;
            UINT id = 0;
            int there = 0;
            for (int i = 0; text && i < 16; i++) {
                if (*text) {
                    id = (UINT)(counted.first_id - 1) * 16 + i;
                    there = 1;
                    break;
                }
                text += 1 + *text;
            }
            if (there) {
                wchar_t buffer[8] = {0};
                int length = 0;
                SetLastError(0xDEAD);
                GUARDED(length = LoadStringW((HINSTANCE)module, id, buffer, 8))
                printf("; its first string through the main file's handle %d err %lu", length > 0, GetLastError());
                HRSRC direct = NULL;
                SetLastError(0xDEAD);
                GUARDED(direct = FindResourceW(module, MAKEINTRESOURCEW(counted.first_id), RT_STRING))
                printf("; FindResource of its block there %d err %lu", direct != NULL, GetLastError());
            }
        }
        FreeLibrary(mui);
    }
    SetLastError(0xDEAD);
    ok = FreeLibrary(module);
    printf("; FreeLibrary %d err %lu\n", ok, GetLastError());
    fflush(stdout);
}

static void systems(void) {
    static const wchar_t *names[] = {L"shell32.dll", L"user32.dll", L"kernel32.dll", L"comctl32.dll", L"comdlg32.dll", L"imageres.dll", L"ntdll.dll", L"notepad.exe"};
    for (int n = 0; n < 8; n++) {
        system_case(names[n], 0x2);
        system_case(names[n], 0x20);
    }
}

/* ---- NtMapViewOfSectionEx's other parameters, NtUnmapViewOfSectionEx --- */

static void ex_line(const char *label, HANDLE section, HANDLE process, ULONG protect, void *parameters, ULONG count) {
    PVOID base = NULL;
    /* (An image whole, 0x1000 bytes of a data section.) */
    SIZE_T wanted = protect == PAGE_READONLY ? 0 : 0x1000;
    SIZE_T length = wanted;
    NTSTATUS status = nt_map_ex(section, process, &base, NULL, &length, 0, protect, parameters, count);
    printf("ex %s: status 0x%08lX", label, (ULONG)status);
    if (status >= 0) {
        MEMORY_BASIC_INFORMATION info = {0};
        VirtualQueryEx(process, base, &info, sizeof info);
        printf("; on64k %d; on 1 MiB %d; size 0x%IX; state 0x%lX prot 0x%lX type 0x%lX; below 2 GiB %d", ((ULONG_PTR)base & 0xFFFF) == 0,
               ((ULONG_PTR)base & 0xFFFFF) == 0, length, info.State, info.Protect, info.Type, (ULONG_PTR)base >> 31 == 0);
        nt_unmap(process, base);
    }
    if (map3) {
        SetLastError(0xDEAD);
        char *view = map3(section, process, NULL, 0, wanted, 0, protect, parameters, count);
        printf("; MapViewOfFile3 %d err %lu", view != NULL, GetLastError());
        if (view) nt_unmap(process, view);
    }
    printf("\n");
}

static void one_parameter(const char *label, HANDLE section, ULONG64 type, ULONG64 value) {
    MEM_EXTENDED_PARAMETER parameter;
    memset(&parameter, 0, sizeof parameter);
    memcpy(&parameter, &type, 8);
    parameter.ULong64 = value;
    ex_line(label, section, GetCurrentProcess(), PAGE_READWRITE, &parameter, 1);
}

static void unmap_line(const char *label, HANDLE section, HANDLE through, HANDLE process, SIZE_T offset, ULONG flags, int plain) {
    PVOID base = NULL;
    SIZE_T length = 0x3000;
    NTSTATUS status = nt_map_ex(section, process, &base, NULL, &length, 0, PAGE_READWRITE, NULL, 0);
    if (status < 0) {
        printf("unmap %s: no view, status 0x%08lX\n", label, (ULONG)status);
        return;
    }
    MEMORY_BASIC_INFORMATION info = {0};
    if (plain) {
        status = nt_unmap(through, (char *)base + offset);
    } else {
        status = nt_unmap_ex(through, (char *)base + offset, flags);
    }
    VirtualQueryEx(process, base, &info, sizeof info);
    printf("unmap %s%s: status 0x%08lX; state after 0x%lX", label, plain ? " (NtUnmapViewOfSection)" : "", (ULONG)status, info.State);
    if (info.State != MEM_FREE) {
        if (info.Type == MEM_MAPPED) {
            nt_unmap(process, base);
        } else {
            printf(" type 0x%lX", info.Type);
            VirtualFreeEx(process, base, 0, MEM_RELEASE);
        }
    } else if (status >= 0) {
        if (plain) {
            status = nt_unmap(through, (char *)base + offset);
        } else {
            status = nt_unmap_ex(through, (char *)base + offset, flags);
        }
        printf("; again 0x%08lX", (ULONG)status);
    }
    printf("\n");
}

static void extended(void) {
    HANDLE here = GetCurrentProcess();
    HANDLE section = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 0x23000, NULL);
    HANDLE event = CreateEventW(NULL, TRUE, FALSE, NULL);
    printf("exported: NtMapViewOfSectionEx %d NtUnmapViewOfSectionEx %d ZwUnmapViewOfSectionEx %d MapViewOfFile3 %d VirtualAlloc2 %d\n", nt_map_ex != NULL,
           nt_unmap_ex != NULL, GetProcAddress(GetModuleHandleA("ntdll.dll"), "ZwUnmapViewOfSectionEx") != NULL, map3 != NULL, alloc2 != NULL);
    if (!nt_map_ex) return;
    ex_line("no parameters", section, here, PAGE_READWRITE, NULL, 0);
    /* A NUMA node alone. */
    one_parameter("node 0", section, 2, 0);
    one_parameter("node 1", section, 2, 1);
    one_parameter("node 200", section, 2, 200);
    one_parameter("node 0xFFFFFFFF", section, 2, 0xFFFFFFFF);
    one_parameter("node 0 with the high half set", section, 2, 0x100000000ULL);
    /* A partition, a user physical handle. */
    one_parameter("partition handle 0", section, 3, 0);
    one_parameter("partition handle 0x12344", section, 3, 0x12344);
    one_parameter("partition handle an event", section, 3, (ULONG_PTR)event);
    one_parameter("user physical handle 0", section, 4, 0);
    one_parameter("user physical handle 0x12344", section, 4, 0x12344);
    /* Attribute flags. */
    static const ULONG64 attributes[] = {0, 0x1, 0x2, 0x4, 0x8, 0x10, 0x20, 0x40, 0x80, 0x100, 0x8000000000000000ULL};
    for (int i = 0; i < 11; i++) {
        char label[64];
        sprintf(label, "attribute flags 0x%llX", attributes[i]);
        one_parameter(label, section, 5, attributes[i]);
    }
    /* An image machine: a data section, then images. */
    static const ULONG64 machines[] = {0, 0x8664, 0x14C, 0xAA64, 0x1C4, 0x1234};
    for (int i = 0; i < 6; i++) {
        char label[64];
        sprintf(label, "image machine 0x%llX of a data section", machines[i]);
        one_parameter(label, section, 6, machines[i]);
    }
    for (int kind = 0; kind < 2; kind++) {
        wchar_t path[MAX_PATH];
        int of = kind ? (width == 64 ? 86 : 64) : width;
        swprintf(path, MAX_PATH, L"%ls\\dll2420-x%d.dll", own_folder, of);
        HANDLE file = CreateFileW(path, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
        HANDLE image = CreateFileMappingW(file, NULL, PAGE_READONLY | SEC_IMAGE, 0, 0, NULL);
        printf("image section of the %s width's dll: made %d err %lu\n", kind ? "other" : "process's", image != NULL, GetLastError());
        if (image) {
            MEM_EXTENDED_PARAMETER parameter;
            char label[96];
            sprintf(label, "the %s width's image, no parameters", kind ? "other" : "process's");
            ex_line(label, image, here, PAGE_READONLY, NULL, 0);
            for (int i = 0; i < 6; i++) {
                memset(&parameter, 0, sizeof parameter);
                parameter.Type = 6;
                parameter.ULong64 = machines[i];
                sprintf(label, "the %s width's image, machine 0x%llX", kind ? "other" : "process's", machines[i]);
                ex_line(label, image, here, PAGE_READONLY, &parameter, 1);
            }
            CloseHandle(image);
        }
        CloseHandle(file);
    }
    /* Types past the image machine, the reserved bits. */
    one_parameter("type 7", section, 7, 0);
    one_parameter("type 8", section, 8, 0);
    one_parameter("type 9", section, 9, 0);
    one_parameter("type 255", section, 255, 0);
    one_parameter("node 0 with a reserved bit (0x102)", section, 0x102, 0);
    one_parameter("node 0 with the top reserved bit", section, 0x8000000000000002ULL, 0);
    /* Two of a kind, a node and attribute flags. */
    MEM_EXTENDED_PARAMETER two[2];
    memset(two, 0, sizeof two);
    two[0].Type = 2;
    two[1].Type = 2;
    ex_line("node 0 twice", section, here, PAGE_READWRITE, two, 2);
    two[1].Type = 5;
    ex_line("node 0 and attribute flags 0", section, here, PAGE_READWRITE, two, 2);
    /* Alignments. */
    MEM_ADDRESS_REQUIREMENTS requirements;
    MEM_EXTENDED_PARAMETER parameter;
    memset(&parameter, 0, sizeof parameter);
    memset(&requirements, 0, sizeof requirements);
    parameter.Type = MemExtendedParameterAddressRequirements;
    parameter.Pointer = &requirements;
    static const SIZE_T alignments[] = {0x10000, 0x1000, 0x1, 0x20000, 0x100000, 0x400000, 0x10001, 0x40000000};
    for (int i = 0; i < 8; i++) {
        char label[64];
        requirements.Alignment = alignments[i];
        sprintf(label, "alignment 0x%IX", alignments[i]);
        ex_line(label, section, here, PAGE_READWRITE, &parameter, 1);
    }
    requirements.Alignment = 0x10000;
    requirements.HighestEndingAddress = (PVOID)(ULONG_PTR)0x3FFFFFFF;
    ex_line("alignment 0x10000 below 0x3FFFFFFF", section, here, PAGE_READWRITE, &parameter, 1);
    requirements.Alignment = 0x100000;
    ex_line("alignment 0x100000 below 0x3FFFFFFF", section, here, PAGE_READWRITE, &parameter, 1);
    requirements.Alignment = 0x10000;
    requirements.HighestEndingAddress = NULL;
    ex_line("alignment 0x10000 in the child", section, child, PAGE_READWRITE, &parameter, 1);
    /* NtUnmapViewOfSectionEx. */
    if (nt_unmap_ex) {
        HANDLE query = NULL, operate = NULL, child_query = NULL;
        DuplicateHandle(here, here, here, &query, PROCESS_QUERY_INFORMATION, FALSE, 0);
        DuplicateHandle(here, here, here, &operate, PROCESS_VM_OPERATION, FALSE, 0);
        DuplicateHandle(here, child, here, &child_query, PROCESS_QUERY_INFORMATION | PROCESS_VM_READ | PROCESS_VM_WRITE, FALSE, 0);
        static const ULONG flags[] = {0, 1, 2, 3, 4, 8, 0x10, 0x8000, 0x80000000};
        for (int i = 0; i < 9; i++) {
            char label[64];
            sprintf(label, "flags 0x%lX", flags[i]);
            unmap_line(label, section, here, here, 0, flags[i], 0);
        }
        unmap_line("flags 0", section, here, here, 0, 0, 1);
        unmap_line("an address inside the view", section, here, here, 0x1800, 0, 0);
        unmap_line("an address inside the view", section, here, here, 0x1800, 0, 1);
        unmap_line("the view's last byte", section, here, here, 0x2FFF, 0, 0);
        unmap_line("the byte after the view", section, here, here, 0x3000, 0, 0);
        unmap_line("the byte after the view", section, here, here, 0x3000, 0, 1);
        unmap_line("in the child", section, child, child, 0, 0, 0);
        unmap_line("in the child, flags 1", section, child, child, 0, 1, 0);
        unmap_line("a process handle of PROCESS_QUERY_INFORMATION", section, query, here, 0, 0, 0);
        unmap_line("a process handle of PROCESS_VM_OPERATION", section, operate, here, 0, 0, 0);
        unmap_line("the child without PROCESS_VM_OPERATION", section, child_query, child, 0, 0, 0);
        unmap_line("process handle 0x12344", section, (HANDLE)(ULONG_PTR)0x12344, here, 0, 0, 0);
        unmap_line("process handle 0", section, NULL, here, 0, 0, 0);
        unmap_line("process handle an event", section, event, here, 0, 0, 0);
        unmap_line("process handle 0x12344, flags 4", section, (HANDLE)(ULONG_PTR)0x12344, here, 0, 4, 0);
        /* Memory that is no view. */
        char *memory = VirtualAlloc(NULL, 0x10000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
        printf("unmap ex of committed memory: status 0x%08lX; state after 0x%lX\n", (ULONG)nt_unmap_ex(here, memory, 0), state_at((unsigned char *)memory));
        printf("unmap of committed memory (NtUnmapViewOfSection): status 0x%08lX\n", (ULONG)nt_unmap(here, memory));
        VirtualFree(memory, 0, MEM_RELEASE);
        printf("unmap ex of a free address: status 0x%08lX\n", (ULONG)nt_unmap_ex(here, memory, 0));
        printf("unmap ex of address 0: status 0x%08lX\n", (ULONG)nt_unmap_ex(here, NULL, 0));
        printf("unmap ex of address 0, flags 4: status 0x%08lX\n", (ULONG)nt_unmap_ex(here, NULL, 4));
        /* A placeholder kept, with and without one. */
        if (alloc2 && map3) {
            char *holder = alloc2(here, NULL, 0x20000, MEM_RESERVE | 0x00040000, PAGE_NOACCESS, NULL, 0);
            char *view = holder ? map3(section, here, holder, 0, 0x20000, 0x4000, PAGE_READWRITE, NULL, 0) : NULL;
            printf("placeholder: reserved %d replaced %d", holder != NULL, view != NULL);
            if (view) {
                MEMORY_BASIC_INFORMATION info = {0};
                NTSTATUS status = nt_unmap_ex(here, view, 2);
                VirtualQuery(holder, &info, sizeof info);
                printf("; unmapped with flags 2: status 0x%08lX state 0x%lX type 0x%lX", (ULONG)status, info.State, info.Type);
                status = nt_unmap_ex(here, holder, 0);
                printf("; unmap ex of the placeholder 0x%08lX", (ULONG)status);
                view = map3(section, here, holder, 0, 0x20000, 0x4000, PAGE_READWRITE, NULL, 0);
                printf("; replaced again %d", view != NULL);
                if (view) {
                    status = nt_unmap_ex(here, view, 0);
                    VirtualQuery(holder, &info, sizeof info);
                    printf("; unmapped with flags 0: status 0x%08lX state 0x%lX", (ULONG)status, info.State);
                    if (info.State != MEM_FREE) VirtualFree(holder, 0, MEM_RELEASE);
                } else {
                    VirtualFree(holder, 0, MEM_RELEASE);
                }
            }
            printf("\n");
        }
        /* An image's view. */
        wchar_t path[MAX_PATH];
        swprintf(path, MAX_PATH, L"%ls\\dll2420-x%d.dll", own_folder, width);
        HANDLE file = CreateFileW(path, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
        HANDLE image = CreateFileMappingW(file, NULL, PAGE_READONLY | SEC_IMAGE, 0, 0, NULL);
        PVOID base = NULL;
        SIZE_T length = 0;
        NTSTATUS status = nt_map(image, here, &base, 0, 0, NULL, &length, 2, 0, PAGE_READONLY);
        printf("unmap ex of an image's view: mapped 0x%08lX", (ULONG)status);
        if (status >= 0) {
            status = nt_unmap_ex(here, (char *)base + 0x1000, 0);
            printf("; by an address inside 0x%08lX state after 0x%lX", (ULONG)status, state_at(base));
            if (state_at(base) != MEM_FREE) nt_unmap(here, base);
        }
        printf("\n");
        CloseHandle(image);
        CloseHandle(file);
        CloseHandle(query);
        CloseHandle(operate);
        CloseHandle(child_query);
    }
    CloseHandle(event);
    CloseHandle(section);
}

int wmain(int argc, wchar_t **argv) {
    if (argc >= 3 && !wcscmp(argv[1], L"make")) return make(argv[2]);
    width = sizeof(void *) == 8 ? 64 : 86;
    HMODULE ntdll = GetModuleHandleA("ntdll.dll"), kernelbase = GetModuleHandleA("kernelbase.dll");
    nt_map = (MapFn)GetProcAddress(ntdll, "NtMapViewOfSection");
    nt_map_ex = (MapExFn)GetProcAddress(ntdll, "NtMapViewOfSectionEx");
    nt_unmap = (UnmapFn)GetProcAddress(ntdll, "NtUnmapViewOfSection");
    nt_unmap_ex = (UnmapExFn)GetProcAddress(ntdll, "NtUnmapViewOfSectionEx");
    map3 = (Map3Fn)GetProcAddress(kernelbase, "MapViewOfFile3");
    alloc2 = (Alloc2Fn)GetProcAddress(kernelbase, "VirtualAlloc2");
    GetModuleFileNameW(NULL, own_folder, MAX_PATH);
    wchar_t self[MAX_PATH];
    wcscpy(self, own_folder);
    *wcsrchr(own_folder, L'\\') = 0;
    swprintf(work, MAX_PATH, L"%ls\\w%d", own_folder, width);
    CreateDirectoryW(work, NULL);
    GetSystemDirectoryW(system_folder, MAX_PATH);
    STARTUPINFOW startup = {sizeof startup};
    PROCESS_INFORMATION made = {0};
    if (CreateProcessW(self, NULL, NULL, NULL, FALSE, CREATE_SUSPENDED, NULL, NULL, &startup, &made)) child = made.hProcess;
    printf("width %d; child %d\n", width, child != NULL);
    own();
    loaded();
    odd();
    systems();
    extended();
    fflush(stdout);
    if (child) TerminateProcess(child, 0);
    return 0;
}
