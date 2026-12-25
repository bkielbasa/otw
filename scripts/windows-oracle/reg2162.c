/* What Windows answers for the calls GTK's GDK and GLib (GIMP 3) make
 * that OTW lacked (#2162, #2163, #2164, #2165):
 *
 * - kbd: the keyboard layout keys GDK reads (HKCU `Keyboard
 *   Layout\Substitutes`, `Preload`, `Toggle`; HKLM `...\Keyboard
 *   Layouts\KLID` and its values, for the layouts OTW has), the sizes
 *   RegQueryValueExA gives, GetSystemDirectoryA(NULL, 0), the layout
 *   functions; then the shape (no characters but a few) of the tables
 *   each layout DLL's KbdLayerDescriptor returns: its pointer size, the
 *   modifiers, the character tables' widths and lengths, the flags.
 * - vol: FindFirstVolumeW / FindNextVolumeW / FindVolumeClose with
 *   buffers of several sizes, GetVolumePathNamesForVolumeNameW of each
 *   volume and of bad names. Volume names are printed as shapes (the
 *   GUID's digits as x).
 * - conn: RegConnectRegistryW for no machine, the empty name, this
 *   machine's name (printed as NAME) with and without backslashes, each
 *   root key, and a machine that is not there.
 * - save: RegSaveKeyW, RegLoadKeyW and RegUnLoadKeyW without the backup
 *   and restore privileges enabled.
 * - jmp: which of _setjmp3, longjmp, _setjmp, _longjmpex,
 *   __intrinsic_setjmp ucrtbase.dll and vcruntime140.dll export; on x86
 *   the jmp_buf _setjmp3 fills with 0 to 5 arguments, setjmp's buffer in
 *   a plain function and inside __try, longjmp's value, and whether a
 *   __finally runs when longjmp leaves it.
 * - wcrtomb_s in "C" and ".UTF-8".
 *
 * cl /nologo /W3 /MD reg2162.c advapi32.lib user32.lib
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <errno.h>
#include <locale.h>
#include <setjmp.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>

static const char *klids[] = {
    "00000409", "00000809", "00020409", "00000407", "00000807", "0000040C", "0000100C", "0000040A", "00000410",
    "00000406", "00000414", "0000041D", "0000040B", "00000415", "00010415", "00000405", "0000040E", "00000419",
};

static const char *type_name(DWORD t) {
    switch (t) {
    case REG_SZ: return "SZ";
    case REG_EXPAND_SZ: return "EXPAND_SZ";
    case REG_DWORD: return "DWORD";
    case REG_BINARY: return "BINARY";
    case REG_MULTI_SZ: return "MULTI_SZ";
    default: return "OTHER";
    }
}

static void values_of(const char *tag, HKEY key) {
    DWORD i;
    for (i = 0;; i++) {
        char name[256], data[512];
        DWORD nlen = sizeof name, dlen = sizeof data - 1, type = 0;
        LONG s = RegEnumValueA(key, i, name, &nlen, NULL, &type, (BYTE *)data, &dlen);
        if (s != ERROR_SUCCESS) {
            printf("%s end=%ld count=%lu\n", tag, s, i);
            break;
        }
        data[dlen < sizeof data ? dlen : sizeof data - 1] = 0;
        if (type == REG_DWORD)
            printf("%s value \"%s\" %s len=%lu %08lX\n", tag, name, type_name(type), dlen, *(DWORD *)data);
        else
            printf("%s value \"%s\" %s len=%lu \"%s\"\n", tag, name, type_name(type), dlen, data);
    }
}

static void subkeys_of(const char *tag, HKEY key) {
    DWORD i;
    for (i = 0;; i++) {
        char name[256];
        DWORD nlen = sizeof name;
        LONG s = RegEnumKeyExA(key, i, name, &nlen, NULL, NULL, NULL, NULL);
        if (s != ERROR_SUCCESS) {
            printf("%s subkeys end=%ld count=%lu\n", tag, s, i);
            break;
        }
        printf("%s subkey \"%s\"\n", tag, name);
    }
}

static void kbd_registry(void) {
    HKEY key;
    LONG s;
    DWORD i, n, type, len;
    char text[64];
    HKL list[32];
    const char *user[] = {"Keyboard Layout", "Keyboard Layout\\Substitutes", "Keyboard Layout\\Preload", "Keyboard Layout\\Toggle"};
    for (i = 0; i < 4; i++) {
        char tag[64];
        s = RegOpenKeyExA(HKEY_CURRENT_USER, user[i], 0, KEY_QUERY_VALUE | KEY_ENUMERATE_SUB_KEYS, &key);
        sprintf(tag, "kbd-hkcu \"%s\"", user[i]);
        printf("%s open=%ld\n", tag, s);
        if (s == ERROR_SUCCESS) {
            values_of(tag, key);
            subkeys_of(tag, key);
            RegCloseKey(key);
        }
    }
    s = RegOpenKeyExA(HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Control\\Keyboard Layouts", 0, KEY_READ, &key);
    n = 0;
    if (s == ERROR_SUCCESS) {
        RegQueryInfoKeyA(key, NULL, NULL, NULL, &n, NULL, NULL, NULL, NULL, NULL, NULL, NULL);
        RegCloseKey(key);
    }
    printf("kbd-hklm layouts open=%ld subkeys=%lu\n", s, n);
    for (i = 0; i < sizeof klids / sizeof klids[0]; i++) {
        char path[128], tag[64];
        sprintf(path, "SYSTEM\\CurrentControlSet\\Control\\Keyboard Layouts\\%s", klids[i]);
        s = RegOpenKeyExA(HKEY_LOCAL_MACHINE, path, 0, KEY_QUERY_VALUE, &key);
        sprintf(tag, "kbd-hklm %s", klids[i]);
        printf("%s open=%ld\n", tag, s);
        if (s != ERROR_SUCCESS)
            continue;
        values_of(tag, key);
        type = 0;
        len = 0;
        s = RegQueryValueExA(key, "Layout File", 0, &type, NULL, &len);
        printf("%s query-size \"Layout File\" ret=%ld type=%s len=%lu\n", tag, s, type_name(type), len);
        RegCloseKey(key);
    }
    /* A lowercase KLID, as GDK would not send but others do. */
    s = RegOpenKeyExA(HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Control\\Keyboard Layouts\\0000040c", 0, KEY_QUERY_VALUE, &key);
    printf("kbd-hklm lowercase-klid open=%ld\n", s);
    if (s == ERROR_SUCCESS)
        RegCloseKey(key);
    printf("kbd sysdir-size=%u sysdir-len=%u\n", GetSystemDirectoryA(NULL, 0), GetSystemDirectoryA(text, sizeof text));
    n = GetKeyboardLayoutList(0, NULL);
    printf("kbd list-count=%lu got=%d\n", n, GetKeyboardLayoutList(32, list));
    for (i = 0; i < n && i < 32; i++)
        printf("kbd list %lu %08lX\n", i, (DWORD)(ULONG_PTR)list[i]);
    printf("kbd current=%08lX\n", (DWORD)(ULONG_PTR)GetKeyboardLayout(0));
    memset(text, 'x', sizeof text);
    printf("kbd name ret=%d \"%s\"\n", GetKeyboardLayoutNameA(text), text);
}

