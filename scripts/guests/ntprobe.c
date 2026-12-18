/* NTPROBE.DLL: a 32-bit DLL built for Windows NT (subsystem version 6.0)
 * whose rundll32 entry reports what process it finds itself in (#689):
 *
 *   rundll32 NTPROBE.DLL,Probe C:\OUT.TXT
 *
 * It writes to the file named:
 *   version: MAJOR nt=1                  (GetVersion: NT's high bit clear)
 *   wow64: 1                             (IsWow64Process)
 *   comspec: C:\WINDOWS\system32\cmd.exe (GetEnvironmentVariable)
 *   path: ...
 *   programfiles: ...
 *   system: ...                          (GetSystemDirectory)
 *   wow6432node: 1                       (a key it creates under
 *                                         HKLM\SOFTWARE\Classes\CLSID, seen
 *                                         under Classes\WOW6432Node in the
 *                                         64-bit view: the 32-bit view)
 * On 64-bit Windows rundll32 runs such a DLL under WOW64: told Windows 10
 * (GetVersion says 6 to a program without a manifest), NT's environment,
 * the 32-bit registry view.
 *
 *   rundll32 NTPROBE.DLL,TypeLibs C:\OUT.TXT
 *
 * registers a type library's versions 1.2 and 1.a (hexadecimal keys, as
 * RegisterTypeLib writes them) and 3.0 under HKLM\SOFTWARE\Classes\TypeLib
 * and writes what QueryPathOfRegTypeLib answers for 1.0, 1.2, 1.b, 2.0 and
 * 0xFFFF.0xFFFF (#688), one line each: "MAJOR.MINOR: PATH" or
 * "MAJOR.MINOR: not registered"; then removes the keys.
 *
 * Built by scripts/build-ntprobe-guest.sh with llvm-mingw's clang, without
 * a C library. */
#include <windows.h>
#include <oleauto.h>

#define CLSID_KEY "SOFTWARE\\Classes\\CLSID\\{68968968-0689-4689-8689-068906890689}"
#define WOW_KEY "SOFTWARE\\Classes\\WOW6432Node\\CLSID\\{68968968-0689-4689-8689-068906890689}"

BOOL WINAPI DllMainCRTStartup(HINSTANCE instance, DWORD reason, LPVOID reserved) {
    (void)instance; (void)reason; (void)reserved;
    return TRUE;
}

static void put(HANDLE file, const char *text) {
    DWORD written;
    WriteFile(file, text, lstrlenA(text), &written, NULL);
}

static void put_number(HANDLE file, DWORD value) {
    char digits[12];
    int at = 11;
    digits[at] = 0;
    do {
        digits[--at] = (char)('0' + value % 10);
        value /= 10;
    } while (value);
    put(file, digits + at);
}

static void put_variable(HANDLE file, const char *label, const char *name) {
    char value[1024];
    DWORD length = GetEnvironmentVariableA(name, value, sizeof value);
    put(file, label);
    put(file, length && length < sizeof value ? value : "(none)");
    put(file, "\r\n");
}

typedef BOOL (WINAPI *IS_WOW64)(HANDLE, BOOL *);

