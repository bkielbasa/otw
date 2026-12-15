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
 */
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <sddl.h>
#include <aclapi.h>
#include <lm.h>
#include <stdio.h>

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

int main(int argc, char **argv) {
    out = stdout;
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
    say("SeImpersonate %d, SeAssignPrimaryToken %d, SeTcb %d\n", enable_priv(SE_IMPERSONATE_NAME),
        enable_priv(SE_ASSIGNPRIMARYTOKEN_NAME), enable_priv(SE_TCB_NAME));

    say("\nthe elevated side's objects:\n");
    make_all("elev", TRUE);
    say("the elevated side opens its own:\n");
    try_all("elev");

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
    NetUserDel(NULL, L"otw438");
    return 0;
}
