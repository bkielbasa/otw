/* What Windows gives a named object (event, mutex, semaphore, section)
 * that an elevated process makes, and what a same-user process at Medium
 * integrity with Administrators deny-only (a UAC-filtered token) gets when
 * it opens or creates the same names (#438).
 *
 * The runner's process is elevated (the built-in Administrator, High).
 * It prints its session's BaseNamedObjects directories and its token,
 * makes the objects with no descriptor and with explicit ones, in the
 * session's namespace and in Global\, then acts as other tokens on its
 * thread (ImpersonateLoggedOnUser: named-object access checks use the
 * thread's token):
 *   filtered-same-logon    its own token filtered as UAC filters an
 *                          administrator's (CreateRestrictedToken:
 *                          Administrators deny-only, no privileges;
 *                          Medium): same user, same logon SID;
 *   filtered-no-logon-sid  the same with the logon SID deny-only too;
 *   other-admin-filtered   the real UAC-filtered token of a new local
 *                          administrator (LogonUser): another logon.
 * As each it opens and creates the elevated side's names, makes objects
 * of its own (whose descriptors it prints), and the elevated side then
 * opens those. Output: crates/otw-win32-core/src/win32/security/testdata/
 * namedsec-windows.txt.
 *
 * #441 adds tokens as Chromium's sandbox makes them
 * (sandbox/win/src/restricted_token_utils.cc), and a Low one:
 *   low-same-logon                 filtered-same-logon at Low integrity;
 *   sandbox-same-access            USER_RESTRICTED_SAME_ACCESS: restricting
 *                                  SIDs all of its own (user, groups,
 *                                  logon SID);
 *   sandbox-limited                USER_LIMITED: every group deny-only but
 *                                  Users, Everyone and Interactive (and the
 *                                  logon SID), no privileges, restricting
 *                                  Users, Everyone, RESTRICTED and the
 *                                  logon SID;
 *   sandbox-limited-low            the same at Low integrity;
 *   sandbox-limited-no-logon-sid   USER_LIMITED without the logon SID among
 *                                  the restricting SIDs (what a sandbox
 *                                  gets when TokenLogonSid fails);
 *   sandbox-lockdown-low           USER_LOCKDOWN at Low: user and groups
 *                                  deny-only, restricting only the NULL SID.
 * Each also opens its own objects.
 *
 * #442 adds named pipes: the elevated side makes pipes with no
 * descriptor and with explicit ones and prints their descriptors; each
 * token opens them (CreateFile: read, read/write, write, FILE_READ_DATA|
 * FILE_WRITE_DATA) and makes another instance; each token makes a pipe
 * of its own, which the elevated side then opens.
 *
 * #447 (`namedsec.exe appcontainer`, output testdata/
 * namedsec-appcontainer-windows.txt): AppContainer processes and named
 * pipes. The elevated side makes an AppContainer profile
 * (CreateAppContainerProfile "otw447.appcontainer") and derives a
 * capability's SID (DeriveCapabilitySidsFromName "otw447Capability"),
 * makes pipes with no descriptor and with descriptors granting
 * Everyone, ALL APPLICATION PACKAGES, ALL RESTRICTED APPLICATION
 * PACKAGES, the package, the capability, labelled Low or not, and starts
 * copies of itself (`namedsec.exe child TAG READY GO`, from a folder
 * AppContainers may read) in the AppContainer: real AppContainer
 * processes, as Firefox's and Chromium's brokers start them
 * (CreateProcessAsUser with PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
 * and for a less privileged one PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_
 * PACKAGES_POLICY opt-out), from a UAC-filtered Medium token of the
 * runner's (as an unelevated broker's) or from the elevated one. Each
 * child prints its token, opens the elevated side's pipes and makes
 * another instance of each, makes pipes of its own (a plain name and a
 * `LOCAL\` one) and prints the name and descriptor each got; the
 * elevated side, and the filtered token, then open those by each name.
 *
 * #449 (`namedsec.exe appcontainer-objects`, output testdata/
 * namedsec-appcontainer-objects-windows.txt): the same children, of the
 * package otw449.appcontainer, and events, mutexes, semaphores and
 * sections in Global\ and in the AppContainer's directory, files under
 * C:\otw449 and keys under HKCU\Software\otw449, with descriptors
 * granting Everyone, ALL APPLICATION PACKAGES, the package, a capability,
 * denying each, NULL DACLs, labelled Low, Medium or High or not, and
 * folders and keys with inheritable entries. Each child opens them every
 * way, makes objects of its own (plain, Local\, Global\, with
 * descriptors) and prints the kernel's names of what it opened and made;
 * the elevated side and the filtered token then open those by each name.
 */
#define _WIN32_WINNT 0x0A00
#define NTDDI_VERSION 0x0A000008
#include <windows.h>
#include <sddl.h>
#include <aclapi.h>
#include <lm.h>
#include <userenv.h>
#include <stdio.h>
#include <stdlib.h>

#ifndef PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY
#define PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY ProcThreadAttributeValue(15, FALSE, TRUE, FALSE)
#endif
#ifndef PROCESS_CREATION_ALL_APPLICATION_PACKAGES_OPT_OUT
#define PROCESS_CREATION_ALL_APPLICATION_PACKAGES_OPT_OUT 0x01
#endif

static FILE *out;

static void say(const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    vfprintf(out, fmt, ap);
    va_end(ap);
    fflush(out);
}

static const char *sddl_of(PSECURITY_DESCRIPTOR sd, SECURITY_INFORMATION info) {
    static char buf[4096];
    LPSTR s = NULL;
    if (!ConvertSecurityDescriptorToStringSecurityDescriptorA(sd, SDDL_REVISION_1, info, &s, NULL)) {
        sprintf(buf, "<sddl err %lu>", GetLastError());
        return buf;
    }
    lstrcpynA(buf, s, sizeof buf);
    LocalFree(s);
    return buf;
}

static void print_handle_sd(const char *what, HANDLE h) {
    PSECURITY_DESCRIPTOR sd = NULL;
    SECURITY_INFORMATION info = OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION |
                                DACL_SECURITY_INFORMATION | LABEL_SECURITY_INFORMATION;
    DWORD e = GetSecurityInfo(h, SE_KERNEL_OBJECT, info, NULL, NULL, NULL, NULL, &sd);
    if (e) {
        say("  %s: GetSecurityInfo error %lu\n", what, e);
        return;
    }
    say("  %s: %s\n", what, sddl_of(sd, info));
    LocalFree(sd);
}

static void print_acl(const char *what, PACL acl) {
    SECURITY_DESCRIPTOR sd;
    InitializeSecurityDescriptor(&sd, SECURITY_DESCRIPTOR_REVISION);
    SetSecurityDescriptorDacl(&sd, TRUE, acl, FALSE);
    say("  %s: %s\n", what, sddl_of(&sd, DACL_SECURITY_INFORMATION));
}

static void print_token(const char *what, HANDLE tok) {
    BYTE buf[8192];
    DWORD n;
    say("%s:\n", what);
    if (GetTokenInformation(tok, TokenUser, buf, sizeof buf, &n)) {
        LPSTR s;
        ConvertSidToStringSidA(((TOKEN_USER *)buf)->User.Sid, &s);
        say("  user %s\n", s);
        LocalFree(s);
    }
    if (GetTokenInformation(tok, TokenOwner, buf, sizeof buf, &n)) {
        LPSTR s;
        ConvertSidToStringSidA(((TOKEN_OWNER *)buf)->Owner, &s);
        say("  owner %s\n", s);
        LocalFree(s);
    }
    if (GetTokenInformation(tok, TokenElevationType, buf, sizeof buf, &n))
        say("  elevation type %lu\n", *(DWORD *)buf);
    if (GetTokenInformation(tok, TokenElevation, buf, sizeof buf, &n))
        say("  elevated %lu\n", *(DWORD *)buf);
    if (GetTokenInformation(tok, TokenIntegrityLevel, buf, sizeof buf, &n)) {
        LPSTR s;
        ConvertSidToStringSidA(((TOKEN_MANDATORY_LABEL *)buf)->Label.Sid, &s);
        say("  integrity %s\n", s);
        LocalFree(s);
    }
    if (GetTokenInformation(tok, TokenMandatoryPolicy, buf, sizeof buf, &n))
        say("  mandatory policy %#lx\n", ((TOKEN_MANDATORY_POLICY *)buf)->Policy);
    if (GetTokenInformation(tok, TokenGroups, buf, sizeof buf, &n)) {
        TOKEN_GROUPS *g = (TOKEN_GROUPS *)buf;
        for (DWORD i = 0; i < g->GroupCount; i++) {
            LPSTR s;
            ConvertSidToStringSidA(g->Groups[i].Sid, &s);
            say("  group %s attrs %#lx\n", s, g->Groups[i].Attributes);
            LocalFree(s);
        }
    }
    if (GetTokenInformation(tok, TokenDefaultDacl, buf, sizeof buf, &n))
        print_acl("default DACL", ((TOKEN_DEFAULT_DACL *)buf)->DefaultDacl);
    else
        say("  default DACL: error %lu\n", GetLastError());
}

/* The objects, by kind. */
typedef struct {
    const char *kind;
    HANDLE (*create)(const char *name, SECURITY_ATTRIBUTES *sa);
    HANDLE (*open)(const char *name, DWORD access);
    DWORD all, read, write;
} Kind;

static HANDLE mk_event(const char *n, SECURITY_ATTRIBUTES *sa) { return CreateEventA(sa, TRUE, FALSE, n); }
static HANDLE op_event(const char *n, DWORD a) { return OpenEventA(a, FALSE, n); }
static HANDLE mk_mutex(const char *n, SECURITY_ATTRIBUTES *sa) { return CreateMutexA(sa, FALSE, n); }
static HANDLE op_mutex(const char *n, DWORD a) { return OpenMutexA(a, FALSE, n); }
static HANDLE mk_sem(const char *n, SECURITY_ATTRIBUTES *sa) { return CreateSemaphoreA(sa, 0, 10, n); }
static HANDLE op_sem(const char *n, DWORD a) { return OpenSemaphoreA(a, FALSE, n); }
static HANDLE mk_map(const char *n, SECURITY_ATTRIBUTES *sa) {
    return CreateFileMappingA(INVALID_HANDLE_VALUE, sa, PAGE_READWRITE, 0, 4096, n);
}
static HANDLE op_map(const char *n, DWORD a) { return OpenFileMappingA(a, FALSE, n); }

