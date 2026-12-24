/* netapi1988.c: what NETAPI32 answers on a standalone (workgroup)
 * machine for the calls the MSYS2 (Cygwin) runtime makes for the
 * current user and its groups (#1988; winsup/cygwin/uinfo.cc):
 * NetUserGetInfo at each level, NetLocalGroupGetInfo, NetUserGetLocalGroups,
 * NetUserGetGroups, DsGetDcNameW, NetGetDCName, DsEnumerateDomainTrustsW
 * and the NetApiBuffer* calls; then NTDLL's NtSetValueKey.
 *
 * Each answer is printed as its layout only: per field its offset in the
 * structure, its kind, for a pointer NULL or where it lies from the
 * block's start and its length in characters, for a DWORD its value.
 * Texts are printed only with the user's and the computer's names
 * replaced by <user> and <computer>; a SID only as its sub-authority
 * count and whether it starts with the account domain's (no SIDs, no
 * account names are printed).
 *
 * cl /nologo /W3 netapi1988.c netapi32.lib advapi32.lib
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <lm.h>
#include <dsgetdc.h>
#include <stddef.h>
#include <stdio.h>
#include <wchar.h>

static WCHAR user[256], computer[256];

/* `text` with the user's and computer's names replaced. */
static void censored(const WCHAR *text)
{
    const WCHAR *p = text;
    size_t un = wcslen(user), cn = wcslen(computer);
    while (*p) {
        if (un && _wcsnicmp(p, user, un) == 0) {
            printf("<user>");
            p += un;
        } else if (cn && _wcsnicmp(p, computer, cn) == 0) {
            printf("<computer>");
            p += cn;
        } else {
            if (*p < 128) putchar((char)*p);
            else printf("\\u%04x", *p);
            p++;
        }
    }
}

enum kind { STR, DW, SIDP, HOURS, BOOLV, END };
struct field { const char *name; enum kind kind; size_t at; int secret; };

#define S(T, f) { #f, STR, offsetof(T, f), 0 }
#define SX(T, f) { #f, STR, offsetof(T, f), 1 }
#define D(T, f) { #f, DW, offsetof(T, f), 0 }
#define DX(T, f) { #f, DW, offsetof(T, f), 1 }
#define P(T, f) { #f, SIDP, offsetof(T, f), 0 }
#define H(T, f) { #f, HOURS, offsetof(T, f), 0 }
#define E { 0, END, 0, 0 }

static const struct field u0[] = { S(USER_INFO_0, usri0_name), E };
static const struct field u1[] = {
    S(USER_INFO_1, usri1_name), S(USER_INFO_1, usri1_password), DX(USER_INFO_1, usri1_password_age),
    D(USER_INFO_1, usri1_priv), S(USER_INFO_1, usri1_home_dir), SX(USER_INFO_1, usri1_comment),
    D(USER_INFO_1, usri1_flags), S(USER_INFO_1, usri1_script_path), E };
