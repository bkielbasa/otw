// resenum2450: the resource calls with languages, enumerations and a
// `.mui` satellite (#2450), and a 32-bit caller's MapViewOfFile3 and
// MapViewOfFileNuma2 with an offset of 4 GiB and more (#2452).
//
// Build: cl /nologo /W3 /MT resenum2450.c (x64 and x86). It needs beside
// it `base2450-ARCH.dll` (a DLL with no resources: datafile2420dll.c
// linked with /MANIFEST:NO), which it copies and fills with resources of
// its own through UpdateResource, and for the MUI part what
// resenum2450.yml builds from resenum2450.rc (see the notes).
//
// It prints numbers and the names it gave its own resources: no address,
// no contents of any file that is not its own.
#define WIN32_LEAN_AND_MEAN
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <wchar.h>
#include <stdarg.h>
#include <string.h>

#pragma comment(lib, "user32.lib")

#define UNTOUCHED 57005
#define ARCH (sizeof(void *) == 8 ? L"x64" : L"x86")

static wchar_t here[MAX_PATH];  // the probe's folder
static wchar_t work[MAX_PATH];  // where it makes its files

// ── Text ─────────────────────────────────────────────────────────────

static char *slot(void) {
    static char ring[64][512];
    static int at;
    return ring[at++ & 63];
}

static const char *label(const char *format, ...) {
    char *out = slot();
    va_list list;
    va_start(list, format);
    vsnprintf(out, 511, format, list);
    va_end(list);
    return out;
}

static const char *text_w(const wchar_t *text, int length) {
    char *out = slot(), *p = out;
    int i;
    *p++ = '"';
    for (i = 0; (length < 0 ? text[i] != 0 : i < length) && p < out + 480; i++) {
        if (text[i] >= 0x20 && text[i] < 0x7F && text[i] != '"') *p++ = (char)text[i];
        else p += sprintf(p, "\\u%04X", (unsigned)text[i]);
    }
    *p++ = '"';
    *p = 0;
    return out;
}

// A type or a name as a callback or a caller has it: #ID or "TEXT".
static const char *show_w(const wchar_t *id) {
    if (IS_INTRESOURCE(id)) return label("#%u", (unsigned)(ULONG_PTR)id);
    return text_w(id, -1);
}

static const char *show_a(const char *id) {
    char *out, *p;
    if (IS_INTRESOURCE(id)) return label("#%u", (unsigned)(ULONG_PTR)id);
    out = slot();
    p = out;
    *p++ = '"';
    for (; *id && p < out + 480; id++) {
        if ((unsigned char)*id >= 0x20 && (unsigned char)*id < 0x7F && *id != '"') *p++ = *id;
        else p += sprintf(p, "\\x%02X", (unsigned char)*id);
    }
    *p++ = '"';
    *p = 0;
    return out;
}

static const wchar_t *path(const wchar_t *folder, const wchar_t *format, ...) {
    static wchar_t ring[16][MAX_PATH];
    static int at;
    wchar_t name[MAX_PATH], *out = ring[at++ & 15];
    va_list list;
    va_start(list, format);
    _vsnwprintf(name, MAX_PATH - 1, format, list);
    va_end(list);
    name[MAX_PATH - 1] = 0;
    _snwprintf(out, MAX_PATH - 1, L"%s\\%s", folder, name);
    out[MAX_PATH - 1] = 0;
    return out;
}

// A path that stays (`path`'s are a few at a time).
static const wchar_t *keep(const wchar_t *file) {
    return file ? _wcsdup(file) : NULL;
}

static int exists(const wchar_t *file) {
    return GetFileAttributesW(file) != INVALID_FILE_ATTRIBUTES;
}

// ── The probe's own resources ────────────────────────────────────────

static HANDLE update;
static int failures;

static void res_begin(const wchar_t *file) {
    update = BeginUpdateResourceW(file, FALSE);
    if (!update) {
        failures++;
        printf("BeginUpdateResource failed: %lu\n", GetLastError());
    }
}

static void res_put(const wchar_t *type, const wchar_t *name, WORD lang, const void *data, unsigned size) {
    if (update && !UpdateResourceW(update, type, name, lang, (void *)data, size)) {
        failures++;
        printf("UpdateResource %s %s 0x%X failed: %lu\n", show_w(type), show_w(name), lang, GetLastError());
    }
}

static void res_end(void) {
    if (update && !EndUpdateResourceW(update, FALSE)) {
        failures++;
        printf("EndUpdateResource failed: %lu\n", GetLastError());
    }
    update = NULL;
}

// `size` bytes: the language, then filler.
static void res_data(const wchar_t *type, const wchar_t *name, WORD lang, unsigned size) {
    BYTE data[256];
    memset(data, 'x', sizeof data);
    data[0] = (BYTE)lang;
    data[1] = (BYTE)(lang >> 8);
    res_put(type, name, lang, data, size);
}

// A string table block: its entries 1 and 3 (NULL: empty), the rest empty.
static void res_strings(WORD block, WORD lang, const wchar_t *one, const wchar_t *three) {
    WORD data[256];
    unsigned at = 0, i;
    for (i = 0; i < 16; i++) {
        const wchar_t *text = i == 1 ? one : i == 3 ? three : NULL;
        unsigned length = text ? (unsigned)wcslen(text) : 0;
        data[at++] = (WORD)length;
        if (length) memcpy(&data[at], text, length * 2);
        at += length;
    }
    res_put(MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(block), lang, data, at * 2);
}

// A message table with the one message 0x100.
static void res_message(WORD lang, const wchar_t *text) {
    BYTE data[256];
    DWORD *head = (DWORD *)data;
    WORD *entry = (WORD *)(data + 16);
    unsigned length = (unsigned)wcslen(text), size = (4 + (length + 1) * 2 + 3) & ~3u;
    memset(data, 0, sizeof data);
    head[0] = 1;      // blocks
    head[1] = 0x100;  // low
    head[2] = 0x100;  // high
    head[3] = 16;     // offset of the entries
    entry[0] = (WORD)size;
    entry[1] = 1;  // Unicode
    memcpy(&entry[2], text, length * 2);
    res_put(MAKEINTRESOURCEW(11), MAKEINTRESOURCEW(1), lang, data, 16 + size);
}

static const wchar_t *copy_of_base(const wchar_t *name) {
    const wchar_t *file = path(work, L"%s", name);
    if (!CopyFileW(path(here, L"base2450-%s.dll", ARCH), file, FALSE)) {
        failures++;
        printf("copy of the base DLL failed: %lu\n", GetLastError());
    }
    return file;
}

// The module of the enumerations: named and numbered types and names,
// given in lower case too, several languages of one name.
static const wchar_t *make_rich(void) {
    const wchar_t *file = copy_of_base(L"rich2450.dll");
    res_begin(file);
    res_data(MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(1), 0x409, 20);
    res_data(MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(1), 0x415, 21);
    res_data(MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(1), 0x407, 22);
    res_data(MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(2), 0x409, 23);
    res_data(MAKEINTRESOURCEW(10), L"BETA", 0x409, 24);
    res_data(MAKEINTRESOURCEW(10), L"alpha", 0x000, 25);
    res_data(MAKEINTRESOURCEW(10), L"alpha", 0x809, 26);
    res_data(MAKEINTRESOURCEW(300), MAKEINTRESOURCEW(7), 0x415, 27);
    res_data(L"ZEBRA", MAKEINTRESOURCEW(1), 0x409, 28);
    res_data(L"ZEBRA", L"\x017C\x00F3\x0142w", 0x409, 29);
    res_data(L"apple", MAKEINTRESOURCEW(3), 0x409, 30);
    res_data(L"#77", MAKEINTRESOURCEW(1), 0x409, 31);
    res_data(MAKEINTRESOURCEW(10), L"#88", 0x409, 32);
    res_strings(1, 0x409, L"en-one", L"en-three");
    res_strings(1, 0x415, L"pl-jeden", L"pl-trzy");
    res_strings(5, 0x415, L"pl-only", NULL);
    res_message(0x409, L"msg-en\r\n");
    res_message(0x415, L"msg-pl\r\n");
    res_end();
    return file;
}