/* The tables of a layout DLL as KBD_LONG_POINTERs of `ptr` bytes. */
static ULONG_PTR at(const BYTE *base, int offset, int ptr) {
    return ptr == 8 ? (ULONG_PTR) * (const ULONGLONG *)(base + offset) : *(const DWORD *)(base + offset);
}

static void kbd_tables(const char *klid, int ptr) {
    char path[MAX_PATH], file[64], key_path[128];
    DWORD len = sizeof file, type;
    HKEY key;
    HMODULE lib;
    FARPROC func;
    const BYTE *t, *mods, *tables;
    int i, n;
    sprintf(key_path, "SYSTEM\\CurrentControlSet\\Control\\Keyboard Layouts\\%s", klid);
    if (RegOpenKeyExA(HKEY_LOCAL_MACHINE, key_path, 0, KEY_QUERY_VALUE, &key) != ERROR_SUCCESS)
        return;
    if (RegQueryValueExA(key, "Layout File", 0, &type, (BYTE *)file, &len) != ERROR_SUCCESS) {
        RegCloseKey(key);
        return;
    }
    RegCloseKey(key);
    GetSystemDirectoryA(path, MAX_PATH);
    strcat(path, "\\");
    strcat(path, file);
    lib = LoadLibraryA(path);
    printf("kbdtab %s load=%s gle=%lu\n", klid, lib ? "ok" : "null", lib ? 0 : GetLastError());
    if (!lib)
        return;
    printf("kbdtab %s bare-name-load=%s\n", klid, LoadLibraryA(file) == lib ? "same" : "other");
    func = GetProcAddress(lib, "KbdLayerDescriptor");
    printf("kbdtab %s proc=%s\n", klid, func ? "ok" : "null");
    if (!func)
        return;
    t = (const BYTE *)((ULONG_PTR(WINAPI *)(void))func)();
    /* Each KBD_LONG_POINTER is ptr bytes; the structure's fields are
     * naturally aligned to that. */
    mods = (const BYTE *)at(t, 0, ptr);
    printf("kbdtab %s ptr=%d", klid, ptr);
    if (ptr == 8)
        printf(" first-high=%08lX", *(const DWORD *)(t + 4));
    printf("\n");
    {
        const BYTE *bits = (const BYTE *)at(mods, 0, ptr);
        WORD max = *(const WORD *)(mods + ptr);
        printf("kbdtab %s vktobit", klid);
        for (i = 0; bits[i * 2]; i++)
            printf(" %02X:%X", bits[i * 2], bits[i * 2 + 1]);
        printf("\nkbdtab %s maxmodbits=%u modnumber", klid, max);
        for (i = 0; i <= max; i++)
            printf(" %X", mods[ptr + 2 + i]);
        printf("\n");
    }
    tables = (const BYTE *)at(t, ptr, ptr);
    for (n = 0;; n++) {
        const BYTE *row = tables + n * (ptr == 8 ? 16 : 8);
        const BYTE *e = (const BYTE *)at(row, 0, ptr);
        int levels, size, count = 0, ff = 0, j;
        if (!e)
            break;
        levels = row[ptr];
        size = row[ptr + 1];
        for (; e[count * size]; count++)
            if (e[count * size] == 0xFF)
                ff++;
        printf("kbdtab %s table %d levels=%d size=%d entries=%d ff=%d\n", klid, n, levels, size, count, ff);
        for (j = 0; j < count; j++) {
            const BYTE *entry = e + j * size;
            if (entry[0] == 'A' || entry[0] == 0xDB || entry[0] == '3' || entry[0] == VK_SPACE || entry[0] == VK_DECIMAL || entry[0] == VK_TAB) {
                int l;
                printf("kbdtab %s entry %02X attr=%X", klid, entry[0], entry[1]);
                for (l = 0; l < levels; l++)
                    printf(" %04X", *(const WORD *)(entry + 2 + 2 * l));
                printf(" next=%02X", entry[size]);
                if (entry[size] == 0xFF || entry[size] == entry[0]) {
                    printf(" attr=%X", entry[size + 1]);
                    for (l = 0; l < levels; l++)
                        printf(" %04X", *(const WORD *)(entry + size + 2 + 2 * l));
                }
                printf("\n");
            }
        }
    }
    {
        int base = 7 * ptr;
        const BYTE *dead = (const BYTE *)at(t, 2 * ptr, ptr);
        int deads = 0;
        while (dead && *(const DWORD *)(dead + deads * 8))
            deads++;
        printf("kbdtab %s deadkeys=%d keynames=%s ext=%s dead=%s vsc=%s maxvsc=%u e0=%s e1=%s\n", klid, deads,
               at(t, 3 * ptr, ptr) ? "set" : "null", at(t, 4 * ptr, ptr) ? "set" : "null", at(t, 5 * ptr, ptr) ? "set" : "null",
               at(t, 6 * ptr, ptr) ? "set" : "null", t[base], at(t, base + ptr, ptr) ? "set" : "null", at(t, base + 2 * ptr, ptr) ? "set" : "null");
        base += 3 * ptr;
        printf("kbdtab %s flags=%08lX lgmaxd=%u cblg=%u lig=%s type=%lu subtype=%lu\n", klid, *(const DWORD *)(t + base), t[base + 4],
               t[base + 5], at(t, base + ptr, ptr) ? "set" : "null", *(const DWORD *)(t + base + 2 * ptr),
               *(const DWORD *)(t + base + 2 * ptr + 4));
    }
}

