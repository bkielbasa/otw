/* BCRYPT's ECDSA (#2867, Inno Setup's signatures): providers, key pairs,
 * blobs, properties, BCryptSignHash and BCryptVerifySignature, their sizes
 * and statuses. Keys are imported from fixed private numbers (X and Y zero),
 * so a replay can verify the signatures printed here.
 * cl /nologo /W3 ecdsa2867.c bcrypt.lib */
#include <windows.h>
#include <bcrypt.h>
#include <stdio.h>
#include <string.h>

static BYTE hash[128];

static void hex(const BYTE *p, ULONG n)
{
    ULONG i;
    for (i = 0; i < n; i++)
        printf("%02x", p[i]);
}

static void st(const char *tag, NTSTATUS s)
{
    printf("%s st=%08lx\n", tag, (unsigned long)s);
}

static void prop(const char *tag, BCRYPT_HANDLE h, const WCHAR *name)
{
    BYTE b[512];
    ULONG cb = 0xdead;
    NTSTATUS s = BCryptGetProperty(h, name, b, sizeof b, &cb, 0);
    printf("prop %s %ls st=%08lx cb=%lx ", tag, name, (unsigned long)s, cb);
    if (!s && cb <= sizeof b)
        hex(b, cb);
    printf("\n");
}

static void props(const char *tag, BCRYPT_HANDLE h)
{
    static const WCHAR *names[] = { L"AlgorithmName", L"ECCCurveName", L"KeyLength", L"KeyStrength", L"KeyLengths", L"SignatureLength", L"PublicKeyLength", L"BlockLength", L"ObjectLength", L"PaddingSchemes" };
    int i;
    for (i = 0; i < (int)(sizeof names / sizeof *names); i++)
        prop(tag, h, names[i]);
}

static void export_key(const char *tag, BCRYPT_KEY_HANDLE k, const WCHAR *type)
{
    BYTE b[512];
    ULONG cb = 0xdead;
    NTSTATUS s = BCryptExportKey(k, NULL, type, b, sizeof b, &cb, 0);
    printf("export %s %ls st=%08lx cb=%lx ", tag, type, (unsigned long)s, cb);
    if (!s)
        hex(b, cb);
    printf("\n");
}

static BCRYPT_KEY_HANDLE import_key(const char *tag, BCRYPT_ALG_HANDLE a, const WCHAR *type, ULONG magic, ULONG n, const BYTE *xyd, ULONG parts)
{
    BYTE b[256];
    BCRYPT_KEY_HANDLE k = NULL;
    NTSTATUS s;
    memset(b, 0, sizeof b);
    ((ULONG *)b)[0] = magic;
    ((ULONG *)b)[1] = n;
    memcpy(b + 8, xyd, n * parts);
    s = BCryptImportKeyPair(a, NULL, type, &k, b, 8 + n * parts, 0);
    printf("import %s magic=%08lx st=%08lx\n", tag, magic, (unsigned long)s);
    return s ? NULL : k;
}

static ULONG sign(const char *tag, BCRYPT_KEY_HANDLE k, ULONG cbhash, BYTE *out, ULONG room, void *pad, ULONG flags)
{
    ULONG cb = 0xdead;
    NTSTATUS s = BCryptSignHash(k, pad, hash, cbhash, out, room, &cb, flags);
    printf("sign %s hash=%lu room=%lu flags=%lx st=%08lx cb=%lx ", tag, cbhash, room, flags, (unsigned long)s, cb);
    if (!s && out)
        hex(out, cb);
    printf("\n");
    return s ? 0 : cb;
}

static void verify(const char *tag, BCRYPT_KEY_HANDLE k, ULONG cbhash, BYTE *sig, ULONG cbsig, void *pad, ULONG flags)
{
    NTSTATUS s = BCryptVerifySignature(k, pad, hash, cbhash, sig, cbsig, flags);
    printf("verify %s hash=%lu sig=%lu flags=%lx st=%08lx\n", tag, cbhash, cbsig, flags, (unsigned long)s);
}