static const Kind kinds[] = {
    {"event", mk_event, op_event, EVENT_ALL_ACCESS, SYNCHRONIZE, EVENT_MODIFY_STATE},
    {"mutex", mk_mutex, op_mutex, MUTEX_ALL_ACCESS, SYNCHRONIZE, MUTEX_MODIFY_STATE},
    {"semaphore", mk_sem, op_sem, SEMAPHORE_ALL_ACCESS, SYNCHRONIZE, SEMAPHORE_MODIFY_STATE},
    {"mapping", mk_map, op_map, FILE_MAP_ALL_ACCESS, FILE_MAP_READ, FILE_MAP_WRITE},
};

/* Descriptors the elevated side makes objects with: none, then explicit. */
static const struct { const char *tag, *sddl; } variants[] = {
    {"nosa", NULL},
    {"global-nosa", NULL},
    {"everyone", "D:(A;;GA;;;WD)"},
    {"nulldacl", "D:NO_ACCESS_CONTROL"},
    {"everyone-hi", "D:(A;;GA;;;WD)S:(ML;;NW;;;HI)"},
    {"everyone-hi-nr", "D:(A;;GA;;;WD)S:(ML;;NWNR;;;HI)"},
};
#define NVARIANTS (sizeof variants / sizeof variants[0])
#define NKINDS (sizeof kinds / sizeof kinds[0])

static void name_of(char *buf, const char *who, const Kind *k, const char *tag) {
    sprintf(buf, "%sotw438_%s_%s_%s", strncmp(tag, "global", 6) ? "" : "Global\\", who, k->kind, tag);
}

static void report(const char *what, HANDLE h) {
    DWORD e = GetLastError();
    if (h) {
        say("    %s: ok%s\n", what, e == ERROR_ALREADY_EXISTS ? " (ERROR_ALREADY_EXISTS)" : "");
        CloseHandle(h);
    } else {
        say("    %s: fails, error %lu\n", what, e);
    }
}

/* Open and create the objects `who` made, every way. */
static void try_all(const char *who) {
    for (size_t v = 0; v < NVARIANTS; v++) {
        for (size_t i = 0; i < NKINDS; i++) {
            const Kind *k = &kinds[i];
            char name[128];
            name_of(name, who, k, variants[v].tag);
            say("  %s:\n", name);
            SetLastError(0);
            report("open all-access", k->open(name, k->all));
            SetLastError(0);
            report("open read/sync", k->open(name, k->read));
            SetLastError(0);
            report("open modify/write", k->open(name, k->write));
            SetLastError(0);
            report("create (no SA)", k->create(name, NULL));
        }
    }
}

static void make_all(const char *who, BOOL all_variants) {
    for (size_t v = 0; v < (all_variants ? NVARIANTS : 1); v++) {
        SECURITY_ATTRIBUTES sa = {sizeof sa, NULL, FALSE};
        SECURITY_ATTRIBUTES *psa = NULL;
        if (variants[v].sddl) {
            if (!ConvertStringSecurityDescriptorToSecurityDescriptorA(variants[v].sddl, SDDL_REVISION_1,
                                                                      &sa.lpSecurityDescriptor, NULL)) {
                say("  bad sddl %s: %lu\n", variants[v].sddl, GetLastError());
                continue;
            }
            psa = &sa;
        }
        for (size_t i = 0; i < NKINDS; i++) {
            char name[128];
            name_of(name, who, &kinds[i], variants[v].tag);
            HANDLE h = kinds[i].create(name, psa);
            if (!h) {
                say("  %s: create fails, error %lu\n", name, GetLastError());
                continue;
            }
            print_handle_sd(name, h);
        }
    }
}

static BOOL enable_priv(const char *name) {
    HANDLE tok;
    TOKEN_PRIVILEGES tp = {1};
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &tok))
        return FALSE;
    LookupPrivilegeValueA(NULL, name, &tp.Privileges[0].Luid);
    tp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
    AdjustTokenPrivileges(tok, FALSE, &tp, 0, NULL, NULL);
    DWORD e = GetLastError();
    CloseHandle(tok);
    return e == ERROR_SUCCESS;
}

static void print_restricting(HANDLE tok);

/* Named pipes (#442). */
static const struct { const char *tag, *sddl; } pipe_variants[] = {
    {"nosa", NULL},
    {"everyone", "D:(A;;GA;;;WD)"},
    {"everyone-low", "D:(A;;GA;;;WD)S:(ML;;NW;;;LW)"},
};
#define NPIPES (sizeof pipe_variants / sizeof pipe_variants[0])
static HANDLE pipe_server[NPIPES];
static OVERLAPPED pipe_wait[NPIPES];

static void pipe_name_of(char *buf, const char *who, const char *tag) {
    sprintf(buf, "\\\\.\\pipe\\otw442_%s_%s", who, tag);
}

/* Put an instance back to listening: DisconnectNamedPipe, then an
 * overlapped ConnectNamedPipe (handle operations: no access check). */
static void relisten(HANDLE server, OVERLAPPED *ov) {
    DisconnectNamedPipe(server);
    ResetEvent(ov->hEvent);
    ConnectNamedPipe(server, ov);
}

static HANDLE make_pipe(const char *name, SECURITY_ATTRIBUTES *sa, DWORD flags) {
    return CreateNamedPipeA(name, PIPE_ACCESS_DUPLEX | flags, PIPE_TYPE_BYTE | PIPE_WAIT, PIPE_UNLIMITED_INSTANCES, 4096, 4096, 0, sa);
}

static void make_pipes(void) {
    for (size_t v = 0; v < NPIPES; v++) {
        SECURITY_ATTRIBUTES sa = {sizeof sa, NULL, FALSE};
        SECURITY_ATTRIBUTES *psa = NULL;
        if (pipe_variants[v].sddl) {
            ConvertStringSecurityDescriptorToSecurityDescriptorA(pipe_variants[v].sddl, SDDL_REVISION_1, &sa.lpSecurityDescriptor, NULL);
            psa = &sa;
        }
        char name[128];
        pipe_name_of(name, "elev", pipe_variants[v].tag);
        HANDLE h = make_pipe(name, psa, FILE_FLAG_OVERLAPPED);
        if (h == INVALID_HANDLE_VALUE) {
            say("  %s: CreateNamedPipe fails, error %lu\n", name, GetLastError());
            pipe_server[v] = NULL;
            continue;
        }
        print_handle_sd(name, h);
        pipe_server[v] = h;
        pipe_wait[v].hEvent = CreateEventA(NULL, TRUE, FALSE, NULL);
        ConnectNamedPipe(h, &pipe_wait[v]);
    }
}

static const struct { const char *what; DWORD access; } pipe_access[] = {
    {"open read", GENERIC_READ},
    {"open read/write", GENERIC_READ | GENERIC_WRITE},
    {"open write", GENERIC_WRITE},
    {"open read-data/write-data", FILE_READ_DATA | FILE_WRITE_DATA | SYNCHRONIZE},
};

/* Open the elevated side's pipes every way, as whoever this thread is. */
static void open_elev_pipes(void) {
    for (size_t v = 0; v < NPIPES; v++) {
        if (!pipe_server[v])
            continue;
        char name[128];
        pipe_name_of(name, "elev", pipe_variants[v].tag);
        say("  %s:\n", name);
        for (size_t a = 0; a < sizeof pipe_access / sizeof pipe_access[0]; a++) {
            SetLastError(0);
            HANDLE h = CreateFileA(name, pipe_access[a].access, 0, NULL, OPEN_EXISTING, 0, NULL);
            DWORD e = GetLastError();
            if (h != INVALID_HANDLE_VALUE) {
                say("    %s: ok\n", pipe_access[a].what);
                CloseHandle(h);
                relisten(pipe_server[v], &pipe_wait[v]);
            } else {
                say("    %s: fails, error %lu\n", pipe_access[a].what, e);
            }
        }
        SetLastError(0);
        HANDLE h = make_pipe(name, NULL, 0);
        DWORD e = GetLastError();
        if (h != INVALID_HANDLE_VALUE) {
            say("    create instance (no SA): ok\n");
            CloseHandle(h);
        } else {
            say("    create instance (no SA): fails, error %lu\n", e);
        }
    }
}

static HANDLE own_pipe;

/* As `tag` (impersonating): the elevated side's pipes, and one of its own. */
static void pipes_as(const char *tag) {
    say("pipes, as %s:\n", tag);
    open_elev_pipes();
    char who[64], name[160];
    sprintf(who, "as-%s", tag);
    pipe_name_of(name, who, "nosa");
    own_pipe = make_pipe(name, NULL, 0);
    if (own_pipe == INVALID_HANDLE_VALUE) {
        say("  %s: CreateNamedPipe fails, error %lu\n", name, GetLastError());
        own_pipe = NULL;
    } else {
        print_handle_sd(name, own_pipe);
    }
}

