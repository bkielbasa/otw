/* ACLTEST.EXE (64-bit): makes folders and files as an elevated installer
 * or updater does, and tries what a standard user's program may do with
 * them, to check that a folder's DACL holds across restarts and renames
 * (#536).
 *
 *   ACLTEST.EXE mkdir PATH       CreateDirectoryW with the descriptor
 *                                D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)
 *   ACLTEST.EXE write PATH       CreateFileW(CREATE_ALWAYS, GENERIC_WRITE)
 *   ACLTEST.EXE read PATH        CreateFileW(OPEN_EXISTING, GENERIC_READ)
 *   ACLTEST.EXE move FROM TO     MoveFileExW(MOVEFILE_REPLACE_EXISTING)
 *
 * Several commands may follow each other on one command line. Each prints
 * "<command> <path>: ok" or "<command> <path>: error N" (GetLastError),
 * and adds the line to C:\Users\Public\acltest.log (for a run on the
 * bare-metal kernel, read back from its disk image); the exit code is 0
 * when all worked, else the last error.
 *
 * ACLADMIN.EXE is the same program with a manifest asking for
 * administrators' rights (requireAdministrator), so the shell starts it
 * elevated after asking.
 *
 * Built by scripts/build-acl-guest.sh with llvm-mingw's clang, without a
 * C library. */
#include <windows.h>

__declspec(dllimport) BOOL WINAPI ConvertStringSecurityDescriptorToSecurityDescriptorW(LPCWSTR text, DWORD revision,
                                                                                    PSECURITY_DESCRIPTOR *descriptor, ULONG *size);

static HANDLE log_file = INVALID_HANDLE_VALUE;

static void say(const char *text, DWORD length) {
    DWORD written;
    WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), text, length, &written, NULL);
    if (log_file != INVALID_HANDLE_VALUE) WriteFile(log_file, text, length, &written, NULL);
}

static void print(const char *text) {
    DWORD length = 0;
    while (text[length]) length++;
    say(text, length);
}

static void print_wide(const WCHAR *text) {
    char buffer[512];
    DWORD length = 0;
    while (text[length] && length < sizeof buffer) {
        buffer[length] = text[length] < 128 ? (char)text[length] : '?';
        length++;
    }
    say(buffer, length);
}

static void print_number(DWORD n) {
    char digits[12];
    int at = sizeof digits;
    do {
        digits[--at] = (char)('0' + n % 10);
        n /= 10;
    } while (n);
    say(digits + at, sizeof digits - at);
}

static DWORD report(const char *what, const WCHAR *path, BOOL ok) {
    DWORD code = ok ? 0 : GetLastError();
    print(what);
    print(" ");
    print_wide(path);
    if (ok) {
        print(": ok\n");
    } else {
        print(": error ");
        print_number(code);
        print("\n");
    }
    return code;
}

/* The command line's words after the program's name ("quoted" ones may
 * hold spaces). */
static int words(WCHAR *line, WCHAR **out, int most) {
    int count = 0;
    while (*line) {
        while (*line == L' ') *line++ = 0;
        if (!*line) break;
        WCHAR *start = line;
        if (*line == L'"') {
            start = ++line;
            while (*line && *line != L'"') line++;
            if (*line) *line++ = 0;
        } else {
            while (*line && *line != L' ') line++;
        }
        if (count < most) out[count] = start;
        count++;
    }
    return count;
}

static BOOL is(const WCHAR *word, const WCHAR *name) {
    while (*word && *word == *name) {
        word++;
        name++;
    }
    return *word == *name;
}

void start(void) {
    WCHAR *args[32] = {0};
    int count = words(GetCommandLineW(), args, 32);
    if (count > 32) count = 32;
    DWORD last = 0;
    if (count < 3) {
        print("usage: ACLTEST.EXE mkdir|write|read PATH | move FROM TO ...\n");
        ExitProcess(2);
    }
    log_file = CreateFileW(L"C:\\Users\\Public\\acltest.log", GENERIC_WRITE, FILE_SHARE_READ, NULL, OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    if (log_file != INVALID_HANDLE_VALUE) SetFilePointer(log_file, 0, NULL, FILE_END);
    for (int at = 1; at + 1 < count; at += 2) {
        WCHAR *command = args[at], *path = args[at + 1];
        DWORD code;
        if (is(command, L"mkdir")) {
            PSECURITY_DESCRIPTOR descriptor = NULL;
            if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(L"D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)", 1, &descriptor, NULL)) {
                code = report("sddl", path, FALSE);
            } else {
                SECURITY_ATTRIBUTES attributes = {sizeof attributes, descriptor, FALSE};
                code = report("mkdir", path, CreateDirectoryW(path, &attributes));
                LocalFree(descriptor);
            }
        } else if (is(command, L"write") || is(command, L"read")) {
            BOOL writing = is(command, L"write");
            HANDLE file = CreateFileW(path, writing ? GENERIC_WRITE : GENERIC_READ, FILE_SHARE_READ, NULL,
                                      writing ? CREATE_ALWAYS : OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
            if (file != INVALID_HANDLE_VALUE && writing) {
                DWORD written;
                WriteFile(file, "otw", 3, &written, NULL);
            }
            code = report(writing ? "write" : "read", path, file != INVALID_HANDLE_VALUE);
            if (file != INVALID_HANDLE_VALUE) CloseHandle(file);
        } else if (is(command, L"move") && at + 2 < count) {
            code = report("move", path, MoveFileExW(path, args[at + 2], MOVEFILE_REPLACE_EXISTING));
            at++;
        } else {
            print("unknown command\n");
            ExitProcess(2);
        }
        if (code) last = code;
    }
    if (log_file != INVALID_HANDLE_VALUE) CloseHandle(log_file);
    ExitProcess(last);
}
