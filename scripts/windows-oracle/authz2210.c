/* authz2210.c: what AUTHZ answers for the calls the MSYS2 (Cygwin)
 * runtime makes to learn a user's rights on a file (#2210;
 * winsup/cygwin/sec/helper.cc, authz_ctx::get_user_attribute):
 * AuthzInitializeResourceManager(AUTHZ_RM_FLAG_NO_AUDIT), a client
 * context from the process's token and from a SID, AuthzAccessCheck with
 * MAXIMUM_ALLOWED and with specific rights, AuthzFreeContext and
 * AuthzFreeResourceManager; and what goes wrong (NULL outs, bad handles,
 * a descriptor without an owner).
 *
 * Contexts: `token` the process's own token, `lua` that token filtered
 * as User Account Control filters an administrator's (LUA_TOKEN: the
 * Administrators group for deny only), `std` from the SID of a standard
 * user the workflow made (a member of Users only), `world` from the SID
 * Everyone. Each descriptor is SDDL with `ME` standing for the context's
 * user. SIDs of the machine's account domain are printed as
 * `<domain>-RID`, the user's and the computer's names never.
 *
 * cl /nologo /W3 authz2210.c authz.lib advapi32.lib
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <authz.h>
#include <sddl.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

#pragma comment(lib, "authz.lib")
#pragma comment(lib, "advapi32.lib")

static WCHAR domain_prefix[128]; /* S-1-5-21-a-b-c */

/* A SID's text, the account domain's part as <domain>. */
static void print_sid(PSID sid)
{
    LPWSTR text = NULL;
    if (!sid) { printf("NULL"); return; }
    if (!ConvertSidToStringSidW(sid, &text)) { printf("?"); return; }
    size_t n = wcslen(domain_prefix);
    if (n && _wcsnicmp(text, domain_prefix, n) == 0 && text[n] == L'-')
        printf("<domain>%ls", text + n);
    else
        printf("%ls", text);
    LocalFree(text);
}

static PSID sid_of(const WCHAR *text)
{
    PSID sid = NULL;
    ConvertStringSidToSidW(text, &sid);
    return sid;
}

/* The descriptor `sddl` with every `ME` the SID `me`. */
static PSECURITY_DESCRIPTOR descriptor(const WCHAR *sddl, PSID me)
{
    WCHAR out[1024], *mine = NULL;
    size_t o = 0;
    ConvertSidToStringSidW(me, &mine);
    for (const WCHAR *p = sddl; *p && o < 1000; ) {
        if (p[0] == L'M' && p[1] == L'E') {
            for (const WCHAR *m = mine; *m; m++) out[o++] = *m;
            p += 2;
        } else {
            out[o++] = *p++;
        }
    }
    out[o] = 0;
    LocalFree(mine);
    PSECURITY_DESCRIPTOR sd = NULL;
    if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(out, SDDL_REVISION_1, &sd, NULL)) {
        printf("sddl-failed %lu\n", GetLastError());
        return NULL;
    }
    return sd;
}

