/* The C runtimes' character-type tables and what _open_osfhandle takes
 * (#2388, #2389; #2387's atof beside them). `crt2388 SECTION DLL`: one
 * section of msvcrt.dll or ucrtbase.dll, loaded with LoadLibrary.
 */
#define WIN32_LEAN_AND_MEAN
#include <winsock2.h>
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <stdint.h>
#include <string.h>

static HMODULE module;
static const char *dll;

static void *get(const char *name)
{
    return (void *)GetProcAddress(module, name);
}

/* The values for -1 to 255, as runs "from-to:value". */
static void runs(const char *what, const int *value)
{
    int from = -1, c;
    printf("%s %s:", dll, what);
    for (c = 0; c <= 256; c++) {
        if (c < 256 && value[c + 1] == value[from + 1])
            continue;
        if (value[from + 1])
            printf(" %d-%d:%x", from, c - 1, value[from + 1]);
        from = c;
    }
    printf("\n");
}

static void table(const char *when, const char *what, const unsigned short *entries)
{
    int value[257], c;
    char label[64];
    if (!entries)
        return;
    for (c = -1; c < 256; c++)
        value[c + 1] = entries[c];
    sprintf(label, "%s %s", when, what);
    runs(label, value);
}

static const char *CLASSES[] = { "isalpha", "isupper", "islower", "isdigit", "isxdigit", "isspace", "ispunct", "isalnum",
                                 "isprint", "isgraph", "iscntrl", "isblank" };

static void show_types(const char *when)
{
    const unsigned short *(__cdecl *function)(void) = (const unsigned short *(__cdecl *)(void))get("__pctype_func");
    unsigned short **pointer = (unsigned short **)get("_pctype");
    unsigned short *fixed = (unsigned short *)get("_ctype");
    int (__cdecl *isctype_of)(int, int) = (int (__cdecl *)(int, int))get("_isctype");
    int value[257], c, k;
    char label[64];
    if (function)
        table(when, "__pctype_func", function());
    if (pointer)
        table(when, "_pctype", *pointer);
    if (fixed)
        table(when, "_ctype", fixed + 1);
    for (k = 0; k < (int)(sizeof(CLASSES) / sizeof(*CLASSES)); k++) {
        int (__cdecl *is)(int) = (int (__cdecl *)(int))get(CLASSES[k]);
        if (!is)
            continue;
        for (c = -1; c < 256; c++)
            value[c + 1] = is(c);
        sprintf(label, "%s %s", when, CLASSES[k]);
        runs(label, value);
    }
    if (isctype_of) {
        static const int MASKS[] = { 0x40, 0x100, 0x103, 0xffff };
        for (k = 0; k < 4; k++) {
            for (c = -1; c < 256; c++)
                value[c + 1] = isctype_of(c, MASKS[k]);
            sprintf(label, "%s _isctype %x", when, MASKS[k]);
            runs(label, value);
        }
    }
}

static void types(void)
{
    char *(__cdecl *set)(int, const char *) = (char *(__cdecl *)(int, const char *))get("setlocale");
    show_types("start");
    set(0, ".1252");
    show_types("1252");
    set(0, "C");
    show_types("back-to-C");
}

static int *(__cdecl *error_number)(void);
static unsigned long *(__cdecl *dos_number)(void);
static int (__cdecl *open_handle)(intptr_t, int);
static int (__cdecl *close_fd)(int);

static void quiet(const wchar_t *e, const wchar_t *f, const wchar_t *file, unsigned line, uintptr_t reserved)
{
    (void)e, (void)f, (void)file, (void)line, (void)reserved;
    printf("%s   (the invalid-parameter handler)\n", dll);
}

static void one(const char *what, HANDLE h)
{
    DWORD type, error;
    int fd, number;
    unsigned long dos;
    SetLastError(0);
    type = GetFileType(h);
    error = GetLastError();
    *error_number() = 0;
    *dos_number() = 0;
    SetLastError(0);
    fd = open_handle((intptr_t)h, 0);
    number = *error_number();
    dos = *dos_number();
    printf("%s %s: GetFileType %lu error %lu; _open_osfhandle %s errno %d doserrno %lu last %lu\n", dll, what, type, error,
           fd < 0 ? "-1" : "fd", fd < 0 ? number : 0, fd < 0 ? dos : 0, fd < 0 ? GetLastError() : 0);
    /* (The descriptor stays open: its handle is closed with the process.) */
}

