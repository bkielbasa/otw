/* CRYPT32's OID function sets and subject interface packages, as IE5's
 * CryptoAPI DLLs use them (#431). cl /nologo /W3 oid431.c crypt32.lib
 */
#include <windows.h>
#include <wincrypt.h>
#include <mssip.h>
#include <stdio.h>

static BOOL WINAPI mine(void) { return TRUE; }
static BOOL WINAPI mine2(void) { return TRUE; }

static void list(HCRYPTOIDFUNCSET set, DWORD encoding, const char *what)
{
    WCHAR buf[1024];
    DWORD n = 0, i;
    BOOL ok;
    SetLastError(0);
    ok = CryptGetDefaultOIDDllList(set, encoding, NULL, &n);
    printf("%s size: %d n=%lu error %lu\n", what, ok, n, GetLastError());
    n = 1024;
    ok = CryptGetDefaultOIDDllList(set, encoding, buf, &n);
    printf("%s list: %d n=%lu [", what, ok, n);
    for (i = 0; i < n; i++) printf("%lc", buf[i] ? buf[i] : L'|');
    printf("]\n");
    n = 1;
    SetLastError(0);
    ok = CryptGetDefaultOIDDllList(set, encoding, buf, &n);
    printf("%s small: %d n=%lu error %lu\n", what, ok, n, GetLastError());
}

static BOOL WINAPI enum_cb(DWORD encoding, LPCSTR func, LPCSTR oid, DWORD c, const DWORD *types, LPCWSTR const *names,
                           const BYTE *const *data, const DWORD *sizes, void *arg)
{
    DWORD i;
    (*(DWORD *)arg)++;
    if (*(DWORD *)arg <= 4) {
        printf("  enc=0x%lx func=%s oid=%s values=%lu:", encoding, func, (ULONG_PTR)oid > 0xFFFF ? oid : "(int)", c);
        for (i = 0; i < c; i++) printf(" %ls(t%lu,%lu)", names[i][0] ? names[i] : L"<default>", types[i], sizes[i]);
        printf("\n");
    }
    return TRUE;
}

static void sip_guid(const WCHAR *file)
{
    GUID g;
    BOOL ok;
    memset(&g, 0xAA, sizeof g);
    SetLastError(0);
    ok = CryptSIPRetrieveSubjectGuid(file, NULL, &g);
    printf("subject %ls: %d error 0x%lx guid %08lX-%04X-%04X-%02X%02X\n", file, ok, GetLastError(), g.Data1, g.Data2, g.Data3, g.Data4[0], g.Data4[1]);
}

