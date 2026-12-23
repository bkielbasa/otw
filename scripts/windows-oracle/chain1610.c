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
 * Round r1685 (#1685), run alone with a third argument "r1685": enhanced
 * key usages, the stores a browser's root scan opens, usage properties.
 * Round r1718 (#1718, #1628), run alone with "r1718": roots a program adds
 * to the ROOT stores, Disallowed, stores made by name, CertFindChainInStore,
 * CryptMsgOpenToDecode, the other chain policies (at the end of the file).
 * Round r1746 (#1746), run alone with "r1746": a certificate's key
 * properties (CRYPT_KEY_PROV_INFO, CERT_KEY_CONTEXT, the CSP and NCrypt
 * handles), CryptAcquireCertificatePrivateKey, CertFindChainInStore's key
 * filter, the system MY stores (at the end of the file).
 * Round r1686 (#1686), run alone with "r1686" and the folder
 * chain1686-pki.sh makes: issuance usages from certificate policies (at the
 * end of the file).
 *
 * Built 32- and 64-bit: cl /nologo /W3 chain1610.c crypt32.lib wintrust.lib winhttp.lib
 * Run from scripts/windows-oracle: chain1610.exe CERTFOLDER SIGNEDPE
 */
#define _WIN32_WINNT 0x0A00
#define _CRT_SECURE_NO_WARNINGS
/* The whole CERT_CHAIN_PARA, as .NET passes it. */
#define CERT_CHAIN_PARA_HAS_EXTRA_FIELDS
/* CertFindChainInStore's issuer indexes (round r1718). */
#define CERT_CHAIN_FIND_BY_ISSUER_PARA_HAS_EXTRA_FIELDS
#include <windows.h>
#include <wincrypt.h>
#include <wintrust.h>
#include <mscat.h>
#include <winhttp.h>
#include <stdio.h>
#include <stddef.h>
#include <stdlib.h>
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

/* Round r1685 (#1685), run alone (`chain1610.exe CERTFOLDER SIGNEDPE r1685`,
 * so that the 32-bit probe gets to it): CertGetEnhancedKeyUsage with each
 * flag on certificates with and without an extension and a property (sizes,
 * a short buffer, the block's layout), CertSetEnhancedKeyUsage,
 * CertAdd/RemoveEnhancedKeyUsageIdentifier and the property's bytes,
 * CertGetValidUsages; the system stores a browser's scan of the OS's roots
 * opens (each location, read-only, existing only) and what each of their
 * roots answers (usages, its own chain for server auth); a chain under a
 * root whose usage property is set, and under a leaf's and a CA's. */
static void eku_show(const char *what, PCCERT_CONTEXT ctx, DWORD flags)
{
    DWORD size = 0x5555, room, i;
    BOOL ok;
    BYTE *buf;
    PCERT_ENHKEY_USAGE u;
    SetLastError(0xdead);
    ok = CertGetEnhancedKeyUsage(ctx, flags, NULL, &size);
    printf("eku %s flags=0x%lx query ret=%d size=%lu last=0x%lx\n", what, flags, ok, size, GetLastError());
    if (!ok || size > 0x10000)
        return;
    buf = (BYTE *)malloc(size + 64);
    if (size > 0) {
        memset(buf, 0xcc, size + 64);
        room = size - 1;
        SetLastError(0xdead);
        ok = CertGetEnhancedKeyUsage(ctx, flags, (PCERT_ENHKEY_USAGE)buf, &room);
        printf("eku %s flags=0x%lx short ret=%d size=%lu last=0x%lx untouched=%d\n", what, flags, ok, room, GetLastError(), buf[0] == 0xcc);
    }
    memset(buf, 0xcc, size + 64);
    room = 0;
    SetLastError(0xdead);
    ok = CertGetEnhancedKeyUsage(ctx, flags, (PCERT_ENHKEY_USAGE)buf, &room);
    printf("eku %s flags=0x%lx zero ret=%d size=%lu last=0x%lx untouched=%d\n", what, flags, ok, room, GetLastError(), buf[0] == 0xcc);
    memset(buf, 0xcc, size + 64);
    room = size + 64;
    SetLastError(0xdead);
    ok = CertGetEnhancedKeyUsage(ctx, flags, (PCERT_ENHKEY_USAGE)buf, &room);
    u = (PCERT_ENHKEY_USAGE)buf;
    printf("eku %s flags=0x%lx big ret=%d size=%lu last=0x%lx", what, flags, ok, room, GetLastError());
    if (ok) {
        DWORD tail = (DWORD)sizeof(CERT_ENHKEY_USAGE) + u->cUsageIdentifier * (DWORD)sizeof(LPSTR);
        printf(" count=%lu list=%ld", u->cUsageIdentifier, u->rgpszUsageIdentifier ? (long)((BYTE *)u->rgpszUsageIdentifier - buf) : -1L);
        for (i = 0; i < u->cUsageIdentifier; i++)
            printf(" %ld:%s", (long)((BYTE *)u->rgpszUsageIdentifier[i] - buf), u->rgpszUsageIdentifier[i]);
        printf("\n");
        if (tail <= room)
            hex("eku tail", buf + tail, room - tail > 160 ? 160 : room - tail);
    } else {
        printf("\n");
    }
    memset(buf, 0xcc, size + 64);
    room = size;
    SetLastError(0xdead);
    ok = CertGetEnhancedKeyUsage(ctx, flags, (PCERT_ENHKEY_USAGE)buf, &room);
    printf("eku %s flags=0x%lx exact ret=%d size=%lu last=0x%lx\n", what, flags, ok, room, GetLastError());
    free(buf);
}

static void eku_all(const char *what, PCCERT_CONTEXT ctx)
{
    eku_show(what, ctx, 0);
    eku_show(what, ctx, CERT_FIND_EXT_ONLY_ENHKEY_USAGE_FLAG);
    eku_show(what, ctx, CERT_FIND_PROP_ONLY_ENHKEY_USAGE_FLAG);
}

static void eku_property(const char *what, PCCERT_CONTEXT ctx)
{
    BYTE data[512];
    DWORD size = sizeof data;
    BOOL ok;
    SetLastError(0xdead);
    ok = CertGetCertificateContextProperty(ctx, CERT_ENHKEY_USAGE_PROP_ID, data, &size);
    if (ok)
        hex(what, data, size);
    else
        printf("%s none last=0x%lx\n", what, GetLastError());
}

static void eku_set(const char *what, PCCERT_CONTEXT ctx, int n, LPSTR *oids)
{
    CERT_ENHKEY_USAGE u;
    BOOL ok;
    u.cUsageIdentifier = n < 0 ? 0 : (DWORD)n;
    u.rgpszUsageIdentifier = n > 0 ? oids : NULL;
    SetLastError(0xdead);
    ok = CertSetEnhancedKeyUsage(ctx, n < 0 ? NULL : &u);
    printf("eku-set %s ret=%d last=0x%lx\n", what, ok, GetLastError());
    eku_property(" prop", ctx);
}

static void eku_add(const char *what, PCCERT_CONTEXT ctx, LPCSTR oid, int add)
{
    BOOL ok;
    SetLastError(0xdead);
    ok = add ? CertAddEnhancedKeyUsageIdentifier(ctx, oid) : CertRemoveEnhancedKeyUsageIdentifier(ctx, oid);
    printf("eku-%s %s %s ret=%d last=0x%lx\n", add ? "add" : "remove", what, oid, ok, GetLastError());
    eku_property(" prop", ctx);
}

static void valid_usages(const char *what, DWORD n, PCCERT_CONTEXT *certs)
{
    int count = 0x55, i;
    DWORD size = 0x5555, room;
    BOOL ok;
    LPSTR *buf;
    SetLastError(0xdead);
    ok = CertGetValidUsages(n, certs, &count, NULL, &size);
    printf("valid %s query ret=%d count=%d size=%lu last=0x%lx\n", what, ok, count, size, GetLastError());
    if (!ok || size > 0x10000)
        return;
    buf = (LPSTR *)malloc(size + 64);
    memset(buf, 0xcc, size + 64);
    room = size + 64;
    count = 0x55;
    SetLastError(0xdead);
    ok = CertGetValidUsages(n, certs, &count, buf, &room);
    printf("valid %s big ret=%d count=%d size=%lu last=0x%lx", what, ok, count, room, GetLastError());
    if (ok)
        for (i = 0; i < count; i++)
            printf(" %ld:%s", (long)((BYTE *)buf[i] - (BYTE *)buf), buf[i]);
    printf("\n");
    if (size > 0) {
        room = size - 1;
        count = 0x55;
        SetLastError(0xdead);
        ok = CertGetValidUsages(n, certs, &count, buf, &room);
        printf("valid %s short ret=%d count=%d size=%lu last=0x%lx\n", what, ok, count, room, GetLastError());
    }
    free(buf);
}

static LPSTR oid_server = szOID_PKIX_KP_SERVER_AUTH, oid_client = szOID_PKIX_KP_CLIENT_AUTH, oid_email = szOID_PKIX_KP_EMAIL_PROTECTION;

static void eku_cases(const char *name)
{
    PCCERT_CONTEXT ctx = load(name);
    LPSTR both[2], one[1];
    char what[64];
    both[0] = oid_client;
    both[1] = oid_server;
    sprintf(what, "%s-plain", name);
    eku_all(what, ctx);
    eku_property(" prop", ctx);
    eku_set(name, ctx, 2, both);
    sprintf(what, "%s-prop-client-server", name);
    eku_all(what, ctx);
    one[0] = oid_email;
    eku_set(name, ctx, 1, one);
    sprintf(what, "%s-prop-email", name);
    eku_all(what, ctx);
    eku_set(name, ctx, 0, NULL);
    sprintf(what, "%s-prop-empty", name);
    eku_all(what, ctx);
    eku_set(name, ctx, -1, NULL);
    sprintf(what, "%s-prop-removed", name);
    eku_show(what, ctx, 0);
    eku_add(name, ctx, oid_server, 1);
    eku_add(name, ctx, oid_server, 1);
    eku_add(name, ctx, oid_client, 1);
    sprintf(what, "%s-added", name);
    eku_show(what, ctx, 0);
    eku_add(name, ctx, oid_server, 0);
    eku_add(name, ctx, oid_server, 0);
    eku_add(name, ctx, oid_client, 0);
    sprintf(what, "%s-all-removed", name);
    eku_show(what, ctx, 0);
    eku_show(what, ctx, CERT_FIND_PROP_ONLY_ENHKEY_USAGE_FLAG);
    eku_set(name, ctx, -1, NULL);
    CertFreeCertificateContext(ctx);
}

static void eku_misc(void)
{
    PCCERT_CONTEXT server = load("server"), client = load("client"), noeku = load("noeku"), root = load("root");
    PCCERT_CONTEXT two[2];
    CRYPT_DATA_BLOB blob;
    BYTE junk[3] = {1, 2, 3};
    LPSTR one[1];
    eku_show("server-flags6", server, 6);
    eku_show("server-flags1", server, 1);
    eku_show("server-flags16", server, 0x10);
    blob.cbData = sizeof junk;
    blob.pbData = junk;
    printf("eku-junk set ret=%d\n", CertSetCertificateContextProperty(noeku, CERT_ENHKEY_USAGE_PROP_ID, 0, &blob));
    eku_all("noeku-junk", noeku);
    CertSetCertificateContextProperty(noeku, CERT_ENHKEY_USAGE_PROP_ID, 0, NULL);
    valid_usages("none", 0, NULL);
    valid_usages("server", 1, &server);
    valid_usages("noeku", 1, &noeku);
    valid_usages("root", 1, &root);
    two[0] = server;
    two[1] = client;
    valid_usages("server-client", 2, two);
    two[1] = noeku;
    valid_usages("server-noeku", 2, two);
    two[0] = noeku;
    two[1] = root;
    valid_usages("noeku-root", 2, two);
    one[0] = oid_email;
    eku_set("noeku", noeku, 1, one);
    valid_usages("noeku-prop-email", 1, &noeku);
    two[0] = server;
    two[1] = noeku;
    valid_usages("server-noeku-prop-email", 2, two);
    eku_set("noeku", noeku, 0, NULL);
    valid_usages("noeku-prop-empty", 1, &noeku);
    eku_set("noeku", noeku, -1, NULL);
    CertFreeCertificateContext(server);
    CertFreeCertificateContext(client);
    CertFreeCertificateContext(noeku);
    CertFreeCertificateContext(root);
}

/* The stores a browser's scan opens: each location and name, read-only and
 * existing only, through the registry provider and the system one. */
static void scan_stores(void)
{
    static const struct {
        const char *name;
        DWORD flag;
    } locations[] = {
        {"user", CERT_SYSTEM_STORE_CURRENT_USER},
        {"machine", CERT_SYSTEM_STORE_LOCAL_MACHINE},
        {"user-gp", CERT_SYSTEM_STORE_CURRENT_USER_GROUP_POLICY},
        {"machine-gp", CERT_SYSTEM_STORE_LOCAL_MACHINE_GROUP_POLICY},
        {"machine-ent", CERT_SYSTEM_STORE_LOCAL_MACHINE_ENTERPRISE},
        {"service", CERT_SYSTEM_STORE_CURRENT_SERVICE},
        {"users", CERT_SYSTEM_STORE_USERS},
    };
    static const wchar_t *names[] = {L"ROOT", L"CA", L"TrustedPeople", L"Disallowed", L"AuthRoot", L"Nonexistent1685"};
    size_t l, n;
    int p;
    for (p = 0; p < 2; p++)
        for (l = 0; l < sizeof locations / sizeof locations[0]; l++)
            for (n = 0; n < sizeof names / sizeof names[0]; n++) {
                HCERTSTORE store;
                SetLastError(0xdead);
                store = CertOpenStore(p ? CERT_STORE_PROV_SYSTEM_W : CERT_STORE_PROV_SYSTEM_REGISTRY_W, 0, 0,
                                      locations[l].flag | CERT_STORE_OPEN_EXISTING_FLAG | CERT_STORE_READONLY_FLAG, names[n]);
                printf("store prov=%s loc=%s name=%ls ret=%d last=0x%lx count=%d\n", p ? "system" : "registry", locations[l].name,
                       names[n], store != NULL, store ? 0 : GetLastError(), count(store));
                if (store)
                    CertCloseStore(store, 0);
            }
}

#define KINDS 64
static char kinds[KINDS][512];
static int kind_count[KINDS];

static void tally(const char *text)
{
    int i;
    for (i = 0; i < KINDS && kinds[i][0]; i++)
        if (!strcmp(kinds[i], text)) {
            kind_count[i]++;
            return;
        }
    if (i < KINDS) {
        strncpy(kinds[i], text, sizeof kinds[i] - 1);
        kind_count[i] = 1;
    }
}

static void tally_print(const char *what)
{
    int i;
    for (i = 0; i < KINDS && kinds[i][0]; i++)
        printf("%s n=%d %s\n", what, kind_count[i], kinds[i]);
    memset(kinds, 0, sizeof kinds);
    memset(kind_count, 0, sizeof kind_count);
}

static void usage_text(char *out, size_t room, PCERT_ENHKEY_USAGE u)
{
    DWORD i;
    sprintf(out, "%lu", u->cUsageIdentifier);
    for (i = 0; i < u->cUsageIdentifier && strlen(out) + strlen(u->rgpszUsageIdentifier[i]) + 2 < room; i++) {
        strcat(out, ":");
        strcat(out, u->rgpszUsageIdentifier[i]);
    }
}

/* Every root of a store: its usages with each flag, and its own chain for
 * server auth as a browser asks it, tallied. */
static void scan_roots(const char *what, HCERTSTORE store)
{
    static const DWORD flags[3] = {0, CERT_FIND_EXT_ONLY_ENHKEY_USAGE_FLAG, CERT_FIND_PROP_ONLY_ENHKEY_USAGE_FLAG};
    PCCERT_CONTEXT c = NULL;
    int f, total = 0, found = 0;
    ULONGLONG start;
    char line[512], text[400];
    if (!store) {
        printf("scan %s none\n", what);
        return;
    }
    while ((c = CertFindCertificateInStore(store, X509_ASN_ENCODING, 0, CERT_FIND_ANY, NULL, c)) != NULL)
        found++;
    printf("scan %s find-any=%d enum=%d\n", what, found, count(store));
    for (f = 0; f < 3; f++) {
        start = GetTickCount64();
        while ((c = CertEnumCertificatesInStore(store, c)) != NULL) {
            BYTE buf[2048];
            DWORD size = sizeof buf;
            BOOL ok;
            SetLastError(0xdead);
            ok = CertGetEnhancedKeyUsage(c, flags[f], (PCERT_ENHKEY_USAGE)buf, &size);
            if (ok)
                usage_text(text, sizeof text, (PCERT_ENHKEY_USAGE)buf);
            else
                strcpy(text, "-");
            sprintf(line, "ret=%d last=0x%lx usages=%s", ok, GetLastError(), text);
            tally(line);
            total++;
        }
        printf("scan %s eku flags=0x%lx roots=%d ms=%llu\n", what, flags[f], total, GetTickCount64() - start);
        total = 0;
        sprintf(line, "scan %s eku flags=0x%lx", what, flags[f]);
        tally_print(line);
    }
    start = GetTickCount64();
    while ((c = CertEnumCertificatesInStore(store, c)) != NULL) {
        CERT_CHAIN_PARA para;
        PCCERT_CHAIN_CONTEXT chain = NULL;
        BOOL ok;
        memset(&para, 0, sizeof para);
        para.cbSize = sizeof para;
        para.RequestedUsage.dwType = USAGE_MATCH_TYPE_AND;
        para.RequestedUsage.Usage.cUsageIdentifier = 1;
        para.RequestedUsage.Usage.rgpszUsageIdentifier = &oid_server;
        SetLastError(0xdead);
        ok = CertGetCertificateChain(NULL, c, NULL, NULL, &para, CERT_CHAIN_CACHE_ONLY_URL_RETRIEVAL | CERT_CHAIN_REVOCATION_CHECK_CACHE_ONLY,
                                     NULL, &chain);
        if (ok && chain) {
            PCERT_SIMPLE_CHAIN simple = chain->rgpChain[0];
            PCERT_CHAIN_ELEMENT e = simple->rgpElement[0];
            CERT_CHAIN_POLICY_PARA policy_para = {sizeof policy_para};
            CERT_CHAIN_POLICY_STATUS status = {sizeof status};
            if (e->pApplicationUsage)
                usage_text(text, sizeof text, e->pApplicationUsage);
            else
                strcpy(text, "null");
            CertVerifyCertificateChainPolicy(CERT_CHAIN_POLICY_SSL, chain, &policy_para, &status);
            sprintf(line, "err=0x%lx info=0x%lx chains=%lu elements=%lu einfo=0x%lx app=%s ssl=0x%lx", chain->TrustStatus.dwErrorStatus,
                    chain->TrustStatus.dwInfoStatus, chain->cChain, simple->cElement, e->TrustStatus.dwInfoStatus, text, status.dwError);
            CertFreeCertificateChain(chain);
        } else {
            sprintf(line, "ret=%d last=0x%lx", ok, GetLastError());
        }
        tally(line);
        total++;
    }
    printf("scan %s chain roots=%d ms=%llu\n", what, total, GetTickCount64() - start);
    sprintf(line, "scan %s chain", what);
    tally_print(line);
    c = CertFindCertificateInStore(store, X509_ASN_ENCODING, 0, CERT_FIND_SUBJECT_STR_W, L"ISRG Root X1", NULL);
    if (c) {
        sprintf(line, "%s-isrg", what);
        eku_all(line, c);
        eku_property(" prop", c);
        CertFreeCertificateContext(c);
    } else {
        printf("scan %s no-isrg\n", what);
    }
}

/* A chain built by an engine of its own (nothing cached), shown. */
static void prop_chain(const char *name, PCCERT_CONTEXT leaf, HCERTSTORE extra, int usage_kind)
{
    CERT_CHAIN_ENGINE_CONFIG config;
    HCERTCHAINENGINE engine = NULL;
    CERT_CHAIN_PARA para;
    LPSTR oids[2];
    DWORD n = 0;
    PCCERT_CHAIN_CONTEXT chain = NULL;
    FILETIME ft = at_time();
    BOOL ok;
    memset(&config, 0, sizeof config);
    config.cbSize = sizeof config;
    CertCreateCertificateChainEngine(&config, &engine);
    memset(&para, 0, sizeof para);
    para.cbSize = sizeof para;
    if (usage_kind & USAGE_SERVER)
        oids[n++] = oid_server;
    if (usage_kind & USAGE_CLIENT)
        oids[n++] = oid_client;
    para.RequestedUsage.dwType = (usage_kind & USAGE_OR) ? USAGE_MATCH_TYPE_OR : USAGE_MATCH_TYPE_AND;
    para.RequestedUsage.Usage.cUsageIdentifier = n;
    para.RequestedUsage.Usage.rgpszUsageIdentifier = n ? oids : NULL;
    SetLastError(0xdead);
    ok = CertGetCertificateChain(engine, leaf, &ft, extra, &para, 0, NULL, &chain);
    printf("prop-case %s usage=%d ret=%d last=0x%lx\n", name, usage_kind, ok, GetLastError());
    if (ok && chain) {
        show_chain(chain);
        policy("base", chain, CERT_CHAIN_POLICY_BASE, 0, NULL);
        ssl(chain, L"server.otw.test", AUTHTYPE_SERVER, 0, 0);
        CertFreeCertificateChain(chain);
    }
    if (engine)
        CertFreeCertificateChainEngine(engine);
}

static void prop_chains(void)
{
    HCERTSTORE store = machine_root(), extra;
    PCCERT_CONTEXT root = load("root"), added = NULL, server = load("server"), noeku = load("noeku"), ca = load("ca"), ca_in = NULL;
    LPSTR both[2], one[1];
    BOOL ok = store && CertAddCertificateContextToStore(store, root, CERT_STORE_ADD_REPLACE_EXISTING, &added);
    printf("prop-root add ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    extra = CertOpenStore(CERT_STORE_PROV_MEMORY, 0, 0, 0, NULL);
    CertAddCertificateContextToStore(extra, ca, CERT_STORE_ADD_ALWAYS, &ca_in);
    if (ok && added) {
        prop_chain("none-server", server, extra, USAGE_SERVER);
        one[0] = oid_client;
        eku_set("root", added, 1, one);
        prop_chain("root-client-server", server, extra, USAGE_SERVER);
        prop_chain("root-client-noeku", noeku, extra, USAGE_SERVER);
        prop_chain("root-client-noeku-nousage", noeku, extra, 0);
        prop_chain("root-client-noeku-client", noeku, extra, USAGE_CLIENT);
        both[0] = oid_client;
        both[1] = oid_server;
        eku_set("root", added, 2, both);
        prop_chain("root-both-server", server, extra, USAGE_SERVER);
        prop_chain("root-both-noeku", noeku, extra, USAGE_SERVER);
        prop_chain("root-both-noeku-nousage", noeku, extra, 0);
        prop_chain("root-both-noeku-and", noeku, extra, USAGE_SERVER | USAGE_CLIENT);
        prop_chain("root-both-root", root, NULL, USAGE_SERVER);
        eku_set("root", added, 0, NULL);
        prop_chain("root-empty-server", server, extra, USAGE_SERVER);
        prop_chain("root-empty-noeku-nousage", noeku, extra, 0);
        one[0] = oid_email;
        eku_set("root", added, 1, one);
        prop_chain("root-email-noeku-nousage", noeku, extra, 0);
        prop_chain("root-email-server-nousage", server, extra, 0);
        eku_set("root", added, -1, NULL);
        prop_chain("root-removed-server", server, extra, USAGE_SERVER);
        one[0] = oid_client;
        eku_set("leaf", server, 1, one);
        prop_chain("leaf-client-server", server, extra, USAGE_SERVER);
        eku_set("leaf", server, -1, NULL);
        eku_set("noeku", noeku, 1, one);
        prop_chain("leaf-client-noeku", noeku, extra, USAGE_SERVER);
        eku_set("noeku", noeku, -1, NULL);
        if (ca_in) {
            eku_set("ca", ca_in, 1, one);
            prop_chain("ca-client-server", server, extra, USAGE_SERVER);
            prop_chain("ca-client-noeku-nousage", noeku, extra, 0);
            eku_set("ca", ca_in, -1, NULL);
        }
        printf("prop-root delete ret=%d\n", CertDeleteCertificateFromStore(added));
    }
    if (ca_in)
        CertFreeCertificateContext(ca_in);
    CertCloseStore(extra, 0);
    if (store)
        CertCloseStore(store, 0);
    CertFreeCertificateContext(root);
    CertFreeCertificateContext(server);
    CertFreeCertificateContext(noeku);
    CertFreeCertificateContext(ca);
}

static void r1685(void)
{
    HCERTSTORE store;
    printf("r1685 ptr=%u enhkeyusage=%u\n", (unsigned)sizeof(void *), (unsigned)sizeof(CERT_ENHKEY_USAGE));
    eku_cases("server");
    eku_cases("noeku");
    eku_cases("root");
    eku_misc();
    scan_stores();
    store = CertOpenStore(CERT_STORE_PROV_SYSTEM_REGISTRY_W, 0, 0,
                          CERT_SYSTEM_STORE_LOCAL_MACHINE | CERT_STORE_OPEN_EXISTING_FLAG | CERT_STORE_READONLY_FLAG, L"ROOT");
    scan_roots("machine-registry", store);
    if (store)
        CertCloseStore(store, 0);
    store = CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, CERT_SYSTEM_STORE_CURRENT_USER | CERT_STORE_READONLY_FLAG, L"ROOT");
    scan_roots("user-system", store);
    if (store)
        CertCloseStore(store, 0);
    prop_chains();
}

/* Round r1718, at the end of the file. */
static void r1718(const char *pe);
static void r1718_child(void);
/* Round r1746, at the end of the file. */
static void r1746(void);
/* Round r1686, at the end of the file. */
static void r1686(void);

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
    if (argc > 3 && !strcmp(argv[3], "r1685")) {
        r1685();
        printf("done\n");
        return 0;
    }
    if (argc > 3 && !strcmp(argv[3], "r1718")) {
        r1718(argv[2]);
        printf("done\n");
        ExitProcess(0);
    }
    if (argc > 3 && !strcmp(argv[3], "r1718child")) {
        r1718_child();
        return 0;
    }
    if (argc > 3 && !strcmp(argv[3], "r1746")) {
        r1746();
        printf("done\n");
        ExitProcess(0);
    }
    if (argc > 3 && !strcmp(argv[3], "r1686")) {
        r1686();
        printf("done\n");
        ExitProcess(0);
    }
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

/* Round r1718 (#1718, #1628), run alone (`chain1610.exe CERTFOLDER SIGNEDPE
 * r1718`): a root a program adds to a ROOT system store (LocalMachine's,
 * then CurrentUser's, whose confirmation dialog a watcher answers), which
 * store handles and a child process see it, the registry key it is kept
 * in, its removal, the Disallowed store, a store a program makes by name;
 * then CertFindChainInStore, CertGetSubjectCertificateFromStore,
 * CertFreeCRLContext/CTLContext, CryptMsgOpenToDecode and CryptMsgUpdate,
 * and the chain policies besides BASE and SSL. */
#pragma comment(lib, "advapi32.lib")
#pragma comment(lib, "user32.lib")

#define CERTS_KEY L"SOFTWARE\\Microsoft\\SystemCertificates\\"

static void sha1_text(PCCERT_CONTEXT c, wchar_t *out)
{
    BYTE h[20];
    DWORD n = sizeof h, i;
    out[0] = 0;
    if (!CertGetCertificateContextProperty(c, CERT_SHA1_HASH_PROP_ID, h, &n))
        return;
    for (i = 0; i < n; i++)
        swprintf(out + 2 * i, 3, L"%02X", h[i]);
}

/* A registry key's values (whole) and subkeys. */
static void reg_show(const char *what, HKEY hive, const wchar_t *path)
{
    HKEY key;
    DWORD i, subkeys = 0, values = 0;
    LONG r = RegOpenKeyExW(hive, path, 0, KEY_READ, &key);
    printf("reg %s open=%ld", what, r);
    if (r != ERROR_SUCCESS) {
        printf("\n");
        return;
    }
    RegQueryInfoKeyW(key, NULL, NULL, NULL, &subkeys, NULL, NULL, &values, NULL, NULL, NULL, NULL);
    printf(" subkeys=%lu values=%lu\n", subkeys, values);
    for (i = 0; i < values; i++) {
        wchar_t name[256];
        DWORD nn = 256, type = 0, size = 0;
        BYTE *data;
        if (RegEnumValueW(key, i, name, &nn, NULL, &type, NULL, &size) != ERROR_SUCCESS)
            break;
        data = (BYTE *)malloc(size ? size : 1);
        nn = 256;
        RegEnumValueW(key, i, name, &nn, NULL, &type, data, &size);
        printf(" value %ls type=%lu", name, type);
        hex("", data, size);
        free(data);
    }
    for (i = 0; i < subkeys && i < 16; i++) {
        wchar_t name[256];
        DWORD nn = 256;
        if (RegEnumKeyExW(key, i, name, &nn, NULL, NULL, NULL, NULL) != ERROR_SUCCESS)
            break;
        printf(" subkey %ls\n", name);
    }
    RegCloseKey(key);
}

/* The key a certificate of the store NAME is kept in. */
static void cert_key(wchar_t *out, const wchar_t *store, PCCERT_CONTEXT c)
{
    wchar_t sha1[48];
    sha1_text(c, sha1);
    swprintf(out, 512, CERTS_KEY L"%ls\\Certificates\\%ls", store, sha1);
}

static HCERTSTORE system_store(DWORD location, const wchar_t *name, DWORD flags)
{
    HCERTSTORE s;
    SetLastError(0xdead);
    s = CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, location | flags, name);
    printf("open %ls loc=0x%lx flags=0x%lx ret=%d last=0x%lx\n", name, location, flags, s != NULL, s ? 0 : GetLastError());
    return s;
}

/* A chain of LEAF with the certificates EXTRA (names, commas), now and at
 * the probe's time, for server authentication: its status, BASE and SSL. */
static void r_chain(const char *what, const char *leaf, const char *extra)
{
    PCCERT_CONTEXT ctx = load(leaf);
    HCERTSTORE store = CertOpenStore(CERT_STORE_PROV_MEMORY, 0, 0, 0, NULL);
    CERT_CHAIN_PARA para;
    LPSTR oids[1];
    PCCERT_CHAIN_CONTEXT chain = NULL;
    FILETIME ft = at_time();
    BOOL ok;
    char copy[128], *part;
    strcpy(copy, extra);
    for (part = strtok(copy, ","); part; part = strtok(NULL, ",")) {
        PCCERT_CONTEXT c = load(part);
        CertAddCertificateContextToStore(store, c, CERT_STORE_ADD_ALWAYS, NULL);
        CertFreeCertificateContext(c);
    }
    memset(&para, 0, sizeof para);
    para.cbSize = sizeof para;
    oids[0] = szOID_PKIX_KP_SERVER_AUTH;
    para.RequestedUsage.dwType = USAGE_MATCH_TYPE_AND;
    para.RequestedUsage.Usage.cUsageIdentifier = 1;
    para.RequestedUsage.Usage.rgpszUsageIdentifier = oids;
    SetLastError(0xdead);
    ok = CertGetCertificateChain(NULL, ctx, &ft, store, &para, 0, NULL, &chain);
    printf("r-chain %s leaf=%s extra=%s ret=%d", what, leaf, extra, ok);
    if (ok && chain) {
        PCERT_SIMPLE_CHAIN simple = chain->rgpChain[0];
        DWORD i;
        printf(" err=0x%lx info=0x%lx elements=%lu", chain->TrustStatus.dwErrorStatus, chain->TrustStatus.dwInfoStatus, simple->cElement);
        for (i = 0; i < simple->cElement; i++) {
            char name[128] = "";
            CertGetNameStringA(simple->rgpElement[i]->pCertContext, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, NULL, name, sizeof name);
            printf(" [%s err=0x%lx info=0x%lx]", name, simple->rgpElement[i]->TrustStatus.dwErrorStatus,
                   simple->rgpElement[i]->TrustStatus.dwInfoStatus);
        }
        printf("\n");
        policy("base", chain, CERT_CHAIN_POLICY_BASE, 0, NULL);
        ssl(chain, L"server.otw.test", AUTHTYPE_SERVER, 0, 0);
        CertFreeCertificateChain(chain);
    } else {
        printf(" last=0x%lx\n", GetLastError());
    }
    CertFreeCertificateContext(ctx);
    CertCloseStore(store, 0);
}

static void r1718_child(void)
{
    PCCERT_CONTEXT root = load("root");
    HCERTSTORE lm = CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, CERT_SYSTEM_STORE_LOCAL_MACHINE, L"Root");
    HCERTSTORE cu = CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, CERT_SYSTEM_STORE_CURRENT_USER, L"Root");
    HCERTSTORE named = CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, CERT_SYSTEM_STORE_LOCAL_MACHINE | CERT_STORE_OPEN_EXISTING_FLAG, L"OTW1718");
    printf("child sees lm=%d cu=%d named=%d named-count=%d\n", lm ? in_store(lm, root) : -1, cu ? in_store(cu, root) : -1, named != NULL,
           count(named));
    r_chain("child", "server", "ca");
    if (lm)
        CertCloseStore(lm, 0);
    if (cu)
        CertCloseStore(cu, 0);
    if (named)
        CertCloseStore(named, 0);
    CertFreeCertificateContext(root);
}

