/* Certificate chains, stores and catalog hashes (#1610), with test
 * certificates made for it (crates/otw-win32-crypto/src/win32/nt6/testdata/
 * chain1610, no key kept): CertGetCertificateChain's chain context (sizes,
 * offsets, every element's TrustStatus, revocation info and usages) for a
 * good chain, an untrusted root, an expired, a not yet valid, a self-signed,
 * a badly signed, a wrong-usage and an orphaned leaf, with and without a
 * requested usage and revocation flags, at 2026-07-01 00:00 UTC; the root
 * trusted through LocalMachine\Root (added for the run, removed after) or an
 * engine's exclusive root store; CertVerifyCertificateChainPolicy (BASE,
 * SSL) on each; NULL and bad arguments; CertDuplicateCertificateChain;
 * CertAddCertificateLinkToStore, CertSaveStore (serialized and PKCS #7, to
 * memory and to a file), CertCreateCertificateContext,
 * CryptHashPublicKeyInfo; the CryptCATAdmin functions on files no catalog
 * holds. Round r1655 (#1655): chains to public roots (live servers' chains,
 * built now), the ROOT store's size, a root found in it and its own chain.
 *
 * Built 32- and 64-bit: cl /nologo /W3 chain1610.c crypt32.lib wintrust.lib winhttp.lib
 * Run from scripts/windows-oracle: chain1610.exe CERTFOLDER SIGNEDPE
 */
#define _WIN32_WINNT 0x0A00
#define _CRT_SECURE_NO_WARNINGS
/* The whole CERT_CHAIN_PARA, as .NET passes it. */
#define CERT_CHAIN_PARA_HAS_EXTRA_FIELDS
#include <windows.h>
#include <wincrypt.h>
#include <wintrust.h>
#include <mscat.h>
#include <winhttp.h>
#include <stdio.h>
#include <stddef.h>
#include <string.h>

static const char *folder;

static BYTE *read_file(const char *path, DWORD *size)
{
    FILE *f = fopen(path, "rb");
    BYTE *data;
    long n;
    if (!f) {
        printf("cannot read %s\n", path);
        exit(1);
    }
    fseek(f, 0, SEEK_END);
    n = ftell(f);
    fseek(f, 0, SEEK_SET);
    data = (BYTE *)malloc(n ? n : 1);
    fread(data, 1, n, f);
    fclose(f);
    *size = (DWORD)n;
    return data;
}

static PCCERT_CONTEXT load(const char *name)
{
    char path[MAX_PATH];
    DWORD size;
    BYTE *data;
    PCCERT_CONTEXT ctx;
    sprintf(path, "%s\\%s.der", folder, name);
    data = read_file(path, &size);
    ctx = CertCreateCertificateContext(X509_ASN_ENCODING, data, size);
    if (!ctx) {
        printf("CertCreateCertificateContext %s: error 0x%lx\n", name, GetLastError());
        exit(1);
    }
    return ctx;
}

static void hex(const char *what, const BYTE *data, DWORD size)
{
    DWORD i;
    printf("%s %lu ", what, size);
    for (i = 0; i < size; i++)
        printf("%02x", data[i]);
    printf("\n");
}

static void usage(const char *what, PCERT_ENHKEY_USAGE u)
{
    DWORD i;
    if (!u) {
        printf(" %s=null", what);
        return;
    }
    printf(" %s=%lu", what, u->cUsageIdentifier);
    for (i = 0; i < u->cUsageIdentifier; i++)
        printf(":%s", u->rgpszUsageIdentifier[i]);
}

static void show_chain(PCCERT_CHAIN_CONTEXT chain)
{
    DWORD i, j;
    printf(" chain cb=%lu err=0x%lx info=0x%lx chains=%lu lower=%lu freshness=%d/%lu createflags=0x%lx\n", chain->cbSize,
           chain->TrustStatus.dwErrorStatus, chain->TrustStatus.dwInfoStatus, chain->cChain, chain->cLowerQualityChainContext,
           chain->fHasRevocationFreshnessTime, chain->dwRevocationFreshnessTime, chain->dwCreateFlags);
    for (i = 0; i < chain->cChain; i++) {
        PCERT_SIMPLE_CHAIN simple = chain->rgpChain[i];
        printf(" simple cb=%lu err=0x%lx info=0x%lx elements=%lu trustlist=%d freshness=%d/%lu\n", simple->cbSize,
               simple->TrustStatus.dwErrorStatus, simple->TrustStatus.dwInfoStatus, simple->cElement, simple->pTrustListInfo != NULL,
               simple->fHasRevocationFreshnessTime, simple->dwRevocationFreshnessTime);
        for (j = 0; j < simple->cElement; j++) {
            PCERT_CHAIN_ELEMENT e = simple->rgpElement[j];
            char name[128] = "";
            CertGetNameStringA(e->pCertContext, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, NULL, name, sizeof name);
            printf(" element %lu cb=%lu cn=%s err=0x%lx info=0x%lx", j, e->cbSize, name, e->TrustStatus.dwErrorStatus,
                   e->TrustStatus.dwInfoStatus);
            if (e->pRevocationInfo)
                printf(" rev=cb%lu/result0x%lx/oid%s/specific%d/fresh%d/crl%d", e->pRevocationInfo->cbSize,
                       e->pRevocationInfo->dwRevocationResult, e->pRevocationInfo->pszRevocationOid ? "set" : "null",
                       e->pRevocationInfo->pvOidSpecificInfo != NULL, e->pRevocationInfo->fHasFreshnessTime,
                       e->pRevocationInfo->pCrlInfo != NULL);
            else
                printf(" rev=null");
            usage("issuance", e->pIssuanceUsage);
            usage("app", e->pApplicationUsage);
            printf(" ext=%s\n", e->pwszExtendedErrorInfo ? "set" : "null");
        }
    }
}

static void policy(const char *what, PCCERT_CHAIN_CONTEXT chain, LPCSTR oid, DWORD flags, void *extra)
{
    CERT_CHAIN_POLICY_PARA para = {sizeof para};
    CERT_CHAIN_POLICY_STATUS status;
    BOOL ok;
    memset(&status, 0x55, sizeof status);
    status.cbSize = sizeof status;
    status.pvExtraPolicyStatus = NULL;
    para.dwFlags = flags;
    para.pvExtraPolicyPara = extra;
    SetLastError(0xdead);
    ok = CertVerifyCertificateChainPolicy(oid, chain, &para, &status);
    printf(" policy %s flags=0x%lx ret=%d err=0x%lx chain=%ld elem=%ld last=0x%lx\n", what, flags, ok, status.dwError,
           status.lChainIndex, status.lElementIndex, GetLastError());
}

static void ssl(PCCERT_CHAIN_CONTEXT chain, const wchar_t *host, DWORD auth, DWORD checks, DWORD flags)
{
    SSL_EXTRA_CERT_CHAIN_POLICY_PARA extra;
    char what[96];
    memset(&extra, 0, sizeof extra);
    extra.cbSize = sizeof extra;
    extra.dwAuthType = auth;
    extra.fdwChecks = checks;
    extra.pwszServerName = (wchar_t *)host;
    sprintf(what, "ssl host=%ls auth=%lu checks=0x%lx", host ? host : L"(null)", auth, checks);
    policy(what, chain, CERT_CHAIN_POLICY_SSL, flags, &extra);
}