static void kbd(void) {
    BOOL wow64 = FALSE;
    int ptr = (int)sizeof(void *);
    IsWow64Process(GetCurrentProcess(), &wow64);
    if (wow64)
        ptr = 8;
    printf("kbd wow64=%d\n", wow64);
    kbd_registry();
    kbd_tables("00000409", ptr);
    kbd_tables("00000407", ptr);
    kbd_tables("00000405", ptr);
    kbd_tables("00000807", ptr);
    kbd_tables("00000415", ptr);
}

/* A volume name's shape: the GUID's hex digits as x. */
static void shape(const wchar_t *name, char *out) {
    int in = 0;
    for (; *name; name++) {
        wchar_t c = *name;
        if (c == L'{')
            in = 1;
        else if (c == L'}')
            in = 0;
        *out++ = in && iswxdigit(c) ? 'x' : (char)c;
    }
    *out = 0;
}

static void paths(const char *tag, const wchar_t *volume, DWORD room) {
    wchar_t buf[512];
    DWORD len = 77, i;
    BOOL r;
    wmemset(buf, L'#', 512);
    SetLastError(0);
    r = GetVolumePathNamesForVolumeNameW(volume, room ? buf : NULL, room, &len);
    printf("vol-paths %s room=%lu ret=%d gle=%lu len=%lu", tag, room, r, GetLastError(), len);
    if (r) {
        printf(" text=");
        for (i = 0; i < len; i++)
            putchar(buf[i] ? (char)buf[i] : '|');
    } else if (room) {
        /* What a failure left in the buffer, and one past it. */
        printf(" left=");
        for (i = 0; i <= room && i < 8; i++)
            putchar(buf[i] ? (char)buf[i] : '|');
    }
    printf("\n");
}