int main(void)
{
    HCRYPTOIDFUNCSET a, b, rev;
    CRYPT_OID_FUNC_ENTRY entries[2] = { { "1.2.3.431", (void *)mine }, { (LPCSTR)431, (void *)mine2 } };
    void *fn;
    HCRYPTOIDFUNCADDR h;
    BOOL ok;
    DWORD count;
    WCHAR tmp[MAX_PATH], text[MAX_PATH];
    GUID pe = { 0xC689AAB8, 0x8E78, 0x11D0, { 0x8C, 0x47, 0x00, 0xC0, 0x4F, 0xC2, 0x95, 0xEE } };
    GUID unknown = { 0x12345678, 0x8E78, 0x11D0, { 0x8C, 0x47, 0x00, 0xC0, 0x4F, 0xC2, 0x95, 0xEE } };
    SIP_DISPATCH_INFO sip;

    a = CryptInitOIDFunctionSet("Otw431Func", 0);
    b = CryptInitOIDFunctionSet("Otw431Func", 0);
    printf("set: %s same=%d\n", a ? "set" : "NULL", a == b);
    printf("install: %d\n", CryptInstallOIDFunctionAddress(NULL, X509_ASN_ENCODING, "Otw431Func", 2, entries, 0));
    {
        DWORD encs[] = { 0, 1, 0x10000, 0x10001, 2 };
        const char *oids[] = { "1.2.3.431", (const char *)431, "1.2.3.432", "#431" };
        int i, j;
        for (i = 0; i < 5; i++)
            for (j = 0; j < 4; j++) {
                fn = (void *)1;
                h = (HCRYPTOIDFUNCADDR)1;
                SetLastError(0);
                ok = CryptGetOIDFunctionAddress(a, encs[i], oids[j], 0, &fn, &h);
                printf("get enc 0x%lx oid %d: %d fn=%s h=%s error %lu\n", encs[i], j, ok,
                       fn == (void *)mine ? "mine" : fn == (void *)mine2 ? "mine2" : fn ? "other" : "NULL", h ? "set" : "NULL", GetLastError());
                if (ok) CryptFreeOIDFunctionAddress(h, 0);
            }
    }
    /* Installed only. */
    fn = NULL;
    ok = CryptGetOIDFunctionAddress(a, 1, "1.2.3.431", CRYPT_GET_INSTALLED_OID_FUNC_FLAG, &fn, &h);
    printf("installed flag: %d %s\n", ok, fn == (void *)mine ? "mine" : "?");

    list(a, 1, "none");
    rev = CryptInitOIDFunctionSet("CertDllVerifyRevocation", 0);
    list(rev, 1, "revocation");
    fn = NULL;
    h = NULL;
    SetLastError(0);
    ok = CryptGetDefaultOIDFunctionAddress(rev, 1, NULL, 0, &fn, &h);
    printf("default first: %d fn=%s h=%s error %lu\n", ok, fn ? "set" : "NULL", h ? "set" : "NULL", GetLastError());
    if (ok) {
        ok = CryptGetDefaultOIDFunctionAddress(rev, 1, NULL, 0, &fn, &h);
        printf("default next: %d fn=%s h=%s error %lu\n", ok, fn ? "set" : "NULL", h ? "set" : "NULL", GetLastError());
    }
    fn = NULL;
    h = NULL;
    SetLastError(0);
    ok = CryptGetDefaultOIDFunctionAddress(a, 1, NULL, 0, &fn, &h);
    printf("default none: %d fn=%s h=%s error %lu\n", ok, fn ? "set" : "NULL", h ? "set" : "NULL", GetLastError());
    fn = NULL;
    h = NULL;
    SetLastError(0);
    ok = CryptGetDefaultOIDFunctionAddress(rev, 1, L"cryptnet.dll", 0, &fn, &h);
    printf("default named: %d fn=%s h=%s error %lu\n", ok, fn ? "set" : "NULL", h ? "set" : "NULL", GetLastError());

    count = 0;
    ok = CryptEnumOIDFunction(CRYPT_MATCH_ANY_ENCODING_TYPE, "CryptSIPDllGetSignedDataMsg", NULL, 0, &count, enum_cb);
    printf("enum sip get: %d count %lu\n", ok, count);
    count = 0;
    ok = CryptEnumOIDFunction(1, "Otw431Nothing", NULL, 0, &count, enum_cb);
    printf("enum nothing: %d count %lu error %lu\n", ok, count, GetLastError());

    GetSystemDirectoryW(tmp, MAX_PATH);
    lstrcatW(tmp, L"\\notepad.exe");
    sip_guid(tmp);
    GetTempPathW(MAX_PATH, text);
    lstrcatW(text, L"oid431.txt");
    {
        HANDLE f = CreateFileW(text, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
        DWORD w;
        WriteFile(f, "hello\r\n", 7, &w, NULL);
        CloseHandle(f);
    }
    sip_guid(text);
    sip_guid(L"C:\\nonexistent431.exe");
    {
        HANDLE f = CreateFileW(text, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
        DWORD w;
        WriteFile(f, "MSCF\0\0\0\0", 8, &w, NULL);
        CloseHandle(f);
    }
    sip_guid(text);
    {
        HANDLE f = CreateFileW(text, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
        DWORD w;
        WriteFile(f, "\xCA\xFE\xBA\xBE\0\0\0\0", 8, &w, NULL);
        CloseHandle(f);
    }
    sip_guid(text);
    {
        HANDLE f = CreateFileW(text, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
        DWORD w;
        WriteFile(f, "MZ\0\0\0\0\0\0", 8, &w, NULL);
        CloseHandle(f);
    }
    sip_guid(text);
    DeleteFileW(text);

    memset(&sip, 0, sizeof sip);
    sip.cbSize = sizeof sip;
    SetLastError(0);
    ok = CryptSIPLoad(&pe, 0, &sip);
    printf("sip load pe: %d error 0x%lx hSIP=%p get=%d put=%d create=%d verify=%d remove=%d\n", ok, GetLastError(), sip.hSIP,
           sip.pfGet != NULL, sip.pfPut != NULL, sip.pfCreate != NULL, sip.pfVerify != NULL, sip.pfRemove != NULL);
    memset(&sip, 0, sizeof sip);
    sip.cbSize = sizeof sip;
    SetLastError(0);
    ok = CryptSIPLoad(&unknown, 0, &sip);
    printf("sip load unknown: %d error 0x%lx get=%d\n", ok, GetLastError(), sip.pfGet != NULL);
    return 0;
}