/* The elevated side (no longer impersonating) opens `tag`'s pipe. */
static void own_pipe_from_elevated(const char *tag) {
    if (!own_pipe)
        return;
    char who[64], name[160];
    sprintf(who, "as-%s", tag);
    pipe_name_of(name, who, "nosa");
    say("its pipe, from the elevated side:\n  %s:\n", name);
    SetLastError(0);
    HANDLE h = CreateFileA(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    DWORD e = GetLastError();
    if (h != INVALID_HANDLE_VALUE) {
        say("    open read/write: ok\n");
        CloseHandle(h);
    } else {
        say("    open read/write: fails, error %lu\n", e);
    }
    CloseHandle(own_pipe);
    own_pipe = NULL;
}

/* Act as `token` on this thread: open and create the elevated side's
 * objects, make objects of its own, then open those as the elevated side. */
static void as_token(HANDLE token, const char *tag) {
    say("\n== as %s (impersonating) ==\n", tag);
    if (!ImpersonateLoggedOnUser(token)) {
        say("ImpersonateLoggedOnUser error %lu\n", GetLastError());
        return;
    }
    HANDLE eff;
    if (OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, TRUE, &eff)) {
        print_token("effective token", eff);
        print_restricting(eff);
        CloseHandle(eff);
    } else {
        say("OpenThreadToken error %lu\n", GetLastError());
    }
    say("the elevated side's objects, as %s:\n", tag);
    try_all("elev");
    char who[64];
    sprintf(who, "as-%s", tag);
    say("its own objects (no SA):\n");
    for (size_t v = 0; v < 2; v++) {
        for (size_t i = 0; i < NKINDS; i++) {
            char name[160];
            name_of(name, who, &kinds[i], variants[v].tag);
            HANDLE h = kinds[i].create(name, NULL);
            if (!h) {
                say("  %s: create fails, error %lu\n", name, GetLastError());
                continue;
            }
            print_handle_sd(name, h);
            /* Kept open: the elevated side opens them below. */
        }
    }
    say("its own objects, opened by itself:\n");
    for (size_t v = 0; v < 2; v++) {
        for (size_t i = 0; i < NKINDS; i++) {
            char name[160];
            name_of(name, who, &kinds[i], variants[v].tag);
            SetLastError(0);
            HANDLE h = kinds[i].open(name, kinds[i].all);
            DWORD e = GetLastError();
            if (h) {
                say("  %s: open all-access: ok\n", name);
                CloseHandle(h);
            } else {
                say("  %s: open all-access: fails, error %lu\n", name, e);
            }
        }
    }
    pipes_as(tag);
    RevertToSelf();
    say("its objects, from the elevated side:\n");
    for (size_t v = 0; v < 2; v++) {
        for (size_t i = 0; i < NKINDS; i++) {
            char name[160];
            name_of(name, who, &kinds[i], variants[v].tag);
            say("  %s:\n", name);
            SetLastError(0);
            report("open all-access", kinds[i].open(name, kinds[i].all));
            SetLastError(0);
            report("create (no SA)", kinds[i].create(name, NULL));
        }
    }
    own_pipe_from_elevated(tag);
}

typedef LONG(NTAPI *NtOpenDirectoryObject_t)(HANDLE *, ACCESS_MASK, void *);
typedef struct { USHORT Length, MaximumLength; PWSTR Buffer; } USTR;
typedef struct { ULONG Length; HANDLE RootDirectory; USTR *ObjectName; ULONG Attributes; PVOID SD, QoS; } OATTR;

static void print_directory(const WCHAR *path) {
    NtOpenDirectoryObject_t open = (NtOpenDirectoryObject_t)GetProcAddress(GetModuleHandleA("ntdll"), "NtOpenDirectoryObject");
    USTR u = {(USHORT)(wcslen(path) * 2), (USHORT)(wcslen(path) * 2 + 2), (PWSTR)path};
    OATTR oa = {sizeof oa, NULL, &u, 0x40 /* OBJ_CASE_INSENSITIVE */, NULL, NULL};
    HANDLE dir;
    LONG st = open(&dir, READ_CONTROL, &oa);
    if (st) {
        say("directory %ls: NtOpenDirectoryObject %#lx\n", path, st);
        return;
    }
    char what[256];
    sprintf(what, "directory %ls", path);
    print_handle_sd(what, dir);
    CloseHandle(dir);
}

static HANDLE filtered_from_own(BOOL no_logon_sid) {
    HANDLE self, restricted;
    OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &self);
    BYTE admins[SECURITY_MAX_SID_SIZE];
    DWORD size = sizeof admins;
    CreateWellKnownSid(WinBuiltinAdministratorsSid, NULL, admins, &size);
    SID_AND_ATTRIBUTES disable[2] = {{admins, 0}, {NULL, 0}};
    DWORD ndisable = 1;
    BYTE gbuf[8192];
    DWORD n;
    if (no_logon_sid && GetTokenInformation(self, TokenGroups, gbuf, sizeof gbuf, &n)) {
        TOKEN_GROUPS *g = (TOKEN_GROUPS *)gbuf;
        for (DWORD i = 0; i < g->GroupCount; i++)
            if (g->Groups[i].Attributes & SE_GROUP_LOGON_ID)
                disable[ndisable++].Sid = g->Groups[i].Sid;
    }
    if (!CreateRestrictedToken(self, DISABLE_MAX_PRIVILEGE, ndisable, disable, 0, NULL, 0, NULL, &restricted)) {
        say("CreateRestrictedToken error %lu\n", GetLastError());
        return NULL;
    }
    PSID medium;
    ConvertStringSidToSidA("S-1-16-8192", &medium);
    TOKEN_MANDATORY_LABEL tml = {{medium, SE_GROUP_INTEGRITY}};
    if (!SetTokenInformation(restricted, TokenIntegrityLevel, &tml, sizeof tml + GetLengthSid(medium)))
        say("set integrity error %lu\n", GetLastError());
    return restricted;
}

enum { SAME_ACCESS, LIMITED, LIMITED_NO_LOGON, LOCKDOWN };

/* A token as Chromium's sandbox makes it from this process's (#441). */
static HANDLE sandboxed(int level, const char *integrity) {
    HANDLE self, restricted;
    OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &self);
    static BYTE gbuf[8192], ubuf[512];
    DWORD n;
    GetTokenInformation(self, TokenGroups, gbuf, sizeof gbuf, &n);
    GetTokenInformation(self, TokenUser, ubuf, sizeof ubuf, &n);
    TOKEN_GROUPS *g = (TOKEN_GROUPS *)gbuf;
    PSID user = ((TOKEN_USER *)ubuf)->User.Sid;
    PSID logon = NULL;
    for (DWORD i = 0; i < g->GroupCount; i++)
        if (g->Groups[i].Attributes & SE_GROUP_LOGON_ID)
            logon = g->Groups[i].Sid;
    PSID users, world, interactive, restricted_code, null_sid;
    ConvertStringSidToSidA("S-1-5-32-545", &users);
    ConvertStringSidToSidA("S-1-1-0", &world);
    ConvertStringSidToSidA("S-1-5-4", &interactive);
    ConvertStringSidToSidA("S-1-5-12", &restricted_code);
    ConvertStringSidToSidA("S-1-0-0", &null_sid);
    SID_AND_ATTRIBUTES deny[64], rsids[64];
    DWORD ndeny = 0, nrestrict = 0;
    if (level == LOCKDOWN)
        deny[ndeny++].Sid = user;
    if (level != SAME_ACCESS) {
        /* AddAllSidsForDenyOnly: every group but the integrity level, the
         * logon SID and the exceptions. */
        for (DWORD i = 0; i < g->GroupCount; i++) {
            DWORD at = g->Groups[i].Attributes;
            PSID s = g->Groups[i].Sid;
            if (at & (SE_GROUP_INTEGRITY | SE_GROUP_LOGON_ID))
                continue;
            if (level != LOCKDOWN && (EqualSid(s, users) || EqualSid(s, world) || EqualSid(s, interactive)))
                continue;
            deny[ndeny++].Sid = s;
        }
    }
    switch (level) {
    case SAME_ACCESS:
        rsids[nrestrict++].Sid = user;
        for (DWORD i = 0; i < g->GroupCount; i++)
            if (!(g->Groups[i].Attributes & SE_GROUP_INTEGRITY))
                rsids[nrestrict++].Sid = g->Groups[i].Sid;
        break;
    case LIMITED:
    case LIMITED_NO_LOGON:
        rsids[nrestrict++].Sid = users;
        rsids[nrestrict++].Sid = world;
        rsids[nrestrict++].Sid = restricted_code;
        if (level == LIMITED && logon)
            rsids[nrestrict++].Sid = logon;
        break;
    case LOCKDOWN:
        rsids[nrestrict++].Sid = null_sid;
        break;
    }
    for (DWORD i = 0; i < ndeny; i++)
        deny[i].Attributes = 0;
    for (DWORD i = 0; i < nrestrict; i++)
        rsids[i].Attributes = 0;
    DWORD flags = level == SAME_ACCESS ? 0 : DISABLE_MAX_PRIVILEGE;
    if (!CreateRestrictedToken(self, flags, ndeny, deny, 0, NULL, nrestrict, rsids, &restricted)) {
        say("CreateRestrictedToken error %lu\n", GetLastError());
        return NULL;
    }
    PSID il;
    ConvertStringSidToSidA(integrity, &il);
    TOKEN_MANDATORY_LABEL tml = {{il, SE_GROUP_INTEGRITY}};
    if (!SetTokenInformation(restricted, TokenIntegrityLevel, &tml, sizeof tml + GetLengthSid(il)))
        say("set integrity error %lu\n", GetLastError());
    return restricted;
}

static void print_restricting(HANDLE tok) {
    BYTE buf[8192];
    DWORD n;
    if (!GetTokenInformation(tok, TokenRestrictedSids, buf, sizeof buf, &n)) {
        say("  restricting SIDs: error %lu\n", GetLastError());
        return;
    }
    TOKEN_GROUPS *g = (TOKEN_GROUPS *)buf;
    for (DWORD i = 0; i < g->GroupCount; i++) {
        LPSTR s;
        ConvertSidToStringSidA(g->Groups[i].Sid, &s);
        say("  restricting %s attrs %#lx\n", s, g->Groups[i].Attributes);
        LocalFree(s);
    }
    if (GetTokenInformation(tok, TokenLogonSid, buf, sizeof buf, &n)) {
        LPSTR s;
        ConvertSidToStringSidA(((TOKEN_GROUPS *)buf)->Groups[0].Sid, &s);
        say("  TokenLogonSid %s\n", s);
        LocalFree(s);
    } else {
        say("  TokenLogonSid: error %lu\n", GetLastError());
    }
}

/* ---- #447: AppContainer processes and named pipes ---- */

static const WCHAR AC_NAME[] = L"otw447.appcontainer";
static const WCHAR CAP_NAME[] = L"otw447Capability";
static PSID ac_sid, cap_sid;
static char ac_text[200], cap_text[200];
static DWORD session_id;

/* The elevated side's pipes for #447: tag, SDDL ("%P": the package's
 * SID, "%C": the capability's). */