static void vol(void) {
    wchar_t name[MAX_PATH], c_volume[64];
    char s[MAX_PATH];
    HANDLE h;
    int n = 0, c_at = -1;
    DWORD rooms[] = {50, 49, 48, 1, 0}, i;
    GetVolumeNameForVolumeMountPointW(L"C:\\", c_volume, 64);
    for (i = 0; i < sizeof rooms / sizeof rooms[0]; i++) {
        wmemset(name, L'#', MAX_PATH);
        SetLastError(0);
        h = FindFirstVolumeW(name, rooms[i]);
        if (h == INVALID_HANDLE_VALUE) {
            printf("vol-first room=%lu ret=invalid gle=%lu first=%04X\n", rooms[i], GetLastError(), name[0]);
        } else {
            shape(name, s);
            printf("vol-first room=%lu ret=handle gle=%lu text=%s\n", rooms[i], GetLastError(), s);
            FindVolumeClose(h);
        }
    }
    h = FindFirstVolumeW(name, MAX_PATH);
    if (h == INVALID_HANDLE_VALUE)
        return;
    for (;;) {
        DWORD len = 0;
        char tag[16];
        shape(name, s);
        if (!wcscmp(name, c_volume))
            c_at = n;
        printf("vol-list %d %s\n", n, s);
        sprintf(tag, "list-%d", n);
        paths(tag, name, 512);
        GetVolumePathNamesForVolumeNameW(name, NULL, 0, &len);
        n++;
        SetLastError(0);
        if (!FindNextVolumeW(h, name, MAX_PATH)) {
            printf("vol-next end gle=%lu count=%d\n", GetLastError(), n);
            break;
        }
    }
    {
        /* (MSVC evaluates printf's arguments right to left: each call
         * first, then what it left.) FindVolumeClose of a handle that is
         * not one corrupts the heap (0xC0000374, run 51786696989): not
         * asked. */
        BOOL r;
        DWORD e;
        wchar_t first_name[MAX_PATH];
        SetLastError(0);
        r = FindNextVolumeW(h, name, MAX_PATH);
        e = GetLastError();
        printf("vol-next again ret=%d gle=%lu\n", r, e);
        SetLastError(0);
        r = FindVolumeClose(h);
        e = GetLastError();
        printf("vol-close ret=%d gle=%lu\n", r, e);
        printf("vol-c-listed at=%d\n", c_at);
        /* A small buffer for the next name, then a big one. */
        h = FindFirstVolumeW(first_name, MAX_PATH);
        if (h != INVALID_HANDLE_VALUE) {
            wmemset(name, L'#', MAX_PATH);
            SetLastError(0);
            r = FindNextVolumeW(h, name, 10);
            e = GetLastError();
            printf("vol-next room=10 ret=%d gle=%lu first=%04X\n", r, e, name[0]);
            wmemset(name, L'#', MAX_PATH);
            SetLastError(0);
            r = FindNextVolumeW(h, name, 49);
            e = GetLastError();
            printf("vol-next room=49 ret=%d gle=%lu first=%04X\n", r, e, name[0]);
            SetLastError(0);
            r = FindNextVolumeW(h, name, 50);
            e = GetLastError();
            shape(name, s);
            printf("vol-next room=50 ret=%d gle=%lu text=%s second=%s\n", r, e, s, wcscmp(name, first_name) ? "yes" : "first-again");
            FindVolumeClose(h);
        }
    }
    paths("c-512", c_volume, 512);
    paths("c-5", c_volume, 5);
    paths("c-4", c_volume, 4);
    paths("c-3", c_volume, 3);
    paths("c-1", c_volume, 1);
    paths("c-0", c_volume, 0);
    {
        wchar_t cut[64];
        DWORD len = 77;
        wcscpy(cut, c_volume);
        cut[wcslen(cut) - 1] = 0;
        paths("c-noslash", cut, 512);
        _wcsupr(wcscpy(cut, c_volume));
        paths("c-upper", cut, 512);
        paths("unknown", L"\\\\?\\Volume{00000000-0000-0000-0000-000000000000}\\", 512);
        paths("drive", L"C:\\", 512);
        paths("empty", L"", 512);
        {
            BOOL r;
            SetLastError(0);
            r = GetVolumePathNamesForVolumeNameW(c_volume, cut, 64, NULL);
            printf("vol-paths nolen ret=%d gle=%lu\n", r, GetLastError());
        }
        (void)len;
    }
}