static const struct { const char *name; const WCHAR *sddl; } SDS[] = {
    /* A file the user made, 644 as the runtime writes it. */
    { "own644", L"O:MEG:MED:(A;;0x1f019f;;;ME)(A;;0x120089;;;BU)(A;;0x120089;;;WD)" },
    /* Full control for the user. */
    { "ownfull", L"O:MED:(A;;FA;;;ME)" },
    /* A system file: Administrators and SYSTEM all, Users read and run. */
    { "system", L"O:BAG:SYD:(A;;FA;;;BA)(A;;FA;;;SY)(A;;0x1200a9;;;BU)" },
    /* Administrators only. */
    { "adminonly", L"O:BAG:SYD:(A;;FA;;;BA)(A;;FA;;;SY)" },
    /* An empty DACL, the user the owner and not. */
    { "emptyown", L"O:MEG:MED:" },
    { "emptyother", L"O:SYG:SYD:" },
    /* A NULL DACL. */
    { "nulldacl", L"O:SYG:SYD:NO_ACCESS_CONTROL" },
    /* Write denied to the user before Everyone's all. */
    { "denywrite", L"O:SYG:SYD:(D;;0x116;;;ME)(A;;FA;;;WD)" },
    /* Everyone's all before the denial (it comes too late). */
    { "denylate", L"O:SYG:SYD:(A;;FA;;;WD)(D;;0x116;;;ME)" },
    /* Generic rights in an entry (Authz maps none). */
    { "generic", L"O:SYG:SYD:(A;;GR;;;WD)" },
    { "genericall", L"O:SYG:SYD:(A;;GA;;;WD)" },
    /* An inherit-only entry counts for nothing. */
    { "inheritonly", L"O:SYG:SYD:(A;IO;FA;;;WD)(A;;FR;;;WD)" },
    /* The owner denied READ_CONTROL and WRITE_DAC. */
    { "ownerdenied", L"O:MEG:MED:(D;;0x60000;;;ME)(A;;FR;;;ME)" },
    /* OWNER RIGHTS (S-1-3-4) take the owner's implicit rights away. */
    { "ownerrights", L"O:MEG:MED:(A;;FR;;;OW)(A;;FA;;;WD)" },
    /* Authenticated Users, INTERACTIVE, Users, Administrators. */
    { "authusers", L"O:SYG:SYD:(A;;FR;;;AU)" },
    { "interactive", L"O:SYG:SYD:(A;;FR;;;IU)" },
    { "users", L"O:SYG:SYD:(A;;FR;;;BU)" },
    { "admins", L"O:SYG:SYD:(A;;FA;;;BA)" },
    { "denyadmins", L"O:SYG:SYD:(D;;FW;;;BA)(A;;FA;;;WD)" },
    /* No owner, no group. */
    { "noowner", L"D:(A;;FA;;;WD)" },
    { "nogroup", L"O:SYD:(A;;FA;;;WD)" },
    /* A mandatory label: High, no write up. */
    { "highlabel", L"O:SYG:SYD:(A;;FA;;;WD)S:(ML;;NW;;;HI)" },
};

static const DWORD DESIRED[] = { MAXIMUM_ALLOWED, FILE_READ_DATA, FILE_WRITE_DATA, 0x120089, GENERIC_READ,
    READ_CONTROL | WRITE_DAC, MAXIMUM_ALLOWED | FILE_WRITE_DATA, 0 };

static void groups_of(const char *name, AUTHZ_CLIENT_CONTEXT_HANDLE ctx)
{
    static BYTE buffer[16384];
    DWORD needed = 0;
    if (!AuthzGetInformationFromContext(ctx, AuthzContextInfoUserSid, sizeof buffer, &needed, buffer)) {
        printf("info %s user failed %lu\n", name, GetLastError());
    } else {
        printf("info %s user ", name);
        print_sid(((TOKEN_USER *)buffer)->User.Sid);
        printf(" attributes=0x%lx\n", ((TOKEN_USER *)buffer)->User.Attributes);
    }
    if (!AuthzGetInformationFromContext(ctx, AuthzContextInfoGroupsSids, sizeof buffer, &needed, buffer)) {
        printf("info %s groups failed %lu\n", name, GetLastError());
        return;
    }
    TOKEN_GROUPS *g = (TOKEN_GROUPS *)buffer;
    printf("info %s groups %lu\n", name, g->GroupCount);
    for (DWORD i = 0; i < g->GroupCount; i++) {
        printf("info %s group ", name);
        print_sid(g->Groups[i].Sid);
        printf(" attributes=0x%lx\n", g->Groups[i].Attributes);
    }
    if (AuthzGetInformationFromContext(ctx, AuthzContextInfoRestrictedSids, sizeof buffer, &needed, buffer))
        printf("info %s restricted %lu\n", name, ((TOKEN_GROUPS *)buffer)->GroupCount);
}