static FILETIME at_time(void)
{
    SYSTEMTIME st = {2026, 7, 3, 1, 0, 0, 0, 0};
    FILETIME ft;
    SystemTimeToFileTime(&st, &ft);
    return ft;
}

#define USAGE_SERVER 1
#define USAGE_CLIENT 2
#define USAGE_OR 4

/* One chain: the leaf, the extra certificates, the usage asked, flags. */
static void chain_case(const char *name, HCERTCHAINENGINE engine, const char *leaf, const char *extra, int usage_kind, DWORD flags,
                       int now, const wchar_t *host)
{
    HCERTSTORE store = NULL;
    PCCERT_CONTEXT ctx = load(leaf);
    CERT_CHAIN_PARA para;
    LPSTR oids[2];
    DWORD count = 0;
    PCCERT_CHAIN_CONTEXT chain = NULL;
    FILETIME ft = at_time();
    BOOL ok;
    memset(&para, 0, sizeof para);
    para.cbSize = sizeof para;
    if (usage_kind & USAGE_SERVER)
        oids[count++] = szOID_PKIX_KP_SERVER_AUTH;
    if (usage_kind & USAGE_CLIENT)
        oids[count++] = szOID_PKIX_KP_CLIENT_AUTH;
    para.RequestedUsage.dwType = (usage_kind & USAGE_OR) ? USAGE_MATCH_TYPE_OR : USAGE_MATCH_TYPE_AND;
    para.RequestedUsage.Usage.cUsageIdentifier = count;
    para.RequestedUsage.Usage.rgpszUsageIdentifier = count ? oids : NULL;
    if (extra && *extra) {
        char copy[128], *part;
        store = CertOpenStore(CERT_STORE_PROV_MEMORY, 0, 0, 0, NULL);
        strcpy(copy, extra);
        for (part = strtok(copy, ","); part; part = strtok(NULL, ",")) {
            PCCERT_CONTEXT c = load(part);
            CertAddCertificateContextToStore(store, c, CERT_STORE_ADD_ALWAYS, NULL);
            CertFreeCertificateContext(c);
        }
    }
    SetLastError(0xdead);
    ok = CertGetCertificateChain(engine, ctx, now ? NULL : &ft, store, &para, flags, NULL, &chain);
    printf("case %s leaf=%s extra=%s usage=%d flags=0x%lx ret=%d last=0x%lx\n", name, leaf, extra ? extra : "", usage_kind, flags, ok,
           GetLastError());
    if (ok && chain) {
        PCERT_SIMPLE_CHAIN simple = chain->rgpChain[0];
        DWORD i;
        printf(" contexts end-same=%d", simple->rgpElement[0]->pCertContext == ctx);
        for (i = 0; i < simple->cElement; i++)
            printf(" %lu:%s", i,
                   simple->rgpElement[i]->pCertContext->hCertStore == store && store ? "extra"
                   : simple->rgpElement[i]->pCertContext->hCertStore == ctx->hCertStore ? "own"
                                                                                         : "other");
        printf("\n");
        show_chain(chain);
        policy("base", chain, CERT_CHAIN_POLICY_BASE, 0, NULL);
        policy("base", chain, CERT_CHAIN_POLICY_BASE, CERT_CHAIN_POLICY_IGNORE_ALL_NOT_TIME_VALID_FLAGS, NULL);
        policy("base", chain, CERT_CHAIN_POLICY_BASE, CERT_CHAIN_POLICY_ALLOW_UNKNOWN_CA_FLAG, NULL);
        policy("base", chain, CERT_CHAIN_POLICY_BASE, CERT_CHAIN_POLICY_IGNORE_WRONG_USAGE_FLAG, NULL);
        policy("base", chain, CERT_CHAIN_POLICY_BASE, CERT_CHAIN_POLICY_IGNORE_END_REV_UNKNOWN_FLAG, NULL);
        policy("base", chain, CERT_CHAIN_POLICY_BASE, CERT_CHAIN_POLICY_IGNORE_ALL_REV_UNKNOWN_FLAGS, NULL);
        policy("base", chain, CERT_CHAIN_POLICY_BASE, CERT_CHAIN_POLICY_IGNORE_CA_REV_UNKNOWN_FLAG, NULL);
        ssl(chain, host, AUTHTYPE_SERVER, 0, 0);
        ssl(chain, L"wrong.otw.test", AUTHTYPE_SERVER, 0, 0);
        ssl(chain, L"WRONG.otw.test", AUTHTYPE_SERVER, 0x1000, 0);
        ssl(chain, host, AUTHTYPE_SERVER, 0x100 | 0x2000, 0);
        ssl(chain, host, AUTHTYPE_SERVER, 0x200, 0);
        ssl(chain, host, AUTHTYPE_SERVER, 0x80, 0);
        ssl(chain, host, AUTHTYPE_SERVER, 0x100, 0);
        ssl(chain, host, AUTHTYPE_SERVER, 0x2000, 0);
        ssl(chain, L"SERVER.OTW.TEST", AUTHTYPE_SERVER, 0, 0);
        ssl(chain, L"*.otw.test", AUTHTYPE_SERVER, 0, 0);
        ssl(chain, host, AUTHTYPE_CLIENT, 0, 0);
        ssl(chain, NULL, AUTHTYPE_SERVER, 0, 0);
        policy("ssl-noextra", chain, CERT_CHAIN_POLICY_SSL, 0, NULL);
        CertFreeCertificateChain(chain);
    }
    CertFreeCertificateContext(ctx);
    if (store)
        CertCloseStore(store, 0);
}