static void conn_one(const char *tag, const wchar_t *machine, HKEY root, const char *root_name) {
    HKEY h = (HKEY)(ULONG_PTR)0x77, sub;
    LONG s = RegConnectRegistryW(machine, root, &h);
    printf("conn %s %s ret=%ld", tag, root_name, s);
    if (s == ERROR_SUCCESS) {
        printf(" same=%s", h == root ? "yes" : "no");
        printf(" open=%ld", RegOpenKeyExW(h, L"SOFTWARE", 0, KEY_READ, &sub) == ERROR_SUCCESS ? (RegCloseKey(sub), 0L) : 1L);
        printf(" close=%ld", RegCloseKey(h));
    } else {
        printf(" out=%s", h == (HKEY)(ULONG_PTR)0x77 ? "untouched" : h ? "set" : "null");
    }
    printf("\n");
}

static DWORD WINAPI remote(void *unused) {
    (void)unused;
    conn_one("absent", L"\\\\otw-no-such-machine-2162", HKEY_LOCAL_MACHINE, "HKLM");
    return 0;
}

static void conn(void) {
    wchar_t me[64], slashed[80];
    DWORD len = 64;
    HKEY roots[] = {HKEY_LOCAL_MACHINE, HKEY_USERS, HKEY_CURRENT_USER, HKEY_CLASSES_ROOT, HKEY_CURRENT_CONFIG, HKEY_PERFORMANCE_DATA};
    const char *names[] = {"HKLM", "HKU", "HKCU", "HKCR", "HKCC", "HKPD"};
    int i;
    HANDLE t;
    GetComputerNameW(me, &len);
    swprintf(slashed, 80, L"\\\\%s", me);
    for (i = 0; i < 6; i++)
        conn_one("null", NULL, roots[i], names[i]);
    conn_one("empty", L"", HKEY_LOCAL_MACHINE, "HKLM");
    conn_one("empty", L"", HKEY_CURRENT_USER, "HKCU");
    conn_one("NAME", me, HKEY_LOCAL_MACHINE, "HKLM");
    conn_one("\\\\NAME", slashed, HKEY_LOCAL_MACHINE, "HKLM");
    conn_one("\\\\NAME", slashed, HKEY_USERS, "HKU");
    conn_one("\\\\NAME", slashed, HKEY_CURRENT_USER, "HKCU");
    conn_one("null", NULL, (HKEY)(ULONG_PTR)0x1234, "bogus");
    /* (A NULL result pointer ends the process, run 51786930671.) */
    fflush(stdout);
    t = CreateThread(NULL, 0, remote, NULL, 0, NULL);
    if (WaitForSingleObject(t, 90000) != WAIT_OBJECT_0)
        printf("conn absent timeout\n");
}

static void privileges(void) {
    HANDLE token;
    const wchar_t *names[] = {SE_BACKUP_NAME, SE_RESTORE_NAME};
    int i;
    OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token);
    for (i = 0; i < 2; i++) {
        PRIVILEGE_SET set;
        BOOL on = FALSE;
        set.PrivilegeCount = 1;
        set.Control = 0;
        LookupPrivilegeValueW(NULL, names[i], &set.Privilege[0].Luid);
        set.Privilege[0].Attributes = 0;
        PrivilegeCheck(token, &set, &on);
        printf("save privilege %d enabled=%d\n", i, on);
    }
    CloseHandle(token);
}