static void curve(const char *name, const WCHAR *alg, ULONG bits, ULONG pubmagic, ULONG privmagic, ULONG ecdhpub, ULONG ecdhpriv)
{
    static const ULONG lengths[] = { 0, 1, 16, 20, 28, 32, 48, 64, 66, 100, 128 };
    BCRYPT_ALG_HANDLE a = NULL, dh = NULL;
    BCRYPT_KEY_HANDLE g = NULL, priv, pub;
    BYTE d[256], xy[256], sig[256], sig2[256], blob[512];
    ULONG n = (bits + 7) / 8, cb, sn = 0, i;
    WCHAR dhname[32];

    printf("curve %s\n", name);
    st("open", BCryptOpenAlgorithmProvider(&a, alg, NULL, 0));
    props("alg", a);
    st("generate", BCryptGenerateKeyPair(a, &g, bits, 0));
    props("unfinished", g);
    export_key("unfinished", g, BCRYPT_ECCPUBLIC_BLOB);
    sign("unfinished", g, 32, sig, sizeof sig, NULL, 0);
    verify("unfinished", g, 32, sig, 2 * n, NULL, 0);
    st("finalize", BCryptFinalizeKeyPair(g, 0));
    props("key", g);
    st("generate0", BCryptGenerateKeyPair(a, &pub, 0, 0));
    st("generatebad", BCryptGenerateKeyPair(a, &pub, bits - 1, 0));
    sn = sign("generated", g, 32, sig, sizeof sig, NULL, 0);
    sign("generated again", g, 32, sig2, sizeof sig2, NULL, 0);
    printf("same_twice %d\n", !memcmp(sig, sig2, sn));
    verify("generated", g, 32, sig, sn, NULL, 0);

    memset(d, 0, sizeof d);
    for (i = 0; i < n; i++)
        d[2 * n + i] = (BYTE)(i + 1);
    d[2 * n] = 0;
    priv = import_key("private", a, BCRYPT_ECCPRIVATE_BLOB, privmagic, n, d, 3);
    export_key("fixed", priv, BCRYPT_ECCPUBLIC_BLOB);
    export_key("fixed", priv, BCRYPT_ECCPRIVATE_BLOB);
    cb = 0;
    BCryptExportKey(priv, NULL, BCRYPT_ECCPUBLIC_BLOB, blob, sizeof blob, &cb, 0);
    memcpy(xy, blob + 8, 2 * n);
    pub = import_key("public", a, BCRYPT_ECCPUBLIC_BLOB, pubmagic, n, xy, 2);
    for (i = 0; i < sizeof lengths / sizeof *lengths; i++) {
        sn = sign("fixed", priv, lengths[i], sig, sizeof sig, NULL, 0);
        if (sn) {
            verify("public", pub, lengths[i], sig, sn, NULL, 0);
            verify("private", priv, lengths[i], sig, sn, NULL, 0);
        }
    }
    sn = sign("query", priv, 32, NULL, 0, NULL, 0);
    sign("query99", priv, 32, NULL, 99, NULL, 0);
    sign("short", priv, 32, sig, 2 * n - 1, NULL, 0);
    sign("exact", priv, 32, sig, 2 * n, NULL, 0);
    sign("flag1", priv, 32, sig2, sizeof sig2, NULL, 1);
    sign("flag2", priv, 32, sig2, sizeof sig2, NULL, 2);
    sign("flag8", priv, 32, sig2, sizeof sig2, NULL, 8);
    {
        BCRYPT_PKCS1_PADDING_INFO info;
        info.pszAlgId = BCRYPT_SHA256_ALGORITHM;
        sign("padinfo", priv, 32, sig2, sizeof sig2, &info, 0);
        sign("padinfo2", priv, 32, sig2, sizeof sig2, &info, 2);
    }
    sign("public", pub, 32, sig2, sizeof sig2, NULL, 0);
    sign("public query", pub, 32, NULL, 0, NULL, 0);
    st("sign nullpcb", BCryptSignHash(priv, NULL, hash, 32, sig2, sizeof sig2, NULL, 0));
    st("sign nullhash", BCryptSignHash(priv, NULL, NULL, 32, sig2, sizeof sig2, &cb, 0));
    st("verify nullhash", BCryptVerifySignature(pub, NULL, NULL, 32, sig, 2 * n, 0));
    st("verify nullsig", BCryptVerifySignature(pub, NULL, hash, 32, NULL, 2 * n, 0));
    verify("short", pub, 32, sig, 2 * n - 1, NULL, 0);
    verify("long", pub, 32, sig, 2 * n + 1, NULL, 0);
    verify("zero", pub, 32, sig, 0, NULL, 0);
    verify("flag1", pub, 32, sig, 2 * n, NULL, 1);
    verify("flag2", pub, 32, sig, 2 * n, NULL, 2);
    verify("flag8", pub, 32, sig, 2 * n, NULL, 8);
    verify("otherlen", pub, 20, sig, 2 * n, NULL, 0);
    memcpy(sig2, sig, 2 * n);
    sig2[2 * n - 1] ^= 1;
    verify("tampered", pub, 32, sig2, 2 * n, NULL, 0);
    memset(sig2, 0, 2 * n);
    verify("zeros", pub, 32, sig2, 2 * n, NULL, 0);
    memset(sig2, 0xff, 2 * n);
    verify("ones", pub, 32, sig2, 2 * n, NULL, 0);

    import_key("ecdh magic public", a, BCRYPT_ECCPUBLIC_BLOB, ecdhpub, n, xy, 2);
    import_key("generic magic public", a, BCRYPT_ECCPUBLIC_BLOB, 0x50444345, n, xy, 2);
    memcpy(d, xy, 2 * n);
    import_key("ecdh magic private", a, BCRYPT_ECCPRIVATE_BLOB, ecdhpriv, n, d, 3);
    wsprintfW(dhname, L"ECDH_P%lu", bits);
    BCryptOpenAlgorithmProvider(&dh, dhname, NULL, 0);
    import_key("ecdsa magic on ecdh", dh, BCRYPT_ECCPUBLIC_BLOB, pubmagic, n, xy, 2);
    {
        BCRYPT_SECRET_HANDLE secret = NULL;
        st("agree with ecdsa keys", BCryptSecretAgreement(priv, pub, &secret, 0));
    }
    cb = 0;
    st("encrypt", BCryptEncrypt(priv, hash, 32, NULL, NULL, 0, sig2, sizeof sig2, &cb, 0));
    st("destroy", BCryptDestroyKey(priv));
    st("close", BCryptCloseAlgorithmProvider(a, 0));
}

