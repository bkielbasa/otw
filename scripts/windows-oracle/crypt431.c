/* CRYPT32's OID information and its private helpers, as Internet
 * Explorer 5's CryptoAPI DLLs use them (#431): CryptFindOIDInfo by OID,
 * name, algorithm and signature key; CryptEnumOIDInfo's groups;
 * CertOIDToAlgId and CertAlgIdToOID; the LRU cache (I_CryptCreateLruCache
 * and its entries: which callbacks run, with what, in which order, and
 * which entry a full cache lets go); I_CryptGetDefaultCryptProv; whether
 * the OSS-global functions are still exported.
 *
 * Built 32-bit: cl /nologo /W3 crypt431.c crypt32.lib advapi32.lib
 */
#include <windows.h>
#include <wincrypt.h>
#include <stdio.h>
#include <string.h>

static void show_info(const char *what, PCCRYPT_OID_INFO info)
{
    DWORD i;
    if (!info) {
        printf("%s: none (error %lu)\n", what, GetLastError());
        return;
    }
    printf("%s: oid=%s name=%ls group=%lu value=0x%lx extra=%lu", what, info->pszOID, info->pwszName, info->dwGroupId,
           info->dwValue, info->ExtraInfo.cbData);
    for (i = 0; i + 4 <= info->ExtraInfo.cbData && i < 16; i += 4)
        printf(" 0x%lx", *(DWORD *)(info->ExtraInfo.pbData + i));
    printf("\n");
}

static const char *oids[] = {
    "1.3.14.3.2.26", "1.2.840.113549.2.5", "1.2.840.113549.2.4", "1.2.840.113549.2.2",
    "2.16.840.1.101.3.4.2.1", "2.16.840.1.101.3.4.2.2", "2.16.840.1.101.3.4.2.3",
    "1.2.840.113549.3.2", "1.2.840.113549.3.4", "1.3.14.3.2.7", "1.2.840.113549.3.7",
    "1.2.840.113549.1.1.1", "1.2.840.10040.4.1", "1.3.14.3.2.12", "1.2.840.113549.1.3.1",
    "1.2.840.113549.1.1.5", "1.2.840.113549.1.1.4", "1.2.840.113549.1.1.2", "1.2.840.113549.1.1.3",
    "1.3.14.3.2.29", "1.3.14.3.2.3", "1.2.840.10040.4.3", "1.3.14.3.2.13", "1.3.14.3.2.27",
    "1.2.840.113549.1.1.11", "1.2.840.113549.1.1.12", "1.2.840.113549.1.1.13",
    "1.2.3.4.5", NULL,
};

static const ALG_ID algids[] = {
    CALG_SHA1, CALG_MD5, CALG_MD4, CALG_MD2, CALG_SHA_256, CALG_SHA_384, CALG_SHA_512,
    CALG_RC2, CALG_RC4, CALG_DES, CALG_3DES, CALG_RSA_KEYX, CALG_RSA_SIGN, CALG_DSS_SIGN, CALG_DH_SF,
    0x1234, 0,
};

static const wchar_t *names[] = { L"sha1", L"SHA1", L"md5", L"RSA", L"sha1RSA", L"md5RSA", L"DSA", L"sha1DSA", L"3des", L"nothing", NULL };

static BOOL WINAPI enum_info(PCCRYPT_OID_INFO info, void *arg)
{
    DWORD *count = arg;
    (*count)++;
    printf("  %s %ls 0x%lx\n", info->pszOID, info->pwszName, info->dwValue);
    return TRUE;
}

static BOOL WINAPI enum_stop(PCCRYPT_OID_INFO info, void *arg)
{
    (void)info;
    (*(DWORD *)arg)++;
    return FALSE;
}

/* ---- The LRU cache ---- */

typedef struct {
    DWORD flags;
    void(WINAPI *free_data)(void *);
    DWORD(WINAPI *hash)(CRYPT_DATA_BLOB *);
    void(WINAPI *removed)(void *, void *);
    DWORD buckets;
    DWORD max_entries;
} LRU_CONFIG;