__declspec(dllexport) void CALLBACK Probe(HWND window, HINSTANCE instance, LPSTR arguments, int show) {
    (void)window; (void)instance; (void)show;
    HANDLE file = CreateFileA(arguments, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    if (file == INVALID_HANDLE_VALUE) {
        return;
    }
    DWORD version = GetVersion();
    put(file, "version: ");
    put_number(file, version & 0xFF);
    put(file, version & 0x80000000 ? " nt=0\r\n" : " nt=1\r\n");

    BOOL wow64 = FALSE;
    IS_WOW64 is_wow64 = (IS_WOW64)GetProcAddress(GetModuleHandleA("kernel32.dll"), "IsWow64Process");
    if (is_wow64 && !is_wow64(GetCurrentProcess(), &wow64)) {
        wow64 = FALSE;
    }
    put(file, wow64 ? "wow64: 1\r\n" : "wow64: 0\r\n");

    put_variable(file, "comspec: ", "ComSpec");
    put_variable(file, "path: ", "PATH");
    put_variable(file, "programfiles: ", "ProgramFiles");

    char system[MAX_PATH];
    UINT length = GetSystemDirectoryA(system, sizeof system);
    put(file, "system: ");
    put(file, length && length < sizeof system ? system : "(none)");
    put(file, "\r\n");

    /* A class registered as a COM DLL registers it: in the 32-bit view a
     * 32-bit process under WOW64 writes, Classes\WOW6432Node. */
    HKEY key;
    DWORD seen = 0;
    if (RegCreateKeyExA(HKEY_LOCAL_MACHINE, CLSID_KEY, 0, NULL, 0, KEY_ALL_ACCESS, NULL, &key, NULL) == ERROR_SUCCESS) {
        RegSetValueExA(key, NULL, 0, REG_SZ, (const BYTE *)"NTPROBE", 8);
        RegCloseKey(key);
        if (RegOpenKeyExA(HKEY_LOCAL_MACHINE, WOW_KEY, 0, KEY_READ | KEY_WOW64_64KEY, &key) == ERROR_SUCCESS) {
            seen = 1;
            RegCloseKey(key);
        }
        RegDeleteKeyA(HKEY_LOCAL_MACHINE, CLSID_KEY);
    }
    put(file, seen ? "wow6432node: 1\r\n" : "wow6432node: 0\r\n");
    CloseHandle(file);
}

#define TYPELIB_KEY "SOFTWARE\\Classes\\TypeLib\\{68968968-0688-4688-8688-068806880688}"
static const GUID LIBID = {0x68968968, 0x0688, 0x4688, {0x86, 0x88, 0x06, 0x88, 0x06, 0x88, 0x06, 0x88}};

static void set_path(const char *version, const char *path) {
    char name[128];
    HKEY key;
    lstrcpyA(name, TYPELIB_KEY "\\");
    lstrcatA(name, version);
    lstrcatA(name, "\\0\\win32");
    if (RegCreateKeyExA(HKEY_LOCAL_MACHINE, name, 0, NULL, 0, KEY_ALL_ACCESS, NULL, &key, NULL) == ERROR_SUCCESS) {
        RegSetValueExA(key, NULL, 0, REG_SZ, (const BYTE *)path, lstrlenA(path) + 1);
        RegCloseKey(key);
    }
}

static void remove_version(const char *version) {
    char name[128];
    lstrcpyA(name, TYPELIB_KEY "\\");
    lstrcatA(name, version);
    char *end = name + lstrlenA(name);
    lstrcpyA(end, "\\0\\win32");
    RegDeleteKeyA(HKEY_LOCAL_MACHINE, name);
    lstrcpyA(end, "\\0");
    RegDeleteKeyA(HKEY_LOCAL_MACHINE, name);
    *end = 0;
    RegDeleteKeyA(HKEY_LOCAL_MACHINE, name);
}

static void put_hex(HANDLE file, DWORD value) {
    char digits[9];
    int at = 8;
    digits[at] = 0;
    do {
        digits[--at] = "0123456789abcdef"[value & 15];
        value >>= 4;
    } while (value);
    put(file, digits + at);
}

__declspec(dllexport) void CALLBACK TypeLibs(HWND window, HINSTANCE instance, LPSTR arguments, int show) {
    (void)window; (void)instance; (void)show;
    HANDLE file = CreateFileA(arguments, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    if (file == INVALID_HANDLE_VALUE) {
        return;
    }
    set_path("1.2", "C:\\OTW\\one-two.tlb");
    set_path("1.a", "C:\\OTW\\one-ten.tlb");
    set_path("3.0", "C:\\OTW\\three.tlb");
    static const WORD asked[][2] = {{1, 0}, {1, 2}, {1, 0xB}, {2, 0}, {0xFFFF, 0xFFFF}};
    for (int i = 0; i < 5; i++) {
        BSTR path = NULL;
        HRESULT result = QueryPathOfRegTypeLib(&LIBID, asked[i][0], asked[i][1], 0, &path);
        put_hex(file, asked[i][0]);
        put(file, ".");
        put_hex(file, asked[i][1]);
        put(file, ": ");
        if (result == S_OK && path) {
            char text[MAX_PATH];
            int length = WideCharToMultiByte(CP_ACP, 0, path, -1, text, sizeof text, NULL, NULL);
            put(file, length ? text : "?");
            SysFreeString(path);
        } else {
            put(file, "not registered");
        }
        put(file, "\r\n");
    }
    remove_version("1.2");
    remove_version("1.a");
    remove_version("3.0");
    RegDeleteKeyA(HKEY_LOCAL_MACHINE, TYPELIB_KEY);
    CloseHandle(file);
}
