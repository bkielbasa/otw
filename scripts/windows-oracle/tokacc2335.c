/* tokacc2335.c: the access a token handle was opened with and what the
 * calls on it need (#2335: AccessCheck through a handle without
 * TOKEN_QUERY is ERROR_ACCESS_DENIED), and what AccessCheck grants the
 * owner of a descriptor whatever its entries say.
 *
 * - "open": OpenProcessToken with each access of a list: the handle's
 *   granted access (NtQueryObject) and each call's answer.
 * - "dup": DuplicateTokenEx to an impersonation token with each access,
 *   then AccessCheck and CheckTokenMembership through it.
 * - "check": AccessCheck (an impersonation copy of the process's token,
 *   a file's generic mapping) on descriptors owned by the token's user
 *   or by SYSTEM, for several rights: the BOOL, the rights granted, the
 *   verdict and the last error (57005: left alone).
 *
 * cl /nologo /W3 tokacc2335.c
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <sddl.h>
#include <stdio.h>
#include <string.h>
#pragma comment(lib, "advapi32.lib")

typedef LONG NTSTATUS;
typedef struct { ULONG Attributes; ACCESS_MASK Granted; ULONG Handles, Pointers; ULONG Reserved[10]; } BASIC;
typedef NTSTATUS(NTAPI *QueryObjectFn)(HANDLE, int, PVOID, ULONG, ULONG *);

static FARPROC fn(const char *name) { return GetProcAddress(GetModuleHandleW(L"ntdll.dll"), name); }

static const char *res(BOOL ok)
{
    static char text[8][24];
    static int next;
    char *t = text[next++ & 7];
    if (ok) return "ok";
    sprintf(t, "err %lu", GetLastError());
    return t;
}

static ACCESS_MASK granted_of(HANDLE h)
{
    BASIC basic;
    ULONG len = 0;
    memset(&basic, 0, sizeof basic);
    ((QueryObjectFn)fn("NtQueryObject"))(h, 0, &basic, sizeof basic, &len);
    return basic.Granted;
}

static GENERIC_MAPPING map = {FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_GENERIC_EXECUTE, FILE_ALL_ACCESS};
static BYTE everyone[SECURITY_MAX_SID_SIZE];

/* AccessCheck's answer in words. */
static void check(const char *label, PSECURITY_DESCRIPTOR sd, HANDLE token, ACCESS_MASK want)
{
    BYTE set[64];
    DWORD n = sizeof set;
    ACCESS_MASK granted = 0xAAAAAAAA;
    BOOL ret, verdict = 0x55555555;
    SetLastError(0xdead);
    ret = AccessCheck(sd, token, want, &map, (PPRIVILEGE_SET)set, &n, &granted, &verdict);
    printf("%s want=0x%08lx: ret=%d granted=0x%08lx verdict=0x%08x gle=%lu\n", label, want, ret, granted, verdict, GetLastError());
}

