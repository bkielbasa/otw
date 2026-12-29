/* ea2694.c: NtQueryEaFile and NtSetEaFile (#2694: Rufus asks for both
 * before it starts) on a file of each file system, and RegGetValueA
 * beside RegGetValueW (Rufus' next, #1984).
 *
 *   ea2694 X FS   drive X:, a volume of file system FS the run may change
 *   ea2694 reg    under HKEY_CURRENT_USER\Software\otw2694
 *
 * EA lines: case, status, the I/O status block (0x11111111/0x2222 where
 * not written), whether the buffer changed. Registry lines: case, result,
 * type, size, data.
 *
 * cl /nologo /W3 /MT ea2694.c advapi32.lib
 */
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <stdio.h>
#include <string.h>

#pragma comment(lib, "advapi32.lib")

typedef struct { union { LONG status; void *pointer; } u; ULONG_PTR information; } iosb_t;
typedef LONG (WINAPI *query_ea)(HANDLE, iosb_t *, void *, ULONG, BOOLEAN, void *, ULONG, ULONG *, BOOLEAN);
typedef LONG (WINAPI *set_ea)(HANDLE, iosb_t *, void *, ULONG);
typedef LONG (WINAPI *query_info)(HANDLE, iosb_t *, void *, ULONG, int);

static query_ea NtQueryEa;
static set_ea NtSetEa;
static query_info NtQueryInfo;
static const char *fs;

/* FILE_FULL_EA_INFORMATION of NAME=value: next 0, flags 0, the name's
 * length, the value's, the name with its end, the value. */
static __declspec(align(8)) BYTE one[32] = {0, 0, 0, 0, 0, 4, 5, 0, 'N', 'A', 'M', 'E', 0, 'v', 'a', 'l', 'u', 'e'};
/* FILE_GET_EA_INFORMATION of NAME. */
static __declspec(align(8)) BYTE list[16] = {0, 0, 0, 0, 4, 'N', 'A', 'M', 'E', 0};

static void show(const char *name, LONG status, iosb_t *io, BYTE *buffer, int size)
{
    int i, changed = 0;
    for (i = 0; buffer && i < size; i++)
        changed |= buffer[i] != 0xCC;
    printf("%s-%s status=0x%08lx io=0x%08lx/0x%lx buffer=%s", fs, name, status, io->u.status, (unsigned long)io->information, changed ? "written" : "as-it-was");
    if (changed) {
        printf(" ");
        for (i = 0; i < 20; i++)
            printf("%02x", buffer[i]);
    }
    printf("\n");
    fflush(stdout);
}

static void query(const char *name, HANDLE file, ULONG size, void *names, ULONG names_size)
{
    __declspec(align(8)) BYTE buffer[256];
    iosb_t io;
    LONG status;
    memset(buffer, 0xCC, sizeof(buffer));
    memset(&io, 0, sizeof(io));
    io.u.status = 0x11111111;
    io.information = 0x2222;
    status = NtQueryEa(file, &io, size ? buffer : NULL, size, FALSE, names, names_size, NULL, TRUE);
    show(name, status, &io, buffer, 256);
}

static void put(const char *name, HANDLE file, void *data, ULONG size)
{
    iosb_t io;
    LONG status;
    memset(&io, 0, sizeof(io));
    io.u.status = 0x11111111;
    io.information = 0x2222;
    status = NtSetEa(file, &io, data, size);
    show(name, status, &io, NULL, 0);
}

static void ea_size(const char *name, HANDLE file)
{
    iosb_t io = {0};
    ULONG size = 0xCCCCCCCC;
    LONG status = NtQueryInfo(file, &io, &size, 4, 7);
    printf("%s-%s status=0x%08lx size=%lu\n", fs, name, status, size);
}