static const struct { const char *tag, *sddl; } ac_pipes[] = {
    {"nosa", NULL},
    {"everyone", "D:(A;;GA;;;WD)"},
    {"everyone-low", "D:(A;;GA;;;WD)S:(ML;;NW;;;LW)"},
    {"acp", "D:(A;;GA;;;WD)(A;;GA;;;AC)"},
    {"acp-low", "D:(A;;GA;;;WD)(A;;GA;;;AC)S:(ML;;NW;;;LW)"},
    {"acp-read-low", "D:(A;;GA;;;WD)(A;;GR;;;AC)S:(ML;;NW;;;LW)"},
    {"acp-no-user-low", "D:(A;;GA;;;BA)(A;;GA;;;SY)(A;;GA;;;AC)S:(ML;;NW;;;LW)"},
    {"arap-low", "D:(A;;GA;;;WD)(A;;GA;;;S-1-15-2-2)S:(ML;;NW;;;LW)"},
    {"package-low", "D:(A;;GA;;;WD)(A;;GA;;;%P)S:(ML;;NW;;;LW)"},
    {"capability-low", "D:(A;;GA;;;WD)(A;;GA;;;%C)S:(ML;;NW;;;LW)"},
    {"deny-package-low", "D:(D;;GW;;;%P)(A;;GA;;;WD)(A;;GA;;;AC)S:(ML;;NW;;;LW)"},
    {"nulldacl", "D:NO_ACCESS_CONTROL"},
    {"nulldacl-low", "D:NO_ACCESS_CONTROLS:(ML;;NW;;;LW)"},
};
#define NACPIPES (sizeof ac_pipes / sizeof ac_pipes[0])
#define AC_INSTANCES 24

static void ac_pipe_name(char *buf, const char *tag) {
    sprintf(buf, "\\\\.\\pipe\\otw447_elev_%s", tag);
}

static void expand_sddl(char *out_buf, const char *sddl) {
    char *o = out_buf;
    for (const char *s = sddl; *s; s++) {
        if (s[0] == '%' && (s[1] == 'P' || s[1] == 'C')) {
            const char *t = s[1] == 'P' ? ac_text : cap_text;
            strcpy(o, t);
            o += strlen(t);
            s++;
        } else {
            *o++ = *s;
        }
    }
    *o = 0;
}

static void make_ac_pipes(void) {
    for (size_t v = 0; v < NACPIPES; v++) {
        SECURITY_ATTRIBUTES sa = {sizeof sa, NULL, FALSE};
        SECURITY_ATTRIBUTES *psa = NULL;
        if (ac_pipes[v].sddl) {
            char sddl[1024];
            expand_sddl(sddl, ac_pipes[v].sddl);
            if (!ConvertStringSecurityDescriptorToSecurityDescriptorA(sddl, SDDL_REVISION_1, &sa.lpSecurityDescriptor, NULL)) {
                say("  bad sddl %s: %lu\n", sddl, GetLastError());
                continue;
            }
            psa = &sa;
        }
        char name[128];
        ac_pipe_name(name, ac_pipes[v].tag);
        /* Many listening instances: each client that connects takes one. */
        for (int i = 0; i < AC_INSTANCES; i++) {
            HANDLE h = make_pipe(name, psa, 0);
            if (h == INVALID_HANDLE_VALUE) {
                say("  %s: CreateNamedPipe (instance %d) fails, error %lu\n", name, i, GetLastError());
                break;
            }
            if (i == 0)
                print_handle_sd(name, h);
        }
    }
}

static void say_open(const char *what, const char *name, DWORD access) {
    SetLastError(0);
    HANDLE h = CreateFileA(name, access, 0, NULL, OPEN_EXISTING, 0, NULL);
    DWORD e = GetLastError();
    if (h != INVALID_HANDLE_VALUE) {
        say("    %s: ok\n", what);
        CloseHandle(h);
    } else {
        say("    %s: fails, error %lu\n", what, e);
    }
}

static void print_pipe_name(HANDLE h) {
    BYTE buf[2048];
    FILE_NAME_INFO *fi = (FILE_NAME_INFO *)buf;
    if (GetFileInformationByHandleEx(h, FileNameInfo, fi, sizeof buf - 2)) {
        fi->FileName[fi->FileNameLength / 2] = 0;
        say("    its name: %ls\n", fi->FileName);
    } else {
        say("    its name: error %lu\n", GetLastError());
    }
}

static void print_app_container(HANDLE tok) {
    BYTE buf[8192];
    DWORD n;
    if (GetTokenInformation(tok, TokenIsAppContainer, buf, sizeof buf, &n))
        say("  is AppContainer %lu\n", *(DWORD *)buf);
    if (GetTokenInformation(tok, TokenAppContainerSid, buf, sizeof buf, &n) && ((TOKEN_APPCONTAINER_INFORMATION *)buf)->TokenAppContainer) {
        LPSTR s;
        ConvertSidToStringSidA(((TOKEN_APPCONTAINER_INFORMATION *)buf)->TokenAppContainer, &s);
        say("  package %s\n", s);
        LocalFree(s);
    }
    if (GetTokenInformation(tok, TokenAppContainerNumber, buf, sizeof buf, &n))
        say("  AppContainer number %lu\n", *(DWORD *)buf);
    if (GetTokenInformation(tok, TokenCapabilities, buf, sizeof buf, &n)) {
        TOKEN_GROUPS *g = (TOKEN_GROUPS *)buf;
        for (DWORD i = 0; i < g->GroupCount; i++) {
            LPSTR s;
            ConvertSidToStringSidA(g->Groups[i].Sid, &s);
            say("  capability %s attrs %#lx\n", s, g->Groups[i].Attributes);
            LocalFree(s);
        }
    }
}

/* In the AppContainer: the elevated side's pipes, then pipes of its own,
 * kept open (listening) until the parent says go. */
static int child_main(int argc, char **argv) {
    if (argc < 5)
        return 2;
    const char *tag = argv[2];
    HANDLE ready = (HANDLE)(ULONG_PTR)_strtoui64(argv[3], NULL, 10);
    HANDLE go = (HANDLE)(ULONG_PTR)_strtoui64(argv[4], NULL, 10);
    HANDLE tok;
    if (OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &tok)) {
        print_token("its token", tok);
        print_app_container(tok);
        CloseHandle(tok);
    }
    say("the elevated side's pipes, as %s:\n", tag);
    for (size_t v = 0; v < NACPIPES; v++) {
        char name[128];
        ac_pipe_name(name, ac_pipes[v].tag);
        say("  %s:\n", name);
        for (size_t a = 0; a < sizeof pipe_access / sizeof pipe_access[0]; a++)
            say_open(pipe_access[a].what, name, pipe_access[a].access);
        SetLastError(0);
        HANDLE h = make_pipe(name, NULL, 0);
        DWORD e = GetLastError();
        if (h != INVALID_HANDLE_VALUE) {
            say("    create instance (no SA): ok\n");
            CloseHandle(h);
        } else {
            say("    create instance (no SA): fails, error %lu\n", e);
        }
    }
    say("its own pipes:\n");
    static const char *kinds_of[] = {"\\\\.\\pipe\\otw447_%s_plain", "\\\\.\\pipe\\LOCAL\\otw447_%s_local"};
    HANDLE keep[2][12] = {0};
    for (int k = 0; k < 2; k++) {
        char name[256];
        sprintf(name, kinds_of[k], tag);
        say("  %s:\n", name);
        SetLastError(0);
        HANDLE h = make_pipe(name, NULL, 0);
        if (h == INVALID_HANDLE_VALUE) {
            say("    CreateNamedPipe fails, error %lu\n", GetLastError());
            continue;
        }
        keep[k][0] = h;
        print_pipe_name(h);
        print_handle_sd("    its descriptor", h);
        for (int i = 1; i < 12; i++) {
            SetLastError(0);
            h = make_pipe(name, NULL, 0);
            if (h == INVALID_HANDLE_VALUE) {
                say("    another instance: fails, error %lu\n", GetLastError());
                break;
            }
            keep[k][i] = h;
        }
        say_open("open read/write, by itself", name, GENERIC_READ | GENERIC_WRITE);
    }
    SetEvent(ready);
    WaitForSingleObject(go, 120000);
    for (int k = 0; k < 2; k++)
        for (int i = 0; i < 12; i++)
            if (keep[k][i])
                CloseHandle(keep[k][i]);
    return 0;
}

/* The child's pipes, by each name, as whoever this thread is. */
static void open_child_pipes(const char *tag) {
    char names[6][400];
    sprintf(names[0], "\\\\.\\pipe\\otw447_%s_plain", tag);
    sprintf(names[1], "\\\\.\\pipe\\otw447_%s_local", tag);
    sprintf(names[2], "\\\\.\\pipe\\LOCAL\\otw447_%s_local", tag);
    sprintf(names[3], "\\\\.\\pipe\\Sessions\\%lu\\AppContainerNamedObjects\\%s\\otw447_%s_local", session_id, ac_text, tag);
    sprintf(names[4], "\\\\.\\pipe\\Sessions\\%lu\\AppContainerNamedObjects\\%s\\otw447_%s_plain", session_id, ac_text, tag);
    sprintf(names[5], "\\\\.\\pipe\\LOCAL\\otw447_%s_plain", tag);
    for (int i = 0; i < 6; i++) {
        say("  %s:\n", names[i]);
        say_open("open read/write", names[i], GENERIC_READ | GENERIC_WRITE);
    }
}

static char child_exe[MAX_PATH];
/* What run_child starts the copy with, and what the parent does once the
 * child is ready (the #447 mode: its pipes; #449: its objects). */
static const char *child_verb = "child";
static const char *cap_label = "capability otw447Capability";
static const char *child_things = "pipes";
static void (*child_opens)(const char *tag) = open_child_pipes;
/* What the parent does once the child has started, before it goes on (its
 * AppContainer's object directory is there while it runs): NULL for none. */
static void (*child_started)(const char *tag) = NULL;