static void opens(void)
{
    static const DWORD ACCESSES[] = {
        0, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_IMPERSONATE, TOKEN_QUERY, TOKEN_QUERY_SOURCE, TOKEN_ADJUST_PRIVILEGES,
        TOKEN_ADJUST_GROUPS, TOKEN_ADJUST_DEFAULT, TOKEN_ADJUST_SESSIONID, READ_CONTROL, TOKEN_READ, TOKEN_WRITE, TOKEN_EXECUTE,
        TOKEN_QUERY | TOKEN_DUPLICATE, TOKEN_QUERY | TOKEN_IMPERSONATE, TOKEN_DUPLICATE | TOKEN_IMPERSONATE, TOKEN_ALL_ACCESS, 0x200, SYNCHRONIZE,
        GENERIC_READ, GENERIC_WRITE, GENERIC_EXECUTE, GENERIC_ALL, MAXIMUM_ALLOWED,
    };
    size_t i;
    for (i = 0; i < sizeof ACCESSES / sizeof ACCESSES[0]; i++) {
        HANDLE h = NULL, copy = NULL;
        BYTE info[256];
        DWORD len = 0;
        BOOL member = 0x55;
        TOKEN_PRIVILEGES none;
        SetLastError(0xdead);
        if (!OpenProcessToken(GetCurrentProcess(), ACCESSES[i], &h)) {
            printf("open 0x%08lx: err %lu\n", ACCESSES[i], GetLastError());
            continue;
        }
        printf("open 0x%08lx: granted=0x%06lx", ACCESSES[i], granted_of(h));
        SetLastError(0xdead);
        printf(" user=%s", res(GetTokenInformation(h, TokenUser, info, sizeof info, &len)));
        SetLastError(0xdead);
        printf(" source=%s", res(GetTokenInformation(h, TokenSource, info, sizeof info, &len)));
        SetLastError(0xdead);
        printf(" type=%s", res(GetTokenInformation(h, TokenType, info, sizeof info, &len)));
        SetLastError(0xdead);
        printf(" duplicate=%s", res(DuplicateToken(h, SecurityImpersonation, &copy)));
        if (copy) {
            printf("(0x%06lx)", granted_of(copy));
            CloseHandle(copy);
        }
        copy = NULL;
        SetLastError(0xdead);
        printf(" duplicate-ex=%s", res(DuplicateTokenEx(h, 0, NULL, SecurityImpersonation, TokenImpersonation, &copy)));
        if (copy) {
            printf("(0x%06lx)", granted_of(copy));
            CloseHandle(copy);
        }
        copy = NULL;
        SetLastError(0xdead);
        printf(" duplicate-max=%s", res(DuplicateTokenEx(h, MAXIMUM_ALLOWED, NULL, SecurityImpersonation, TokenPrimary, &copy)));
        if (copy) {
            printf("(0x%06lx)", granted_of(copy));
            CloseHandle(copy);
        }
        memset(&none, 0, sizeof none);
        SetLastError(0xdead);
        printf(" adjust=%s", res(AdjustTokenPrivileges(h, FALSE, &none, sizeof none, NULL, NULL)));
        SetLastError(0xdead);
        printf(" impersonate=%s", res(ImpersonateLoggedOnUser(h)));
        RevertToSelf();
        SetLastError(0xdead);
        printf(" member=%s", res(CheckTokenMembership(h, everyone, &member)));
        SetLastError(0xdead);
        printf(" restricted=%d/%lu", IsTokenRestricted(h), GetLastError());
        len = 0;
        SetLastError(0xdead);
        printf(" security=%s", res(GetKernelObjectSecurity(h, OWNER_SECURITY_INFORMATION, info, sizeof info, &len)));
        copy = NULL;
        SetLastError(0xdead);
        printf(" handle-copy=%s", res(DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &copy, 0, FALSE, DUPLICATE_SAME_ACCESS)));
        if (copy) {
            printf("(0x%06lx)", granted_of(copy));
            CloseHandle(copy);
        }
        printf("\n");
        CloseHandle(h);
    }
}

static void dups(PSECURITY_DESCRIPTOR sd)
{
    static const DWORD ACCESSES[] = {
        0, TOKEN_QUERY, TOKEN_DUPLICATE, TOKEN_IMPERSONATE, TOKEN_QUERY | TOKEN_IMPERSONATE, TOKEN_READ, TOKEN_EXECUTE, TOKEN_ALL_ACCESS, MAXIMUM_ALLOWED,
        GENERIC_READ, GENERIC_EXECUTE,
    };
    HANDLE process = NULL;
    size_t i;
    OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE | TOKEN_QUERY, &process);
    for (i = 0; i < sizeof ACCESSES / sizeof ACCESSES[0]; i++) {
        HANDLE t = NULL;
        BOOL member = 0x55;
        char label[48];
        SetLastError(0xdead);
        if (!DuplicateTokenEx(process, ACCESSES[i], NULL, SecurityImpersonation, TokenImpersonation, &t)) {
            printf("dup 0x%08lx: err %lu\n", ACCESSES[i], GetLastError());
            continue;
        }
        printf("dup 0x%08lx: granted=0x%06lx", ACCESSES[i], granted_of(t));
        SetLastError(0xdead);
        printf(" member=%s", res(CheckTokenMembership(t, everyone, &member)));
        SetLastError(0xdead);
        printf(" set-thread=%s", res(SetThreadToken(NULL, t)));
        RevertToSelf();
        printf("\n");
        sprintf(label, "dup 0x%08lx check", ACCESSES[i]);
        check(label, sd, t, FILE_READ_DATA);
        CloseHandle(t);
    }
    CloseHandle(process);
}