// ── A file's resource directory, as it lies in the file ──────────────

static BYTE *read_file(const wchar_t *file, DWORD *size) {
    HANDLE handle = CreateFileW(file, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    BYTE *bytes;
    DWORD done = 0;
    if (handle == INVALID_HANDLE_VALUE) return NULL;
    *size = GetFileSize(handle, NULL);
    bytes = (BYTE *)malloc(*size + 16);
    if (!ReadFile(handle, bytes, *size, &done, NULL) || done != *size) {
        free(bytes);
        bytes = NULL;
    }
    CloseHandle(handle);
    return bytes;
}

// The file offset of the resource directory, 0 for none.
static DWORD directory_offset(BYTE *file) {
    IMAGE_DOS_HEADER *dos = (IMAGE_DOS_HEADER *)file;
    IMAGE_NT_HEADERS32 *nt = (IMAGE_NT_HEADERS32 *)(file + dos->e_lfanew);
    IMAGE_SECTION_HEADER *section = (IMAGE_SECTION_HEADER *)((BYTE *)&nt->OptionalHeader + nt->FileHeader.SizeOfOptionalHeader);
    DWORD rva = nt->OptionalHeader.Magic == 0x20B ? ((IMAGE_NT_HEADERS64 *)nt)->OptionalHeader.DataDirectory[2].VirtualAddress
                                                  : nt->OptionalHeader.DataDirectory[2].VirtualAddress;
    unsigned i;
    if (!rva) return 0;
    for (i = 0; i < nt->FileHeader.NumberOfSections; i++) {
        if (rva >= section[i].VirtualAddress && rva < section[i].VirtualAddress + section[i].SizeOfRawData) {
            return section[i].PointerToRawData + (rva - section[i].VirtualAddress);
        }
    }
    return 0;
}

static const char *entry_name(BYTE *root, DWORD id, int language) {
    if (id & 0x80000000) {
        WORD *string = (WORD *)(root + (id & 0x7FFFFFFF));
        return text_w((const wchar_t *)(string + 1), string[0]);
    }
    return language ? label("0x%X", id) : label("#%u", id);
}

static void dump_directory(BYTE *root, DWORD at, int level, const char *prefix) {
    WORD named = *(WORD *)(root + at + 12), ids = *(WORD *)(root + at + 14);
    DWORD *entries = (DWORD *)(root + at + 16);
    char line[2048];
    unsigned i;
    line[0] = 0;
    for (i = 0; i < (unsigned)named + ids; i++) {
        strcat(line, " ");
        strcat(line, entry_name(root, entries[i * 2], level == 2));
    }
    printf("directory %s: named %u ids %u:%s\n", prefix, named, ids, line);
    if (level == 2) return;
    for (i = 0; i < (unsigned)named + ids; i++) {
        if (entries[i * 2 + 1] & 0x80000000) {
            const char *name = entry_name(root, entries[i * 2], 0);
            dump_directory(root, entries[i * 2 + 1] & 0x7FFFFFFF, level + 1, level == 0 ? name : label("%s/%s", prefix, name));
        }
    }
}

static void dump_file(const wchar_t *file) {
    DWORD size = 0, at;
    BYTE *bytes = read_file(file, &size);
    if (!bytes || !(at = directory_offset(bytes))) {
        printf("directory: none\n");
        return;
    }
    dump_directory(bytes + at, 0, 0, "root");
    free(bytes);
}

static void swap_entries(BYTE *directory) {
    WORD named = *(WORD *)(directory + 12);
    BYTE *first = directory + 16 + named * 8, kept[8];
    memcpy(kept, first, 8);
    memcpy(first, first + 8, 8);
    memcpy(first + 8, kept, 8);
}

// A copy of `file` whose first two numbered types, and the first two
// numbered names of type 10, are the other way round in the directory.
static const wchar_t *make_swapped(const wchar_t *file) {
    const wchar_t *out = path(work, L"swapped2450.dll");
    DWORD size = 0, at, done = 0;
    BYTE *bytes = read_file(file, &size), *root;
    HANDLE handle;
    unsigned i;
    if (!bytes || !(at = directory_offset(bytes))) return NULL;
    root = bytes + at;
    swap_entries(root);
    for (i = 0; i < (unsigned)*(WORD *)(root + 12) + *(WORD *)(root + 14); i++) {
        DWORD *entry = (DWORD *)(root + 16 + i * 8);
        if (entry[0] == 10) swap_entries(root + (entry[1] & 0x7FFFFFFF));
    }
    handle = CreateFileW(out, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    if (handle == INVALID_HANDLE_VALUE || !WriteFile(handle, bytes, size, &done, NULL)) out = NULL;
    if (handle != INVALID_HANDLE_VALUE) CloseHandle(handle);
    free(bytes);
    return out;
}

// ── Enumerations ─────────────────────────────────────────────────────

static char seen[8192];
static int calls, stop_at, odd;
static DWORD stop_error;
static HMODULE expected;
#define COOKIE ((LONG_PTR)0x2450)

static BOOL next(HMODULE module, LONG_PTR param, const char *text) {
    size_t used = strlen(seen);
    if (used + strlen(text) + 2 < sizeof seen) {
        if (used) strcat(seen, " ");
        strcat(seen, text);
    }
    if (module != expected || param != COOKIE) odd = 1;
    calls++;
    if (stop_at && calls == stop_at) {
        if (stop_error) SetLastError(stop_error);
        return FALSE;
    }
    return TRUE;
}

static BOOL CALLBACK types_w(HMODULE module, LPWSTR type, LONG_PTR param) { return next(module, param, show_w(type)); }
static BOOL CALLBACK types_a(HMODULE module, LPSTR type, LONG_PTR param) { return next(module, param, show_a(type)); }
static BOOL CALLBACK names_w(HMODULE module, LPCWSTR type, LPWSTR name, LONG_PTR param) { (void)type; return next(module, param, show_w(name)); }
static BOOL CALLBACK names_a(HMODULE module, LPCSTR type, LPSTR name, LONG_PTR param) { (void)type; return next(module, param, show_a(name)); }
static BOOL CALLBACK langs_w(HMODULE module, LPCWSTR type, LPCWSTR name, WORD lang, LONG_PTR param) { (void)type; (void)name; return next(module, param, label("0x%X", lang)); }
static BOOL CALLBACK langs_a(HMODULE module, LPCSTR type, LPCSTR name, WORD lang, LONG_PTR param) { (void)type; (void)name; return next(module, param, label("0x%X", lang)); }

static void begin(HMODULE module) {
    seen[0] = 0;
    calls = 0;
    odd = 0;
    expected = module;
    SetLastError(UNTOUCHED);
}

static void finish(const char *what, BOOL result, DWORD error) {
    printf("%s: ret %d err %lu calls %d%s:%s%s\n", what, result, error, calls, odd ? " odd" : "", seen[0] ? " " : "", seen);
    stop_at = 0;
    stop_error = 0;
}

#define ENUM(what, call) do { BOOL result_; DWORD error_; begin(h); result_ = (call); error_ = GetLastError(); finish(what, result_, error_); } while (0)

// A call that may fault: its result, or the exception.
static void guarded(const char *what, HMODULE h, int which) {
    BOOL result = 0;
    DWORD error = 0, code = 0;
    begin(h);
    __try {
        switch (which) {
        case 0: result = EnumResourceTypesW(h, NULL, COOKIE); break;
        case 1: result = EnumResourceNamesW(h, MAKEINTRESOURCEW(10), NULL, COOKIE); break;
        case 2: result = EnumResourceLanguagesW(h, MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(1), NULL, COOKIE); break;
        case 3: result = LoadStringW(h, 1, NULL, 0); break;
        case 4: result = LoadStringW(h, 1, NULL, 8); break;
        case 5: result = LoadStringW(h, 100, NULL, 0); break;
        }
        error = GetLastError();
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        code = GetExceptionCode();
    }
    if (code) printf("%s: exception 0x%08lX\n", what, code);
    else printf("%s: ret %d err %lu\n", what, result, error);
}

// ── Finding ──────────────────────────────────────────────────────────

// Whether `address` is in the view or the image `h` is the handle of.
static int inside(HMODULE h, const void *address) {
    MEMORY_BASIC_INFORMATION info;
    if (!VirtualQuery(address, &info, sizeof info)) return 0;
    return (ULONG_PTR)info.AllocationBase == ((ULONG_PTR)h & ~(ULONG_PTR)3);
}

// What FindResource (`lang` -1) or FindResourceEx finds: the language its
// data starts with (the probe's own data), or the error. `full`: the
// size, whether it is in the module and the last error too.
static const char *find(HMODULE h, const wchar_t *type, const wchar_t *name, int lang, int full) {
    HRSRC found;
    HGLOBAL loaded;
    const BYTE *data;
    DWORD error, size;
    SetLastError(UNTOUCHED);
    found = lang < 0 ? FindResourceW(h, name, type) : FindResourceExW(h, type, name, (WORD)lang);
    error = GetLastError();
    if (!found) return label("err %lu", error);
    size = SizeofResource(h, found);
    loaded = LoadResource(h, found);
    data = (const BYTE *)LockResource(loaded);
    if (!data) return label("no data err %lu", GetLastError());
    if (!full) return label("0x%X", data[0] | data[1] << 8);
    return label("0x%X size %lu inside %d locked-is-loaded %d err %lu", data[0] | data[1] << 8, size, inside(h, data), (void *)loaded == (void *)data, error);
}

static const char *find_a(HMODULE h, const char *type, const char *name, int lang) {
    HRSRC found;
    const BYTE *data;
    DWORD error;
    SetLastError(UNTOUCHED);
    found = lang < 0 ? FindResourceA(h, name, type) : FindResourceExA(h, type, name, (WORD)lang);
    error = GetLastError();
    if (!found) return label("err %lu", error);
    data = (const BYTE *)LockResource(LoadResource(h, found));
    return label("0x%X size %lu err %lu", data[0] | data[1] << 8, SizeofResource(h, found), error);
}

static const char *string_w(HMODULE h, UINT id, int capacity) {
    wchar_t buffer[64];
    int length;
    DWORD error;
    memset(buffer, 0, sizeof buffer);
    buffer[0] = L'?';
    SetLastError(UNTOUCHED);
    length = LoadStringW(h, id, buffer, capacity);
    error = GetLastError();
    return label("%d %s err %lu", length, text_w(buffer, -1), error);
}

static const char *string_a(HMODULE h, UINT id, int capacity) {
    char buffer[64];
    int length;
    DWORD error;
    memset(buffer, 0, sizeof buffer);
    buffer[0] = '?';
    SetLastError(UNTOUCHED);
    length = LoadStringA(h, id, buffer, capacity);
    error = GetLastError();
    return label("%d %s err %lu", length, show_a(buffer), error);
}

// LoadStringW with a buffer length of 0: the length, the text the
// pointer is at, whether it is in the module.
static const char *string_pointer(HMODULE h, UINT id) {
    const wchar_t *pointer = NULL;
    int length;
    DWORD error;
    SetLastError(UNTOUCHED);
    length = LoadStringW(h, id, (LPWSTR)&pointer, 0);
    error = GetLastError();
    if (!pointer) return label("%d no pointer err %lu", length, error);
    return label("%d %s inside %d err %lu", length, text_w(pointer, length), inside(h, pointer), error);
}

static const char *message(HMODULE h, DWORD id, DWORD lang) {
    wchar_t buffer[64];
    DWORD length, error;
    unsigned i;
    memset(buffer, 0, sizeof buffer);
    SetLastError(UNTOUCHED);
    length = FormatMessageW(FORMAT_MESSAGE_FROM_HMODULE | FORMAT_MESSAGE_IGNORE_INSERTS, h, id, lang, buffer, 64, NULL);
    error = GetLastError();
    for (i = 0; buffer[i]; i++) if (buffer[i] < 0x20) buffer[i] = L'.';
    return label("%lu %s err %lu", length, text_w(buffer, -1), error);
}

// ── The ways a file is loaded ────────────────────────────────────────

typedef struct { const char *name; DWORD flags; } Way;
static const Way WAYS[] = {{"module", 0}, {"datafile", 0x2}, {"image", 0x20}, {"datafile+image", 0x22}};

static HMODULE load(const wchar_t *file, const Way *way) {
    HMODULE h = way->flags ? LoadLibraryExW(file, NULL, way->flags) : LoadLibraryW(file);
    if (!h) printf("%s: not loaded, error %lu\n", way->name, GetLastError());
    return h;
}

static const wchar_t *const TYPE_ASKS[] = {
    MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(300), MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(77), MAKEINTRESOURCEW(11), MAKEINTRESOURCEW(999),
    L"ZEBRA", L"zebra", L"Apple", L"NOPE", L"#77", L"#10", L"#0010", L"#10x", L"#", L"#65546", L"#-65526", L"# 10", L"#+10", L"#0x0A", L"#4294967306",
};
static const wchar_t *const NAME_ASKS[] = {
    MAKEINTRESOURCEW(1), MAKEINTRESOURCEW(2), MAKEINTRESOURCEW(999), L"ALPHA", L"alpha", L"Beta", L"NOPE", L"#1", L"#01", L"#1x", L"#65537", L"#88", MAKEINTRESOURCEW(88),
    L"\x017C\x00F3\x0142w", L"\x017B\x00D3\x0141W",
};
static const DWORD ENUM_FLAGS[] = {0, 1, 2, 3, 4, 8, 0x10};
static const WORD ENUM_LANGS[] = {0, 0x409, 0x415, 0x407, 0x419};
static const int FIND_LANGS[] = {-1, 0, 0x400, 0x800, 0x409, 0x809, 0x009, 0x415, 0x015, 0x407, 0x419, 0x07F, 0x1000, 0x0C00, 0x1400, 0xFFFF};
#define COUNT(list) (sizeof(list) / sizeof(list[0]))

static void rich(const wchar_t *file, const Way *way) {
    HMODULE h = load(file, way);
    const char *w = way->name;
    unsigned i, j;
    if (!h) return;
    printf("%s handle: bits %u\n", w, (unsigned)((ULONG_PTR)h & 3));
    ENUM(label("%s types W", w), EnumResourceTypesW(h, types_w, COOKIE));
    ENUM(label("%s types A", w), EnumResourceTypesA(h, types_a, COOKIE));
    for (i = 0; i < COUNT(ENUM_FLAGS); i++) {
        for (j = 0; j < 3; j++) {
            ENUM(label("%s types ExW flags 0x%lX lang 0x%X", w, ENUM_FLAGS[i], ENUM_LANGS[j]), EnumResourceTypesExW(h, types_w, COOKIE, ENUM_FLAGS[i], ENUM_LANGS[j]));
        }
    }
    ENUM(label("%s types ExA flags 0x0 lang 0x0", w), EnumResourceTypesExA(h, types_a, COOKIE, 0, 0));
    for (i = 0; i < COUNT(TYPE_ASKS); i++) {
        ENUM(label("%s names W of %s", w, show_w(TYPE_ASKS[i])), EnumResourceNamesW(h, TYPE_ASKS[i], names_w, COOKIE));
    }
    ENUM(label("%s names A of #10", w), EnumResourceNamesA(h, MAKEINTRESOURCEA(10), names_a, COOKIE));
    ENUM(label("%s names A of \"zebra\"", w), EnumResourceNamesA(h, "zebra", names_a, COOKIE));
    ENUM(label("%s names A of \"#10\"", w), EnumResourceNamesA(h, "#10", names_a, COOKIE));
    for (i = 0; i < 4; i++) {
        for (j = 0; j < 3; j++) {
            ENUM(label("%s names ExW of #10 flags 0x%lX lang 0x%X", w, ENUM_FLAGS[i], ENUM_LANGS[j]), EnumResourceNamesExW(h, MAKEINTRESOURCEW(10), names_w, COOKIE, ENUM_FLAGS[i], ENUM_LANGS[j]));
        }
    }
    ENUM(label("%s names ExA of #10 flags 0x0 lang 0x0", w), EnumResourceNamesExA(h, MAKEINTRESOURCEA(10), names_a, COOKIE, 0, 0));
    for (i = 0; i < COUNT(NAME_ASKS); i++) {
        ENUM(label("%s langs W of #10 %s", w, show_w(NAME_ASKS[i])), EnumResourceLanguagesW(h, MAKEINTRESOURCEW(10), NAME_ASKS[i], langs_w, COOKIE));
    }
    ENUM(label("%s langs W of #6 #1", w), EnumResourceLanguagesW(h, MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(1), langs_w, COOKIE));
    ENUM(label("%s langs W of #6 #5", w), EnumResourceLanguagesW(h, MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(5), langs_w, COOKIE));
    ENUM(label("%s langs W of #999 #1", w), EnumResourceLanguagesW(h, MAKEINTRESOURCEW(999), MAKEINTRESOURCEW(1), langs_w, COOKIE));
    ENUM(label("%s langs W of \"zebra\" #1", w), EnumResourceLanguagesW(h, L"zebra", MAKEINTRESOURCEW(1), langs_w, COOKIE));
    ENUM(label("%s langs A of #10 #1", w), EnumResourceLanguagesA(h, MAKEINTRESOURCEA(10), MAKEINTRESOURCEA(1), langs_a, COOKIE));
    ENUM(label("%s langs A of #10 \"alpha\"", w), EnumResourceLanguagesA(h, MAKEINTRESOURCEA(10), "alpha", langs_a, COOKIE));
    for (i = 0; i < 4; i++) {
        for (j = 0; j < COUNT(ENUM_LANGS); j++) {
            ENUM(label("%s langs ExW of #10 #1 flags 0x%lX lang 0x%X", w, ENUM_FLAGS[i], ENUM_LANGS[j]),
                 EnumResourceLanguagesExW(h, MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(1), langs_w, COOKIE, ENUM_FLAGS[i], ENUM_LANGS[j]));
        }
    }
    ENUM(label("%s langs ExA of #10 #1 flags 0x0 lang 0x0", w), EnumResourceLanguagesExA(h, MAKEINTRESOURCEA(10), MAKEINTRESOURCEA(1), langs_a, COOKIE, 0, 0));
    // A callback that says FALSE, with a last error of its own or without.
    for (i = 0; i < 2; i++) {
        DWORD own = i ? 1234 : 0;
        const char *with = i ? "and sets 1234" : "only";
        stop_at = 2; stop_error = own;
        ENUM(label("%s types W stopped at 2 %s", w, with), EnumResourceTypesW(h, types_w, COOKIE));
        stop_at = 1; stop_error = own;
        ENUM(label("%s types W stopped at 1 %s", w, with), EnumResourceTypesW(h, types_w, COOKIE));
        stop_at = 2; stop_error = own;
        ENUM(label("%s types A stopped at 2 %s", w, with), EnumResourceTypesA(h, types_a, COOKIE));
        stop_at = 2; stop_error = own;
        ENUM(label("%s types ExW stopped at 2 %s", w, with), EnumResourceTypesExW(h, types_w, COOKIE, 0, 0));
        stop_at = 2; stop_error = own;
        ENUM(label("%s names W of #10 stopped at 2 %s", w, with), EnumResourceNamesW(h, MAKEINTRESOURCEW(10), names_w, COOKIE));
        stop_at = 5; stop_error = own;
        ENUM(label("%s names W of #10 stopped at the last %s", w, with), EnumResourceNamesW(h, MAKEINTRESOURCEW(10), names_w, COOKIE));
        stop_at = 2; stop_error = own;
        ENUM(label("%s names ExW of #10 stopped at 2 %s", w, with), EnumResourceNamesExW(h, MAKEINTRESOURCEW(10), names_w, COOKIE, 0, 0));
        stop_at = 2; stop_error = own;
        ENUM(label("%s langs W of #10 #1 stopped at 2 %s", w, with), EnumResourceLanguagesW(h, MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(1), langs_w, COOKIE));
        stop_at = 2; stop_error = own;
        ENUM(label("%s langs ExW of #10 #1 stopped at 2 %s", w, with), EnumResourceLanguagesExW(h, MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(1), langs_w, COOKIE, 0, 0));
    }
    guarded(label("%s types W without a callback", w), h, 0);
    guarded(label("%s names W without a callback", w), h, 1);
    guarded(label("%s langs W without a callback", w), h, 2);
    // Finding: by the language, by names as text.
    for (i = 0; i < COUNT(FIND_LANGS); i++) {
        const char *ask = FIND_LANGS[i] < 0 ? "plain" : label("ex 0x%X", FIND_LANGS[i]);
        printf("%s find %s: #10 #1 %s; #10 \"ALPHA\" %s; #10 #2 %s; #300 #7 %s; #6 #1 %s; #6 #5 %s\n", w, ask,
               find(h, MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(1), FIND_LANGS[i], 0), find(h, MAKEINTRESOURCEW(10), L"ALPHA", FIND_LANGS[i], 0),
               find(h, MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(2), FIND_LANGS[i], 0), find(h, MAKEINTRESOURCEW(300), MAKEINTRESOURCEW(7), FIND_LANGS[i], 0),
               find(h, MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(1), FIND_LANGS[i], 0) [0] == 'e' ? find(h, MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(1), FIND_LANGS[i], 0) : "found",
               find(h, MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(5), FIND_LANGS[i], 0) [0] == 'e' ? find(h, MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(5), FIND_LANGS[i], 0) : "found");
    }
    printf("%s found: #10 #1 0x415 is %s\n", w, find(h, MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(1), 0x415, 1));
    printf("%s found: #10 #2 plain is %s\n", w, find(h, MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(2), -1, 1));
    for (i = 0; i < COUNT(TYPE_ASKS); i++) {
        printf("%s find type %s name #1: plain %s; ex 0x409 %s\n", w, show_w(TYPE_ASKS[i]), find(h, TYPE_ASKS[i], MAKEINTRESOURCEW(1), -1, 0), find(h, TYPE_ASKS[i], MAKEINTRESOURCEW(1), 0x409, 0));
    }
    for (i = 0; i < COUNT(NAME_ASKS); i++) {
        printf("%s find #10 name %s: plain %s; ex 0x409 %s; ex 0x809 %s\n", w, show_w(NAME_ASKS[i]), find(h, MAKEINTRESOURCEW(10), NAME_ASKS[i], -1, 0),
               find(h, MAKEINTRESOURCEW(10), NAME_ASKS[i], 0x409, 0), find(h, MAKEINTRESOURCEW(10), NAME_ASKS[i], 0x809, 0));
    }
    printf("%s find \"ZEBRA\" name \"\\u017C\\u00F3\\u0142w\": plain %s; upper %s; as stored %s\n", w, find(h, L"ZEBRA", L"\x017C\x00F3\x0142w", -1, 0), find(h, L"ZEBRA", L"\x017B\x00D3\x0141W", -1, 0),
           find(h, L"ZEBRA", L"\x017C\x00F3\x0142W", -1, 0));
    ENUM(label("%s langs W of \"ZEBRA\" as stored", w), EnumResourceLanguagesW(h, L"ZEBRA", L"\x017C\x00F3\x0142W", langs_w, COOKIE));
    printf("%s find A: #10 #1 plain %s; ex 0x415 %s; ex 0x419 %s; \"#10\" \"#1\" %s; \"zebra\" #1 %s; #10 \"alpha\" ex 0x809 %s; #10 #999 %s; #999 #1 %s\n", w,
           find_a(h, MAKEINTRESOURCEA(10), MAKEINTRESOURCEA(1), -1), find_a(h, MAKEINTRESOURCEA(10), MAKEINTRESOURCEA(1), 0x415), find_a(h, MAKEINTRESOURCEA(10), MAKEINTRESOURCEA(1), 0x419),
           find_a(h, "#10", "#1", -1), find_a(h, "zebra", MAKEINTRESOURCEA(1), -1), find_a(h, MAKEINTRESOURCEA(10), "alpha", 0x809), find_a(h, MAKEINTRESOURCEA(10), MAKEINTRESOURCEA(999), -1),
           find_a(h, MAKEINTRESOURCEA(999), MAKEINTRESOURCEA(1), -1));
    {
        DWORD size, error;
        HGLOBAL loaded;
        SetLastError(UNTOUCHED);
        size = SizeofResource(h, NULL);
        error = GetLastError();
        SetLastError(UNTOUCHED);
        loaded = LoadResource(h, NULL);
        printf("%s no resource: SizeofResource %lu err %lu; LoadResource %d err %lu", w, size, error, loaded != NULL, GetLastError());
        SetLastError(UNTOUCHED);
        printf("; LockResource %d err %lu\n", LockResource(NULL) != NULL, GetLastError());
    }
    // Strings.
    printf("%s string W: 1 %s; 2 %s; 3 %s; 4 %s; 65 %s; 100 %s\n", w, string_w(h, 1, 64), string_w(h, 2, 64), string_w(h, 3, 64), string_w(h, 4, 64), string_w(h, 65, 64), string_w(h, 100, 64));
    printf("%s string W cut: 1 in 1 %s; 1 in 3 %s; 1 in 7 %s; 100 in 1 %s\n", w, string_w(h, 1, 1), string_w(h, 1, 3), string_w(h, 1, 7), string_w(h, 100, 1));
    printf("%s string W pointer: 1 %s; 2 %s; 3 %s; 4 %s; 100 %s\n", w, string_pointer(h, 1), string_pointer(h, 2), string_pointer(h, 3), string_pointer(h, 4), string_pointer(h, 100));
    printf("%s string A: 1 %s; 2 %s; 100 %s; 1 in 1 %s; 1 in 3 %s; 1 in 0 %s; 100 in 0 %s\n", w, string_a(h, 1, 64), string_a(h, 2, 64), string_a(h, 100, 64), string_a(h, 1, 1), string_a(h, 1, 3),
           string_a(h, 1, 0), string_a(h, 100, 0));
    guarded(label("%s string W 1 with no buffer and length 0", w), h, 3);
    guarded(label("%s string W 1 with no buffer and length 8", w), h, 4);
    guarded(label("%s string W 100 with no buffer and length 0", w), h, 5);
    printf("%s message 0x100: lang 0x0 %s; 0x409 %s; 0x415 %s; 0x407 %s; 0x400 %s\n", w, message(h, 0x100, 0), message(h, 0x100, 0x409), message(h, 0x100, 0x415), message(h, 0x100, 0x407), message(h, 0x100, 0x400));
    printf("%s message 0x999: lang 0x0 %s; 0x409 %s\n", w, message(h, 0x999, 0), message(h, 0x999, 0x409));
    FreeLibrary(h);
}

// ── Which language is found ──────────────────────────────────────────

#define END 0xFFFF
static const WORD SETS[][5] = {
    {0x409, END},
    {0x415, END},
    {0x407, 0x415, END},
    {0x000, 0x415, END},
    {0x409, 0x415, END},
    {0x809, 0x415, END},
    {0x415, 0x809, 0xC09, END},
    {0x000, 0x409, 0x415, END},
    {0x009, 0x415, END},
    {0x400, 0x415, END},
    {0x07F, 0x415, END},
    {0x415, 0x416, 0x419, END},
    {0x407, 0x809, END},
    {0x1009, 0x809, END},
    {0x015, 0x407, END},
    {0x415, 0x015, 0x009, 0x000, END},
    {0x800, 0x407, END},
    {0x407, 0x007, 0x415, END},
    // With a first language (0x1) that no state of the thread asks for.
    {0x001, 0x407, 0x409, END},
    {0x001, 0x007, 0x415, END},
    {0x001, 0x015, END},
    {0x001, 0x009, END},
    {0x001, 0x409, END},
};

static const wchar_t *set_file(unsigned index) {
    return path(work, L"set2450-%u.dll", index);
}

static void make_sets(void) {
    unsigned i, j;
    for (i = 0; i < COUNT(SETS); i++) {
        wchar_t name[32], text[16];
        _snwprintf(name, 31, L"set2450-%u.dll", i);
        res_begin(copy_of_base(name));
        for (j = 0; SETS[i][j] != END; j++) {
            res_data(MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(1), SETS[i][j], 16 + j);
            _snwprintf(text, 15, L"0x%X", SETS[i][j]);
            res_strings(1, SETS[i][j], text, NULL);
        }
        res_end();
    }
}

static const char *set_text(unsigned index) {
    char *out = slot();
    unsigned j;
    out[0] = 0;
    for (j = 0; SETS[index][j] != END; j++) sprintf(out + strlen(out), "%s0x%X", j ? " " : "", SETS[index][j]);
    return out;
}

static const char *string_lang(HMODULE h) {
    wchar_t buffer[32];
    char *out = slot();
    DWORD error;
    int length, i;
    SetLastError(UNTOUCHED);
    length = LoadStringW(h, 1, buffer, 32);
    error = GetLastError();
    if (!length) return label("err %lu", error);
    for (i = 0; i <= length && i < 31; i++) out[i] = (char)buffer[i];
    return out;
}

static void order(const char *state, int datafiles) {
    unsigned i, j, k;
    for (k = 0; k < (datafiles ? 2u : 1u); k++) {
        for (i = 0; i < COUNT(SETS); i++) {
            HMODULE h = load(set_file(i), &WAYS[k]);
            if (!h) continue;
            printf("order %s %s of %s:", state, WAYS[k].name, set_text(i));
            for (j = 0; j < COUNT(FIND_LANGS); j++) {
                printf(" %s %s;", FIND_LANGS[j] < 0 ? "plain" : label("ex 0x%X", FIND_LANGS[j]), find(h, MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(1), FIND_LANGS[j], 0));
            }
            printf(" string %s\n", string_lang(h));
            FreeLibrary(h);
        }
    }
}

static LCID first_locale;

// The thread's languages as they were, then state `which`.
static const char *thread_state(int which) {
    static const char *const NAMES[] = {
        "default", "SetThreadLocale 0x415", "SetThreadUILanguage 0x415", "thread preferred pl-PL", "thread preferred de-DE pl-PL", "thread preferred en-GB",
        "thread preferred pl", "process preferred pl-PL",
    };
    ULONG count = 0;
    DWORD result = 1, error;
    SetThreadPreferredUILanguages(MUI_LANGUAGE_NAME, NULL, &count);
    SetThreadLocale(first_locale);
    SetLastError(UNTOUCHED);
    switch (which) {
    case 1: result = SetThreadLocale(0x415); break;
    case 2: result = SetThreadUILanguage(0x415); break;
    case 3: result = SetThreadPreferredUILanguages(MUI_LANGUAGE_NAME, L"pl-PL\0", &count); break;
    case 4: result = SetThreadPreferredUILanguages(MUI_LANGUAGE_NAME, L"de-DE\0pl-PL\0", &count); break;
    case 5: result = SetThreadPreferredUILanguages(MUI_LANGUAGE_NAME, L"en-GB\0", &count); break;
    case 6: result = SetThreadPreferredUILanguages(MUI_LANGUAGE_NAME, L"pl\0", &count); break;
    case 7: result = SetProcessPreferredUILanguages(MUI_LANGUAGE_NAME, L"pl-PL\0", &count); break;
    }
    error = GetLastError();
    printf("state %s: set 0x%lX count %lu err %lu; thread UI 0x%X; thread locale 0x%lX; user UI 0x%X; system UI 0x%X; user language 0x%X; system language 0x%X\n", NAMES[which], result, count, error,
           GetThreadUILanguage(), GetThreadLocale(), GetUserDefaultUILanguage(), GetSystemDefaultUILanguage(), GetUserDefaultLangID(), GetSystemDefaultLangID());
    return NAMES[which];
}

// ── A file with a `.mui` satellite ───────────────────────────────────

static const wchar_t *const MUI_TYPES[] = {MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(300), MAKEINTRESOURCEW(301), L"PICT", L"MUI"};

static const char *where(HMODULE h, const wchar_t *type, const wchar_t *name, int lang) {
    HRSRC found;
    const void *data;
    DWORD error, size;
    SetLastError(UNTOUCHED);
    found = lang < 0 ? FindResourceW(h, name, type) : FindResourceExW(h, type, name, (WORD)lang);
    error = GetLastError();
    if (!found) return label("err %lu", error);
    size = SizeofResource(h, found);
    data = LockResource(LoadResource(h, found));
    return label("found size %lu inside %d err %lu", size, data ? inside(h, data) : -1, error);
}

static void mui_file(const char *what, const wchar_t *file, const Way *way, int full) {
    HMODULE h;
    const char *w;
    unsigned i, j;
    static const int LANGS[] = {-1, 0, 0x409, 0x415, 0x407, 0x400, 0x419};
    if (!exists(file)) {
        printf("mui %s: not built\n", what);
        return;
    }
    h = load(file, way);
    if (!h) return;
    w = _strdup(label("mui %s %s", what, way->name));  // (`label`'s texts are a few at a time.)
    printf("%s string: 1 %s; 3 %s; 65 %s; 100 %s; pointer 1 %s\n", w, string_w(h, 1, 64), string_w(h, 3, 64), string_w(h, 65, 64), string_w(h, 100, 64), string_pointer(h, 1));
    printf("%s string A: 1 %s; 100 %s\n", w, string_a(h, 1, 64), string_a(h, 100, 64));
    for (i = 0; i < COUNT(LANGS); i++) {
        const char *ask = LANGS[i] < 0 ? "plain" : label("ex 0x%X", LANGS[i]);
        printf("%s find %s: #6 #1 %s; #10 #5 %s; #300 #6 %s; #301 #7 %s; \"PICT\" #8 %s; \"MUI\" #1 %s; #6 #9 %s\n", w, ask, where(h, MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(1), LANGS[i]),
               where(h, MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(5), LANGS[i]), where(h, MAKEINTRESOURCEW(300), MAKEINTRESOURCEW(6), LANGS[i]), where(h, MAKEINTRESOURCEW(301), MAKEINTRESOURCEW(7), LANGS[i]),
               where(h, L"PICT", MAKEINTRESOURCEW(8), LANGS[i]), where(h, L"MUI", MAKEINTRESOURCEW(1), LANGS[i]), where(h, MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(9), LANGS[i]));
    }
    ENUM(label("%s types W", w), EnumResourceTypesW(h, types_w, COOKIE));
    ENUM(label("%s types A", w), EnumResourceTypesA(h, types_a, COOKIE));
    for (i = 0; i < COUNT(MUI_TYPES); i++) {
        ENUM(label("%s names W of %s", w, show_w(MUI_TYPES[i])), EnumResourceNamesW(h, MUI_TYPES[i], names_w, COOKIE));
    }
    ENUM(label("%s langs W of #6 #1", w), EnumResourceLanguagesW(h, MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(1), langs_w, COOKIE));
    ENUM(label("%s langs W of #10 #5", w), EnumResourceLanguagesW(h, MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(5), langs_w, COOKIE));
    ENUM(label("%s langs W of \"MUI\" #1", w), EnumResourceLanguagesW(h, L"MUI", MAKEINTRESOURCEW(1), langs_w, COOKIE));
    if (full) {
        for (i = 0; i < COUNT(ENUM_FLAGS); i++) {
            for (j = 0; j < 4; j++) {
                ENUM(label("%s types ExW flags 0x%lX lang 0x%X", w, ENUM_FLAGS[i], ENUM_LANGS[j]), EnumResourceTypesExW(h, types_w, COOKIE, ENUM_FLAGS[i], ENUM_LANGS[j]));
            }
        }
        for (i = 0; i < 4; i++) {
            for (j = 0; j < 4; j++) {
                ENUM(label("%s names ExW of #6 flags 0x%lX lang 0x%X", w, ENUM_FLAGS[i], ENUM_LANGS[j]), EnumResourceNamesExW(h, MAKEINTRESOURCEW(6), names_w, COOKIE, ENUM_FLAGS[i], ENUM_LANGS[j]));
                ENUM(label("%s names ExW of #10 flags 0x%lX lang 0x%X", w, ENUM_FLAGS[i], ENUM_LANGS[j]), EnumResourceNamesExW(h, MAKEINTRESOURCEW(10), names_w, COOKIE, ENUM_FLAGS[i], ENUM_LANGS[j]));
                ENUM(label("%s langs ExW of #6 #1 flags 0x%lX lang 0x%X", w, ENUM_FLAGS[i], ENUM_LANGS[j]),
                     EnumResourceLanguagesExW(h, MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(1), langs_w, COOKIE, ENUM_FLAGS[i], ENUM_LANGS[j]));
                ENUM(label("%s langs ExW of #10 #5 flags 0x%lX lang 0x%X", w, ENUM_FLAGS[i], ENUM_LANGS[j]),
                     EnumResourceLanguagesExW(h, MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(5), langs_w, COOKIE, ENUM_FLAGS[i], ENUM_LANGS[j]));
            }
        }
        stop_at = 1; stop_error = 0;
        ENUM(label("%s types W stopped at 1 only", w), EnumResourceTypesW(h, types_w, COOKIE));
        printf("%s message 0x100: lang 0x0 %s\n", w, message(h, 0x100, 0));
    }
    FreeLibrary(h);
}

// What UpdateResource says of a file that has a satellite, and of one.
static void mui_update(const char *what, const wchar_t *file) {
    const wchar_t *copy = path(work, L"update-%S.bin", what);
    HANDLE handle;
    DWORD begin_error, put = 0, put_error = 0, end = 0, end_error = 0;
    if (!exists(file) || !CopyFileW(file, copy, FALSE)) {
        printf("mui update of %s: not built\n", what);
        return;
    }
    SetLastError(UNTOUCHED);
    handle = BeginUpdateResourceW(copy, FALSE);
    begin_error = GetLastError();
    if (handle) {
        SetLastError(UNTOUCHED);
        put = UpdateResourceW(handle, MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(44), 0x409, "probe", 5);
        put_error = GetLastError();
        SetLastError(UNTOUCHED);
        end = EndUpdateResourceW(handle, FALSE);
        end_error = GetLastError();
    }
    printf("mui update of %s: begin %d err %lu; update %lu err %lu; end %lu err %lu\n", what, handle != NULL, begin_error, put, put_error, end, end_error);
}

// The start of the probe's own file's "MUI" resource: its size and its
// first eight DWORDs.
static void mui_header(const char *what, const wchar_t *file) {
    HMODULE h = LoadLibraryExW(file, NULL, 0x2);
    HRSRC found = h ? FindResourceW(h, MAKEINTRESOURCEW(1), L"MUI") : NULL;
    const DWORD *data = found ? (const DWORD *)LockResource(LoadResource(h, found)) : NULL;
    if (data && SizeofResource(h, found) >= 32 && inside(h, data)) {
        printf("mui resource of %s: size %lu: 0x%08lX 0x%lX 0x%lX 0x%lX 0x%lX 0x%lX 0x%lX 0x%lX\n", what, SizeofResource(h, found), data[0], data[1], data[2], data[3], data[4], data[5], data[6], data[7]);
    } else {
        printf("mui resource of %s: none\n", what);
    }
    if (h) FreeLibrary(h);
}

static void mui(void) {
    const wchar_t *main_file = keep(path(here, L"mui2450-%s.dll", ARCH));
    const wchar_t *german = keep(path(here, L"muib2450-%s.dll", ARCH));
    const wchar_t *plain = keep(path(here, L"nomui2450-%s.dll", ARCH));
    const wchar_t *alone = keep(path(here, L"alone2450\\mui2450-%s.dll", ARCH));
    const wchar_t *satellite = keep(path(here, L"en-US\\mui2450-%s.dll.mui", ARCH));
    static const int STATES[] = {0, 3, 4, 5, 6, 2, 1};
    unsigned i, k;
    if (!exists(main_file)) {
        printf("mui: not built\n");
        return;
    }
    printf("mui files: en-US %d pl-PL %d de-DE of the second %d en-US of the one with no MUI resource %d alone %d\n", exists(satellite), exists(path(here, L"pl-PL\\mui2450-%s.dll.mui", ARCH)),
           exists(path(here, L"de-DE\\muib2450-%s.dll.mui", ARCH)), exists(path(here, L"en-US\\nomui2450-%s.dll.mui", ARCH)), exists(alone));
    printf("mui main "); dump_file(main_file);
    printf("mui satellite "); dump_file(satellite);
    mui_header("main", main_file);
    mui_header("satellite", satellite);
    mui_header("pl-PL satellite", path(here, L"pl-PL\\mui2450-%s.dll.mui", ARCH));
    thread_state(0);
    for (k = 0; k < COUNT(WAYS); k++) mui_file("main", main_file, &WAYS[k], k < 2);
    for (k = 0; k < 3; k++) mui_file("satellite itself", satellite, &WAYS[k], 0);
    for (k = 0; k < 2; k++) mui_file("german only", german, &WAYS[k], 0);
    for (k = 0; k < 2; k++) mui_file("no MUI resource", plain, &WAYS[k], 0);
    for (k = 0; k < 2; k++) mui_file("alone", alone, &WAYS[k], 0);
    // The thread's languages and the satellite that answers.
    for (i = 0; i < COUNT(STATES); i++) {
        const char *state = thread_state(STATES[i]);
        for (k = 0; k < 2; k++) {
            HMODULE h = load(main_file, &WAYS[k]), second = load(german, &WAYS[k]);
            if (h) {
                printf("mui in %s, main %s: string 1 %s; find #6 #1 plain %s; ex 0x409 %s; ex 0x415 %s; ex 0x407 %s; ex 0x0 %s; ex 0x400 %s\n", state, WAYS[k].name, string_w(h, 1, 64),
                       where(h, MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(1), -1), where(h, MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(1), 0x409), where(h, MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(1), 0x415),
                       where(h, MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(1), 0x407), where(h, MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(1), 0), where(h, MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(1), 0x400));
                ENUM(label("mui in %s, main %s langs W of #6 #1", state, WAYS[k].name), EnumResourceLanguagesW(h, MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(1), langs_w, COOKIE));
                ENUM(label("mui in %s, main %s langs ExW of #6 #1 flags 0x2 lang 0x415", state, WAYS[k].name),
                     EnumResourceLanguagesExW(h, MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(1), langs_w, COOKIE, 2, 0x415));
                FreeLibrary(h);
            }
            if (second) {
                printf("mui in %s, german only %s: string 1 %s; find #6 #1 plain %s; ex 0x407 %s\n", state, WAYS[k].name, string_w(second, 1, 64), where(second, MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(1), -1),
                       where(second, MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(1), 0x407));
                FreeLibrary(second);
            }
        }
    }
    thread_state(0);
    mui_update("main", main_file);
    mui_update("satellite", satellite);
}

// ── A view's 64-bit offset (#2452) ───────────────────────────────────

typedef PVOID (WINAPI *Map3)(HANDLE, HANDLE, PVOID, ULONG64, SIZE_T, ULONG, ULONG, void *, ULONG);
typedef PVOID (WINAPI *Numa2)(HANDLE, HANDLE, ULONG64, PVOID, SIZE_T, ULONG, ULONG, ULONG);

static void views(void) {
    HMODULE base = GetModuleHandleW(L"kernelbase.dll");
    Map3 map3 = (Map3)GetProcAddress(base, "MapViewOfFile3");
    Numa2 numa2 = (Numa2)GetProcAddress(base, "MapViewOfFileNuma2");
    HANDLE me = GetCurrentProcess();
    HANDLE little =CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 0x23000, NULL);
    HANDLE big;
    static const ULONG64 SMALL[] = {0x10000, 0x30000, 0x100000000ull, 0x100010000ull, 0x8000000000000000ull, 0xFFFFFFFF00000000ull};
    static const ULONG64 BIG[] = {0, 0x10000, 0x100000000ull, 0x100010000ull, 0x100020000ull, 0x200000000ull, 0x8000000000000000ull};
    unsigned i;
    printf("views: MapViewOfFile3 %d MapViewOfFileNuma2 %d pointer bytes %u\n", map3 != NULL, numa2 != NULL, (unsigned)sizeof(void *));
    if (!map3 || !numa2 || !little) return;
    for (i = 0; i < COUNT(SMALL); i++) {
        void *a, *b;
        DWORD first, second;
        SetLastError(UNTOUCHED);
        a = map3(little, me,NULL, SMALL[i], 0x1000, 0, PAGE_READWRITE, NULL, 0);
        first = GetLastError();
        SetLastError(UNTOUCHED);
        b = numa2(little, me,SMALL[i], NULL, 0x1000, 0, PAGE_READWRITE, 0xFFFFFFFF);
        second = GetLastError();
        printf("small section offset 0x%I64X: map3 %d err %lu; numa2 %d err %lu\n", SMALL[i], a != NULL, first, b != NULL, second);
        if (a) UnmapViewOfFile(a);
        if (b) UnmapViewOfFile(b);
    }
    // 4 GiB and 0x20000 bytes, reserved: no page of it committed.
    SetLastError(UNTOUCHED);
    big = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE | SEC_RESERVE, 1, 0x20000, NULL);
    printf("big section: created %d err %lu\n", big != NULL, GetLastError());
    if (!big) return;
    {
        // A page committed and marked at 4 GiB + 0x10000, through a view there.
        char *view = (char *)map3(big, me, NULL, 0x100010000ull, 0x1000, 0, PAGE_READWRITE, NULL, 0);
        int committed = view && VirtualAlloc(view, 0x1000, MEM_COMMIT, PAGE_READWRITE) != NULL;
        if (committed) strcpy(view, "marked");
        printf("big section marked at 0x100010000: view %d committed %d\n", view != NULL, committed);
        if (view) UnmapViewOfFile(view);
    }
    for (i = 0; i < COUNT(BIG); i++) {
        MEMORY_BASIC_INFORMATION info;
        char *a, *b;
        DWORD first, second, state = 0;
        SIZE_T region = 0;
        int marked = 0, marked_b = 0;
        SetLastError(UNTOUCHED);
        a = (char *)map3(big, me, NULL, BIG[i], 0x1000, 0, PAGE_READWRITE, NULL, 0);
        first = GetLastError();
        SetLastError(UNTOUCHED);
        b = (char *)numa2(big, me, BIG[i], NULL, 0x1000, 0, PAGE_READWRITE, 0xFFFFFFFF);
        second = GetLastError();
        if (a && VirtualQuery(a, &info, sizeof info)) {
            state = info.State;
            region = info.RegionSize;
            marked = state == MEM_COMMIT && strcmp(a, "marked") == 0;
        }
        if (b && VirtualQuery(b, &info, sizeof info)) marked_b = info.State == MEM_COMMIT && strcmp(b, "marked") == 0;
        printf("big section offset 0x%I64X: map3 %d err %lu; state 0x%lX size 0x%IX marked %d; numa2 %d err %lu marked %d\n", BIG[i], a != NULL, first, state, region, marked, b != NULL, second, marked_b);
        if (a) UnmapViewOfFile(a);
        if (b) UnmapViewOfFile(b);
    }
}