static void run_child(const char *tag, BOOL lpac, BOOL with_cap, HANDLE base, HANDLE filtered) {
    say("\n== child %s (%s, %s, from the %s token) ==\n", tag, lpac ? "LPAC" : "AppContainer",
        with_cap ? cap_label : "no capabilities", base ? "filtered Medium" : "elevated");
    SECURITY_ATTRIBUTES isa = {sizeof isa, NULL, TRUE};
    HANDLE ready = CreateEventA(&isa, TRUE, FALSE, NULL), go = CreateEventA(&isa, TRUE, FALSE, NULL);
    HANDLE started_ev = CreateEventA(&isa, TRUE, FALSE, NULL), carry_on = CreateEventA(&isa, TRUE, FALSE, NULL);
    SECURITY_CAPABILITIES sc = {0};
    SID_AND_ATTRIBUTES caps[1] = {{cap_sid, SE_GROUP_ENABLED}};
    sc.AppContainerSid = ac_sid;
    if (with_cap) {
        sc.Capabilities = caps;
        sc.CapabilityCount = 1;
    }
    DWORD policy = PROCESS_CREATION_ALL_APPLICATION_PACKAGES_OPT_OUT;
    SIZE_T size = 0;
    InitializeProcThreadAttributeList(NULL, 2, 0, &size);
    LPPROC_THREAD_ATTRIBUTE_LIST list = (LPPROC_THREAD_ATTRIBUTE_LIST)HeapAlloc(GetProcessHeap(), 0, size);
    InitializeProcThreadAttributeList(list, 2, 0, &size);
    if (!UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &sc, sizeof sc, NULL, NULL))
        say("UpdateProcThreadAttribute (capabilities) error %lu\n", GetLastError());
    if (lpac && !UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY, &policy, sizeof policy, NULL, NULL))
        say("UpdateProcThreadAttribute (LPAC) error %lu\n", GetLastError());
    STARTUPINFOEXA si;
    ZeroMemory(&si, sizeof si);
    si.StartupInfo.cb = sizeof si;
    si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    HANDLE std_out = GetStdHandle(STD_OUTPUT_HANDLE);
    SetHandleInformation(std_out, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
    si.StartupInfo.hStdOutput = std_out;
    si.StartupInfo.hStdError = std_out;
    si.StartupInfo.hStdInput = NULL;
    si.lpAttributeList = list;
    char cmd[1024];
    sprintf(cmd, "\"%s\" %s %s %llu %llu %llu %llu", child_exe, child_verb, tag, (unsigned long long)(ULONG_PTR)ready, (unsigned long long)(ULONG_PTR)go,
            (unsigned long long)(ULONG_PTR)started_ev, (unsigned long long)(ULONG_PTR)carry_on);
    PROCESS_INFORMATION pi;
    char dir[MAX_PATH];
    lstrcpynA(dir, child_exe, sizeof dir);
    *strrchr(dir, '\\') = 0;
    BOOL started = base ? CreateProcessAsUserA(base, NULL, cmd, NULL, NULL, TRUE, EXTENDED_STARTUPINFO_PRESENT, NULL, dir, &si.StartupInfo, &pi)
                        : CreateProcessA(NULL, cmd, NULL, NULL, TRUE, EXTENDED_STARTUPINFO_PRESENT, NULL, dir, &si.StartupInfo, &pi);
    DeleteProcThreadAttributeList(list);
    if (!started) {
        say("CreateProcess error %lu\n", GetLastError());
        return;
    }
    if (child_started) {
        HANDLE first[2] = {started_ev, pi.hProcess};
        if (WaitForMultipleObjects(2, first, FALSE, 60000) == WAIT_OBJECT_0)
            child_started(tag);
        SetEvent(carry_on);
    }
    HANDLE both[2] = {ready, pi.hProcess};
    DWORD w = WaitForMultipleObjects(2, both, FALSE, 120000);
    if (w == WAIT_OBJECT_0) {
        say("its %s, from the elevated side:\n", child_things);
        child_opens(tag);
        if (filtered && ImpersonateLoggedOnUser(filtered)) {
            say("its %s, from the filtered Medium token:\n", child_things);
            child_opens(tag);
            RevertToSelf();
        }
        SetEvent(go);
        if (WaitForSingleObject(pi.hProcess, 60000) != WAIT_OBJECT_0) {
            say("child did not finish\n");
            TerminateProcess(pi.hProcess, 1);
        }
    } else if (w == WAIT_OBJECT_0 + 1) {
        say("child ended early\n");
    } else {
        say("child timed out\n");
        TerminateProcess(pi.hProcess, 1);
    }
    DWORD code = 0;
    GetExitCodeProcess(pi.hProcess, &code);
    say("child exit code %#lx\n", code);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
    CloseHandle(ready);
    CloseHandle(go);
    CloseHandle(started_ev);
    CloseHandle(carry_on);
}

static int appcontainer_main(void) {
    ProcessIdToSessionId(GetCurrentProcessId(), &session_id);
    say("session %lu\n", session_id);
    HRESULT hr = CreateAppContainerProfile(AC_NAME, L"otw447", L"otw447", NULL, 0, &ac_sid);
    if (hr == HRESULT_FROM_WIN32(ERROR_ALREADY_EXISTS))
        hr = DeriveAppContainerSidFromAppContainerName(AC_NAME, &ac_sid);
    if (FAILED(hr)) {
        say("CreateAppContainerProfile %#lx\n", (unsigned long)hr);
        return 1;
    }
    LPSTR s;
    ConvertSidToStringSidA(ac_sid, &s);
    lstrcpynA(ac_text, s, sizeof ac_text);
    LocalFree(s);
    say("package otw447.appcontainer %s\n", ac_text);
    PSID *groups = NULL, *caps = NULL;
    DWORD ngroups = 0, ncaps = 0;
    /* In kernelbase; kernel32.lib has no import for it. */
    typedef BOOL(WINAPI * derive_t)(LPCWSTR, PSID **, DWORD *, PSID **, DWORD *);
    derive_t derive = (derive_t)GetProcAddress(GetModuleHandleA("kernelbase.dll"), "DeriveCapabilitySidsFromName");
    if (!derive || !derive(CAP_NAME, &groups, &ngroups, &caps, &ncaps) || !ncaps) {
        say("DeriveCapabilitySidsFromName error %lu\n", GetLastError());
        return 1;
    }
    cap_sid = caps[0];
    ConvertSidToStringSidA(cap_sid, &s);
    lstrcpynA(cap_text, s, sizeof cap_text);
    LocalFree(s);
    say("capability otw447Capability %s\n", cap_text);

    /* A folder AppContainers (and LPAC ones) may read, with a copy of
     * this program in it. */
    {
        SECURITY_ATTRIBUTES sa = {sizeof sa, NULL, FALSE};
        ConvertStringSecurityDescriptorToSecurityDescriptorA(
            "D:(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)(A;OICI;GRGX;;;WD)(A;OICI;GRGX;;;AC)(A;OICI;GRGX;;;S-1-15-2-2)",
            SDDL_REVISION_1, &sa.lpSecurityDescriptor, NULL);
        CreateDirectoryA("C:\\otw447", &sa);
        char self[MAX_PATH];
        GetModuleFileNameA(NULL, self, sizeof self);
        strcpy(child_exe, "C:\\otw447\\namedsec.exe");
        if (!CopyFileA(self, child_exe, FALSE))
            say("CopyFile error %lu\n", GetLastError());
    }

    HANDLE self;
    OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &self);
    print_token("elevated side's token", self);
    CloseHandle(self);

    say("\nthe elevated side's pipes:\n");
    make_ac_pipes();

    HANDLE filtered = filtered_from_own(FALSE);
    if (filtered)
        print_token("filtered Medium token", filtered);
    static const struct { const char *tag; BOOL lpac, cap, from_filtered; } children[] = {
        {"ac", FALSE, TRUE, TRUE},
        {"ac-nocap", FALSE, FALSE, TRUE},
        {"lpac", TRUE, TRUE, TRUE},
        {"ac-elevated", FALSE, TRUE, FALSE},
    };
    for (size_t c = 0; c < sizeof children / sizeof children[0]; c++)
        run_child(children[c].tag, children[c].lpac, children[c].cap, children[c].from_filtered ? filtered : NULL, filtered);
    DeleteAppContainerProfile(AC_NAME);
    return 0;
}

/* ---- #449: AppContainer processes and named objects, files, keys ---- */

static const WCHAR AC9_NAME[] = L"otw449.appcontainer";
static const WCHAR CAP9_NAME[] = L"otw449Capability";
/* GetAppContainerNamedObjectPath's answer for the package. */
static char ac_path[512];

/* The descriptors the elevated side gives its events, mutexes, semaphores
 * and sections (in Global\), files (C:\otw449\f_TAG, the DACL made
 * protected) and keys (HKCU\Software\otw449\TAG, protected too): "%P" the
 * package's SID, "%C" the capability's. */
static const struct { const char *tag, *sddl; } ac_vars[] = {
    {"nosa", NULL},
    {"everyone", "D:(A;;GA;;;WD)"},
    {"everyone-low", "D:(A;;GA;;;WD)S:(ML;;NW;;;LW)"},
    {"acp", "D:(A;;GA;;;WD)(A;;GA;;;AC)"},
    {"acp-low", "D:(A;;GA;;;WD)(A;;GA;;;AC)S:(ML;;NW;;;LW)"},
    {"acp-medium", "D:(A;;GA;;;WD)(A;;GA;;;AC)S:(ML;;NW;;;ME)"},
    {"acp-medium-nr", "D:(A;;GA;;;WD)(A;;GA;;;AC)S:(ML;;NWNR;;;ME)"},
    {"acp-high", "D:(A;;GA;;;WD)(A;;GA;;;AC)S:(ML;;NWNR;;;HI)"},
    {"acp-read-low", "D:(A;;GA;;;WD)(A;;GR;;;AC)S:(ML;;NW;;;LW)"},
    {"acp-no-user-low", "D:(A;;GA;;;BA)(A;;GA;;;SY)(A;;GA;;;AC)S:(ML;;NW;;;LW)"},
    {"arap-low", "D:(A;;GA;;;WD)(A;;GA;;;S-1-15-2-2)S:(ML;;NW;;;LW)"},
    {"package-low", "D:(A;;GA;;;WD)(A;;GA;;;%P)S:(ML;;NW;;;LW)"},
    {"package-read", "D:(A;;GA;;;WD)(A;;GR;;;%P)"},
    {"capability-low", "D:(A;;GA;;;WD)(A;;GA;;;%C)S:(ML;;NW;;;LW)"},
    {"deny-package-low", "D:(D;;GW;;;%P)(A;;GA;;;WD)(A;;GA;;;AC)S:(ML;;NW;;;LW)"},
    {"deny-acp-low", "D:(D;;GW;;;AC)(A;;GA;;;WD)(A;;GA;;;AC)S:(ML;;NW;;;LW)"},
    {"deny-capability-low", "D:(D;;GW;;;%C)(A;;GA;;;WD)(A;;GA;;;%P)S:(ML;;NW;;;LW)"},
    {"deny-package-all-low", "D:(D;;GA;;;%P)(A;;GA;;;WD)(A;;GA;;;AC)S:(ML;;NW;;;LW)"},
    {"package-then-deny-low", "D:(A;;GA;;;WD)(A;;GA;;;%P)(D;;GW;;;%P)S:(ML;;NW;;;LW)"},
    {"nulldacl", "D:NO_ACCESS_CONTROL"},
    {"nulldacl-low", "D:NO_ACCESS_CONTROLS:(ML;;NW;;;LW)"},
};
#define NACVARS (sizeof ac_vars / sizeof ac_vars[0])