static void sizes(void)
{
    printf("sizes ptr=%u chaincontext=%u simple=%u element=%u para=%u policypara=%u policystatus=%u sslpara=%u revinfo=%u "
           "engineconfig=%u enhkeyusage=%u usagematch=%u\n",
           (unsigned)sizeof(void *), (unsigned)sizeof(CERT_CHAIN_CONTEXT), (unsigned)sizeof(CERT_SIMPLE_CHAIN),
           (unsigned)sizeof(CERT_CHAIN_ELEMENT), (unsigned)sizeof(CERT_CHAIN_PARA), (unsigned)sizeof(CERT_CHAIN_POLICY_PARA),
           (unsigned)sizeof(CERT_CHAIN_POLICY_STATUS), (unsigned)sizeof(SSL_EXTRA_CERT_CHAIN_POLICY_PARA),
           (unsigned)sizeof(CERT_REVOCATION_INFO), (unsigned)sizeof(CERT_CHAIN_ENGINE_CONFIG), (unsigned)sizeof(CERT_ENHKEY_USAGE),
           (unsigned)sizeof(CERT_USAGE_MATCH));
    printf("offsets context: trust=%u cchain=%u rgp=%u clower=%u rgplower=%u fhas=%u fresh=%u create=%u id=%u\n",
           (unsigned)offsetof(CERT_CHAIN_CONTEXT, TrustStatus), (unsigned)offsetof(CERT_CHAIN_CONTEXT, cChain),
           (unsigned)offsetof(CERT_CHAIN_CONTEXT, rgpChain), (unsigned)offsetof(CERT_CHAIN_CONTEXT, cLowerQualityChainContext),
           (unsigned)offsetof(CERT_CHAIN_CONTEXT, rgpLowerQualityChainContext),
           (unsigned)offsetof(CERT_CHAIN_CONTEXT, fHasRevocationFreshnessTime),
           (unsigned)offsetof(CERT_CHAIN_CONTEXT, dwRevocationFreshnessTime), (unsigned)offsetof(CERT_CHAIN_CONTEXT, dwCreateFlags),
           (unsigned)offsetof(CERT_CHAIN_CONTEXT, ChainId));
    printf("offsets simple: trust=%u celement=%u rgp=%u trustlist=%u fhas=%u fresh=%u\n",
           (unsigned)offsetof(CERT_SIMPLE_CHAIN, TrustStatus), (unsigned)offsetof(CERT_SIMPLE_CHAIN, cElement),
           (unsigned)offsetof(CERT_SIMPLE_CHAIN, rgpElement), (unsigned)offsetof(CERT_SIMPLE_CHAIN, pTrustListInfo),
           (unsigned)offsetof(CERT_SIMPLE_CHAIN, fHasRevocationFreshnessTime),
           (unsigned)offsetof(CERT_SIMPLE_CHAIN, dwRevocationFreshnessTime));
    printf("offsets element: cert=%u trust=%u rev=%u issuance=%u app=%u ext=%u\n", (unsigned)offsetof(CERT_CHAIN_ELEMENT, pCertContext),
           (unsigned)offsetof(CERT_CHAIN_ELEMENT, TrustStatus), (unsigned)offsetof(CERT_CHAIN_ELEMENT, pRevocationInfo),
           (unsigned)offsetof(CERT_CHAIN_ELEMENT, pIssuanceUsage), (unsigned)offsetof(CERT_CHAIN_ELEMENT, pApplicationUsage),
           (unsigned)offsetof(CERT_CHAIN_ELEMENT, pwszExtendedErrorInfo));
    printf("offsets para: usage=%u type=%u count=%u list=%u issuance=%u timeout=%u fcheck=%u fresh=%u resync=%u strong=%u strongflags=%u\n",
           (unsigned)offsetof(CERT_CHAIN_PARA, RequestedUsage), (unsigned)offsetof(CERT_CHAIN_PARA, RequestedUsage.dwType),
           (unsigned)offsetof(CERT_CHAIN_PARA, RequestedUsage.Usage.cUsageIdentifier),
           (unsigned)offsetof(CERT_CHAIN_PARA, RequestedUsage.Usage.rgpszUsageIdentifier),
           (unsigned)offsetof(CERT_CHAIN_PARA, RequestedIssuancePolicy), (unsigned)offsetof(CERT_CHAIN_PARA, dwUrlRetrievalTimeout),
           (unsigned)offsetof(CERT_CHAIN_PARA, fCheckRevocationFreshnessTime),
           (unsigned)offsetof(CERT_CHAIN_PARA, dwRevocationFreshnessTime), (unsigned)offsetof(CERT_CHAIN_PARA, pftCacheResync),
           (unsigned)offsetof(CERT_CHAIN_PARA, pStrongSignPara), (unsigned)offsetof(CERT_CHAIN_PARA, dwStrongSignFlags));
    printf("offsets policy: flags=%u extra=%u status.err=%u status.chain=%u status.elem=%u status.extra=%u ssl.auth=%u ssl.checks=%u "
           "ssl.name=%u\n",
           (unsigned)offsetof(CERT_CHAIN_POLICY_PARA, dwFlags), (unsigned)offsetof(CERT_CHAIN_POLICY_PARA, pvExtraPolicyPara),
           (unsigned)offsetof(CERT_CHAIN_POLICY_STATUS, dwError), (unsigned)offsetof(CERT_CHAIN_POLICY_STATUS, lChainIndex),
           (unsigned)offsetof(CERT_CHAIN_POLICY_STATUS, lElementIndex), (unsigned)offsetof(CERT_CHAIN_POLICY_STATUS, pvExtraPolicyStatus),
           (unsigned)offsetof(SSL_EXTRA_CERT_CHAIN_POLICY_PARA, dwAuthType),
           (unsigned)offsetof(SSL_EXTRA_CERT_CHAIN_POLICY_PARA, fdwChecks),
           (unsigned)offsetof(SSL_EXTRA_CERT_CHAIN_POLICY_PARA, pwszServerName));
    printf("offsets engine: restricted=%u trust=%u other=%u cadditional=%u rghadditional=%u flags=%u timeout=%u maxcache=%u "
           "cycle=%u exclusiveroot=%u exclusivepeople=%u exclusiveflags=%u\n",
           (unsigned)offsetof(CERT_CHAIN_ENGINE_CONFIG, hRestrictedRoot), (unsigned)offsetof(CERT_CHAIN_ENGINE_CONFIG, hRestrictedTrust),
           (unsigned)offsetof(CERT_CHAIN_ENGINE_CONFIG, hRestrictedOther),
           (unsigned)offsetof(CERT_CHAIN_ENGINE_CONFIG, cAdditionalStore), (unsigned)offsetof(CERT_CHAIN_ENGINE_CONFIG, rghAdditionalStore),
           (unsigned)offsetof(CERT_CHAIN_ENGINE_CONFIG, dwFlags), (unsigned)offsetof(CERT_CHAIN_ENGINE_CONFIG, dwUrlRetrievalTimeout),
           (unsigned)offsetof(CERT_CHAIN_ENGINE_CONFIG, MaximumCachedCertificates),
           (unsigned)offsetof(CERT_CHAIN_ENGINE_CONFIG, CycleDetectionModulus),
           (unsigned)offsetof(CERT_CHAIN_ENGINE_CONFIG, hExclusiveRoot),
           (unsigned)offsetof(CERT_CHAIN_ENGINE_CONFIG, hExclusiveTrustedPeople),
           (unsigned)offsetof(CERT_CHAIN_ENGINE_CONFIG, dwExclusiveFlags));
}