int main(void) {
    wchar_t *slash;
    const wchar_t *rich_file, *swapped;
    static const int STATES[] = {0, 1, 2, 3, 4, 5, 6, 7};
    unsigned i, k;
    setvbuf(stdout, NULL, _IONBF, 0);
    GetModuleFileNameW(NULL, here, MAX_PATH);
    slash = wcsrchr(here, L'\\');
    if (slash) *slash = 0;
    _snwprintf(work, MAX_PATH - 1, L"%s\\work2450-%s", here, ARCH);
    CreateDirectoryW(work, NULL);
    first_locale = GetThreadLocale();
    printf("resenum2450 %S: Windows build %lu\n", ARCH, (DWORD)(*(DWORD *)(0x7FFE0260)));

    // The base DLL: no resources at all.
    {
        const Way *way;
        for (k = 0; k < 2; k++) {
            HMODULE h;
            way = &WAYS[k];
            h = load(path(here, L"base2450-%s.dll", ARCH), way);
            if (!h) continue;
            ENUM(label("none %s types W", way->name), EnumResourceTypesW(h, types_w, COOKIE));
            ENUM(label("none %s types ExW flags 0x0 lang 0x0", way->name), EnumResourceTypesExW(h, types_w, COOKIE, 0, 0));
            ENUM(label("none %s names W of #10", way->name), EnumResourceNamesW(h, MAKEINTRESOURCEW(10), names_w, COOKIE));
            ENUM(label("none %s langs W of #10 #1", way->name), EnumResourceLanguagesW(h, MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(1), langs_w, COOKIE));
            printf("none %s: find %s; ex 0x409 %s; string %s; string pointer %s\n", way->name, find(h, MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(1), -1, 0), find(h, MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(1), 0x409, 0),
                   string_w(h, 1, 64), string_pointer(h, 1));
            FreeLibrary(h);
        }
    }
    {
        // No module of the handle.
        HMODULE h = (HMODULE)(ULONG_PTR)0x12340000;
        ENUM("no module types W", EnumResourceTypesW(h, types_w, COOKIE));
        ENUM("no module names W of #10", EnumResourceNamesW(h, MAKEINTRESOURCEW(10), names_w, COOKIE));
        ENUM("no module langs W of #10 #1", EnumResourceLanguagesW(h, MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(1), langs_w, COOKIE));
        printf("no module: find %s; ex 0x409 %s; string %s\n", find(h, MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(1), -1, 0), find(h, MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(1), 0x409, 0), string_w(h, 1, 64));
    }

    rich_file = keep(make_rich());
    printf("rich "); dump_file(rich_file);
    thread_state(0);
    for (k = 0; k < COUNT(WAYS); k++) rich(rich_file, &WAYS[k]);

    // The directory's entries the other way round.
    swapped = keep(make_swapped(rich_file));
    if (swapped) {
        printf("swapped "); dump_file(swapped);
        for (k = 0; k < 3; k++) {
            HMODULE h = load(swapped, &WAYS[k]);
            const char *w = WAYS[k].name;
            if (!h) continue;
            ENUM(label("swapped %s types W", w), EnumResourceTypesW(h, types_w, COOKIE));
            ENUM(label("swapped %s names W of #10", w), EnumResourceNamesW(h, MAKEINTRESOURCEW(10), names_w, COOKIE));
            ENUM(label("swapped %s names W of #6", w), EnumResourceNamesW(h, MAKEINTRESOURCEW(6), names_w, COOKIE));
            printf("swapped %s find: #10 #1 %s; #10 #2 %s; #6 #1 %s; #6 #5 %s; #11 #1 %s; #77 #1 %s; #300 #7 %s; \"ZEBRA\" #1 %s; #10 \"BETA\" %s\n", w, find(h, MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(1), -1, 0),
                   find(h, MAKEINTRESOURCEW(10), MAKEINTRESOURCEW(2), -1, 0), where(h, MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(1), -1), where(h, MAKEINTRESOURCEW(6), MAKEINTRESOURCEW(5), -1),
                   where(h, MAKEINTRESOURCEW(11), MAKEINTRESOURCEW(1), -1), find(h, MAKEINTRESOURCEW(77), MAKEINTRESOURCEW(1), -1, 0), find(h, MAKEINTRESOURCEW(300), MAKEINTRESOURCEW(7), -1, 0),
                   find(h, L"ZEBRA", MAKEINTRESOURCEW(1), -1, 0), find(h, MAKEINTRESOURCEW(10), L"BETA", -1, 0));
            FreeLibrary(h);
        }
    }

    // Which language of several is found, in each state of the thread.
    make_sets();
    for (i = 0; i < COUNT(STATES); i++) {
        if (STATES[i] == 7) continue;
        order(thread_state(STATES[i]), STATES[i] == 0 || STATES[i] == 3);
    }
    thread_state(0);

    mui();
    views();

    // The process's languages last: they stay.
    order(thread_state(7), 0);
    {
        HMODULE h = LoadLibraryW(path(here, L"mui2450-%s.dll", ARCH));
        if (h) {
            printf("mui in process preferred pl-PL, main module: string 1 %s\n", string_w(h, 1, 64));
            FreeLibrary(h);
        }
    }
    printf("failures %d\n", failures);
    return 0;
}