/* The descriptors: %s is the token's user. */
static const char *const DESCRIPTORS[][2] = {
    {"own-allow-all", "O:%sG:%sD:(A;;FA;;;WD)"},
    {"own-empty", "O:%sG:%sD:"},
    {"own-none", "O:%sG:%s"},
    {"own-null", "O:%sG:%sD:NO_ACCESS_CONTROL"},
    {"own-allow-read", "O:%sG:%sD:(A;;FR;;;WD)"},
    {"own-deny-owner-rights", "O:%sG:%sD:(D;;0x60000;;;WD)(A;;FA;;;WD)"},
    {"own-deny-all", "O:%sG:%sD:(D;;FA;;;WD)"},
    {"own-deny-all-generic", "O:%sG:%sD:(D;;GA;;;WD)"},
    {"own-deny-read-control", "O:%sG:%sD:(D;;0x20000;;;WD)(A;;FA;;;WD)"},
    {"own-deny-after-allow", "O:%sG:%sD:(A;;FA;;;WD)(D;;0x60000;;;WD)"},
    {"own-owner-rights-allow-data", "O:%sG:%sD:(A;;0x1;;;OW)"},
    {"own-owner-rights-allow-data-all", "O:%sG:%sD:(A;;0x1;;;OW)(A;;FA;;;WD)"},
    {"own-owner-rights-deny-dac", "O:%sG:%sD:(D;;0x40000;;;OW)(A;;FA;;;WD)"},
    {"own-owner-rights-allow-read-control", "O:%sG:%sD:(A;;0x20000;;;OW)"},
    {"system-allow-all", "O:SYG:SYD:(A;;FA;;;WD)"},
    {"system-empty", "O:SYG:SYD:"},
    {"system-allow-read", "O:SYG:SYD:(A;;FR;;;WD)"},
    {"system-deny-owner-rights", "O:SYG:SYD:(D;;0x60000;;;WD)(A;;FA;;;WD)"},
    {"system-owner-rights-allow", "O:SYG:SYD:(A;;FA;;;OW)"},
};

static void checks(HANDLE token, const char *user)
{
    static const ACCESS_MASK WANTS[] = {
        0, FILE_READ_DATA, READ_CONTROL, WRITE_DAC, READ_CONTROL | WRITE_DAC, WRITE_OWNER, DELETE, READ_CONTROL | FILE_READ_DATA, FILE_ALL_ACCESS,
        MAXIMUM_ALLOWED, MAXIMUM_ALLOWED | READ_CONTROL, MAXIMUM_ALLOWED | FILE_READ_DATA, ACCESS_SYSTEM_SECURITY, 0x00200000, GENERIC_READ,
    };
    size_t d, w;
    for (d = 0; d < sizeof DESCRIPTORS / sizeof DESCRIPTORS[0]; d++) {
        char sddl[256], label[64];
        PSECURITY_DESCRIPTOR sd = NULL;
        sprintf(sddl, DESCRIPTORS[d][1], user, user);
        if (!ConvertStringSecurityDescriptorToSecurityDescriptorA(sddl, SDDL_REVISION_1, &sd, NULL)) {
            printf("check %s: no descriptor %lu\n", DESCRIPTORS[d][0], GetLastError());
            continue;
        }
        sprintf(label, "check %s", DESCRIPTORS[d][0]);
        for (w = 0; w < sizeof WANTS / sizeof WANTS[0]; w++) check(label, sd, token, WANTS[w]);
        LocalFree(sd);
    }
}

int main(void)
{
    HANDLE process = NULL, token = NULL;
    BYTE info[256];
    DWORD len = sizeof everyone;
    char *user = NULL, sddl[256];
    PSECURITY_DESCRIPTOR sd = NULL;
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("arch %d\n", (int)(sizeof(void *) * 8));
    CreateWellKnownSid(WinWorldSid, NULL, everyone, &len);
    OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE | TOKEN_QUERY, &process);
    GetTokenInformation(process, TokenUser, info, sizeof info, &len);
    ConvertSidToStringSidA(((TOKEN_USER *)info)->User.Sid, &user);
    DuplicateTokenEx(process, TOKEN_QUERY, NULL, SecurityImpersonation, TokenImpersonation, &token);
    opens();
    sprintf(sddl, "O:%sG:%sD:(A;;FA;;;WD)", user, user);
    ConvertStringSecurityDescriptorToSecurityDescriptorA(sddl, SDDL_REVISION_1, &sd, NULL);
    dups(sd);
    checks(token, user);
    printf("done\n");
    return 0;
}