typedef BOOL(WINAPI *CreateCache)(LRU_CONFIG *, HANDLE *);
typedef void(WINAPI *FreeCache)(HANDLE, DWORD, void *);
typedef void(WINAPI *FlushCache)(HANDLE, DWORD, void *);
typedef BOOL(WINAPI *CreateEntry)(HANDLE, CRYPT_DATA_BLOB *, void *, HANDLE *);
typedef void(WINAPI *InsertEntry)(HANDLE, void *);
typedef void(WINAPI *RemoveEntry)(HANDLE, DWORD, void *);
typedef void(WINAPI *ReleaseEntry)(HANDLE);
typedef void *(WINAPI *FindEntryData)(HANDLE, CRYPT_DATA_BLOB *, HANDLE *);
typedef HANDLE(WINAPI *FindEntry)(HANDLE, CRYPT_DATA_BLOB *);

static void WINAPI on_free(void *data) { printf("    free(%s)\n", (char *)data); }
static DWORD WINAPI on_hash(CRYPT_DATA_BLOB *id)
{
    printf("    hash(%.*s)\n", (int)id->cbData, id->pbData);
    return id->pbData[0];
}
static void WINAPI on_removed(void *data, void *context) { printf("    removed(%s, %s)\n", (char *)data, context ? (char *)context : "NULL"); }

static void lru(void)
{
    HMODULE c = GetModuleHandleA("crypt32.dll");
    CreateCache create = (CreateCache)GetProcAddress(c, "I_CryptCreateLruCache");
    FreeCache free_cache = (FreeCache)GetProcAddress(c, "I_CryptFreeLruCache");
    FlushCache flush = (FlushCache)GetProcAddress(c, "I_CryptFlushLruCache");
    CreateEntry create_entry = (CreateEntry)GetProcAddress(c, "I_CryptCreateLruEntry");
    InsertEntry insert = (InsertEntry)GetProcAddress(c, "I_CryptInsertLruEntry");
    RemoveEntry remove = (RemoveEntry)GetProcAddress(c, "I_CryptRemoveLruEntry");
    ReleaseEntry release = (ReleaseEntry)GetProcAddress(c, "I_CryptReleaseLruEntry");
    FindEntryData find_data = (FindEntryData)GetProcAddress(c, "I_CryptFindLruEntryData");
    FindEntry find = (FindEntry)GetProcAddress(c, "I_CryptFindLruEntry");
    LRU_CONFIG config = { 1, on_free, on_hash, on_removed, 3, 3 };
    HANDLE cache = 0, entry = 0, found = 0;
    static char data[6][2] = { "a", "b", "c", "d", "e", "f" };
    CRYPT_DATA_BLOB id;
    void *got;
    int i;

    printf("lru functions: %p %p %p %p %p %p %p %p %p\n", create, free_cache, flush, create_entry, insert, remove, release, find_data, find);
    if (!create || !create_entry || !insert || !release || !find_data || !free_cache || !flush || !remove)
        return;
    printf("create: %d\n", create(&config, &cache));
    for (i = 0; i < 3; i++) {
        id.cbData = 1;
        id.pbData = (BYTE *)data[i];
        printf("entry %s:\n", data[i]);
        printf("  create: %d\n", create_entry(cache, &id, data[i], &entry));
        insert(entry, NULL);
        printf("  inserted\n");
        release(entry);
        printf("  released\n");
    }
    id.cbData = 1;
    id.pbData = (BYTE *)"a";
    printf("find a:\n");
    got = find_data(cache, &id, &found);
    printf("  data %s entry %s\n", got ? (char *)got : "NULL", found ? "set" : "NULL");
    if (found)
        release(found);
    printf("find x:\n");
    id.pbData = (BYTE *)"x";
    got = find_data(cache, &id, &found);
    printf("  data %s entry %s\n", got ? (char *)got : "NULL", found ? "set" : "NULL");
    printf("insert d (context ctx):\n");
    id.pbData = (BYTE *)"d";
    create_entry(cache, &id, data[3], &entry);
    insert(entry, "ctx");
    printf("  inserted\n");
    release(entry);
    printf("  released\n");
    if (find) {
        printf("find b (no data):\n");
        id.pbData = (BYTE *)"b";
        found = find(cache, &id);
        printf("  entry %s\n", found ? "set" : "NULL");
        if (found)
            release(found);
    }
    printf("entry e held, inserted, removed:\n");
    id.pbData = (BYTE *)"e";
    create_entry(cache, &id, data[4], &entry);
    insert(entry, NULL);
    remove(entry, 0, "rm");
    printf("  removed\n");
    release(entry);
    printf("  released\n");
    printf("entry f held, inserted:\n");
    id.pbData = (BYTE *)"f";
    create_entry(cache, &id, data[5], &found);
    insert(found, NULL);
    printf("flush (flag 4, ctx fl):\n");
    flush(cache, 4, "fl");
    printf("  flushed\n");
    insert(found, NULL);
    printf("free cache (flags 0, ctx fr):\n");
    free_cache(cache, 0, "fr");
    printf("  freed\n");
    release(found);
    printf("  f released\n");

    /* A cache with no buckets, and one with no hash. */
    config.buckets = 0;
    cache = (HANDLE)1;
    printf("no buckets: %d cache %s\n", create(&config, &cache), cache ? "set" : "NULL");
}