/* Objects the elevated side makes in the AppContainer's own directory. */
static const char *dir_vars[] = {"nosa", "everyone", "acp", "package-low", "nulldacl"};
#define NDIRVARS (sizeof dir_vars / sizeof dir_vars[0])

/* Folders and keys with inheritable entries, and what is made in them:
 * path (below C:\otw449\ or HKCU\Software\otw449\), SDDL (NULL: none). */
static const struct { const char *path, *sddl; } inh_files[] = {
    {"inh", "D:P(A;OICI;FA;;;WD)(A;OICI;FA;;;%P)"},
    {"inh\\inherited", NULL},
    {"inh\\protected", "D:P(A;;FA;;;WD)"},
    {"inh\\explicit", "D:(A;;FA;;;WD)"},
    {"inh-acp-read", "D:P(A;OICI;FA;;;WD)(A;OICI;FR;;;AC)"},
    {"inh-acp-read\\inherited", NULL},
    {"inh-acp-read\\explicit-package", "D:(A;;FA;;;%P)"},
    {"inh-acp-read\\deny-package", "D:(D;;FW;;;%P)"},
};
#define NINHFILES (sizeof inh_files / sizeof inh_files[0])
static const struct { const char *path, *sddl; } inh_keys[] = {
    {"inh", "D:P(A;CI;GA;;;WD)(A;CI;GA;;;%P)"},
    {"inh\\inherited", NULL},
    {"inh\\protected", "D:P(A;;GA;;;WD)"},
    {"inh\\explicit", "D:(A;;GA;;;WD)"},
    {"inh-acp-read", "D:P(A;CI;GA;;;WD)(A;CI;GR;;;AC)"},
    {"inh-acp-read\\inherited", NULL},
    {"inh-acp-read\\explicit-package", "D:(A;;GA;;;%P)"},
    {"inh-acp-read\\deny-package", "D:(D;;GW;;;%P)"},
};
#define NINHKEYS (sizeof inh_keys / sizeof inh_keys[0])

/* `sddl` with %P and %C expanded and, for a file or a key (`protect`), a
 * DACL made protected. */
static void ac_sddl(char *buf, const char *sddl, BOOL protect) {
    char tmp[2048];
    expand_sddl(tmp, sddl);
    if (protect && !strncmp(tmp, "D:(", 3))
        sprintf(buf, "D:P%s", tmp + 2);
    else
        strcpy(buf, tmp);
}

static BOOL sa_of(SECURITY_ATTRIBUTES *sa, const char *sddl, BOOL protect) {
    char text[2048];
    sa->nLength = sizeof *sa;
    sa->bInheritHandle = FALSE;
    sa->lpSecurityDescriptor = NULL;
    ac_sddl(text, sddl, protect);
    if (!ConvertStringSecurityDescriptorToSecurityDescriptorA(text, SDDL_REVISION_1, &sa->lpSecurityDescriptor, NULL)) {
        say("  bad sddl %s: %lu\n", text, GetLastError());
        return FALSE;
    }
    return TRUE;
}

static void print_named_sd(const char *what, const char *name, SE_OBJECT_TYPE type) {
    PSECURITY_DESCRIPTOR sd = NULL;
    SECURITY_INFORMATION info = DACL_SECURITY_INFORMATION | LABEL_SECURITY_INFORMATION;
    DWORD e = GetNamedSecurityInfoA(name, type, info, NULL, NULL, NULL, NULL, &sd);
    if (e) {
        say("  %s: GetNamedSecurityInfo error %lu\n", what, e);
        return;
    }
    say("  %s: %s\n", what, sddl_of(sd, info));
    LocalFree(sd);
}

static void ac_object_name(char *buf, const Kind *k, const char *tag) {
    sprintf(buf, "Global\\otw449_%s_%s", k->kind, tag);
}

static void make_ac_objects(void) {
    for (size_t v = 0; v < NACVARS; v++) {
        SECURITY_ATTRIBUTES sa, *psa = NULL;
        if (ac_vars[v].sddl) {
            if (!sa_of(&sa, ac_vars[v].sddl, FALSE))
                continue;
            psa = &sa;
        }
        for (size_t i = 0; i < NKINDS; i++) {
            char name[256];
            ac_object_name(name, &kinds[i], ac_vars[v].tag);
            HANDLE h = kinds[i].create(name, psa);
            if (!h) {
                say("  %s: create fails, error %lu\n", name, GetLastError());
                continue;
            }
            print_handle_sd(name, h); /* kept open */
        }
    }
}

static void make_dir_objects(const char *tag) {
    say("the elevated side's objects in its directory (child %s running):\n", tag);
    for (size_t v = 0; v < NDIRVARS; v++) {
        SECURITY_ATTRIBUTES sa, *psa = NULL;
        const char *sddl = NULL;
        for (size_t w = 0; w < NACVARS; w++)
            if (!strcmp(ac_vars[w].tag, dir_vars[v]))
                sddl = ac_vars[w].sddl;
        if (sddl) {
            if (!sa_of(&sa, sddl, FALSE))
                continue;
            psa = &sa;
        }
        for (size_t i = 0; i < NKINDS; i++) {
            char name[512];
            sprintf(name, "%s\\otw449_%s_dir-%s", ac_path, kinds[i].kind, dir_vars[v]);
            HANDLE h = kinds[i].create(name, psa);
            if (!h) {
                say("  %s: create fails, error %lu\n", name, GetLastError());
                continue;
            }
            print_handle_sd(name, h);
        }
    }
}

static void make_ac_file(const char *path, const char *sddl, BOOL dir, BOOL protect) {
    SECURITY_ATTRIBUTES sa, *psa = NULL;
    if (sddl) {
        if (!sa_of(&sa, sddl, protect))
            return;
        psa = &sa;
    }
    if (dir) {
        if (!CreateDirectoryA(path, psa)) {
            say("  %s: CreateDirectory fails, error %lu\n", path, GetLastError());
            return;
        }
    } else {
        HANDLE h = CreateFileA(path, GENERIC_WRITE, 0, psa, CREATE_ALWAYS, 0, NULL);
        if (h == INVALID_HANDLE_VALUE) {
            say("  %s: CreateFile fails, error %lu\n", path, GetLastError());
            return;
        }
        DWORD n;
        WriteFile(h, "otw449", 6, &n, NULL);
        CloseHandle(h);
    }
    print_named_sd(path, path, SE_FILE_OBJECT);
}

static void make_ac_files(void) {
    print_named_sd("C:\\otw449", "C:\\otw449", SE_FILE_OBJECT);
    for (size_t v = 0; v < NACVARS; v++) {
        char path[256];
        sprintf(path, "C:\\otw449\\f_%s", ac_vars[v].tag);
        /* A file's own descriptor: protected, so only its entries count. */
        make_ac_file(path, ac_vars[v].sddl, FALSE, TRUE);
    }
    for (size_t f = 0; f < NINHFILES; f++) {
        char path[256];
        sprintf(path, "C:\\otw449\\%s", inh_files[f].path);
        make_ac_file(path, inh_files[f].sddl, strchr(inh_files[f].path, '\\') == NULL, FALSE);
    }
}

static void make_ac_key(const char *sub, const char *sddl, BOOL protect) {
    SECURITY_ATTRIBUTES sa, *psa = NULL;
    if (sddl) {
        if (!sa_of(&sa, sddl, protect))
            return;
        psa = &sa;
    }
    char path[300];
    sprintf(path, "Software\\otw449\\%s", sub);
    HKEY k;
    LONG e = RegCreateKeyExA(HKEY_CURRENT_USER, path, 0, NULL, 0, KEY_ALL_ACCESS, psa, &k, NULL);
    if (e) {
        say("  HKCU\\%s: RegCreateKeyEx fails, error %ld\n", path, e);
        return;
    }
    RegSetValueExA(k, "v", 0, REG_SZ, (const BYTE *)"otw449", 7);
    PSECURITY_DESCRIPTOR sd = NULL;
    SECURITY_INFORMATION info = DACL_SECURITY_INFORMATION | LABEL_SECURITY_INFORMATION;
    DWORD r = GetSecurityInfo(k, SE_REGISTRY_KEY, info, NULL, NULL, NULL, NULL, &sd);
    if (r)
        say("  HKCU\\%s: GetSecurityInfo error %lu\n", path, r);
    else
        say("  HKCU\\%s: %s\n", path, sddl_of(sd, info));
    LocalFree(sd);
    RegCloseKey(k);
}

static void make_ac_keys(void) {
    HKEY k;
    RegCreateKeyExA(HKEY_CURRENT_USER, "Software\\otw449", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &k, NULL);
    PSECURITY_DESCRIPTOR sd = NULL;
    SECURITY_INFORMATION info = DACL_SECURITY_INFORMATION | LABEL_SECURITY_INFORMATION;
    if (!GetSecurityInfo(k, SE_REGISTRY_KEY, info, NULL, NULL, NULL, NULL, &sd)) {
        say("  HKCU\\Software\\otw449: %s\n", sddl_of(sd, info));
        LocalFree(sd);
    }
    RegCloseKey(k);
    for (size_t v = 0; v < NACVARS; v++)
        make_ac_key(ac_vars[v].tag, ac_vars[v].sddl, TRUE);
    for (size_t f = 0; f < NINHKEYS; f++)
        make_ac_key(inh_keys[f].path, inh_keys[f].sddl, FALSE);
}

static const struct { const char *what; DWORD access; } key_access[] = {
    {"open KEY_READ", KEY_READ},
    {"open KEY_QUERY_VALUE", KEY_QUERY_VALUE},
    {"open KEY_SET_VALUE", KEY_SET_VALUE},
    {"open KEY_READ|KEY_WRITE", KEY_READ | KEY_WRITE},
};

