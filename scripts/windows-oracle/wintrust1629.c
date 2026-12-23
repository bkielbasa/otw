/* wintrust1629: the sizes and field offsets of the structures CryptMsgGetParam
 * and WinVerifyTrust's provider data hand a program, in its bitness (#1629),
 * and how CryptMsgGetParam(CMSG_SIGNER_INFO_PARAM) lays out a signer's
 * attribute arrays.
 *
 *   wintrust1629.exe SIGNEDPE
 *
 * SIGNEDPE: a PE with an embedded Authenticode signature
 * (crates/otw-win32-crypto/src/win32/trust/testdata/signed32.exe). Prints
 * `size NAME N` and `off NAME.FIELD N` lines, then the signer info's
 * needed size, its attribute counts, each attribute's offset in the buffer
 * (rgAttr[i] - buffer), its OID, cValue and the offset of its rgValue and of
 * each value's pbData, and WinVerifyTrust's provider signer's certificate
 * array stride (WTHelperGetProvCertFromChain(i) - (i - 1)).
 *
 * Build: cl /nologo /W3 wintrust1629.c crypt32.lib wintrust.lib
 */
#include <windows.h>
#include <wincrypt.h>
#include <wintrust.h>
#include <softpub.h>
#include <stddef.h>
#include <stdio.h>

#define SIZE(t) printf("size %s %u\n", #t, (unsigned)sizeof(t))
#define OFF(t, f) printf("off %s.%s %u\n", #t, #f, (unsigned)offsetof(t, f))

static void sizes(void)
{
    printf("ptr %u\n", (unsigned)sizeof(void *));
    SIZE(CRYPT_ATTR_BLOB);
    SIZE(CRYPT_ATTRIBUTE);
    OFF(CRYPT_ATTRIBUTE, cValue);
    OFF(CRYPT_ATTRIBUTE, rgValue);
    SIZE(CRYPT_ATTRIBUTES);
    OFF(CRYPT_ATTRIBUTES, rgAttr);
    SIZE(CRYPT_ALGORITHM_IDENTIFIER);
    SIZE(CRYPT_BIT_BLOB);
    SIZE(CERT_PUBLIC_KEY_INFO);
    SIZE(CERT_EXTENSION);
    SIZE(CMSG_SIGNER_INFO);
    OFF(CMSG_SIGNER_INFO, Issuer);
    OFF(CMSG_SIGNER_INFO, SerialNumber);
    OFF(CMSG_SIGNER_INFO, HashAlgorithm);
    OFF(CMSG_SIGNER_INFO, HashEncryptionAlgorithm);
    OFF(CMSG_SIGNER_INFO, EncryptedHash);
    OFF(CMSG_SIGNER_INFO, AuthAttrs);
    OFF(CMSG_SIGNER_INFO, UnauthAttrs);
    SIZE(CERT_INFO);
    OFF(CERT_INFO, SerialNumber);
    OFF(CERT_INFO, SignatureAlgorithm);
    OFF(CERT_INFO, Issuer);
    OFF(CERT_INFO, NotBefore);
    OFF(CERT_INFO, NotAfter);
    OFF(CERT_INFO, Subject);
    OFF(CERT_INFO, SubjectPublicKeyInfo);
    OFF(CERT_INFO, IssuerUniqueId);
    OFF(CERT_INFO, SubjectUniqueId);
    OFF(CERT_INFO, cExtension);
    OFF(CERT_INFO, rgExtension);
    SIZE(CERT_CONTEXT);
    OFF(CERT_CONTEXT, pbCertEncoded);
    OFF(CERT_CONTEXT, cbCertEncoded);
    OFF(CERT_CONTEXT, pCertInfo);
    OFF(CERT_CONTEXT, hCertStore);
    SIZE(CRYPT_PROVIDER_DATA);
    OFF(CRYPT_PROVIDER_DATA, dwEncoding);
    OFF(CRYPT_PROVIDER_DATA, csSigners);
    OFF(CRYPT_PROVIDER_DATA, pasSigners);
    OFF(CRYPT_PROVIDER_DATA, sftSystemTime);
    OFF(CRYPT_PROVIDER_DATA, dwFinalError);
    SIZE(CRYPT_PROVIDER_SGNR);
    OFF(CRYPT_PROVIDER_SGNR, sftVerifyAsOf);
    OFF(CRYPT_PROVIDER_SGNR, csCertChain);
    OFF(CRYPT_PROVIDER_SGNR, pasCertChain);
    OFF(CRYPT_PROVIDER_SGNR, dwSignerType);
    OFF(CRYPT_PROVIDER_SGNR, psSigner);
    OFF(CRYPT_PROVIDER_SGNR, dwError);
    OFF(CRYPT_PROVIDER_SGNR, csCounterSigners);
    OFF(CRYPT_PROVIDER_SGNR, pasCounterSigners);
    OFF(CRYPT_PROVIDER_SGNR, pChainContext);
    SIZE(CRYPT_PROVIDER_CERT);
    OFF(CRYPT_PROVIDER_CERT, pCert);
    OFF(CRYPT_PROVIDER_CERT, fTrustedRoot);
    OFF(CRYPT_PROVIDER_CERT, dwError);
    OFF(CRYPT_PROVIDER_CERT, pTrustListContext);
    OFF(CRYPT_PROVIDER_CERT, fTrustListSignerCert);
    OFF(CRYPT_PROVIDER_CERT, pCtlContext);
    OFF(CRYPT_PROVIDER_CERT, dwCtlError);
    OFF(CRYPT_PROVIDER_CERT, fIsCyclic);
    OFF(CRYPT_PROVIDER_CERT, pChainElement);
    SIZE(WINTRUST_DATA);
    SIZE(WINTRUST_FILE_INFO);
    SIZE(WINTRUST_BLOB_INFO);
}