static int eas(const char *drive)
{
    char path[64], folder[64];
    HANDLE file, dir, narrow, event = CreateEventA(NULL, TRUE, FALSE, NULL);
    BYTE bad[32];
    sprintf_s(path, 64, "%s:\\ea2694.txt", drive);
    sprintf_s(folder, 64, "%s:\\ea2694.dir", drive);
    CreateDirectoryA(folder, NULL);
    file = CreateFileA(path, GENERIC_READ | GENERIC_WRITE, 7, NULL, CREATE_ALWAYS, 0, NULL);
    dir = CreateFileA(folder, GENERIC_READ | GENERIC_WRITE, 7, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
    narrow = CreateFileA(path, FILE_READ_ATTRIBUTES, 7, NULL, OPEN_EXISTING, 0, NULL);
    if (file == INVALID_HANDLE_VALUE || dir == INVALID_HANDLE_VALUE || narrow == INVALID_HANDLE_VALUE)
        return printf("%s: no file %lu\n", fs, GetLastError());
    query("query-none", file, 256, NULL, 0);
    query("query-none-named", file, 256, list, 10);
    query("query-none-small", file, 4, NULL, 0);
    query("query-none-nothing", file, 0, NULL, 0);
    query("query-folder", dir, 256, NULL, 0);
    query("query-no-right", narrow, 256, NULL, 0);
    query("query-bad-handle", (HANDLE)(ULONG_PTR)0x12344, 256, NULL, 0);
    query("query-null-handle", NULL, 256, NULL, 0);
    query("query-event", event, 256, NULL, 0);
    ea_size("size-none", file);
    put("set-nothing", file, one, 0);
    put("set-short", file, one, 3);
    memcpy(bad, one, 32);
    bad[5] = 200;
    put("set-bad-length", file, bad, 18);
    put("set-no-right", narrow, one, 18);
    put("set-bad-handle", (HANDLE)(ULONG_PTR)0x12344, one, 18);
    put("set-event", event, one, 18);
    put("set-one", file, one, 18);
    put("set-folder", dir, one, 18);
    query("query-one", file, 256, NULL, 0);
    ea_size("size-one", file);
    CloseHandle(narrow);
    CloseHandle(dir);
    CloseHandle(file);
    DeleteFileA(path);
    RemoveDirectoryA(folder);
    return 0;
}

static void reg(const char *name, HKEY key, const char *sub, const char *value, DWORD flags, DWORD room, int with_data)
{
    int wide;
    for (wide = 0; wide < 2; wide++) {
        BYTE data[128];
        DWORD type = 0xAA, size = room, i;
        LONG ret;
        memset(data, 0xCC, sizeof(data));
        if (wide) {
            WCHAR subw[64], valuew[64];
            MultiByteToWideChar(1252, 0, sub ? sub : "", -1, subw, 64);
            MultiByteToWideChar(1252, 0, value ? value : "", -1, valuew, 64);
            ret = RegGetValueW(key, sub ? subw : NULL, value ? valuew : NULL, flags, &type, with_data ? data : NULL, &size);
        } else {
            ret = RegGetValueA(key, sub, value, flags, &type, with_data ? data : NULL, &size);
        }
        printf("reg%c-%s ret=%ld type=0x%lx size=%lu data=", wide ? 'W' : 'A', name, ret, type, size);
        for (i = 0; i < 40; i++)
            printf("%02x", data[i]);
        printf("\n");
    }
}

static int registry(void)
{
    static const char at[] = "Software\\otw2694";
    HKEY key;
    DWORD number = 0x01020304, type;
    if (RegCreateKeyExA(HKEY_CURRENT_USER, at, 0, NULL, 0, KEY_ALL_ACCESS, NULL, &key, NULL))
        return printf("no key\n");
    RegSetValueExA(key, NULL, 0, REG_SZ, (const BYTE *)"dflt", 5);
    RegSetValueExA(key, "s", 0, REG_SZ, (const BYTE *)"hello", 6);
    RegSetValueExW(key, L"o", 0, REG_SZ, (const BYTE *)L"\xe4\x416", 6);
    RegSetValueExW(key, L"u", 0, REG_SZ, (const BYTE *)L"abc", 6);
    RegSetValueExA(key, "e", 0, REG_EXPAND_SZ, (const BYTE *)"%OTW2694%\\x", 12);
    RegSetValueExA(key, "m", 0, REG_MULTI_SZ, (const BYTE *)"a\0bc\0", 6);
    RegSetValueExA(key, "d", 0, REG_DWORD, (const BYTE *)&number, 4);
    RegSetValueExA(key, "b", 0, REG_BINARY, (const BYTE *)&number, 3);
    SetEnvironmentVariableA("OTW2694", "expanded");
    reg("string", HKEY_CURRENT_USER, at, "s", RRF_RT_ANY, 128, 1);
    reg("string-key", key, NULL, "s", RRF_RT_REG_SZ, 128, 1);
    reg("default", key, NULL, NULL, RRF_RT_ANY, 128, 1);
    reg("other-letters", key, NULL, "o", RRF_RT_ANY, 128, 1);
    reg("unended", key, NULL, "u", RRF_RT_ANY, 128, 1);
    reg("size-only", key, NULL, "s", RRF_RT_ANY, 0, 0);
    reg("size-only-expand", key, NULL, "e", RRF_RT_ANY, 0, 0);
    reg("small", key, NULL, "s", RRF_RT_ANY, 3, 1);
    reg("small-zero", key, NULL, "s", RRF_RT_ANY | RRF_ZEROONFAILURE, 3, 1);
    reg("expand", key, NULL, "e", RRF_RT_ANY, 128, 1);
    reg("expand-as-sz", key, NULL, "e", RRF_RT_REG_SZ, 128, 1);
    reg("expand-as-expand", key, NULL, "e", RRF_RT_REG_EXPAND_SZ, 128, 1);
    reg("expand-as-expand-noexpand", key, NULL, "e", RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND, 128, 1);
    reg("noexpand", key, NULL, "e", RRF_RT_ANY | RRF_NOEXPAND, 128, 1);
    reg("multi", key, NULL, "m", RRF_RT_ANY, 128, 1);
    reg("dword", key, NULL, "d", RRF_RT_REG_DWORD, 128, 1);
    reg("dword-small", key, NULL, "d", RRF_RT_REG_DWORD, 2, 1);
    reg("dword-as-sz", key, NULL, "d", RRF_RT_REG_SZ, 128, 1);
    reg("dword-as-sz-zero", key, NULL, "d", RRF_RT_REG_SZ | RRF_ZEROONFAILURE, 128, 1);
    reg("binary", key, NULL, "b", RRF_RT_ANY, 128, 1);
    reg("binary-as-dword", key, NULL, "b", RRF_RT_DWORD, 128, 1);
    reg("no-type", key, NULL, "s", 0, 128, 1);
    reg("missing-value", key, NULL, "nosuch", RRF_RT_ANY, 128, 1);
    reg("missing-key", key, "nosuch", "s", RRF_RT_ANY, 128, 1);
    type = 0xAA;
    printf("regA-data-without-size ret=%ld type=0x%lx\n", RegGetValueA(key, NULL, "s", RRF_RT_ANY, &type, &number, NULL), type);
    printf("regA-nothing ret=%ld\n", RegGetValueA(key, NULL, "s", RRF_RT_ANY, NULL, NULL, NULL));
    RegCloseKey(key);
    RegDeleteKeyA(HKEY_CURRENT_USER, at);
    return 0;
}

int main(int argc, char **argv)
{
    HMODULE ntdll = GetModuleHandleA("ntdll.dll");
    NtQueryEa = (query_ea)GetProcAddress(ntdll, "NtQueryEaFile");
    NtSetEa = (set_ea)GetProcAddress(ntdll, "NtSetEaFile");
    NtQueryInfo = (query_info)GetProcAddress(ntdll, "NtQueryInformationFile");
    if (argc == 2)
        return registry();
    if (argc < 3)
        return 2;
    fs = argv[2];
    return eas(argv[1]);
}