typedef struct {
    USHORT Length, MaximumLength;
    PWSTR Buffer;
} U_STRING;
typedef struct {
    ULONG Length;
    HANDLE RootDirectory;
    U_STRING *ObjectName;
    ULONG Attributes;
    PVOID SecurityDescriptor, SecurityQualityOfService;
} O_ATTRIBUTES;
typedef LONG(NTAPI *nt_open_key_t)(PHANDLE, ACCESS_MASK, O_ATTRIBUTES *);

/* A key opened by its full name (\REGISTRY\USER\<user>\Software\otw449\
 * SUB), not through HKEY_CURRENT_USER's handle: NtOpenKey's status. */
static void say_open_key(const char *user, const char *sub) {
    static nt_open_key_t nt_open_key;
    if (!nt_open_key)
        nt_open_key = (nt_open_key_t)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtOpenKey");
    WCHAR name[512];
    swprintf(name, 512, L"\\REGISTRY\\USER\\%hs\\Software\\otw449\\%hs", user, sub);
    say("  HKCU\\Software\\otw449\\%s:\n", sub);
    for (size_t a = 0; a < sizeof key_access / sizeof key_access[0]; a++) {
        U_STRING us = {(USHORT)(wcslen(name) * 2), (USHORT)(wcslen(name) * 2 + 2), name};
        O_ATTRIBUTES oa = {sizeof oa, NULL, &us, 0x40 /* OBJ_CASE_INSENSITIVE */, NULL, NULL};
        HANDLE h = NULL;
        LONG st = nt_open_key(&h, key_access[a].access, &oa);
        if (st >= 0) {
            say("    %s: ok\n", key_access[a].what);
            CloseHandle(h);
        } else {
            say("    %s: fails, status %#lx\n", key_access[a].what, (unsigned long)st);
        }
    }
}

static void say_open_file(const char *path) {
    say("  %s:\n", path);
    for (size_t a = 0; a < sizeof pipe_access / sizeof pipe_access[0]; a++) {
        SetLastError(0);
        HANDLE h = CreateFileA(path, pipe_access[a].access, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
        DWORD e = GetLastError();
        if (h != INVALID_HANDLE_VALUE) {
            say("    %s: ok\n", pipe_access[a].what);
            CloseHandle(h);
        } else {
            say("    %s: fails, error %lu\n", pipe_access[a].what, e);
        }
    }
}

/* report(), with the kernel's name of what was opened or made
 * (NtQueryObject ObjectNameInformation). */
static const char *kernel_name(HANDLE h) {
    typedef LONG(NTAPI * query_t)(HANDLE, int, PVOID, ULONG, PULONG);
    static query_t query;
    if (!query)
        query = (query_t)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtQueryObject");
    static BYTE buf[4096];
    static char name[1024];
    ULONG n = 0;
    strcpy(name, "?");
    if (query(h, 1 /* ObjectNameInformation */, buf, sizeof buf - 2, &n) >= 0) {
        U_STRING *us = (U_STRING *)buf;
        sprintf(name, "%.*ls", us->Length / 2, us->Buffer ? us->Buffer : L"");
    }
    return name;
}

static void report_named(const char *what, HANDLE h) {
    DWORD e = GetLastError();
    if (!h) {
        say("    %s: fails, error %lu\n", what, e);
        return;
    }
    say("    %s: ok%s, named %s\n", what, e == ERROR_ALREADY_EXISTS ? " (ERROR_ALREADY_EXISTS)" : "", kernel_name(h));
    CloseHandle(h);
}

/* Open an object every way: all access, read/sync, modify, CreateX. */
static void say_open_object(const Kind *k, const char *name) {
    say("  %s:\n", name);
    SetLastError(0);
    report_named("open all-access", k->open(name, k->all));
    SetLastError(0);
    report_named("open read/sync", k->open(name, k->read));
    SetLastError(0);
    report_named("open modify/write", k->open(name, k->write));
    SetLastError(0);
    report_named("create (no SA)", k->create(name, NULL));
}

/* In the AppContainer: the elevated side's objects, files and keys, then
 * objects of its own, kept open until the parent says go. */
static int acobj_child_main(int argc, char **argv) {
    if (argc < 7)
        return 2;
    const char *tag = argv[2];
    HANDLE ready = (HANDLE)(ULONG_PTR)_strtoui64(argv[3], NULL, 10);
    HANDLE go = (HANDLE)(ULONG_PTR)_strtoui64(argv[4], NULL, 10);
    HANDLE tok;
    char user[200] = "";
    BYTE buf[8192];
    DWORD n;
    if (OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &tok)) {
        print_token("its token", tok);
        print_app_container(tok);
        if (GetTokenInformation(tok, TokenUser, buf, sizeof buf, &n)) {
            LPSTR s;
            ConvertSidToStringSidA(((TOKEN_USER *)buf)->User.Sid, &s);
            lstrcpynA(user, s, sizeof user);
            LocalFree(s);
        }
        if (GetTokenInformation(tok, TokenAppContainerSid, buf, sizeof buf, &n) && ((TOKEN_APPCONTAINER_INFORMATION *)buf)->TokenAppContainer) {
            LPSTR s;
            ConvertSidToStringSidA(((TOKEN_APPCONTAINER_INFORMATION *)buf)->TokenAppContainer, &s);
            lstrcpynA(ac_text, s, sizeof ac_text);
            LocalFree(s);
        }
        CloseHandle(tok);
    }
    SetEvent((HANDLE)(ULONG_PTR)_strtoui64(argv[5], NULL, 10));
    WaitForSingleObject((HANDLE)(ULONG_PTR)_strtoui64(argv[6], NULL, 10), 60000);
    say("the elevated side's objects, as %s:\n", tag);
    for (size_t v = 0; v < NACVARS; v++)
        for (size_t i = 0; i < NKINDS; i++) {
            char name[256];
            ac_object_name(name, &kinds[i], ac_vars[v].tag);
            say_open_object(&kinds[i], name);
        }
    say("the elevated side's objects in its directory, as %s:\n", tag);
    for (size_t v = 0; v < NDIRVARS; v++)
        for (size_t i = 0; i < NKINDS; i++) {
            char name[256];
            sprintf(name, "Local\\otw449_%s_dir-%s", kinds[i].kind, dir_vars[v]);
            say_open_object(&kinds[i], name);
        }
    say("the elevated side's files, as %s:\n", tag);
    for (size_t v = 0; v < NACVARS; v++) {
        char path[256];
        sprintf(path, "C:\\otw449\\f_%s", ac_vars[v].tag);
        say_open_file(path);
    }
    for (size_t f = 0; f < NINHFILES; f++) {
        char path[256];
        sprintf(path, "C:\\otw449\\%s", inh_files[f].path);
        say_open_file(path);
    }
    say("the elevated side's keys, as %s:\n", tag);
    for (size_t v = 0; v < NACVARS; v++)
        say_open_key(user, ac_vars[v].tag);
    for (size_t f = 0; f < NINHKEYS; f++)
        say_open_key(user, inh_keys[f].path);

    say("its own objects:\n");
    static const char *forms[] = {"otw449c_%s_%s", "Local\\otw449c_%s_%s-local", "Global\\otw449c_%s_%s-global"};
    HANDLE keep[64] = {0};
    int kept = 0;
    char made[64][256];
    int nmade = 0;
    for (int f = 0; f < 3; f++)
        for (size_t i = 0; i < NKINDS; i++) {
            char name[256];
            sprintf(name, forms[f], tag, kinds[i].kind);
            SetLastError(0);
            HANDLE h = kinds[i].create(name, NULL);
            if (!h) {
                say("  %s: create fails, error %lu\n", name, GetLastError());
                continue;
            }
            print_handle_sd(name, h);
            say("    named %s\n", kernel_name(h));
            keep[kept++] = h;
            strcpy(made[nmade++], name);
        }
    /* Events of its own with a descriptor that grants its package or not. */
    static const struct { const char *tag, *sddl; } own_sa[] = {
        {"sa-everyone", "D:(A;;GA;;;WD)"},
        {"sa-package", "D:(A;;GA;;;WD)(A;;GA;;;%P)"},
        {"sa-acp", "D:(A;;GA;;;WD)(A;;GA;;;AC)"},
        {"sa-nulldacl", "D:NO_ACCESS_CONTROL"},
    };
    for (size_t s = 0; s < sizeof own_sa / sizeof own_sa[0]; s++) {
        char name[256];
        sprintf(name, "otw449c_%s_event-%s", tag, own_sa[s].tag);
        SECURITY_ATTRIBUTES sa;
        if (!sa_of(&sa, own_sa[s].sddl, FALSE))
            continue;
        SetLastError(0);
        HANDLE h = CreateEventA(&sa, TRUE, FALSE, name);
        if (!h) {
            say("  %s: create fails, error %lu\n", name, GetLastError());
            continue;
        }
        print_handle_sd(name, h);
        say("    named %s\n", kernel_name(h));
        keep[kept++] = h;
        strcpy(made[nmade++], name);
    }
    say("its own objects, opened by itself:\n");
    for (int m = 0; m < nmade; m++) {
        const Kind *k = &kinds[0];
        for (size_t i = 0; i < NKINDS; i++)
            if (strstr(made[m], kinds[i].kind))
                k = &kinds[i];
        say("  %s:\n", made[m]);
        SetLastError(0);
        report_named("open all-access", k->open(made[m], k->all));
    }
    SetEvent(ready);
    WaitForSingleObject(go, 120000);
    for (int i = 0; i < kept; i++)
        CloseHandle(keep[i]);
    return 0;
}

/* The child's objects, by each name, as whoever this thread is. */
static void open_child_objects(const char *tag) {
    for (size_t i = 0; i < NKINDS; i++) {
        const Kind *k = &kinds[i];
        char names[6][600];
        sprintf(names[0], "otw449c_%s_%s", tag, k->kind);
        sprintf(names[1], "Local\\otw449c_%s_%s", tag, k->kind);
        sprintf(names[2], "%s\\otw449c_%s_%s", ac_path, tag, k->kind);
        sprintf(names[3], "%s\\otw449c_%s_%s-local", ac_path, tag, k->kind);
        sprintf(names[4], "Global\\otw449c_%s_%s-global", tag, k->kind);
        sprintf(names[5], "%s\\otw449c_%s_%s-global", ac_path, tag, k->kind);
        for (int j = 0; j < 6; j++) {
            say("  %s:\n", names[j]);
            SetLastError(0);
            report_named("open all-access", k->open(names[j], k->all));
        }
    }
    static const char *sa_tags[] = {"sa-everyone", "sa-package", "sa-acp", "sa-nulldacl"};
    for (size_t s = 0; s < 4; s++) {
        char name[600];
        sprintf(name, "%s\\otw449c_%s_event-%s", ac_path, tag, sa_tags[s]);
        say("  %s:\n", name);
        SetLastError(0);
        report_named("open all-access", OpenEventA(EVENT_ALL_ACCESS, FALSE, name));
    }
}