static DWORD WINAPI idle(void *p)
{
    (void)p;
    return 0;
}

static void handles(void)
{
    void (__cdecl *(__cdecl *set)(void (__cdecl *)(const wchar_t *, const wchar_t *, const wchar_t *, unsigned, uintptr_t)))(void);
    HANDLE h, other, read_end, write_end, gone;
    HKEY key;
    WSADATA wsa;
    char temp[MAX_PATH], path[MAX_PATH];
    error_number = (int *(__cdecl *)(void))get("_errno");
    dos_number = (unsigned long *(__cdecl *)(void))get("__doserrno");
    open_handle = (int (__cdecl *)(intptr_t, int))get("_open_osfhandle");
    close_fd = (int (__cdecl *)(int))get("_close");
    set = (void *)get("_set_invalid_parameter_handler");
    if (set)
        set(quiet);
    GetTempPathA(MAX_PATH, temp);
    GetTempFileNameA(temp, "crt", 0, path);
    one("file", CreateFileA(path, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL));
    one("folder", CreateFileA(temp, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL));
    CreatePipe(&read_end, &write_end, NULL, 0);
    one("pipe read end", read_end);
    one("pipe write end", write_end);
    one("NUL", CreateFileA("NUL", GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL));
    AllocConsole();
    one("CONIN$", CreateFileA("CONIN$", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL));
    one("CONOUT$", CreateFileA("CONOUT$", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL));
    one("standard output", GetStdHandle(STD_OUTPUT_HANDLE));
    WSAStartup(MAKEWORD(2, 2), &wsa);
    one("socket", (HANDLE)socket(AF_INET, SOCK_STREAM, 0));
    one("event", CreateEventA(NULL, TRUE, FALSE, NULL));
    one("mutex", CreateMutexA(NULL, FALSE, NULL));
    one("semaphore", CreateSemaphoreA(NULL, 0, 1, NULL));
    one("file mapping", CreateFileMappingA(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 4096, NULL));
    one("current thread pseudo handle", GetCurrentThread());
    DuplicateHandle(GetCurrentProcess(), GetCurrentProcess(), GetCurrentProcess(), &h, 0, FALSE, DUPLICATE_SAME_ACCESS);
    one("process", h);
    one("thread", CreateThread(NULL, 0, idle, NULL, 0, NULL));
    key = NULL;
    RegOpenKeyExA(HKEY_CURRENT_USER, "Software", 0, KEY_READ, &key);
    one("registry key", (HANDLE)key);
    one("HKEY_CURRENT_USER", (HANDLE)HKEY_CURRENT_USER);
    gone = CreateFileA(path, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
    CloseHandle(gone);
    one("closed handle", gone);
    one("a number that is no handle", (HANDLE)(uintptr_t)0x12345678);
    one("0", NULL);
    one("INVALID_HANDLE_VALUE", INVALID_HANDLE_VALUE);
    one("-2", (HANDLE)(intptr_t)-2);
    other = CreateFileA(path, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
    one("a handle the first time", other);
    one("the same handle again", other);
}

static void numbers(void)
{
    static const char *TEXTS[] = { "0x10", "0X1p4", "inf", "-INF", "infinity", "nan", "1.#INF", "1e3", "1d3" };
    double (__cdecl *atof_of)(const char *) = (double (__cdecl *)(const char *))get("atof");
    double (__cdecl *strtod_of)(const char *, char **) = (double (__cdecl *)(const char *, char **))get("strtod");
    int k;
    for (k = 0; k < (int)(sizeof(TEXTS) / sizeof(*TEXTS)); k++) {
        union { double d; unsigned long long bits; } a, s;
        char *end = NULL;
        a.d = atof_of(TEXTS[k]);
        s.d = strtod_of(TEXTS[k], &end);
        printf("%s \"%s\": atof %016llx strtod %016llx used %d\n", dll, TEXTS[k], a.bits, s.bits, (int)(end - TEXTS[k]));
    }
}

int main(int argc, char **argv)
{
    if (argc != 3 || !(module = LoadLibraryA(argv[2]))) {
        printf("usage: crt2388 types|handles|numbers DLL\n");
        return 1;
    }
    dll = argv[2];
    setvbuf(stdout, NULL, _IONBF, 0);
    if (!strcmp(argv[1], "types"))
        types();
    else if (!strcmp(argv[1], "handles"))
        handles();
    else
        numbers();
    return 0;
}