static void check(const char *ctx_name, AUTHZ_CLIENT_CONTEXT_HANDLE ctx, PSID me)
{
    for (size_t s = 0; s < sizeof SDS / sizeof SDS[0]; s++) {
        PSECURITY_DESCRIPTOR sd = descriptor(SDS[s].sddl, me);
        if (!sd) continue;
        for (size_t d = 0; d < sizeof DESIRED / sizeof DESIRED[0]; d++) {
            ACCESS_MASK granted = 0xDEADBEEF;
            DWORD error = 0xDEADBEEF;
            AUTHZ_ACCESS_REQUEST req = { DESIRED[d], NULL, NULL, 0, NULL };
            AUTHZ_ACCESS_REPLY repl = { 1, &granted, NULL, &error };
            SetLastError(0xDEADBEEF);
            BOOL ret = AuthzAccessCheck(0, ctx, &req, NULL, sd, NULL, 0, &repl, NULL);
            DWORD last = GetLastError();
            printf("check %s %s desired=0x%lx ret=%d last=%lu granted=0x%lx error=%lu\n", ctx_name, SDS[s].name,
                DESIRED[d], ret, ret ? 0 : last, granted, error);
        }
        LocalFree(sd);
    }
}

static AUTHZ_CLIENT_CONTEXT_HANDLE from_token(const char *name, HANDLE token, AUTHZ_RESOURCE_MANAGER_HANDLE rm)
{
    AUTHZ_CLIENT_CONTEXT_HANDLE ctx = NULL;
    LUID zero = { 0, 0 };
    SetLastError(0xDEADBEEF);
    BOOL ret = AuthzInitializeContextFromToken(0, token, rm, NULL, zero, NULL, &ctx);
    printf("fromtoken %s ret=%d last=%lu ctx=%s\n", name, ret, ret ? 0 : GetLastError(), ctx ? "set" : "NULL");
    return ret ? ctx : NULL;
}

static AUTHZ_CLIENT_CONTEXT_HANDLE from_sid(const char *name, PSID sid, AUTHZ_RESOURCE_MANAGER_HANDLE rm, DWORD flags)
{
    AUTHZ_CLIENT_CONTEXT_HANDLE ctx = NULL;
    LUID zero = { 0, 0 };
    SetLastError(0xDEADBEEF);
    BOOL ret = AuthzInitializeContextFromSid(flags, sid, rm, NULL, zero, NULL, &ctx);
    printf("fromsid %s flags=0x%lx ret=%d last=%lu ctx=%s\n", name, flags, ret, ret ? 0 : GetLastError(), ctx ? "set" : "NULL");
    return ret ? ctx : NULL;
}