static int acobjects_main(void) {
    ProcessIdToSessionId(GetCurrentProcessId(), &session_id);
    say("session %lu\n", session_id);
    HRESULT hr = CreateAppContainerProfile(AC9_NAME, L"otw449", L"otw449", NULL, 0, &ac_sid);
    if (hr == HRESULT_FROM_WIN32(ERROR_ALREADY_EXISTS))
        hr = DeriveAppContainerSidFromAppContainerName(AC9_NAME, &ac_sid);
    if (FAILED(hr)) {
        say("CreateAppContainerProfile %#lx\n", (unsigned long)hr);
        return 1;
    }
    LPSTR s;
    ConvertSidToStringSidA(ac_sid, &s);
    lstrcpynA(ac_text, s, sizeof ac_text);
    LocalFree(s);
    say("package otw449.appcontainer %s\n", ac_text);
    PSID *groups = NULL, *caps = NULL;
    DWORD ngroups = 0, ncaps = 0;
    typedef BOOL(WINAPI * derive_t)(LPCWSTR, PSID **, DWORD *, PSID **, DWORD *);
    derive_t derive = (derive_t)GetProcAddress(GetModuleHandleA("kernelbase.dll"), "DeriveCapabilitySidsFromName");
    if (!derive || !derive(CAP9_NAME, &groups, &ngroups, &caps, &ncaps) || !ncaps) {
        say("DeriveCapabilitySidsFromName error %lu\n", GetLastError());
        return 1;
    }
    cap_sid = caps[0];
    ConvertSidToStringSidA(cap_sid, &s);
    lstrcpynA(cap_text, s, sizeof cap_text);
    LocalFree(s);
    say("capability otw449Capability %s\n", cap_text);
    {
        typedef BOOL(WINAPI * path_t)(HANDLE, PSID, ULONG, LPWSTR, PULONG);
        path_t get_path = (path_t)GetProcAddress(GetModuleHandleA("kernelbase.dll"), "GetAppContainerNamedObjectPath");
        WCHAR p[512];
        ULONG len = 0;
        if (get_path && get_path(NULL, ac_sid, 512, p, &len)) {
            sprintf(ac_path, "%ls", p);
            say("GetAppContainerNamedObjectPath %s\n", ac_path);
        } else {
            say("GetAppContainerNamedObjectPath error %lu\n", GetLastError());
            sprintf(ac_path, "AppContainerNamedObjects\\%s", ac_text);
        }
    }
    {
        SECURITY_ATTRIBUTES sa = {sizeof sa, NULL, FALSE};
        ConvertStringSecurityDescriptorToSecurityDescriptorA(
            "D:(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)(A;OICI;GRGX;;;WD)(A;OICI;GRGX;;;AC)(A;OICI;GRGX;;;S-1-15-2-2)",
            SDDL_REVISION_1, &sa.lpSecurityDescriptor, NULL);
        CreateDirectoryA("C:\\otw449", &sa);
        char self[MAX_PATH];
        GetModuleFileNameA(NULL, self, sizeof self);
        strcpy(child_exe, "C:\\otw449\\namedsec.exe");
        if (!CopyFileA(self, child_exe, FALSE))
            say("CopyFile error %lu\n", GetLastError());
    }
    HANDLE self;
    OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &self);
    print_token("elevated side's token", self);
    CloseHandle(self);

    say("\nthe elevated side's objects:\n");
    make_ac_objects();
    say("the elevated side's files:\n");
    make_ac_files();
    say("the elevated side's keys:\n");
    make_ac_keys();

    HANDLE filtered = filtered_from_own(FALSE);
    if (filtered)
        print_token("filtered Medium token", filtered);
    child_verb = "acobjchild";
    cap_label = "capability otw449Capability";
    child_things = "objects";
    child_opens = open_child_objects;
    child_started = make_dir_objects;
    static const struct { const char *tag; BOOL lpac, cap, from_filtered; } children[] = {
        {"ac", FALSE, TRUE, TRUE},
        {"ac-nocap", FALSE, FALSE, TRUE},
        {"lpac", TRUE, TRUE, TRUE},
        {"ac-elevated", FALSE, TRUE, FALSE},
    };
    for (size_t c = 0; c < sizeof children / sizeof children[0]; c++)
        run_child(children[c].tag, children[c].lpac, children[c].cap, children[c].from_filtered ? filtered : NULL, filtered);
    RegDeleteTreeA(HKEY_CURRENT_USER, "Software\\otw449");
    DeleteAppContainerProfile(AC9_NAME);
    return 0;
}

int main(int argc, char **argv) {
    out = stdout;
    if (argc > 1 && !strcmp(argv[1], "child"))
        return child_main(argc, argv);
    if (argc > 1 && !strcmp(argv[1], "appcontainer"))
        return appcontainer_main();
    if (argc > 1 && !strcmp(argv[1], "acobjchild"))
        return acobj_child_main(argc, argv);
    if (argc > 1 && !strcmp(argv[1], "appcontainer-objects"))
        return acobjects_main();
    {
        HKEY k;
        DWORD v, n = sizeof v;
        if (!RegOpenKeyExA(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\System", 0, KEY_READ, &k)) {
            if (!RegQueryValueExA(k, "EnableLUA", NULL, NULL, (BYTE *)&v, &n))
                say("EnableLUA %lu\n", v);
            n = sizeof v;
            if (!RegQueryValueExA(k, "ConsentPromptBehaviorAdmin", NULL, NULL, (BYTE *)&v, &n))
                say("ConsentPromptBehaviorAdmin %lu\n", v);
            RegCloseKey(k);
        }
        OSVERSIONINFOA os = {sizeof os};
#pragma warning(suppress : 4996)
        GetVersionExA(&os);
        say("Windows %lu.%lu.%lu\n", os.dwMajorVersion, os.dwMinorVersion, os.dwBuildNumber);
    }
    DWORD session = 0;
    ProcessIdToSessionId(GetCurrentProcessId(), &session);
    say("session %lu\n", session);
    {
        WCHAR p[128];
        swprintf(p, 128, L"\\Sessions\\%lu\\BaseNamedObjects", session);
        print_directory(p);
        print_directory(L"\\BaseNamedObjects");
    }
    HANDLE self;
    OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &self);
    print_token("elevated side's token", self);
    print_restricting(self);
    say("SeImpersonate %d, SeAssignPrimaryToken %d, SeTcb %d\n", enable_priv(SE_IMPERSONATE_NAME),
        enable_priv(SE_ASSIGNPRIMARYTOKEN_NAME), enable_priv(SE_TCB_NAME));

    say("\nthe elevated side's objects:\n");
    make_all("elev", TRUE);
    say("the elevated side opens its own:\n");
    try_all("elev");
    say("the elevated side's pipes:\n");
    make_pipes();
    say("the elevated side opens its own pipes:\n");
    open_elev_pipes();

    /* A real UAC-filtered token, of a new local administrator. */
    HANDLE logon = NULL;
    {
        USER_INFO_1 ui = {0};
        ui.usri1_name = L"otw438";
        ui.usri1_password = L"Otw-438-pass!x";
        ui.usri1_priv = USER_PRIV_USER;
        ui.usri1_flags = UF_SCRIPT | UF_DONT_EXPIRE_PASSWD;
        NET_API_STATUS st = NetUserAdd(NULL, 1, (BYTE *)&ui, NULL);
        say("\nNetUserAdd %lu\n", st);
        LOCALGROUP_MEMBERS_INFO_3 m = {L"otw438"};
        st = NetLocalGroupAddMembers(NULL, L"Administrators", 3, (BYTE *)&m, 1);
        say("NetLocalGroupAddMembers %lu\n", st);
        if (!LogonUserW(L"otw438", L".", L"Otw-438-pass!x", LOGON32_LOGON_INTERACTIVE, LOGON32_PROVIDER_DEFAULT, &logon)) {
            say("LogonUser error %lu\n", GetLastError());
            logon = NULL;
        } else {
            print_token("logon token (interactive, administrator)", logon);
            DWORD n;
            TOKEN_LINKED_TOKEN linked;
            if (GetTokenInformation(logon, TokenLinkedToken, &linked, sizeof linked, &n)) {
                print_token("its linked token", linked.LinkedToken);
                CloseHandle(linked.LinkedToken);
            } else {
                say("no linked token: error %lu\n", GetLastError());
            }
        }
    }
    HANDLE restricted = filtered_from_own(FALSE);
    if (restricted)
        as_token(restricted, "filtered-same-logon");
    HANDLE r2 = filtered_from_own(TRUE);
    if (r2)
        as_token(r2, "filtered-no-logon-sid");
    if (logon)
        as_token(logon, "other-admin-filtered");
    HANDLE low = filtered_from_own(FALSE);
    if (low) {
        PSID il;
        ConvertStringSidToSidA("S-1-16-4096", &il);
        TOKEN_MANDATORY_LABEL tml = {{il, SE_GROUP_INTEGRITY}};
        if (!SetTokenInformation(low, TokenIntegrityLevel, &tml, sizeof tml + GetLengthSid(il)))
            say("set integrity error %lu\n", GetLastError());
        as_token(low, "low-same-logon");
    }
    static const struct { const char *tag; int level; const char *il; } boxes[] = {
        {"sandbox-same-access", SAME_ACCESS, "S-1-16-8192"},
        {"sandbox-limited", LIMITED, "S-1-16-8192"},
        {"sandbox-limited-low", LIMITED, "S-1-16-4096"},
        {"sandbox-limited-no-logon-sid", LIMITED_NO_LOGON, "S-1-16-8192"},
        {"sandbox-lockdown-low", LOCKDOWN, "S-1-16-4096"},
    };
    for (size_t b = 0; b < sizeof boxes / sizeof boxes[0]; b++) {
        HANDLE t = sandboxed(boxes[b].level, boxes[b].il);
        if (t)
            as_token(t, boxes[b].tag);
    }
    NetUserDel(NULL, L"otw438");
    return 0;
}