static void save(void) {
    wchar_t dir[MAX_PATH], file[MAX_PATH], there[MAX_PATH];
    HKEY key;
    FILE *f;
    privileges();
    GetTempPathW(MAX_PATH, dir);
    swprintf(file, MAX_PATH, L"%sotw2162.hiv", dir);
    swprintf(there, MAX_PATH, L"%sotw2162-there.hiv", dir);
    DeleteFileW(file);
    f = _wfopen(there, L"wb");
    fputs("x", f);
    fclose(f);
    RegCreateKeyExW(HKEY_CURRENT_USER, L"Software\\otw2162", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &key, NULL);
    printf("save badkey-first ret=%ld\n", RegSaveKeyW((HKEY)(ULONG_PTR)0x1234, file, NULL));
    printf("save badkey-first-exists=%d\n", GetFileAttributesW(file) != INVALID_FILE_ATTRIBUTES);
    DeleteFileW(file);
    printf("save new ret=%ld\n", RegSaveKeyW(key, file, NULL));
    {
        WIN32_FILE_ATTRIBUTE_DATA data;
        BOOL there_now = GetFileAttributesExW(file, GetFileExInfoStandard, &data);
        printf("save new-exists=%d size=%lu\n", there_now, there_now ? data.nFileSizeLow : 0);
    }
    printf("save existing ret=%ld\n", RegSaveKeyW(key, there, NULL));
    printf("save nullfile ret=%ld\n", RegSaveKeyW(key, NULL, NULL));
    printf("save badkey ret=%ld\n", RegSaveKeyW((HKEY)(ULONG_PTR)0x1234, file, NULL));
    printf("save hklm ret=%ld\n", RegSaveKeyW(HKEY_LOCAL_MACHINE, file, NULL));
    printf("save ex ret=%ld\n", RegSaveKeyExW(key, file, NULL, REG_LATEST_FORMAT));
    printf("save ansi ret=%ld\n", RegSaveKeyA(key, "otw2162-a.hiv", NULL));
    RegCloseKey(key);
    RegDeleteKeyW(HKEY_CURRENT_USER, L"Software\\otw2162");
    printf("load hku ret=%ld\n", RegLoadKeyW(HKEY_USERS, L"otw2162", there));
    printf("load hklm ret=%ld\n", RegLoadKeyW(HKEY_LOCAL_MACHINE, L"otw2162", there));
    printf("load hkcu ret=%ld\n", RegLoadKeyW(HKEY_CURRENT_USER, L"otw2162", there));
    printf("load missing ret=%ld\n", RegLoadKeyW(HKEY_USERS, L"otw2162", file));
    printf("load nullfile ret=%ld\n", RegLoadKeyW(HKEY_USERS, L"otw2162", NULL));
    printf("load nullsub ret=%ld\n", RegLoadKeyW(HKEY_USERS, NULL, there));
    printf("load badkey ret=%ld\n", RegLoadKeyW((HKEY)(ULONG_PTR)0x1234, L"otw2162", there));
    printf("load ansi ret=%ld\n", RegLoadKeyA(HKEY_USERS, "otw2162", "otw2162-there.hiv"));
    printf("unload hku ret=%ld\n", RegUnLoadKeyW(HKEY_USERS, L"otw2162"));
    printf("unload hkcu ret=%ld\n", RegUnLoadKeyW(HKEY_CURRENT_USER, L"otw2162"));
    printf("unload nullsub ret=%ld\n", RegUnLoadKeyW(HKEY_USERS, NULL));
    DeleteFileW(there);
    DeleteFileW(file);
}

static const char *exported[] = {"_setjmp3", "longjmp", "_setjmp", "_longjmpex", "__intrinsic_setjmp", "_setjmpex", "__intrinsic_setjmpex", "_seh_longjmp_unwind", "_seh_longjmp_unwind4"};

#ifdef _M_IX86
/* A buffer's 16 fields, each as what it is: the caller's register, fs:[0],
 * the stack, a small number. */
static void fields(const char *tag, const DWORD *b, DWORD ebp, DWORD ebx, DWORD esi, DWORD edi, DWORD esp, DWORD code_from, DWORD code_to) {
    int i;
    DWORD fs0 = __readfsdword(0);
    printf("jmp %s", tag);
    for (i = 0; i < 16; i++) {
        DWORD v = b[i];
        if (i == 0 && v == ebp) printf(" ebp");
        else if (i == 1 && v == ebx) printf(" ebx");
        else if (i == 2 && v == edi) printf(" edi");
        else if (i == 3 && v == esi) printf(" esi");
        else if (i == 4) printf(" esp%+ld", (long)(v - esp));
        else if (i == 5) printf(" %s", v >= code_from && v < code_to ? "eip-in-caller" : "eip-elsewhere");
        else if (v == fs0) printf(" fs0");
        else if (v == 0x56433230) printf(" VC20");
        else if (v == 0xCCCCCCCC) printf(" untouched");
        else if (v < 0x10000 || v >= 0xFFFF0000) printf(" %lX", v);
        else printf(" ptr");
    }
    printf("\n");
}