static void run_child(const char *pe)
{
    char cmd[3 * MAX_PATH], self[MAX_PATH];
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    DWORD code = 0;
    GetModuleFileNameA(NULL, self, MAX_PATH);
    sprintf(cmd, "\"%s\" \"%s\" \"%s\" r1718child", self, folder, pe);
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    if (!CreateProcessA(NULL, cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        printf("child create last=0x%lx\n", GetLastError());
        return;
    }
    WaitForSingleObject(pi.hProcess, 60000);
    GetExitCodeProcess(pi.hProcess, &code);
    printf("child exit=%lu\n", code);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
}

/* The test root in LocalMachine\Root: who sees it, where it is kept, its
 * removal, a copy written to the registry by hand. */
static void machine_root_cases(const char *pe)
{
    PCCERT_CONTEXT root = load("root"), added = NULL, found;
    HCERTSTORE before, lm, again, user, user_reg, machine_reg;
    wchar_t key[512];
    BYTE *blob = NULL;
    DWORD blob_size = 0, type = 0;
    HKEY k;
    BOOL ok;
    r_chain("before", "server", "ca");
    before = system_store(CERT_SYSTEM_STORE_LOCAL_MACHINE, L"Root", 0);
    lm = system_store(CERT_SYSTEM_STORE_LOCAL_MACHINE, L"Root", 0);
    SetLastError(0xdead);
    ok = CertAddCertificateContextToStore(lm, root, CERT_STORE_ADD_NEW, &added);
    printf("lm add ret=%d last=0x%lx store-same=%d\n", ok, ok ? 0 : GetLastError(), added && added->hCertStore == lm);
    if (!ok)
        return;
    r_chain("added", "server", "ca");
    r_chain("added-root-given", "server", "ca,root");
    printf("lm sees before-handle=%d\n", in_store(before, root));
    again = system_store(CERT_SYSTEM_STORE_LOCAL_MACHINE, L"Root", 0);
    user = system_store(CERT_SYSTEM_STORE_CURRENT_USER, L"Root", 0);
    SetLastError(0xdead);
    user_reg = CertOpenStore(CERT_STORE_PROV_SYSTEM_REGISTRY_W, 0, 0, CERT_SYSTEM_STORE_CURRENT_USER | CERT_STORE_READONLY_FLAG, L"Root");
    machine_reg = CertOpenStore(CERT_STORE_PROV_SYSTEM_REGISTRY_W, 0, 0, CERT_SYSTEM_STORE_LOCAL_MACHINE | CERT_STORE_READONLY_FLAG, L"Root");
    printf("lm sees again=%d user-system=%d user-registry=%d machine-registry=%d\n", in_store(again, root), in_store(user, root),
           user_reg ? in_store(user_reg, root) : -1, machine_reg ? in_store(machine_reg, root) : -1);
    cert_key(key, L"ROOT", root);
    reg_show("lm-root-cert", HKEY_LOCAL_MACHINE, key);
    {
        WCHAR friendly[] = L"OTW 1718";
        CRYPT_DATA_BLOB b = {sizeof friendly, (BYTE *)friendly};
        ok = CertSetCertificateContextProperty(added, CERT_FRIENDLY_NAME_PROP_ID, 0, &b);
        printf("lm friendly ret=%d\n", ok);
        reg_show("lm-root-cert-friendly", HKEY_LOCAL_MACHINE, key);
        CertSetCertificateContextProperty(added, CERT_FRIENDLY_NAME_PROP_ID, 0, NULL);
    }
    CertCloseStore(lm, 0);
    r_chain("lm-closed", "server", "ca");
    run_child(pe);
    /* Kept by hand: the Blob, the certificate deleted, the Blob put back. */
    if (RegOpenKeyExW(HKEY_LOCAL_MACHINE, key, 0, KEY_READ, &k) == ERROR_SUCCESS) {
        RegQueryValueExW(k, L"Blob", NULL, &type, NULL, &blob_size);
        blob = (BYTE *)malloc(blob_size ? blob_size : 1);
        RegQueryValueExW(k, L"Blob", NULL, &type, blob, &blob_size);
        RegCloseKey(k);
    }
    found = CertFindCertificateInStore(again, X509_ASN_ENCODING, 0, CERT_FIND_EXISTING, root, NULL);
    SetLastError(0xdead);
    ok = found ? CertDeleteCertificateFromStore(found) : 0;
    printf("lm delete found=%d ret=%d last=0x%lx\n", found != NULL, ok, GetLastError());
    reg_show("lm-root-cert-deleted", HKEY_LOCAL_MACHINE, key);
    printf("lm sees after-delete again=%d user-system=%d\n", in_store(again, root), in_store(user, root));
    r_chain("deleted", "server", "ca");
    if (blob) {
        LONG r = RegCreateKeyExW(HKEY_LOCAL_MACHINE, key, 0, NULL, 0, KEY_WRITE, NULL, &k, NULL);
        if (r == ERROR_SUCCESS) {
            r = RegSetValueExW(k, L"Blob", 0, REG_BINARY, blob, blob_size);
            RegCloseKey(k);
        }
        printf("lm registry-written ret=%ld\n", r);
        r_chain("registry-written", "server", "ca");
        {
            HCERTSTORE fresh = system_store(CERT_SYSTEM_STORE_LOCAL_MACHINE, L"Root", 0);
            printf("lm sees registry-written fresh=%d again=%d\n", fresh ? in_store(fresh, root) : -1, in_store(again, root));
            if (fresh)
                CertCloseStore(fresh, 0);
        }
        printf("lm registry-deleted ret=%ld\n", RegDeleteKeyW(HKEY_LOCAL_MACHINE, key));
        r_chain("registry-deleted", "server", "ca");
        free(blob);
    }
    /* CertAddEncodedCertificateToStore, then deleted. */
    SetLastError(0xdead);
    added = NULL;
    ok = CertAddEncodedCertificateToStore(again, X509_ASN_ENCODING, root->pbCertEncoded, root->cbCertEncoded, CERT_STORE_ADD_REPLACE_EXISTING, &added);
    printf("lm add-encoded ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    r_chain("added-encoded", "server", "ca");
    if (added)
        printf("lm delete-encoded ret=%d\n", CertDeleteCertificateFromStore(added));
    r_chain("deleted-encoded", "server", "ca");
    CertCloseStore(before, 0);
    CertCloseStore(again, 0);
    CertCloseStore(user, 0);
    if (user_reg)
        CertCloseStore(user_reg, 0);
    if (machine_reg)
        CertCloseStore(machine_reg, 0);
    CertFreeCertificateContext(root);
}

/* A certificate in LocalMachine\Disallowed, the root trusted. */
static void disallowed_cases(void)
{
    PCCERT_CONTEXT root = load("root"), ca = load("ca"), server = load("server"), in_root = NULL, in_bad = NULL;
    HCERTSTORE lm = system_store(CERT_SYSTEM_STORE_LOCAL_MACHINE, L"Root", 0);
    HCERTSTORE bad = system_store(CERT_SYSTEM_STORE_LOCAL_MACHINE, L"Disallowed", 0);
    HCERTSTORE user_bad = system_store(CERT_SYSTEM_STORE_CURRENT_USER, L"Disallowed", 0);
    wchar_t key[512];
    PCCERT_CONTEXT each[3];
    const char *names[3] = {"ca", "root", "server"};
    int i;
    each[0] = ca;
    each[1] = root;
    each[2] = server;
    if (!lm || !bad)
        return;
    printf("disallowed add-root ret=%d\n", CertAddCertificateContextToStore(lm, root, CERT_STORE_ADD_REPLACE_EXISTING, &in_root));
    r_chain("disallowed-none", "server", "ca");
    for (i = 0; i < 3; i++) {
        char what[64];
        BOOL ok;
        SetLastError(0xdead);
        in_bad = NULL;
        ok = CertAddCertificateContextToStore(bad, each[i], CERT_STORE_ADD_REPLACE_EXISTING, &in_bad);
        printf("disallowed add %s ret=%d last=0x%lx\n", names[i], ok, ok ? 0 : GetLastError());
        if (i == 0) {
            cert_key(key, L"Disallowed", each[i]);
            reg_show("disallowed-cert", HKEY_LOCAL_MACHINE, key);
            printf("disallowed user-sees=%d\n", user_bad ? in_store(user_bad, each[i]) : -1);
        }
        sprintf(what, "disallowed-%s", names[i]);
        r_chain(what, "server", "ca");
        if (in_bad)
            printf("disallowed delete %s ret=%d\n", names[i], CertDeleteCertificateFromStore(in_bad));
    }
    r_chain("disallowed-removed", "server", "ca");
    if (in_root)
        printf("disallowed delete-root ret=%d\n", CertDeleteCertificateFromStore(in_root));
    CertCloseStore(lm, 0);
    CertCloseStore(bad, 0);
    if (user_bad)
        CertCloseStore(user_bad, 0);
    CertFreeCertificateContext(root);
    CertFreeCertificateContext(ca);
    CertFreeCertificateContext(server);
}

/* A store a program makes by name, in either location. */
static void named_store(DWORD location, const char *where, const char *pe)
{
    PCCERT_CONTEXT ca = load("ca");
    HCERTSTORE s = system_store(location, L"OTW1718", CERT_STORE_OPEN_EXISTING_FLAG), again;
    HKEY hive = location == CERT_SYSTEM_STORE_LOCAL_MACHINE ? HKEY_LOCAL_MACHINE : HKEY_CURRENT_USER;
    wchar_t key[512];
    if (s)
        CertCloseStore(s, 0);
    s = system_store(location, L"OTW1718", 0);
    if (!s)
        return;
    {
        int before = count(s);
        printf("named %s count=%d add=%d\n", where, before, CertAddCertificateContextToStore(s, ca, CERT_STORE_ADD_NEW, NULL));
    }
    CertCloseStore(s, 0);
    again = system_store(location, L"OTW1718", CERT_STORE_OPEN_EXISTING_FLAG);
    printf("named %s reopened count=%d\n", where, count(again));
    reg_show("named-store", hive, CERTS_KEY L"OTW1718");
    cert_key(key, L"OTW1718", ca);
    reg_show("named-cert", hive, key);
    if (location == CERT_SYSTEM_STORE_LOCAL_MACHINE)
        run_child(pe);
    if (again)
        CertCloseStore(again, 0);
    SetLastError(0xdead);
    s = CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, location | CERT_STORE_DELETE_FLAG, L"OTW1718");
    printf("named %s delete ret=%d last=0x%lx\n", where, s != NULL, GetLastError());
    s = system_store(location, L"OTW1718", CERT_STORE_OPEN_EXISTING_FLAG);
    if (s)
        CertCloseStore(s, 0);
    reg_show("named-store-deleted", hive, CERTS_KEY L"OTW1718");
    CertFreeCertificateContext(ca);
}

/* CurrentUser\Root: the add (and the delete) ask the user; a watcher
 * thread shows the dialog and answers Yes. */
static volatile LONG watching;

static BOOL CALLBACK dialog_child(HWND w, LPARAM l)
{
    char text[160], cls[64];
    GetWindowTextA(w, text, sizeof text);
    GetClassNameA(w, cls, sizeof cls);
    printf(" dialog-child class=%s id=%d text-length=%d\n", cls, GetDlgCtrlID(w), (int)strlen(text));
    if (GetDlgCtrlID(w) == IDYES)
        *(HWND *)l = w;
    return TRUE;
}

static BOOL CALLBACK find_dialog(HWND w, LPARAM l)
{
    char cls[64];
    GetClassNameA(w, cls, sizeof cls);
    if (IsWindowVisible(w) && !strcmp(cls, "#32770")) {
        *(HWND *)l = w;
        return FALSE;
    }
    return TRUE;
}

static DWORD WINAPI watcher(void *arg)
{
    int i;
    (void)arg;
    for (i = 0; i < 150 && watching; i++) {
        HWND dialog = NULL, yes = NULL;
        EnumWindows(find_dialog, (LPARAM)&dialog);
        if (dialog) {
            DWORD pid = 0;
            GetWindowThreadProcessId(dialog, &pid);
            printf(" dialog seen ours=%d after=%dms\n", pid == GetCurrentProcessId(), i * 200);
            EnumChildWindows(dialog, dialog_child, (LPARAM)&yes);
            if (yes)
                PostMessageA(yes, BM_CLICK, 0, 0);
            else
                PostMessageA(dialog, WM_COMMAND, MAKEWPARAM(IDYES, BN_CLICKED), 0);
            printf(" dialog answered yes button=%d\n", yes != NULL);
            Sleep(1000);
        }
        Sleep(200);
    }
    return 0;
}

static HCERTSTORE user_root;
static PCCERT_CONTEXT user_cert, user_added;
static BOOL user_ok;
static DWORD user_last;

static DWORD WINAPI user_add(void *arg)
{
    SetLastError(0xdead);
    if (arg)
        user_ok = CertDeleteCertificateFromStore(user_added);
    else
        user_ok = CertAddCertificateContextToStore(user_root, user_cert, CERT_STORE_ADD_REPLACE_EXISTING, (PCCERT_CONTEXT *)&user_added);
    user_last = user_ok ? 0 : GetLastError();
    return 0;
}

/* The add or the delete on a thread, answered by the watcher; 0 when it
 * did not end in 30 s. */
static int user_call(const char *what, int remove)
{
    HANDLE w, t;
    DWORD waited;
    watching = 1;
    w = CreateThread(NULL, 0, watcher, NULL, 0, NULL);
    t = CreateThread(NULL, 0, user_add, remove ? (void *)1 : NULL, 0, NULL);
    waited = WaitForSingleObject(t, 30000);
    watching = 0;
    WaitForSingleObject(w, 5000);
    printf("user %s ended=%d ret=%d last=0x%lx\n", what, waited == WAIT_OBJECT_0, user_ok, user_last);
    return waited == WAIT_OBJECT_0;
}

static void user_root_cases(void)
{
    wchar_t key[512];
    HCERTSTORE machine;
    user_cert = load("root");
    user_root = system_store(CERT_SYSTEM_STORE_CURRENT_USER, L"Root", 0);
    if (!user_root || !user_call("add", 0))
        return;
    r_chain("user-added", "server", "ca");
    machine = system_store(CERT_SYSTEM_STORE_LOCAL_MACHINE, L"Root", 0);
    printf("user sees machine=%d\n", machine ? in_store(machine, user_cert) : -1);
    if (machine)
        CertCloseStore(machine, 0);
    cert_key(key, L"Root", user_cert);
    reg_show("user-root-cert", HKEY_CURRENT_USER, key);
    reg_show("user-protected-roots", HKEY_CURRENT_USER, CERTS_KEY L"Root\\ProtectedRoots");
    if (user_added && user_call("delete", 1))
        r_chain("user-deleted", "server", "ca");
}

/* CertFindChainInStore. */
static int find_callback_calls;

static BOOL WINAPI find_callback(PCCERT_CONTEXT cert, void *arg)
{
    char name[128] = "";
    CertGetNameStringA(cert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, NULL, name, sizeof name);
    find_callback_calls++;
    printf(" find-callback cn=%s arg=%d\n", name, arg ? *(int *)arg : -1);
    return arg ? *(int *)arg : FALSE;
}

static void find_chains(const char *what, HCERTSTORE store, DWORD flags, DWORD type, LPCSTR usage, DWORD key_spec, DWORD issuers,
                        CERT_NAME_BLOB *issuer, int callback, DWORD size)
{
    CERT_CHAIN_FIND_BY_ISSUER_PARA para;
    PCCERT_CHAIN_CONTEXT chain = NULL;
    DWORD chain_index = 0x55, element_index = 0x55;
    int n = 0;
    memset(&para, 0, sizeof para);
    para.cbSize = size ? size : sizeof para;
    para.pszUsageIdentifier = usage;
    para.dwKeySpec = key_spec;
    para.cIssuer = issuers;
    para.rgIssuer = issuer;
    para.pfnFindCallback = callback >= 0 ? find_callback : NULL;
    para.pvFindArg = callback >= 0 ? &callback : NULL;
    para.pdwIssuerChainIndex = &chain_index;
    para.pdwIssuerElementIndex = &element_index;
    find_callback_calls = 0;
    for (;;) {
        SetLastError(0xdead);
        chain = CertFindChainInStore(store, X509_ASN_ENCODING, flags, type, &para, chain);
        if (!chain)
            break;
        n++;
        {
            PCERT_SIMPLE_CHAIN simple = chain->rgpChain[0];
            char name[128] = "";
            CertGetNameStringA(simple->rgpElement[0]->pCertContext, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, NULL, name, sizeof name);
            printf("findchain %s #%d cn=%s err=0x%lx info=0x%lx elements=%lu end-in-store=%d indexes=%lu/%lu\n", what, n, name,
                   chain->TrustStatus.dwErrorStatus, chain->TrustStatus.dwInfoStatus, simple->cElement,
                   simple->rgpElement[0]->pCertContext->hCertStore == store, chain_index, element_index);
            if (n == 1 && !strcmp(what, "nokey"))
                show_chain(chain);
        }
        if (n >= 10) {
            CertFreeCertificateChain(chain);
            break;
        }
    }
    printf("findchain %s flags=0x%lx type=%lu found=%d callbacks=%d last=0x%lx\n", what, flags, type, n, find_callback_calls, GetLastError());
}

static void find_chain_cases(void)
{
    PCCERT_CONTEXT server = load("server"), ca = load("ca"), client = load("client"), root = load("root"), in_client = NULL;
    PCCERT_CONTEXT made = NULL;
    HCERTSTORE s = CertOpenStore(CERT_STORE_PROV_MEMORY, 0, 0, 0, NULL), lm;
    CERT_NAME_BLOB names[2];
    CRYPT_KEY_PROV_INFO info;
    CERT_CHAIN_FIND_BY_ISSUER_PARA para;
    BOOL ok;
    printf("findchain sizes para=%u\n", (unsigned)sizeof(CERT_CHAIN_FIND_BY_ISSUER_PARA));
    CertAddCertificateContextToStore(s, server, CERT_STORE_ADD_ALWAYS, NULL);
    CertAddCertificateContextToStore(s, ca, CERT_STORE_ADD_ALWAYS, NULL);
    CertAddCertificateContextToStore(s, client, CERT_STORE_ADD_ALWAYS, &in_client);
    find_chains("nokey-flags0", s, 0, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 0, NULL, -1, 0);
    find_chains("nokey", s, CERT_CHAIN_FIND_BY_ISSUER_NO_KEY_FLAG, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 0, NULL, -1, 0);
    find_chains("nokey-server", s, CERT_CHAIN_FIND_BY_ISSUER_NO_KEY_FLAG, CERT_CHAIN_FIND_BY_ISSUER, szOID_PKIX_KP_SERVER_AUTH, 0, 0, NULL, -1, 0);
    find_chains("nokey-client", s, CERT_CHAIN_FIND_BY_ISSUER_NO_KEY_FLAG, CERT_CHAIN_FIND_BY_ISSUER, szOID_PKIX_KP_CLIENT_AUTH, 0, 0, NULL, -1, 0);
    find_chains("nokey-email", s, CERT_CHAIN_FIND_BY_ISSUER_NO_KEY_FLAG, CERT_CHAIN_FIND_BY_ISSUER, szOID_PKIX_KP_EMAIL_PROTECTION, 0, 0, NULL, -1, 0);
    names[0] = root->pCertInfo->Subject;
    find_chains("nokey-issuer-root", s, CERT_CHAIN_FIND_BY_ISSUER_NO_KEY_FLAG, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 1, names, -1, 0);
    names[0] = ca->pCertInfo->Subject;
    find_chains("nokey-issuer-ca", s, CERT_CHAIN_FIND_BY_ISSUER_NO_KEY_FLAG, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 1, names, -1, 0);
    names[0] = server->pCertInfo->Subject;
    find_chains("nokey-issuer-server", s, CERT_CHAIN_FIND_BY_ISSUER_NO_KEY_FLAG, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 1, names, -1, 0);
    names[1] = root->pCertInfo->Subject;
    find_chains("nokey-issuer-server-root", s, CERT_CHAIN_FIND_BY_ISSUER_NO_KEY_FLAG, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 2, names, -1, 0);
    find_chains("nokey-callback-false", s, CERT_CHAIN_FIND_BY_ISSUER_NO_KEY_FLAG, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 0, NULL, 0, 0);
    find_chains("nokey-callback-true", s, CERT_CHAIN_FIND_BY_ISSUER_NO_KEY_FLAG, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 0, NULL, 1, 0);
    find_chains("nokey-callback-server", s, CERT_CHAIN_FIND_BY_ISSUER_NO_KEY_FLAG, CERT_CHAIN_FIND_BY_ISSUER, szOID_PKIX_KP_SERVER_AUTH, 0, 0, NULL,
                1, 0);
    names[0] = ca->pCertInfo->Subject;
    find_chains("nokey-callback-issuer-ca", s, CERT_CHAIN_FIND_BY_ISSUER_NO_KEY_FLAG, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 1, names, 1, 0);
    find_chains("nokey-type2", s, CERT_CHAIN_FIND_BY_ISSUER_NO_KEY_FLAG, 2, NULL, 0, 0, NULL, -1, 0);
    find_chains("nokey-type0", s, CERT_CHAIN_FIND_BY_ISSUER_NO_KEY_FLAG, 0, NULL, 0, 0, NULL, -1, 0);
    find_chains("nokey-size4", s, CERT_CHAIN_FIND_BY_ISSUER_NO_KEY_FLAG, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 0, NULL, -1, 4);
    find_chains("nokey-size-noindexes", s, CERT_CHAIN_FIND_BY_ISSUER_NO_KEY_FLAG, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 1, names + 1, -1,
                (DWORD)offsetof(CERT_CHAIN_FIND_BY_ISSUER_PARA, pdwIssuerChainIndex));
    {
        PCCERT_CHAIN_CONTEXT c;
        SetLastError(0xdead);
        c = CertFindChainInStore(s, X509_ASN_ENCODING, CERT_CHAIN_FIND_BY_ISSUER_NO_KEY_FLAG, CERT_CHAIN_FIND_BY_ISSUER, NULL, NULL);
        printf("findchain null-para ret=%d last=0x%lx\n", c != NULL, GetLastError());
        memset(&para, 0, sizeof para);
        para.cbSize = sizeof para;
        SetLastError(0xdead);
        c = CertFindChainInStore(s, 0, CERT_CHAIN_FIND_BY_ISSUER_NO_KEY_FLAG, CERT_CHAIN_FIND_BY_ISSUER, &para, NULL);
        printf("findchain encoding0 ret=%d last=0x%lx\n", c != NULL, GetLastError());
        if (c)
            CertFreeCertificateChain(c);
    }
    /* A key provider property naming no key. */
    memset(&info, 0, sizeof info);
    info.pwszContainerName = L"otw-1718-none";
    info.pwszProvName = MS_ENHANCED_PROV_W;
    info.dwProvType = PROV_RSA_FULL;
    info.dwKeySpec = AT_KEYEXCHANGE;
    ok = CertSetCertificateContextProperty(in_client, CERT_KEY_PROV_INFO_PROP_ID, 0, &info);
    printf("findchain prop ret=%d\n", ok);
    find_chains("prop", s, 0, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 0, NULL, -1, 0);
    find_chains("prop-compare", s, CERT_CHAIN_FIND_BY_ISSUER_COMPARE_KEY_FLAG, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 0, NULL, -1, 0);
    find_chains("prop-cache-only", s, CERT_CHAIN_FIND_BY_ISSUER_CACHE_ONLY_FLAG, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 0, NULL, -1, 0);
    find_chains("prop-cache-only-url", s, CERT_CHAIN_FIND_BY_ISSUER_CACHE_ONLY_URL_FLAG, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 0, NULL, -1, 0);
    find_chains("prop-local-machine", s, CERT_CHAIN_FIND_BY_ISSUER_LOCAL_MACHINE_FLAG, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 0, NULL, -1, 0);
    find_chains("prop-spec-exchange", s, 0, CERT_CHAIN_FIND_BY_ISSUER, NULL, AT_KEYEXCHANGE, 0, NULL, -1, 0);
    find_chains("prop-spec-signature", s, 0, CERT_CHAIN_FIND_BY_ISSUER, NULL, AT_SIGNATURE, 0, NULL, -1, 0);
    find_chains("prop-client", s, 0, CERT_CHAIN_FIND_BY_ISSUER, szOID_PKIX_KP_CLIENT_AUTH, 0, 0, NULL, -1, 0);
    find_chains("prop-server", s, 0, CERT_CHAIN_FIND_BY_ISSUER, szOID_PKIX_KP_SERVER_AUTH, 0, 0, NULL, -1, 0);
    names[0] = root->pCertInfo->Subject;
    find_chains("prop-issuer-root", s, 0, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 1, names, -1, 0);
    /* The root trusted. */
    lm = machine_root();
    {
        PCCERT_CONTEXT in_lm = NULL;
        if (lm && CertAddCertificateContextToStore(lm, root, CERT_STORE_ADD_REPLACE_EXISTING, &in_lm)) {
            find_chains("trusted-prop", s, 0, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 0, NULL, -1, 0);
            find_chains("trusted-nokey", s, CERT_CHAIN_FIND_BY_ISSUER_NO_KEY_FLAG, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 1, names, -1, 0);
            CertDeleteCertificateFromStore(in_lm);
        }
        if (lm)
            CertCloseStore(lm, 0);
    }
    /* A certificate with a key of its own. */
    {
        BYTE encoded[256];
        DWORD n = sizeof encoded;
        CERT_NAME_BLOB name;
        if (CertStrToNameA(X509_ASN_ENCODING, "CN=otw1718 key", CERT_X500_NAME_STR, NULL, encoded, &n, NULL)) {
            name.cbData = n;
            name.pbData = encoded;
            SetLastError(0xdead);
            made = CertCreateSelfSignCertificate(0, &name, 0, NULL, NULL, NULL, NULL, NULL);
            printf("findchain self-sign ret=%d last=0x%lx\n", made != NULL, made ? 0 : GetLastError());
        }
    }
    if (made) {
        HCERTSTORE k = CertOpenStore(CERT_STORE_PROV_MEMORY, 0, 0, 0, NULL);
        BYTE buffer[1024];
        DWORD n = sizeof buffer;
        CertAddCertificateContextToStore(k, made, CERT_STORE_ADD_ALWAYS, NULL);
        CertAddCertificateContextToStore(k, server, CERT_STORE_ADD_ALWAYS, NULL);
        find_chains("key", k, 0, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 0, NULL, -1, 0);
        find_chains("key-compare", k, CERT_CHAIN_FIND_BY_ISSUER_COMPARE_KEY_FLAG, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 0, NULL, -1, 0);
        find_chains("key-spec-signature", k, 0, CERT_CHAIN_FIND_BY_ISSUER, NULL, AT_SIGNATURE, 0, NULL, -1, 0);
        find_chains("key-spec-exchange", k, 0, CERT_CHAIN_FIND_BY_ISSUER, NULL, AT_KEYEXCHANGE, 0, NULL, -1, 0);
        find_chains("key-client", k, 0, CERT_CHAIN_FIND_BY_ISSUER, szOID_PKIX_KP_CLIENT_AUTH, 0, 0, NULL, -1, 0);
        names[0] = made->pCertInfo->Subject;
        find_chains("key-issuer-self", k, 0, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 1, names, -1, 0);
        if (CertGetCertificateContextProperty(made, CERT_KEY_PROV_INFO_PROP_ID, buffer, &n)) {
            PCRYPT_KEY_PROV_INFO made_info = (PCRYPT_KEY_PROV_INFO)buffer;
            HCRYPTPROV prov;
            printf("findchain self-sign keyspec=%lu provtype=%lu flags=0x%lx\n", made_info->dwKeySpec, made_info->dwProvType, made_info->dwFlags);
            CryptAcquireContextW(&prov, made_info->pwszContainerName, made_info->pwszProvName, made_info->dwProvType, CRYPT_DELETEKEYSET);
        }
        CertCloseStore(k, 0);
        CertFreeCertificateContext(made);
    }
    CertFreeCertificateContext(in_client);
    CertCloseStore(s, 0);
    CertFreeCertificateContext(server);
    CertFreeCertificateContext(ca);
    CertFreeCertificateContext(client);
    CertFreeCertificateContext(root);
}

static void subject_cases(void)
{
    PCCERT_CONTEXT server = load("server"), ca = load("ca"), found;
    HCERTSTORE s = CertOpenStore(CERT_STORE_PROV_MEMORY, 0, 0, 0, NULL);
    CERT_INFO info;
    BOOL ok;
    CertAddCertificateContextToStore(s, server, CERT_STORE_ADD_ALWAYS, NULL);
    CertAddCertificateContextToStore(s, ca, CERT_STORE_ADD_ALWAYS, NULL);
    SetLastError(0xdead);
    found = CertGetSubjectCertificateFromStore(s, X509_ASN_ENCODING, server->pCertInfo);
    printf("subject server ret=%d same=%d in-store=%d last=0x%lx\n", found != NULL, found == server, found && found->hCertStore == s, GetLastError());
    if (found)
        CertFreeCertificateContext(found);
    memset(&info, 0, sizeof info);
    info.Issuer = server->pCertInfo->Issuer;
    info.SerialNumber = server->pCertInfo->SerialNumber;
    SetLastError(0xdead);
    found = CertGetSubjectCertificateFromStore(s, X509_ASN_ENCODING, &info);
    printf("subject issuer-serial ret=%d last=0x%lx\n", found != NULL, found ? 0 : GetLastError());
    if (found)
        CertFreeCertificateContext(found);
    info.SerialNumber = ca->pCertInfo->SerialNumber;
    SetLastError(0xdead);
    found = CertGetSubjectCertificateFromStore(s, X509_ASN_ENCODING, &info);
    printf("subject wrong-serial ret=%d last=0x%lx\n", found != NULL, found ? 0 : GetLastError());
    info.SerialNumber = server->pCertInfo->SerialNumber;
    SetLastError(0xdead);
    found = CertGetSubjectCertificateFromStore(s, 0, &info);
    printf("subject encoding0 ret=%d last=0x%lx\n", found != NULL, found ? 0 : GetLastError());
    if (found)
        CertFreeCertificateContext(found);
    SetLastError(0xdead);
    found = CertGetSubjectCertificateFromStore(s, X509_ASN_ENCODING | PKCS_7_ASN_ENCODING, &info);
    printf("subject encoding-both ret=%d last=0x%lx\n", found != NULL, found ? 0 : GetLastError());
    if (found)
        CertFreeCertificateContext(found);
    SetLastError(0xdead);
    ok = CertFreeCRLContext(NULL);
    printf("free crl-null ret=%d last=0x%lx\n", ok, GetLastError());
    SetLastError(0xdead);
    ok = CertFreeCTLContext(NULL);
    printf("free ctl-null ret=%d last=0x%lx\n", ok, GetLastError());
    CertCloseStore(s, 0);
    CertFreeCertificateContext(server);
    CertFreeCertificateContext(ca);
}

/* A PE file's PKCS #7 (its certificate table's first entry, its DER's own
 * length). */
static BYTE *pe_signature(const char *path, DWORD *size)
{
    DWORD n, lfanew, dir, offset, length, der;
    BYTE *file = read_file(path, &n), *p;
    lfanew = *(DWORD *)(file + 0x3c);
    dir = lfanew + 24 + (*(WORD *)(file + lfanew + 24) == 0x20b ? 112 : 96) + 4 * 8;
    offset = *(DWORD *)(file + dir);
    length = *(DWORD *)(file + dir + 4);
    if (!offset || offset + length > n) {
        *size = 0;
        return file;
    }
    p = file + offset + 8;
    if (p[1] & 0x80) {
        DWORD i, k = p[1] & 0x7f;
        for (der = 0, i = 0; i < k; i++)
            der = der << 8 | p[2 + i];
        der += 2 + k;
    } else {
        der = p[1] + 2;
    }
    *size = der;
    return p;
}

static void msg_param(HCRYPTMSG msg, const char *what, DWORD param, DWORD index)
{
    DWORD n = 0, value = 0;
    BOOL ok;
    BYTE *data;
    SetLastError(0xdead);
    ok = CryptMsgGetParam(msg, param, index, NULL, &n);
    printf(" param %s ret=%d size=%lu last=0x%lx", what, ok, n, ok ? 0 : GetLastError());
    if (ok && n) {
        data = (BYTE *)malloc(n);
        ok = CryptMsgGetParam(msg, param, index, data, &n);
        if (n == 4) {
            memcpy(&value, data, 4);
            printf(" dword=%lu", value);
        } else if (param == CMSG_INNER_CONTENT_TYPE_PARAM) {
            printf(" text=%.*s", (int)n, (char *)data);
        }
        free(data);
    }
    printf("\n");
}

static void msg_case(const char *what, const BYTE *data, DWORD size, DWORD type, int pieces)
{
    HCRYPTMSG msg;
    HCERTSTORE store;
    BOOL ok;
    SetLastError(0xdead);
    msg = CryptMsgOpenToDecode(X509_ASN_ENCODING | PKCS_7_ASN_ENCODING, 0, type, 0, NULL, NULL);
    printf("msg %s size=%lu type=%lu open=%d last=0x%lx\n", what, size, type, msg != NULL, msg ? 0 : GetLastError());
    if (!msg)
        return;
    msg_param(msg, "type-before", CMSG_TYPE_PARAM, 0);
    if (pieces > 1) {
        SetLastError(0xdead);
        ok = CryptMsgUpdate(msg, data, size / 2, FALSE);
        printf(" update first ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
        msg_param(msg, "type-half", CMSG_TYPE_PARAM, 0);
        msg_param(msg, "signers-half", CMSG_SIGNER_COUNT_PARAM, 0);
        SetLastError(0xdead);
        ok = CryptMsgUpdate(msg, data + size / 2, size - size / 2, TRUE);
    } else {
        SetLastError(0xdead);
        ok = CryptMsgUpdate(msg, data, size, TRUE);
    }
    printf(" update ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    SetLastError(0xdead);
    ok = CryptMsgUpdate(msg, data, size, TRUE);
    printf(" update-again ret=%d last=0x%lx\n", ok, ok ? 0 : GetLastError());
    msg_param(msg, "type", CMSG_TYPE_PARAM, 0);
    msg_param(msg, "content", CMSG_CONTENT_PARAM, 0);
    msg_param(msg, "inner-type", CMSG_INNER_CONTENT_TYPE_PARAM, 0);
    msg_param(msg, "signers", CMSG_SIGNER_COUNT_PARAM, 0);
    msg_param(msg, "signer-info", CMSG_SIGNER_INFO_PARAM, 0);
    msg_param(msg, "signer-info-1", CMSG_SIGNER_INFO_PARAM, 1);
    msg_param(msg, "signer-cert-info", CMSG_SIGNER_CERT_INFO_PARAM, 0);
    msg_param(msg, "certs", CMSG_CERT_COUNT_PARAM, 0);
    msg_param(msg, "cert-0", CMSG_CERT_PARAM, 0);
    msg_param(msg, "cert-9", CMSG_CERT_PARAM, 9);
    msg_param(msg, "crls", CMSG_CRL_COUNT_PARAM, 0);
    msg_param(msg, "version", CMSG_VERSION_PARAM, 0);
    msg_param(msg, "computed-hash", CMSG_COMPUTED_HASH_PARAM, 0);
    msg_param(msg, "encrypted-digest", CMSG_ENCRYPTED_DIGEST, 0);
    msg_param(msg, "signer-hash-alg", CMSG_SIGNER_HASH_ALGORITHM_PARAM, 0);
    msg_param(msg, "cms-signer-info", CMSG_CMS_SIGNER_INFO_PARAM, 0);
    SetLastError(0xdead);
    store = CertOpenStore(CERT_STORE_PROV_MSG, X509_ASN_ENCODING | PKCS_7_ASN_ENCODING, 0, 0, msg);
    {
        DWORD last = store ? 0 : GetLastError();
        printf(" msg-store ret=%d count=%d last=0x%lx\n", store != NULL, count(store), last);
    }
    if (store)
        CertCloseStore(store, 0);
    SetLastError(0xdead);
    ok = CryptMsgClose(msg);
    printf(" close ret=%d last=0x%lx\n", ok, GetLastError());
}

static void msg_cases(const char *pe)
{
    DWORD size = 0, saved_size = 0;
    BYTE *signature = pe_signature(pe, &size), *saved;
    HCERTSTORE s = CertOpenStore(CERT_STORE_PROV_MEMORY, 0, 0, 0, NULL);
    CRYPT_DATA_BLOB blob = {0, NULL};
    BYTE junk[4] = {0x30, 0x03, 0x02, 0x01};
    PCCERT_CONTEXT ca = load("ca"), root = load("root");
    CertAddCertificateContextToStore(s, ca, CERT_STORE_ADD_ALWAYS, NULL);
    CertAddCertificateContextToStore(s, root, CERT_STORE_ADD_ALWAYS, NULL);
    CertSaveStore(s, X509_ASN_ENCODING | PKCS_7_ASN_ENCODING, CERT_STORE_SAVE_AS_PKCS7, CERT_STORE_SAVE_TO_MEMORY, &blob, 0);
    saved_size = blob.cbData;
    saved = (BYTE *)malloc(saved_size);
    blob.pbData = saved;
    CertSaveStore(s, X509_ASN_ENCODING | PKCS_7_ASN_ENCODING, CERT_STORE_SAVE_AS_PKCS7, CERT_STORE_SAVE_TO_MEMORY, &blob, 0);
    saved_size = blob.cbData;
    msg_case("pe", signature, size, 0, 1);
    msg_case("pe-pieces", signature, size, 0, 2);
    msg_case("pe-signed", signature, size, CMSG_SIGNED, 1);
    msg_case("pe-data", signature, size, CMSG_DATA, 1);
    msg_case("pe-truncated", signature, size / 2, 0, 1);
    msg_case("pkcs7-store", saved, saved_size, 0, 1);
    msg_case("junk", junk, sizeof junk, 0, 1);
    msg_case("empty", junk, 0, 0, 1);
    {
        HCRYPTMSG m;
        BOOL ok;
        SetLastError(0xdead);
        m = CryptMsgOpenToDecode(0, 0, 0, 0, NULL, NULL);
        printf("msg open-encoding0 ret=%d last=0x%lx\n", m != NULL, GetLastError());
        SetLastError(0xdead);
        m = CryptMsgOpenToDecode(X509_ASN_ENCODING, 0, 0, 0, NULL, NULL);
        printf("msg open-x509-only ret=%d last=0x%lx\n", m != NULL, GetLastError());
        /* (CryptMsgUpdate of a NULL message ends the process: run
         * 51380707289.) */
        (void)ok;
    }
    CertCloseStore(s, 0);
    CertFreeCertificateContext(ca);
    CertFreeCertificateContext(root);
}

/* The policies besides BASE and SSL on chains of the test PKI. */
static void policy_chain(const char *what, const char *leaf, const char *extra, int trusted)
{
    PCCERT_CONTEXT ctx = load(leaf), root = load("root"), in_lm = NULL;
    HCERTSTORE store = CertOpenStore(CERT_STORE_PROV_MEMORY, 0, 0, 0, NULL), lm = NULL;
    CERT_CHAIN_PARA para;
    PCCERT_CHAIN_CONTEXT chain = NULL;
    FILETIME ft = at_time();
    char copy[128], *part;
    strcpy(copy, extra);
    for (part = strtok(copy, ","); part; part = strtok(NULL, ",")) {
        PCCERT_CONTEXT c = load(part);
        CertAddCertificateContextToStore(store, c, CERT_STORE_ADD_ALWAYS, NULL);
        CertFreeCertificateContext(c);
    }
    if (trusted) {
        lm = machine_root();
        if (lm)
            CertAddCertificateContextToStore(lm, root, CERT_STORE_ADD_REPLACE_EXISTING, &in_lm);
    }
    memset(&para, 0, sizeof para);
    para.cbSize = sizeof para;
    if (CertGetCertificateChain(NULL, ctx, &ft, store, &para, 0, NULL, &chain)) {
        printf("pchain %s leaf=%s extra=%s trusted=%d err=0x%lx elements=%lu\n", what, leaf, extra, trusted, chain->TrustStatus.dwErrorStatus,
               chain->rgpChain[0]->cElement);
        policy("authenticode", chain, CERT_CHAIN_POLICY_AUTHENTICODE, 0, NULL);
        policy("authenticode", chain, CERT_CHAIN_POLICY_AUTHENTICODE, CERT_CHAIN_POLICY_ALLOW_UNKNOWN_CA_FLAG, NULL);
        policy("authenticode", chain, CERT_CHAIN_POLICY_AUTHENTICODE, CERT_CHAIN_POLICY_IGNORE_WRONG_USAGE_FLAG, NULL);
        policy("authenticode-ts", chain, CERT_CHAIN_POLICY_AUTHENTICODE_TS, 0, NULL);
        policy("basic", chain, CERT_CHAIN_POLICY_BASIC_CONSTRAINTS, 0, NULL);
        policy("basic", chain, CERT_CHAIN_POLICY_BASIC_CONSTRAINTS, BASIC_CONSTRAINTS_CERT_CHAIN_POLICY_CA_FLAG, NULL);
        policy("basic", chain, CERT_CHAIN_POLICY_BASIC_CONSTRAINTS, BASIC_CONSTRAINTS_CERT_CHAIN_POLICY_END_ENTITY_FLAG, NULL);
        policy("basic", chain, CERT_CHAIN_POLICY_BASIC_CONSTRAINTS,
               BASIC_CONSTRAINTS_CERT_CHAIN_POLICY_CA_FLAG | BASIC_CONSTRAINTS_CERT_CHAIN_POLICY_END_ENTITY_FLAG, NULL);
        policy("ntauth", chain, CERT_CHAIN_POLICY_NT_AUTH, 0, NULL);
        policy("msroot", chain, CERT_CHAIN_POLICY_MICROSOFT_ROOT, 0, NULL);
        policy("ev", chain, CERT_CHAIN_POLICY_EV, 0, NULL);
        CertFreeCertificateChain(chain);
    }
    if (in_lm)
        CertDeleteCertificateFromStore(in_lm);
    if (lm)
        CertCloseStore(lm, 0);
    CertCloseStore(store, 0);
    CertFreeCertificateContext(ctx);
    CertFreeCertificateContext(root);
}

static void policy_cases(void)
{
    policy_chain("server", "server", "ca", 1);
    policy_chain("server-untrusted", "server", "ca,root", 0);
    policy_chain("server-partial", "server", "", 0);
    policy_chain("ca", "ca", "", 1);
    policy_chain("root", "root", "", 1);
    policy_chain("client", "client", "ca", 1);
    policy_chain("expired", "expired", "ca", 1);
    policy_chain("badsig", "badsig", "ca", 1);
    policy_chain("self", "self", "", 0);
    policy_chain("noeku", "noeku", "ca", 1);
}

static void r1718(const char *pe)
{
    printf("r1718 ptr=%u\n", (unsigned)sizeof(void *));
    if (getenv("R1718_TAIL")) {
        /* The second run (51380707289 ended in msg_cases). */
        find_chain_cases();
        policy_cases();
        user_root_cases();
        return;
    }
    machine_root_cases(pe);
    disallowed_cases();
    named_store(CERT_SYSTEM_STORE_LOCAL_MACHINE, "machine", pe);
    named_store(CERT_SYSTEM_STORE_CURRENT_USER, "user", pe);
    find_chain_cases();
    subject_cases();
    msg_cases(pe);
    policy_cases();
    /* Last: the user's ROOT asks the user. */
    user_root_cases();
}

/* Round r1746 (#1746), run alone (`chain1610.exe CERTFOLDER SIGNEDPE
 * r1746`): the system MY stores a client-certificate search opens (the
 * runner has no client certificates); a certificate's key properties:
 * CRYPT_KEY_PROV_INFO (2) set, read back with its sizes, enumerated, in
 * another context of the store, serialized, kept in a registry store's
 * Blob and read from it, removed with NULL; CERT_KEY_SPEC (6); the
 * CERT_KEY_CONTEXT (5), CSP handle (1) and NCrypt handle (78) properties;
 * CryptAcquireCertificatePrivateKey with each and its flags; and
 * CertFindChainInStore's key filter for each (flags 0, COMPARE_KEY,
 * dwKeySpec), with keys made by the probe (a CSP and a CNG key, each with a
 * self-signed certificate of its own). */
#include <ncrypt.h>
#pragma comment(lib, "ncrypt.lib")

static long buf_off(const void *p, const BYTE *base)
{
    return p ? (long)((const BYTE *)p - base) : -1;
}

static void props_enum(const char *what, PCCERT_CONTEXT c)
{
    DWORD id = 0;
    printf("%s enum", what);
    while ((id = CertEnumCertificateContextProperties(c, id)) != 0)
        printf(" %lu", id);
    printf("\n");
}

/* A property's size query, a short buffer, then the whole of it. */
static DWORD prop_read(const char *what, PCCERT_CONTEXT c, DWORD id, BYTE *buf, DWORD room)
{
    DWORD n = 0x55, need;
    BOOL ok;
    SetLastError(0xdead);
    ok = CertGetCertificateContextProperty(c, id, NULL, &n);
    printf("%s prop%lu size ret=%d size=%lu last=0x%lx\n", what, id, ok, n, ok ? 0 : GetLastError());
    if (!ok)
        return 0;
    need = n;
    if (need > 0) {
        n = need - 1;
        SetLastError(0xdead);
        ok = CertGetCertificateContextProperty(c, id, buf, &n);
        printf("%s prop%lu short ret=%d size=%lu last=0x%lx\n", what, id, ok, n, ok ? 0 : GetLastError());
    }
    memset(buf, 0xcc, room);
    n = room;
    SetLastError(0xdead);
    ok = CertGetCertificateContextProperty(c, id, buf, &n);
    printf("%s prop%lu ret=%d size=%lu last=0x%lx after=0x%02x\n", what, id, ok, n, ok ? 0 : GetLastError(), n < room ? buf[n] : 0);
    return ok ? n : 0;
}

static void kpi_show(const char *what, PCCERT_CONTEXT c)
{
    BYTE buf[2048];
    DWORD n = prop_read(what, c, CERT_KEY_PROV_INFO_PROP_ID, buf, sizeof buf), i;
    PCRYPT_KEY_PROV_INFO info = (PCRYPT_KEY_PROV_INFO)buf;
    if (!n)
        return;
    printf("%s kpi container=%ld prov=%ld type=%lu flags=0x%lx params=%lu rg=%ld spec=0x%lx struct=%u\n", what,
           buf_off(info->pwszContainerName, buf), buf_off(info->pwszProvName, buf), info->dwProvType, info->dwFlags, info->cProvParam,
           buf_off(info->rgProvParam, buf), info->dwKeySpec, (unsigned)sizeof *info);
    for (i = 0; i < info->cProvParam && i < 4; i++)
        printf("%s kpi param %lu id=%lu size=%lu data=%ld flags=0x%lx struct=%u\n", what, i, info->rgProvParam[i].dwParam,
               info->rgProvParam[i].cbData, buf_off(info->rgProvParam[i].pbData, buf), info->rgProvParam[i].dwFlags,
               (unsigned)sizeof info->rgProvParam[0]);
    if (n > sizeof *info)
        hex(" kpi tail", buf + sizeof *info, n - (DWORD)sizeof *info);
}

static void dword_show(const char *what, PCCERT_CONTEXT c, DWORD id)
{
    BYTE buf[64];
    DWORD n = prop_read(what, c, id, buf, sizeof buf);
    if (n)
        hex(" data", buf, n);
}

static void serialize_show(const char *what, PCCERT_CONTEXT c)
{
    BYTE *buf;
    DWORD n = 0;
    BOOL ok;
    SetLastError(0xdead);
    ok = CertSerializeCertificateStoreElement(c, 0, NULL, &n);
    printf("%s serialize size ret=%d size=%lu last=0x%lx\n", what, ok, n, ok ? 0 : GetLastError());
    if (!ok)
        return;
    buf = (BYTE *)malloc(n);
    ok = CertSerializeCertificateStoreElement(c, 0, buf, &n);
    /* The elements before the certificate's (id 0x20). */
    {
        DWORD at = 0;
        while (ok && at + 12 <= n) {
            DWORD id = *(DWORD *)(buf + at), enc = *(DWORD *)(buf + at + 4), size = *(DWORD *)(buf + at + 8);
            char label[64];
            if (id == 0x20) {
                printf(" element id=0x20 enc=%lu size=%lu\n", enc, size);
                break;
            }
            sprintf(label, " element id=%lu enc=%lu", id, enc);
            hex(label, buf + at + 12, size);
            at += 12 + size;
        }
    }
    free(buf);
}

/* A full CRYPT_KEY_PROV_INFO (one parameter) or NULL names. */
static BOOL kpi_set(PCCERT_CONTEXT c, const wchar_t *container, const wchar_t *prov, DWORD type, DWORD flags, DWORD spec, int param)
{
    static BYTE pin[3] = {'a', 'b', 'c'};
    CRYPT_KEY_PROV_PARAM p;
    CRYPT_KEY_PROV_INFO info;
    memset(&info, 0, sizeof info);
    info.pwszContainerName = (LPWSTR)container;
    info.pwszProvName = (LPWSTR)prov;
    info.dwProvType = type;
    info.dwFlags = flags;
    info.dwKeySpec = spec;
    if (param) {
        p.dwParam = PP_KEYEXCHANGE_PIN;
        p.pbData = pin;
        p.cbData = sizeof pin;
        p.dwFlags = 0;
        info.cProvParam = 1;
        info.rgProvParam = &p;
    }
    SetLastError(0xdead);
    return CertSetCertificateContextProperty(c, CERT_KEY_PROV_INFO_PROP_ID, 0, &info);
}

static void acquire(const char *what, PCCERT_CONTEXT c, DWORD flags, HCRYPTPROV_OR_NCRYPT_KEY_HANDLE known)
{
    HCRYPTPROV_OR_NCRYPT_KEY_HANDLE h = 0x55;
    DWORD spec = 0x55;
    BOOL caller_free = 0x55, ok;
    SetLastError(0xdead);
    ok = CryptAcquireCertificatePrivateKey(c, flags, NULL, &h, &spec, &caller_free);
    printf("acquire %s flags=0x%lx ret=%d last=0x%lx handle=%s spec=0x%lx free=0x%x\n", what, flags, ok, GetLastError(),
           h == 0x55 ? "left" : h == 0 ? "null" : known && h == known ? "known" : "new", spec, caller_free);
    if (ok && caller_free == TRUE) {
        if (spec == CERT_NCRYPT_KEY_SPEC)
            NCryptFreeObject(h);
        else
            CryptReleaseContext(h, 0);
    }
}

static void acquire_all(const char *what, PCCERT_CONTEXT c, HCRYPTPROV_OR_NCRYPT_KEY_HANDLE known)
{
    static const DWORD flags[] = {0,
                                  CRYPT_ACQUIRE_USE_PROV_INFO_FLAG,
                                  CRYPT_ACQUIRE_COMPARE_KEY_FLAG,
                                  CRYPT_ACQUIRE_SILENT_FLAG,
                                  CRYPT_ACQUIRE_ALLOW_NCRYPT_KEY_FLAG,
                                  CRYPT_ACQUIRE_PREFER_NCRYPT_KEY_FLAG,
                                  CRYPT_ACQUIRE_ONLY_NCRYPT_KEY_FLAG,
                                  CRYPT_ACQUIRE_ONLY_NCRYPT_KEY_FLAG | CRYPT_ACQUIRE_SILENT_FLAG,
                                  CRYPT_ACQUIRE_CACHE_FLAG,
                                  CRYPT_ACQUIRE_CACHE_FLAG | CRYPT_ACQUIRE_PREFER_NCRYPT_KEY_FLAG};
    int i;
    for (i = 0; i < (int)(sizeof flags / sizeof flags[0]); i++)
        acquire(what, c, flags[i], known);
}

/* CertFindChainInStore's key filter on a store of C alone. */
static void find_key(const char *what, PCCERT_CONTEXT c)
{
    HCERTSTORE s = CertOpenStore(CERT_STORE_PROV_MEMORY, 0, 0, 0, NULL);
    char name[160];
    CertAddCertificateLinkToStore(s, c, CERT_STORE_ADD_ALWAYS, NULL);
    sprintf(name, "%s", what);
    find_chains(name, s, 0, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 0, NULL, -1, 0);
    sprintf(name, "%s-compare", what);
    find_chains(name, s, CERT_CHAIN_FIND_BY_ISSUER_COMPARE_KEY_FLAG, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 0, NULL, -1, 0);
    sprintf(name, "%s-spec-exchange", what);
    find_chains(name, s, 0, CERT_CHAIN_FIND_BY_ISSUER, NULL, AT_KEYEXCHANGE, 0, NULL, -1, 0);
    sprintf(name, "%s-spec-signature", what);
    find_chains(name, s, 0, CERT_CHAIN_FIND_BY_ISSUER, NULL, AT_SIGNATURE, 0, NULL, -1, 0);
    sprintf(name, "%s-spec-ncrypt", what);
    find_chains(name, s, 0, CERT_CHAIN_FIND_BY_ISSUER, NULL, CERT_NCRYPT_KEY_SPEC, 0, NULL, -1, 0);
    CertCloseStore(s, 0);
}

/* The MY stores a client-certificate search opens, with no client
 * certificates on the machine (the runner's user has none). */
static void my_stores(void)
{
    static const struct {
        const char *what;
        LPCSTR provider;
        DWORD flags;
    } cases[] = {
        {"system-user", CERT_STORE_PROV_SYSTEM_W, CERT_SYSTEM_STORE_CURRENT_USER},
        {"system-user-ro", CERT_STORE_PROV_SYSTEM_W, CERT_SYSTEM_STORE_CURRENT_USER | CERT_STORE_READONLY_FLAG | CERT_STORE_OPEN_EXISTING_FLAG},
        {"registry-user-ro", CERT_STORE_PROV_SYSTEM_REGISTRY_W,
         CERT_SYSTEM_STORE_CURRENT_USER | CERT_STORE_READONLY_FLAG | CERT_STORE_OPEN_EXISTING_FLAG},
        {"system-machine-ro", CERT_STORE_PROV_SYSTEM_W, CERT_SYSTEM_STORE_LOCAL_MACHINE | CERT_STORE_READONLY_FLAG | CERT_STORE_OPEN_EXISTING_FLAG},
    };
    int i;
    for (i = 0; i < (int)(sizeof cases / sizeof cases[0]); i++) {
        HCERTSTORE s;
        char name[64];
        SetLastError(0xdead);
        s = CertOpenStore(cases[i].provider, 0, 0, cases[i].flags, L"MY");
        printf("my %s ret=%d last=0x%lx count=%d\n", cases[i].what, s != NULL, s ? 0 : GetLastError(), s ? count(s) : -1);
        if (!s)
            continue;
        sprintf(name, "my-%s", cases[i].what);
        find_chains(name, s, 0, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 0, NULL, -1, 0);
        sprintf(name, "my-%s-client", cases[i].what);
        find_chains(name, s, 0, CERT_CHAIN_FIND_BY_ISSUER, szOID_PKIX_KP_CLIENT_AUTH, 0, 0, NULL, -1, 0);
        CertCloseStore(s, 0);
    }
    {
        HCERTSTORE s;
        SetLastError(0xdead);
        s = CertOpenSystemStoreW(0, L"MY");
        printf("my opensystemstore ret=%d last=0x%lx count=%d\n", s != NULL, s ? 0 : GetLastError(), s ? count(s) : -1);
        if (s) {
            find_chains("my-opensystemstore", s, 0, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 0, NULL, -1, 0);
            CertCloseStore(s, 0);
        }
    }
}

/* CRYPT_KEY_PROV_INFO set, read, enumerated, shared, serialized, removed. */
static void key_prov_info_cases(void)
{
    PCCERT_CONTEXT client = load("client"), in_store = NULL, other, alone = load("server");
    HCERTSTORE s = CertOpenStore(CERT_STORE_PROV_MEMORY, 0, 0, 0, NULL);
    BOOL ok;
    CertAddCertificateContextToStore(s, client, CERT_STORE_ADD_ALWAYS, &in_store);
    props_enum("kpi new", in_store);
    kpi_show("kpi none", in_store);
    dword_show("kpi none", in_store, CERT_KEY_SPEC_PROP_ID);
    acquire_all("none", in_store, 0);
    ok = kpi_set(in_store, L"otw-1746-none", MS_ENHANCED_PROV_W, PROV_RSA_FULL, 0, AT_KEYEXCHANGE, 1);
    printf("kpi set full ret=%d last=0x%lx\n", ok, GetLastError());
    props_enum("kpi full", in_store);
    kpi_show("kpi full", in_store);
    dword_show("kpi full", in_store, CERT_KEY_SPEC_PROP_ID);
    serialize_show("kpi full", in_store);
    other = CertFindCertificateInStore(s, X509_ASN_ENCODING, 0, CERT_FIND_EXISTING, client, NULL);
    printf("kpi other same=%d\n", other == in_store);
    if (other) {
        kpi_show("kpi other", other);
        CertFreeCertificateContext(other);
    }
    kpi_show("kpi file-context", client);
    acquire_all("kpi-missing-csp", in_store, 0);
    ok = kpi_set(in_store, NULL, NULL, 0, CRYPT_SILENT, AT_SIGNATURE, 0);
    printf("kpi set nulls ret=%d last=0x%lx\n", ok, GetLastError());
    kpi_show("kpi nulls", in_store);
    dword_show("kpi nulls", in_store, CERT_KEY_SPEC_PROP_ID);
    serialize_show("kpi nulls", in_store);
    acquire("kpi-nulls", in_store, 0, 0);
    ok = kpi_set(in_store, L"otw-1746-none", MS_KEY_STORAGE_PROVIDER, 0, NCRYPT_SILENT_FLAG, 0, 0);
    printf("kpi set cng ret=%d last=0x%lx\n", ok, GetLastError());
    kpi_show("kpi cng", in_store);
    dword_show("kpi cng", in_store, CERT_KEY_SPEC_PROP_ID);
    acquire_all("kpi-missing-cng", in_store, 0);
    find_key("kpi-missing-cng", in_store);
    ok = kpi_set(in_store, L"otw-1746-none", MS_ENHANCED_PROV_W, PROV_RSA_FULL, CRYPT_MACHINE_KEYSET, AT_SIGNATURE, 0);
    printf("kpi set machine ret=%d last=0x%lx\n", ok, GetLastError());
    kpi_show("kpi machine", in_store);
    find_key("kpi-missing-csp", in_store);
    SetLastError(0xdead);
    ok = CertSetCertificateContextProperty(in_store, CERT_KEY_PROV_INFO_PROP_ID, 0, NULL);
    printf("kpi delete ret=%d last=0x%lx\n", ok, GetLastError());
    props_enum("kpi deleted", in_store);
    kpi_show("kpi deleted", in_store);
    dword_show("kpi deleted", in_store, CERT_KEY_SPEC_PROP_ID);
    SetLastError(0xdead);
    ok = CertSetCertificateContextProperty(in_store, CERT_KEY_PROV_INFO_PROP_ID, 0, NULL);
    printf("kpi delete-again ret=%d last=0x%lx\n", ok, GetLastError());
    /* The key spec property by itself. */
    {
        DWORD spec = AT_KEYEXCHANGE;
        SetLastError(0xdead);
        ok = CertSetCertificateContextProperty(alone, CERT_KEY_SPEC_PROP_ID, 0, &spec);
        printf("keyspec set ret=%d last=0x%lx\n", ok, GetLastError());
        dword_show("keyspec", alone, CERT_KEY_SPEC_PROP_ID);
        props_enum("keyspec", alone);
        find_key("keyspec-only", alone);
    }
    CertFreeCertificateContext(in_store);
    CertCloseStore(s, 0);
    CertFreeCertificateContext(client);
    CertFreeCertificateContext(alone);
}

/* The property in a registry store's Blob, kept and read back. */
static void key_prov_info_registry(void)
{
    PCCERT_CONTEXT ca = load("ca"), in_store = NULL;
    HCERTSTORE s = system_store(CERT_SYSTEM_STORE_CURRENT_USER, L"OTW1746", 0), again;
    wchar_t key[512];
    BOOL ok;
    if (!s)
        return;
    CertAddCertificateContextToStore(s, ca, CERT_STORE_ADD_NEW, &in_store);
    cert_key(key, L"OTW1746", ca);
    reg_show("kpi-reg added", HKEY_CURRENT_USER, key);
    ok = kpi_set(in_store, L"otw-1746-none", MS_ENHANCED_PROV_W, PROV_RSA_FULL, 0, AT_KEYEXCHANGE, 1);
    printf("kpi-reg set ret=%d last=0x%lx\n", ok, GetLastError());
    reg_show("kpi-reg set", HKEY_CURRENT_USER, key);
    CertFreeCertificateContext(in_store);
    CertCloseStore(s, 0);
    again = system_store(CERT_SYSTEM_STORE_CURRENT_USER, L"OTW1746", CERT_STORE_OPEN_EXISTING_FLAG);
    if (again) {
        PCCERT_CONTEXT found = CertFindCertificateInStore(again, X509_ASN_ENCODING, 0, CERT_FIND_EXISTING, ca, NULL);
        if (found) {
            props_enum("kpi-reg reopened", found);
            kpi_show("kpi-reg reopened", found);
            find_chains("kpi-reg", again, 0, CERT_CHAIN_FIND_BY_ISSUER, NULL, 0, 0, NULL, -1, 0);
            SetLastError(0xdead);
            ok = CertSetCertificateContextProperty(found, CERT_KEY_PROV_INFO_PROP_ID, 0, NULL);
            printf("kpi-reg delete ret=%d last=0x%lx\n", ok, GetLastError());
            reg_show("kpi-reg deleted", HKEY_CURRENT_USER, key);
            CertFreeCertificateContext(found);
        }
        CertCloseStore(again, 0);
    }
    s = CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, CERT_SYSTEM_STORE_CURRENT_USER | CERT_STORE_DELETE_FLAG, L"OTW1746");
    printf("kpi-reg store-delete last=0x%lx\n", GetLastError());
    CertFreeCertificateContext(ca);
}

/* The handle properties: CERT_KEY_CONTEXT (5), the CSP's (1), NCrypt's (78). */
static void handle_cases(void)
{
    HCRYPTPROV prov = 0;
    NCRYPT_PROV_HANDLE ksp = 0;
    NCRYPT_KEY_HANDLE nkey = 0;
    BOOL ok;
    BYTE buf[256];
    DWORD n;
    ok = CryptAcquireContextW(&prov, NULL, NULL, PROV_RSA_FULL, CRYPT_VERIFYCONTEXT);
    printf("handles csp ret=%d\n", ok);
    {
        PCCERT_CONTEXT c = load("client");
        CERT_KEY_CONTEXT kc;
        PCERT_KEY_CONTEXT got = (PCERT_KEY_CONTEXT)buf;
        memset(&kc, 0, sizeof kc);
        kc.cbSize = sizeof kc;
        kc.hCryptProv = prov;
        kc.dwKeySpec = AT_KEYEXCHANGE;
        CryptContextAddRef(prov, NULL, 0);
        SetLastError(0xdead);
        ok = CertSetCertificateContextProperty(c, CERT_KEY_CONTEXT_PROP_ID, 0, &kc);
        printf("keyctx set ret=%d last=0x%lx struct=%u\n", ok, GetLastError(), (unsigned)sizeof kc);
        props_enum("keyctx", c);
        n = prop_read("keyctx", c, CERT_KEY_CONTEXT_PROP_ID, buf, sizeof buf);
        if (n)
            printf("keyctx data cb=%lu handle=%s spec=0x%lx\n", got->cbSize, got->hCryptProv == prov ? "known" : "other", got->dwKeySpec);
        n = prop_read("keyctx", c, CERT_KEY_PROV_HANDLE_PROP_ID, buf, sizeof buf);
        if (n)
            printf("keyctx prop1 handle=%s\n", *(HCRYPTPROV *)buf == prov ? "known" : "other");
        dword_show("keyctx", c, CERT_KEY_SPEC_PROP_ID);
        kpi_show("keyctx", c);
        acquire_all("keyctx", c, prov);
        find_key("keyctx", c);
        kc.cbSize = 4;
        SetLastError(0xdead);
        ok = CertSetCertificateContextProperty(c, CERT_KEY_CONTEXT_PROP_ID, 0, &kc);
        printf("keyctx set-cb4 ret=%d last=0x%lx\n", ok, GetLastError());
        CryptContextAddRef(prov, NULL, 0);
        SetLastError(0xdead);
        ok = CertSetCertificateContextProperty(c, CERT_KEY_CONTEXT_PROP_ID, 0, NULL);
        printf("keyctx delete ret=%d last=0x%lx\n", ok, GetLastError());
        props_enum("keyctx deleted", c);
        CertFreeCertificateContext(c);
    }
    {
        PCCERT_CONTEXT c = load("client");
        CryptContextAddRef(prov, NULL, 0);
        SetLastError(0xdead);
        ok = CertSetCertificateContextProperty(c, CERT_KEY_PROV_HANDLE_PROP_ID, 0, (const void *)prov);
        printf("provhandle set ret=%d last=0x%lx\n", ok, GetLastError());
        props_enum("provhandle", c);
        n = prop_read("provhandle", c, CERT_KEY_PROV_HANDLE_PROP_ID, buf, sizeof buf);
        if (n)
            printf("provhandle prop1 handle=%s\n", *(HCRYPTPROV *)buf == prov ? "known" : "other");
        n = prop_read("provhandle", c, CERT_KEY_CONTEXT_PROP_ID, buf, sizeof buf);
        if (n)
            printf("provhandle keyctx cb=%lu handle=%s spec=0x%lx\n", ((PCERT_KEY_CONTEXT)buf)->cbSize,
                   ((PCERT_KEY_CONTEXT)buf)->hCryptProv == prov ? "known" : "other", ((PCERT_KEY_CONTEXT)buf)->dwKeySpec);
        dword_show("provhandle", c, CERT_KEY_SPEC_PROP_ID);
        acquire_all("provhandle", c, prov);
        find_key("provhandle", c);
        CertFreeCertificateContext(c);
    }
    if (NCryptOpenStorageProvider(&ksp, MS_KEY_STORAGE_PROVIDER, 0) == 0 &&
        NCryptCreatePersistedKey(ksp, &nkey, BCRYPT_ECDSA_P256_ALGORITHM, NULL, 0, 0) == 0 && NCryptFinalizeKey(nkey, 0) == 0) {
        PCCERT_CONTEXT c = load("client");
        printf("handles ncrypt ok\n");
        SetLastError(0xdead);
        ok = CertSetCertificateContextProperty(c, CERT_NCRYPT_KEY_HANDLE_PROP_ID, 0, (const void *)nkey);
        printf("nkey set ret=%d last=0x%lx\n", ok, GetLastError());
        props_enum("nkey", c);
        n = prop_read("nkey", c, CERT_NCRYPT_KEY_HANDLE_PROP_ID, buf, sizeof buf);
        if (n)
            printf("nkey prop78 handle=%s\n", *(NCRYPT_KEY_HANDLE *)buf == nkey ? "known" : "other");
        n = prop_read("nkey", c, CERT_KEY_CONTEXT_PROP_ID, buf, sizeof buf);
        if (n)
            printf("nkey keyctx cb=%lu handle=%s spec=0x%lx\n", ((PCERT_KEY_CONTEXT)buf)->cbSize,
                   ((PCERT_KEY_CONTEXT)buf)->hNCryptKey == nkey ? "known" : "other", ((PCERT_KEY_CONTEXT)buf)->dwKeySpec);
        dword_show("nkey", c, CERT_KEY_SPEC_PROP_ID);
        dword_show("nkey", c, CERT_KEY_PROV_HANDLE_PROP_ID);
        acquire_all("nkey", c, nkey);
        find_key("nkey", c);
        /* Left with the context: freeing it frees the key. */
        CertFreeCertificateContext(c);
    } else {
        printf("handles ncrypt failed\n");
    }
    if (ksp)
        NCryptFreeObject(ksp);
}

/* Certificates with keys the probe makes: a CSP key's and a CNG key's. */
static void made_key_cases(void)
{
    BYTE encoded[256];
    DWORD n = sizeof encoded;
    CERT_NAME_BLOB name;
    PCCERT_CONTEXT made;
    if (!CertStrToNameA(X509_ASN_ENCODING, "CN=otw1746 csp", CERT_X500_NAME_STR, NULL, encoded, &n, NULL))
        return;
    name.cbData = n;
    name.pbData = encoded;
    SetLastError(0xdead);
    made = CertCreateSelfSignCertificate(0, &name, 0, NULL, NULL, NULL, NULL, NULL);
    printf("made csp ret=%d last=0x%lx\n", made != NULL, made ? 0 : GetLastError());
    if (made) {
        BYTE buf[1024];
        DWORD m = sizeof buf;
        props_enum("made csp", made);
        kpi_show("made csp", made);
        dword_show("made csp", made, CERT_KEY_SPEC_PROP_ID);
        acquire_all("made-csp", made, 0);
        props_enum("made csp cached", made);
        find_key("made-csp", made);
        if (CertGetCertificateContextProperty(made, CERT_KEY_PROV_INFO_PROP_ID, buf, &m)) {
            PCRYPT_KEY_PROV_INFO info = (PCRYPT_KEY_PROV_INFO)buf;
            HCRYPTPROV prov;
            BOOL ok = CryptAcquireContextW(&prov, info->pwszContainerName, info->pwszProvName, info->dwProvType, CRYPT_DELETEKEYSET);
            printf("made csp deletekeyset ret=%d\n", ok);
            /* Its key gone, the property left. */
            {
                PCCERT_CONTEXT copy = CertCreateCertificateContext(X509_ASN_ENCODING, made->pbCertEncoded, made->cbCertEncoded);
                CertSetCertificateContextProperty(copy, CERT_KEY_PROV_INFO_PROP_ID, 0, info);
                acquire("made-csp-gone", copy, 0, 0);
                acquire("made-csp-gone", copy, CRYPT_ACQUIRE_PREFER_NCRYPT_KEY_FLAG, 0);
                find_key("made-csp-gone", copy);
                CertFreeCertificateContext(copy);
            }
        }
        CertFreeCertificateContext(made);
    }
    {
        NCRYPT_PROV_HANDLE ksp = 0;
        NCRYPT_KEY_HANDLE key = 0;
        DWORD bits = 2048;
        SECURITY_STATUS st;
        if (NCryptOpenStorageProvider(&ksp, MS_KEY_STORAGE_PROVIDER, 0) != 0)
            return;
        st = NCryptCreatePersistedKey(ksp, &key, BCRYPT_RSA_ALGORITHM, L"otw-1746-cng", 0, NCRYPT_OVERWRITE_KEY_FLAG);
        if (st == 0)
            st = NCryptSetProperty(key, NCRYPT_LENGTH_PROPERTY, (PBYTE)&bits, sizeof bits, 0);
        if (st == 0)
            st = NCryptFinalizeKey(key, 0);
        printf("made cng key st=0x%lx\n", st);
        if (st == 0) {
            n = sizeof encoded;
            CertStrToNameA(X509_ASN_ENCODING, "CN=otw1746 cng", CERT_X500_NAME_STR, NULL, encoded, &n, NULL);
            name.cbData = n;
            SetLastError(0xdead);
            made = CertCreateSelfSignCertificate(key, &name, 0, NULL, NULL, NULL, NULL, NULL);
            printf("made cng ret=%d last=0x%lx\n", made != NULL, made ? 0 : GetLastError());
            if (made) {
                props_enum("made cng", made);
                kpi_show("made cng", made);
                dword_show("made cng", made, CERT_KEY_SPEC_PROP_ID);
                acquire_all("made-cng", made, 0);
                props_enum("made cng cached", made);
                find_key("made-cng", made);
                CertFreeCertificateContext(made);
            }
            NCryptDeleteKey(key, 0);
        }
        NCryptFreeObject(ksp);
    }
}

static void r1746(void)
{
    printf("r1746 ptr=%u\n", (unsigned)sizeof(void *));
    my_stores();
    key_prov_info_cases();
    key_prov_info_registry();
    handle_cases();
    made_key_cases();
}

/* Round r1686 (#1686), run alone (`chain1610.exe PKI1686 SIGNEDPE r1686`,
 * PKI1686 made by chain1686-pki.sh with openssl): each element's
 * pIssuanceUsage for chains whose CA and leaf carry certificatePolicies
 * (specific policies, anyPolicy, none, disjoint ones), a root with
 * policies, a policy mapping and requireExplicitPolicy; the root trusted
 * through an engine's exclusive root store, checked now. */
static void r1686_case(HCERTCHAINENGINE engine, const char *leaf, const char *ca)
{
    PCCERT_CONTEXT ctx = load(leaf), c = load(ca);
    HCERTSTORE store = CertOpenStore(CERT_STORE_PROV_MEMORY, 0, 0, 0, NULL);
    CERT_CHAIN_PARA para;
    PCCERT_CHAIN_CONTEXT chain = NULL;
    CertAddCertificateContextToStore(store, c, CERT_STORE_ADD_ALWAYS, NULL);
    memset(&para, 0, sizeof para);
    para.cbSize = sizeof para;
    if (CertGetCertificateChain(engine, ctx, NULL, store, &para, 0, NULL, &chain)) {
        printf("r1686 leaf=%s ca=%s\n", leaf, ca);
        show_chain(chain);
        CertFreeCertificateChain(chain);
    } else {
        printf("r1686 leaf=%s ca=%s failed 0x%lx\n", leaf, ca, GetLastError());
    }
    CertCloseStore(store, 0);
    CertFreeCertificateContext(c);
    CertFreeCertificateContext(ctx);
}

static void r1686(void)
{
    static const char *cases[][2] = {
        {"leaf-p1", "ca-p12"},       {"leaf-p12", "ca-p1"},       {"leaf-p1-any", "ca-any"},   {"leaf-any", "ca-p1"},
        {"leaf-p2", "ca-p1"},        {"leaf-p1-none", "ca-none"}, {"leaf-none", "ca-p1"},      {"leaf-p3", "ca-map"},
        {"leaf-none-req", "ca-req"}, {"leaf-p1-req", "ca-req"},   {"leaf-p12-rp", "ca-p12-rp"}, {"leaf-any-any", "ca-any"},
    };
    CERT_CHAIN_ENGINE_CONFIG config;
    HCERTCHAINENGINE engine = NULL;
    HCERTSTORE exclusive = CertOpenStore(CERT_STORE_PROV_MEMORY, 0, 0, 0, NULL);
    PCCERT_CONTEXT root = load("root"), rootp = load("root-p1");
    unsigned i;
    printf("r1686 ptr=%u\n", (unsigned)sizeof(void *));
    CertAddCertificateContextToStore(exclusive, root, CERT_STORE_ADD_ALWAYS, NULL);
    CertAddCertificateContextToStore(exclusive, rootp, CERT_STORE_ADD_ALWAYS, NULL);
    memset(&config, 0, sizeof config);
    config.cbSize = sizeof config;
    config.hExclusiveRoot = exclusive;
    if (!CertCreateCertificateChainEngine(&config, &engine)) {
        printf("r1686 engine failed 0x%lx\n", GetLastError());
        return;
    }
    for (i = 0; i < sizeof(cases) / sizeof(cases[0]); i++)
        r1686_case(engine, cases[i][0], cases[i][1]);
    /* The CA itself, and the roots alone. */
    r1686_case(engine, "ca-p12", "root");
    r1686_case(engine, "root-p1", "root");
    CertFreeCertificateChainEngine(engine);
    CertFreeCertificateContext(root);
    CertFreeCertificateContext(rootp);
    CertCloseStore(exclusive, 0);
}