static void bad_calls(AUTHZ_RESOURCE_MANAGER_HANDLE rm, AUTHZ_CLIENT_CONTEXT_HANDLE ctx, PSID me)
{
    PSECURITY_DESCRIPTOR sd = descriptor(L"O:MED:(A;;FA;;;ME)", me);
    ACCESS_MASK granted = 0xDEADBEEF;
    DWORD error = 0xDEADBEEF;
    AUTHZ_ACCESS_REQUEST req = { MAXIMUM_ALLOWED, NULL, NULL, 0, NULL };
    AUTHZ_ACCESS_REPLY repl = { 1, &granted, NULL, &error };
    BOOL ret;

#define CASE(label, call) \
    granted = 0xDEADBEEF; error = 0xDEADBEEF; SetLastError(0xDEADBEEF); \
    __try { ret = (call); printf("bad %s ret=%d last=%lu granted=0x%lx error=%lu\n", label, ret, ret ? 0 : GetLastError(), granted, error); } \
    __except (EXCEPTION_EXECUTE_HANDLER) { printf("bad %s exception=0x%lx\n", label, GetExceptionCode()); }

    CASE("check-null-ctx", AuthzAccessCheck(0, NULL, &req, NULL, sd, NULL, 0, &repl, NULL));
    CASE("check-bad-ctx", AuthzAccessCheck(0, (AUTHZ_CLIENT_CONTEXT_HANDLE)rm, &req, NULL, sd, NULL, 0, &repl, NULL));
    CASE("check-null-request", AuthzAccessCheck(0, ctx, NULL, NULL, sd, NULL, 0, &repl, NULL));
    CASE("check-null-reply", AuthzAccessCheck(0, ctx, &req, NULL, sd, NULL, 0, NULL, NULL));
    CASE("check-null-sd", AuthzAccessCheck(0, ctx, &req, NULL, NULL, NULL, 0, &repl, NULL));
    CASE("check-flags-1", AuthzAccessCheck(1, ctx, &req, NULL, sd, NULL, 0, &repl, NULL));
    CASE("check-flags-2", AuthzAccessCheck(2, ctx, &req, NULL, sd, NULL, 0, &repl, NULL));
    repl.ResultListLength = 0;
    CASE("check-results-0", AuthzAccessCheck(0, ctx, &req, NULL, sd, NULL, 0, &repl, NULL));
    repl.ResultListLength = 1;
    {
        /* An absolute descriptor, as InitializeSecurityDescriptor makes. */
        SECURITY_DESCRIPTOR abs;
        InitializeSecurityDescriptor(&abs, SECURITY_DESCRIPTOR_REVISION);
        SetSecurityDescriptorOwner(&abs, me, FALSE);
        SetSecurityDescriptorDacl(&abs, TRUE, NULL, FALSE);
        CASE("check-absolute-nulldacl", AuthzAccessCheck(0, ctx, &req, NULL, &abs, NULL, 0, &repl, NULL));
    }
    {
        BYTE junk[64];
        memset(junk, 0x55, sizeof junk);
        CASE("check-junk-sd", AuthzAccessCheck(0, ctx, &req, NULL, (PSECURITY_DESCRIPTOR)junk, NULL, 0, &repl, NULL));
    }
    LocalFree(sd);

    LUID zero = { 0, 0 };
    AUTHZ_CLIENT_CONTEXT_HANDLE out = (AUTHZ_CLIENT_CONTEXT_HANDLE)(ULONG_PTR)0x1234;
    HANDLE token = NULL;
    OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token);
#define CTX(label, call) \
    out = (AUTHZ_CLIENT_CONTEXT_HANDLE)(ULONG_PTR)0x1234; SetLastError(0xDEADBEEF); \
    __try { ret = (call); printf("bad %s ret=%d last=%lu out=%s\n", label, ret, ret ? 0 : GetLastError(), \
        out == (AUTHZ_CLIENT_CONTEXT_HANDLE)(ULONG_PTR)0x1234 ? "untouched" : out ? "set" : "NULL"); \
        if (ret && out && out != (AUTHZ_CLIENT_CONTEXT_HANDLE)(ULONG_PTR)0x1234) AuthzFreeContext(out); } \
    __except (EXCEPTION_EXECUTE_HANDLER) { printf("bad %s exception=0x%lx\n", label, GetExceptionCode()); }

    CTX("fromtoken-null-rm", AuthzInitializeContextFromToken(0, token, NULL, NULL, zero, NULL, &out));
    CTX("fromtoken-null-token", AuthzInitializeContextFromToken(0, NULL, rm, NULL, zero, NULL, &out));
    CTX("fromtoken-bad-token", AuthzInitializeContextFromToken(0, (HANDLE)(ULONG_PTR)0x7FF8, rm, NULL, zero, NULL, &out));
    CTX("fromtoken-process-handle", AuthzInitializeContextFromToken(0, GetCurrentProcess(), rm, NULL, zero, NULL, &out));
    CTX("fromtoken-null-out", AuthzInitializeContextFromToken(0, token, rm, NULL, zero, NULL, NULL));
    CTX("fromtoken-flags-8", AuthzInitializeContextFromToken(8, token, rm, NULL, zero, NULL, &out));
    {
        HANDLE dup_only = NULL;
        OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE, &dup_only);
        CTX("fromtoken-no-query", AuthzInitializeContextFromToken(0, dup_only, rm, NULL, zero, NULL, &out));
        CloseHandle(dup_only);
    }
    CTX("fromsid-null-sid", AuthzInitializeContextFromSid(0, NULL, rm, NULL, zero, NULL, &out));
    CTX("fromsid-null-rm", AuthzInitializeContextFromSid(0, me, NULL, NULL, zero, NULL, &out));
    CTX("fromsid-null-out", AuthzInitializeContextFromSid(0, me, rm, NULL, zero, NULL, NULL));
    {
        BYTE junk[32];
        memset(junk, 0x55, sizeof junk);
        CTX("fromsid-junk-sid", AuthzInitializeContextFromSid(0, (PSID)junk, rm, NULL, zero, NULL, &out));
    }
    {
        PSID unknown = sid_of(L"S-1-5-21-1-2-3-1234");
        CTX("fromsid-unknown-account", AuthzInitializeContextFromSid(0, unknown, rm, NULL, zero, NULL, &out));
        LocalFree(unknown);
    }
    {
        PSID system = sid_of(L"S-1-5-18");
        CTX("fromsid-system", AuthzInitializeContextFromSid(0, system, rm, NULL, zero, NULL, &out));
        LocalFree(system);
    }
    CloseHandle(token);