typedef HCRYPTPROV(WINAPI *DefaultProv)(ALG_ID);

int main(void)
{
    int i;
    DWORD count;
    HMODULE c = GetModuleHandleA("crypt32.dll");
    DefaultProv default_prov = (DefaultProv)GetProcAddress(c, "I_CryptGetDefaultCryptProv");
    const char *private_names[] = { "I_CryptInstallOssGlobal", "I_CryptGetOssGlobal", "I_CryptUninstallOssGlobal",
                                    "I_CryptInstallAsn1Module", "I_CryptGetDefaultCryptProv", "CryptSIPLoad",
                                    "CryptSIPRetrieveSubjectGuid", NULL };

    for (i = 0; private_names[i]; i++)
        printf("export %s: %s\n", private_names[i], GetProcAddress(c, private_names[i]) ? "yes" : "no");

    for (i = 0; oids[i]; i++) {
        char what[64];
        SetLastError(0);
        sprintf(what, "oid %s", oids[i]);
        show_info(what, CryptFindOIDInfo(CRYPT_OID_INFO_OID_KEY, (void *)oids[i], 0));
        SetLastError(0);
        printf("  CertOIDToAlgId=0x%lx (error %lu)\n", CertOIDToAlgId(oids[i]), GetLastError());
    }
    for (i = 0; algids[i]; i++) {
        char what[64];
        const char *oid;
        DWORD group;
        for (group = 0; group <= 4; group++) {
            sprintf(what, "algid 0x%x group %lu", algids[i], group);
            show_info(what, CryptFindOIDInfo(CRYPT_OID_INFO_ALGID_KEY, (void *)&algids[i], group));
        }
        SetLastError(0);
        oid = CertAlgIdToOID(algids[i]);
        printf("  CertAlgIdToOID=%s (error %lu)\n", oid ? oid : "NULL", GetLastError());
    }
    for (i = 0; names[i]; i++) {
        char what[64];
        sprintf(what, "name %ls", names[i]);
        show_info(what, CryptFindOIDInfo(CRYPT_OID_INFO_NAME_KEY, (void *)names[i], 0));
    }
    {
        ALG_ID keys[][2] = { { CALG_SHA1, CALG_RSA_SIGN }, { CALG_MD5, CALG_RSA_SIGN }, { CALG_SHA1, CALG_DSS_SIGN },
                             { CALG_SHA1, CALG_RSA_KEYX }, { CALG_MD5, CALG_DSS_SIGN } };
        for (i = 0; i < 5; i++) {
            char what[64];
            sprintf(what, "sign key 0x%x 0x%x", keys[i][0], keys[i][1]);
            show_info(what, CryptFindOIDInfo(CRYPT_OID_INFO_SIGN_KEY, keys[i], 0));
        }
    }
    for (i = 1; i <= 4; i++) {
        count = 0;
        printf("enum group %d:\n", i);
        printf("  result %d count %lu\n", CryptEnumOIDInfo(i, 0, &count, enum_info), count);
    }
    count = 0;
    printf("enum stop: result %d count %lu\n", CryptEnumOIDInfo(1, 0, &count, enum_stop), count);

    if (default_prov) {
        ALG_ID algs[] = { 0, CALG_RSA_SIGN, CALG_RSA_KEYX, CALG_DSS_SIGN, CALG_SHA1, CALG_DH_SF };
        HCRYPTPROV first = default_prov(0);
        for (i = 0; i < 6; i++) {
            HCRYPTPROV prov;
            SetLastError(0);
            prov = default_prov(algs[i]);
            printf("default prov 0x%x: %s same-as-0=%d error 0x%lx\n", algs[i], prov ? "set" : "NULL", prov == first, GetLastError());
        }
    }
    lru();
    return 0;
}
