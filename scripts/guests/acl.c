/* ACLTEST.EXE (64-bit): makes folders and files as an elevated installer
 * or updater does, and tries what a standard user's program may do with
 * them, to check that a folder's DACL holds across restarts and renames
 * (#536); shows descriptors as icacls would, grants and labels as
 * installers and sandboxes set them (#452).
 *
 *   ACLTEST.EXE mkdir PATH       CreateDirectoryW with the descriptor
 *                                D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)
 *   ACLTEST.EXE md PATH          CreateDirectoryW, no descriptor
 *   ACLTEST.EXE write PATH       CreateFileW(CREATE_ALWAYS, GENERIC_WRITE)
 *   ACLTEST.EXE read PATH        CreateFileW(OPEN_EXISTING, GENERIC_READ)
 *   ACLTEST.EXE move FROM TO     MoveFileExW(MOVEFILE_REPLACE_EXISTING)
 *   ACLTEST.EXE sd PATH          GetNamedSecurityInfoW (owner, DACL, label)
 *                                printed as SDDL: "sd PATH: O:..D:..S:.."
 *   ACLTEST.EXE keysd SUBKEY     the same for HKEY_CURRENT_USER\SUBKEY
 *   ACLTEST.EXE grant PATH       as NSIS's AccessControl plug-in grants a
 *                                folder: its DACL (GetNamedSecurityInfoW),
 *                                BUILTIN\Users' modify right inherited by
 *                                all below (SetEntriesInAclW), set back
 *                                (SetNamedSecurityInfoW)
 *   ACLTEST.EXE lowlabel PATH    SetNamedSecurityInfoW with
 *                                LABEL_SECURITY_INFORMATION:
 *                                S:(ML;OICI;NW;;;LW), as a browser labels
 *                                its sandbox's folder
 *   ACLTEST.EXE ntcreate PATH    NtCreateFile(FILE_CREATE) with
 *                                OBJECT_ATTRIBUTES.SecurityDescriptor
 *                                D:P(A;;FA;;;SY)(A;;FA;;;BA)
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
__declspec(dllimport) BOOL WINAPI ConvertSecurityDescriptorToStringSecurityDescriptorW(PSECURITY_DESCRIPTOR descriptor, DWORD revision,
                                                                                    SECURITY_INFORMATION information, LPWSTR *text,
                                                                                    ULONG *length);
__declspec(dllimport) DWORD WINAPI GetNamedSecurityInfoW(LPCWSTR name, int type, SECURITY_INFORMATION information, PSID *owner,
                                                       PSID *group, PACL *dacl, PACL *sacl, PSECURITY_DESCRIPTOR *descriptor);
__declspec(dllimport) DWORD WINAPI SetNamedSecurityInfoW(LPWSTR name, int type, SECURITY_INFORMATION information, PSID owner,
                                                       PSID group, PACL dacl, PACL sacl);

typedef struct {
    DWORD permissions, mode, inheritance;
    struct {
        void *multiple;
        int operation, form, type;
        LPWSTR name;
    } trustee;
} ACCESS_ENTRY;
__declspec(dllimport) DWORD WINAPI SetEntriesInAclW(ULONG count, ACCESS_ENTRY *entries, PACL old, PACL *made);

typedef struct {
    USHORT Length, MaximumLength;
    PWSTR Buffer;
} NT_STRING;
typedef struct {
    ULONG Length;
    HANDLE RootDirectory;
    NT_STRING *ObjectName;
    ULONG Attributes;
    PVOID SecurityDescriptor, SecurityQualityOfService;
} NT_ATTRIBUTES;
typedef struct {
    LONG_PTR Status;
    ULONG_PTR Information;
} NT_IO_STATUS;
__declspec(dllimport) LONG WINAPI NtCreateFile(HANDLE *file, ACCESS_MASK access, NT_ATTRIBUTES *attributes, NT_IO_STATUS *io,
                                               LARGE_INTEGER *size, ULONG file_attributes, ULONG share, ULONG disposition,
                                               ULONG options, PVOID ea, ULONG ea_length);
__declspec(dllimport) ULONG WINAPI RtlNtStatusToDosError(LONG status);

#define FILE_OBJECT 1
#define KEY_OBJECT 4
#define LABEL_INFORMATION 0x10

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
    char buffer[2048];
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

/* GetNamedSecurityInfoW's owner, DACL and label for `name` (of `type`),
 * printed as SDDL after "<what> <shown>: ". The error, or 0. */
static DWORD show(const char *what, const WCHAR *name, const WCHAR *shown, int type) {
    PSECURITY_DESCRIPTOR descriptor = NULL;
    SECURITY_INFORMATION information = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION | LABEL_INFORMATION;
    DWORD code = GetNamedSecurityInfoW(name, type, information, NULL, NULL, NULL, NULL, &descriptor);
    LPWSTR text = NULL;
    if (!code && !ConvertSecurityDescriptorToStringSecurityDescriptorW(descriptor, 1, information, &text, NULL)) code = GetLastError();
    print(what);
    print(" ");
    print_wide(shown);
    if (code) {
        print(": error ");
        print_number(code);
    } else {
        print(": ");
        print_wide(text);
    }
    print("\n");
    if (text) LocalFree(text);
    if (descriptor) LocalFree(descriptor);
    return code;
}