typedef int(__cdecl *setjmp3_t)(void *, int, ...);
static setjmp3_t g_setjmp3;
static jmp_buf there;
static int finally_ran;

static void __declspec(noinline) jump_back(int value) {
    longjmp(there, value);
}

static void __declspec(noinline) jump_through_finally(void) {
    __try {
        longjmp(there, 7);
    } __finally {
        finally_ran = 1;
    }
}

static void __declspec(noinline) direct(setjmp3_t f) {
    DWORD b[16], r_ebp, r_ebx, r_esi, r_edi, r_esp;
    int n;
    for (n = 0; n <= 5; n++) {
        char tag[16];
        memset(b, 0xCC, sizeof b);
        __asm {
            mov r_ebp, ebp
            mov r_ebx, ebx
            mov r_esi, esi
            mov r_edi, edi
            mov r_esp, esp
        }
        sprintf(tag, "direct-%d", n);
        /* (Run 51786930671 ended at the first call with an argument.) */
        __try {
            switch (n) {
            case 0: f(b, 0); break;
            case 1: f(b, 1, 0x11111111); break;
            case 2: f(b, 2, 0x11111111, 0x22); break;
            case 3: f(b, 3, 0x11111111, 0x22, 0x33); break;
            case 4: f(b, 4, 0x11111111, 0x22, 0x33, 0x44); break;
            default: f(b, 5, 0x11111111, 0x22, 0x33, 0x44, 0x55); break;
            }
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            printf("jmp %s exception=%08lX\n", tag, GetExceptionCode());
        }
        fields(tag, b, r_ebp, r_ebx, r_esi, r_edi, r_esp, (DWORD)direct, (DWORD)direct + 0x600);
        if (n == 1 || n >= 3)
            printf("jmp %s unwindfunc=%s\n", tag, b[9] == 0x11111111 ? "arg" : b[9] ? "other" : "0");
    }
}

static void __declspec(noinline) plain(void) {
    DWORD r_ebp, r_ebx, r_esi, r_edi, r_esp;
    volatile int round = 0;
    int r;
    __asm {
        mov r_ebp, ebp
        mov r_ebx, ebx
        mov r_esi, esi
        mov r_edi, edi
        mov r_esp, esp
    }
    r = setjmp(there);
    if (round == 0) {
        fields("plain", (const DWORD *)there, r_ebp, r_ebx, r_esi, r_edi, r_esp, (DWORD)plain, (DWORD)plain + 0x400);
        round = 1;
        jump_back(0);
    }
    if (round == 1) {
        printf("jmp longjmp-0 returns=%d\n", r);
        round = 2;
        jump_back(5);
    }
    if (round == 2) {
        printf("jmp longjmp-5 returns=%d\n", r);
        round = 3;
        finally_ran = 0;
        jump_through_finally();
    }
    printf("jmp through-finally returns=%d finally=%d\n", r, finally_ran);
}

static void __declspec(noinline) in_try(void) {
    DWORD r_ebp, r_ebx, r_esi, r_edi, r_esp;
    volatile int round = 0;
    __try {
        int r;
        __asm {
            mov r_ebp, ebp
            mov r_ebx, ebx
            mov r_esi, esi
            mov r_edi, edi
            mov r_esp, esp
        }
        r = setjmp(there);
        if (round == 0) {
            fields("in-try", (const DWORD *)there, r_ebp, r_ebx, r_esi, r_edi, r_esp, (DWORD)in_try, (DWORD)in_try + 0x400);
            round = 1;
            jump_back(3);
        }
        printf("jmp in-try longjmp returns=%d\n", r);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("jmp in-try exception\n");
    }
}

