/* Which ACL headers SetNamedSecurityInfoW, SetSecurityInfo and
 * SetFileSecurityW take as a file's DACL (#1876): WiX Burn resets a
 * per-user cached bundle's permissions with an ACL it never initialized,
 * eight zero bytes (`ACL acl = { }`), and DACL_SECURITY_INFORMATION |
 * UNPROTECTED_DACL_SECURITY_INFORMATION.
 *
 * Built: cl /nologo /W3 acl1876.c advapi32.lib
 * Prints lines of
 *   CALL rev=R sbz1=S size=N count=C info=I -> err=E dacl=present|null|none rev=R size=N count=C inherited=K protected=P
 * the DACL read back with GetNamedSecurityInfoW after the call.
 */
#include <windows.h>
#include <aclapi.h>
#include <stdio.h>

static WCHAR folder[MAX_PATH], file[MAX_PATH];

struct header { BYTE rev, sbz1; WORD size, count; };

static const struct header headers[] = {
    { 0, 0, 0, 0 },  /* Burn's: all zero */
    { 2, 0, 8, 0 },  /* InitializeAcl's */
    { 2, 0, 0, 0 },
    { 0, 0, 8, 0 },
    { 1, 0, 8, 0 },
    { 3, 0, 8, 0 },
    { 4, 0, 8, 0 },
    { 5, 0, 8, 0 },
    { 2, 1, 8, 0 },
    { 2, 0, 4, 0 },
    { 2, 0, 8, 1 },
    { 0, 0, 0, 1 },
    { 2, 0, 12, 0 },
};

static void readback(void)
{
    PACL dacl = NULL;
    PSECURITY_DESCRIPTOR sd = NULL;
    SECURITY_DESCRIPTOR_CONTROL control = 0;
    DWORD rev = 0, er, i, inherited = 0;
    er = GetNamedSecurityInfoW(file, SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, NULL, NULL, &dacl, NULL, &sd);
    if (er) { printf(" read=%lu\n", er); return; }
    GetSecurityDescriptorControl(sd, &control, &rev);
    if (!dacl) { printf(" dacl=null protected=%d\n", !!(control & SE_DACL_PROTECTED)); LocalFree(sd); return; }
    for (i = 0; i < dacl->AceCount; i++) {
        ACE_HEADER *ace;
        if (GetAce(dacl, i, (void **)&ace) && (ace->AceFlags & INHERITED_ACE)) inherited++;
    }
    printf(" dacl=present rev=%u size=%u count=%u inherited=%lu protected=%d\n", dacl->AclRevision, dacl->AclSize,
           dacl->AceCount, inherited, !!(control & SE_DACL_PROTECTED));
    LocalFree(sd);
}

/* Back to what it inherits. */
static void reset(void)
{
    ACL acl;
    InitializeAcl(&acl, sizeof acl, ACL_REVISION);
    SetNamedSecurityInfoW(file, SE_FILE_OBJECT, DACL_SECURITY_INFORMATION | UNPROTECTED_DACL_SECURITY_INFORMATION, NULL, NULL,
                          &acl, NULL);
}

int main(void)
{
    static const DWORD infos[] = {
        DACL_SECURITY_INFORMATION | UNPROTECTED_DACL_SECURITY_INFORMATION,
        DACL_SECURITY_INFORMATION,
        DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
    };
    int h, k, how;
    HANDLE f;
    setvbuf(stdout, NULL, _IONBF, 0);
    GetTempPathW(MAX_PATH, folder);
    lstrcatW(folder, L"acl1876");
    CreateDirectoryW(folder, NULL);
    lstrcpyW(file, folder);
    lstrcatW(file, L"\\x.exe");
    f = CreateFileW(file, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    CloseHandle(f);
    printf("start");
    readback();
    for (how = 0; how < 3; how++)
        for (h = 0; h < (int)(sizeof headers / sizeof headers[0]); h++)
            for (k = 0; k < 3; k++) {
                union { struct header h; BYTE bytes[64]; } acl;
                DWORD er;
                const char *call = how == 0 ? "SetNamedSecurityInfoW" : how == 1 ? "SetSecurityInfo" : "SetFileSecurityW";
                if (how == 2 && k == 2) continue;
                memset(&acl, 0, sizeof acl);
                acl.h = headers[h];
                reset();
                SetLastError(0);
                if (how == 0) {
                    er = SetNamedSecurityInfoW(file, SE_FILE_OBJECT, infos[k], NULL, NULL, (PACL)&acl, NULL);
                } else if (how == 1) {
                    HANDLE g = CreateFileW(file, READ_CONTROL | WRITE_DAC, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
                    er = SetSecurityInfo(g, SE_FILE_OBJECT, infos[k], NULL, NULL, (PACL)&acl, NULL);
                    CloseHandle(g);
                } else {
                    SECURITY_DESCRIPTOR sd;
                    InitializeSecurityDescriptor(&sd, SECURITY_DESCRIPTOR_REVISION);
                    SetLastError(0);
                    if (!SetSecurityDescriptorDacl(&sd, TRUE, (PACL)&acl, FALSE)) {
                        printf("%s rev=%u sbz1=%u size=%u count=%u info=%lX -> descriptor err=%lu\n", call, acl.h.rev, acl.h.sbz1,
                               acl.h.size, acl.h.count, infos[k], GetLastError());
                        continue;
                    }
                    if (k == 1) SetSecurityDescriptorControl(&sd, SE_DACL_AUTO_INHERIT_REQ, SE_DACL_AUTO_INHERIT_REQ);
                    er = SetFileSecurityW(file, DACL_SECURITY_INFORMATION, &sd) ? 0 : GetLastError();
                }
                printf("%s rev=%u sbz1=%u size=%u count=%u info=%lX -> err=%lu", call, acl.h.rev, acl.h.sbz1, acl.h.size,
                       acl.h.count, how == 2 ? (k ? 0x10000UL : 0UL) : infos[k], er);
                readback();
            }
    {
        ACL acl;
        memset(&acl, 0, sizeof acl);
        printf("IsValidAcl zero=%d", IsValidAcl(&acl));
        InitializeAcl(&acl, sizeof acl, ACL_REVISION);
        printf(" initialized=%d\n", IsValidAcl(&acl));
    }
    DeleteFileW(file);
    RemoveDirectoryW(folder);
    return 0;
}