static DWORD report(const char *what, const WCHAR *path, BOOL ok);

/* `head` then `tail` into `out` (512 units at most): the length. */
static int join(WCHAR *out, const WCHAR *head, const WCHAR *tail) {
    int length = 0;
    while (*head && length < 511) out[length++] = *head++;
    while (*tail && length < 511) out[length++] = *tail++;
    out[length] = 0;
    return length;
}

/* The error a Win32 call that returns one gave, reported. */
static DWORD report_code(const char *what, const WCHAR *path, DWORD code) {
    SetLastError(code);
    return report(what, path, code == 0);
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
        print("usage: ACLTEST.EXE mkdir|md|write|read|sd|keysd|grant|lowlabel|ntcreate PATH | move FROM TO ...\n");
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
        } else if (is(command, L"md")) {
            code = report("md", path, CreateDirectoryW(path, NULL));
        } else if (is(command, L"sd")) {
            code = show("sd", path, path, FILE_OBJECT);
        } else if (is(command, L"keysd")) {
            static WCHAR name[512];
            join(name, L"CURRENT_USER\\", path);
            code = show("keysd", name, path, KEY_OBJECT);
        } else if (is(command, L"grant")) {
            PACL old = NULL, made = NULL;
            PSECURITY_DESCRIPTOR descriptor = NULL;
            code = GetNamedSecurityInfoW(path, FILE_OBJECT, DACL_SECURITY_INFORMATION, NULL, NULL, &old, NULL, &descriptor);
            if (!code) {
                /* Modify (FILE_GENERIC_READ|WRITE|EXECUTE|DELETE), GRANT_ACCESS,
                 * SUB_CONTAINERS_AND_OBJECTS_INHERIT, a trustee by name. */
                static ACCESS_ENTRY entry;
                entry.permissions = 0x1301BF;
                entry.mode = 1;
                entry.inheritance = 3;
                entry.trustee.form = 1;
                entry.trustee.name = L"BUILTIN\\Users";
                code = SetEntriesInAclW(1, &entry, old, &made);
            }
            if (!code) code = SetNamedSecurityInfoW(path, FILE_OBJECT, DACL_SECURITY_INFORMATION, NULL, NULL, made, NULL);
            report_code("grant", path, code);
            if (made) LocalFree(made);
            if (descriptor) LocalFree(descriptor);
        } else if (is(command, L"lowlabel")) {
            PSECURITY_DESCRIPTOR descriptor = NULL;
            PACL sacl = NULL;
            BOOL present = FALSE, defaulted = FALSE;
            if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(L"S:(ML;OICI;NW;;;LW)", 1, &descriptor, NULL) ||
                !GetSecurityDescriptorSacl(descriptor, &present, &sacl, &defaulted)) {
                code = report("sddl", path, FALSE);
            } else {
                code = report_code("lowlabel", path, SetNamedSecurityInfoW(path, FILE_OBJECT, LABEL_INFORMATION, NULL, NULL, NULL, sacl));
            }
            if (descriptor) LocalFree(descriptor);
        } else if (is(command, L"ntcreate")) {
            PSECURITY_DESCRIPTOR descriptor = NULL;
            if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(L"D:P(A;;FA;;;SY)(A;;FA;;;BA)", 1, &descriptor, NULL)) {
                code = report("sddl", path, FALSE);
            } else {
                static WCHAR native[512];
                int length = join(native, L"\\??\\", path);
                static NT_STRING name;
                name.Length = (USHORT)(length * 2);
                name.MaximumLength = (USHORT)(length * 2 + 2);
                name.Buffer = native;
                static NT_ATTRIBUTES attributes;
                attributes.Length = sizeof attributes;
                attributes.ObjectName = &name;
                attributes.Attributes = 0x40; /* OBJ_CASE_INSENSITIVE */
                attributes.SecurityDescriptor = descriptor;
                static NT_IO_STATUS io;
                HANDLE file = NULL;
                /* GENERIC_WRITE|SYNCHRONIZE, FILE_CREATE, FILE_SYNCHRONOUS_IO_NONALERT
                 * | FILE_NON_DIRECTORY_FILE. */
                LONG status = NtCreateFile(&file, GENERIC_WRITE | SYNCHRONIZE, &attributes, &io, NULL, FILE_ATTRIBUTE_NORMAL, 0, 2, 0x60, NULL, 0);
                code = report_code("ntcreate", path, status < 0 ? RtlNtStatusToDosError(status) : 0);
                if (status >= 0) CloseHandle(file);
                LocalFree(descriptor);
            }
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
