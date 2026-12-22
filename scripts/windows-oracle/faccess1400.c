/* What access a file handle has, measured for #1400: the mask CreateFile
 * grants for a desired access (NtQueryObject's GrantedAccess), what
 * ReadFile and WriteFile do through it, and what DuplicateHandle grants a
 * copy of it asked for another mask (or refuses).
 *
 * Lines:
 *
 *   open ACCESS [overlapped]: granted 0xMASK; read ok|err N; write ok|err N
 *   dup SOURCE ask ASK: granted 0xMASK; read ...; write ...   (or: err N)
 *
 * SOURCE is a CreateFile's desired access, or `A as B`: a handle opened
 * with A, duplicated within the process with B, the copy then the source.
 * GetLastError is set to 0 before each call.
 *
 * cl /nologo /W3 /MT faccess1400.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <string.h>

typedef LONG (NTAPI *query_fn)(HANDLE, ULONG, PVOID, ULONG, PULONG);
static query_fn query_object;

#define NAME "faccess1400.bin"

static void granted(HANDLE h) {
    ULONG info[16];
    ULONG got = 0;
    LONG s;
    memset(info, 0, sizeof info);
    s = query_object(h, 0, info, 56, &got);
    if (s == 0) printf("granted 0x%08lX", info[1]);
    else printf("granted ? 0x%08lX", (unsigned long)s);
}

static void result(const char *name, BOOL ok) {
    if (ok) printf("; %s ok", name);
    else printf("; %s err %lu", name, GetLastError());
}

/* ReadFile and WriteFile of one byte at the start (a synchronous handle). */
static void actions(HANDLE h) {
    char byte = 0;
    DWORD done = 0;
    SetFilePointer(h, 0, NULL, FILE_BEGIN);
    SetLastError(0);
    result("read", ReadFile(h, &byte, 1, &done, NULL));
    SetFilePointer(h, 0, NULL, FILE_BEGIN);
    SetLastError(0);
    result("write", WriteFile(h, "x", 1, &done, NULL));
}

static HANDLE open_with(DWORD access, DWORD flags) {
    HANDLE h;
    SetLastError(0);
    h = CreateFileA(NAME, access, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL | flags, NULL);
    return h == INVALID_HANDLE_VALUE ? NULL : h;
}

static const DWORD opens[] = {
    0, FILE_READ_DATA, FILE_WRITE_DATA, FILE_APPEND_DATA, FILE_READ_ATTRIBUTES, SYNCHRONIZE, READ_CONTROL, DELETE,
    GENERIC_READ, GENERIC_WRITE, GENERIC_READ | GENERIC_WRITE, GENERIC_EXECUTE, GENERIC_ALL, MAXIMUM_ALLOWED,
    FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_ALL_ACCESS, FILE_READ_DATA | FILE_WRITE_DATA, FILE_GENERIC_WRITE & ~FILE_WRITE_DATA,
};

static const DWORD asks[] = {
    0, MAXIMUM_ALLOWED, FILE_READ_DATA, FILE_WRITE_DATA, FILE_APPEND_DATA, FILE_READ_EA, FILE_WRITE_EA, FILE_EXECUTE,
    FILE_READ_ATTRIBUTES, FILE_WRITE_ATTRIBUTES, SYNCHRONIZE, READ_CONTROL, DELETE, WRITE_DAC, WRITE_OWNER,
    GENERIC_READ, GENERIC_WRITE, GENERIC_EXECUTE, GENERIC_ALL, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_ALL_ACCESS,
};

/* The sources of the duplicates: (open, reduced to; 0 none). */
static const DWORD sources[][2] = {
    {GENERIC_READ, 0},
    {GENERIC_WRITE, 0},
    {GENERIC_READ | GENERIC_WRITE, 0},
    {FILE_READ_DATA, 0},
    {GENERIC_ALL, 0},
    {GENERIC_READ | GENERIC_WRITE, FILE_GENERIC_READ},
    {GENERIC_READ | GENERIC_WRITE, SYNCHRONIZE},
};

int main(void) {
    static char zeros[16];
    HANDLE file;
    DWORD written = 0;
    size_t i, j;
    query_object = (query_fn)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtQueryObject");
    file = CreateFileA(NAME, GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    WriteFile(file, zeros, sizeof zeros, &written, NULL);
    CloseHandle(file);

    for (i = 0; i < sizeof opens / sizeof opens[0]; i++) {
        int overlapped;
        for (overlapped = 0; overlapped < 2; overlapped++) {
            HANDLE h = open_with(opens[i], overlapped ? FILE_FLAG_OVERLAPPED : 0);
            printf("open 0x%08lX%s: ", opens[i], overlapped ? " overlapped" : "");
            if (!h) {
                printf("err %lu\n", GetLastError());
                continue;
            }
            granted(h);
            if (!overlapped) actions(h);
            printf("\n");
            CloseHandle(h);
        }
    }

    for (i = 0; i < sizeof sources / sizeof sources[0]; i++) {
        for (j = 0; j < sizeof asks / sizeof asks[0]; j++) {
            HANDLE opened = open_with(sources[i][0], 0);
            HANDLE source = opened, copy = NULL;
            if (sources[i][1]) {
                DuplicateHandle(GetCurrentProcess(), opened, GetCurrentProcess(), &source, sources[i][1], FALSE, 0);
                CloseHandle(opened);
                printf("dup 0x%08lX as 0x%08lX ask 0x%08lX: ", sources[i][0], sources[i][1], asks[j]);
            } else {
                printf("dup 0x%08lX ask 0x%08lX: ", sources[i][0], asks[j]);
            }
            SetLastError(0);
            if (!DuplicateHandle(GetCurrentProcess(), source, GetCurrentProcess(), &copy, asks[j], FALSE, 0)) {
                printf("err %lu\n", GetLastError());
            } else {
                granted(copy);
                actions(copy);
                printf("\n");
                CloseHandle(copy);
            }
            CloseHandle(source);
        }
    }
    DeleteFileA(NAME);
    return 0;
}
