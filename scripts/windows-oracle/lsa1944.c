/* lsa1944.c: what LsaQueryInformationPolicy answers on a workgroup
 * machine for the classes the MSYS2 (Cygwin) runtime asks at start
 * (winsup/cygwin/uinfo.cc, cygheap_domain_info::init) and its older
 * forms (#1944): PolicyLsaServerRoleInformation (2),
 * PolicyPrimaryDomainInformation (3), PolicyAccountDomainInformation (5),
 * PolicyDnsDomainInformation (12), and a few others for their status.
 * For each: the status, each LSA_UNICODE_STRING's Length, MaximumLength,
 * whether its Buffer is NULL, where it lies from the block's start and
 * its text; each SID as text and where it lies; the GUID; then
 * LsaFreeMemory's status. Also: the computer name, the user's SID, a
 * handle opened without POLICY_VIEW_LOCAL_INFORMATION, a NULL out
 * pointer, a NULL handle, and LsaClose.
 *
 * cl /nologo /W3 lsa1944.c advapi32.lib
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <ntsecapi.h>
#include <sddl.h>
#include <stdio.h>

#ifndef STATUS_SUCCESS
#define STATUS_SUCCESS ((NTSTATUS)0)
#endif

static void where(const char *what, const void *block, const void *p)
{
    if (p == NULL)
        printf(" %s=NULL", what);
    else
        printf(" %s@%ld", what, (long)((const char *)p - (const char *)block));
}

static void str(const char *what, const void *block, const LSA_UNICODE_STRING *s)
{
    printf(" %s.len=%u %s.max=%u", what, s->Length, what, s->MaximumLength);
    where(what, block, s->Buffer);
    if (s->Buffer != NULL) {
        printf(" %s=\"%.*ls\"", what, s->Length / 2, s->Buffer);
        if (s->MaximumLength > s->Length)
            printf(" %s.nul=%d", what, s->Buffer[s->Length / 2] == 0);
    }
}

static void sid(const char *what, const void *block, PSID p)
{
    LPWSTR text = NULL;
    where(what, block, p);
    if (p != NULL && ConvertSidToStringSidW(p, &text)) {
        printf(" %s=%ls", what, text);
        LocalFree(text);
    }
}

static void query(LSA_HANDLE h, const char *label, int cls)
{
    void *buffer = (void *)1;
    NTSTATUS status = LsaQueryInformationPolicy(h, (POLICY_INFORMATION_CLASS)cls, &buffer);
    printf("%s class=%d status=0x%08lx", label, cls, (unsigned long)status);
    if (status != STATUS_SUCCESS) {
        printf(" buffer=%s\n", buffer == (void *)1 ? "untouched" : buffer == NULL ? "NULL" : "set");
        return;
    }
    if (buffer == NULL) {
        printf(" buffer=NULL\n");
        return;
    }
    switch (cls) {
    case 2: {
        POLICY_LSA_SERVER_ROLE_INFO *i = buffer;
        printf(" role=%d", (int)i->LsaServerRole);
        break;
    }
    case 3: {
        POLICY_PRIMARY_DOMAIN_INFO *i = buffer;
        str("name", buffer, &i->Name);
        sid("sid", buffer, i->Sid);
        break;
    }
    case 5: case 11: {
        POLICY_ACCOUNT_DOMAIN_INFO *i = buffer;
        str("name", buffer, &i->DomainName);
        sid("sid", buffer, i->DomainSid);
        break;
    }
    case 12: {
        POLICY_DNS_DOMAIN_INFO *i = buffer;
        GUID *g = &i->DomainGuid;
        str("name", buffer, &i->Name);
        str("dns", buffer, &i->DnsDomainName);
        str("forest", buffer, &i->DnsForestName);
        printf(" guid=%08lx-%04x-%04x-%02x%02x-%02x%02x%02x%02x%02x%02x", (unsigned long)g->Data1, g->Data2, g->Data3,
            g->Data4[0], g->Data4[1], g->Data4[2], g->Data4[3], g->Data4[4], g->Data4[5], g->Data4[6], g->Data4[7]);
        sid("sid", buffer, i->Sid);
        break;
    }
    case 6: {
        POLICY_PD_ACCOUNT_INFO *i = buffer;
        str("name", buffer, &i->Name);
        break;
    }
    default:
        break;
    }
    printf(" free=0x%08lx\n", (unsigned long)LsaFreeMemory(buffer));
}

int main(void)
{
    WCHAR computer[64];
    DWORD size = 64;
    HANDLE token;
    BYTE user[256];
    DWORD got;
    LSA_OBJECT_ATTRIBUTES oa;
    LSA_HANDLE h = NULL;
    NTSTATUS status;
    int i;
    static const int classes[] = { 2, 3, 5, 12, 1, 4, 6, 10, 11, 13 };

    setvbuf(stdout, NULL, _IONBF, 0);
    printf("bits=%d\n", (int)(sizeof(void *) * 8));
    if (GetComputerNameW(computer, &size))
        printf("computer=\"%ls\"\n", computer);
    if (OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token)
        && GetTokenInformation(token, TokenUser, user, sizeof(user), &got)) {
        LPWSTR text;
        if (ConvertSidToStringSidW(((TOKEN_USER *)user)->User.Sid, &text)) {
            printf("user=%ls\n", text);
            LocalFree(text);
        }
    }

    ZeroMemory(&oa, sizeof(oa));
    status = LsaOpenPolicy(NULL, &oa, POLICY_VIEW_LOCAL_INFORMATION, &h);
    printf("open view-local status=0x%08lx\n", (unsigned long)status);
    if (status == STATUS_SUCCESS) {
        for (i = 0; i < (int)(sizeof(classes) / sizeof(classes[0])); i++)
            query(h, "view-local", classes[i]);
        query(h, "view-local", 0);
        query(h, "view-local", 100);
        printf("close status=0x%08lx\n", (unsigned long)LsaClose(h));
    }

    status = LsaOpenPolicy(NULL, &oa, POLICY_LOOKUP_NAMES, &h);
    printf("open lookup-names status=0x%08lx\n", (unsigned long)status);
    if (status == STATUS_SUCCESS) {
        query(h, "lookup-names", 2);
        query(h, "lookup-names", 3);
        query(h, "lookup-names", 5);
        query(h, "lookup-names", 12);
        printf("close status=0x%08lx\n", (unsigned long)LsaClose(h));
    }

    status = LsaOpenPolicy(NULL, &oa, MAXIMUM_ALLOWED, &h);
    printf("open maximum status=0x%08lx\n", (unsigned long)status);
    if (status == STATUS_SUCCESS) {
        for (i = 0; i < (int)(sizeof(classes) / sizeof(classes[0])); i++)
            query(h, "maximum", classes[i]);
        printf("close status=0x%08lx\n", (unsigned long)LsaClose(h));
    }

    printf("free-null status=0x%08lx\n", (unsigned long)LsaFreeMemory(NULL));
    /* Last: a NULL out pointer ended round 1 of the probe (run
     * 51598416751: no line after it), a NULL handle may too. */
    query(NULL, "null-handle", 5);
    return 0;
}
