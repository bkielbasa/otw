/* lsa2079.c: what LsaLookupSids answers on a workgroup machine for the
 * SIDs the MSYS2 (Cygwin) runtime looks up at start (#2079): its
 * internal_getgroups (winsup/cygwin/grp.cc) hands it the token's enabled
 * groups, Everyone left out, on a policy handle opened for
 * POLICY_LOOKUP_NAMES. For each call: the status, the referenced domains
 * (their count, each name's Length, MaximumLength, text and SID) and each
 * translated name (Use, Name, DomainIndex); then LsaFreeMemory's status
 * for both. The same for LsaLookupSids2 (flags 0), and
 * LookupAccountSidW for each SID one by one. Also: no SIDs, a NULL
 * handle, a handle without POLICY_LOOKUP_NAMES, SIDs none of which map,
 * LsaNtStatusToWinError of the statuses, and DsGetDcNameW on a machine
 * in no domain.
 *
 * The computer's and the user's names are printed once (`computer=`,
 * `user=`) so they can be replaced in the kept copy.
 *
 * cl /nologo /W3 lsa2079.c advapi32.lib netapi32.lib
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <ntsecapi.h>
#include <sddl.h>
#include <dsgetdc.h>
#include <lm.h>
#include <stdio.h>

#ifndef STATUS_SUCCESS
#define STATUS_SUCCESS ((NTSTATUS)0)
#endif

#define MAX_SIDS 64

static PSID sids[MAX_SIDS];
static int nsids;

static void add_text(const wchar_t *text)
{
    PSID p;
    if (nsids < MAX_SIDS && ConvertStringSidToSidW(text, &p))
        sids[nsids++] = p;
    else
        printf("bad sid %ls\n", text);
}

/* A SID of an authority alone (S-1-5, S-1-16: ConvertStringSidToSidW
 * refuses those, round 2). */
static void add_authority(BYTE authority)
{
    SID_IDENTIFIER_AUTHORITY a = { { 0, 0, 0, 0, 0, 0 } };
    PSID p = LocalAlloc(LPTR, GetSidLengthRequired(0));
    a.Value[5] = authority;
    InitializeSid(p, &a, 0);
    if (nsids < MAX_SIDS)
        sids[nsids++] = p;
}

static void add_copy(PSID p)
{
    DWORD n = GetLengthSid(p);
    PSID copy = LocalAlloc(LPTR, n);
    CopySid(n, copy, p);
    if (nsids < MAX_SIDS)
        sids[nsids++] = copy;
}

static void print_sid(const char *what, PSID p)
{
    LPWSTR text = NULL;
    if (p == NULL) {
        printf(" %s=NULL", what);
        return;
    }
    if (ConvertSidToStringSidW(p, &text)) {
        printf(" %s=%ls", what, text);
        LocalFree(text);
    } else {
        printf(" %s=?", what);
    }
}

static void str(const char *what, const LSA_UNICODE_STRING *s)
{
    printf(" %s.len=%u %s.max=%u", what, s->Length, what, s->MaximumLength);
    if (s->Buffer == NULL) {
        printf(" %s=NULL", what);
        return;
    }
    printf(" %s=\"%.*ls\"", what, s->Length / 2, s->Buffer);
    if (s->MaximumLength > s->Length)
        printf(" %s.nul=%d", what, s->Buffer[s->Length / 2] == 0);
}

static void domains(PLSA_REFERENCED_DOMAIN_LIST d)
{
    ULONG i;
    if (d == (void *)1) {
        printf("  domains=untouched\n");
        return;
    }
    if (d == NULL) {
        printf("  domains=NULL\n");
        return;
    }
    printf("  domains entries=%lu list=%s\n", d->Entries, d->Domains == NULL ? "NULL" : "set");
    for (i = 0; i < d->Entries && d->Domains != NULL; i++) {
        printf("  domain %lu", i);
        str("name", &d->Domains[i].Name);
        print_sid("sid", d->Domains[i].Sid);
        printf("\n");
    }
    printf("  domains free=0x%08lx\n", (unsigned long)LsaFreeMemory(d));
}

static void lookup(LSA_HANDLE h, const char *label, ULONG count, PSID *list)
{
    PLSA_REFERENCED_DOMAIN_LIST d = (void *)1;
    PLSA_TRANSLATED_NAME n = (void *)1;
    NTSTATUS status = LsaLookupSids(h, count, list, &d, &n);
    ULONG i;
    printf("lookup %s count=%lu status=0x%08lx\n", label, count, (unsigned long)status);
    if (n == (void *)1 || n == NULL) {
        printf("  names=%s\n", n == NULL ? "NULL" : "untouched");
    } else {
        for (i = 0; i < count; i++) {
            printf("  name %lu", i);
            print_sid("of", list[i]);
            printf(" use=%d", (int)n[i].Use);
            str("name", &n[i].Name);
            printf(" index=%ld\n", n[i].DomainIndex);
        }
        printf("  names free=0x%08lx\n", (unsigned long)LsaFreeMemory(n));
    }
    domains(d);
}