int main(void)
{
    static const ULONG pseudo[] = { (ULONG)(ULONG_PTR)BCRYPT_ECDSA_P256_ALG_HANDLE, (ULONG)(ULONG_PTR)BCRYPT_ECDSA_P384_ALG_HANDLE,
        (ULONG)(ULONG_PTR)BCRYPT_ECDSA_P521_ALG_HANDLE, (ULONG)(ULONG_PTR)BCRYPT_ECDSA_ALG_HANDLE };
    static const WCHAR *names[] = { L"ECDSA_P256", L"ECDSA_P384", L"ECDSA_P521", L"ECDSA", L"ecdsa_p256", L"Ecdsa", L"ECDSA_P192" };
    BCRYPT_ALG_HANDLE a;
    BCRYPT_KEY_HANDLE k;
    int i;
    for (i = 0; i < 128; i++)
        hash[i] = (BYTE)(0xA0 + i);
    printf("bits %d\n", (int)sizeof(void *) * 8);
    for (i = 0; i < 7; i++) {
        a = NULL;
        printf("name %ls ", names[i]);
        st("open", BCryptOpenAlgorithmProvider(&a, names[i], NULL, 0));
    }
    for (i = 0; i < 4; i++) {
        printf("pseudo %lx\n", pseudo[i]);
        props("pseudo", (BCRYPT_HANDLE)(ULONG_PTR)pseudo[i]);
        k = NULL;
        st("pseudo generate", BCryptGenerateKeyPair((BCRYPT_ALG_HANDLE)(ULONG_PTR)pseudo[i], &k, i == 1 ? 384 : i == 2 ? 521 : 256, 0));
        if (k) {
            st("pseudo finalize", BCryptFinalizeKeyPair(k, 0));
            prop("pseudo key", k, L"AlgorithmName");
        }
    }
    st("flags open", BCryptOpenAlgorithmProvider(&a, L"ECDSA_P256", NULL, 8));
    a = NULL;
    BCryptOpenAlgorithmProvider(&a, L"ECDSA", NULL, 0);
    printf("generic\n");
    props("generic", a);
    k = NULL;
    st("generic generate", BCryptGenerateKeyPair(a, &k, 256, 0));
    st("generic generate0", BCryptGenerateKeyPair(a, &k, 0, 0));
    st("generic finalize", BCryptFinalizeKeyPair(k, 0));
    st("generic set curve", BCryptSetProperty(k, BCRYPT_ECC_CURVE_NAME, (PUCHAR)BCRYPT_ECC_CURVE_NISTP256, sizeof(BCRYPT_ECC_CURVE_NISTP256), 0));
    st("generic finalize", BCryptFinalizeKeyPair(k, 0));
    props("generic key", k);
    export_key("generic", k, BCRYPT_ECCPUBLIC_BLOB);
    {
        BYTE sig[256];
        ULONG n = sign("generic", k, 32, sig, sizeof sig, NULL, 0);
        verify("generic", k, 32, sig, n, NULL, 0);
    }
    curve("P256", L"ECDSA_P256", 256, 0x31534345, 0x32534345, 0x314B4345, 0x324B4345);
    curve("P384", L"ECDSA_P384", 384, 0x33534345, 0x34534345, 0x334B4345, 0x344B4345);
    curve("P521", L"ECDSA_P521", 521, 0x35534345, 0x36534345, 0x354B4345, 0x364B4345);
    printf("done\n");
    return 0;
}