#define U23(T, p) \
    S(T, p##_name), S(T, p##_password), DX(T, p##_password_age), D(T, p##_priv), S(T, p##_home_dir), \
    SX(T, p##_comment), D(T, p##_flags), S(T, p##_script_path), D(T, p##_auth_flags), SX(T, p##_full_name), \
    S(T, p##_usr_comment), S(T, p##_parms), S(T, p##_workstations), DX(T, p##_last_logon), \
    DX(T, p##_last_logoff), D(T, p##_acct_expires), D(T, p##_max_storage), D(T, p##_units_per_week), \
    H(T, p##_logon_hours), DX(T, p##_bad_pw_count), DX(T, p##_num_logons), S(T, p##_logon_server), \
    D(T, p##_country_code), D(T, p##_code_page)
static const struct field u2[] = { U23(USER_INFO_2, usri2), E };
static const struct field u3[] = {
    U23(USER_INFO_3, usri3), DX(USER_INFO_3, usri3_user_id), D(USER_INFO_3, usri3_primary_group_id),
    S(USER_INFO_3, usri3_profile), S(USER_INFO_3, usri3_home_dir_drive), D(USER_INFO_3, usri3_password_expired), E };
static const struct field u4[] = {
    U23(USER_INFO_4, usri4), P(USER_INFO_4, usri4_user_sid), D(USER_INFO_4, usri4_primary_group_id),
    S(USER_INFO_4, usri4_profile), S(USER_INFO_4, usri4_home_dir_drive), D(USER_INFO_4, usri4_password_expired), E };
static const struct field u10[] = {
    S(USER_INFO_10, usri10_name), SX(USER_INFO_10, usri10_comment), S(USER_INFO_10, usri10_usr_comment),
    SX(USER_INFO_10, usri10_full_name), E };
static const struct field u20[] = {
    S(USER_INFO_20, usri20_name), SX(USER_INFO_20, usri20_full_name), SX(USER_INFO_20, usri20_comment),
    D(USER_INFO_20, usri20_flags), DX(USER_INFO_20, usri20_user_id), E };
static const struct field u23[] = {
    S(USER_INFO_23, usri23_name), SX(USER_INFO_23, usri23_full_name), SX(USER_INFO_23, usri23_comment),
    D(USER_INFO_23, usri23_flags), P(USER_INFO_23, usri23_user_sid), E };
static const struct field u24[] = {
    { "usri24_internet_identity", DW, offsetof(USER_INFO_24, usri24_internet_identity), 0 },
    D(USER_INFO_24, usri24_flags), S(USER_INFO_24, usri24_internet_provider_name),
    S(USER_INFO_24, usri24_internet_principal_name), P(USER_INFO_24, usri24_user_sid), E };
static const struct field g0[] = { S(LOCALGROUP_INFO_0, lgrpi0_name), E };
static const struct field g1[] = { S(LOCALGROUP_INFO_1, lgrpi1_name), SX(LOCALGROUP_INFO_1, lgrpi1_comment), E };
static const struct field g1002[] = { SX(LOCALGROUP_INFO_1002, lgrpi1002_comment), E };
static const struct field lg0[] = { S(LOCALGROUP_USERS_INFO_0, lgrui0_name), E };
static const struct field gu0[] = { S(GROUP_USERS_INFO_0, grui0_name), E };
static const struct field gu1[] = { S(GROUP_USERS_INFO_1, grui1_name), D(GROUP_USERS_INFO_1, grui1_attributes), E };

static PSID domain_sid;

/* One structure at `s` of the block at `block` (its size `size`). */
static void layout(const struct field *f, const BYTE *block, const BYTE *s, DWORD size)
{
    for (; f->kind != END; f++) {
        const void *p = *(const void *const *)(s + f->at);
        printf("  %s@%u", f->name, (unsigned)f->at);
        switch (f->kind) {
        case STR:
            if (p == NULL) {
                printf(" NULL");
                break;
            }
            printf(" ->%ld", (long)((const BYTE *)p - block));
            if ((const BYTE *)p < block || (const BYTE *)p >= block + size) printf(" (outside)");
            printf(" len=%u", (unsigned)wcslen((const WCHAR *)p));
            if (!f->secret) {
                printf(" \"");
                censored((const WCHAR *)p);
                printf("\"");
            }
            if (_wcsicmp((const WCHAR *)p, user) == 0) printf(" (=user)");
            break;
        case DW:
            if (f->secret) printf(" dword=%s", *(const DWORD *)(s + f->at) ? "nonzero" : "0");
            else printf(" dword=0x%lx", *(const DWORD *)(s + f->at));
            break;
        case SIDP:
            if (p == NULL) {
                printf(" NULL");
                break;
            }
            printf(" ->%ld subs=%u", (long)((const BYTE *)p - block), *GetSidSubAuthorityCount((PSID)p));
            if (domain_sid && *GetSidSubAuthorityCount((PSID)p) == 5) {
                DWORD rid = *GetSidSubAuthority((PSID)p, 4);
                printf(" in-domain=%d rid%s", EqualPrefixSid((PSID)p, domain_sid) ? 1 : 0, rid < 1000 ? "" : ">=1000");
                if (rid < 1000) printf("=%lu", rid);
            }
            printf(" length=%lu", GetLengthSid((PSID)p));
            break;
        case HOURS:
            if (p == NULL) {
                printf(" NULL");
                break;
            }
            {
                int i, all = 1;
                for (i = 0; i < 21; i++) all &= ((const BYTE *)p)[i] == 0xFF;
                printf(" ->%ld all-ff=%d", (long)((const BYTE *)p - block), all);
            }
            break;
        default:
            break;
        }
        printf("\n");
    }
}

static void dump(const char *label, NET_API_STATUS st, const struct field *f, BYTE *buf, size_t stride, DWORD count)
{
    DWORD size = 0, i;
    if (buf != NULL && buf != (BYTE *)1) NetApiBufferSize(buf, &size);
    printf("%s status=%lu buf=%s size=%lu", label, st, buf == NULL ? "NULL" : buf == (BYTE *)1 ? "untouched" : "set", size);
    if (count != (DWORD)-1) printf(" count=%lu", count);
    printf("\n");
    if (st == NERR_Success && buf != NULL && buf != (BYTE *)1 && f != NULL) {
        for (i = 0; i < (count == (DWORD)-1 ? 1 : count); i++) {
            printf(" [%lu]\n", i);
            layout(f, buf, buf + i * stride, size);
        }
    }
    if (buf != NULL && buf != (BYTE *)1) printf(" free=%lu\n", NetApiBufferFree(buf));
}

static void user_info(const char *label, const WCHAR *server, const WCHAR *name, DWORD level)
{
    BYTE *buf = (BYTE *)1;
    NET_API_STATUS st = NetUserGetInfo(server, name, level, &buf);
    const struct field *f = NULL;
    char text[128];
    switch (level) {
    case 0: f = u0; break;
    case 1: f = u1; break;
    case 2: f = u2; break;
    case 3: f = u3; break;
    case 4: f = u4; break;
    case 10: f = u10; break;
    case 20: f = u20; break;
    case 23: f = u23; break;
    case 24: f = u24; break;
    }
    sprintf(text, "NetUserGetInfo %s level=%lu", label, level);
    dump(text, st, f, buf, 0, (DWORD)-1);
}

static void group_info(const char *label, const WCHAR *server, const WCHAR *name, DWORD level)
{
    BYTE *buf = (BYTE *)1;
    NET_API_STATUS st = NetLocalGroupGetInfo(server, name, level, &buf);
    char text[128];
    sprintf(text, "NetLocalGroupGetInfo %s level=%lu", label, level);
    dump(text, st, level == 0 ? g0 : level == 1 ? g1 : level == 1002 ? g1002 : NULL, buf, 0, (DWORD)-1);
}

typedef LONG(NTAPI *SetValue)(HANDLE, void *, ULONG, ULONG, const void *, ULONG);
typedef struct { USHORT Length, MaximumLength; PWSTR Buffer; } USTR;

static void set(SetValue fn, const char *label, HANDLE key, const WCHAR *name, USHORT length, ULONG title, ULONG type, const void *data, ULONG size, int null_name)
{
    USTR u;
    LONG st;
    WCHAR read_name[64];
    BYTE back[64];
    DWORD kind = 0xDEAD, got = sizeof back, i;
    u.Length = length;
    u.MaximumLength = length;
    u.Buffer = (PWSTR)name;
    __try {
        st = fn(key, null_name ? NULL : &u, title, type, data, size);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        st = (LONG)GetExceptionCode();
        printf("NtSetValueKey %s raised 0x%08lX\n", label, (unsigned long)st);
        return;
    }
    printf("NtSetValueKey %s st=0x%08lX", label, (unsigned long)st);
    if (st == 0 && name != NULL && key != NULL && key != HKEY_CURRENT_USER) {
        memset(read_name, 0, sizeof read_name);
        memcpy(read_name, name, length < sizeof read_name - 2 ? length : sizeof read_name - 2);
        memset(back, 0xCC, sizeof back);
        printf(" query=%ld", RegQueryValueExW((HKEY)key, read_name, NULL, &kind, back, &got));
        printf(" type=0x%lx size=%lu data=", kind, got);
        for (i = 0; i < got && i < sizeof back; i++) printf("%02X", back[i]);
    }
    printf("\n");
}

static void ntset(void)
{
    SetValue fn = (SetValue)GetProcAddress(GetModuleHandleW(L"ntdll.dll"), "NtSetValueKey");
    HKEY key, read_only;
    DWORD four = 4;
    DWORD values = 0;
    const WCHAR hi[] = L"hi";
    if (RegCreateKeyExW(HKEY_CURRENT_USER, L"Software\\OtwProbe1988", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &key, NULL)) {
        printf("RegCreateKeyExW failed\n");
        return;
    }
    set(fn, "sz-with-nul", key, L"a", 2, 0, REG_SZ, hi, 6, 0);
    set(fn, "sz-no-nul", key, L"b", 2, 0, REG_SZ, hi, 4, 0);
    set(fn, "sz-odd", key, L"c", 2, 0, REG_SZ, hi, 5, 0);
    set(fn, "dword", key, L"d", 2, 0, REG_DWORD, &four, 4, 0);
    set(fn, "dword-short", key, L"e", 2, 0, REG_DWORD, &four, 2, 0);
    set(fn, "odd-type", key, L"f", 2, 0, 0x12345, &four, 4, 0);
    set(fn, "title-index", key, L"g", 2, 7, REG_BINARY, &four, 4, 0);
    set(fn, "empty-data-null", key, L"h", 2, 0, REG_BINARY, NULL, 0, 0);
    set(fn, "null-data-size4", key, L"i", 2, 0, REG_BINARY, NULL, 4, 0);
    set(fn, "default", key, L"", 0, 0, REG_SZ, hi, 6, 0);
    set(fn, "name-odd-length", key, L"jk", 3, 0, REG_DWORD, &four, 4, 0);
    set(fn, "name-backslash", key, L"l\\m", 6, 0, REG_DWORD, &four, 4, 0);
    set(fn, "name-not-terminated", key, L"nopq", 2, 0, REG_DWORD, &four, 4, 0);
    set(fn, "replace-kind", key, L"a", 2, 0, REG_DWORD, &four, 4, 0);
    set(fn, "null-name", key, NULL, 0, 0, REG_DWORD, &four, 4, 1);
    set(fn, "null-handle", NULL, L"a", 2, 0, REG_DWORD, &four, 4, 0);
    set(fn, "hkcu", (HANDLE)HKEY_CURRENT_USER, L"a", 2, 0, REG_DWORD, &four, 4, 0);
    if (RegOpenKeyExW(HKEY_CURRENT_USER, L"Software\\OtwProbe1988", 0, KEY_READ, &read_only) == 0) {
        set(fn, "read-only-handle", read_only, L"r", 2, 0, REG_DWORD, &four, 4, 0);
        RegCloseKey(read_only);
    }
    RegQueryInfoKeyW(key, NULL, NULL, NULL, NULL, NULL, NULL, &values, NULL, NULL, NULL, NULL);
    printf("values=%lu\n", values);
    RegCloseKey(key);
    RegDeleteKeyW(HKEY_CURRENT_USER, L"Software\\OtwProbe1988");
}

int main(void)
{
    DWORD n = 256, i, read, total;
    WCHAR server[300], bare[300], upper[256];
    static const DWORD levels[] = { 0, 1, 2, 3, 4, 10, 11, 20, 23, 24, 5, 99 };
    BYTE *buf;
    NET_API_STATUS st;
    HANDLE token;
    BYTE tu[256];
    PDOMAIN_CONTROLLER_INFOW dc;
    PDS_DOMAIN_TRUSTSW trusts;
    ULONG trust_count;
    LPVOID p;
    DWORD size;

    setvbuf(stdout, NULL, _IONBF, 0);
    GetUserNameW(user, &n);
    n = 256;
    GetComputerNameW(computer, &n);
    if (OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token) && GetTokenInformation(token, TokenUser, tu, sizeof tu, &n)) {
        PSID me = ((TOKEN_USER *)tu)->User.Sid;
        DWORD length = GetLengthSid(me);
        domain_sid = LocalAlloc(0, length);
        CopySid(length, domain_sid, me);
        printf("user rid%s\n", *GetSidSubAuthority(me, 4) < 1000 ? "<1000" : ">=1000");
    }
    printf("sizes x%u: ui0=%u ui1=%u ui2=%u ui3=%u ui4=%u ui10=%u ui20=%u ui23=%u ui24=%u lg0=%u lg1=%u lgu0=%u gu0=%u gu1=%u dci=%u\n",
           (unsigned)sizeof(void *) * 8, (unsigned)sizeof(USER_INFO_0), (unsigned)sizeof(USER_INFO_1), (unsigned)sizeof(USER_INFO_2),
           (unsigned)sizeof(USER_INFO_3), (unsigned)sizeof(USER_INFO_4), (unsigned)sizeof(USER_INFO_10), (unsigned)sizeof(USER_INFO_20),
           (unsigned)sizeof(USER_INFO_23), (unsigned)sizeof(USER_INFO_24), (unsigned)sizeof(LOCALGROUP_INFO_0),
           (unsigned)sizeof(LOCALGROUP_INFO_1), (unsigned)sizeof(LOCALGROUP_USERS_INFO_0), (unsigned)sizeof(GROUP_USERS_INFO_0),
           (unsigned)sizeof(GROUP_USERS_INFO_1), (unsigned)sizeof(DOMAIN_CONTROLLER_INFOW));

    for (i = 0; i < sizeof levels / sizeof *levels; i++) user_info("self", NULL, user, levels[i]);
    wcscpy(upper, user);
    _wcsupr(upper);
    user_info("self-upper", NULL, upper, 3);
    user_info("Administrator", NULL, L"Administrator", 3);
    user_info("Guest", NULL, L"Guest", 3);
    user_info("Guest", NULL, L"Guest", 24);
    user_info("unknown", NULL, L"NoSuchUserOtw1988", 3);
    user_info("unknown-bad-level", NULL, L"NoSuchUserOtw1988", 99);
    user_info("empty-name", NULL, L"", 3);
    user_info("null-name", NULL, NULL, 3);
    user_info("domain-prefixed", NULL, L".\\x", 3);
    user_info("empty-server", L"", user, 3);
    swprintf(server, 300, L"\\\\%ls", computer);
    user_info("server-\\\\computer", server, user, 3);
    swprintf(bare, 300, L"%ls", computer);
    user_info("server-computer", bare, user, 3);
    user_info("server-\\\\localhost", L"\\\\localhost", user, 3);
    user_info("server-\\\\127.0.0.1", L"\\\\127.0.0.1", user, 3);
    user_info("server-\\\\nosuchhost", L"\\\\nosuchhost-otw1988", user, 3);
    __try {
        st = NetUserGetInfo(NULL, user, 3, NULL);
        printf("NetUserGetInfo null-out status=%lu\n", st);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("NetUserGetInfo null-out raised 0x%08lX\n", GetExceptionCode());
    }

    group_info("Administrators", NULL, L"Administrators", 0);
    group_info("Administrators", NULL, L"Administrators", 1);
    group_info("administrators", NULL, L"administrators", 1);
    group_info("Administrators", NULL, L"Administrators", 1002);
    group_info("Administrators", NULL, L"Administrators", 2);
    group_info("Users", NULL, L"Users", 1);
    group_info("BUILTIN\\Users", NULL, L"BUILTIN\\Users", 1);
    group_info("unknown", NULL, L"NoSuchGroupOtw1988", 1);
    group_info("user-as-group", NULL, user, 1);
    group_info("Everyone", NULL, L"Everyone", 1);
    group_info("server-\\\\nosuchhost", L"\\\\nosuchhost-otw1988", L"Users", 1);

    buf = (BYTE *)1;
    read = total = 0xDEAD;
    st = NetUserGetLocalGroups(NULL, user, 0, LG_INCLUDE_INDIRECT, &buf, MAX_PREFERRED_LENGTH, &read, &total);
    printf("NetUserGetLocalGroups indirect read=%lu total=%lu\n", read, total);
    dump("NetUserGetLocalGroups indirect", st, lg0, buf, sizeof(LOCALGROUP_USERS_INFO_0), st ? (DWORD)-1 : read);
    buf = (BYTE *)1;
    st = NetUserGetLocalGroups(NULL, user, 0, 0, &buf, MAX_PREFERRED_LENGTH, &read, &total);
    printf("NetUserGetLocalGroups direct read=%lu total=%lu\n", read, total);
    dump("NetUserGetLocalGroups direct", st, lg0, buf, sizeof(LOCALGROUP_USERS_INFO_0), st ? (DWORD)-1 : read);
    buf = (BYTE *)1;
    st = NetUserGetLocalGroups(NULL, user, 1, 0, &buf, MAX_PREFERRED_LENGTH, &read, &total);
    dump("NetUserGetLocalGroups level1", st, NULL, buf, 0, (DWORD)-1);
    buf = (BYTE *)1;
    read = total = 0xDEAD;
    st = NetUserGetLocalGroups(NULL, L"NoSuchUserOtw1988", 0, 0, &buf, MAX_PREFERRED_LENGTH, &read, &total);
    printf("NetUserGetLocalGroups unknown read=%lu total=%lu\n", read, total);
    dump("NetUserGetLocalGroups unknown", st, NULL, buf, 0, (DWORD)-1);
    buf = (BYTE *)1;
    read = total = 0xDEAD;
    st = NetUserGetLocalGroups(NULL, user, 0, LG_INCLUDE_INDIRECT, &buf, 8, &read, &total);
    printf("NetUserGetLocalGroups small read=%lu total=%lu\n", read, total);
    dump("NetUserGetLocalGroups small", st, lg0, buf, sizeof(LOCALGROUP_USERS_INFO_0), st == 0 || st == ERROR_MORE_DATA ? read : (DWORD)-1);

    buf = (BYTE *)1;
    read = total = 0xDEAD;
    st = NetUserGetGroups(NULL, user, 0, &buf, MAX_PREFERRED_LENGTH, &read, &total);
    printf("NetUserGetGroups 0 read=%lu total=%lu\n", read, total);
    dump("NetUserGetGroups 0", st, gu0, buf, sizeof(GROUP_USERS_INFO_0), st ? (DWORD)-1 : read);
    buf = (BYTE *)1;
    st = NetUserGetGroups(NULL, user, 1, &buf, MAX_PREFERRED_LENGTH, &read, &total);
    printf("NetUserGetGroups 1 read=%lu total=%lu\n", read, total);
    dump("NetUserGetGroups 1", st, gu1, buf, sizeof(GROUP_USERS_INFO_1), st ? (DWORD)-1 : read);

    dc = (PDOMAIN_CONTROLLER_INFOW)1;
    st = DsGetDcNameW(NULL, NULL, NULL, NULL, 0, &dc);
    printf("DsGetDcNameW status=%lu out=%s\n", st, dc == NULL ? "NULL" : dc == (PDOMAIN_CONTROLLER_INFOW)1 ? "untouched" : "set");
    dc = (PDOMAIN_CONTROLLER_INFOW)1;
    st = DsGetDcNameW(NULL, L"WORKGROUP", NULL, NULL, DS_RETURN_FLAT_NAME, &dc);
    printf("DsGetDcNameW WORKGROUP status=%lu out=%s\n", st, dc == NULL ? "NULL" : dc == (PDOMAIN_CONTROLLER_INFOW)1 ? "untouched" : "set");
    buf = (BYTE *)1;
    st = NetGetDCName(NULL, NULL, &buf);
    printf("NetGetDCName status=%lu out=%s\n", st, buf == NULL ? "NULL" : buf == (BYTE *)1 ? "untouched" : "set");
    buf = (BYTE *)1;
    st = NetGetAnyDCName(NULL, NULL, &buf);
    printf("NetGetAnyDCName status=%lu out=%s\n", st, buf == NULL ? "NULL" : buf == (BYTE *)1 ? "untouched" : "set");
    trusts = (PDS_DOMAIN_TRUSTSW)1;
    trust_count = 0xDEAD;
    st = DsEnumerateDomainTrustsW(NULL, DS_DOMAIN_DIRECT_INBOUND | DS_DOMAIN_DIRECT_OUTBOUND | DS_DOMAIN_IN_FOREST, &trusts, &trust_count);
    printf("DsEnumerateDomainTrustsW status=%lu out=%s count=0x%lx\n", st,
           trusts == NULL ? "NULL" : trusts == (PDS_DOMAIN_TRUSTSW)1 ? "untouched" : "set", trust_count);
    if (st == 0 && trusts != NULL) NetApiBufferFree(trusts);

    p = (LPVOID)1;
    st = NetApiBufferAllocate(10, &p);
    size = 0xDEAD;
    printf("NetApiBufferAllocate 10 status=%lu out=%s size-status=%lu", st, p == NULL ? "NULL" : p == (LPVOID)1 ? "untouched" : "set", NetApiBufferSize(p, &size));
    printf(" size=%lu aligned8=%d\n", size, ((ULONG_PTR)p & 7) == 0);
    printf("NetApiBufferReallocate 100 status=%lu\n", NetApiBufferReallocate(p, 100, &p));
    size = 0xDEAD;
    NetApiBufferSize(p, &size);
    printf("NetApiBufferSize after realloc size=%lu\n", size);
    printf("NetApiBufferFree status=%lu\n", NetApiBufferFree(p));
    p = (LPVOID)1;
    st = NetApiBufferAllocate(0, &p);
    size = 0xDEAD;
    printf("NetApiBufferAllocate 0 status=%lu out=%s", st, p == NULL ? "NULL" : p == (LPVOID)1 ? "untouched" : "set");
    if (st == 0 && p) {
        st = NetApiBufferSize(p, &size);
        printf(" size-status=%lu size=%lu", st, size);
        printf(" free=%lu", NetApiBufferFree(p));
    }
    printf("\n");
    printf("NetApiBufferFree NULL status=%lu\n", NetApiBufferFree(NULL));
    size = 0xDEAD;
    printf("NetApiBufferSize NULL status=%lu size=0x%lx\n", NetApiBufferSize(NULL, &size), size);

    ntset();
    return 0;
}