static void lookup2(LSA_HANDLE h, const char *label, ULONG count, PSID *list)
{
    PLSA_REFERENCED_DOMAIN_LIST d = (void *)1;
    /* As the SDK's ntsecapi.h declares it: LSA_TRANSLATED_NAMEs. (Round
     * 2, run 51713376253, read LSA_TRANSLATED_NAME_EX entries: x86's
     * second entry was the first's neighbour 16 bytes on, not 20.) */
    PLSA_TRANSLATED_NAME n = (void *)1;
    NTSTATUS status = LsaLookupSids2(h, 0, count, list, &d, &n);
    ULONG i;
    printf("lookup2 %s count=%lu status=0x%08lx\n", label, count, (unsigned long)status);
    if (n == (void *)1 || n == NULL) {
        printf("  names=%s\n", n == NULL ? "NULL" : "untouched");
    } else {
        for (i = 0; i < count; i++) {
            printf("  name %lu", i);
            print_sid("of", list[i]);
            printf(" use=%d", (int)n[i].Use);
            str("name", &n[i].Name);
            printf(" index=%ld\n", n[i].DomainIndex);
        }
        printf("  names free=0x%08lx\n", (unsigned long)LsaFreeMemory(n));
    }
    domains(d);
}

static void account(PSID p)
{
    WCHAR name[256], dom[256];
    DWORD nlen = 256, dlen = 256;
    SID_NAME_USE use = (SID_NAME_USE)0;
    BOOL ok;
    printf("account");
    print_sid("of", p);
    ok = LookupAccountSidW(NULL, p, name, &nlen, dom, &dlen, &use);
    if (ok)
        printf(" ok name=\"%ls\" nlen=%lu domain=\"%ls\" dlen=%lu use=%d\n", name, nlen, dom, dlen, (int)use);
    else
        printf(" failed error=%lu\n", GetLastError());
}

static void dc(const wchar_t *domain, ULONG flags)
{
    PDOMAIN_CONTROLLER_INFOW info = (void *)1;
    DWORD ret = DsGetDcNameW(NULL, domain, NULL, NULL, flags, &info);
    printf("dsgetdcname domain=%ls flags=0x%lx ret=%lu info=%s\n", domain == NULL ? L"NULL" : domain, flags, ret,
        info == (void *)1 ? "untouched" : info == NULL ? "NULL" : "set");
    if (ret == ERROR_SUCCESS && info != NULL && info != (void *)1)
        NetApiBufferFree(info);
}