static void bad_arguments(void)
{
    PCCERT_CONTEXT ctx = load("server");
    CERT_CHAIN_PARA para;
    PCCERT_CHAIN_CONTEXT chain = NULL, copy;
    CERT_CHAIN_POLICY_STATUS status = {sizeof status};
    CERT_CHAIN_POLICY_PARA ppara = {sizeof ppara};
    CERT_CHAIN_ENGINE_CONFIG config;
    HCERTCHAINENGINE engine = NULL;
    BOOL ok;
    memset(&para, 0, sizeof para);
    para.cbSize = sizeof para;
#define TRY(what, call)                                                                                              \
    __try {                                                                                                          \
        SetLastError(0xdead);                                                                                        \
        ok = (call);                                                                                                 \
        printf("args %s ret=%d last=0x%lx chain=%s\n", what, ok, GetLastError(), chain ? "set" : "null");           \
    } __except (EXCEPTION_EXECUTE_HANDLER) {                                                                         \
        printf("args %s exception 0x%lx\n", what, GetExceptionCode());                                               \
    }
    chain = NULL;
    TRY("getchain-null-cert", CertGetCertificateChain(NULL, NULL, NULL, NULL, &para, 0, NULL, &chain));
    chain = NULL;
    TRY("getchain-null-para", CertGetCertificateChain(NULL, ctx, NULL, NULL, NULL, 0, NULL, &chain));
    if (chain)
        CertFreeCertificateChain(chain);
    chain = NULL;
    TRY("getchain-null-out", CertGetCertificateChain(NULL, ctx, NULL, NULL, &para, 0, NULL, NULL));
    para.cbSize = 0;
    chain = NULL;
    TRY("getchain-para-cb0", CertGetCertificateChain(NULL, ctx, NULL, NULL, &para, 0, NULL, &chain));
    if (chain)
        CertFreeCertificateChain(chain);
    para.cbSize = 12; /* the old CERT_CHAIN_PARA (cbSize, RequestedUsage) on 32-bit */
    chain = NULL;
    TRY("getchain-para-cb12", CertGetCertificateChain(NULL, ctx, NULL, NULL, &para, 0, NULL, &chain));
    if (chain)
        CertFreeCertificateChain(chain);
    para.cbSize = sizeof para;
    chain = NULL;
    TRY("getchain-bad-engine", CertGetCertificateChain((HCERTCHAINENGINE)(ULONG_PTR)0x1234, ctx, NULL, NULL, &para, 0, NULL, &chain));
    if (chain)
        CertFreeCertificateChain(chain);
    chain = NULL;
    TRY("getchain-machine-engine", CertGetCertificateChain(HCCE_LOCAL_MACHINE, ctx, NULL, NULL, &para, 0, NULL, &chain));
    if (chain) {
        copy = CertDuplicateCertificateChain(chain);
        printf("duplicate same=%d\n", copy == chain);
        CertFreeCertificateChain(copy);
        TRY("policy-unknown-oid", CertVerifyCertificateChainPolicy((LPCSTR)99, chain, &ppara, &status));
        printf("  status err=0x%lx\n", status.dwError);
        TRY("policy-null-para", CertVerifyCertificateChainPolicy(CERT_CHAIN_POLICY_BASE, chain, NULL, &status));
        printf("  status err=0x%lx chain=%ld elem=%ld\n", status.dwError, status.lChainIndex, status.lElementIndex);
        status.cbSize = 0;
        TRY("policy-status-cb0", CertVerifyCertificateChainPolicy(CERT_CHAIN_POLICY_BASE, chain, &ppara, &status));
        printf("  status err=0x%lx\n", status.dwError);
        status.cbSize = sizeof status;
        TRY("policy-null-status", CertVerifyCertificateChainPolicy(CERT_CHAIN_POLICY_BASE, chain, &ppara, NULL));
        CertFreeCertificateChain(chain);
    }
    TRY("policy-null-chain", CertVerifyCertificateChainPolicy(CERT_CHAIN_POLICY_BASE, NULL, &ppara, &status));
    __try {
        CertFreeCertificateChain(NULL);
        printf("args free-null ok\n");
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("args free-null exception 0x%lx\n", GetExceptionCode());
    }
    __try {
        copy = CertDuplicateCertificateChain(NULL);
        printf("args duplicate-null ret=%s\n", copy ? "set" : "null");
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("args duplicate-null exception 0x%lx\n", GetExceptionCode());
    }
    memset(&config, 0, sizeof config);
    config.cbSize = 4;
    SetLastError(0xdead);
    ok = CertCreateCertificateChainEngine(&config, &engine);
    printf("args engine-cb4 ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    if (ok)
        CertFreeCertificateChainEngine(engine);
    config.cbSize = offsetof(CERT_CHAIN_ENGINE_CONFIG, hExclusiveRoot);
    SetLastError(0xdead);
    ok = CertCreateCertificateChainEngine(&config, &engine);
    printf("args engine-cb-old ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    if (ok)
        CertFreeCertificateChainEngine(engine);
    CertFreeCertificateChainEngine(NULL);
    printf("args engine-free-null ok\n");
    CertFreeCertificateContext(ctx);
}

static void save(const char *what, HCERTSTORE store, DWORD as)
{
    CRYPT_DATA_BLOB blob = {0, NULL};
    BOOL ok;
    SetLastError(0xdead);
    ok = CertSaveStore(store, X509_ASN_ENCODING | PKCS_7_ASN_ENCODING, as, CERT_STORE_SAVE_TO_MEMORY, &blob, 0);
    printf("save %s as=%lu size-query ret=%d size=%lu last=0x%lx\n", what, as, ok, blob.cbData, ok ? 0 : GetLastError());
    if (!ok)
        return;
    blob.pbData = (BYTE *)malloc(blob.cbData);
    ok = CertSaveStore(store, X509_ASN_ENCODING | PKCS_7_ASN_ENCODING, as, CERT_STORE_SAVE_TO_MEMORY, &blob, 0);
    printf("save %s as=%lu ret=%d\n", what, as, ok);
    hex("  bytes", blob.pbData, blob.cbData);
    blob.cbData -= 1;
    SetLastError(0xdead);
    ok = CertSaveStore(store, X509_ASN_ENCODING | PKCS_7_ASN_ENCODING, as, CERT_STORE_SAVE_TO_MEMORY, &blob, 0);
    printf("save %s as=%lu short ret=%d size=%lu last=0x%lx\n", what, as, ok, blob.cbData, ok ? 0 : GetLastError());
    free(blob.pbData);
}

static void stores(void)
{
    HCERTSTORE one = CertOpenStore(CERT_STORE_PROV_MEMORY, 0, 0, 0, NULL);
    HCERTSTORE two = CertOpenStore(CERT_STORE_PROV_MEMORY, 0, 0, 0, NULL);
    PCCERT_CONTEXT ca = load("ca"), server = load("server"), added = NULL, link = NULL, e;
    DWORD size, n;
    BYTE *data;
    char path[MAX_PATH];
    BOOL ok;
    CRYPT_DATA_BLOB blob = {0, NULL};
    save("empty", one, CERT_STORE_SAVE_AS_STORE);
    save("empty", one, CERT_STORE_SAVE_AS_PKCS7);
    sprintf(path, "%s\\ca.der", folder);
    data = read_file(path, &size);
    ok = CertAddEncodedCertificateToStore(one, X509_ASN_ENCODING, data, size, CERT_STORE_ADD_NEW, &added);
    printf("store add-encoded ret=%d instore=%d same-as-created=%d\n", ok, added && added->hCertStore == one, added == ca);
    SetLastError(0xdead);
    ok = CertAddEncodedCertificateToStore(one, X509_ASN_ENCODING, data, size, CERT_STORE_ADD_NEW, NULL);
    printf("store add-encoded-again ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    ok = CertAddCertificateContextToStore(one, server, CERT_STORE_ADD_ALWAYS, NULL);
    printf("store add-context ret=%d server-store-is-one=%d\n", ok, server->hCertStore == one);
    save("two-certs", one, CERT_STORE_SAVE_AS_STORE);
    save("two-certs", one, CERT_STORE_SAVE_AS_PKCS7);
    SetLastError(0xdead);
    ok = CertAddCertificateLinkToStore(two, added, CERT_STORE_ADD_ALWAYS, &link);
    printf("link ret=%d last=0x%lx same=%d store-is-two=%d store-is-one=%d\n", ok, ok ? 0 : GetLastError(), link == added,
           link && link->hCertStore == two, link && link->hCertStore == one);
    SetLastError(0xdead);
    ok = CertAddCertificateLinkToStore(two, added, CERT_STORE_ADD_NEW, NULL);
    printf("link again-new ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    SetLastError(0xdead);
    ok = CertAddCertificateLinkToStore(two, server, CERT_STORE_ADD_USE_EXISTING, NULL);
    printf("link server-use-existing ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    for (n = 0, e = NULL; (e = CertEnumCertificatesInStore(two, e)) != NULL; n++) {
        char name[64] = "";
        CertGetNameStringA(e, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, NULL, name, sizeof name);
        printf("link enum %lu %s store-is-two=%d\n", n, name, e->hCertStore == two);
    }
    printf("link enum end last=0x%lx\n", GetLastError());
    save("links", two, CERT_STORE_SAVE_AS_STORE);
    save("links", two, CERT_STORE_SAVE_AS_PKCS7);
    __try {
        SetLastError(0xdead);
        ok = CertAddCertificateLinkToStore(NULL, added, CERT_STORE_ADD_ALWAYS, NULL);
        printf("link null-store ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("link null-store exception 0x%lx\n", GetExceptionCode());
    }
    SetLastError(0xdead);
    ok = CertAddCertificateLinkToStore(two, added, 99, NULL);
    printf("link bad-disposition ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    SetLastError(0xdead);
    ok = CertSaveStore(one, X509_ASN_ENCODING | PKCS_7_ASN_ENCODING, 7, CERT_STORE_SAVE_TO_MEMORY, &blob, 0);
    printf("save bad-as ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    SetLastError(0xdead);
    ok = CertSaveStore(one, X509_ASN_ENCODING | PKCS_7_ASN_ENCODING, CERT_STORE_SAVE_AS_STORE, 9, &blob, 0);
    printf("save bad-to ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    SetLastError(0xdead);
    ok = CertSaveStore(one, X509_ASN_ENCODING | PKCS_7_ASN_ENCODING, CERT_STORE_SAVE_AS_PKCS7, CERT_STORE_SAVE_TO_FILENAME_W,
                       (void *)L"out\\saved1610.p7b", 0);
    printf("save file-w ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    if (ok) {
        BYTE *saved = read_file("out\\saved1610.p7b", &n);
        hex("  file", saved, n);
        free(saved);
        DeleteFileA("out\\saved1610.p7b");
    }
    SetLastError(0xdead);
    ok = CertSaveStore(one, X509_ASN_ENCODING | PKCS_7_ASN_ENCODING, CERT_STORE_SAVE_AS_STORE, CERT_STORE_SAVE_TO_FILENAME_A,
                       (void *)"out\\saved1610.sst", 0);
    printf("save file-a ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    if (ok) {
        BYTE *saved = read_file("out\\saved1610.sst", &n);
        hex("  file", saved, n);
        free(saved);
        DeleteFileA("out\\saved1610.sst");
    }
    {
        HANDLE file = CreateFileA("out\\saved1610.bin", GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
        SetLastError(0xdead);
        ok = CertSaveStore(one, X509_ASN_ENCODING | PKCS_7_ASN_ENCODING, CERT_STORE_SAVE_AS_STORE, CERT_STORE_SAVE_TO_FILE, file, 0);
        printf("save handle ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
        CloseHandle(file);
        DeleteFileA("out\\saved1610.bin");
    }
    /* CertCreateCertificateContext of bytes that are no certificate. */
    SetLastError(0xdead);
    e = CertCreateCertificateContext(X509_ASN_ENCODING, (const BYTE *)"\x30\x03\x02\x01\x01", 5);
    printf("create bad ret=%s last=0x%lx\n", e ? "set" : "null", GetLastError());
    SetLastError(0xdead);
    e = CertCreateCertificateContext(X509_ASN_ENCODING, data, 0);
    printf("create empty ret=%s last=0x%lx\n", e ? "set" : "null", GetLastError());
    SetLastError(0xdead);
    e = CertCreateCertificateContext(0, data, size);
    printf("create no-encoding ret=%s last=0x%lx\n", e ? "set" : "null", GetLastError());
    e = CertCreateCertificateContext(X509_ASN_ENCODING, data, size);
    printf("create store=%s\n", e && e->hCertStore ? "set" : "null");
    if (e) {
        PCCERT_CONTEXT f = NULL;
        DWORD k = 0;
        while ((f = CertEnumCertificatesInStore(e->hCertStore, f)) != NULL)
            k++;
        printf("create store-holds=%lu\n", k);
        CertFreeCertificateContext(e);
    }
    free(data);
    /* CryptHashPublicKeyInfo of the server's key. */
    {
        BYTE hash[64];
        DWORD cb = 0;
        ALG_ID algs[] = {0, CALG_SHA1, CALG_MD5, CALG_SHA_256, CALG_SHA_512, 0xdead};
        int i;
        SetLastError(0xdead);
        ok = CryptHashPublicKeyInfo(0, 0, 0, X509_ASN_ENCODING, &server->pCertInfo->SubjectPublicKeyInfo, NULL, &cb);
        printf("hashkey size-query ret=%d size=%lu last=0x%lx\n", ok, cb, ok ? 0 : GetLastError());
        for (i = 0; i < 6; i++) {
            char what[32];
            cb = sizeof hash;
            SetLastError(0xdead);
            ok = CryptHashPublicKeyInfo(0, algs[i], 0, X509_ASN_ENCODING, &server->pCertInfo->SubjectPublicKeyInfo, hash, &cb);
            sprintf(what, "hashkey alg=0x%x ret=%d last=0x%lx", algs[i], ok, ok ? 0 : GetLastError());
            hex(what, ok ? hash : (BYTE *)"", ok ? cb : 0);
        }
        cb = 4;
        SetLastError(0xdead);
        ok = CryptHashPublicKeyInfo(0, 0, 0, X509_ASN_ENCODING, &server->pCertInfo->SubjectPublicKeyInfo, hash, &cb);
        printf("hashkey short ret=%d size=%lu last=0x%lx\n", ok, cb, ok ? 0 : GetLastError());
        cb = sizeof hash;
        SetLastError(0xdead);
        ok = CryptHashPublicKeyInfo(0, 0, 0, 0, &server->pCertInfo->SubjectPublicKeyInfo, hash, &cb);
        printf("hashkey no-encoding ret=%d size=%lu last=0x%lx\n", ok, cb, ok ? 0 : GetLastError());
        hex("  spki", server->pCertInfo->SubjectPublicKeyInfo.PublicKey.pbData, 8);
    }
    CertFreeCertificateContext(link);
    CertFreeCertificateContext(added);
    CertFreeCertificateContext(ca);
    CertFreeCertificateContext(server);
    CertCloseStore(two, 0);
    CertCloseStore(one, 0);
}

static void catalogs(const char *pe)
{
    HCATADMIN admin = NULL, admin2 = NULL;
    HCATINFO info;
    BYTE hash[64];
    DWORD cb;
    BOOL ok;
    HANDLE file;
    const char *files[2] = {"out\\cat1610.txt", pe};
    int i;
    FILE *f = fopen(files[0], "wb");
    fputs("OTW catalog probe 1610\n", f);
    fclose(f);
    SetLastError(0xdead);
    ok = CryptCATAdminAcquireContext(&admin, NULL, 0);
    printf("cat acquire ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    SetLastError(0xdead);
    ok = CryptCATAdminAcquireContext2(&admin2, NULL, BCRYPT_SHA256_ALGORITHM, NULL, 0);
    printf("cat acquire2 ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    SetLastError(0xdead);
    ok = CryptCATAdminAcquireContext2(NULL, NULL, NULL, NULL, 0);
    printf("cat acquire2-null ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    for (i = 0; i < 2; i++) {
        char what[96];
        file = CreateFileA(files[i], GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
        cb = 0;
        SetLastError(0xdead);
        ok = CryptCATAdminCalcHashFromFileHandle(file, &cb, NULL, 0);
        printf("cat hash file=%d size-query ret=%d size=%lu last=0x%lx\n", i, ok, cb, ok ? 0 : GetLastError());
        cb = sizeof hash;
        SetLastError(0xdead);
        ok = CryptCATAdminCalcHashFromFileHandle(file, &cb, hash, 0);
        sprintf(what, "cat hash file=%d ret=%d last=0x%lx", i, ok, ok ? 0 : GetLastError());
        hex(what, hash, ok ? cb : 0);
        if (ok) {
            SetLastError(0xdead);
            info = CryptCATAdminEnumCatalogFromHash(admin, hash, cb, 0, NULL);
            printf("cat enum file=%d ret=%s last=0x%lx\n", i, info ? "set" : "null", GetLastError());
            if (info)
                CryptCATAdminReleaseCatalogContext(admin, info, 0);
        }
        cb = 4;
        SetLastError(0xdead);
        ok = CryptCATAdminCalcHashFromFileHandle(file, &cb, hash, 0);
        printf("cat hash file=%d short ret=%d size=%lu last=0x%lx\n", i, ok, cb, ok ? 0 : GetLastError());
        cb = sizeof hash;
        SetLastError(0xdead);
        ok = CryptCATAdminCalcHashFromFileHandle2(admin2, file, &cb, hash, 0);
        sprintf(what, "cat hash2 file=%d ret=%d last=0x%lx", i, ok, ok ? 0 : GetLastError());
        hex(what, hash, ok ? cb : 0);
        if (ok) {
            SetLastError(0xdead);
            info = CryptCATAdminEnumCatalogFromHash(admin2, hash, cb, 0, NULL);
            printf("cat enum2 file=%d ret=%s last=0x%lx\n", i, info ? "set" : "null", GetLastError());
        }
        CloseHandle(file);
    }
    cb = sizeof hash;
    SetLastError(0xdead);
    ok = CryptCATAdminCalcHashFromFileHandle(INVALID_HANDLE_VALUE, &cb, hash, 0);
    printf("cat hash bad-handle ret=%d size=%lu last=0x%lx\n", ok, cb, ok ? 0 : GetLastError());
    SetLastError(0xdead);
    ok = CryptCATAdminCalcHashFromFileHandle(NULL, &cb, hash, 0);
    printf("cat hash null-handle ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    SetLastError(0xdead);
    info = CryptCATAdminEnumCatalogFromHash(NULL, hash, 20, 0, NULL);
    printf("cat enum null-admin ret=%s last=0x%lx\n", info ? "set" : "null", GetLastError());
    {
        CATALOG_INFO ci;
        memset(&ci, 0, sizeof ci);
        ci.cbStruct = sizeof ci;
        SetLastError(0xdead);
        ok = CryptCATCatalogInfoFromContext(NULL, &ci, 0);
        printf("cat info null ret=%d last=0x%lx sizeof=%u\n", ok, ok ? 0 : GetLastError(), (unsigned)sizeof ci);
    }
    SetLastError(0xdead);
    ok = CryptCATAdminReleaseCatalogContext(admin, NULL, 0);
    printf("cat release-catalog-null ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    SetLastError(0xdead);
    ok = CryptCATAdminReleaseContext(admin, 0);
    printf("cat release ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    SetLastError(0xdead);
    ok = CryptCATAdminReleaseContext(admin2, 0);
    printf("cat release2 ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    SetLastError(0xdead);
    ok = CryptCATAdminReleaseContext(NULL, 0);
    printf("cat release-null ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    DeleteFileA(files[0]);
}

/* Round r1655 (#1655, #1627): chains to public roots. The certificate a
 * live server sends (WinHTTP, its intermediates in the context's store),
 * built now: each element's name, bits, whether the ROOT store holds it;
 * the policies. Then the ROOT store itself: its size through each way of
 * opening it, a root found by name and by SHA-1, and a root's own chain. */
static int in_store(HCERTSTORE store, PCCERT_CONTEXT ctx)
{
    PCCERT_CONTEXT found = CertFindCertificateInStore(store, X509_ASN_ENCODING, 0, CERT_FIND_EXISTING, ctx, NULL);
    if (found)
        CertFreeCertificateContext(found);
    return found != NULL;
}

static int count(HCERTSTORE store)
{
    PCCERT_CONTEXT c = NULL;
    int n = 0;
    if (!store)
        return -1;
    while ((c = CertEnumCertificatesInStore(store, c)) != NULL)
        n++;
    return n;
}

static void public_chain(HCERTSTORE roots, PCCERT_CONTEXT ctx, const wchar_t *host)
{
    CERT_CHAIN_PARA para;
    LPSTR oid = szOID_PKIX_KP_SERVER_AUTH;
    PCCERT_CHAIN_CONTEXT chain = NULL;
    BOOL ok;
    DWORD i;
    memset(&para, 0, sizeof para);
    para.cbSize = sizeof para;
    para.RequestedUsage.dwType = USAGE_MATCH_TYPE_AND;
    para.RequestedUsage.Usage.cUsageIdentifier = 1;
    para.RequestedUsage.Usage.rgpszUsageIdentifier = &oid;
    SetLastError(0xdead);
    ok = CertGetCertificateChain(NULL, ctx, NULL, ctx->hCertStore, &para, 0, NULL, &chain);
    printf(" chain ret=%d last=0x%lx sent=%d\n", ok, GetLastError(), count(ctx->hCertStore));
    if (!ok || !chain)
        return;
    show_chain(chain);
    for (i = 0; i < chain->rgpChain[0]->cElement; i++) {
        PCCERT_CONTEXT e = chain->rgpChain[0]->rgpElement[i]->pCertContext;
        printf(" element %lu inroot=%d end-same=%d selfnamed=%d\n", i, in_store(roots, e), e == ctx,
               CertCompareCertificateName(X509_ASN_ENCODING, &e->pCertInfo->Subject, &e->pCertInfo->Issuer));
    }
    policy("base", chain, CERT_CHAIN_POLICY_BASE, 0, NULL);
    ssl(chain, host, AUTHTYPE_SERVER, 0, 0);
    ssl(chain, L"wrong.otw.test", AUTHTYPE_SERVER, 0, 0);
    CertFreeCertificateChain(chain);
}

static void public_site(HCERTSTORE roots, const wchar_t *host)
{
    HINTERNET session, connection = NULL, request = NULL;
    PCCERT_CONTEXT ctx = NULL;
    DWORD size = sizeof ctx;
    BOOL ok = FALSE;
    session = WinHttpOpen(L"chain1610", WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, NULL, NULL, 0);
    if (session)
        connection = WinHttpConnect(session, host, 443, 0);
    if (connection)
        request = WinHttpOpenRequest(connection, L"HEAD", L"/", NULL, NULL, NULL, WINHTTP_FLAG_SECURE);
    if (request)
        ok = WinHttpSendRequest(request, NULL, 0, NULL, 0, 0, 0) && WinHttpReceiveResponse(request, NULL);
    if (ok)
        ok = WinHttpQueryOption(request, WINHTTP_OPTION_SERVER_CERT_CONTEXT, &ctx, &size);
    printf("public %ls ret=%d last=0x%lx\n", host, ok, ok ? 0 : GetLastError());
    if (ok && ctx) {
        public_chain(roots, ctx, host);
        CertFreeCertificateContext(ctx);
    }
    if (request)
        WinHttpCloseHandle(request);
    if (connection)
        WinHttpCloseHandle(connection);
    if (session)
        WinHttpCloseHandle(session);
}

static void public_roots(void)
{
    HCERTSTORE user = CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, CERT_SYSTEM_STORE_CURRENT_USER, L"Root");
    HCERTSTORE machine = CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, CERT_SYSTEM_STORE_LOCAL_MACHINE, L"Root");
    HCERTSTORE system = CertOpenSystemStoreW(0, L"ROOT");
    HCERTSTORE upper = CertOpenStore(CERT_STORE_PROV_SYSTEM_A, 0, 0, CERT_SYSTEM_STORE_CURRENT_USER, "ROOT");
    HCERTSTORE ca = CertOpenSystemStoreW(0, L"CA");
    PCCERT_CONTEXT root;
    printf("roots user=%d machine=%d system=%d upper=%d ca=%d\n", count(user), count(machine), count(system), count(upper), count(ca));
    root = CertFindCertificateInStore(system, X509_ASN_ENCODING, 0, CERT_FIND_SUBJECT_STR_W, L"ISRG Root X1", NULL);
    printf("roots find-subject ret=%d last=0x%lx\n", root != NULL, root ? 0 : GetLastError());
    if (root) {
        BYTE hash[20];
        DWORD size = sizeof hash;
        CRYPT_HASH_BLOB blob;
        PCCERT_CONTEXT again;
        char name[128] = "";
        CertGetNameStringA(root, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, NULL, name, sizeof name);
        CertGetCertificateContextProperty(root, CERT_SHA1_HASH_PROP_ID, hash, &size);
        blob.cbData = size;
        blob.pbData = hash;
        again = CertFindCertificateInStore(system, X509_ASN_ENCODING, 0, CERT_FIND_SHA1_HASH, &blob, NULL);
        printf("roots found cn=%s by-sha1=%d same=%d store-is-system=%d\n", name, again != NULL, again == root, root->hCertStore == system);
        if (again)
            CertFreeCertificateContext(again);
        printf("root-alone\n");
        public_chain(system, root, L"isrg.otw.test");
        CertFreeCertificateContext(root);
    }
    public_site(system, L"letsencrypt.org");
    public_site(system, L"github.com");
    public_site(system, L"www.digicert.com");
    public_site(system, L"www.google.com");
    printf("roots after user=%d machine=%d system=%d\n", count(user), count(machine), count(system));
    CertCloseStore(user, 0);
    CertCloseStore(machine, 0);
    CertCloseStore(system, 0);
    CertCloseStore(upper, 0);
    CertCloseStore(ca, 0);
}

static HCERTSTORE machine_root(void)
{
    return CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, CERT_SYSTEM_STORE_LOCAL_MACHINE, L"Root");
}

/* Round r1655: a CA given twice, under a trusted root (xca) and
 * cross-signed by a root nobody trusts (xcross under xold), in either
 * order, with and without the other root; xroot in LocalMachine\Root for
 * the run, then none trusted. */
static void cross_cases(void)
{
    HCERTSTORE store = machine_root();
    PCCERT_CONTEXT root = load("xroot");
    BOOL ok = store && CertAddCertificateContextToStore(store, root, CERT_STORE_ADD_REPLACE_EXISTING, NULL);
    printf("cross-root add ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    if (ok) {
        chain_case("cross-both", NULL, "xserver", "xcross,xca", USAGE_SERVER, 0, 0, L"xserver.otw.test");
        chain_case("cross-both2", NULL, "xserver", "xca,xcross", USAGE_SERVER, 0, 0, L"xserver.otw.test");
        chain_case("cross-only", NULL, "xserver", "xcross", USAGE_SERVER, 0, 0, L"xserver.otw.test");
        chain_case("cross-old", NULL, "xserver", "xcross,xold", USAGE_SERVER, 0, 0, L"xserver.otw.test");
        chain_case("cross-all", NULL, "xserver", "xcross,xold,xca", USAGE_SERVER, 0, 0, L"xserver.otw.test");
        chain_case("cross-all2", NULL, "xserver", "xca,xold,xcross", USAGE_SERVER, 0, 0, L"xserver.otw.test");
        {
            PCCERT_CONTEXT found = CertFindCertificateInStore(store, X509_ASN_ENCODING, 0, CERT_FIND_EXISTING, root, NULL);
            if (found)
                printf("cross-root delete ret=%d\n", CertDeleteCertificateFromStore(found));
        }
    }
    chain_case("untrusted-cross-all", NULL, "xserver", "xcross,xold,xca", USAGE_SERVER, 0, 0, L"xserver.otw.test");
    chain_case("untrusted-cross-all2", NULL, "xserver", "xca,xold,xcross", USAGE_SERVER, 0, 0, L"xserver.otw.test");
    if (store)
        CertCloseStore(store, 0);
    CertFreeCertificateContext(root);
}

static void trusted_cases(const char *prefix, HCERTCHAINENGINE engine)
{
    char n[64];
#define C(name, leaf, extra, usage, flags, host)                                                                       \
    sprintf(n, "%s%s", prefix, name);                                                                                  \
    chain_case(n, engine, leaf, extra, usage, flags, 0, host);
    C("server", "server", "ca", USAGE_SERVER, 0, L"server.otw.test");
    C("server-nousage", "server", "ca", 0, 0, L"server.otw.test");
    C("server-withroot", "server", "ca,root", USAGE_SERVER, 0, L"server.otw.test");
    C("server-clientusage", "server", "ca", USAGE_CLIENT, 0, L"server.otw.test");
    C("server-both-and", "server", "ca", USAGE_SERVER | USAGE_CLIENT, 0, L"server.otw.test");
    C("server-both-or", "server", "ca", USAGE_SERVER | USAGE_CLIENT | USAGE_OR, 0, L"server.otw.test");
    C("client", "client", "ca", USAGE_SERVER, 0, L"client.otw.test");
    C("client-nousage", "client", "ca", 0, 0, L"client.otw.test");
    C("expired", "expired", "ca", USAGE_SERVER, 0, L"expired.otw.test");
    C("future", "future", "ca", USAGE_SERVER, 0, L"future.otw.test");
    C("noeku", "noeku", "ca", USAGE_SERVER, 0, L"noeku.otw.test");
    C("self", "self", "", USAGE_SERVER, 0, L"self.otw.test");
    C("badsig", "badsig", "ca", USAGE_SERVER, 0, L"server.otw.test");
    C("orphan", "orphan", "ca", USAGE_SERVER, 0, L"orphan.otw.test");
    C("orphan-rev", "orphan", "ca", USAGE_SERVER, CERT_CHAIN_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT, L"orphan.otw.test");
    C("oldclient", "oldclient", "ca", USAGE_SERVER, 0, L"oldclient.otw.test");
    C("noaki", "noaki", "ca", USAGE_SERVER, 0, L"noaki.otw.test");
    C("exactaki", "exactaki", "ca", USAGE_SERVER, 0, L"exactaki.otw.test");
    C("self-rev", "self", "", USAGE_SERVER, CERT_CHAIN_REVOCATION_CHECK_CHAIN, L"self.otw.test");
    C("root", "root", "", 0, 0, L"root.otw.test");
    C("ca", "ca", "", 0, 0, L"ca.otw.test");
    C("rev-end", "server", "ca", USAGE_SERVER, CERT_CHAIN_REVOCATION_CHECK_END_CERT, L"server.otw.test");
    C("rev-chain", "server", "ca", USAGE_SERVER, CERT_CHAIN_REVOCATION_CHECK_CHAIN, L"server.otw.test");
    C("rev-exroot", "server", "ca", USAGE_SERVER, CERT_CHAIN_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT, L"server.otw.test");
    C("rev-exroot-cache", "server", "ca", USAGE_SERVER,
      CERT_CHAIN_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT | CERT_CHAIN_REVOCATION_CHECK_CACHE_ONLY, L"server.otw.test");
    C("rev-expired", "expired", "ca", USAGE_SERVER, CERT_CHAIN_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT, L"expired.otw.test");
    C("nocache", "server", "ca", USAGE_SERVER, CERT_CHAIN_DISABLE_AIA | CERT_CHAIN_CACHE_END_CERT, L"server.otw.test");
}

int main(int argc, char **argv)
{
    HCERTSTORE root_store, exclusive;
    PCCERT_CONTEXT root;
    CERT_CHAIN_ENGINE_CONFIG config;
    HCERTCHAINENGINE engine = NULL;
    BOOL ok;
    if (argc < 3) {
        printf("usage: chain1610 CERTFOLDER SIGNEDPE\n");
        return 1;
    }
    folder = argv[1];
    setvbuf(stdout, NULL, _IONBF, 0);
    sizes();
    /* Nothing of the test PKI trusted yet. */
    chain_case("untrusted-server-first-nostore", NULL, "server", "", USAGE_SERVER, 0, 0, L"server.otw.test");
    chain_case("untrusted-server", NULL, "server", "ca,root", USAGE_SERVER, 0, 0, L"server.otw.test");
    chain_case("untrusted-server-noroot", NULL, "server", "ca", USAGE_SERVER, 0, 0, L"server.otw.test");
    chain_case("untrusted-self", NULL, "self", "", USAGE_SERVER, 0, 0, L"self.otw.test");
    chain_case("untrusted-root", NULL, "root", "", 0, 0, 0, L"root.otw.test");
    chain_case("untrusted-expired", NULL, "expired", "ca,root", USAGE_SERVER, 0, 0, L"expired.otw.test");
    chain_case("untrusted-server-now", NULL, "server", "ca,root", USAGE_SERVER, 0, 1, L"server.otw.test");
    chain_case("untrusted-client", NULL, "client", "ca,root", USAGE_SERVER, 0, 0, L"client.otw.test");
    chain_case("untrusted-noaki", NULL, "noaki", "ca,root", USAGE_SERVER, 0, 0, L"noaki.otw.test");
    chain_case("untrusted-rev", NULL, "server", "ca,root", USAGE_SERVER, CERT_CHAIN_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT, 0,
               L"server.otw.test");
    bad_arguments();
    stores();
    catalogs(argv[2]);
    /* The engine's exclusive root. */
    root = load("root");
    exclusive = CertOpenStore(CERT_STORE_PROV_MEMORY, 0, 0, 0, NULL);
    CertAddCertificateContextToStore(exclusive, root, CERT_STORE_ADD_ALWAYS, NULL);
    memset(&config, 0, sizeof config);
    config.cbSize = sizeof config;
    config.hExclusiveRoot = exclusive;
    ok = CertCreateCertificateChainEngine(&config, &engine);
    printf("engine exclusive ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    if (ok) {
        chain_case("exclusive-server", engine, "server", "ca", USAGE_SERVER, 0, 0, L"server.otw.test");
        chain_case("exclusive-self", engine, "self", "", USAGE_SERVER, 0, 0, L"self.otw.test");
        chain_case("exclusive-root", engine, "root", "", 0, 0, 0, L"root.otw.test");
        chain_case("exclusive-expired", engine, "expired", "ca", USAGE_SERVER, 0, 0, L"expired.otw.test");
        CertFreeCertificateChainEngine(engine);
    }
    /* The root in LocalMachine\Root, for the run. */
    root_store = machine_root();
    ok = root_store && CertAddCertificateContextToStore(root_store, root, CERT_STORE_ADD_REPLACE_EXISTING, NULL);
    printf("machine-root add ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    if (ok) {
        trusted_cases("", NULL);
        chain_case("server-now", NULL, "server", "ca", USAGE_SERVER, 0, 1, L"server.otw.test");
        chain_case("server-last-nostore", NULL, "server", "", USAGE_SERVER, 0, 0, L"server.otw.test");
        {
            PCCERT_CONTEXT found = CertFindCertificateInStore(root_store, X509_ASN_ENCODING, 0, CERT_FIND_EXISTING, root, NULL);
            if (found)
                printf("machine-root delete ret=%d\n", CertDeleteCertificateFromStore(found));
        }
    }
    if (root_store)
        CertCloseStore(root_store, 0);
    CertFreeCertificateContext(root);
    CertCloseStore(exclusive, 0);
    public_roots();
    cross_cases();
    printf("done\n");
    return 0;
}