#define FREE(label, call) \
    SetLastError(0xDEADBEEF); \
    __try { ret = (call); printf("bad %s ret=%d last=%lu\n", label, ret, ret ? 0 : GetLastError()); } \
    __except (EXCEPTION_EXECUTE_HANDLER) { printf("bad %s exception=0x%lx\n", label, GetExceptionCode()); }

    FREE("freecontext-null", AuthzFreeContext(NULL));
    FREE("freerm-null", AuthzFreeResourceManager(NULL));
}

int main(void)
{
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("arch %d\n", (int)(sizeof(void *) * 8));

    HANDLE token = NULL;
    OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY | TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY, &token);
    BYTE ub[256];
    DWORD len = 0;
    GetTokenInformation(token, TokenUser, ub, sizeof ub, &len);
    PSID me = ((TOKEN_USER *)ub)->User.Sid;
    {
        LPWSTR text = NULL;
        ConvertSidToStringSidW(me, &text);
        /* The account domain: the user's SID without its relative id. */
        wcsncpy_s(domain_prefix, 128, text, _TRUNCATE);
        WCHAR *dash = wcsrchr(domain_prefix, L'-');
        if (dash) *dash = 0;
        LocalFree(text);
    }
    TOKEN_ELEVATION_TYPE type = 0;
    GetTokenInformation(token, TokenElevationType, &type, sizeof type, &len);
    printf("token elevationtype=%d user=", (int)type);
    print_sid(me);
    printf("\n");

    /* The resource manager. */
    AUTHZ_RESOURCE_MANAGER_HANDLE rm = NULL;
    BOOL ret;
    SetLastError(0xDEADBEEF);
    ret = AuthzInitializeResourceManager(AUTHZ_RM_FLAG_NO_AUDIT, NULL, NULL, NULL, NULL, &rm);
    printf("rm noaudit ret=%d last=%lu rm=%s\n", ret, ret ? 0 : GetLastError(), rm ? "set" : "NULL");
    {
        AUTHZ_RESOURCE_MANAGER_HANDLE other = NULL;
        SetLastError(0xDEADBEEF);
        ret = AuthzInitializeResourceManager(0, NULL, NULL, NULL, NULL, &other);
        printf("rm audit ret=%d last=%lu rm=%s\n", ret, ret ? 0 : GetLastError(), other ? "set" : "NULL");
        if (ret) AuthzFreeResourceManager(other);
        other = NULL;
        SetLastError(0xDEADBEEF);
        ret = AuthzInitializeResourceManager(AUTHZ_RM_FLAG_NO_AUDIT, NULL, NULL, NULL, L"otw", &other);
        printf("rm named ret=%d last=%lu rm=%s\n", ret, ret ? 0 : GetLastError(), other ? "set" : "NULL");
        if (ret) AuthzFreeResourceManager(other);
        other = NULL;
        SetLastError(0xDEADBEEF);
        ret = AuthzInitializeResourceManager(0x80, NULL, NULL, NULL, NULL, &other);
        printf("rm badflags ret=%d last=%lu rm=%s\n", ret, ret ? 0 : GetLastError(), other ? "set" : "NULL");
        if (ret) AuthzFreeResourceManager(other);
        SetLastError(0xDEADBEEF);
        __try {
            ret = AuthzInitializeResourceManager(AUTHZ_RM_FLAG_NO_AUDIT, NULL, NULL, NULL, NULL, NULL);
            printf("rm nullout ret=%d last=%lu\n", ret, ret ? 0 : GetLastError());
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            printf("rm nullout exception=0x%lx\n", GetExceptionCode());
        }
    }

    /* The contexts. */
    AUTHZ_CLIENT_CONTEXT_HANDLE c_token = from_token("token", token, rm);
    HANDLE lua = NULL;
    if (!CreateRestrictedToken(token, LUA_TOKEN, 0, NULL, 0, NULL, 0, NULL, &lua))
        printf("lua failed %lu\n", GetLastError());
    AUTHZ_CLIENT_CONTEXT_HANDLE c_lua = lua ? from_token("lua", lua, rm) : NULL;

    PSID std_sid = NULL;
    {
        static BYTE sb[SECURITY_MAX_SID_SIZE];
        DWORD sl = sizeof sb;
        WCHAR dom[256];
        DWORD dl = 256;
        SID_NAME_USE use;
        if (LookupAccountNameW(NULL, L"otwstd2210", sb, &sl, dom, &dl, &use))
            std_sid = (PSID)sb;
        else
            printf("std lookup failed %lu\n", GetLastError());
    }
    AUTHZ_CLIENT_CONTEXT_HANDLE c_std = std_sid ? from_sid("std", std_sid, rm, 0) : NULL;
    AUTHZ_CLIENT_CONTEXT_HANDLE c_me = from_sid("me", me, rm, 0);
    PSID world = sid_of(L"S-1-1-0");
    AUTHZ_CLIENT_CONTEXT_HANDLE c_world = from_sid("world", world, rm, 0);
    /* AUTHZ_SKIP_TOKEN_GROUPS: the SID alone. */
    AUTHZ_CLIENT_CONTEXT_HANDLE c_std_skip = std_sid ? from_sid("stdskip", std_sid, rm, 2) : NULL;

    if (c_token) groups_of("token", c_token);
    if (c_lua) groups_of("lua", c_lua);
    if (c_std) groups_of("std", c_std);
    if (c_me) groups_of("me", c_me);
    if (c_world) groups_of("world", c_world);
    if (c_std_skip) groups_of("stdskip", c_std_skip);

    if (c_token) check("token", c_token, me);
    if (c_lua) check("lua", c_lua, me);
    if (c_std) check("std", c_std, std_sid);
    if (c_me) check("me", c_me, me);
    if (c_world) check("world", c_world, world);

    if (c_token) bad_calls(rm, c_token, me);

    SetLastError(0xDEADBEEF);
    ret = c_token ? AuthzFreeContext(c_token) : 0;
    printf("free context ret=%d last=%lu\n", ret, ret ? 0 : GetLastError());
    if (c_lua) AuthzFreeContext(c_lua);
    if (c_std) AuthzFreeContext(c_std);
    if (c_me) AuthzFreeContext(c_me);
    if (c_world) AuthzFreeContext(c_world);
    if (c_std_skip) AuthzFreeContext(c_std_skip);
    SetLastError(0xDEADBEEF);
    ret = AuthzFreeResourceManager(rm);
    printf("free rm ret=%d last=%lu\n", ret, ret ? 0 : GetLastError());
    printf("done\n");
    return 0;
}