int main(void)
{
    WCHAR computer[64], user_name[256], user_dom[256];
    DWORD size = 64, nlen = 256, dlen = 256;
    SID_NAME_USE use;
    HANDLE token;
    BYTE user[256];
    static BYTE groups[8192];
    DWORD got;
    LSA_OBJECT_ATTRIBUTES oa;
    LSA_HANDLE h = NULL, view = NULL;
    PPOLICY_ACCOUNT_DOMAIN_INFO acct = NULL;
    NTSTATUS status;
    PSID runtime[MAX_SIDS], unmapped[3];
    int nruntime = 0, i;
    WCHAR text[256];
    LPWSTR machine = NULL;
    static const NTSTATUS statuses[] = { 0x00000000, 0x00000107, 0xC0000073, 0xC0000022, 0xC0000008, 0xC000000D };

    setvbuf(stdout, NULL, _IONBF, 0);
    printf("bits=%d\n", (int)(sizeof(void *) * 8));
    if (GetComputerNameW(computer, &size))
        printf("computer=\"%ls\"\n", computer);
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token)
        || !GetTokenInformation(token, TokenUser, user, sizeof(user), &got)
        || !GetTokenInformation(token, TokenGroups, groups, sizeof(groups), &got)) {
        printf("token failed %lu\n", GetLastError());
        return 1;
    }
    if (LookupAccountSidW(NULL, ((TOKEN_USER *)user)->User.Sid, user_name, &nlen, user_dom, &dlen, &use))
        printf("user=\"%ls\"\n", user_name);
    print_sid("user-sid", ((TOKEN_USER *)user)->User.Sid);
    printf("\n");
    for (i = 0; i < (int)((TOKEN_GROUPS *)groups)->GroupCount; i++) {
        SID_AND_ATTRIBUTES *g = &((TOKEN_GROUPS *)groups)->Groups[i];
        printf("group %d attributes=0x%lx", i, g->Attributes);
        print_sid("sid", g->Sid);
        printf("\n");
    }

    ZeroMemory(&oa, sizeof(oa));
    status = LsaOpenPolicy(NULL, &oa, POLICY_VIEW_LOCAL_INFORMATION, &view);
    printf("open view-local status=0x%08lx\n", (unsigned long)status);
    if (status == STATUS_SUCCESS && LsaQueryInformationPolicy(view, PolicyAccountDomainInformation, (void **)&acct) == STATUS_SUCCESS)
        ConvertSidToStringSidW(acct->DomainSid, &machine);
    print_sid("machine", acct == NULL ? NULL : acct->DomainSid);
    printf("\n");

    status = LsaOpenPolicy(NULL, &oa, POLICY_LOOKUP_NAMES, &h);
    printf("open lookup-names status=0x%08lx\n", (unsigned long)status);
    if (status != STATUS_SUCCESS)
        return 1;

    /* The runtime's call: the enabled groups (or integrity-enabled), not
     * Everyone. */
    {
        PSID world;
        ConvertStringSidToSidW(L"S-1-1-0", &world);
        for (i = 0; i < (int)((TOKEN_GROUPS *)groups)->GroupCount; i++) {
            SID_AND_ATTRIBUTES *g = &((TOKEN_GROUPS *)groups)->Groups[i];
            if ((g->Attributes & (SE_GROUP_ENABLED | SE_GROUP_INTEGRITY_ENABLED)) == 0 || EqualSid(g->Sid, world))
                continue;
            runtime[nruntime++] = g->Sid;
        }
    }
    lookup(h, "runtime", nruntime, runtime);

    /* Every SID of interest, at once and one by one. */
    add_copy(((TOKEN_USER *)user)->User.Sid);
    for (i = 0; i < (int)((TOKEN_GROUPS *)groups)->GroupCount; i++)
        add_copy(((TOKEN_GROUPS *)groups)->Groups[i].Sid);
    if (machine != NULL) {
        add_text(machine);
        swprintf(text, 256, L"%ls-500", machine); add_text(text);
        swprintf(text, 256, L"%ls-501", machine); add_text(text);
        swprintf(text, 256, L"%ls-513", machine); add_text(text);
        swprintf(text, 256, L"%ls-99999", machine); add_text(text);
    }
    add_text(L"S-1-5-21-1-2-3-1000");
    add_text(L"S-1-5-21-1-2-3");
    add_authority(5);
    add_text(L"S-1-5-32");
    add_text(L"S-1-5-32-544");
    add_text(L"S-1-5-32-545");
    add_text(L"S-1-5-32-546");
    add_text(L"S-1-5-32-999");
    add_text(L"S-1-5-18");
    add_text(L"S-1-5-19");
    add_text(L"S-1-5-20");
    add_text(L"S-1-5-4");
    add_text(L"S-1-5-11");
    add_text(L"S-1-5-15");
    add_text(L"S-1-5-113");
    add_text(L"S-1-5-114");
    add_text(L"S-1-5-64-10");
    add_text(L"S-1-5-5-0-12345");
    add_text(L"S-1-2-0");
    add_text(L"S-1-2-1");
    add_text(L"S-1-1-0");
    add_text(L"S-1-0-0");
    add_text(L"S-1-3-0");
    add_text(L"S-1-16-8192");
    add_text(L"S-1-16-12288");
    add_authority(16);
    add_text(L"S-1-99-1");
    add_text(L"S-1-5-80-0");
    add_text(L"S-1-15-2-1");

    lookup(h, "all", nsids, sids);
    lookup2(h, "all", nsids, sids);
    for (i = 0; i < nsids; i++)
        lookup(h, "one", 1, &sids[i]);
    for (i = 0; i < nsids; i++)
        account(sids[i]);

    ConvertStringSidToSidW(L"S-1-5-21-1-2-3-1000", &unmapped[0]);
    ConvertStringSidToSidW(L"S-1-99-1", &unmapped[1]);
    ConvertStringSidToSidW(L"S-1-5-5-0-12345", &unmapped[2]);
    lookup(h, "unmapped", 3, unmapped);
    lookup(h, "none", 0, sids);
    lookup(view, "view-local", 1, sids);
    lookup(NULL, "null-handle", 1, sids);
    printf("close status=0x%08lx\n", (unsigned long)LsaClose(h));

    for (i = 0; i < (int)(sizeof(statuses) / sizeof(statuses[0])); i++)
        printf("winerror 0x%08lx=%lu\n", (unsigned long)statuses[i], LsaNtStatusToWinError(statuses[i]));

    dc(NULL, 0);
    dc(L"WORKGROUP", 0);
    dc(computer, 0);
    dc(NULL, DS_DIRECTORY_SERVICE_REQUIRED | DS_RETURN_DNS_NAME);
    return 0;
}