/* setjmp in the second of two nested __try blocks (try level 1). */
static void __declspec(noinline) in_try2(void) {
    DWORD r_ebp, r_ebx, r_esi, r_edi, r_esp;
    volatile int round = 0;
    __try {
        __try {
            int r;
            __asm {
                mov r_ebp, ebp
                mov r_ebx, ebx
                mov r_esi, esi
                mov r_edi, edi
                mov r_esp, esp
            }
            if (g_setjmp3) {
                /* With no arguments, inside try level 1 of this frame. */
                DWORD b[16];
                memset(b, 0xCC, sizeof b);
                g_setjmp3(b, 0);
                fields("in-try2-direct-0", b, r_ebp, r_ebx, r_esi, r_edi, r_esp, (DWORD)in_try2, (DWORD)in_try2 + 0x600);
            }
            r = setjmp(there);
            if (round == 0) {
                fields("in-try2",(const DWORD *)there, r_ebp, r_ebx, r_esi, r_edi, r_esp, (DWORD)in_try2, (DWORD)in_try2 + 0x600);
                round = 1;
                jump_back(4);
            }
            printf("jmp in-try2 longjmp returns=%d\n", r);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            printf("jmp in-try2 exception inner\n");
        }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("jmp in-try2 exception outer\n");
    }
}
#endif

static void jmp(void) {
    const char *dlls[] = {"ucrtbase.dll", "vcruntime140.dll", "msvcrt.dll"};
    int d, i;
    for (d = 0; d < 3; d++) {
        HMODULE m = LoadLibraryA(dlls[d]);
        printf("jmp-exports %s", dlls[d]);
        for (i = 0; i < (int)(sizeof exported / sizeof exported[0]); i++)
            printf(" %s=%s", exported[i], m && GetProcAddress(m, exported[i]) ? "yes" : "no");
        printf("\n");
    }
#ifdef _M_IX86
    {
        HMODULE ucrt = LoadLibraryA("ucrtbase.dll");
        setjmp3_t f = (setjmp3_t)GetProcAddress(ucrt, "_setjmp3");
        printf("jmp sizeof-jmp_buf=%u\n", (unsigned)sizeof(jmp_buf));
        g_setjmp3 = f;
        plain();
        in_try();
        in_try2();
        if (f)
            direct(f);
    }
#endif
}

static void wcrtomb_s_round(const char *tag) {
    unsigned short units[] = {0x41, 0xE9, 0x20AC, 0x4E00, 0xD800, 0};
    int i;
    for (i = 0; i < 6; i++) {
        char out[8];
        size_t done = 77;
        mbstate_t state = {0};
        errno_t e;
        memset(out, '#', sizeof out);
        errno = 0;
        e = wcrtomb_s(&done, out, sizeof out, units[i], &state);
        printf("wcrtomb_s-%s %04X ret=%d done=%d out=%02X%02X%02X%02X errno=%d\n", tag, units[i], e, (int)done, (BYTE)out[0], (BYTE)out[1],
               (BYTE)out[2], (BYTE)out[3], errno);
    }
    {
        char out[8];
        size_t done = 77;
        mbstate_t state = {0};
        errno_t e;
        memset(out, '#', sizeof out);
        e = wcrtomb_s(&done, out, 1, 0x20AC, &state);
        printf("wcrtomb_s-%s small ret=%d done=%d out=%02X\n", tag, e, (int)done, (BYTE)out[0]);
        done = 77;
        e = wcrtomb_s(&done, NULL, 0, 0x20AC, &state);
        printf("wcrtomb_s-%s nullout ret=%d done=%d\n", tag, e, (int)done);
        e = wcrtomb_s(NULL, out, sizeof out, 0x41, &state);
        printf("wcrtomb_s-%s nulldone ret=%d out=%02X\n", tag, e, (BYTE)out[0]);
        done = 77;
        e = wcrtomb_s(&done, out, sizeof out, 0x41, NULL);
        printf("wcrtomb_s-%s nullstate ret=%d done=%d\n", tag, e, (int)done);
        done = 77;
        e = wcrtomb_s(&done, out, 0, 0x41, &state);
        printf("wcrtomb_s-%s zero ret=%d done=%d\n", tag, e, (int)done);
    }
}

static void __cdecl ignore(const wchar_t *e, const wchar_t *f, const wchar_t *file, unsigned line, uintptr_t r) {
    (void)e; (void)f; (void)file; (void)line; (void)r;
}

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    _set_invalid_parameter_handler(ignore);
    printf("ptr=%u\n", (unsigned)sizeof(void *));
    kbd();
    vol();
    save();
    wcrtomb_s_round("C");
    setlocale(LC_ALL, ".UTF-8");
    wcrtomb_s_round("utf8");
    setlocale(LC_ALL, "C");
    conn();
    jmp();
    printf("end\n");
    return 0;
}