static void attrs(const char *what, const CRYPT_ATTRIBUTES *a, const BYTE *base)
{
    printf("%s count=%lu rgAttr=%Id\n", what, a->cAttr, a->rgAttr ? (const BYTE *)a->rgAttr - base : -1);
    for (DWORD i = 0; i < a->cAttr; i++) {
        const CRYPT_ATTRIBUTE *t = &a->rgAttr[i];
        printf("  %s[%lu] at=%Id oid=%s oidat=%Id values=%lu rgValue=%Id", what, i, (const BYTE *)t - base, t->pszObjId, (const BYTE *)t->pszObjId - base, t->cValue,
               t->rgValue ? (const BYTE *)t->rgValue - base : -1);
        for (DWORD k = 0; k < t->cValue; k++)
            printf(" v%lu=%lu@%Id", k, t->rgValue[k].cbData, t->rgValue[k].pbData - base);
        printf("\n");
    }
}

int main(int argc, char **argv)
{
    sizes();
    if (argc < 2)
        return 0;
    wchar_t path[MAX_PATH];
    MultiByteToWideChar(CP_ACP, 0, argv[1], -1, path, MAX_PATH);
    DWORD encoding = 0, content = 0, format = 0;
    HCERTSTORE store = NULL;
    HCRYPTMSG msg = NULL;
    BOOL ok = CryptQueryObject(CERT_QUERY_OBJECT_FILE, path, CERT_QUERY_CONTENT_FLAG_PKCS7_SIGNED_EMBED, CERT_QUERY_FORMAT_FLAG_BINARY, 0, &encoding, &content,
                               &format, &store, &msg, NULL);
    printf("query ok=%d content=%lu last=0x%lx\n", ok, content, ok ? 0 : GetLastError());
    if (ok) {
        DWORD cb = 0;
        ok = CryptMsgGetParam(msg, CMSG_SIGNER_INFO_PARAM, 0, NULL, &cb);
        printf("signer size ok=%d cb=%lu\n", ok, cb);
        BYTE *buf = (BYTE *)LocalAlloc(LPTR, cb);
        ok = CryptMsgGetParam(msg, CMSG_SIGNER_INFO_PARAM, 0, buf, &cb);
        const CMSG_SIGNER_INFO *si = (const CMSG_SIGNER_INFO *)buf;
        printf("signer ok=%d cb=%lu version=%lu issuer=%lu@%Id serial=%lu@%Id hashoid=%s@%Id enchash=%lu@%Id\n", ok, cb, si->dwVersion, si->Issuer.cbData,
               si->Issuer.pbData - buf, si->SerialNumber.cbData, si->SerialNumber.pbData - buf, si->HashAlgorithm.pszObjId,
               (const BYTE *)si->HashAlgorithm.pszObjId - buf, si->EncryptedHash.cbData, si->EncryptedHash.pbData - buf);
        attrs("auth", &si->AuthAttrs, buf);
        attrs("unauth", &si->UnauthAttrs, buf);
        cb = 0;
        ok = CryptMsgGetParam(msg, CMSG_SIGNER_CERT_INFO_PARAM, 0, NULL, &cb);
        printf("certinfo size ok=%d cb=%lu\n", ok, cb);
        LocalFree(buf);
    }
    WINTRUST_FILE_INFO file = {sizeof file};
    file.pcwszFilePath = path;
    WINTRUST_DATA data = {sizeof data};
    data.dwUIChoice = WTD_UI_NONE;
    data.fdwRevocationChecks = WTD_REVOKE_NONE;
    data.dwUnionChoice = WTD_CHOICE_FILE;
    data.pFile = &file;
    data.dwStateAction = WTD_STATEACTION_VERIFY;
    GUID action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    LONG r = WinVerifyTrust(NULL, &action, &data);
    printf("verify r=0x%lx state=%d\n", r, data.hWVTStateData != NULL);
    CRYPT_PROVIDER_DATA *pd = WTHelperProvDataFromStateData(data.hWVTStateData);
    if (pd) {
        CRYPT_PROVIDER_SGNR *sg = WTHelperGetProvSignerFromChain(pd, 0, FALSE, 0);
        printf("provdata cb=%lu signers=%lu signer=%d\n", pd->cbStruct, pd->csSigners, sg != NULL);
        if (sg) {
            printf("signer cb=%lu certs=%lu\n", sg->cbStruct, sg->csCertChain);
            for (DWORD i = 0; i < sg->csCertChain; i++) {
                CRYPT_PROVIDER_CERT *c = WTHelperGetProvCertFromChain(sg, i);
                printf("  cert[%lu] cb=%lu at=%Id\n", i, c ? c->cbStruct : 0, c ? (BYTE *)c - (BYTE *)sg->pasCertChain : -1);
            }
        }
    }
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    WinVerifyTrust(NULL, &action, &data);
    printf("done\n");
    return 0;
}
