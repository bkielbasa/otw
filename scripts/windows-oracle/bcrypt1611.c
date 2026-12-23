/* BCRYPT's symmetric side as the .NET runtime uses it (#1611): the
 * algorithm pseudo-handles, the properties of the cipher providers and
 * keys (sizes, a NULL or short buffer), BCryptSetProperty's chaining
 * modes and message block lengths, BCryptGenerateSymmetricKey's key
 * sizes, BCryptEncrypt/BCryptDecrypt in ECB, CBC, CFB (padding, size
 * queries, a short buffer, the IV after a call, a NULL IV), GCM and CCM
 * (BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO, its layout, chained calls, a
 * wrong tag), BCryptExportKey/ImportKey, BCryptDuplicateKey, DES, 3DES,
 * RC2 and RC4, HMAC (BCryptHash/BCryptCreateHash with a secret) and the
 * KDFs (PBKDF2, HKDF, SP800-108 counter mode with HMAC). Rounds i and j
 * (#1638): AES-CMAC and AES-GMAC hash objects, the AES key wrap blob,
 * DESX, XTS-AES and the TLS1_1/TLS1_2, SP800-56A concat and CAPI KDFs.
 * Round k (#1701): ECDH and DH key pairs, their blobs, BCryptSecretAgreement
 * and BCryptDeriveKey's KDFs.
 *
 * Built 32- and 64-bit: cl /nologo /W3 bcrypt1611.c bcrypt.lib
 * Every line: a tag, st=NTSTATUS, cb=the ULONG written (0xdead: none),
 * then the bytes in hex.
 */
#define _CRT_SECURE_NO_WARNINGS
#define _WIN32_WINNT 0x0A00
#define NTDDI_VERSION 0x0A00000C
#include <windows.h>
#include <bcrypt.h>
#ifndef NT_SUCCESS
#define NT_SUCCESS(s) (((NTSTATUS)(s)) >= 0)
#endif
#include <stdio.h>
#include <stddef.h>
#include <string.h>

typedef NTSTATUS (WINAPI *crypt_fn)(BCRYPT_KEY_HANDLE, PUCHAR, ULONG, VOID *, PUCHAR, ULONG, PUCHAR, ULONG, ULONG *, ULONG);

static void hex(const UCHAR *p, ULONG n)
{
    ULONG i;
    for (i = 0; i < n; i++)
        printf("%02x", p[i]);
}

static ULONG unhex(const char *s, UCHAR *out)
{
    ULONG n = 0;
    while (s[0] && s[1]) {
        unsigned v;
        sscanf(s, "%2x", &v);
        out[n++] = (UCHAR)v;
        s += 2;
    }
    return n;
}

static void prop1(const char *who, BCRYPT_HANDLE h, LPCWSTR name)
{
    UCHAR buf[512];
    ULONG cb = 0xdead, cb2 = 0xdead;
    NTSTATUS st;
    __try {
        st = BCryptGetProperty(h, name, NULL, 0, &cb, 0);
    } __except (1) {
        printf("prop %s %ls fault\n", who, name);
        return;
    }
    printf("prop %s %ls null st=0x%08lx cb=0x%lx", who, name, (unsigned long)st, cb);
    memset(buf, 0xcc, sizeof buf);
    cb = 0xdead;
    __try {
        st = BCryptGetProperty(h, name, buf, sizeof buf, &cb, 0);
        printf(" full st=0x%08lx cb=0x%lx", (unsigned long)st, cb);
        if (NT_SUCCESS(st) && cb <= sizeof buf) {
            printf(" data=");
            hex(buf, cb);
            if (cb > 0) {
                st = BCryptGetProperty(h, name, buf, cb - 1, &cb2, 0);
                printf(" small st=0x%08lx cb=0x%lx", (unsigned long)st, cb2);
            }
        }
    } __except (1) {
        printf(" fault");
    }
    printf("\n");
}

static void props(const char *who, BCRYPT_HANDLE h)
{
    static LPCWSTR names[] = {L"ObjectLength", L"BlockLength", L"ChainingMode", L"KeyLengths", L"KeyLength",
                              L"AuthTagLength", L"MessageBlockLength", L"AlgorithmName", L"KeyStrength",
                              L"BlockSizeList", L"PaddingSchemes", L"EffectiveKeyLength", L"HashDigestLength",
                              L"HashBlockLength", L"KeyObjectLength", L"DHParameters", L"Bogus"};
    int i;
    for (i = 0; i < sizeof names / sizeof names[0]; i++)
        prop1(who, h, names[i]);
}

static BCRYPT_KEY_HANDLE mk(const char *tag, BCRYPT_ALG_HANDLE a, const char *keyhex)
{
    UCHAR key[512];
    ULONG n = unhex(keyhex, key);
    BCRYPT_KEY_HANDLE k = NULL;
    NTSTATUS st;
    __try {
        st = BCryptGenerateSymmetricKey(a, &k, NULL, 0, key, n, 0);
    } __except (1) {
        printf("key %s fault\n", tag);
        return NULL;
    }
    printf("key %s len=%lu st=0x%08lx\n", tag, n, (unsigned long)st);
    return NT_SUCCESS(st) ? k : NULL;
}

/* out: the capacity, or -1 for a NULL output. iv: hex, or NULL. */
static void run(const char *tag, crypt_fn fn, BCRYPT_KEY_HANDLE k, const char *inhex, void *pad, const char *ivhex,
                long cap, ULONG flags)
{
    UCHAR in[512], out[512], iv[64];
    ULONG n = unhex(inhex, in), ivn = ivhex ? unhex(ivhex, iv) : 0, cb = 0xdead;
    NTSTATUS st;
    if (!k) {
        printf("%s nokey\n", tag);
        return;
    }
    memset(out, 0xcc, sizeof out);
    __try {
        st = fn(k, n ? in : NULL, n, pad, ivhex ? iv : NULL, ivn, cap < 0 ? NULL : out, cap < 0 ? 0 : (ULONG)cap, &cb, flags);
    } __except (1) {
        printf("%s fault\n", tag);
        return;
    }
    printf("%s st=0x%08lx cb=0x%lx", tag, (unsigned long)st, cb);
    if (cap >= 0) {
        printf(" out=");
        hex(out, NT_SUCCESS(st) && cb <= (ULONG)cap ? cb : (cap < 48 ? (ULONG)cap : 48));
    }
    if (ivhex) {
        printf(" iv=");
        hex(iv, ivn);
    }
    printf("\n");
}

static void setp(const char *tag, BCRYPT_HANDLE h, LPCWSTR name, const void *value, ULONG n)
{
    NTSTATUS st;
    __try {
        st = BCryptSetProperty(h, name, (PUCHAR)value, n, 0);
    } __except (1) {
        printf("set %s fault\n", tag);
        return;
    }
    printf("set %s st=0x%08lx\n", tag, (unsigned long)st);
}

static void setmode(const char *tag, BCRYPT_HANDLE h, LPCWSTR mode, int with_nul)
{
    setp(tag, h, BCRYPT_CHAINING_MODE, mode, (ULONG)(wcslen(mode) + (with_nul ? 1 : 0)) * 2);
}

static void handles(void)
{
#define H(x) printf("handle %s 0x%llx\n", #x, (unsigned long long)(ULONG_PTR)BCRYPT_##x##_ALG_HANDLE)
    H(MD5); H(SHA1); H(SHA256); H(SHA384); H(SHA512); H(RC4); H(RNG); H(HMAC_MD5); H(HMAC_SHA1);
    H(HMAC_SHA256); H(HMAC_SHA384); H(HMAC_SHA512); H(AES_CMAC); H(AES_GMAC);
    H(3DES_CBC); H(3DES_ECB); H(3DES_CFB); H(3DES_112_CBC); H(3DES_112_ECB); H(3DES_112_CFB);
    H(AES_CBC); H(AES_ECB); H(AES_CFB); H(AES_CCM); H(AES_GCM); H(DES_CBC); H(DES_ECB); H(DES_CFB);
    H(RC2_CBC); H(RC2_ECB); H(RC2_CFB); H(SP800108_CTR_HMAC); H(SP80056A_CONCAT); H(PBKDF2);
    H(CAPI_KDF); H(TLS1_1_KDF); H(TLS1_2_KDF); H(XTS_AES); H(HKDF); H(CHACHA20_POLY1305);
#undef H
}

static void layouts(void)
{
    printf("layout auth size=%u cbSize=%u ver=%u nonce=%u cbNonce=%u aad=%u cbAad=%u tag=%u cbTag=%u mac=%u cbMac=%u "
           "cbAAD=%u cbData=%u flags=%u ver_value=%u\n",
           (unsigned)sizeof(BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO),
           (unsigned)offsetof(BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO, cbSize),
           (unsigned)offsetof(BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO, dwInfoVersion),
           (unsigned)offsetof(BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO, pbNonce),
           (unsigned)offsetof(BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO, cbNonce),
           (unsigned)offsetof(BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO, pbAuthData),
           (unsigned)offsetof(BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO, cbAuthData),
           (unsigned)offsetof(BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO, pbTag),
           (unsigned)offsetof(BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO, cbTag),
           (unsigned)offsetof(BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO, pbMacContext),
           (unsigned)offsetof(BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO, cbMacContext),
           (unsigned)offsetof(BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO, cbAAD),
           (unsigned)offsetof(BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO, cbData),
           (unsigned)offsetof(BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO, dwFlags),
           (unsigned)BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO_VERSION);
    printf("layout buffer size=%u cb=%u type=%u pv=%u desc=%u ver=%u count=%u buffers=%u\n", (unsigned)sizeof(BCryptBuffer),
           (unsigned)offsetof(BCryptBuffer, cbBuffer), (unsigned)offsetof(BCryptBuffer, BufferType),
           (unsigned)offsetof(BCryptBuffer, pvBuffer), (unsigned)sizeof(BCryptBufferDesc),
           (unsigned)offsetof(BCryptBufferDesc, ulVersion), (unsigned)offsetof(BCryptBufferDesc, cBuffers),
           (unsigned)offsetof(BCryptBufferDesc, pBuffers));
    printf("layout kdbh size=%u magic=0x%lx ver=%lu\n", (unsigned)sizeof(BCRYPT_KEY_DATA_BLOB_HEADER),
           (unsigned long)BCRYPT_KEY_DATA_BLOB_MAGIC, (unsigned long)BCRYPT_KEY_DATA_BLOB_VERSION1);
    printf("const KDF_HASH_ALGORITHM=%d KDF_SALT=%d KDF_ITERATION_COUNT=%d KDF_LABEL=%d KDF_CONTEXT=%d KDF_HKDF_INFO=%d "
           "KDF_SECRET_PREPEND=%d KDF_GENERIC_PARAMETER=%d\n",
           KDF_HASH_ALGORITHM, KDF_SALT, KDF_ITERATION_COUNT, KDF_LABEL, KDF_CONTEXT, KDF_HKDF_INFO, KDF_SECRET_PREPEND,
           KDF_GENERIC_PARAMETER);
}

/* The AES modes on a provider opened by name and on the pseudo-handles. */
static void aes_basic(void)
{
    BCRYPT_ALG_HANDLE aes = NULL;
    BCRYPT_KEY_HANDLE k;
    NTSTATUS st = BCryptOpenAlgorithmProvider(&aes, BCRYPT_AES_ALGORITHM, NULL, 0);
    UCHAR obj[2048];
    ULONG one = 1, sixteen = 16, eight = 8, two = 2, zero = 0;
    printf("open AES st=0x%08lx\n", (unsigned long)st);
    props("AES", aes);
    props("AES_GCM_H", BCRYPT_AES_GCM_ALG_HANDLE);
    props("AES_CFB_H", BCRYPT_AES_CFB_ALG_HANDLE);

    setmode("prov ECB", aes, BCRYPT_CHAIN_MODE_ECB, 1);
    prop1("AES-afterECB", aes, L"ChainingMode");
    setmode("prov CBC nonul", aes, BCRYPT_CHAIN_MODE_CBC, 0);
    prop1("AES-afterCBCnonul", aes, L"ChainingMode");
    setmode("prov CFB", aes, BCRYPT_CHAIN_MODE_CFB, 1);
    prop1("AES-afterCFB", aes, L"MessageBlockLength");
    setmode("prov GCM", aes, BCRYPT_CHAIN_MODE_GCM, 1);
    prop1("AES-afterGCM", aes, L"AuthTagLength");
    prop1("AES-afterGCM", aes, L"MessageBlockLength");
    setmode("prov CCM", aes, BCRYPT_CHAIN_MODE_CCM, 1);
    prop1("AES-afterCCM", aes, L"AuthTagLength");
    setmode("prov NA", aes, BCRYPT_CHAIN_MODE_NA, 1);
    setmode("prov bogus", aes, L"ChainingModeXYZ", 1);
    setmode("prov lower", aes, L"chainingmodecbc", 1);
    setmode("pseudo CBC", BCRYPT_AES_CBC_ALG_HANDLE, BCRYPT_CHAIN_MODE_ECB, 1);
    setp("prov MBL1", aes, BCRYPT_MESSAGE_BLOCK_LENGTH, &one, 4);
    setp("prov KeyLength", aes, BCRYPT_KEY_LENGTH, &sixteen, 4);
    setmode("prov CBC", aes, BCRYPT_CHAIN_MODE_CBC, 1);

    /* Key sizes. */
    k = mk("aes0", aes, "");
    k = mk("aes15", aes, "000102030405060708090a0b0c0d0e");
    k = mk("aes24", aes, "000102030405060708090a0b0c0d0e0f1011121314151617");
    if (k) BCryptDestroyKey(k);
    k = mk("aes33", aes, "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20");
    k = mk("aes64", aes, "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
    if (k) BCryptDestroyKey(k);
    {
        UCHAR key[16] = {0};
        BCRYPT_KEY_HANDLE kk = NULL;
        st = BCryptGenerateSymmetricKey(aes, &kk, obj, 10, key, 16, 0);
        printf("key objsmall st=0x%08lx\n", (unsigned long)st);
        if (NT_SUCCESS(st)) BCryptDestroyKey(kk);
        kk = NULL;
        st = BCryptGenerateSymmetricKey(aes, &kk, obj, sizeof obj, key, 16, 0);
        printf("key objbig st=0x%08lx\n", (unsigned long)st);
        if (NT_SUCCESS(st)) BCryptDestroyKey(kk);
        kk = NULL;
        st = BCryptGenerateSymmetricKey(aes, &kk, NULL, 0, key, 16, 1);
        printf("key flags1 st=0x%08lx\n", (unsigned long)st);
        if (NT_SUCCESS(st)) BCryptDestroyKey(kk);
        st = BCryptGenerateSymmetricKey(BCRYPT_AES_CBC_ALG_HANDLE, &kk, obj, 10, key, 16, 0);
        printf("key pseudo objsmall st=0x%08lx\n", (unsigned long)st);
        if (NT_SUCCESS(st)) BCryptDestroyKey(kk);
    }

    /* CBC on the provider (its mode now CBC). */
    k = mk("aescbc", aes, "000102030405060708090a0b0c0d0e0f");
    props("AESkeyCBC", k);
    run("cbc enc32", BCryptEncrypt, k, "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff", NULL,
        "0f0e0d0c0b0a09080706050403020100", 512, 0);
    run("cbc enc16a", BCryptEncrypt, k, "00112233445566778899aabbccddeeff", NULL, "0f0e0d0c0b0a09080706050403020100", 512, 0);
    run("cbc enc15", BCryptEncrypt, k, "00112233445566778899aabbccddee", NULL, "0f0e0d0c0b0a09080706050403020100", 512, 0);
    run("cbc enc15pad", BCryptEncrypt, k, "00112233445566778899aabbccddee", NULL, "0f0e0d0c0b0a09080706050403020100", 512,
        BCRYPT_BLOCK_PADDING);
    run("cbc enc16pad", BCryptEncrypt, k, "00112233445566778899aabbccddeeff", NULL, "0f0e0d0c0b0a09080706050403020100", 512,
        BCRYPT_BLOCK_PADDING);
    run("cbc enc0pad", BCryptEncrypt, k, "", NULL, "0f0e0d0c0b0a09080706050403020100", 512, BCRYPT_BLOCK_PADDING);
    run("cbc enc0", BCryptEncrypt, k, "", NULL, "0f0e0d0c0b0a09080706050403020100", 512, 0);
    run("cbc q15", BCryptEncrypt, k, "00112233445566778899aabbccddee", NULL, "0f0e0d0c0b0a09080706050403020100", -1, 0);
    run("cbc q15pad", BCryptEncrypt, k, "00112233445566778899aabbccddee", NULL, "0f0e0d0c0b0a09080706050403020100", -1,
        BCRYPT_BLOCK_PADDING);
    run("cbc q16pad", BCryptEncrypt, k, "00112233445566778899aabbccddeeff", NULL, "0f0e0d0c0b0a09080706050403020100", -1,
        BCRYPT_BLOCK_PADDING);
    run("cbc q32", BCryptEncrypt, k, "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff", NULL,
        "0f0e0d0c0b0a09080706050403020100", -1, 0);
    run("cbc small", BCryptEncrypt, k, "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff", NULL,
        "0f0e0d0c0b0a09080706050403020100", 16, 0);
    run("cbc smallpad", BCryptEncrypt, k, "00112233445566778899aabbccddeeff", NULL, "0f0e0d0c0b0a09080706050403020100", 16,
        BCRYPT_BLOCK_PADDING);
    run("cbc nulliv", BCryptEncrypt, k, "00112233445566778899aabbccddeeff", NULL, NULL, 512, 0);
    run("cbc iv15", BCryptEncrypt, k, "00112233445566778899aabbccddeeff", NULL, "0f0e0d0c0b0a090807060504030201", 512, 0);
    run("cbc iv32", BCryptEncrypt, k, "00112233445566778899aabbccddeeff", NULL,
        "0f0e0d0c0b0a090807060504030201000f0e0d0c0b0a09080706050403020100", 512, 0);
    run("cbc flags", BCryptEncrypt, k, "00112233445566778899aabbccddeeff", NULL, "0f0e0d0c0b0a09080706050403020100", 512, 0x10);
    {
        /* The ciphertext of enc16pad decrypted (the plaintext's 16 bytes and a block of padding). */
        UCHAR in[64], out[64], iv[16];
        ULONG cb = 0xdead, n;
        unhex("0f0e0d0c0b0a09080706050403020100", iv);
        unhex("00112233445566778899aabbccddeeff", in);
        st = BCryptEncrypt(k, in, 16, NULL, iv, 16, out, 64, &cb, BCRYPT_BLOCK_PADDING);
        n = cb;
        printf("cbc encpad st=0x%08lx cb=0x%lx out=", (unsigned long)st, cb);
        hex(out, n);
        printf("\n");
        {
            char buf[200];
            ULONG i;
            for (i = 0; i < n; i++) sprintf(buf + 2 * i, "%02x", out[i]);
            run("cbc decpad", BCryptDecrypt, k, buf, NULL, "0f0e0d0c0b0a09080706050403020100", 512, BCRYPT_BLOCK_PADDING);
            run("cbc decpad q", BCryptDecrypt, k, buf, NULL, "0f0e0d0c0b0a09080706050403020100", -1, BCRYPT_BLOCK_PADDING);
            run("cbc decpad small16", BCryptDecrypt, k, buf, NULL, "0f0e0d0c0b0a09080706050403020100", 16, BCRYPT_BLOCK_PADDING);
            run("cbc decpad small31", BCryptDecrypt, k, buf, NULL, "0f0e0d0c0b0a09080706050403020100", 31, BCRYPT_BLOCK_PADDING);
            run("cbc decnopad", BCryptDecrypt, k, buf, NULL, "0f0e0d0c0b0a09080706050403020100", 512, 0);
            buf[2 * n - 1] ^= 1;
            run("cbc decbadpad", BCryptDecrypt, k, buf, NULL, "0f0e0d0c0b0a09080706050403020100", 512, BCRYPT_BLOCK_PADDING);
        }
        /* A last block of plaintext 0x00 (padding byte 0) and of 0x11 (over 16). */
        run("cbc dec15", BCryptDecrypt, k, "00112233445566778899aabbccddee", NULL, "0f0e0d0c0b0a09080706050403020100", 512, 0);
        run("cbc dec0pad", BCryptDecrypt, k, "", NULL, "0f0e0d0c0b0a09080706050403020100", 512, BCRYPT_BLOCK_PADDING);
    }
    {
        /* Padding bytes 0x00 and 0x11, made by encrypting them without padding. */
        UCHAR in[16], out[16], iv[16];
        ULONG cb, i;
        char buf[40];
        memset(in, 0x00, 16);
        unhex("0f0e0d0c0b0a09080706050403020100", iv);
        BCryptEncrypt(k, in, 16, NULL, iv, 16, out, 16, &cb, 0);
        for (i = 0; i < 16; i++) sprintf(buf + 2 * i, "%02x", out[i]);
        run("cbc decpad00", BCryptDecrypt, k, buf, NULL, "0f0e0d0c0b0a09080706050403020100", 512, BCRYPT_BLOCK_PADDING);
        memset(in, 0x11, 16);
        unhex("0f0e0d0c0b0a09080706050403020100", iv);
        BCryptEncrypt(k, in, 16, NULL, iv, 16, out, 16, &cb, 0);
        for (i = 0; i < 16; i++) sprintf(buf + 2 * i, "%02x", out[i]);
        run("cbc decpad11", BCryptDecrypt, k, buf, NULL, "0f0e0d0c0b0a09080706050403020100", 512, BCRYPT_BLOCK_PADDING);
        memset(in, 0x01, 16);
        in[14] = 0x02;
        unhex("0f0e0d0c0b0a09080706050403020100", iv);
        BCryptEncrypt(k, in, 16, NULL, iv, 16, out, 16, &cb, 0);
        for (i = 0; i < 16; i++) sprintf(buf + 2 * i, "%02x", out[i]);
        run("cbc decpad0201", BCryptDecrypt, k, buf, NULL, "0f0e0d0c0b0a09080706050403020100", 512, BCRYPT_BLOCK_PADDING);
        memset(in, 0x02, 16);
        in[14] = 0x01;
        unhex("0f0e0d0c0b0a09080706050403020100", iv);
        BCryptEncrypt(k, in, 16, NULL, iv, 16, out, 16, &cb, 0);
        for (i = 0; i < 16; i++) sprintf(buf + 2 * i, "%02x", out[i]);
        run("cbc decpad0102", BCryptDecrypt, k, buf, NULL, "0f0e0d0c0b0a09080706050403020100", 512, BCRYPT_BLOCK_PADDING);
    }
    /* The mode set on the key, and a key's message block length. */
    setmode("key ECB", k, BCRYPT_CHAIN_MODE_ECB, 1);
    prop1("AESkey-afterECB", k, L"ChainingMode");
    run("keyecb enc16", BCryptEncrypt, k, "00112233445566778899aabbccddeeff", NULL, NULL, 512, 0);
    run("keyecb enc16iv", BCryptEncrypt, k, "00112233445566778899aabbccddeeff", NULL, "0f0e0d0c0b0a09080706050403020100", 512, 0);
    run("keyecb enc15pad", BCryptEncrypt, k, "00112233445566778899aabbccddee", NULL, NULL, 512, BCRYPT_BLOCK_PADDING);
    setp("key MBL1 ecb", k, BCRYPT_MESSAGE_BLOCK_LENGTH, &one, 4);
    setmode("key GCM", k, BCRYPT_CHAIN_MODE_GCM, 1);
    setmode("key CFB", k, BCRYPT_CHAIN_MODE_CFB, 1);
    prop1("AESkey-afterCFB", k, L"MessageBlockLength");
    run("keycfb enc17", BCryptEncrypt, k, "00112233445566778899aabbccddeeff00", NULL, "0f0e0d0c0b0a09080706050403020100", 512, 0);
    setp("key MBL16", k, BCRYPT_MESSAGE_BLOCK_LENGTH, &sixteen, 4);
    prop1("AESkey-afterMBL16", k, L"MessageBlockLength");
    run("keycfb16 enc17", BCryptEncrypt, k, "00112233445566778899aabbccddeeff00", NULL, "0f0e0d0c0b0a09080706050403020100", 512, 0);
    run("keycfb16 enc32", BCryptEncrypt, k, "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff", NULL,
        "0f0e0d0c0b0a09080706050403020100", 512, 0);
    run("keycfb16 enc17pad", BCryptEncrypt, k, "00112233445566778899aabbccddeeff00", NULL, "0f0e0d0c0b0a09080706050403020100",
        512, BCRYPT_BLOCK_PADDING);
    setp("key MBL8", k, BCRYPT_MESSAGE_BLOCK_LENGTH, &eight, 4);
    setp("key MBL2", k, BCRYPT_MESSAGE_BLOCK_LENGTH, &two, 4);
    setp("key MBL0", k, BCRYPT_MESSAGE_BLOCK_LENGTH, &zero, 4);
    setp("key MBL1 2bytes", k, BCRYPT_MESSAGE_BLOCK_LENGTH, &one, 2);
    setp("key MBL1", k, BCRYPT_MESSAGE_BLOCK_LENGTH, &one, 4);
    run("keycfb8 enc17", BCryptEncrypt, k, "00112233445566778899aabbccddeeff00", NULL, "0f0e0d0c0b0a09080706050403020100", 512, 0);
    run("keycfb8 dec17", BCryptDecrypt, k, "00112233445566778899aabbccddeeff00", NULL, "0f0e0d0c0b0a09080706050403020100", 512, 0);
    run("keycfb8 enc17pad", BCryptEncrypt, k, "00112233445566778899aabbccddeeff00", NULL, "0f0e0d0c0b0a09080706050403020100",
        512, BCRYPT_BLOCK_PADDING);
    BCryptDestroyKey(k);

    /* The pseudo-handles. */
    k = mk("ecbh", BCRYPT_AES_ECB_ALG_HANDLE, "2b7e151628aed2a6abf7158809cf4f3c");
    run("ecbh enc", BCryptEncrypt, k, "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51", NULL, NULL, 512, 0);
    setp("ecbh MBL1", k, BCRYPT_MESSAGE_BLOCK_LENGTH, &one, 4);
    setmode("ecbh key CBC", k, BCRYPT_CHAIN_MODE_CBC, 1);
    if (k) BCryptDestroyKey(k);
    k = mk("cfbh", BCRYPT_AES_CFB_ALG_HANDLE, "2b7e151628aed2a6abf7158809cf4f3c");
    prop1("cfbhkey", k, L"MessageBlockLength");
    run("cfbh enc", BCryptEncrypt, k, "6bc1bee22e409f96e93d7e117393172aae2d", NULL, "000102030405060708090a0b0c0d0e0f", 512, 0);
    setp("cfbh MBL16", k, BCRYPT_MESSAGE_BLOCK_LENGTH, &sixteen, 4);
    run("cfbh16 enc", BCryptEncrypt, k, "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51", NULL,
        "000102030405060708090a0b0c0d0e0f", 512, 0);
    run("cfbh16 dec", BCryptDecrypt, k, "3b3fd92eb72dad20333449f8e83cfb4ac8a64537a0b3a93fcde3cdad9f1ce58b", NULL,
        "000102030405060708090a0b0c0d0e0f", 512, 0);
    if (k) BCryptDestroyKey(k);
    k = mk("cbch256", BCRYPT_AES_CBC_ALG_HANDLE, "603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4");
    run("cbch256 enc", BCryptEncrypt, k, "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51", NULL,
        "000102030405060708090a0b0c0d0e0f", 512, 0);
    /* Export, import, duplicate. */
    {
        UCHAR blob[512];
        ULONG cb = 0xdead;
        BCRYPT_KEY_HANDLE k2 = NULL;
        st = BCryptExportKey(k, NULL, BCRYPT_KEY_DATA_BLOB, NULL, 0, &cb, 0);
        printf("export kdb q st=0x%08lx cb=0x%lx\n", (unsigned long)st, cb);
        cb = 0xdead;
        st = BCryptExportKey(k, NULL, BCRYPT_KEY_DATA_BLOB, blob, 20, &cb, 0);
        printf("export kdb small st=0x%08lx cb=0x%lx\n", (unsigned long)st, cb);
        cb = 0xdead;
        st = BCryptExportKey(k, NULL, BCRYPT_KEY_DATA_BLOB, blob, sizeof blob, &cb, 0);
        printf("export kdb st=0x%08lx cb=0x%lx data=", (unsigned long)st, cb);
        hex(blob, NT_SUCCESS(st) ? cb : 0);
        printf("\n");
        cb = 0xdead;
        st = BCryptExportKey(k, NULL, BCRYPT_OPAQUE_KEY_BLOB, NULL, 0, &cb, 0);
        printf("export opaque q st=0x%08lx cb=0x%lx\n", (unsigned long)st, cb);
        cb = 0xdead;
        st = BCryptExportKey(k, NULL, L"Bogus", NULL, 0, &cb, 0);
        printf("export bogus st=0x%08lx cb=0x%lx\n", (unsigned long)st, cb);
        cb = 0xdead;
        st = BCryptExportKey(k, NULL, BCRYPT_AES_WRAP_KEY_BLOB, NULL, 0, &cb, 0);
        printf("export wrap nokey st=0x%08lx cb=0x%lx\n", (unsigned long)st, cb);
        {
            UCHAR kdb[64];
            ULONG n = unhex("4b44424d01000000100000002b7e151628aed2a6abf7158809cf4f3c", kdb);
            st = BCryptImportKey(BCRYPT_AES_ECB_ALG_HANDLE, NULL, BCRYPT_KEY_DATA_BLOB, &k2, NULL, 0, kdb, n, 0);
            printf("import kdb st=0x%08lx\n", (unsigned long)st);
            run("import kdb enc", BCryptEncrypt, NT_SUCCESS(st) ? k2 : NULL, "6bc1bee22e409f96e93d7e117393172a", NULL, NULL, 512, 0);
            if (NT_SUCCESS(st)) BCryptDestroyKey(k2);
            st = BCryptImportKey(BCRYPT_AES_ECB_ALG_HANDLE, NULL, BCRYPT_KEY_DATA_BLOB, &k2, NULL, 0, kdb, n - 1, 0);
            printf("import kdb short st=0x%08lx\n", (unsigned long)st);
            if (NT_SUCCESS(st)) BCryptDestroyKey(k2);
            kdb[4] = 2;
            st = BCryptImportKey(BCRYPT_AES_ECB_ALG_HANDLE, NULL, BCRYPT_KEY_DATA_BLOB, &k2, NULL, 0, kdb, n, 0);
            printf("import kdb ver2 st=0x%08lx\n", (unsigned long)st);
            if (NT_SUCCESS(st)) BCryptDestroyKey(k2);
            kdb[4] = 1;
            kdb[0] = 'X';
            st = BCryptImportKey(BCRYPT_AES_ECB_ALG_HANDLE, NULL, BCRYPT_KEY_DATA_BLOB, &k2, NULL, 0, kdb, n, 0);
            printf("import kdb magic st=0x%08lx\n", (unsigned long)st);
            if (NT_SUCCESS(st)) BCryptDestroyKey(k2);
            kdb[0] = 'K';
            kdb[8] = 15;
            st = BCryptImportKey(BCRYPT_AES_ECB_ALG_HANDLE, NULL, BCRYPT_KEY_DATA_BLOB, &k2, NULL, 0, kdb, n - 1, 0);
            printf("import kdb 15 st=0x%08lx\n", (unsigned long)st);
            if (NT_SUCCESS(st)) BCryptDestroyKey(k2);
            kdb[8] = 16;
            st = BCryptImportKey(BCRYPT_AES_ECB_ALG_HANDLE, NULL, BCRYPT_KEY_DATA_BLOB, &k2, NULL, 0, kdb, n + 4, 0);
            printf("import kdb long st=0x%08lx\n", (unsigned long)st);
            if (NT_SUCCESS(st)) BCryptDestroyKey(k2);
        }
        {
            UCHAR op[1024];
            ULONG on = 0;
            st = BCryptExportKey(k, NULL, BCRYPT_OPAQUE_KEY_BLOB, op, sizeof op, &on, 0);
            printf("export opaque st=0x%08lx cb=0x%lx\n", (unsigned long)st, on);
            st = BCryptImportKey(BCRYPT_AES_CBC_ALG_HANDLE, NULL, BCRYPT_OPAQUE_KEY_BLOB, &k2, NULL, 0, op, on, 0);
            printf("import opaque st=0x%08lx\n", (unsigned long)st);
            run("import opaque enc", BCryptEncrypt, NT_SUCCESS(st) ? k2 : NULL,
                "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51", NULL, "000102030405060708090a0b0c0d0e0f", 512, 0);
            if (NT_SUCCESS(st)) BCryptDestroyKey(k2);
        }
        k2 = NULL;
        st = BCryptDuplicateKey(k, &k2, NULL, 0, 0);
        printf("dup st=0x%08lx\n", (unsigned long)st);
        run("dup enc", BCryptEncrypt, NT_SUCCESS(st) ? k2 : NULL, "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51",
            NULL, "000102030405060708090a0b0c0d0e0f", 512, 0);
        if (NT_SUCCESS(st)) {
            st = BCryptDestroyKey(k2);
            printf("destroy dup st=0x%08lx\n", (unsigned long)st);
        }
        st = BCryptDuplicateKey(k, &k2, obj, 4, 0);
        printf("dup objsmall st=0x%08lx\n", (unsigned long)st);
    }
    st = BCryptDestroyKey(k);
    printf("destroy st=0x%08lx\n", (unsigned long)st);
    __try {
        st = BCryptDestroyKey(NULL);
        printf("destroy null st=0x%08lx\n", (unsigned long)st);
    } __except (1) {
        printf("destroy null fault\n");
    }
    __try {
        st = BCryptEncrypt(NULL, obj, 16, NULL, NULL, 0, obj, 16, &one, 0);
        printf("encrypt nullkey st=0x%08lx\n", (unsigned long)st);
    } __except (1) {
        printf("encrypt nullkey fault\n");
    }
    BCryptCloseAlgorithmProvider(aes, 0);
}

static void auth_run(const char *tag, crypt_fn fn, BCRYPT_KEY_HANDLE k, const char *inhex, const char *noncehex, const char *aadhex,
                     ULONG tagn, const char *taghex, long cap, const char *ivhex, ULONG flags, ULONG version, ULONG size)
{
    BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO info;
    UCHAR nonce[64], aad[64], t[64];
    BCRYPT_INIT_AUTH_MODE_INFO(info);
    info.cbSize = size ? size : sizeof info;
    info.dwInfoVersion = version;
    info.pbNonce = nonce;
    info.cbNonce = unhex(noncehex, nonce);
    if (aadhex) {
        info.pbAuthData = aad;
        info.cbAuthData = unhex(aadhex, aad);
    }
    memset(t, 0xcc, sizeof t);
    if (taghex)
        unhex(taghex, t);
    info.pbTag = tagn ? t : NULL;
    info.cbTag = tagn;
    run(tag, fn, k, inhex, &info, ivhex, cap, flags);
    printf("%s tag=", tag);
    hex(t, tagn);
    printf(" cbAAD=%lu cbData=%llu dwFlags=0x%lx\n", info.cbAAD, (unsigned long long)info.cbData, info.dwFlags);
}

#define GCM_P "d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39"
#define GCM_C "42831ec2217774244b7221b784d0d49ce3aa212f2c02a4e035c17e2329aca12e21d514b25466931c7d8f6a5aac84aa051ba30b396a0aac973d58e091"
#define GCM_A "feedfacedeadbeeffeedfacedeadbeefabaddad2"
#define GCM_N "cafebabefacedbaddecaf888"
#define GCM_T "5bc94fbc3221a5db94fae95ae7121a47"

/* Round e: the IV buffer chained calls are given (none in round d). */
static ULONG chain_iv_len;
static UCHAR chain_iv[32];

static void chained(const char *tag, crypt_fn fn, BCRYPT_KEY_HANDLE k, const char *in, ULONG first, ULONG second,
                    int aad_each, ULONG maclen, const char *taghex)
{
    BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO info;
    UCHAR nonce[16], aad[32], t[16], mac[32], data[128], out[128];
    ULONG n = unhex(in, data), cb, off = 0, part, i;
    NTSTATUS st = 0;
    ULONG sizes[3];
    sizes[0] = first;
    sizes[1] = second;
    sizes[2] = n - first - second;
    BCRYPT_INIT_AUTH_MODE_INFO(info);
    info.pbNonce = nonce;
    info.cbNonce = unhex(GCM_N, nonce);
    info.pbAuthData = aad;
    info.cbAuthData = unhex(GCM_A, aad);
    memset(t, 0, 16);
    if (taghex)
        unhex(taghex, t);
    info.pbTag = t;
    info.cbTag = 16;
    info.pbMacContext = maclen ? mac : NULL;
    info.cbMacContext = maclen;
    info.dwFlags = BCRYPT_AUTH_MODE_CHAIN_CALLS_FLAG;
    memset(out, 0xcc, sizeof out);
    for (part = 0; part < 3; part++) {
        if (part == 2)
            info.dwFlags &= ~BCRYPT_AUTH_MODE_CHAIN_CALLS_FLAG;
        cb = 0xdead;
        __try {
            st = fn(k, data + off, sizes[part], &info, chain_iv_len ? chain_iv : NULL, chain_iv_len, out + off, sizes[part], &cb, 0);
        } __except (1) {
            printf("%s part%lu fault\n", tag, part);
            return;
        }
        printf("%s part%lu st=0x%08lx cb=0x%lx cbAAD=%lu cbData=%llu dwFlags=0x%lx iv=", tag, part, (unsigned long)st, cb, info.cbAAD,
               (unsigned long long)info.cbData, info.dwFlags);
        hex(chain_iv, chain_iv_len);
        printf("\n");
        if (!NT_SUCCESS(st))
            break;
        off += sizes[part];
        if (!aad_each) {
            info.pbAuthData = NULL;
            info.cbAuthData = 0;
        }
    }
    printf("%s out=", tag);
    hex(out, off);
    printf(" tag=");
    hex(t, 16);
    printf("\n");
    (void)i;
}

static void aead(void)
{
    BCRYPT_KEY_HANDLE k;
    ULONG twelve = 12;
    layouts();
    /* NIST GCM test case 2 (zero key, zero nonce) and 4 (with AAD). */
    k = mk("gcm0", BCRYPT_AES_GCM_ALG_HANDLE, "00000000000000000000000000000000");
    props("AESkeyGCM", k);
    auth_run("gcm tc2", BCryptEncrypt, k, "00000000000000000000000000000000", "000000000000000000000000", NULL, 16, NULL, 512, NULL, 0,
             1, 0);
    auth_run("gcm tc1", BCryptEncrypt, k, "", "000000000000000000000000", NULL, 16, NULL, 512, NULL, 0, 1, 0);
    BCryptDestroyKey(k);
    k = mk("gcm", BCRYPT_AES_GCM_ALG_HANDLE, "feffe9928665731c6d6a8f9467308308");
    auth_run("gcm tc4", BCryptEncrypt, k, GCM_P, GCM_N, GCM_A, 16, NULL, 512, NULL, 0, 1, 0);
    auth_run("gcm tc4 q", BCryptEncrypt, k, GCM_P, GCM_N, GCM_A, 16, NULL, -1, NULL, 0, 1, 0);
    auth_run("gcm tc4 small", BCryptEncrypt, k, GCM_P, GCM_N, GCM_A, 16, NULL, 32, NULL, 0, 1, 0);
    auth_run("gcm tc4 tag12", BCryptEncrypt, k, GCM_P, GCM_N, GCM_A, 12, NULL, 512, NULL, 0, 1, 0);
    auth_run("gcm tc4 tag4", BCryptEncrypt, k, GCM_P, GCM_N, GCM_A, 4, NULL, 512, NULL, 0, 1, 0);
    auth_run("gcm tc4 tag11", BCryptEncrypt, k, GCM_P, GCM_N, GCM_A, 11, NULL, 512, NULL, 0, 1, 0);
    auth_run("gcm tc4 tag17", BCryptEncrypt, k, GCM_P, GCM_N, GCM_A, 17, NULL, 512, NULL, 0, 1, 0);
    auth_run("gcm tc4 tag0", BCryptEncrypt, k, GCM_P, GCM_N, GCM_A, 0, NULL, 512, NULL, 0, 1, 0);
    auth_run("gcm tc4 nonce8", BCryptEncrypt, k, GCM_P, "cafebabefacedbad", GCM_A, 16, NULL, 512, NULL, 0, 1, 0);
    auth_run("gcm tc4 nonce16", BCryptEncrypt, k, GCM_P, "cafebabefacedbaddecaf88800000000", GCM_A, 16, NULL, 512, NULL, 0, 1, 0);
    auth_run("gcm tc4 iv", BCryptEncrypt, k, GCM_P, GCM_N, GCM_A, 16, NULL, 512, "00000000000000000000000000000000", 0, 1, 0);
    auth_run("gcm tc4 pad", BCryptEncrypt, k, GCM_P, GCM_N, GCM_A, 16, NULL, 512, NULL, BCRYPT_BLOCK_PADDING, 1, 0);
    auth_run("gcm tc4 ver2", BCryptEncrypt, k, GCM_P, GCM_N, GCM_A, 16, NULL, 512, NULL, 0, 2, 0);
    auth_run("gcm tc4 size8", BCryptEncrypt, k, GCM_P, GCM_N, GCM_A, 16, NULL, 512, NULL, 0, 1, 8);
    run("gcm noinfo", BCryptEncrypt, k, GCM_P, NULL, NULL, 512, 0);
    auth_run("gcm dec", BCryptDecrypt, k, GCM_C, GCM_N, GCM_A, 16, GCM_T, 512, NULL, 0, 1, 0);
    auth_run("gcm dec q", BCryptDecrypt, k, GCM_C, GCM_N, GCM_A, 16, GCM_T, -1, NULL, 0, 1, 0);
    auth_run("gcm dec badtag", BCryptDecrypt, k, GCM_C, GCM_N, GCM_A, 16, "5bc94fbc3221a5db94fae95ae7121a48", 512, NULL, 0, 1, 0);
    auth_run("gcm dec tag12", BCryptDecrypt, k, GCM_C, GCM_N, GCM_A, 12, "5bc94fbc3221a5db94fae95a", 512, NULL, 0, 1, 0);
    auth_run("gcm dec badtag12", BCryptDecrypt, k, GCM_C, GCM_N, GCM_A, 12, "5bc94fbc3221a5db94fae95b", 512, NULL, 0, 1, 0);
    chained("gcm chain 16+32", BCryptEncrypt, k, GCM_P, 16, 32, 0, 16, NULL);
    chained("gcm chain each", BCryptEncrypt, k, GCM_P, 16, 32, 1, 16, NULL);
    chained("gcm chain 16+20", BCryptEncrypt, k, GCM_P, 16, 20, 0, 16, NULL);
    chained("gcm chain 0+16", BCryptEncrypt, k, GCM_P, 0, 16, 0, 16, NULL);
    chained("gcm chain mac0", BCryptEncrypt, k, GCM_P, 16, 32, 0, 0, NULL);
    chained("gcm chain mac8", BCryptEncrypt, k, GCM_P, 16, 32, 0, 8, NULL);
    chained("gcm chain mac32", BCryptEncrypt, k, GCM_P, 16, 32, 0, 32, NULL);
    chained("gcm chain dec", BCryptDecrypt, k, GCM_C, 16, 32, 0, 16, GCM_T);
    chained("gcm chain decbad", BCryptDecrypt, k, GCM_C, 16, 32, 0, 16, "5bc94fbc3221a5db94fae95ae7121a48");
    setp("gcm key AuthTagLength", k, BCRYPT_AUTH_TAG_LENGTH, &twelve, 4);
    BCryptDestroyKey(k);
    k = mk("gcm256", BCRYPT_AES_GCM_ALG_HANDLE, "feffe9928665731c6d6a8f9467308308feffe9928665731c6d6a8f9467308308");
    auth_run("gcm tc16", BCryptEncrypt, k, GCM_P, GCM_N, GCM_A, 16, NULL, 512, NULL, 0, 1, 0);
    BCryptDestroyKey(k);

    /* NIST SP 800-38C examples 1 and 2. */
    k = mk("ccm", BCRYPT_AES_CCM_ALG_HANDLE, "404142434445464748494a4b4c4d4e4f");
    props("AESkeyCCM", k);
    auth_run("ccm ex1", BCryptEncrypt, k, "20212223", "10111213141516", "0001020304050607", 4, NULL, 512, NULL, 0, 1, 0);
    auth_run("ccm ex2", BCryptEncrypt, k, "202122232425262728292a2b2c2d2e2f", "1011121314151617", "000102030405060708090a0b0c0d0e0f",
             6, NULL, 512, NULL, 0, 1, 0);
    auth_run("ccm ex2 tag5", BCryptEncrypt, k, "202122232425262728292a2b2c2d2e2f", "1011121314151617", "000102030405060708090a0b0c0d0e0f",
             5, NULL, 512, NULL, 0, 1, 0);
    auth_run("ccm ex2 nonce6", BCryptEncrypt, k, "202122232425262728292a2b2c2d2e2f", "101112131415", "000102030405060708090a0b0c0d0e0f",
             6, NULL, 512, NULL, 0, 1, 0);
    auth_run("ccm ex2 nonce13", BCryptEncrypt, k, "202122232425262728292a2b2c2d2e2f", "101112131415161718191a1b1c",
             "000102030405060708090a0b0c0d0e0f", 6, NULL, 512, NULL, 0, 1, 0);
    auth_run("ccm ex2 nonce14", BCryptEncrypt, k, "202122232425262728292a2b2c2d2e2f", "101112131415161718191a1b1c1d",
             "000102030405060708090a0b0c0d0e0f", 6, NULL, 512, NULL, 0, 1, 0);
    auth_run("ccm ex2 dec", BCryptDecrypt, k, "d2a1f0e051ea5f62081a7792073d593d", "1011121314151617", "000102030405060708090a0b0c0d0e0f",
             6, "1fc64fbfaccd", 512, NULL, 0, 1, 0);
    auth_run("ccm ex2 decbad", BCryptDecrypt, k, "d2a1f0e051ea5f62081a7792073d593d", "1011121314151617", "000102030405060708090a0b0c0d0e0f",
             6, "1fc64fbfacce", 512, NULL, 0, 1, 0);
    BCryptDestroyKey(k);
}

static void others(void)
{
    BCRYPT_KEY_HANDLE k;
    BCRYPT_ALG_HANDLE a = NULL;
    NTSTATUS st;
    ULONG v;
    static const LPCWSTR names[] = {BCRYPT_3DES_ALGORITHM, BCRYPT_3DES_112_ALGORITHM, BCRYPT_DES_ALGORITHM, BCRYPT_RC2_ALGORITHM,
                                    BCRYPT_RC4_ALGORITHM, BCRYPT_DESX_ALGORITHM, L"ChaCha20_Poly1305", L"XTS-AES"};
    int i;
    for (i = 0; i < sizeof names / sizeof names[0]; i++) {
        char who[32];
        a = NULL;
        st = BCryptOpenAlgorithmProvider(&a, names[i], NULL, 0);
        printf("open %ls st=0x%08lx\n", names[i], (unsigned long)st);
        sprintf(who, "%ls", names[i]);
        if (NT_SUCCESS(st)) {
            props(who, a);
            BCryptCloseAlgorithmProvider(a, 0);
        }
    }
    props("CHACHA_H", BCRYPT_CHACHA20_POLY1305_ALG_HANDLE);
    /* DES (FIPS 81 / the classic vector), 3DES (SP 800-67's example). */
    k = mk("des", BCRYPT_DES_ECB_ALG_HANDLE, "133457799bbcdff1");
    run("des enc", BCryptEncrypt, k, "0123456789abcdef", NULL, NULL, 512, 0);
    run("des enc7pad", BCryptEncrypt, k, "0123456789abcd", NULL, NULL, 512, BCRYPT_BLOCK_PADDING);
    if (k) BCryptDestroyKey(k);
    k = mk("des7", BCRYPT_DES_ECB_ALG_HANDLE, "133457799bbcdf");
    k = mk("des16", BCRYPT_DES_ECB_ALG_HANDLE, "133457799bbcdff1133457799bbcdff1");
    k = mk("3des", BCRYPT_3DES_ECB_ALG_HANDLE, "0123456789abcdef23456789abcdef01456789abcdef0123");
    run("3des enc24", BCryptEncrypt, k, "54686520717566636b2062726f776e20666f78206a756d70", NULL, NULL, 512, 0);
    if (k) BCryptDestroyKey(k);
    k = mk("3des16", BCRYPT_3DES_ECB_ALG_HANDLE, "0123456789abcdef23456789abcdef01");
    run("3des16 enc", BCryptEncrypt, k, "54686520717566636b2062726f776e20", NULL, NULL, 512, 0);
    if (k) BCryptDestroyKey(k);
    k = mk("3des112", BCRYPT_3DES_112_ECB_ALG_HANDLE, "0123456789abcdef23456789abcdef01");
    run("3des112 enc", BCryptEncrypt, k, "54686520717566636b2062726f776e20", NULL, NULL, 512, 0);
    if (k) BCryptDestroyKey(k);
    k = mk("3des112_24", BCRYPT_3DES_112_ECB_ALG_HANDLE, "0123456789abcdef23456789abcdef01456789abcdef0123");
    k = mk("3descbc", BCRYPT_3DES_CBC_ALG_HANDLE, "0123456789abcdef23456789abcdef01456789abcdef0123");
    props("3DESkeyCBC", k);
    run("3descbc enc", BCryptEncrypt, k, "54686520717566636b2062726f776e20666f78206a756d70", NULL, "1234567890abcdef", 512, 0);
    run("3descbc enc5pad", BCryptEncrypt, k, "5468652071", NULL, "1234567890abcdef", 512, BCRYPT_BLOCK_PADDING);
    if (k) BCryptDestroyKey(k);
    k = mk("3descfb", BCRYPT_3DES_CFB_ALG_HANDLE, "0123456789abcdef23456789abcdef01456789abcdef0123");
    prop1("3descfbkey", k, L"MessageBlockLength");
    run("3descfb enc", BCryptEncrypt, k, "54686520717566636b", NULL, "1234567890abcdef", 512, 0);
    v = 8;
    setp("3descfb MBL8", k, BCRYPT_MESSAGE_BLOCK_LENGTH, &v, 4);
    run("3descfb8 enc", BCryptEncrypt, k, "54686520717566636b2062726f776e20", NULL, "1234567890abcdef", 512, 0);
    if (k) BCryptDestroyKey(k);
    /* RC2 (RFC 2268's vectors) and RC4. */
    k = mk("rc2", BCRYPT_RC2_ECB_ALG_HANDLE, "88bca90e90875a7f0f79c384627bafb2");
    props("RC2key", k);
    run("rc2 enc", BCryptEncrypt, k, "0000000000000000", NULL, NULL, 512, 0);
    v = 128;
    setp("rc2 EKL128", k, BCRYPT_EFFECTIVE_KEY_LENGTH, &v, 4);
    run("rc2 enc128", BCryptEncrypt, k, "0000000000000000", NULL, NULL, 512, 0);
    if (k) BCryptDestroyKey(k);
    k = mk("rc2b", BCRYPT_RC2_ECB_ALG_HANDLE, "3000000000000000");
    v = 64;
    setp("rc2b EKL64", k, BCRYPT_EFFECTIVE_KEY_LENGTH, &v, 4);
    run("rc2b enc", BCryptEncrypt, k, "1000000000000001", NULL, NULL, 512, 0);
    if (k) BCryptDestroyKey(k);
    k = mk("rc2c", BCRYPT_RC2_ECB_ALG_HANDLE, "ffffffffffffffff");
    v = 64;
    setp("rc2c EKL64", k, BCRYPT_EFFECTIVE_KEY_LENGTH, &v, 4);
    run("rc2c enc", BCryptEncrypt, k, "ffffffffffffffff", NULL, NULL, 512, 0);
    v = 40;
    setp("rc2c EKL40", k, BCRYPT_EFFECTIVE_KEY_LENGTH, &v, 4);
    v = 0;
    setp("rc2c EKL0", k, BCRYPT_EFFECTIVE_KEY_LENGTH, &v, 4);
    v = 1025;
    setp("rc2c EKL1025", k, BCRYPT_EFFECTIVE_KEY_LENGTH, &v, 4);
    if (k) BCryptDestroyKey(k);
    k = mk("rc2d", BCRYPT_RC2_ECB_ALG_HANDLE, "88");
    k = mk("rc2e", BCRYPT_RC2_ECB_ALG_HANDLE, "8888888888");
    if (k) BCryptDestroyKey(k);
    k = mk("rc4", BCRYPT_RC4_ALG_HANDLE, "4b6579");
    props("RC4key", k);
    run("rc4 enc", BCryptEncrypt, k, "506c61696e74657874", NULL, NULL, 512, 0);
    run("rc4 enc again", BCryptEncrypt, k, "506c61696e74657874", NULL, NULL, 512, 0);
    run("rc4 enc pad", BCryptEncrypt, k, "506c61696e74657874", NULL, NULL, 512, BCRYPT_BLOCK_PADDING);
    run("rc4 enc iv", BCryptEncrypt, k, "506c61696e74657874", NULL, "00", 512, 0);
    run("rc4 q", BCryptEncrypt, k, "506c61696e74657874", NULL, NULL, -1, 0);
    if (k) BCryptDestroyKey(k);
    k = mk("rc4_0", BCRYPT_RC4_ALG_HANDLE, "");
    k = mk("rc4_1", BCRYPT_RC4_ALG_HANDLE, "4b");
    if (k) BCryptDestroyKey(k);
    k = mk("rc4_300", BCRYPT_RC4_ALG_HANDLE, "4b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b65794b6579");
}

static void hmacs(void)
{
    UCHAR key[256], data[256], out[64];
    ULONG kn, dn, cb;
    NTSTATUS st;
    BCRYPT_HASH_HANDLE h = NULL;
    BCRYPT_ALG_HANDLE a = NULL;
    /* RFC 4231 test case 1 and 2. */
    kn = unhex("0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b", key);
    dn = unhex("4869205468657265", data);
    st = BCryptHash(BCRYPT_HMAC_SHA256_ALG_HANDLE, key, kn, data, dn, out, 32);
    printf("hmac sha256 st=0x%08lx out=", (unsigned long)st);
    hex(out, 32);
    printf("\n");
    st = BCryptHash(BCRYPT_HMAC_SHA256_ALG_HANDLE, key, kn, data, dn, out, 16);
    printf("hmac sha256 short st=0x%08lx\n", (unsigned long)st);
    st = BCryptHash(BCRYPT_HMAC_SHA512_ALG_HANDLE, key, kn, data, dn, out, 64);
    printf("hmac sha512 st=0x%08lx out=", (unsigned long)st);
    hex(out, 64);
    printf("\n");
    st = BCryptHash(BCRYPT_HMAC_SHA1_ALG_HANDLE, key, kn, data, dn, out, 20);
    printf("hmac sha1 st=0x%08lx out=", (unsigned long)st);
    hex(out, 20);
    printf("\n");
    st = BCryptHash(BCRYPT_HMAC_MD5_ALG_HANDLE, key, 16, data, dn, out, 16);
    printf("hmac md5 st=0x%08lx out=", (unsigned long)st);
    hex(out, 16);
    printf("\n");
    st = BCryptHash(BCRYPT_HMAC_SHA256_ALG_HANDLE, NULL, 0, data, dn, out, 32);
    printf("hmac sha256 nokey st=0x%08lx out=", (unsigned long)st);
    hex(out, 32);
    printf("\n");
    memset(key, 0xaa, 131);
    dn = unhex("54657374205573696e67204c6172676572205468616e20426c6f636b2d53697a65204b6579202d2048617368204b6579204669727374", data);
    st = BCryptHash(BCRYPT_HMAC_SHA256_ALG_HANDLE, key, 131, data, dn, out, 32);
    printf("hmac sha256 longkey st=0x%08lx out=", (unsigned long)st);
    hex(out, 32);
    printf("\n");
    kn = unhex("0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b", key);
    dn = unhex("4869205468657265", data);
    st = BCryptHash(BCRYPT_SHA256_ALG_HANDLE, key, kn, data, dn, out, 32);
    printf("hash sha256 withkey st=0x%08lx\n", (unsigned long)st);
    st = BCryptCreateHash(BCRYPT_HMAC_SHA256_ALG_HANDLE, &h, NULL, 0, key, kn, BCRYPT_HASH_REUSABLE_FLAG);
    printf("hmac create reusable st=0x%08lx\n", (unsigned long)st);
    if (NT_SUCCESS(st)) {
        BCryptHashData(h, data, dn, 0);
        st = BCryptFinishHash(h, out, 32, 0);
        printf("hmac finish1 st=0x%08lx out=", (unsigned long)st);
        hex(out, 32);
        printf("\n");
        st = BCryptHashData(h, data, dn, 0);
        printf("hmac again st=0x%08lx\n", (unsigned long)st);
        st = BCryptFinishHash(h, out, 32, 0);
        printf("hmac finish2 st=0x%08lx out=", (unsigned long)st);
        hex(out, 32);
        printf("\n");
        BCryptDestroyHash(h);
    }
    h = NULL;
    st = BCryptCreateHash(BCRYPT_HMAC_SHA256_ALG_HANDLE, &h, NULL, 0, key, kn, 0);
    printf("hmac create st=0x%08lx\n", (unsigned long)st);
    if (NT_SUCCESS(st)) {
        BCryptHashData(h, data, dn, 0);
        st = BCryptFinishHash(h, out, 32, 0);
        printf("hmac nr finish1 st=0x%08lx\n", (unsigned long)st);
        st = BCryptHashData(h, data, dn, 0);
        printf("hmac nr again st=0x%08lx\n", (unsigned long)st);
        st = BCryptFinishHash(h, out, 32, 0);
        printf("hmac nr finish2 st=0x%08lx\n", (unsigned long)st);
        BCryptDestroyHash(h);
    }
    h = NULL;
    st = BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &h, NULL, 0, NULL, 0, BCRYPT_HASH_REUSABLE_FLAG);
    printf("hash create reusable st=0x%08lx\n", (unsigned long)st);
    if (NT_SUCCESS(st)) {
        BCryptHashData(h, data, dn, 0);
        BCryptFinishHash(h, out, 32, 0);
        st = BCryptHashData(h, data, dn, 0);
        printf("hash reusable again st=0x%08lx\n", (unsigned long)st);
        st = BCryptFinishHash(h, out, 32, 0);
        printf("hash reusable finish2 st=0x%08lx out=", (unsigned long)st);
        hex(out, 32);
        printf("\n");
        BCryptDestroyHash(h);
    }
    h = NULL;
    st = BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &h, NULL, 0, key, kn, 0);
    printf("hash create withkey st=0x%08lx\n", (unsigned long)st);
    st = BCryptOpenAlgorithmProvider(&a, BCRYPT_SHA256_ALGORITHM, NULL, BCRYPT_ALG_HANDLE_HMAC_FLAG);
    printf("open sha256 hmac st=0x%08lx\n", (unsigned long)st);
    if (NT_SUCCESS(st)) {
        props("SHA256hmac", a);
        h = NULL;
        st = BCryptCreateHash(a, &h, NULL, 0, key, kn, 0);
        BCryptHashData(h, data, dn, 0);
        st = BCryptFinishHash(h, out, 32, 0);
        printf("hmac prov st=0x%08lx out=", (unsigned long)st);
        hex(out, 32);
        printf("\n");
        props("SHA256hmachash", h);
        BCryptDestroyHash(h);
        st = BCryptHash(a, key, kn, data, dn, out, 32);
        printf("hmac prov hash st=0x%08lx\n", (unsigned long)st);
        BCryptCloseAlgorithmProvider(a, 0);
    }
    st = BCryptOpenAlgorithmProvider(&a, BCRYPT_SHA256_ALGORITHM, NULL, BCRYPT_HASH_REUSABLE_FLAG);
    printf("open sha256 reusable st=0x%08lx\n", (unsigned long)st);
    if (NT_SUCCESS(st)) BCryptCloseAlgorithmProvider(a, 0);
    props("HMAC_SHA256_H", BCRYPT_HMAC_SHA256_ALG_HANDLE);
}

static void kdf_run(const char *tag, BCRYPT_KEY_HANDLE k, BCryptBuffer *b, ULONG count, ULONG outn)
{
    BCryptBufferDesc d;
    UCHAR out[256];
    ULONG cb = 0xdead;
    NTSTATUS st;
    d.ulVersion = BCRYPTBUFFER_VERSION;
    d.cBuffers = count;
    d.pBuffers = b;
    if (!k) {
        printf("%s nokey\n", tag);
        return;
    }
    memset(out, 0xcc, sizeof out);
    __try {
        st = BCryptKeyDerivation(k, count == (ULONG)-1 ? NULL : &d, outn ? out : NULL, outn, &cb, 0);
    } __except (1) {
        printf("%s fault\n", tag);
        return;
    }
    printf("%s st=0x%08lx cb=0x%lx out=", tag, (unsigned long)st, cb);
    hex(out, NT_SUCCESS(st) && cb <= outn ? cb : 0);
    printf("\n");
}

static void kdfs(void)
{
    BCRYPT_KEY_HANDLE k;
    BCryptBuffer b[4];
    ULONGLONG two = 2, one64 = 1;
    ULONG two32 = 2;
    UCHAR salt[64], info[64], label[64], context[64];
    ULONG sn, in, ln, cn;
    NTSTATUS st;
    BCRYPT_ALG_HANDLE a = NULL;
    UCHAR out[64];
    props("PBKDF2_H", BCRYPT_PBKDF2_ALG_HANDLE);
    /* RFC 6070: P="password" S="salt" c=2 dkLen=20. */
    k = mk("pbkdf2", BCRYPT_PBKDF2_ALG_HANDLE, "70617373776f7264");
    props("PBKDF2key", k);
    sn = unhex("73616c74", salt);
    b[0].BufferType = KDF_HASH_ALGORITHM;
    b[0].pvBuffer = (PVOID)BCRYPT_SHA1_ALGORITHM;
    b[0].cbBuffer = (ULONG)(wcslen(BCRYPT_SHA1_ALGORITHM) + 1) * 2;
    b[1].BufferType = KDF_SALT;
    b[1].pvBuffer = salt;
    b[1].cbBuffer = sn;
    b[2].BufferType = KDF_ITERATION_COUNT;
    b[2].pvBuffer = &two;
    b[2].cbBuffer = 8;
    kdf_run("pbkdf2 sha1", k, b, 3, 20);
    kdf_run("pbkdf2 sha1 25", k, b, 3, 25);
    kdf_run("pbkdf2 sha1 q", k, b, 3, 0);
    kdf_run("pbkdf2 noparams", k, b, (ULONG)-1, 20);
    kdf_run("pbkdf2 nohash", k, b + 1, 2, 20);
    kdf_run("pbkdf2 nosalt", k, b, 1, 20);
    b[2].pvBuffer = &two32;
    b[2].cbBuffer = 4;
    kdf_run("pbkdf2 iter4", k, b, 3, 20);
    b[2].pvBuffer = &one64;
    b[2].cbBuffer = 8;
    b[0].pvBuffer = (PVOID)BCRYPT_SHA256_ALGORITHM;
    b[0].cbBuffer = (ULONG)(wcslen(BCRYPT_SHA256_ALGORITHM) + 1) * 2;
    kdf_run("pbkdf2 sha256 c1", k, b, 3, 32);
    b[0].cbBuffer -= 2;
    kdf_run("pbkdf2 sha256 nonul", k, b, 3, 32);
    b[0].pvBuffer = (PVOID)L"sha256";
    b[0].cbBuffer = 14;
    kdf_run("pbkdf2 lowercase", k, b, 3, 32);
    b[0].pvBuffer = (PVOID)L"AES";
    b[0].cbBuffer = 8;
    kdf_run("pbkdf2 aes", k, b, 3, 32);
    if (k) BCryptDestroyKey(k);
    k = mk("pbkdf2 empty", BCRYPT_PBKDF2_ALG_HANDLE, "");
    if (k) BCryptDestroyKey(k);
    /* BCryptDeriveKeyPBKDF2 on an HMAC provider. */
    st = BCryptOpenAlgorithmProvider(&a, BCRYPT_SHA1_ALGORITHM, NULL, BCRYPT_ALG_HANDLE_HMAC_FLAG);
    if (NT_SUCCESS(st)) {
        st = BCryptDeriveKeyPBKDF2(a, (PUCHAR) "password", 8, salt, sn, 2, out, 20, 0);
        printf("derivepbkdf2 st=0x%08lx out=", (unsigned long)st);
        hex(out, 20);
        printf("\n");
        st = BCryptDeriveKeyPBKDF2(a, (PUCHAR) "password", 8, salt, sn, 0, out, 20, 0);
        printf("derivepbkdf2 c0 st=0x%08lx\n", (unsigned long)st);
        st = BCryptDeriveKeyPBKDF2(a, (PUCHAR) "password", 8, salt, sn, 2, out, 20, 1);
        printf("derivepbkdf2 flags st=0x%08lx\n", (unsigned long)st);
        BCryptCloseAlgorithmProvider(a, 0);
    }
    st = BCryptDeriveKeyPBKDF2(BCRYPT_HMAC_SHA1_ALG_HANDLE, (PUCHAR) "password", 8, salt, sn, 2, out, 20, 0);
    printf("derivepbkdf2 pseudo st=0x%08lx out=", (unsigned long)st);
    hex(out, NT_SUCCESS(st) ? 20 : 0);
    printf("\n");
    st = BCryptOpenAlgorithmProvider(&a, BCRYPT_SHA1_ALGORITHM, NULL, 0);
    if (NT_SUCCESS(st)) {
        st = BCryptDeriveKeyPBKDF2(a, (PUCHAR) "password", 8, salt, sn, 2, out, 20, 0);
        printf("derivepbkdf2 nohmac st=0x%08lx\n", (unsigned long)st);
        BCryptCloseAlgorithmProvider(a, 0);
    }

    /* HKDF: RFC 5869 test case 1. */
    props("HKDF_H", BCRYPT_HKDF_ALG_HANDLE);
    k = mk("hkdf", BCRYPT_HKDF_ALG_HANDLE, "0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b");
    in = unhex("f0f1f2f3f4f5f6f7f8f9", info);
    sn = unhex("000102030405060708090a0b0c", salt);
    b[0].BufferType = KDF_HKDF_INFO;
    b[0].pvBuffer = info;
    b[0].cbBuffer = in;
    kdf_run("hkdf nofinal", k, b, 1, 42);
    setp("hkdf hash", k, BCRYPT_HKDF_HASH_ALGORITHM, BCRYPT_SHA256_ALGORITHM, (ULONG)(wcslen(BCRYPT_SHA256_ALGORITHM) + 1) * 2);
    kdf_run("hkdf nosalt", k, b, 1, 42);
    setp("hkdf salt", k, BCRYPT_HKDF_SALT_AND_FINALIZE, salt, sn);
    setp("hkdf hash again", k, BCRYPT_HKDF_HASH_ALGORITHM, BCRYPT_SHA256_ALGORITHM, (ULONG)(wcslen(BCRYPT_SHA256_ALGORITHM) + 1) * 2);
    setp("hkdf salt again", k, BCRYPT_HKDF_SALT_AND_FINALIZE, salt, sn);
    kdf_run("hkdf okm", k, b, 1, 42);
    kdf_run("hkdf noinfo", k, b, 0, 42);
    kdf_run("hkdf nullparams", k, b, (ULONG)-1, 42);
    kdf_run("hkdf q", k, b, 1, 0);
    {
        BCryptBufferDesc d;
        static UCHAR big[255 * 32 + 1];
        ULONG cb = 0xdead;
        d.ulVersion = BCRYPTBUFFER_VERSION;
        d.cBuffers = 1;
        d.pBuffers = b;
        st = BCryptKeyDerivation(k, &d, big, 255 * 32 + 1, &cb, 0);
        printf("hkdf over st=0x%08lx cb=0x%lx\n", (unsigned long)st, cb);
        st = BCryptKeyDerivation(k, &d, big, 255 * 32, &cb, 0);
        printf("hkdf max st=0x%08lx cb=0x%lx\n", (unsigned long)st, cb);
    }
    props("HKDFkey", k);
    if (k) BCryptDestroyKey(k);
    k = mk("hkdf2", BCRYPT_HKDF_ALG_HANDLE, "0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b");
    setp("hkdf2 hash", k, BCRYPT_HKDF_HASH_ALGORITHM, BCRYPT_SHA256_ALGORITHM, (ULONG)(wcslen(BCRYPT_SHA256_ALGORITHM) + 1) * 2);
    setp("hkdf2 nosalt", k, BCRYPT_HKDF_SALT_AND_FINALIZE, NULL, 0);
    kdf_run("hkdf2 okm", k, b, 1, 42);
    if (k) BCryptDestroyKey(k);
    /* The PRK given (RFC 5869's test 1 PRK). */
    k = mk("hkdf3", BCRYPT_HKDF_ALG_HANDLE, "077709362c2e32df0ddc3f0dc47bba6390b6c73bb50f9c3122ec844ad7c2b3e5");
    setp("hkdf3 hash", k, BCRYPT_HKDF_HASH_ALGORITHM, BCRYPT_SHA256_ALGORITHM, (ULONG)(wcslen(BCRYPT_SHA256_ALGORITHM) + 1) * 2);
    setp("hkdf3 prk", k, BCRYPT_HKDF_PRK_AND_FINALIZE, NULL, 0);
    kdf_run("hkdf3 okm", k, b, 1, 42);
    if (k) BCryptDestroyKey(k);
    k = mk("hkdf4", BCRYPT_HKDF_ALG_HANDLE, "0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b");
    setp("hkdf4 salt nohash", k, BCRYPT_HKDF_SALT_AND_FINALIZE, salt, sn);
    setp("hkdf4 hash bogus", k, BCRYPT_HKDF_HASH_ALGORITHM, L"AES", 8);
    if (k) BCryptDestroyKey(k);

    /* SP 800-108 counter mode, HMAC-SHA256. */
    props("SP800108_H", BCRYPT_SP800108_CTR_HMAC_ALG_HANDLE);
    k = mk("sp800108", BCRYPT_SP800108_CTR_HMAC_ALG_HANDLE, "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
    ln = unhex("6c6162656c", label);
    cn = unhex("636f6e74657874", context);
    b[0].BufferType = KDF_HASH_ALGORITHM;
    b[0].pvBuffer = (PVOID)BCRYPT_SHA256_ALGORITHM;
    b[0].cbBuffer = (ULONG)(wcslen(BCRYPT_SHA256_ALGORITHM) + 1) * 2;
    b[1].BufferType = KDF_LABEL;
    b[1].pvBuffer = label;
    b[1].cbBuffer = ln;
    b[2].BufferType = KDF_CONTEXT;
    b[2].pvBuffer = context;
    b[2].cbBuffer = cn;
    kdf_run("sp800108 32", k, b, 3, 32);
    kdf_run("sp800108 42", k, b, 3, 42);
    kdf_run("sp800108 nolabel", k, b, 1, 32);
    kdf_run("sp800108 nohash", k, b + 1, 2, 32);
    kdf_run("sp800108 q", k, b, 3, 0);
    b[0].pvBuffer = (PVOID)BCRYPT_SHA512_ALGORITHM;
    b[0].cbBuffer = (ULONG)(wcslen(BCRYPT_SHA512_ALGORITHM) + 1) * 2;
    kdf_run("sp800108 sha512 80", k, b, 3, 80);
    if (k) BCryptDestroyKey(k);
    k = mk("aes for kdf", BCRYPT_AES_ECB_ALG_HANDLE, "000102030405060708090a0b0c0d0e0f");
    kdf_run("kdf on aes", k, b, 3, 32);
    if (k) BCryptDestroyKey(k);
}

/* Round e: what round d left open. */
static void round_e(void)
{
    BCRYPT_KEY_HANDLE k;
    ULONG v;
    UCHAR buf[64];
    ULONG cb;
    NTSTATUS st;
    static const char *const big[] = {"aes33", "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20",
                                      "aes64", "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f"
                                               "202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f",
                                      "aes17", "000102030405060708090a0b0c0d0e0f10",
                                      "aes20", "000102030405060708090a0b0c0d0e0f10111213",
                                      "aes25", "000102030405060708090a0b0c0d0e0f101112131415161718"};
    int i;
    printf("round e\n");
    for (i = 0; i < 10; i += 2) {
        char tag[40];
        k = mk(big[i], BCRYPT_AES_ECB_ALG_HANDLE, big[i + 1]);
        sprintf(tag, "e %s", big[i]);
        prop1(tag, k, L"KeyLength");
        sprintf(tag, "e %s enc", big[i]);
        run(tag, BCryptEncrypt, k, "00112233445566778899aabbccddeeff", NULL, NULL, 512, 0);
        if (k) BCryptDestroyKey(k);
    }
    k = mk("e des16", BCRYPT_DES_ECB_ALG_HANDLE, "133457799bbcdff10000000000000000");
    prop1("e des16", k, L"KeyLength");
    run("e des16 enc", BCryptEncrypt, k, "0123456789abcdef", NULL, NULL, 512, 0);
    if (k) BCryptDestroyKey(k);
    k = mk("e des9", BCRYPT_DES_ECB_ALG_HANDLE, "133457799bbcdff100");
    if (k) BCryptDestroyKey(k);
    k = mk("e 3des112_24", BCRYPT_3DES_112_ECB_ALG_HANDLE, "0123456789abcdef23456789abcdef01456789abcdef0123");
    prop1("e 3des112_24", k, L"KeyLength");
    run("e 3des112_24 enc", BCryptEncrypt, k, "54686520717566636b2062726f776e20", NULL, NULL, 512, 0);
    if (k) BCryptDestroyKey(k);
    k = mk("e 3des112_17", BCRYPT_3DES_112_ECB_ALG_HANDLE, "0123456789abcdef23456789abcdef0145");
    if (k) BCryptDestroyKey(k);
    k = mk("e 3des25", BCRYPT_3DES_ECB_ALG_HANDLE, "0123456789abcdef23456789abcdef01456789abcdef012300");
    prop1("e 3des25", k, L"KeyLength");
    if (k) BCryptDestroyKey(k);
    k = mk("e rc4_65", BCRYPT_RC4_ALG_HANDLE,
           "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f40");
    prop1("e rc4_65", k, L"KeyLength");
    run("e rc4_65 enc", BCryptEncrypt, k, "0000000000000000", NULL, NULL, 512, 0);
    if (k) BCryptDestroyKey(k);
    k = mk("e rc4_64", BCRYPT_RC4_ALG_HANDLE,
           "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f");
    run("e rc4_64 enc", BCryptEncrypt, k, "0000000000000000", NULL, NULL, 512, 0);
    if (k) BCryptDestroyKey(k);
    k = mk("e rc2_17", BCRYPT_RC2_ECB_ALG_HANDLE, "88bca90e90875a7f0f79c384627bafb200");
    prop1("e rc2_17", k, L"KeyLength");
    run("e rc2_17 enc", BCryptEncrypt, k, "0000000000000000", NULL, NULL, 512, 0);
    if (k) BCryptDestroyKey(k);
    /* RC2's effective key length by default, and its range. */
    k = mk("e rc2_8", BCRYPT_RC2_ECB_ALG_HANDLE, "3000000000000000");
    prop1("e rc2_8", k, L"EffectiveKeyLength");
    prop1("e rc2_8", k, L"KeyStrength");
    run("e rc2_8 enc", BCryptEncrypt, k, "1000000000000001", NULL, NULL, 512, 0);
    {
        static const ULONG lens[] = {1, 7, 8, 39, 40, 41, 127, 128, 129, 1024};
        int j;
        for (j = 0; j < sizeof lens / sizeof lens[0]; j++) {
            char tag[40];
            v = lens[j];
            sprintf(tag, "e rc2_8 EKL%lu", v);
            setp(tag, k, BCRYPT_EFFECTIVE_KEY_LENGTH, &v, 4);
        }
        v = 63;
        setp("e rc2_8 EKL63", k, BCRYPT_EFFECTIVE_KEY_LENGTH, &v, 4);
        prop1("e rc2_8 after63", k, L"EffectiveKeyLength");
        prop1("e rc2_8 after63", k, L"KeyStrength");
        run("e rc2_8 enc63", BCryptEncrypt, k, "1000000000000001", NULL, NULL, 512, 0);
        v = 64;
        setp("e rc2_8 EKL64 2", k, BCRYPT_EFFECTIVE_KEY_LENGTH, &v, 2);
    }
    if (k) BCryptDestroyKey(k);
    {
        BCRYPT_ALG_HANDLE a = NULL;
        v = 40;
        st = BCryptOpenAlgorithmProvider(&a, BCRYPT_RC2_ALGORITHM, NULL, 0);
        setp("e rc2 prov EKL40", a, BCRYPT_EFFECTIVE_KEY_LENGTH, &v, 4);
        prop1("e rc2 prov", a, L"EffectiveKeyLength");
        k = mk("e rc2 prov key", a, "3000000000000000");
        prop1("e rc2 provkey", k, L"EffectiveKeyLength");
        if (k) BCryptDestroyKey(k);
        BCryptCloseAlgorithmProvider(a, 0);
        st = BCryptOpenAlgorithmProvider(&a, L"CHACHA20_POLY1305", NULL, 0);
        printf("e open CHACHA20_POLY1305 st=0x%08lx\n", (unsigned long)st);
        if (NT_SUCCESS(st)) BCryptCloseAlgorithmProvider(a, 0);
        a = NULL;
        st = BCryptOpenAlgorithmProvider(&a, L"aes", NULL, 0);
        printf("e open aes st=0x%08lx\n", (unsigned long)st);
        if (NT_SUCCESS(st)) BCryptCloseAlgorithmProvider(a, 0);
        a = NULL;
        st = BCryptOpenAlgorithmProvider(&a, L"sha256", NULL, 0);
        printf("e open sha256 st=0x%08lx\n", (unsigned long)st);
        if (NT_SUCCESS(st)) BCryptCloseAlgorithmProvider(a, 0);
        a = NULL;
        st = BCryptOpenAlgorithmProvider(&a, BCRYPT_AES_ALGORITHM, NULL, BCRYPT_ALG_HANDLE_HMAC_FLAG);
        printf("e open AES hmac st=0x%08lx\n", (unsigned long)st);
        if (NT_SUCCESS(st)) BCryptCloseAlgorithmProvider(a, 0);
        a = NULL;
        st = BCryptOpenAlgorithmProvider(&a, BCRYPT_PBKDF2_ALGORITHM, NULL, 0);
        printf("e open PBKDF2 st=0x%08lx\n", (unsigned long)st);
        if (NT_SUCCESS(st)) BCryptCloseAlgorithmProvider(a, 0);
        a = NULL;
        st = BCryptOpenAlgorithmProvider(&a, BCRYPT_HKDF_ALGORITHM, NULL, 0);
        printf("e open HKDF st=0x%08lx\n", (unsigned long)st);
        if (NT_SUCCESS(st)) BCryptCloseAlgorithmProvider(a, 0);
        a = NULL;
        st = BCryptOpenAlgorithmProvider(&a, BCRYPT_SP800108_CTR_HMAC_ALGORITHM, NULL, 0);
        printf("e open SP800_108_CTR_HMAC st=0x%08lx\n", (unsigned long)st);
        if (NT_SUCCESS(st)) BCryptCloseAlgorithmProvider(a, 0);
        st = BCryptCloseAlgorithmProvider(BCRYPT_AES_CBC_ALG_HANDLE, 0);
        printf("e close pseudo st=0x%08lx\n", (unsigned long)st);
    }
    /* CBC with no IV over two blocks; empty input given a pointer. */
    k = mk("e cbc", BCRYPT_AES_CBC_ALG_HANDLE, "2b7e151628aed2a6abf7158809cf4f3c");
    run("e cbc nulliv32", BCryptEncrypt, k, "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51", NULL, NULL, 512, 0);
    run("e cbc nulliv32 dec", BCryptDecrypt, k, "3ad77bb40d7a3660a89ecaf32466ef97f5d3d58503b9699de785895a96fdbaaf", NULL, NULL, 512, 0);
    run("e cbc iv0", BCryptEncrypt, k, "6bc1bee22e409f96e93d7e117393172a", NULL, "", 512, 0);
    {
        UCHAR in[16], out[64], iv[16];
        memset(iv, 0, 16);
        cb = 0xdead;
        st = BCryptEncrypt(k, in, 0, NULL, iv, 16, out, 64, &cb, 0);
        printf("e cbc enc0ptr st=0x%08lx cb=0x%lx\n", (unsigned long)st, cb);
        cb = 0xdead;
        st = BCryptEncrypt(k, in, 0, NULL, iv, 16, out, 64, &cb, BCRYPT_BLOCK_PADDING);
        printf("e cbc enc0ptrpad st=0x%08lx cb=0x%lx out=", (unsigned long)st, cb);
        hex(out, NT_SUCCESS(st) ? cb : 0);
        printf("\n");
        cb = 0xdead;
        st = BCryptDecrypt(k, in, 0, NULL, iv, 16, out, 64, &cb, 0);
        printf("e cbc dec0ptr st=0x%08lx cb=0x%lx\n", (unsigned long)st, cb);
        cb = 0xdead;
        st = BCryptEncrypt(k, NULL, 0, NULL, iv, 16, NULL, 0, &cb, BCRYPT_BLOCK_PADDING);
        printf("e cbc q0pad st=0x%08lx cb=0x%lx\n", (unsigned long)st, cb);
        cb = 0xdead;
        st = BCryptEncrypt(k, in, 16, NULL, iv, 16, out, 64, NULL, 0);
        printf("e cbc nullcb st=0x%08lx\n", (unsigned long)st);
        cb = 0xdead;
        st = BCryptEncrypt(k, NULL, 16, NULL, iv, 16, out, 64, &cb, 0);
        printf("e cbc nullin16 st=0x%08lx cb=0x%lx\n", (unsigned long)st, cb);
    }
    {
        /* A padded ciphertext decrypted into 15 bytes (its plaintext 16). */
        UCHAR in[16], out[64], iv[16], ct[32];
        char hexct[80];
        int j;
        memset(in, 0x41, 16);
        memset(iv, 0, 16);
        BCryptEncrypt(k, in, 16, NULL, iv, 16, ct, 32, &cb, BCRYPT_BLOCK_PADDING);
        for (j = 0; j < 32; j++) sprintf(hexct + 2 * j, "%02x", ct[j]);
        run("e cbc decpad small15", BCryptDecrypt, k, hexct, NULL, "00000000000000000000000000000000", 15, BCRYPT_BLOCK_PADDING);
        run("e cbc decpad small0", BCryptDecrypt, k, hexct, NULL, "00000000000000000000000000000000", 0, BCRYPT_BLOCK_PADDING);
        memset(in, 0x41, 16);
        memset(iv, 0, 16);
        BCryptEncrypt(k, in, 15, NULL, iv, 16, ct, 32, &cb, BCRYPT_BLOCK_PADDING);
        for (j = 0; j < 16; j++) sprintf(hexct + 2 * j, "%02x", ct[j]);
        run("e cbc decpad15 small14", BCryptDecrypt, k, hexct, NULL, "00000000000000000000000000000000", 14, BCRYPT_BLOCK_PADDING);
        run("e cbc decpad15 small15", BCryptDecrypt, k, hexct, NULL, "00000000000000000000000000000000", 15, BCRYPT_BLOCK_PADDING);
        (void)out;
    }
    if (k) BCryptDestroyKey(k);
    /* GCM's chained calls given an IV buffer. */
    k = mk("e gcm", BCRYPT_AES_GCM_ALG_HANDLE, "feffe9928665731c6d6a8f9467308308");
    memset(chain_iv, 0, sizeof chain_iv);
    chain_iv_len = 16;
    chained("e chain 16+32", BCryptEncrypt, k, GCM_P, 16, 32, 0, 16, NULL);
    memset(chain_iv, 0, sizeof chain_iv);
    chained("e chain each", BCryptEncrypt, k, GCM_P, 16, 32, 1, 16, NULL);
    memset(chain_iv, 0, sizeof chain_iv);
    chained("e chain 16+20", BCryptEncrypt, k, GCM_P, 16, 20, 0, 16, NULL);
    memset(chain_iv, 0, sizeof chain_iv);
    chained("e chain 0+16", BCryptEncrypt, k, GCM_P, 0, 16, 0, 16, NULL);
    memset(chain_iv, 0, sizeof chain_iv);
    chained("e chain 60+0", BCryptEncrypt, k, GCM_P, 60, 0, 0, 16, NULL);
    memset(chain_iv, 0, sizeof chain_iv);
    chained("e chain mac0", BCryptEncrypt, k, GCM_P, 16, 32, 0, 0, NULL);
    memset(chain_iv, 0, sizeof chain_iv);
    chained("e chain mac8", BCryptEncrypt, k, GCM_P, 16, 32, 0, 8, NULL);
    memset(chain_iv, 0, sizeof chain_iv);
    chained("e chain mac32", BCryptEncrypt, k, GCM_P, 16, 32, 0, 32, NULL);
    memset(chain_iv, 0xAB, sizeof chain_iv);
    chained("e chain ivAB", BCryptEncrypt, k, GCM_P, 16, 32, 0, 16, NULL);
    memset(chain_iv, 0, sizeof chain_iv);
    chained("e chain dec", BCryptDecrypt, k, GCM_C, 16, 32, 0, 16, GCM_T);
    memset(chain_iv, 0, sizeof chain_iv);
    chained("e chain decbad", BCryptDecrypt, k, GCM_C, 16, 32, 0, 16, "5bc94fbc3221a5db94fae95ae7121a48");
    chain_iv_len = 12;
    memset(chain_iv, 0, sizeof chain_iv);
    chained("e chain iv12", BCryptEncrypt, k, GCM_P, 16, 32, 0, 16, NULL);
    chain_iv_len = 32;
    memset(chain_iv, 0, sizeof chain_iv);
    chained("e chain iv32", BCryptEncrypt, k, GCM_P, 16, 32, 0, 16, NULL);
    chain_iv_len = 0;
    if (k) BCryptDestroyKey(k);
    k = mk("e ccm", BCRYPT_AES_CCM_ALG_HANDLE, "404142434445464748494a4b4c4d4e4f");
    {
        BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO info;
        UCHAR nonce[16], aad[16], t[16], mac[16], data[32], out[32], iv[16];
        BCRYPT_INIT_AUTH_MODE_INFO(info);
        info.pbNonce = nonce;
        info.cbNonce = unhex("1011121314151617", nonce);
        info.pbAuthData = aad;
        info.cbAuthData = unhex("000102030405060708090a0b0c0d0e0f", aad);
        info.pbTag = t;
        info.cbTag = 6;
        info.pbMacContext = mac;
        info.cbMacContext = 16;
        info.dwFlags = BCRYPT_AUTH_MODE_CHAIN_CALLS_FLAG;
        unhex("202122232425262728292a2b2c2d2e2f", data);
        memset(iv, 0, 16);
        cb = 0xdead;
        st = BCryptEncrypt(k, data, 16, &info, iv, 16, out, 16, &cb, 0);
        printf("e ccm chain st=0x%08lx cb=0x%lx\n", (unsigned long)st, cb);
    }
    if (k) BCryptDestroyKey(k);
    /* ChaCha20-Poly1305: RFC 8439 2.8.2. */
    k = mk("e chacha", BCRYPT_CHACHA20_POLY1305_ALG_HANDLE, "808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f");
#define CHACHA_P "4c616469657320616e642047656e746c656d656e206f662074686520636c617373206f66202739393a204966204920636f756c64206f6666657220796f75206f6e6c79206f6e652074697020666f7220746865206675747572652c2073756e73637265656e20776f756c642062652069742e"
    auth_run("e chacha enc", BCryptEncrypt, k, CHACHA_P, "070000004041424344454647", "50515253c0c1c2c3c4c5c6c7", 16, NULL, 512, NULL, 0, 1, 0);
    auth_run("e chacha nonce8", BCryptEncrypt, k, CHACHA_P, "4041424344454647", "50515253c0c1c2c3c4c5c6c7", 16, NULL, 512, NULL, 0, 1, 0);
    auth_run("e chacha tag12", BCryptEncrypt, k, CHACHA_P, "070000004041424344454647", "50515253c0c1c2c3c4c5c6c7", 12, NULL, 512, NULL, 0, 1, 0);
    auth_run("e chacha q", BCryptEncrypt, k, CHACHA_P, "070000004041424344454647", "50515253c0c1c2c3c4c5c6c7", 16, NULL, -1, NULL, 0, 1, 0);
    auth_run("e chacha decbad", BCryptDecrypt, k,
             "d31a8d34648e60db7b86afbc53ef7ec2a4aded51296e08fea9e2b5a736ee62d63dbea45e8ca9671282fafb69da92728b1a71de0a9e060b2905d6a5b67ecd3b3692ddbd7f2d778b8c9803aee328091b58fab324e4fad675945585808b4831d7bc3ff4def08e4b7a9de576d26586cec64b6116",
             "070000004041424344454647", "50515253c0c1c2c3c4c5c6c7", 16, "1ae10b594f09e26a7e902ecbd0600692", 512, NULL, 0, 1, 0);
    if (k) BCryptDestroyKey(k);
    k = mk("e chacha16", BCRYPT_CHACHA20_POLY1305_ALG_HANDLE, "808182838485868788898a8b8c8d8e8f");
    if (k) BCryptDestroyKey(k);
    /* A key's properties set and read: the IV is not a key property. */
    k = mk("e cbc2", BCRYPT_AES_CBC_ALG_HANDLE, "2b7e151628aed2a6abf7158809cf4f3c");
    prop1("e cbc2", k, L"IV");
    cb = 0xdead;
    st = BCryptGetProperty(k, BCRYPT_BLOCK_LENGTH, buf, 4, &cb, 0);
    printf("e cbc2 getprop flags0 st=0x%08lx\n", (unsigned long)st);
    st = BCryptGetProperty(k, BCRYPT_BLOCK_LENGTH, buf, 4, &cb, 1);
    printf("e cbc2 getprop flags1 st=0x%08lx\n", (unsigned long)st);
    st = BCryptSetProperty(k, BCRYPT_CHAINING_MODE, (PUCHAR)BCRYPT_CHAIN_MODE_GCM, sizeof(BCRYPT_CHAIN_MODE_GCM), 1);
    printf("e cbc2 setprop flags1 st=0x%08lx\n", (unsigned long)st);
    setp("e cbc2 bogus", k, L"Bogus", buf, 4);
    setp("e cbc2 KeyLength", k, BCRYPT_KEY_LENGTH, buf, 4);
    if (k) BCryptDestroyKey(k);
}

/* Round f: RC2's smallest effective key length, a key's own IV. */
static void round_f(void)
{
    BCRYPT_KEY_HANDLE k;
    BCRYPT_ALG_HANDLE a = NULL;
    ULONG v;
    static const ULONG lens[] = {9, 16, 32, 38};
    int j;
    printf("round f\n");
    k = mk("f rc2", BCRYPT_RC2_ECB_ALG_HANDLE, "3000000000000000");
    for (j = 0; j < 4; j++) {
        char tag[40];
        v = lens[j];
        sprintf(tag, "f rc2 EKL%lu", v);
        setp(tag, k, BCRYPT_EFFECTIVE_KEY_LENGTH, &v, 4);
    }
    if (k) BCryptDestroyKey(k);
    BCryptOpenAlgorithmProvider(&a, BCRYPT_RC2_ALGORITHM, NULL, 0);
    v = 64;
    setp("f rc2 prov EKL64", a, BCRYPT_EFFECTIVE_KEY_LENGTH, &v, 4);
    setmode("f rc2 prov ECB", a, BCRYPT_CHAIN_MODE_ECB, 1);
    k = mk("f rc2 provkey", a, "3000000000000000");
    prop1("f rc2 provkey", k, L"KeyStrength");
    run("f rc2 provkey enc", BCryptEncrypt, k, "1000000000000001", NULL, NULL, 512, 0);
    if (k) BCryptDestroyKey(k);
    BCryptCloseAlgorithmProvider(a, 0);
    /* The key's IV: used and left by a call with no IV; one given. */
    k = mk("f cbc", BCRYPT_AES_CBC_ALG_HANDLE, "2b7e151628aed2a6abf7158809cf4f3c");
    run("f cbc enc iv", BCryptEncrypt, k, "6bc1bee22e409f96e93d7e117393172a", NULL, "000102030405060708090a0b0c0d0e0f", 512, 0);
    prop1("f cbc after iv", k, L"IV");
    run("f cbc enc nulliv", BCryptEncrypt, k, "6bc1bee22e409f96e93d7e117393172a", NULL, NULL, 512, 0);
    prop1("f cbc after nulliv", k, L"IV");
    setp("f cbc set IV", k, L"IV", "\x00\x01\x02\x03\x04\x05\x06\x07\x08\x09\x0a\x0b\x0c\x0d\x0e\x0f", 16);
    prop1("f cbc after set", k, L"IV");
    run("f cbc dec nulliv", BCryptDecrypt, k, "7649abac8119b246cee98e9b12e9197d", NULL, NULL, 512, 0);
    prop1("f cbc after dec", k, L"IV");
    if (k) BCryptDestroyKey(k);
    k = mk("f ecb", BCRYPT_AES_ECB_ALG_HANDLE, "2b7e151628aed2a6abf7158809cf4f3c");
    prop1("f ecb", k, L"IV");
    if (k) BCryptDestroyKey(k);
    k = mk("f cfb", BCRYPT_AES_CFB_ALG_HANDLE, "2b7e151628aed2a6abf7158809cf4f3c");
    run("f cfb enc nulliv", BCryptEncrypt, k, "6bc1", NULL, NULL, 512, 0);
    prop1("f cfb after", k, L"IV");
    if (k) BCryptDestroyKey(k);
    k = mk("f gcm", BCRYPT_AES_GCM_ALG_HANDLE, "feffe9928665731c6d6a8f9467308308");
    prop1("f gcm", k, L"IV");
    if (k) BCryptDestroyKey(k);
}

/* Round g: which calls change a key's own IV (round d's key, made on a
 * provider opened by name, encrypted with no IV as with zeros after
 * calls given one; round f's, made on the pseudo-handle, with theirs). */
static void round_g(void)
{
    BCRYPT_KEY_HANDLE k;
    BCRYPT_ALG_HANDLE a = NULL;
    static const char *const P = "6bc1bee22e409f96e93d7e117393172a", *const IV = "000102030405060708090a0b0c0d0e0f";
    printf("round g\n");
    k = mk("g q", BCRYPT_AES_CBC_ALG_HANDLE, "2b7e151628aed2a6abf7158809cf4f3c");
    run("g q enc", BCryptEncrypt, k, P, NULL, IV, 512, 0);
    prop1("g q after enc", k, L"IV");
    run("g q query", BCryptEncrypt, k, P, NULL, IV, -1, 0);
    prop1("g q after query", k, L"IV");
    run("g q small", BCryptEncrypt, k, P, NULL, IV, 8, 0);
    prop1("g q after small", k, L"IV");
    run("g q enc2", BCryptEncrypt, k, P, NULL, IV, 512, 0);
    run("g q nullin", BCryptEncrypt, k, "", NULL, IV, 512, 0);
    prop1("g q after nullin", k, L"IV");
    run("g q enc3", BCryptEncrypt, k, P, NULL, IV, 512, 0);
    run("g q len15", BCryptEncrypt, k, "6bc1bee22e409f96e93d7e11739317", NULL, IV, 512, 0);
    prop1("g q after len15", k, L"IV");
    run("g q enc4", BCryptEncrypt, k, P, NULL, IV, 512, 0);
    run("g q pad", BCryptEncrypt, k, P, NULL, IV, 512, BCRYPT_BLOCK_PADDING);
    prop1("g q after pad", k, L"IV");
    run("g q nulliv", BCryptEncrypt, k, P, NULL, NULL, 512, 0);
    if (k) BCryptDestroyKey(k);
    BCryptOpenAlgorithmProvider(&a, BCRYPT_AES_ALGORITHM, NULL, 0);
    k = mk("g named", a, "2b7e151628aed2a6abf7158809cf4f3c");
    prop1("g named", k, L"IV");
    run("g named enc", BCryptEncrypt, k, P, NULL, IV, 512, 0);
    prop1("g named after enc", k, L"IV");
    run("g named nulliv", BCryptEncrypt, k, P, NULL, NULL, 512, 0);
    prop1("g named after nulliv", k, L"IV");
    if (k) BCryptDestroyKey(k);
    BCryptCloseAlgorithmProvider(a, 0);
}

/* Round h: round g's padded encryption cleared the key's IV; a padded
 * decryption, a padded size query, a refused padding, CFB. */
static void round_h(void)
{
    BCRYPT_KEY_HANDLE k;
    static const char *const P = "6bc1bee22e409f96e93d7e117393172a", *const IV = "000102030405060708090a0b0c0d0e0f";
    /* P encrypted with IV and padding: its block, then a block of 0x10. */
    static const char *const CT = "7649abac8119b246cee98e9b12e9197d8964e0b149c10b7b682e6e39aaeb731c";
    printf("round h\n");
    k = mk("h cbc", BCRYPT_AES_CBC_ALG_HANDLE, "2b7e151628aed2a6abf7158809cf4f3c");
    run("h enc", BCryptEncrypt, k, P, NULL, IV, 512, 0);
    run("h decpad", BCryptDecrypt, k, CT, NULL, IV, 512, BCRYPT_BLOCK_PADDING);
    prop1("h after decpad", k, L"IV");
    run("h enc2", BCryptEncrypt, k, P, NULL, IV, 512, 0);
    run("h qpad", BCryptEncrypt, k, P, NULL, IV, -1, BCRYPT_BLOCK_PADDING);
    prop1("h after qpad", k, L"IV");
    run("h enc3", BCryptEncrypt, k, P, NULL, IV, 512, 0);
    run("h badpad", BCryptDecrypt, k, P, NULL, IV, 512, BCRYPT_BLOCK_PADDING);
    prop1("h after badpad", k, L"IV");
    run("h enc4", BCryptEncrypt, k, P, NULL, IV, 512, 0);
    run("h smallpad", BCryptEncrypt, k, P, NULL, IV, 16, BCRYPT_BLOCK_PADDING);
    prop1("h after smallpad", k, L"IV");
    run("h enc5", BCryptEncrypt, k, P, NULL, NULL, 512, 0);
    run("h padnulliv", BCryptEncrypt, k, P, NULL, NULL, 512, BCRYPT_BLOCK_PADDING);
    prop1("h after padnulliv", k, L"IV");
    if (k) BCryptDestroyKey(k);
    k = mk("h cfb", BCRYPT_AES_CFB_ALG_HANDLE, "2b7e151628aed2a6abf7158809cf4f3c");
    run("h cfb enc", BCryptEncrypt, k, P, NULL, IV, 512, 0);
    run("h cfb pad", BCryptEncrypt, k, P, NULL, IV, 512, BCRYPT_BLOCK_PADDING);
    prop1("h cfb after pad", k, L"IV");
    if (k) BCryptDestroyKey(k);
}

/* Round i (#1638): AES-CMAC and AES-GMAC, the AES key wrap blob, DESX,
 * XTS-AES and the TLS, SP 800-56A and CAPI KDFs. */
static BCRYPT_HASH_HANDLE mkhash(const char *tag, BCRYPT_ALG_HANDLE a, const char *keyhex, ULONG flags)
{
    UCHAR key[128];
    ULONG n = unhex(keyhex, key);
    BCRYPT_HASH_HANDLE h = NULL;
    NTSTATUS st;
    __try {
        st = BCryptCreateHash(a, &h, NULL, 0, n ? key : NULL, n, flags);
    } __except (1) {
        printf("hash %s fault\n", tag);
        return NULL;
    }
    printf("hash %s len=%lu st=0x%08lx\n", tag, n, (unsigned long)st);
    return NT_SUCCESS(st) ? h : NULL;
}

static void hdata(const char *tag, BCRYPT_HASH_HANDLE h, const char *datahex)
{
    UCHAR data[512];
    ULONG n = unhex(datahex, data);
    NTSTATUS st;
    if (!h) {
        printf("%s nohash\n", tag);
        return;
    }
    __try {
        st = BCryptHashData(h, n ? data : NULL, n, 0);
    } __except (1) {
        printf("%s fault\n", tag);
        return;
    }
    printf("%s st=0x%08lx\n", tag, (unsigned long)st);
}

static void hfin(const char *tag, BCRYPT_HASH_HANDLE h, ULONG outn)
{
    UCHAR out[128];
    NTSTATUS st;
    if (!h) {
        printf("%s nohash\n", tag);
        return;
    }
    memset(out, 0xcc, sizeof out);
    __try {
        st = BCryptFinishHash(h, out, outn, 0);
    } __except (1) {
        printf("%s fault\n", tag);
        return;
    }
    printf("%s st=0x%08lx out=", tag, (unsigned long)st);
    hex(out, NT_SUCCESS(st) ? outn : 0);
    printf("\n");
}

/* BCryptHash: a one-shot MAC. */
static void hone(const char *tag, BCRYPT_ALG_HANDLE a, const char *keyhex, const char *datahex, ULONG outn)
{
    UCHAR key[128], data[512], out[128];
    ULONG kn = unhex(keyhex, key), dn = unhex(datahex, data);
    NTSTATUS st;
    memset(out, 0xcc, sizeof out);
    __try {
        st = BCryptHash(a, kn ? key : NULL, kn, dn ? data : NULL, dn, out, outn);
    } __except (1) {
        printf("%s fault\n", tag);
        return;
    }
    printf("%s st=0x%08lx out=", tag, (unsigned long)st);
    hex(out, NT_SUCCESS(st) ? outn : 0);
    printf("\n");
}

/* BCryptExportKey: cap -1 a NULL output. */
static void exp1(const char *tag, BCRYPT_KEY_HANDLE k, BCRYPT_KEY_HANDLE ek, LPCWSTR type, long cap)
{
    UCHAR out[512];
    ULONG cb = 0xdead;
    NTSTATUS st;
    if (!k) {
        printf("%s nokey\n", tag);
        return;
    }
    memset(out, 0xcc, sizeof out);
    __try {
        st = BCryptExportKey(k, ek, type, cap < 0 ? NULL : out, cap < 0 ? 0 : (ULONG)cap, &cb, 0);
    } __except (1) {
        printf("%s fault\n", tag);
        return;
    }
    printf("%s st=0x%08lx cb=0x%lx", tag, (unsigned long)st, cb);
    if (cap >= 0) {
        printf(" out=");
        hex(out, NT_SUCCESS(st) && cb <= (ULONG)cap ? cb : 0);
    }
    printf("\n");
}

/* BCryptImportKey; the key imported shown as a KeyDataBlob. */
static BCRYPT_KEY_HANDLE imp1(const char *tag, BCRYPT_ALG_HANDLE a, BCRYPT_KEY_HANDLE ik, LPCWSTR type, const char *blobhex)
{
    UCHAR blob[512];
    ULONG n = unhex(blobhex, blob);
    BCRYPT_KEY_HANDLE k = NULL;
    NTSTATUS st;
    char t[64];
    __try {
        st = BCryptImportKey(a, ik, type, &k, NULL, 0, blob, n, 0);
    } __except (1) {
        printf("import %s fault\n", tag);
        return NULL;
    }
    printf("import %s len=%lu st=0x%08lx\n", tag, n, (unsigned long)st);
    if (!NT_SUCCESS(st))
        return NULL;
    sprintf(t, "import %s kdb", tag);
    exp1(t, k, NULL, BCRYPT_KEY_DATA_BLOB, 512);
    return k;
}

static void kbuf(BCryptBuffer *b, ULONG type, const void *p, ULONG n)
{
    b->BufferType = type;
    b->pvBuffer = (PVOID)p;
    b->cbBuffer = n;
}

static void kname(BCryptBuffer *b, LPCWSTR name)
{
    kbuf(b, KDF_HASH_ALGORITHM, name, (ULONG)(wcslen(name) + 1) * 2);
}

static void round_i_names(void)
{
    static const LPCWSTR names[] = {BCRYPT_AES_CMAC_ALGORITHM, BCRYPT_AES_GMAC_ALGORITHM, BCRYPT_TLS1_1_KDF_ALGORITHM,
                                    BCRYPT_TLS1_2_KDF_ALGORITHM, BCRYPT_SP80056A_CONCAT_ALGORITHM, BCRYPT_CAPI_KDF_ALGORITHM,
                                    L"aes-cmac", L"Aes-Gmac", L"tls1_2_kdf"};
    BCRYPT_ALG_HANDLE a;
    NTSTATUS st;
    int i;
    printf("round i\n");
    for (i = 0; i < sizeof names / sizeof names[0]; i++) {
        char who[40];
        a = NULL;
        st = BCryptOpenAlgorithmProvider(&a, names[i], NULL, 0);
        printf("open %ls st=0x%08lx\n", names[i], (unsigned long)st);
        sprintf(who, "%ls", names[i]);
        if (NT_SUCCESS(st)) {
            if (i < 6)
                props(who, a);
            BCryptCloseAlgorithmProvider(a, 0);
        }
    }
    a = NULL;
    st = BCryptOpenAlgorithmProvider(&a, BCRYPT_AES_CMAC_ALGORITHM, NULL, BCRYPT_ALG_HANDLE_HMAC_FLAG);
    printf("open AES-CMAC hmacflag st=0x%08lx\n", (unsigned long)st);
    if (NT_SUCCESS(st)) BCryptCloseAlgorithmProvider(a, 0);
    props("CMAC_H", BCRYPT_AES_CMAC_ALG_HANDLE);
    props("GMAC_H", BCRYPT_AES_GMAC_ALG_HANDLE);
    props("CAPI_H", BCRYPT_CAPI_KDF_ALG_HANDLE);
    props("CONCAT_H", BCRYPT_SP80056A_CONCAT_ALG_HANDLE);
    props("TLS11_H", BCRYPT_TLS1_1_KDF_ALG_HANDLE);
    props("TLS12_H", BCRYPT_TLS1_2_KDF_ALG_HANDLE);
    props("XTS_H", BCRYPT_XTS_AES_ALG_HANDLE);
    props("DESX_221", (BCRYPT_ALG_HANDLE)(ULONG_PTR)0x221);
    props("DESX_231", (BCRYPT_ALG_HANDLE)(ULONG_PTR)0x231);
    props("DESX_241", (BCRYPT_ALG_HANDLE)(ULONG_PTR)0x241);
    props("UNK_2E1", (BCRYPT_ALG_HANDLE)(ULONG_PTR)0x2e1);
    setp("i CMAC_H set", BCRYPT_AES_CMAC_ALG_HANDLE, BCRYPT_CHAINING_MODE, BCRYPT_CHAIN_MODE_ECB, 32);
    st = BCryptCloseAlgorithmProvider(BCRYPT_AES_CMAC_ALG_HANDLE, 0);
    printf("close CMAC_H st=0x%08lx\n", (unsigned long)st);
}

static void round_i_cmac(void)
{
    static const char *const K128 = "2b7e151628aed2a6abf7158809cf4f3c";
    static const char *const K192 = "8e73b0f7da0e6452c810f32b809079e562f8ead2522c6b7b";
    static const char *const K256 = "603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4";
    static const char *const M16 = "6bc1bee22e409f96e93d7e117393172a";
    static const char *const M40 = "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e5130c81c46a35ce411";
    static const char *const M64 = "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e5130c81c46a35ce411e5fbc1191a0a52eff69f2445df4f9b17ad2b417be66c3710";
    BCRYPT_HASH_HANDLE h, d;
    BCRYPT_ALG_HANDLE a = NULL;
    BCRYPT_KEY_HANDLE k;
    NTSTATUS st;
    hone("i cmac128 empty", BCRYPT_AES_CMAC_ALG_HANDLE, K128, "", 16);
    hone("i cmac128 m16", BCRYPT_AES_CMAC_ALG_HANDLE, K128, M16, 16);
    hone("i cmac128 m40", BCRYPT_AES_CMAC_ALG_HANDLE, K128, M40, 16);
    hone("i cmac128 m64", BCRYPT_AES_CMAC_ALG_HANDLE, K128, M64, 16);
    hone("i cmac192 empty", BCRYPT_AES_CMAC_ALG_HANDLE, K192, "", 16);
    hone("i cmac192 m40", BCRYPT_AES_CMAC_ALG_HANDLE, K192, M40, 16);
    hone("i cmac256 empty", BCRYPT_AES_CMAC_ALG_HANDLE, K256, "", 16);
    hone("i cmac256 m64", BCRYPT_AES_CMAC_ALG_HANDLE, K256, M64, 16);
    hone("i cmac out8", BCRYPT_AES_CMAC_ALG_HANDLE, K128, M16, 8);
    hone("i cmac out17", BCRYPT_AES_CMAC_ALG_HANDLE, K128, M16, 17);
    hone("i cmac key15", BCRYPT_AES_CMAC_ALG_HANDLE, "2b7e151628aed2a6abf7158809cf4f", M16, 16);
    hone("i cmac key20", BCRYPT_AES_CMAC_ALG_HANDLE, "2b7e151628aed2a6abf7158809cf4f3c00000000", M16, 16);
    hone("i cmac key33", BCRYPT_AES_CMAC_ALG_HANDLE, "603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff400", "", 16);
    hone("i cmac key40", BCRYPT_AES_CMAC_ALG_HANDLE, "603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff400112233445566", "", 16);
    hone("i cmac nokey", BCRYPT_AES_CMAC_ALG_HANDLE, "", M16, 16);
    h = mkhash("i cmac", BCRYPT_AES_CMAC_ALG_HANDLE, K128, 0);
    props("CMAChash", h);
    hdata("i cmac d1", h, "6bc1bee22e");
    hdata("i cmac d2", h, "409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51");
    hdata("i cmac d0", h, "");
    hdata("i cmac d3", h, "30c81c46a35ce411");
    if (h) {
        d = NULL;
        st = BCryptDuplicateHash(h, &d, NULL, 0, 0);
        printf("i cmac dup st=0x%08lx\n", (unsigned long)st);
        hfin("i cmac dup fin", NT_SUCCESS(st) ? d : NULL, 16);
        if (NT_SUCCESS(st)) BCryptDestroyHash(d);
    }
    hfin("i cmac fin15", h, 15);
    hfin("i cmac fin", h, 16);
    hdata("i cmac again", h, M16);
    hfin("i cmac fin2", h, 16);
    hfin("i cmac fin3", h, 16);
    if (h) BCryptDestroyHash(h);
    h = mkhash("i cmac reuse", BCRYPT_AES_CMAC_ALG_HANDLE, K128, BCRYPT_HASH_REUSABLE_FLAG);
    hdata("i cmac reuse d", h, M16);
    hfin("i cmac reuse fin", h, 16);
    hdata("i cmac reuse d2", h, M16);
    hfin("i cmac reuse fin2", h, 16);
    if (h) BCryptDestroyHash(h);
    h = mkhash("i cmac key24", BCRYPT_AES_CMAC_ALG_HANDLE, K192, 0);
    prop1("i cmac key24", h, L"KeyLength");
    if (h) BCryptDestroyHash(h);
    h = mkhash("i cmac key15", BCRYPT_AES_CMAC_ALG_HANDLE, "2b7e151628aed2a6abf7158809cf4f", 0);
    h = mkhash("i cmac nokey", BCRYPT_AES_CMAC_ALG_HANDLE, "", 0);
    if (h) BCryptDestroyHash(h);
    h = mkhash("i cmac badflag", BCRYPT_AES_CMAC_ALG_HANDLE, K128, 1);
    if (h) BCryptDestroyHash(h);
    BCryptOpenAlgorithmProvider(&a, BCRYPT_AES_CMAC_ALGORITHM, NULL, 0);
    hone("i cmac named", a, K128, M16, 16);
    h = mkhash("i cmac named", a, K128, 0);
    hdata("i cmac named d", h, M40);
    hfin("i cmac named fin", h, 16);
    if (h) BCryptDestroyHash(h);
    k = mk("i cmac genkey", a, K128);
    if (k) BCryptDestroyKey(k);
    if (a) BCryptCloseAlgorithmProvider(a, 0);
}

static void round_i_gmac(void)
{
    static const char *const K = "77be63708971c4e240d1cb79e8d77feb";
    static const char *const AAD = "7a43ec1d9c0a5a78a0b16533a6213cab";
    UCHAR iv[32];
    ULONG n;
    BCRYPT_HASH_HANDLE h;
    hone("i gmac oneshot", BCRYPT_AES_GMAC_ALG_HANDLE, K, AAD, 16);
    h = mkhash("i gmac", BCRYPT_AES_GMAC_ALG_HANDLE, K, 0);
    props("GMAChash", h);
    prop1("i gmac", h, L"IV");
    hdata("i gmac noiv d", h, AAD);
    hfin("i gmac noiv fin", h, 16);
    n = unhex("e0e00f19fed7ba0136a797f3", iv);
    setp("i gmac iv12", h, L"IV", iv, n);
    prop1("i gmac after iv", h, L"IV");
    hdata("i gmac d", h, AAD);
    hfin("i gmac fin", h, 16);
    hdata("i gmac d again", h, AAD);
    hfin("i gmac fin again", h, 16);
    setp("i gmac iv12b", h, L"IV", iv, n);
    hdata("i gmac d split1", h, "7a43ec1d9c");
    hdata("i gmac d split2", h, "0a5a78a0b16533a6213cab");
    hfin("i gmac fin split", h, 16);
    setp("i gmac iv12c", h, L"IV", iv, n);
    hdata("i gmac d c", h, AAD);
    hfin("i gmac fin12", h, 12);
    hfin("i gmac fin17", h, 17);
    hfin("i gmac fin16", h, 16);
    setp("i gmac iv12d", h, L"IV", iv, n);
    hdata("i gmac d d", h, AAD);
    setp("i gmac iv mid", h, L"IV", iv, n);
    hfin("i gmac fin mid", h, 16);
    n = unhex("cafebabefacedbad", iv);
    setp("i gmac iv8", h, L"IV", iv, n);
    hdata("i gmac d8", h, AAD);
    hfin("i gmac fin8", h, 16);
    n = unhex("cafebabefacedbaddecaf88812345678", iv);
    setp("i gmac iv16", h, L"IV", iv, n);
    hdata("i gmac d16", h, AAD);
    hfin("i gmac fin16b", h, 16);
    n = unhex("cafebabefacedbaddecaf8", iv);
    setp("i gmac iv11", h, L"IV", iv, n);
    n = unhex("cafebabefacedbaddecaf88812345678aa", iv);
    setp("i gmac iv17", h, L"IV", iv, n);
    setp("i gmac iv0", h, L"IV", iv, 0);
    if (h) BCryptDestroyHash(h);
    /* GMAC of the GCM vector's data: key, nonce, AAD of test case 4, no plaintext. */
    h = mkhash("i gmac tc4", BCRYPT_AES_GMAC_ALG_HANDLE, "feffe9928665731c6d6a8f9467308308", 0);
    n = unhex("cafebabefacedbaddecaf888", iv);
    setp("i gmac tc4 iv", h, L"IV", iv, n);
    hdata("i gmac tc4 d", h, "feedfacedeadbeeffeedfacedeadbeefabaddad2");
    hfin("i gmac tc4 fin", h, 16);
    if (h) BCryptDestroyHash(h);
    h = mkhash("i gmac key32", BCRYPT_AES_GMAC_ALG_HANDLE, "feffe9928665731c6d6a8f9467308308feffe9928665731c6d6a8f9467308308", 0);
    setp("i gmac key32 iv", h, L"IV", iv, 12);
    hdata("i gmac key32 d", h, "feedfacedeadbeeffeedfacedeadbeefabaddad2");
    hfin("i gmac key32 fin", h, 16);
    if (h) BCryptDestroyHash(h);
    h = mkhash("i gmac key15", BCRYPT_AES_GMAC_ALG_HANDLE, "feffe9928665731c6d6a8f94673083", 0);
    h = mkhash("i gmac reuse", BCRYPT_AES_GMAC_ALG_HANDLE, K, BCRYPT_HASH_REUSABLE_FLAG);
    n = unhex("e0e00f19fed7ba0136a797f3", iv);
    setp("i gmac reuse iv", h, L"IV", iv, n);
    hdata("i gmac reuse d", h, AAD);
    hfin("i gmac reuse fin", h, 16);
    hdata("i gmac reuse d2", h, AAD);
    hfin("i gmac reuse fin2", h, 16);
    if (h) BCryptDestroyHash(h);
}

static void round_i_wrap(void)
{
    BCRYPT_KEY_HANDLE kek, kek256, k, k24, k32, kd, k3, krc4, kcbc, kgcm, kdes3, w;
    BCRYPT_ALG_HANDLE a = NULL;
    /* RFC 3394 4.1 to 4.6. */
    kek = mk("i kek128", BCRYPT_AES_ECB_ALG_HANDLE, "000102030405060708090a0b0c0d0e0f");
    kek256 = mk("i kek256", BCRYPT_AES_ECB_ALG_HANDLE, "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
    k = mk("i wk16", BCRYPT_AES_CBC_ALG_HANDLE, "00112233445566778899aabbccddeeff");
    k24 = mk("i wk24", BCRYPT_AES_CBC_ALG_HANDLE, "00112233445566778899aabbccddeeff0001020304050607");
    k32 = mk("i wk32", BCRYPT_AES_CBC_ALG_HANDLE, "00112233445566778899aabbccddeeff000102030405060708090a0b0c0d0e0f");
    exp1("i wrap q", k, kek, BCRYPT_AES_WRAP_KEY_BLOB, -1);
    exp1("i wrap", k, kek, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    exp1("i wrap short", k, kek, BCRYPT_AES_WRAP_KEY_BLOB, 23);
    exp1("i wrap 16by256", k, kek256, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    exp1("i wrap 24by256", k24, kek256, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    exp1("i wrap 32by256", k32, kek256, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    exp1("i wrap self", kek, kek, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    exp1("i wrap kdb withkey", k, kek, BCRYPT_KEY_DATA_BLOB, 512);
    exp1("i wrap opaque withkey", k, kek, BCRYPT_OPAQUE_KEY_BLOB, 512);
    kcbc = mk("i kekcbc", BCRYPT_AES_CBC_ALG_HANDLE, "000102030405060708090a0b0c0d0e0f");
    exp1("i wrap kekcbc", k, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    kgcm = mk("i kekgcm", BCRYPT_AES_GCM_ALG_HANDLE, "000102030405060708090a0b0c0d0e0f");
    exp1("i wrap kekgcm", k, kgcm, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    kdes3 = mk("i kek3des", BCRYPT_3DES_ECB_ALG_HANDLE, "0123456789abcdef23456789abcdef01456789abcdef0123");
    exp1("i wrap kek3des", k, kdes3, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    kd = mk("i wkdes", BCRYPT_DES_CBC_ALG_HANDLE, "133457799bbcdff1");
    exp1("i wrap des", kd, kek, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    k3 = mk("i wk3des", BCRYPT_3DES_CBC_ALG_HANDLE, "0123456789abcdef23456789abcdef01456789abcdef0123");
    exp1("i wrap 3des", k3, kek, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    krc4 = mk("i wkrc4", BCRYPT_RC4_ALG_HANDLE, "4b65794b65");
    exp1("i wrap rc4", krc4, kek, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    exp1("i wrap rc4 kdb", krc4, NULL, BCRYPT_KEY_DATA_BLOB, 512);
    /* Import: the RFC's wrapped key, one with a byte changed, short ones. */
    w = imp1("i unwrap", BCRYPT_AES_ECB_ALG_HANDLE, kek, BCRYPT_AES_WRAP_KEY_BLOB, "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5");
    if (w) {
        props("i unwrapped", w);
        BCryptDestroyKey(w);
    }
    w = imp1("i unwrap cbc", BCRYPT_AES_CBC_ALG_HANDLE, kek, BCRYPT_AES_WRAP_KEY_BLOB, "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5");
    if (w) BCryptDestroyKey(w);
    w = imp1("i unwrap bad", BCRYPT_AES_ECB_ALG_HANDLE, kek, BCRYPT_AES_WRAP_KEY_BLOB, "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe6");
    w = imp1("i unwrap wrongkek", BCRYPT_AES_ECB_ALG_HANDLE, kek256, BCRYPT_AES_WRAP_KEY_BLOB, "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5");
    w = imp1("i unwrap nokek", BCRYPT_AES_ECB_ALG_HANDLE, NULL, BCRYPT_AES_WRAP_KEY_BLOB, "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5");
    w = imp1("i unwrap 16", BCRYPT_AES_ECB_ALG_HANDLE, kek, BCRYPT_AES_WRAP_KEY_BLOB, "1fa68b0a8112b447aef34bd8fb5a7b82");
    w = imp1("i unwrap 23", BCRYPT_AES_ECB_ALG_HANDLE, kek, BCRYPT_AES_WRAP_KEY_BLOB, "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cf");
    w = imp1("i unwrap 8", BCRYPT_AES_ECB_ALG_HANDLE, kek, BCRYPT_AES_WRAP_KEY_BLOB, "1fa68b0a8112b447");
    w = imp1("i unwrap 32", BCRYPT_AES_ECB_ALG_HANDLE, kek256, BCRYPT_AES_WRAP_KEY_BLOB,
             "28c9f404c4b810f4cbccb35cfb87f8263f5786e2d80ed326cbc7f0e71a99f43bfb988b9b7a02dd21");
    if (w) BCryptDestroyKey(w);
    w = imp1("i unwrap 24", BCRYPT_AES_ECB_ALG_HANDLE, kek256, BCRYPT_AES_WRAP_KEY_BLOB,
             "a8f9bc1612c68b3ff6e6f4fbe30e71e4769c8b80a32cb8958cd5d17d6b254da1");
    if (w) BCryptDestroyKey(w);
    w = imp1("i unwrap into des", BCRYPT_DES_ECB_ALG_HANDLE, kek, BCRYPT_AES_WRAP_KEY_BLOB, "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5");
    if (w) BCryptDestroyKey(w);
    w = imp1("i unwrap into 3des112", BCRYPT_3DES_112_ECB_ALG_HANDLE, kek, BCRYPT_AES_WRAP_KEY_BLOB, "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5");
    if (w) BCryptDestroyKey(w);
    w = imp1("i unwrap kek3des", BCRYPT_AES_ECB_ALG_HANDLE, kdes3, BCRYPT_AES_WRAP_KEY_BLOB, "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5");
    w = imp1("i kdb withkey", BCRYPT_AES_ECB_ALG_HANDLE, kek, BCRYPT_KEY_DATA_BLOB, "4b44424d010000001000000000112233445566778899aabbccddeeff");
    if (w) BCryptDestroyKey(w);
    BCryptOpenAlgorithmProvider(&a, BCRYPT_AES_ALGORITHM, NULL, 0);
    w = imp1("i unwrap named", a, kek, BCRYPT_AES_WRAP_KEY_BLOB, "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5");
    if (w) {
        prop1("i unwrap named", w, L"ChainingMode");
        BCryptDestroyKey(w);
    }
    if (a) BCryptCloseAlgorithmProvider(a, 0);
    if (k) BCryptDestroyKey(k);
    if (k24) BCryptDestroyKey(k24);
    if (k32) BCryptDestroyKey(k32);
    if (kd) BCryptDestroyKey(kd);
    if (k3) BCryptDestroyKey(k3);
    if (krc4) BCryptDestroyKey(krc4);
    if (kcbc) BCryptDestroyKey(kcbc);
    if (kgcm) BCryptDestroyKey(kgcm);
    if (kdes3) BCryptDestroyKey(kdes3);
    if (kek) BCryptDestroyKey(kek);
    if (kek256) BCryptDestroyKey(kek256);
}

static void round_i_desx(void)
{
    BCRYPT_ALG_HANDLE a = NULL;
    BCRYPT_KEY_HANDLE k;
    static const char *const KX = "0123456789abcdeff1e0d3c2b5a49786fedcba9876543210";
    /* OpenSSL's DESX-CBC vector. */
    static const char *const PX = "37363534333231204e6f77206973207468652074696d6520666f722000000000";
    BCryptOpenAlgorithmProvider(&a, BCRYPT_DESX_ALGORITHM, NULL, 0);
    k = mk("i desx", a, KX);
    props("DESXkey", k);
    run("i desx cbc", BCryptEncrypt, k, PX, NULL, "fedcba9876543210", 512, 0);
    run("i desx cbc dec", BCryptDecrypt, k, "846b2914851e9a2954732f8aa0a611c115cdc2d7951b1053a63c5e03b21aa3c4", NULL,
        "fedcba9876543210", 512, 0);
    run("i desx cbc pad", BCryptEncrypt, k, "3736353433323120", NULL, "fedcba9876543210", 512, BCRYPT_BLOCK_PADDING);
    exp1("i desx kdb", k, NULL, BCRYPT_KEY_DATA_BLOB, 512);
    if (k) BCryptDestroyKey(k);
    k = mk("i desx16", a, "0123456789abcdeff1e0d3c2b5a49786");
    k = mk("i desx32", a, "0123456789abcdeff1e0d3c2b5a49786fedcba987654321000112233445566");
    if (k) {
        exp1("i desx32 kdb", k, NULL, BCRYPT_KEY_DATA_BLOB, 512);
        BCryptDestroyKey(k);
    }
    setmode("i desx ECB", a, BCRYPT_CHAIN_MODE_ECB, 1);
    /* The whitening keys' order: zeros, then all ones in one of them. */
    k = mk("i desx w00", a, "133457799bbcdff100000000000000000000000000000000");
    run("i desx w00 enc", BCryptEncrypt, k, "0123456789abcdef", NULL, NULL, 512, 0);
    if (k) BCryptDestroyKey(k);
    k = mk("i desx wf0", a, "133457799bbcdff1ffffffffffffffff0000000000000000");
    run("i desx wf0 enc", BCryptEncrypt, k, "0123456789abcdef", NULL, NULL, 512, 0);
    if (k) BCryptDestroyKey(k);
    k = mk("i desx w0f", a, "133457799bbcdff10000000000000000ffffffffffffffff");
    run("i desx w0f enc", BCryptEncrypt, k, "0123456789abcdef", NULL, NULL, 512, 0);
    if (k) BCryptDestroyKey(k);
    k = mk("i desx ecb", a, KX);
    run("i desx ecb enc", BCryptEncrypt, k, PX, NULL, NULL, 512, 0);
    run("i desx ecb dec", BCryptDecrypt, k, PX, NULL, NULL, 512, 0);
    if (k) BCryptDestroyKey(k);
    setmode("i desx CFB", a, BCRYPT_CHAIN_MODE_CFB, 1);
    k = mk("i desx cfb", a, KX);
    run("i desx cfb enc", BCryptEncrypt, k, "373635343332312041", NULL, "fedcba9876543210", 512, 0);
    if (k) BCryptDestroyKey(k);
    setmode("i desx GCM", a, BCRYPT_CHAIN_MODE_GCM, 1);
    if (a) BCryptCloseAlgorithmProvider(a, 0);
    k = mk("i desx 221", (BCRYPT_ALG_HANDLE)(ULONG_PTR)0x221, KX);
    if (k) BCryptDestroyKey(k);
}

static void round_i_xts(void)
{
    BCRYPT_ALG_HANDLE a = NULL;
    BCRYPT_KEY_HANDLE k;
    ULONG v;
    /* IEEE 1619 vectors 1, 2 and 15 (ciphertext stealing). */
    static const char *const Z32 = "0000000000000000000000000000000000000000000000000000000000000000";
    static const char *const K2 = "1111111111111111111111111111111122222222222222222222222222222222";
    static const char *const P2 = "4444444444444444444444444444444444444444444444444444444444444444";
    BCryptOpenAlgorithmProvider(&a, BCRYPT_XTS_AES_ALGORITHM, NULL, 0);
    k = mk("i xts", a, Z32);
    props("XTSkey", k);
    run("i xts enc nombl", BCryptEncrypt, k, Z32, NULL, "0000000000000000", 512, 0);
    v = 32;
    setp("i xts MBL32", k, BCRYPT_MESSAGE_BLOCK_LENGTH, &v, 4);
    prop1("i xts after MBL", k, L"MessageBlockLength");
    run("i xts enc", BCryptEncrypt, k, Z32, NULL, "0000000000000000", 512, 0);
    run("i xts enc iv16", BCryptEncrypt, k, Z32, NULL, "00000000000000000000000000000000", 512, 0);
    run("i xts enc iv4", BCryptEncrypt, k, Z32, NULL, "00000000", 512, 0);
    run("i xts enc noiv", BCryptEncrypt, k, Z32, NULL, NULL, 512, 0);
    run("i xts enc two", BCryptEncrypt, k, "00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000", NULL, "0000000000000000", 512, 0);
    run("i xts enc 16", BCryptEncrypt, k, "00000000000000000000000000000000", NULL, "0000000000000000", 512, 0);
    run("i xts enc pad", BCryptEncrypt, k, Z32, NULL, "0000000000000000", 512, BCRYPT_BLOCK_PADDING);
    run("i xts q", BCryptEncrypt, k, Z32, NULL, "0000000000000000", -1, 0);
    run("i xts short", BCryptEncrypt, k, Z32, NULL, "0000000000000000", 16, 0);
    run("i xts dec", BCryptDecrypt, k, "917cf69ebd68b2ec9b9fe9a3eadda692cd43d2f59598ed858c02c2652fbf922e", NULL, "0000000000000000", 512, 0);
    v = 16;
    setp("i xts MBL16", k, BCRYPT_MESSAGE_BLOCK_LENGTH, &v, 4);
    run("i xts mbl16 enc", BCryptEncrypt, k, Z32, NULL, "0000000000000000", 512, 0);
    v = 17;
    setp("i xts MBL17", k, BCRYPT_MESSAGE_BLOCK_LENGTH, &v, 4);
    prop1("i xts after MBL17", k, L"MessageBlockLength");
    run("i xts mbl17 enc", BCryptEncrypt, k, "0000000000000000000000000000000000", NULL, "0000000000000000", 512, 0);
    v = 0;
    setp("i xts MBL0", k, BCRYPT_MESSAGE_BLOCK_LENGTH, &v, 4);
    v = 15;
    setp("i xts MBL15", k, BCRYPT_MESSAGE_BLOCK_LENGTH, &v, 4);
    v = 4096;
    setp("i xts MBL4096", k, BCRYPT_MESSAGE_BLOCK_LENGTH, &v, 4);
    v = 0x1000000;
    setp("i xts MBLbig", k, BCRYPT_MESSAGE_BLOCK_LENGTH, &v, 4);
    setmode("i xts CBC", k, BCRYPT_CHAIN_MODE_CBC, 1);
    if (k) BCryptDestroyKey(k);
    k = mk("i xts2", BCRYPT_XTS_AES_ALG_HANDLE, K2);
    v = 32;
    setp("i xts2 MBL32", k, BCRYPT_MESSAGE_BLOCK_LENGTH, &v, 4);
    run("i xts2 enc", BCryptEncrypt, k, P2, NULL, "3333333333000000", 512, 0);
    run("i xts2 dec", BCryptDecrypt, k, "c454185e6a16936e39334038acef838bfb186fff7480adc4289382ecd6d394f0", NULL, "3333333333000000", 512, 0);
    v = 16;
    setp("i xts2 MBL16", k, BCRYPT_MESSAGE_BLOCK_LENGTH, &v, 4);
    run("i xts2 mbl16 enc", BCryptEncrypt, k, P2, NULL, "3333333333000000", 512, 0);
    if (k) BCryptDestroyKey(k);
    k = mk("i xts15", BCRYPT_XTS_AES_ALG_HANDLE, "fffefdfcfbfaf9f8f7f6f5f4f3f2f1f0bfbebdbcbbbab9b8b7b6b5b4b3b2b1b0");
    v = 17;
    setp("i xts15 MBL17", k, BCRYPT_MESSAGE_BLOCK_LENGTH, &v, 4);
    run("i xts15 enc", BCryptEncrypt, k, "000102030405060708090a0b0c0d0e0f10", NULL, "9a78563412000000", 512, 0);
    v = 20;
    setp("i xts15 MBL20", k, BCRYPT_MESSAGE_BLOCK_LENGTH, &v, 4);
    run("i xts15 enc20", BCryptEncrypt, k, "000102030405060708090a0b0c0d0e0f10111213", NULL, "9a78563412000000", 512, 0);
    if (k) BCryptDestroyKey(k);
    k = mk("i xts48", BCRYPT_XTS_AES_ALG_HANDLE, "000102030405060708090a0b0c0d0e0f000102030405060708090a0b0c0d0e0f000102030405060708090a0b0c0d0e0f");
    if (k) BCryptDestroyKey(k);
    k = mk("i xts128b", BCRYPT_XTS_AES_ALG_HANDLE, "2718281828459045235360287471352662497757247093699959574966967627314159265358979323846264338327950288419716939937510582097494459230781640628620899862803482534211706798214808651328230664709384460955058223172535940812848111745028410270193852110555964462294895493038196");
    k = mk("i xts64", BCRYPT_XTS_AES_ALG_HANDLE, "27182818284590452353602874713526624977572470936999595749669676273141592653589793238462643383279502884197169399375105820974944592");
    if (k) {
        props("XTSkey64", k);
        v = 32;
        setp("i xts64 MBL32", k, BCRYPT_MESSAGE_BLOCK_LENGTH, &v, 4);
        run("i xts64 enc", BCryptEncrypt, k, "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f", NULL, "ff00000000000000", 512, 0);
        BCryptDestroyKey(k);
    }
    k = mk("i xts16", BCRYPT_XTS_AES_ALG_HANDLE, "000102030405060708090a0b0c0d0e0f");
    k = mk("i xts33", BCRYPT_XTS_AES_ALG_HANDLE, "000102030405060708090a0b0c0d0e0f000102030405060708090a0b0c0d0e0f00");
    if (k) BCryptDestroyKey(k);
    k = mk("i xts same", BCRYPT_XTS_AES_ALG_HANDLE, "000102030405060708090a0b0c0d0e0f000102030405060708090a0b0c0d0e0f");
    if (k) {
        exp1("i xts same kdb", k, NULL, BCRYPT_KEY_DATA_BLOB, 512);
        BCryptDestroyKey(k);
    }
    if (a) BCryptCloseAlgorithmProvider(a, 0);
}

static void round_i_kdfs(void)
{
    BCRYPT_KEY_HANDLE k;
    BCryptBuffer b[8];
    UCHAR seed[80], label[32], z[64], alg[32], u[16], v[16], pub[8];
    ULONG sn, ln, zn, an, un, vn, pn;
    static const char *const MS = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f";
    ULONG proto = 0x0303;
    sn = unhex("a0a1a2a3a4a5a6a7a8a9aaabacadaeafb0b1b2b3b4b5b6b7b8b9babbbcbdbebfc0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7d8d9dadbdcdddedf", seed);
    ln = unhex("6d617374657220736563726574", label); /* "master secret" */
    /* TLS 1.0/1.1's PRF. */
    k = mk("i tls11", BCRYPT_TLS1_1_KDF_ALG_HANDLE, MS);
    props("TLS11key", k);
    kbuf(&b[0], KDF_TLS_PRF_LABEL, label, ln);
    kbuf(&b[1], KDF_TLS_PRF_SEED, seed, sn);
    kdf_run("i tls11 48", k, b, 2, 48);
    kdf_run("i tls11 100", k, b, 2, 100);
    kdf_run("i tls11 nolabel", k, b + 1, 1, 48);
    kdf_run("i tls11 noseed", k, b, 1, 48);
    kdf_run("i tls11 noparams", k, b, (ULONG)-1, 48);
    kbuf(&b[1], KDF_TLS_PRF_SEED, seed, 32);
    kdf_run("i tls11 seed32", k, b, 2, 48);
    kbuf(&b[1], KDF_TLS_PRF_SEED, seed, 65);
    kdf_run("i tls11 seed65", k, b, 2, 48);
    kbuf(&b[1], KDF_TLS_PRF_SEED, seed, sn);
    kname(&b[2], BCRYPT_SHA256_ALGORITHM);
    kdf_run("i tls11 hash", k, b, 3, 48);
    kbuf(&b[2], KDF_TLS_PRF_PROTOCOL, &proto, 4);
    kdf_run("i tls11 proto", k, b, 3, 48);
    kbuf(&b[0], KDF_TLS_PRF_LABEL, label, 0);
    kdf_run("i tls11 label0", k, b, 2, 48);
    if (k) BCryptDestroyKey(k);
    k = mk("i tls11 odd", BCRYPT_TLS1_1_KDF_ALG_HANDLE, "000102030405060708090a0b0c0d0e0f1011121314151617181920212223242526");
    kbuf(&b[0], KDF_TLS_PRF_LABEL, label, ln);
    kdf_run("i tls11 odd", k, b, 2, 48);
    if (k) BCryptDestroyKey(k);
    k = mk("i tls11 0", BCRYPT_TLS1_1_KDF_ALG_HANDLE, "");
    if (k) BCryptDestroyKey(k);
    /* TLS 1.2's. */
    k = mk("i tls12", BCRYPT_TLS1_2_KDF_ALG_HANDLE, MS);
    kdf_run("i tls12 nohash", k, b, 2, 48);
    kname(&b[2], BCRYPT_SHA256_ALGORITHM);
    kdf_run("i tls12 sha256", k, b, 3, 48);
    kdf_run("i tls12 sha256 100", k, b, 3, 100);
    kname(&b[2], BCRYPT_SHA384_ALGORITHM);
    kdf_run("i tls12 sha384", k, b, 3, 48);
    kname(&b[2], BCRYPT_SHA512_ALGORITHM);
    kdf_run("i tls12 sha512", k, b, 3, 48);
    kname(&b[2], BCRYPT_SHA1_ALGORITHM);
    kdf_run("i tls12 sha1", k, b, 3, 48);
    kname(&b[2], BCRYPT_MD5_ALGORITHM);
    kdf_run("i tls12 md5", k, b, 3, 48);
    kname(&b[2], L"sha256");
    kdf_run("i tls12 lower", k, b, 3, 48);
    kname(&b[2], BCRYPT_SHA256_ALGORITHM);
    kbuf(&b[1], KDF_TLS_PRF_SEED, seed, 32);
    kdf_run("i tls12 seed32", k, b, 3, 48);
    kbuf(&b[1], KDF_TLS_PRF_SEED, seed, sn);
    kdf_run("i tls12 nolabel", k, b + 1, 2, 48);
    if (k) BCryptDestroyKey(k);
    /* The TLS 1.2 PRF vector posted to the TLS list (16-byte seed). */
    k = mk("i tls12v", BCRYPT_TLS1_2_KDF_ALG_HANDLE, "9bbe436ba940f017b17652849a71db35");
    sn = unhex("a0ba9f936cda311827a6f796ffd5198c", seed);
    ln = unhex("74657374206c6162656c", label);
    kbuf(&b[0], KDF_TLS_PRF_LABEL, label, ln);
    kbuf(&b[1], KDF_TLS_PRF_SEED, seed, sn);
    kname(&b[2], BCRYPT_SHA256_ALGORITHM);
    kdf_run("i tls12v", k, b, 3, 100);
    if (k) BCryptDestroyKey(k);
    /* SP 800-56A's concatenation KDF: RFC 7518's ECDH-ES example. */
    zn = unhex("9e56d91d817135d372834283bf84269cfb316ea3da806a48f6daa7798cfe90c4", z);
    an = unhex("000000074131323847434d", alg);
    un = unhex("00000005416c696365", u);
    vn = unhex("00000003426f62", v);
    pn = unhex("00000080", pub);
    (void)zn;
    k = mk("i concat", BCRYPT_SP80056A_CONCAT_ALG_HANDLE, "9e56d91d817135d372834283bf84269cfb316ea3da806a48f6daa7798cfe90c4");
    props("CONCATkey", k);
    kname(&b[0], BCRYPT_SHA256_ALGORITHM);
    kbuf(&b[1], KDF_ALGORITHMID, alg, an);
    kbuf(&b[2], KDF_PARTYUINFO, u, un);
    kbuf(&b[3], KDF_PARTYVINFO, v, vn);
    kbuf(&b[4], KDF_SUPPPUBINFO, pub, pn);
    kdf_run("i concat", k, b, 5, 16);
    kdf_run("i concat 80", k, b, 5, 80);
    kdf_run("i concat nohash", k, b + 1, 4, 16);
    kdf_run("i concat onlyhash", k, b, 1, 16);
    kdf_run("i concat noparams", k, b, (ULONG)-1, 16);
    kdf_run("i concat nopub", k, b, 4, 16);
    kbuf(&b[5], KDF_SUPPPRIVINFO, "\x01\x02", 2);
    kdf_run("i concat priv", k, b, 6, 16);
    kname(&b[0], BCRYPT_SHA1_ALGORITHM);
    kdf_run("i concat sha1", k, b, 5, 32);
    kname(&b[0], BCRYPT_SHA512_ALGORITHM);
    kdf_run("i concat sha512", k, b, 5, 16);
    kname(&b[0], BCRYPT_MD5_ALGORITHM);
    kdf_run("i concat md5", k, b, 5, 16);
    kname(&b[0], BCRYPT_SHA256_ALGORITHM);
    kbuf(&b[1], KDF_ALGORITHMID, alg, 0);
    kdf_run("i concat alg0", k, b, 5, 16);
    if (k) BCryptDestroyKey(k);
    /* CAPI's CryptDeriveKey: the secret a hash value. */
    k = mk("i capi", BCRYPT_CAPI_KDF_ALG_HANDLE, "000102030405060708090a0b0c0d0e0f10111213");
    props("CAPIkey", k);
    kname(&b[0], BCRYPT_SHA1_ALGORITHM);
    kdf_run("i capi sha1 16", k, b, 1, 16);
    kdf_run("i capi sha1 20", k, b, 1, 20);
    kdf_run("i capi sha1 21", k, b, 1, 21);
    kdf_run("i capi sha1 32", k, b, 1, 32);
    kdf_run("i capi sha1 40", k, b, 1, 40);
    kdf_run("i capi sha1 41", k, b, 1, 41);
    kdf_run("i capi nohash", k, b, (ULONG)-1, 16);
    kname(&b[0], BCRYPT_SHA256_ALGORITHM);
    kdf_run("i capi sha256 32", k, b, 1, 32);
    kdf_run("i capi sha256 48", k, b, 1, 48);
    kname(&b[0], BCRYPT_MD5_ALGORITHM);
    kdf_run("i capi md5 24", k, b, 1, 24);
    kname(&b[0], BCRYPT_SHA512_ALGORITHM);
    kdf_run("i capi sha512 64", k, b, 1, 64);
    kdf_run("i capi sha512 100", k, b, 1, 100);
    if (k) BCryptDestroyKey(k);
    k = mk("i capi 32", BCRYPT_CAPI_KDF_ALG_HANDLE, "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
    kname(&b[0], BCRYPT_SHA1_ALGORITHM);
    kdf_run("i capi32 sha1 24", k, b, 1, 24);
    kname(&b[0], BCRYPT_SHA256_ALGORITHM);
    kdf_run("i capi32 sha256 48", k, b, 1, 48);
    if (k) BCryptDestroyKey(k);
    k = mk("i capi 4", BCRYPT_CAPI_KDF_ALG_HANDLE, "00010203");
    kname(&b[0], BCRYPT_SHA1_ALGORITHM);
    kdf_run("i capi4 sha1 24", k, b, 1, 24);
    if (k) BCryptDestroyKey(k);
}

static void round_i(void)
{
    round_i_names();
    round_i_cmac();
    round_i_gmac();
    round_i_wrap();
    round_i_desx();
    round_i_xts();
    round_i_kdfs();
}

/* Round j: round i's ECB key could not wrap; which modes can, the
 * wraps and unwraps with one that can; XTS-AES's other key sizes. */
static void round_j(void)
{
    static const char *const W = "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5";
    BCRYPT_KEY_HANDLE kcbc, kcfb, knamed, kecbn, kcbc256, k, k24, k32, kd, k3, k2, kr2, kx, w;
    BCRYPT_ALG_HANDLE a = NULL, b = NULL;
    ULONG v;
    printf("round j\n");
    kcbc = mk("j kekcbc", BCRYPT_AES_CBC_ALG_HANDLE, "000102030405060708090a0b0c0d0e0f");
    kcfb = mk("j kekcfb", BCRYPT_AES_CFB_ALG_HANDLE, "000102030405060708090a0b0c0d0e0f");
    BCryptOpenAlgorithmProvider(&a, BCRYPT_AES_ALGORITHM, NULL, 0);
    knamed = mk("j keknamed", a, "000102030405060708090a0b0c0d0e0f");
    BCryptOpenAlgorithmProvider(&b, BCRYPT_AES_ALGORITHM, NULL, 0);
    setmode("j named ECB", b, BCRYPT_CHAIN_MODE_ECB, 1);
    kecbn = mk("j kekecbnamed", b, "000102030405060708090a0b0c0d0e0f");
    kcbc256 = mk("j kekcbc256", BCRYPT_AES_CBC_ALG_HANDLE, "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
    k = mk("j wk16", BCRYPT_AES_ECB_ALG_HANDLE, "00112233445566778899aabbccddeeff");
    k24 = mk("j wk24", BCRYPT_AES_CBC_ALG_HANDLE, "00112233445566778899aabbccddeeff0001020304050607");
    k32 = mk("j wk32", BCRYPT_AES_GCM_ALG_HANDLE, "00112233445566778899aabbccddeeff000102030405060708090a0b0c0d0e0f");
    exp1("j wrap cfb", k, kcfb, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    exp1("j wrap named", k, knamed, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    exp1("j wrap ecbnamed", k, kecbn, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    exp1("j wrap q", k, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, -1);
    exp1("j wrap", k, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    exp1("j wrap exact", k, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, 24);
    exp1("j wrap short", k, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, 23);
    exp1("j wrap 16by256", k, kcbc256, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    exp1("j wrap 24by256", k24, kcbc256, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    exp1("j wrap 32by256", k32, kcbc256, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    exp1("j wrap self", kcbc, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    prop1("j kekcbc after", kcbc, L"IV");
    kd = mk("j wkdes", BCRYPT_DES_CBC_ALG_HANDLE, "133457799bbcdff1");
    exp1("j wrap des", kd, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    k3 = mk("j wk3des", BCRYPT_3DES_CBC_ALG_HANDLE, "0123456789abcdef23456789abcdef01456789abcdef0123");
    exp1("j wrap 3des", k3, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    k2 = mk("j wk3des112", BCRYPT_3DES_112_CBC_ALG_HANDLE, "0123456789abcdef23456789abcdef01");
    exp1("j wrap 3des112", k2, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    kr2 = mk("j wkrc2", BCRYPT_RC2_CBC_ALG_HANDLE, "88bca90e90875a7f0f79c384627bafb2");
    exp1("j wrap rc2", kr2, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    kx = mk("j wkxts", BCRYPT_XTS_AES_ALG_HANDLE, "00112233445566778899aabbccddeeff000102030405060708090a0b0c0d0e0f");
    exp1("j wrap xts", kx, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    exp1("j wrap by xts", k, kx, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    w = mk("j wkhkdf", BCRYPT_HKDF_ALG_HANDLE, "00112233445566778899aabbccddeeff");
    exp1("j wrap hkdf", w, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    if (w) BCryptDestroyKey(w);
    w = mk("j wkchacha", BCRYPT_CHACHA20_POLY1305_ALG_HANDLE, "00112233445566778899aabbccddeeff000102030405060708090a0b0c0d0e0f");
    exp1("j wrap chacha", w, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, 512);
    if (w) BCryptDestroyKey(w);
    w = imp1("j unwrap", BCRYPT_AES_ECB_ALG_HANDLE, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, W);
    if (w) {
        props("j unwrapped", w);
        BCryptDestroyKey(w);
    }
    w = imp1("j unwrap cfb", BCRYPT_AES_CBC_ALG_HANDLE, kcfb, BCRYPT_AES_WRAP_KEY_BLOB, W);
    if (w) BCryptDestroyKey(w);
    w = imp1("j unwrap ecbnamed", BCRYPT_AES_CBC_ALG_HANDLE, kecbn, BCRYPT_AES_WRAP_KEY_BLOB, W);
    if (w) BCryptDestroyKey(w);
    w = imp1("j unwrap gcm", BCRYPT_AES_GCM_ALG_HANDLE, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, W);
    if (w) {
        prop1("j unwrap gcm", w, L"ChainingMode");
        BCryptDestroyKey(w);
    }
    w = imp1("j unwrap bad", BCRYPT_AES_ECB_ALG_HANDLE, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe6");
    w = imp1("j unwrap badiv", BCRYPT_AES_ECB_ALG_HANDLE, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, "1fa68b0a8112b448aef34bd8fb5a7b829d3e862371d2cfe5");
    w = imp1("j unwrap wrongkek", BCRYPT_AES_ECB_ALG_HANDLE, kcbc256, BCRYPT_AES_WRAP_KEY_BLOB, W);
    w = imp1("j unwrap 16", BCRYPT_AES_ECB_ALG_HANDLE, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, "1fa68b0a8112b447aef34bd8fb5a7b82");
    w = imp1("j unwrap 23", BCRYPT_AES_ECB_ALG_HANDLE, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cf");
    w = imp1("j unwrap 25", BCRYPT_AES_ECB_ALG_HANDLE, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe500");
    w = imp1("j unwrap 0", BCRYPT_AES_ECB_ALG_HANDLE, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, "");
    w = imp1("j unwrap 32", BCRYPT_AES_ECB_ALG_HANDLE, kcbc256, BCRYPT_AES_WRAP_KEY_BLOB,
             "28c9f404c4b810f4cbccb35cfb87f8263f5786e2d80ed326cbc7f0e71a99f43bfb988b9b7a02dd21");
    if (w) BCryptDestroyKey(w);
    w = imp1("j unwrap 24", BCRYPT_AES_ECB_ALG_HANDLE, kcbc256, BCRYPT_AES_WRAP_KEY_BLOB,
             "a8f9bc1612c68b3ff6e6f4fbe30e71e4769c8b80a32cb8958cd5d17d6b254da1");
    if (w) BCryptDestroyKey(w);
    /* RFC 3394 4.3: 128 bits under a 256-bit KEK. */
    w = imp1("j unwrap 16by256", BCRYPT_AES_ECB_ALG_HANDLE, kcbc256, BCRYPT_AES_WRAP_KEY_BLOB,
             "64e8c3f9ce0f5ba263e9777905818a2a93c8191e7d6e8ae7");
    if (w) BCryptDestroyKey(w);
    w = imp1("j unwrap into des", BCRYPT_DES_ECB_ALG_HANDLE, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, W);
    if (w) BCryptDestroyKey(w);
    w = imp1("j unwrap into 3des112", BCRYPT_3DES_112_ECB_ALG_HANDLE, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, W);
    if (w) BCryptDestroyKey(w);
    w = imp1("j unwrap into rc4", BCRYPT_RC4_ALG_HANDLE, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, W);
    if (w) BCryptDestroyKey(w);
    w = imp1("j unwrap into xts", BCRYPT_XTS_AES_ALG_HANDLE, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, W);
    if (w) BCryptDestroyKey(w);
    w = imp1("j unwrap into hkdf", BCRYPT_HKDF_ALG_HANDLE, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, W);
    if (w) BCryptDestroyKey(w);
    w = imp1("j unwrap named", a, kcbc, BCRYPT_AES_WRAP_KEY_BLOB, W);
    if (w) BCryptDestroyKey(w);
    w = imp1("j opaque withkey", BCRYPT_AES_ECB_ALG_HANDLE, kcbc, BCRYPT_OPAQUE_KEY_BLOB, "00");
    prop1("j kekcbc after unwrap", kcbc, L"IV");
    if (k) BCryptDestroyKey(k);
    if (k24) BCryptDestroyKey(k24);
    if (k32) BCryptDestroyKey(k32);
    if (kd) BCryptDestroyKey(kd);
    if (k3) BCryptDestroyKey(k3);
    if (k2) BCryptDestroyKey(k2);
    if (kr2) BCryptDestroyKey(kr2);
    if (kx) BCryptDestroyKey(kx);
    if (kcbc) BCryptDestroyKey(kcbc);
    if (kcfb) BCryptDestroyKey(kcfb);
    if (knamed) BCryptDestroyKey(knamed);
    if (kecbn) BCryptDestroyKey(kecbn);
    if (kcbc256) BCryptDestroyKey(kcbc256);
    if (a) BCryptCloseAlgorithmProvider(a, 0);
    if (b) BCryptCloseAlgorithmProvider(b, 0);
    /* XTS-AES keys of 48 and 132 bytes: which bytes they keep. */
    k = mk("j xts48", BCRYPT_XTS_AES_ALG_HANDLE, "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f");
    if (k) {
        props("j XTSkey48", k);
        exp1("j xts48 kdb", k, NULL, BCRYPT_KEY_DATA_BLOB, 512);
        v = 32;
        setp("j xts48 MBL32", k, BCRYPT_MESSAGE_BLOCK_LENGTH, &v, 4);
        run("j xts48 enc", BCryptEncrypt, k, "0000000000000000000000000000000000000000000000000000000000000000", NULL, "0100000000000000", 512, 0);
        BCryptDestroyKey(k);
    }
    k = mk("j xts65", BCRYPT_XTS_AES_ALG_HANDLE, "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f40");
    if (k) {
        prop1("j xts65", k, L"KeyLength");
        exp1("j xts65 kdb", k, NULL, BCRYPT_KEY_DATA_BLOB, 512);
        BCryptDestroyKey(k);
    }
    k = mk("j xts40", BCRYPT_XTS_AES_ALG_HANDLE, "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f2021222324252627");
    if (k) {
        prop1("j xts40", k, L"KeyLength");
        exp1("j xts40 kdb", k, NULL, BCRYPT_KEY_DATA_BLOB, 512);
        BCryptDestroyKey(k);
    }
    k = mk("j xts", BCRYPT_XTS_AES_ALG_HANDLE, "1111111111111111111111111111111122222222222222222222222222222222");
    prop1("j xts", k, L"IV");
    v = 32;
    setp("j xts MBL32", k, BCRYPT_MESSAGE_BLOCK_LENGTH, &v, 4);
    run("j xts dec48", BCryptDecrypt, k, "c454185e6a16936e39334038acef838bfb186fff7480adc4289382ecd6d394f0c454185e6a16936e39334038acef838b", NULL, "3333333333000000", 512, 0);
    run("j xts dec q", BCryptDecrypt, k, "c454185e6a16936e39334038acef838bfb186fff7480adc4289382ecd6d394f0", NULL, "3333333333000000", -1, 0);
    run("j xts enc flags", BCryptEncrypt, k, "4444444444444444444444444444444444444444444444444444444444444444", NULL, "3333333333000000", 512, 2);
    run("j xts enc ffff", BCryptEncrypt, k, "4444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444444", NULL, "ffffffffffffffff", 512, 0);
    run("j xts enc empty", BCryptEncrypt, k, "", NULL, "3333333333000000", 512, 0);
    exp1("j xts opaque q", k, NULL, BCRYPT_OPAQUE_KEY_BLOB, -1);
    if (k) BCryptDestroyKey(k);
    /* 0xc000042a: GMAC's hash object given no IV, on its pseudo-handle and a provider. */
    BCryptOpenAlgorithmProvider(&a, BCRYPT_AES_GMAC_ALGORITHM, NULL, 0);
    hone("j gmac named oneshot", a, "77be63708971c4e240d1cb79e8d77feb", "7a43ec1d9c0a5a78a0b16533a6213cab", 16);
    w = (BCRYPT_KEY_HANDLE)mkhash("j gmac named", a, "77be63708971c4e240d1cb79e8d77feb", 0);
    setp("j gmac named iv", w, L"IV", "\xe0\xe0\x0f\x19\xfe\xd7\xba\x01\x36\xa7\x97\xf3", 12);
    hfin("j gmac named empty", (BCRYPT_HASH_HANDLE)w, 16);
    setp("j gmac named key", w, L"KeyLength", "\x80\x00\x00\x00", 4);
    if (w) BCryptDestroyHash((BCRYPT_HASH_HANDLE)w);
    if (a) BCryptCloseAlgorithmProvider(a, 0);
}

/* Round k (#1701): key agreement. The ECDH providers (named curves and the
 * generic one with ECCCurveName), their key pairs (generated, finalized,
 * imported from RFC 5903's fixed keys), the ECC and DH blobs, the
 * properties, BCryptSecretAgreement and BCryptDeriveKey with each KDF and
 * its parameters, and DH with RFC 2409's 1024-bit group. Every "k" line. */
#define V256_I "c88f01f510d9ac3f70a292daa2316de544e9aab8afe84049c62a9c57862d1433"
#define V256_GIX "dad0b65394221cf9b051e1feca5787d098dfe637fc90b9ef945d0c3772581180"
#define V256_GIY "5271a0461cdb8252d61f1c456fa3e59ab1f45b33accf5f58389e0577b8990bb3"
#define V256_R "c6ef9c5d78ae012a011164acb397ce2088685d8f06bf9be0b283ab46476bee53"
#define V256_GRX "d12dfb5289c8d4f81208b70270398c342296970a0bccb74c736fc7554494bf63"
#define V256_GRY "56fbf3ca366cc23e8157854c13c58d6aac23f046ada30f8353e74f33039872ab"
#define V384_I "099f3c7034d4a2c699884d73a375a67f7624ef7c6b3c0f160647b67414dce655e35b538041e649ee3faef896783ab194"
#define V384_GIX "667842d7d180ac2cde6f74f37551f55755c7645c20ef73e31634fe72b4c55ee6de3ac808acb4bdb4c88732aee95f41aa"
#define V384_GIY "9482ed1fc0eeb9cafc4984625ccfc23f65032149e0e144ada024181535a0f38eeb9fcff3c2c947dae69b4c634573a81c"
#define V384_R "41cb0779b4bdb85d47846725fbec3c9430fab46cc8dc5060855cc9bda0aa2942e0308312916b8ed2960e4bd55a7448fc"
#define V384_GRX "e558dbef53eecde3d3fccfc1aea08a89a987475d12fd950d83cfa41732bc509d0d1ac43a0336def96fda41d0774a3571"
#define V384_GRY "dcfbec7aacf3196472169e838430367f66eebe3c6e70c416dd5f0c68759dd1fff83fa40142209dff5eaad96db9e6386c"
#define V521_I "0037ade9319a89f4dabdb3ef411aaccca5123c61acab57b5393dce47608172a095aa85a30fe1c2952c6771d937ba9777f5957b2639bab072462f68c27a57382d4a52"
#define V521_GIX "0015417e84dbf28c0ad3c278713349dc7df153c897a1891bd98bab4357c9ecbee1e3bf42e00b8e380aeae57c2d107564941885942af5a7f4601723c4195d176ced3e"
#define V521_GIY "017cae20b6641d2eeb695786d8c946146239d099e18e1d5a514c739d7cb4a10ad8a788015ac405d7799dc75e7b7d5b6cf2261a6a7f1507438bf01beb6ca3926f9582"
#define V521_R "0145ba99a847af43793fdd0e872e7cdfa16be30fdc780f97bccc3f078380201e9c677d600b343757a3bdbf2a3163e4c2f869cca7458aa4a4effc311f5cb151685eb9"
#define V521_GRX "00d0b3975ac4b799f5bea16d5e13e9af971d5e9b984c9f39728b5e5739735a219b97c356436adc6e95bb0352f6be64a6c2912d4ef2d0433ced2b6171640012d9460f"
#define V521_GRY "015c68226383956e3bd066e797b623c27ce0eac2f551a10c2c724d9852077b87220b6536c5c408a1d2aebb8e86d678ae49cb57091f4732296579ab44fcd17f0fc56a"
#define MODP1024 "ffffffffffffffffc90fdaa22168c234c4c6628b80dc1cd129024e088a67cc74020bbea63b139b22514a08798e3404ddef9519b3cd3a431b302b0a6df25f14374fe1356d6d51c245e485b576625e7ec6f44c42e9a637ed6b0bff5cb6f406b7edee386bfb5a899fa5ae9f24117c4b1fe649286651ece65381ffffffffffffffff"
/* The blob headers: magic, cbKey (little-endian). */
#define PUB256 "45434b3120000000"
#define PRV256 "45434b3220000000"
#define PUB384 "45434b3330000000"
#define PRV384 "45434b3430000000"
#define PUB521 "45434b3542000000"
#define PRV521 "45434b3642000000"

static BCRYPT_ALG_HANDLE kopen(const char *tag, LPCWSTR name, ULONG flags)
{
    BCRYPT_ALG_HANDLE a = NULL;
    NTSTATUS st = BCryptOpenAlgorithmProvider(&a, name, NULL, flags);
    printf("k open %s st=0x%08lx\n", tag, (unsigned long)st);
    return NT_SUCCESS(st) ? a : NULL;
}

static void kprops(const char *who, BCRYPT_HANDLE h)
{
    static LPCWSTR names[] = {L"ObjectLength", L"KeyLengths", L"KeyLength", L"KeyStrength", L"AlgorithmName",
                              L"ECCCurveName", L"ECCParameters", L"BlockLength", L"ChainingMode", L"PaddingSchemes",
                              L"DHParameters", L"KeyObjectLength", L"Bogus"};
    int i;
    if (!h) {
        printf("%s nokey\n", who);
        return;
    }
    for (i = 0; i < sizeof names / sizeof names[0]; i++)
        prop1(who, h, names[i]);
}

static BCRYPT_KEY_HANDLE kgen(const char *tag, BCRYPT_ALG_HANDLE a, ULONG bits, ULONG flags)
{
    BCRYPT_KEY_HANDLE k = NULL;
    NTSTATUS st;
    __try {
        st = BCryptGenerateKeyPair(a, &k, bits, flags);
    } __except (1) {
        printf("k gen %s fault\n", tag);
        return NULL;
    }
    printf("k gen %s st=0x%08lx\n", tag, (unsigned long)st);
    return NT_SUCCESS(st) ? k : NULL;
}

static void kfin(const char *tag, BCRYPT_KEY_HANDLE k, ULONG flags)
{
    NTSTATUS st;
    __try {
        st = BCryptFinalizeKeyPair(k, flags);
    } __except (1) {
        printf("k fin %s fault\n", tag);
        return;
    }
    printf("k fin %s st=0x%08lx\n", tag, (unsigned long)st);
}

/* BCryptExportKey: `cap` -1 a NULL output; `head` bytes shown (0: all). */
static void kexp(const char *tag, BCRYPT_KEY_HANDLE k, LPCWSTR type, long cap, ULONG head, ULONG flags)
{
    static UCHAR out[2048];
    ULONG cb = 0xdead;
    NTSTATUS st;
    memset(out, 0xcc, sizeof out);
    __try {
        st = BCryptExportKey(k, NULL, type, cap < 0 ? NULL : out, cap < 0 ? 0 : (ULONG)cap, &cb, flags);
    } __except (1) {
        printf("k %s fault\n", tag);
        return;
    }
    printf("k %s st=0x%08lx cb=0x%lx", tag, (unsigned long)st, cb);
    if (cap >= 0) {
        ULONG n = NT_SUCCESS(st) && cb <= (ULONG)cap ? cb : 0;
        printf(" out=");
        hex(out, head && head < n ? head : n);
    }
    printf("\n");
}

static BCRYPT_KEY_HANDLE kimpb(const char *tag, BCRYPT_ALG_HANDLE a, LPCWSTR type, const UCHAR *blob, ULONG n, ULONG flags)
{
    BCRYPT_KEY_HANDLE k = NULL;
    NTSTATUS st;
    __try {
        st = BCryptImportKeyPair(a, NULL, type, &k, (PUCHAR)blob, n, flags);
    } __except (1) {
        printf("k import %s fault\n", tag);
        return NULL;
    }
    printf("k import %s len=%lu st=0x%08lx\n", tag, n, (unsigned long)st);
    return NT_SUCCESS(st) ? k : NULL;
}

static BCRYPT_KEY_HANDLE kimp(const char *tag, BCRYPT_ALG_HANDLE a, LPCWSTR type, const char *blobhex, ULONG flags)
{
    static UCHAR blob[2048];
    return kimpb(tag, a, type, blob, unhex(blobhex, blob), flags);
}

/* The blob of `blobhex` with byte `at` xored with `x` (n changed by `grow`). */
static BCRYPT_KEY_HANDLE kimpx(const char *tag, BCRYPT_ALG_HANDLE a, LPCWSTR type, const char *blobhex, ULONG at, UCHAR x, int grow, ULONG flags)
{
    static UCHAR blob[2048];
    ULONG n = unhex(blobhex, blob);
    blob[n] = 0;
    blob[at] ^= x;
    return kimpb(tag, a, type, blob, (ULONG)((long)n + grow), flags);
}

static BCRYPT_SECRET_HANDLE kagree(const char *tag, BCRYPT_KEY_HANDLE priv, BCRYPT_KEY_HANDLE pub, ULONG flags)
{
    BCRYPT_SECRET_HANDLE s = NULL;
    NTSTATUS st;
    __try {
        st = BCryptSecretAgreement(priv, pub, &s, flags);
    } __except (1) {
        printf("k agree %s fault\n", tag);
        return NULL;
    }
    printf("k agree %s st=0x%08lx\n", tag, (unsigned long)st);
    return NT_SUCCESS(st) ? s : NULL;
}

/* BCryptDeriveKey: `count` -1 no parameter list, `cap` -1 a NULL output. */
static void kdk(const char *tag, BCRYPT_SECRET_HANDLE s, LPCWSTR kdf, BCryptBuffer *b, ULONG count, long cap, ULONG flags)
{
    static UCHAR out[1024];
    BCryptBufferDesc d;
    ULONG cb = 0xdead;
    NTSTATUS st;
    d.ulVersion = BCRYPTBUFFER_VERSION;
    d.cBuffers = count;
    d.pBuffers = b;
    memset(out, 0xcc, sizeof out);
    __try {
        st = BCryptDeriveKey(s, kdf, count == (ULONG)-1 ? NULL : &d, cap < 0 ? NULL : out, cap < 0 ? 0 : (ULONG)cap, &cb, flags);
    } __except (1) {
        printf("k %s fault\n", tag);
        return;
    }
    printf("k %s st=0x%08lx cb=0x%lx out=", tag, (unsigned long)st, cb);
    hex(out, NT_SUCCESS(st) && cap >= 0 && cb <= (ULONG)cap ? cb : 0);
    printf("\n");
}

/* The raw secrets of two agreements the same. */
static void ksame(const char *tag, BCRYPT_SECRET_HANDLE s1, BCRYPT_SECRET_HANDLE s2)
{
    UCHAR o1[256], o2[256];
    ULONG c1 = 0, c2 = 0;
    NTSTATUS a, b;
    if (!s1 || !s2) {
        printf("k same %s nosecret\n", tag);
        return;
    }
    a = BCryptDeriveKey(s1, BCRYPT_KDF_RAW_SECRET, NULL, o1, sizeof o1, &c1, 0);
    b = BCryptDeriveKey(s2, BCRYPT_KDF_RAW_SECRET, NULL, o2, sizeof o2, &c2, 0);
    printf("k same %s st=0x%08lx/0x%08lx cb=0x%lx same=%d\n", tag, (unsigned long)a, (unsigned long)b, c1, c1 == c2 && !memcmp(o1, o2, c1));
}

static void kcurve(const char *tag, BCRYPT_HANDLE h, LPCWSTR curve, int nul)
{
    setp(tag, h, BCRYPT_ECC_CURVE_NAME, curve, (ULONG)(wcslen(curve) + (nul ? 1 : 0)) * 2);
}

static void kconsts(void)
{
#define C(x) printf("k const %s 0x%lx\n", #x, (unsigned long)(ULONG_PTR)(x))
    C(KDF_HASH_ALGORITHM); C(KDF_SECRET_PREPEND); C(KDF_SECRET_APPEND); C(KDF_HMAC_KEY); C(KDF_TLS_PRF_LABEL);
    C(KDF_TLS_PRF_SEED); C(KDF_SECRET_HANDLE); C(KDF_TLS_PRF_PROTOCOL); C(KDF_ALGORITHMID); C(KDF_PARTYUINFO);
    C(KDF_PARTYVINFO); C(KDF_SUPPPUBINFO); C(KDF_SUPPPRIVINFO); C(KDF_HKDF_SALT); C(KDF_HKDF_INFO);
    C(KDF_USE_SECRET_AS_HMAC_KEY_FLAG); C(BCRYPT_ECDH_PUBLIC_P256_MAGIC); C(BCRYPT_ECDH_PRIVATE_P256_MAGIC);
    C(BCRYPT_ECDH_PUBLIC_P384_MAGIC); C(BCRYPT_ECDH_PRIVATE_P384_MAGIC); C(BCRYPT_ECDH_PUBLIC_P521_MAGIC);
    C(BCRYPT_ECDH_PRIVATE_P521_MAGIC); C(BCRYPT_ECDH_PUBLIC_GENERIC_MAGIC); C(BCRYPT_ECDH_PRIVATE_GENERIC_MAGIC);
    C(BCRYPT_DH_PUBLIC_MAGIC); C(BCRYPT_DH_PRIVATE_MAGIC); C(BCRYPT_DH_PARAMETERS_MAGIC); C(BCRYPT_NO_KEY_VALIDATION);
    C(BCRYPT_ECDH_P256_ALG_HANDLE); C(BCRYPT_ECDH_P384_ALG_HANDLE); C(BCRYPT_ECDH_P521_ALG_HANDLE);
    C(BCRYPT_ECDH_ALG_HANDLE); C(BCRYPT_DH_ALG_HANDLE);
#undef C
    printf("k names %ls %ls %ls %ls %ls %ls\n", BCRYPT_KDF_HASH, BCRYPT_KDF_HMAC, BCRYPT_KDF_TLS_PRF,
           BCRYPT_KDF_SP80056A_CONCAT, BCRYPT_KDF_RAW_SECRET, BCRYPT_KDF_HKDF);
    printf("k blobs %ls %ls %ls %ls %ls %ls %ls %ls\n", BCRYPT_ECCPUBLIC_BLOB, BCRYPT_ECCPRIVATE_BLOB,
           BCRYPT_ECCFULLPUBLIC_BLOB, BCRYPT_ECCFULLPRIVATE_BLOB, BCRYPT_PUBLIC_KEY_BLOB, BCRYPT_PRIVATE_KEY_BLOB,
           BCRYPT_DH_PUBLIC_BLOB, BCRYPT_DH_PRIVATE_BLOB);
}

/* Every KDF on one secret (the P-256 agreement of RFC 5903's keys). */
static void kkdfs(BCRYPT_SECRET_HANDLE s)
{
    BCryptBuffer b[8];
    static const UCHAR pre[] = "prepend", app[] = "append!", hkey[] = "hmac key 0123456789";
    static const UCHAR label[] = "master secret", id[] = "A256GCM", u[] = "Alice", v[] = "Bob";
    static UCHAR seed[64], seed63[63], salt[16], info[10];
    ULONG proto;
    memset(seed, 0x5e, sizeof seed);
    memset(seed63, 0x5e, sizeof seed63);
    memset(salt, 0x5a, sizeof salt);
    memset(info, 0x1f, sizeof info);
    /* TRUNCATE: the raw secret. */
    kdk("raw null", s, BCRYPT_KDF_RAW_SECRET, NULL, (ULONG)-1, -1, 0);
    kdk("raw 32", s, BCRYPT_KDF_RAW_SECRET, NULL, (ULONG)-1, 32, 0);
    kdk("raw 31", s, BCRYPT_KDF_RAW_SECRET, NULL, (ULONG)-1, 31, 0);
    kdk("raw 64", s, BCRYPT_KDF_RAW_SECRET, NULL, (ULONG)-1, 64, 0);
    kdk("raw 0", s, BCRYPT_KDF_RAW_SECRET, NULL, (ULONG)-1, 0, 0);
    kdk("raw empty list", s, BCRYPT_KDF_RAW_SECRET, b, 0, 64, 0);
    kname(&b[0], BCRYPT_SHA256_ALGORITHM);
    kdk("raw hash", s, BCRYPT_KDF_RAW_SECRET, b, 1, 64, 0);
    kdk("raw flag", s, BCRYPT_KDF_RAW_SECRET, NULL, (ULONG)-1, 64, KDF_USE_SECRET_AS_HMAC_KEY_FLAG);
    kdk("raw flag2", s, BCRYPT_KDF_RAW_SECRET, NULL, (ULONG)-1, 64, 2);
    /* HASH */
    kdk("hash nolist null", s, BCRYPT_KDF_HASH, NULL, (ULONG)-1, -1, 0);
    kdk("hash nolist", s, BCRYPT_KDF_HASH, NULL, (ULONG)-1, 64, 0);
    kdk("hash nolist 10", s, BCRYPT_KDF_HASH, NULL, (ULONG)-1, 10, 0);
    kdk("hash nolist 0", s, BCRYPT_KDF_HASH, NULL, (ULONG)-1, 0, 0);
    kdk("hash null name", s, NULL, NULL, (ULONG)-1, 64, 0);
    kdk("hash bogus name", s, L"Bogus", NULL, (ULONG)-1, 64, 0);
    kdk("hash lower name", s, L"hash", NULL, (ULONG)-1, 64, 0);
    kname(&b[0], BCRYPT_SHA256_ALGORITHM);
    kdk("hash sha256", s, BCRYPT_KDF_HASH, b, 1, 64, 0);
    kdk("hash sha256 null", s, BCRYPT_KDF_HASH, b, 1, -1, 0);
    kdk("hash sha256 16", s, BCRYPT_KDF_HASH, b, 1, 16, 0);
    kname(&b[0], BCRYPT_SHA384_ALGORITHM);
    kdk("hash sha384", s, BCRYPT_KDF_HASH, b, 1, 64, 0);
    kname(&b[0], BCRYPT_SHA512_ALGORITHM);
    kdk("hash sha512", s, BCRYPT_KDF_HASH, b, 1, 64, 0);
    kname(&b[0], BCRYPT_MD5_ALGORITHM);
    kdk("hash md5", s, BCRYPT_KDF_HASH, b, 1, 64, 0);
    kname(&b[0], BCRYPT_SHA1_ALGORITHM);
    kdk("hash sha1", s, BCRYPT_KDF_HASH, b, 1, 64, 0);
    kname(&b[0], L"sha256");
    kdk("hash lower sha256", s, BCRYPT_KDF_HASH, b, 1, 64, 0);
    kname(&b[0], L"AES");
    kdk("hash aes", s, BCRYPT_KDF_HASH, b, 1, 64, 0);
    kbuf(&b[0], KDF_HASH_ALGORITHM, L"SHA256", 12);
    kdk("hash sha256 nonul", s, BCRYPT_KDF_HASH, b, 1, 64, 0);
    kname(&b[0], BCRYPT_SHA256_ALGORITHM);
    kbuf(&b[1], KDF_SECRET_PREPEND, pre, 7);
    kbuf(&b[2], KDF_SECRET_APPEND, app, 7);
    kdk("hash pre app", s, BCRYPT_KDF_HASH, b, 3, 64, 0);
    kdk("hash pre", s, BCRYPT_KDF_HASH, b, 2, 64, 0);
    kdk("hash app", s, BCRYPT_KDF_HASH, b + 1, 2, 64, 0);
    kbuf(&b[3], KDF_SECRET_PREPEND, app, 7);
    kdk("hash pre twice", s, BCRYPT_KDF_HASH, b, 4, 64, 0);
    kbuf(&b[1], KDF_HMAC_KEY, hkey, 19);
    kdk("hash hmackey", s, BCRYPT_KDF_HASH, b, 2, 64, 0);
    kbuf(&b[1], KDF_TLS_PRF_LABEL, label, 13);
    kdk("hash label", s, BCRYPT_KDF_HASH, b, 2, 64, 0);
    kbuf(&b[1], 0x99, label, 13);
    kdk("hash type99", s, BCRYPT_KDF_HASH, b, 2, 64, 0);
    kdk("hash flag", s, BCRYPT_KDF_HASH, b, 1, 64, KDF_USE_SECRET_AS_HMAC_KEY_FLAG);
    kbuf(&b[1], KDF_SECRET_PREPEND, NULL, 0);
    kdk("hash pre empty", s, BCRYPT_KDF_HASH, b, 2, 64, 0);
    /* HMAC */
    kdk("hmac nolist", s, BCRYPT_KDF_HMAC, NULL, (ULONG)-1, 64, 0);
    kdk("hmac nolist flag", s, BCRYPT_KDF_HMAC, NULL, (ULONG)-1, 64, KDF_USE_SECRET_AS_HMAC_KEY_FLAG);
    kname(&b[0], BCRYPT_SHA256_ALGORITHM);
    kdk("hmac sha256", s, BCRYPT_KDF_HMAC, b, 1, 64, 0);
    kdk("hmac sha256 flag", s, BCRYPT_KDF_HMAC, b, 1, 64, KDF_USE_SECRET_AS_HMAC_KEY_FLAG);
    kdk("hmac sha256 null", s, BCRYPT_KDF_HMAC, b, 1, -1, 0);
    kdk("hmac sha256 16", s, BCRYPT_KDF_HMAC, b, 1, 16, 0);
    kbuf(&b[1], KDF_HMAC_KEY, hkey, 19);
    kdk("hmac key", s, BCRYPT_KDF_HMAC, b, 2, 64, 0);
    kdk("hmac key flag", s, BCRYPT_KDF_HMAC, b, 2, 64, KDF_USE_SECRET_AS_HMAC_KEY_FLAG);
    kbuf(&b[2], KDF_SECRET_PREPEND, pre, 7);
    kbuf(&b[3], KDF_SECRET_APPEND, app, 7);
    kdk("hmac key pre app", s, BCRYPT_KDF_HMAC, b, 4, 64, 0);
    kdk("hmac key pre app flag", s, BCRYPT_KDF_HMAC, b, 4, 64, KDF_USE_SECRET_AS_HMAC_KEY_FLAG);
    kbuf(&b[1], KDF_SECRET_PREPEND, pre, 7);
    kbuf(&b[2], KDF_SECRET_APPEND, app, 7);
    kdk("hmac pre app flag", s, BCRYPT_KDF_HMAC, b, 3, 64, KDF_USE_SECRET_AS_HMAC_KEY_FLAG);
    kdk("hmac pre app", s, BCRYPT_KDF_HMAC, b, 3, 64, 0);
    kbuf(&b[1], KDF_HMAC_KEY, NULL, 0);
    kdk("hmac key empty", s, BCRYPT_KDF_HMAC, b, 2, 64, 0);
    kname(&b[0], BCRYPT_SHA512_ALGORITHM);
    kbuf(&b[1], KDF_HMAC_KEY, hkey, 19);
    kdk("hmac sha512 key", s, BCRYPT_KDF_HMAC, b, 2, 64, 0);
    kname(&b[0], BCRYPT_MD5_ALGORITHM);
    kdk("hmac md5 key", s, BCRYPT_KDF_HMAC, b, 2, 64, 0);
    kdk("hmac flag2", s, BCRYPT_KDF_HMAC, b, 2, 64, 2);
    /* TLS_PRF */
    kbuf(&b[0], KDF_TLS_PRF_LABEL, label, 13);
    kbuf(&b[1], KDF_TLS_PRF_SEED, seed, 64);
    kdk("tls nolist", s, BCRYPT_KDF_TLS_PRF, NULL, (ULONG)-1, 48, 0);
    kdk("tls default", s, BCRYPT_KDF_TLS_PRF, b, 2, 48, 0);
    kdk("tls default null", s, BCRYPT_KDF_TLS_PRF, b, 2, -1, 0);
    kdk("tls default 32", s, BCRYPT_KDF_TLS_PRF, b, 2, 32, 0);
    kdk("tls default 64", s, BCRYPT_KDF_TLS_PRF, b, 2, 64, 0);
    kdk("tls nolabel", s, BCRYPT_KDF_TLS_PRF, b + 1, 1, 48, 0);
    kdk("tls noseed", s, BCRYPT_KDF_TLS_PRF, b, 1, 48, 0);
    kbuf(&b[1], KDF_TLS_PRF_SEED, seed63, 63);
    kdk("tls seed63", s, BCRYPT_KDF_TLS_PRF, b, 2, 48, 0);
    kbuf(&b[1], KDF_TLS_PRF_SEED, seed, 64);
    {
        static const ULONG protos[] = {0x300, 0x301, 0x302, 0x303, 0xfeff, 0xfefd, 0x304, 0};
        int i;
        char t[64];
        for (i = 0; i < sizeof protos / sizeof protos[0]; i++) {
            proto = protos[i];
            kbuf(&b[2], KDF_TLS_PRF_PROTOCOL, &proto, 4);
            sprintf(t, "tls proto %lx", (unsigned long)proto);
            kdk(t, s, BCRYPT_KDF_TLS_PRF, b, 3, 48, 0);
            kname(&b[3], BCRYPT_SHA384_ALGORITHM);
            sprintf(t, "tls proto %lx sha384", (unsigned long)proto);
            kdk(t, s, BCRYPT_KDF_TLS_PRF, b, 4, 48, 0);
        }
        proto = 0x303;
        kname(&b[3], BCRYPT_SHA256_ALGORITHM);
        kdk("tls proto 303 sha256", s, BCRYPT_KDF_TLS_PRF, b, 4, 48, 0);
        kname(&b[3], BCRYPT_SHA512_ALGORITHM);
        kdk("tls proto 303 sha512", s, BCRYPT_KDF_TLS_PRF, b, 4, 48, 0);
        kname(&b[3], BCRYPT_SHA1_ALGORITHM);
        kdk("tls proto 303 sha1", s, BCRYPT_KDF_TLS_PRF, b, 4, 48, 0);
        kbuf(&b[2], KDF_TLS_PRF_PROTOCOL, &proto, 2);
        kdk("tls proto short", s, BCRYPT_KDF_TLS_PRF, b, 3, 48, 0);
    }
    /* SP800_56A_CONCAT */
    kname(&b[0], BCRYPT_SHA256_ALGORITHM);
    kbuf(&b[1], KDF_ALGORITHMID, id, 7);
    kbuf(&b[2], KDF_PARTYUINFO, u, 5);
    kbuf(&b[3], KDF_PARTYVINFO, v, 3);
    kbuf(&b[4], KDF_SUPPPUBINFO, "\x00\x00\x00\x80", 4);
    kbuf(&b[5], KDF_SUPPPRIVINFO, "priv", 4);
    kdk("concat nolist", s, BCRYPT_KDF_SP80056A_CONCAT, NULL, (ULONG)-1, 32, 0);
    kdk("concat all", s, BCRYPT_KDF_SP80056A_CONCAT, b, 6, 32, 0);
    kdk("concat all null", s, BCRYPT_KDF_SP80056A_CONCAT, b, 6, -1, 0);
    kdk("concat all 100", s, BCRYPT_KDF_SP80056A_CONCAT, b, 6, 100, 0);
    kdk("concat all 16", s, BCRYPT_KDF_SP80056A_CONCAT, b, 6, 16, 0);
    kdk("concat four", s, BCRYPT_KDF_SP80056A_CONCAT, b, 4, 32, 0);
    kdk("concat three", s, BCRYPT_KDF_SP80056A_CONCAT, b, 3, 32, 0);
    kdk("concat hash only", s, BCRYPT_KDF_SP80056A_CONCAT, b, 1, 32, 0);
    kdk("concat nohash", s, BCRYPT_KDF_SP80056A_CONCAT, b + 1, 3, 32, 0);
    kdk("concat nohash all", s, BCRYPT_KDF_SP80056A_CONCAT, b + 1, 5, 32, 0);
    kname(&b[0], BCRYPT_SHA512_ALGORITHM);
    kdk("concat sha512", s, BCRYPT_KDF_SP80056A_CONCAT, b, 4, 70, 0);
    kdk("concat flag", s, BCRYPT_KDF_SP80056A_CONCAT, b, 4, 32, KDF_USE_SECRET_AS_HMAC_KEY_FLAG);
    kdk("concat 0", s, BCRYPT_KDF_SP80056A_CONCAT, b, 4, 0, 0);
    /* HKDF */
    kname(&b[0], BCRYPT_SHA256_ALGORITHM);
    kbuf(&b[1], KDF_HKDF_SALT, salt, 16);
    kbuf(&b[2], KDF_HKDF_INFO, info, 10);
    kdk("hkdf nolist", s, BCRYPT_KDF_HKDF, NULL, (ULONG)-1, 42, 0);
    kdk("hkdf all", s, BCRYPT_KDF_HKDF, b, 3, 42, 0);
    kdk("hkdf all null", s, BCRYPT_KDF_HKDF, b, 3, -1, 0);
    kdk("hkdf nosalt", s, BCRYPT_KDF_HKDF, b, 1, 42, 0);
    kdk("hkdf noinfo", s, BCRYPT_KDF_HKDF, b, 2, 42, 0);
    kdk("hkdf nohash", s, BCRYPT_KDF_HKDF, b + 1, 2, 42, 0);
    kname(&b[0], BCRYPT_SHA384_ALGORITHM);
    kdk("hkdf sha384", s, BCRYPT_KDF_HKDF, b, 3, 42, 0);
    kdk("hkdf flag", s, BCRYPT_KDF_HKDF, b, 3, 42, KDF_USE_SECRET_AS_HMAC_KEY_FLAG);
}

static void round_k(void)
{
    BCRYPT_ALG_HANDLE p256, p384, p521, gen, a;
    BCRYPT_KEY_HANDLE ki, kr, pi, pr, k, k2, k3;
    BCRYPT_SECRET_HANDLE s, s2;
    ULONG v;
    kconsts();
    p256 = kopen("ECDH_P256", BCRYPT_ECDH_P256_ALGORITHM, 0);
    p384 = kopen("ECDH_P384", BCRYPT_ECDH_P384_ALGORITHM, 0);
    p521 = kopen("ECDH_P521", BCRYPT_ECDH_P521_ALGORITHM, 0);
    gen = kopen("ECDH", BCRYPT_ECDH_ALGORITHM, 0);
    a = kopen("ecdh_p256", L"ecdh_p256", 0);
    a = kopen("Ecdh", L"Ecdh", 0);
    a = kopen("ECDH_P256 hmacflag", BCRYPT_ECDH_P256_ALGORITHM, BCRYPT_ALG_HANDLE_HMAC_FLAG);
    a = kopen("ECDH_P256 flag2", BCRYPT_ECDH_P256_ALGORITHM, 2);
    a = kopen("ECDH_P192", L"ECDH_P192", 0);
    kprops("k P256", p256);
    kprops("k P384", p384);
    kprops("k P521", p521);
    kprops("k ECDH", gen);
    kprops("k pseudo P256", BCRYPT_ECDH_P256_ALG_HANDLE);
    kprops("k pseudo ECDH", BCRYPT_ECDH_ALG_HANDLE);
    setp("k P256 curve", p256, BCRYPT_ECC_CURVE_NAME, L"nistP256", 18);
    setp("k pseudo ECDH curve", BCRYPT_ECDH_ALG_HANDLE, BCRYPT_ECC_CURVE_NAME, L"nistP256", 18);
    setp("k pseudo P256 curve", BCRYPT_ECDH_P256_ALG_HANDLE, BCRYPT_ECC_CURVE_NAME, L"nistP256", 18);
    /* Generated keys. */
    k = kgen("p256 0", p256, 0, 0);
    k = kgen("p256 384", p256, 384, 0);
    k = kgen("p256 255", p256, 255, 0);
    k = kgen("p256 flag", p256, 256, 1);
    k = kgen("p384 256", p384, 256, 0);
    k = kgen("p521 512", p521, 512, 0);
    k = kgen("p256", p256, 256, 0);
    kprops("k p256 genkey", k);
    kexp("p256 unfinished pub", k, BCRYPT_ECCPUBLIC_BLOB, 512, 8, 0);
    kfin("p256 flag", k, 1);
    kfin("p256", k, 0);
    kfin("p256 again", k, 0);
    kfin("null", NULL, 0);
    kprops("k p256 finkey", k);
    kcurve("k p256 key curve", k, L"nistP256", 1);
    kexp("p256 pub null", k, BCRYPT_ECCPUBLIC_BLOB, -1, 0, 0);
    kexp("p256 pub", k, BCRYPT_ECCPUBLIC_BLOB, 512, 8, 0);
    kexp("p256 priv", k, BCRYPT_ECCPRIVATE_BLOB, 512, 8, 0);
    kexp("p256 genpub", k, BCRYPT_PUBLIC_KEY_BLOB, 512, 8, 0);
    kexp("p256 genpriv", k, BCRYPT_PRIVATE_KEY_BLOB, 512, 8, 0);
    k2 = kgen("p256 pseudo", BCRYPT_ECDH_P256_ALG_HANDLE, 256, 0);
    kfin("p256 pseudo", k2, 0);
    s = kagree("gen ab", k, k2, 0);
    s2 = kagree("gen ba", k2, k, 0);
    ksame("gen p256", s, s2);
    if (s) BCryptDestroySecret(s);
    if (s2) BCryptDestroySecret(s2);
    k3 = kgen("p384", p384, 384, 0);
    kfin("p384", k3, 0);
    kprops("k p384 key", k3);
    kexp("p384 pub", k3, BCRYPT_ECCPUBLIC_BLOB, 512, 8, 0);
    kexp("p384 priv", k3, BCRYPT_ECCPRIVATE_BLOB, 512, 8, 0);
    s = kagree("p256 p384", k, k3, 0);
    if (s) BCryptDestroySecret(s);
    k3 = kgen("p521", p521, 521, 0);
    kfin("p521", k3, 0);
    kprops("k p521 key", k3);
    kexp("p521 pub", k3, BCRYPT_ECCPUBLIC_BLOB, 512, 8, 0);
    kexp("p521 priv", k3, BCRYPT_ECCPRIVATE_BLOB, 512, 8, 0);
    /* The generic provider: a curve on the key or the provider. */
    k = kgen("ecdh 0", gen, 0, 0);
    kfin("ecdh nocurve", k, 0);
    k = kgen("ecdh 256", gen, 256, 0);
    kprops("k ecdh 256 key", k);
    kfin("ecdh 256 nocurve", k, 0);
    k = kgen("ecdh 0 b", gen, 0, 0);
    kcurve("k ecdh key bogus", k, L"nistP999", 1);
    kcurve("k ecdh key upper", k, L"NISTP256", 1);
    kcurve("k ecdh key nonul", k, L"nistP256", 0);
    kcurve("k ecdh key nistP256", k, L"nistP256", 1);
    kprops("k ecdh curvekey", k);
    kfin("ecdh p256", k, 0);
    kcurve("k ecdh finkey nistP384", k, L"nistP384", 1);
    kprops("k ecdh finkey", k);
    kexp("ecdh pub", k, BCRYPT_ECCPUBLIC_BLOB, 512, 8, 0);
    kexp("ecdh priv", k, BCRYPT_ECCPRIVATE_BLOB, 512, 8, 0);
    k = kgen("ecdh 0 c", gen, 0, 0);
    kcurve("k ecdh key secP256r1", k, L"secP256r1", 1);
    kfin("ecdh secP256r1", k, 0);
    prop1("k ecdh secP256r1", k, L"ECCCurveName");
    kexp("ecdh secP256r1 pub", k, BCRYPT_ECCPUBLIC_BLOB, 512, 8, 0);
    k = kgen("ecdh 0 d", gen, 0, 0);
    kcurve("k ecdh key nistP521", k, L"nistP521", 1);
    kfin("ecdh nistP521", k, 0);
    kexp("ecdh nistP521 pub", k, BCRYPT_ECCPUBLIC_BLOB, 512, 8, 0);
    k = kgen("ecdh 0 e", gen, 0, 0);
    kcurve("k ecdh key curve25519", k, L"curve25519", 1);
    kfin("ecdh curve25519", k, 0);
    kexp("ecdh curve25519 pub", k, BCRYPT_ECCPUBLIC_BLOB, 512, 8, 0);
    a = kopen("ECDH b", BCRYPT_ECDH_ALGORITHM, 0);
    kcurve("k ecdh prov nistP384", a, L"nistP384", 1);
    kprops("k ECDH curveprov", a);
    k = kgen("ecdhprov 0", a, 0, 0);
    kfin("ecdhprov 0", k, 0);
    prop1("k ecdhprov key", k, L"ECCCurveName");
    prop1("k ecdhprov key", k, L"KeyLength");
    kexp("ecdhprov pub", k, BCRYPT_ECCPUBLIC_BLOB, 512, 8, 0);
    k = kgen("ecdhprov 256", a, 256, 0);
    k = kgen("ecdhprov 384", a, 384, 0);
    kcurve("k ecdhprov key p256", k, L"nistP256", 1);
    kfin("ecdhprov 384", k, 0);
    prop1("k ecdhprov key2", k, L"ECCCurveName");
    /* RFC 5903's keys. */
    ki = kimp("p256 i", p256, BCRYPT_ECCPRIVATE_BLOB, PRV256 V256_GIX V256_GIY V256_I, 0);
    kr = kimp("p256 r", p256, BCRYPT_ECCPRIVATE_BLOB, PRV256 V256_GRX V256_GRY V256_R, 0);
    pr = kimp("p256 rpub", p256, BCRYPT_ECCPUBLIC_BLOB, PUB256 V256_GRX V256_GRY, 0);
    pi = kimp("p256 ipub", BCRYPT_ECDH_P256_ALG_HANDLE, BCRYPT_ECCPUBLIC_BLOB, PUB256 V256_GIX V256_GIY, 0);
    kprops("k p256 ikey", ki);
    kprops("k p256 rpubkey", pr);
    kexp("p256 i pub", ki, BCRYPT_ECCPUBLIC_BLOB, 512, 0, 0);
    kexp("p256 i pub 71", ki, BCRYPT_ECCPUBLIC_BLOB, 71, 0, 0);
    kexp("p256 i pub flag", ki, BCRYPT_ECCPUBLIC_BLOB, 512, 0, 1);
    kexp("p256 i priv", ki, BCRYPT_ECCPRIVATE_BLOB, 512, 0, 0);
    kexp("p256 i priv null", ki, BCRYPT_ECCPRIVATE_BLOB, -1, 0, 0);
    kexp("p256 i priv 103", ki, BCRYPT_ECCPRIVATE_BLOB, 103, 0, 0);
    kexp("p256 i genpub", ki, BCRYPT_PUBLIC_KEY_BLOB, 512, 0, 0);
    kexp("p256 i genpriv", ki, BCRYPT_PRIVATE_KEY_BLOB, 512, 0, 0);
    kexp("p256 i fullpub", ki, BCRYPT_ECCFULLPUBLIC_BLOB, 512, 0, 0);
    kexp("p256 i fullpriv", ki, BCRYPT_ECCFULLPRIVATE_BLOB, 512, 0, 0);
    kexp("p256 i fullpriv null", ki, BCRYPT_ECCFULLPRIVATE_BLOB, -1, 0, 0);
    kexp("p256 i kdb", ki, BCRYPT_KEY_DATA_BLOB, 512, 0, 0);
    kexp("p256 i opaque null", ki, BCRYPT_OPAQUE_KEY_BLOB, -1, 0, 0);
    kexp("p256 i bogus", ki, L"Bogus", 512, 0, 0);
    kexp("p256 i dhpub", ki, BCRYPT_DH_PUBLIC_BLOB, 512, 0, 0);
    kexp("p256 rpub pub", pr, BCRYPT_ECCPUBLIC_BLOB, 512, 0, 0);
    kexp("p256 rpub priv", pr, BCRYPT_ECCPRIVATE_BLOB, 512, 0, 0);
    kexp("p256 rpub genpriv", pr, BCRYPT_PRIVATE_KEY_BLOB, 512, 0, 0);
    kexp("p256 rpub fullpub", pr, BCRYPT_ECCFULLPUBLIC_BLOB, 512, 0, 0);
    kexp("p256 rpub fullpriv", pr, BCRYPT_ECCFULLPRIVATE_BLOB, 512, 0, 0);
    kexp("null pub", NULL, BCRYPT_ECCPUBLIC_BLOB, 512, 0, 0);
    kfin("p256 imported", ki, 0);
    /* Wrong blobs. */
    kimp("p256 i as pub", p256, BCRYPT_ECCPUBLIC_BLOB, PRV256 V256_GIX V256_GIY V256_I, 0);
    kimp("p256 rpub as priv", p256, BCRYPT_ECCPRIVATE_BLOB, PUB256 V256_GRX V256_GRY, 0);
    kimp("p256 i genpriv", p256, BCRYPT_PRIVATE_KEY_BLOB, PRV256 V256_GIX V256_GIY V256_I, 0);
    kimp("p256 rpub genpub", p256, BCRYPT_PUBLIC_KEY_BLOB, PUB256 V256_GRX V256_GRY, 0);
    kimp("p256 rpub genpriv", p256, BCRYPT_PRIVATE_KEY_BLOB, PUB256 V256_GRX V256_GRY, 0);
    kimp("p256 i into p384", p384, BCRYPT_ECCPRIVATE_BLOB, PRV256 V256_GIX V256_GIY V256_I, 0);
    kimp("p256 i into ecdh", gen, BCRYPT_ECCPRIVATE_BLOB, PRV256 V256_GIX V256_GIY V256_I, 0);
    kimp("p256 i generic magic", p256, BCRYPT_ECCPRIVATE_BLOB, "45434b5620000000" V256_GIX V256_GIY V256_I, 0);
    kimp("p256 i generic into ecdh", gen, BCRYPT_ECCPRIVATE_BLOB, "45434b5620000000" V256_GIX V256_GIY V256_I, 0);
    kimp("p256 rpub generic into ecdh", gen, BCRYPT_ECCPUBLIC_BLOB, "45434b5020000000" V256_GRX V256_GRY, 0);
    kimp("p256 rpub generic into ecdh384", a, BCRYPT_ECCPUBLIC_BLOB, "45434b5020000000" V256_GRX V256_GRY, 0);
    kimp("p384 rpub generic into ecdh384", a, BCRYPT_ECCPUBLIC_BLOB, "45434b5030000000" V384_GRX V384_GRY, 0);
    kimp("p256 i cb31", p256, BCRYPT_ECCPRIVATE_BLOB, "45434b321f000000" V256_GIX V256_GIY V256_I, 0);
    kimpx("p256 i short", p256, BCRYPT_ECCPRIVATE_BLOB, PRV256 V256_GIX V256_GIY V256_I, 0, 0, -1, 0);
    kimpx("p256 i long", p256, BCRYPT_ECCPRIVATE_BLOB, PRV256 V256_GIX V256_GIY V256_I, 0, 0, 1, 0);
    kimpx("p256 i y wrong", p256, BCRYPT_ECCPRIVATE_BLOB, PRV256 V256_GIX V256_GIY V256_I, 71, 1, 0, 0);
    kimpx("p256 i y wrong novalid", p256, BCRYPT_ECCPRIVATE_BLOB, PRV256 V256_GIX V256_GIY V256_I, 71, 1, 0, BCRYPT_NO_KEY_VALIDATION);
    kimpx("p256 i d wrong", p256, BCRYPT_ECCPRIVATE_BLOB, PRV256 V256_GIX V256_GIY V256_I, 103, 1, 0, 0);
    kimpx("p256 i d wrong novalid", p256, BCRYPT_ECCPRIVATE_BLOB, PRV256 V256_GIX V256_GIY V256_I, 103, 1, 0, BCRYPT_NO_KEY_VALIDATION);
    kimpx("p256 rpub y wrong", p256, BCRYPT_ECCPUBLIC_BLOB, PUB256 V256_GRX V256_GRY, 71, 1, 0, 0);
    kimpx("p256 rpub y wrong novalid", p256, BCRYPT_ECCPUBLIC_BLOB, PUB256 V256_GRX V256_GRY, 71, 1, 0, BCRYPT_NO_KEY_VALIDATION);
    kimp("p256 rpub zero", p256, BCRYPT_ECCPUBLIC_BLOB, PUB256 "0000000000000000000000000000000000000000000000000000000000000000"
         "0000000000000000000000000000000000000000000000000000000000000000", 0);
    kimp("p256 i zero xy", p256, BCRYPT_ECCPRIVATE_BLOB, PRV256 "0000000000000000000000000000000000000000000000000000000000000000"
         "0000000000000000000000000000000000000000000000000000000000000000" V256_I, 0);
    kimp("p256 d zero", p256, BCRYPT_ECCPRIVATE_BLOB, PRV256 V256_GIX V256_GIY "0000000000000000000000000000000000000000000000000000000000000000", 0);
    kimp("p256 d order", p256, BCRYPT_ECCPRIVATE_BLOB, PRV256 V256_GIX V256_GIY "ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551", 0);
    kimp("p256 i flag1", p256, BCRYPT_ECCPRIVATE_BLOB, PRV256 V256_GIX V256_GIY V256_I, 1);
    kimp("p256 i opaque", p256, BCRYPT_OPAQUE_KEY_BLOB, PRV256 V256_GIX V256_GIY V256_I, 0);
    kimp("p256 i bogus", p256, L"Bogus", PRV256 V256_GIX V256_GIY V256_I, 0);
    kimp("p256 i null alg", NULL, BCRYPT_ECCPRIVATE_BLOB, PRV256 V256_GIX V256_GIY V256_I, 0);
    __try {
        static UCHAR blob[256];
        BCRYPT_KEY_HANDLE kk = NULL;
        NTSTATUS st;
        ULONG n = unhex(PRV256 V256_GIX V256_GIY V256_I, blob);
        st = BCryptImportKey(p256, NULL, BCRYPT_ECCPRIVATE_BLOB, &kk, NULL, 0, blob, n, 0);
        printf("k symimport p256 st=0x%08lx\n", (unsigned long)st);
        st = BCryptGenerateSymmetricKey(p256, &kk, NULL, 0, blob, 32, 0);
        printf("k symgen p256 st=0x%08lx\n", (unsigned long)st);
        v = 0xdead;
        st = BCryptEncrypt(ki, blob, 16, NULL, NULL, 0, NULL, 0, &v, 0);
        printf("k encrypt p256 st=0x%08lx cb=0x%lx\n", (unsigned long)st, v);
        st = BCryptImportKeyPair(p256, NULL, BCRYPT_ECCPRIVATE_BLOB, NULL, blob, n, 0);
        printf("k import p256 nullout st=0x%08lx\n", (unsigned long)st);
        st = BCryptGenerateKeyPair(p256, NULL, 256, 0);
        printf("k gen p256 nullout st=0x%08lx\n", (unsigned long)st);
        st = BCryptGenerateKeyPair(BCRYPT_AES_CBC_ALG_HANDLE, &kk, 256, 0);
        printf("k gen aes st=0x%08lx\n", (unsigned long)st);
        st = BCryptImportKeyPair(BCRYPT_AES_CBC_ALG_HANDLE, NULL, BCRYPT_ECCPRIVATE_BLOB, &kk, blob, n, 0);
        printf("k import aes st=0x%08lx\n", (unsigned long)st);
        st = BCryptDuplicateKey(ki, &kk, NULL, 0, 0);
        printf("k duplicate p256 st=0x%08lx\n", (unsigned long)st);
        if (NT_SUCCESS(st)) {
            kexp("p256 dup pub", kk, BCRYPT_ECCPUBLIC_BLOB, 512, 0, 0);
            BCryptDestroyKey(kk);
        }
    } __except (1) {
        printf("k misc fault\n");
    }
    /* Agreement. */
    s = kagree("p256 i r", ki, pr, 0);
    s2 = kagree("p256 r i", kr, pi, 0);
    ksame("p256 rfc", s, s2);
    kagree("p256 i r flag", ki, pr, 1);
    kagree("p256 pub pub", pr, pi, 0);
    kagree("p256 i i", ki, ki, 0);
    kagree("p256 i null", ki, NULL, 0);
    kagree("p256 null r", NULL, pr, 0);
    kagree("p256 i aes", ki, mk("k aes", BCRYPT_AES_ECB_ALG_HANDLE, "000102030405060708090a0b0c0d0e0f"), 0);
    {
        NTSTATUS st = BCryptSecretAgreement(ki, pr, NULL, 0);
        printf("k agree p256 nullout st=0x%08lx\n", (unsigned long)st);
    }
    kprops("k p256 secret", s);
    kkdfs(s);
    kdk("raw s2", s2, BCRYPT_KDF_RAW_SECRET, NULL, (ULONG)-1, 64, 0);
    kdk("raw null secret", NULL, BCRYPT_KDF_RAW_SECRET, NULL, (ULONG)-1, 64, 0);
    kdk("raw key as secret", (BCRYPT_SECRET_HANDLE)ki, BCRYPT_KDF_RAW_SECRET, NULL, (ULONG)-1, 64, 0);
    __try {
        NTSTATUS st = BCryptDeriveKey(s, BCRYPT_KDF_RAW_SECRET, NULL, NULL, 0, NULL, 0);
        printf("k raw nullcb st=0x%08lx\n", (unsigned long)st);
        st = BCryptDestroySecret(NULL);
        printf("k destroy null st=0x%08lx\n", (unsigned long)st);
        st = BCryptDestroySecret((BCRYPT_SECRET_HANDLE)ki);
        printf("k destroy key st=0x%08lx\n", (unsigned long)st);
        st = BCryptDestroyKey((BCRYPT_KEY_HANDLE)s2);
        printf("k destroykey secret st=0x%08lx\n", (unsigned long)st);
        if (NT_SUCCESS(st))
            s2 = NULL;
        st = BCryptDestroySecret(s2);
        printf("k destroy s2 st=0x%08lx\n", (unsigned long)st);
    } __except (1) {
        printf("k destroy fault\n");
    }
    /* The agreement kept the keys' values: a key destroyed after it. */
    k = kimp("p256 i2", p256, BCRYPT_ECCPRIVATE_BLOB, PRV256 V256_GIX V256_GIY V256_I, 0);
    s2 = kagree("p256 i2 r", k, pr, 0);
    if (k) printf("k destroy i2 st=0x%08lx\n", (unsigned long)BCryptDestroyKey(k));
    kdk("raw after destroy", s2, BCRYPT_KDF_RAW_SECRET, NULL, (ULONG)-1, 64, 0);
    if (s2) BCryptDestroySecret(s2);
    /* Generic-provider keys of RFC 5903's values agree with the named ones. */
    k = kimp("ecdh i", gen, BCRYPT_ECCPRIVATE_BLOB, "45434b5620000000" V256_GIX V256_GIY V256_I, 0);
    kprops("k ecdh ikey", k);
    kexp("ecdh i pub", k, BCRYPT_ECCPUBLIC_BLOB, 512, 0, 0);
    kexp("ecdh i priv", k, BCRYPT_ECCPRIVATE_BLOB, 512, 0, 0);
    kexp("ecdh i fullpub", k, BCRYPT_ECCFULLPUBLIC_BLOB, 512, 0, 0);
    s2 = kagree("ecdh i r", k, pr, 0);
    kdk("raw ecdh i r", s2, BCRYPT_KDF_RAW_SECRET, NULL, (ULONG)-1, 64, 0);
    if (s2) BCryptDestroySecret(s2);
    k = kimp("ecdh i named", gen, BCRYPT_ECCPRIVATE_BLOB, PRV256 V256_GIX V256_GIY V256_I, 0);
    kexp("ecdh i named pub", k, BCRYPT_ECCPUBLIC_BLOB, 512, 0, 0);
    k = kimp("ecdh384 i generic", a, BCRYPT_ECCPRIVATE_BLOB, "45434b5630000000" V384_GIX V384_GIY V384_I, 0);
    kexp("ecdh384 i pub", k, BCRYPT_ECCPUBLIC_BLOB, 512, 0, 0);
    prop1("k ecdh384 ikey", k, L"ECCCurveName");
    /* The full blobs back in. */
    {
        static UCHAR full[1024];
        ULONG n = 0;
        BCRYPT_KEY_HANDLE kk;
        NTSTATUS st = BCryptExportKey(ki, NULL, BCRYPT_ECCFULLPRIVATE_BLOB, full, sizeof full, &n, 0);
        if (NT_SUCCESS(st)) {
            kk = kimpb("p256 fullpriv", p256, BCRYPT_ECCFULLPRIVATE_BLOB, full, n, 0);
            kexp("p256 fullpriv back", kk, BCRYPT_ECCPRIVATE_BLOB, 512, 0, 0);
            kk = kimpb("ecdh fullpriv", gen, BCRYPT_ECCFULLPRIVATE_BLOB, full, n, 0);
            kexp("ecdh fullpriv back", kk, BCRYPT_ECCPRIVATE_BLOB, 512, 0, 0);
            prop1("k ecdh fullkey", kk, L"ECCCurveName");
            kk = kimpb("p256 fullpriv as priv", p256, BCRYPT_ECCPRIVATE_BLOB, full, n, 0);
        }
    }
    /* P-384 and P-521. */
    ki = kimp("p384 i", p384, BCRYPT_ECCPRIVATE_BLOB, PRV384 V384_GIX V384_GIY V384_I, 0);
    pr = kimp("p384 rpub", p384, BCRYPT_ECCPUBLIC_BLOB, PUB384 V384_GRX V384_GRY, 0);
    kprops("k p384 ikey", ki);
    kexp("p384 i pub", ki, BCRYPT_ECCPUBLIC_BLOB, 512, 0, 0);
    kexp("p384 i priv", ki, BCRYPT_ECCPRIVATE_BLOB, 512, 0, 0);
    kexp("p384 i fullpub", ki, BCRYPT_ECCFULLPUBLIC_BLOB, 512, 0, 0);
    s = kagree("p384 i r", ki, pr, 0);
    kdk("p384 raw", s, BCRYPT_KDF_RAW_SECRET, NULL, (ULONG)-1, 128, 0);
    kdk("p384 hash", s, BCRYPT_KDF_HASH, NULL, (ULONG)-1, 64, 0);
    {
        BCryptBuffer b[4];
        kname(&b[0], BCRYPT_SHA384_ALGORITHM);
        kbuf(&b[1], KDF_HMAC_KEY, "key", 3);
        kdk("p384 hmac", s, BCRYPT_KDF_HMAC, b, 2, 64, 0);
        kbuf(&b[1], KDF_ALGORITHMID, "id", 2);
        kbuf(&b[2], KDF_PARTYUINFO, "u", 1);
        kbuf(&b[3], KDF_PARTYVINFO, "v", 1);
        kdk("p384 concat", s, BCRYPT_KDF_SP80056A_CONCAT, b, 4, 48, 0);
    }
    if (s) BCryptDestroySecret(s);
    ki = kimp("p521 i", p521, BCRYPT_ECCPRIVATE_BLOB, PRV521 V521_GIX V521_GIY V521_I, 0);
    pr = kimp("p521 rpub", p521, BCRYPT_ECCPUBLIC_BLOB, PUB521 V521_GRX V521_GRY, 0);
    kimp("p521 i cb65", p521, BCRYPT_ECCPRIVATE_BLOB, "45434b3641000000" V521_GIX V521_GIY V521_I, 0);
    kprops("k p521 ikey", ki);
    kexp("p521 i pub", ki, BCRYPT_ECCPUBLIC_BLOB, 512, 0, 0);
    kexp("p521 i priv", ki, BCRYPT_ECCPRIVATE_BLOB, 512, 0, 0);
    kexp("p521 i fullpub", ki, BCRYPT_ECCFULLPUBLIC_BLOB, 512, 0, 0);
    kexp("p521 i fullpriv null", ki, BCRYPT_ECCFULLPRIVATE_BLOB, -1, 0, 0);
    s = kagree("p521 i r", ki, pr, 0);
    kdk("p521 raw", s, BCRYPT_KDF_RAW_SECRET, NULL, (ULONG)-1, 128, 0);
    kdk("p521 hash", s, BCRYPT_KDF_HASH, NULL, (ULONG)-1, 64, 0);
    {
        BCryptBuffer b[2];
        kname(&b[0], BCRYPT_SHA512_ALGORITHM);
        kbuf(&b[1], KDF_HMAC_KEY, "key", 3);
        kdk("p521 hmac", s, BCRYPT_KDF_HMAC, b, 2, 64, 0);
    }
    if (s) BCryptDestroySecret(s);
}

/* Round l (#1701): round k's concat and HKDF lines failed after the first
 * success; here each derivation gets a fresh secret of RFC 5903's P-256
 * keys, and the secret is tried again after it ("again"). */
static BCRYPT_KEY_HANDLE l_i, l_r;

static void kdkf(const char *tag, LPCWSTR kdf, BCryptBuffer *b, ULONG count, long cap, ULONG flags)
{
    BCRYPT_SECRET_HANDLE s = NULL;
    char t[96];
    if (!NT_SUCCESS(BCryptSecretAgreement(l_i, l_r, &s, 0))) {
        printf("k %s nosecret\n", tag);
        return;
    }
    kdk(tag, s, kdf, b, count, cap, flags);
    sprintf(t, "%s again", tag);
    kdk(t, s, BCRYPT_KDF_RAW_SECRET, NULL, (ULONG)-1, 64, 0);
    BCryptDestroySecret(s);
}

static void round_l(void)
{
    BCryptBuffer b[8];
    static UCHAR salt[16], info[10], seed[64];
    static const UCHAR id[] = "A256GCM", u[] = "Alice", v[] = "Bob";
    static const ULONG protos[] = {0x200, 0x305, 0x1234, 0xfefc, 0xfe00, 0x3ff};
    BCRYPT_KEY_HANDLE k;
    ULONG proto;
    int i;
    char t[64];
    l_i = kimp("l p256 i", BCRYPT_ECDH_P256_ALG_HANDLE, BCRYPT_ECCPRIVATE_BLOB, PRV256 V256_GIX V256_GIY V256_I, 0);
    l_r = kimp("l p256 rpub", BCRYPT_ECDH_P256_ALG_HANDLE, BCRYPT_ECCPUBLIC_BLOB, PUB256 V256_GRX V256_GRY, 0);
    memset(salt, 0x5a, sizeof salt);
    memset(info, 0x1f, sizeof info);
    memset(seed, 0x5e, sizeof seed);
    kname(&b[0], BCRYPT_SHA256_ALGORITHM);
    kbuf(&b[1], KDF_ALGORITHMID, id, 7);
    kbuf(&b[2], KDF_PARTYUINFO, u, 5);
    kbuf(&b[3], KDF_PARTYVINFO, v, 3);
    kbuf(&b[4], KDF_SUPPPUBINFO, "\x00\x00\x00\x80", 4);
    kbuf(&b[5], KDF_SUPPPRIVINFO, "priv", 4);
    kdkf("l concat all", BCRYPT_KDF_SP80056A_CONCAT, b, 6, 32, 0);
    kdkf("l concat all null", BCRYPT_KDF_SP80056A_CONCAT, b, 6, -1, 0);
    kdkf("l concat all 0", BCRYPT_KDF_SP80056A_CONCAT, b, 6, 0, 0);
    kdkf("l concat all 16", BCRYPT_KDF_SP80056A_CONCAT, b, 6, 16, 0);
    kdkf("l concat all 31", BCRYPT_KDF_SP80056A_CONCAT, b, 6, 31, 0);
    kdkf("l concat all 33", BCRYPT_KDF_SP80056A_CONCAT, b, 6, 33, 0);
    kdkf("l concat all 100", BCRYPT_KDF_SP80056A_CONCAT, b, 6, 100, 0);
    kdkf("l concat five", BCRYPT_KDF_SP80056A_CONCAT, b, 5, 32, 0);
    kdkf("l concat four", BCRYPT_KDF_SP80056A_CONCAT, b, 4, 32, 0);
    kdkf("l concat three", BCRYPT_KDF_SP80056A_CONCAT, b, 3, 32, 0);
    kdkf("l concat hash only", BCRYPT_KDF_SP80056A_CONCAT, b, 1, 32, 0);
    kdkf("l concat nohash", BCRYPT_KDF_SP80056A_CONCAT, b + 1, 3, 32, 0);
    kdkf("l concat nohash all", BCRYPT_KDF_SP80056A_CONCAT, b + 1, 5, 32, 0);
    kdkf("l concat nolist", BCRYPT_KDF_SP80056A_CONCAT, NULL, (ULONG)-1, 32, 0);
    kdkf("l concat flag", BCRYPT_KDF_SP80056A_CONCAT, b, 4, 32, KDF_USE_SECRET_AS_HMAC_KEY_FLAG);
    kname(&b[0], BCRYPT_SHA512_ALGORITHM);
    kdkf("l concat sha512 64", BCRYPT_KDF_SP80056A_CONCAT, b, 4, 64, 0);
    kdkf("l concat sha512 70", BCRYPT_KDF_SP80056A_CONCAT, b, 4, 70, 0);
    kdkf("l concat sha512 200", BCRYPT_KDF_SP80056A_CONCAT, b, 4, 200, 0);
    kname(&b[0], BCRYPT_MD5_ALGORITHM);
    kdkf("l concat md5", BCRYPT_KDF_SP80056A_CONCAT, b, 4, 40, 0);
    /* The party data in another order, one twice. */
    kname(&b[0], BCRYPT_SHA256_ALGORITHM);
    kbuf(&b[1], KDF_PARTYVINFO, v, 3);
    kbuf(&b[3], KDF_ALGORITHMID, id, 7);
    kdkf("l concat order", BCRYPT_KDF_SP80056A_CONCAT, b, 4, 32, 0);
    kbuf(&b[4], KDF_PARTYUINFO, "Carol", 5);
    kdkf("l concat twice", BCRYPT_KDF_SP80056A_CONCAT, b, 5, 32, 0);
    kbuf(&b[1], KDF_ALGORITHMID, NULL, 0);
    kbuf(&b[2], KDF_PARTYUINFO, NULL, 0);
    kbuf(&b[3], KDF_PARTYVINFO, NULL, 0);
    kdkf("l concat empty", BCRYPT_KDF_SP80056A_CONCAT, b, 4, 32, 0);
    /* HKDF */
    kname(&b[0], BCRYPT_SHA256_ALGORITHM);
    kbuf(&b[1], KDF_HKDF_SALT, salt, 16);
    kbuf(&b[2], KDF_HKDF_INFO, info, 10);
    kdkf("l hkdf all", BCRYPT_KDF_HKDF, b, 3, 42, 0);
    kdkf("l hkdf all 32", BCRYPT_KDF_HKDF, b, 3, 32, 0);
    kdkf("l hkdf all null", BCRYPT_KDF_HKDF, b, 3, -1, 0);
    kdkf("l hkdf hash only", BCRYPT_KDF_HKDF, b, 1, 42, 0);
    kdkf("l hkdf hash salt", BCRYPT_KDF_HKDF, b, 2, 42, 0);
    kdkf("l hkdf salt info", BCRYPT_KDF_HKDF, b + 1, 2, 42, 0);
    kbuf(&b[1], KDF_HKDF_INFO, info, 10);
    kdkf("l hkdf hash info", BCRYPT_KDF_HKDF, b, 2, 42, 0);
    kbuf(&b[1], KDF_HKDF_SALT, salt, 16);
    kname(&b[0], BCRYPT_SHA384_ALGORITHM);
    kdkf("l hkdf sha384", BCRYPT_KDF_HKDF, b, 3, 42, 0);
    kdkf("l hkdf nolist", BCRYPT_KDF_HKDF, NULL, (ULONG)-1, 42, 0);
    kdkf("l hkdf flag", BCRYPT_KDF_HKDF, b, 3, 42, KDF_USE_SECRET_AS_HMAC_KEY_FLAG);
    /* The other KDFs on a fresh secret too. */
    kname(&b[0], BCRYPT_SHA256_ALGORITHM);
    kdkf("l hash sha256", BCRYPT_KDF_HASH, b, 1, 64, 0);
    kdkf("l hmac sha256 flag", BCRYPT_KDF_HMAC, b, 1, 64, KDF_USE_SECRET_AS_HMAC_KEY_FLAG);
    kbuf(&b[0], KDF_TLS_PRF_LABEL, "master secret", 13);
    kbuf(&b[1], KDF_TLS_PRF_SEED, seed, 64);
    kdkf("l tls default", BCRYPT_KDF_TLS_PRF, b, 2, 48, 0);
    for (i = 0; i < sizeof protos / sizeof protos[0]; i++) {
        proto = protos[i];
        kbuf(&b[2], KDF_TLS_PRF_PROTOCOL, &proto, 4);
        sprintf(t, "l tls proto %lx", (unsigned long)proto);
        kdkf(t, BCRYPT_KDF_TLS_PRF, b, 3, 48, 0);
    }
    proto = 0x303;
    kbuf(&b[2], KDF_TLS_PRF_PROTOCOL, &proto, 8);
    kdkf("l tls proto long", BCRYPT_KDF_TLS_PRF, b, 3, 48, 0);
    kname(&b[2], BCRYPT_SHA384_ALGORITHM);
    kdkf("l tls sha384 noproto", BCRYPT_KDF_TLS_PRF, b, 3, 48, 0);
    /* A key of zero X and Y: its public point. */
    k = kimp("l p256 zero xy", BCRYPT_ECDH_P256_ALG_HANDLE, BCRYPT_ECCPRIVATE_BLOB, PRV256 "0000000000000000000000000000000000000000000000000000000000000000"
             "0000000000000000000000000000000000000000000000000000000000000000" V256_I, 0);
    kexp("l p256 zero xy pub", k, BCRYPT_ECCPUBLIC_BLOB, 512, 0, 0);
    k = kimp("l p256 zero x", BCRYPT_ECDH_P256_ALG_HANDLE, BCRYPT_ECCPRIVATE_BLOB, PRV256 "0000000000000000000000000000000000000000000000000000000000000000" V256_GIY V256_I, 0);
    kexp("l p256 zero x pub", k, BCRYPT_ECCPUBLIC_BLOB, 512, 0, 0);
    k = kimp("l p256 zero xy novalid", BCRYPT_ECDH_P256_ALG_HANDLE, BCRYPT_ECCPRIVATE_BLOB, PRV256 "0000000000000000000000000000000000000000000000000000000000000000"
             "0000000000000000000000000000000000000000000000000000000000000000" V256_I, BCRYPT_NO_KEY_VALIDATION);
    kexp("l p256 zero xy novalid pub", k, BCRYPT_ECCPUBLIC_BLOB, 512, 0, 0);
    /* A curve name without its NUL, on a fresh generic key. */
    k = kgen("l ecdh 0", BCRYPT_ECDH_ALG_HANDLE, 0, 0);
    kcurve("l ecdh key nonul", k, L"nistP256", 0);
    kfin("l ecdh nonul", k, 0);
    prop1("l ecdh nonul", k, L"ECCCurveName");
    k = kgen("l ecdh 0 b", BCRYPT_ECDH_ALG_HANDLE, 0, 0);
    kcurve("l ecdh key empty", k, L"", 1);
    kcurve("l ecdh key brainpoolP256r1", k, L"brainpoolP256r1", 1);
    kfin("l ecdh brainpool", k, 0);
    kexp("l ecdh brainpool pub", k, BCRYPT_ECCPUBLIC_BLOB, 512, 8, 0);
}

/* Round m (#1701): which hash SP800_56A_CONCAT takes on P-384 and P-521
 * (P-256's was SHA-256 whatever was named), a key imported unvalidated, a
 * generic key's properties before its curve. */
static void round_m(void)
{
    BCryptBuffer b[4];
    BCRYPT_KEY_HANDLE i3, r3, i5, r5, k;
    BCRYPT_SECRET_HANDLE s;
    i3 = kimp("m p384 i", BCRYPT_ECDH_P384_ALG_HANDLE, BCRYPT_ECCPRIVATE_BLOB, PRV384 V384_GIX V384_GIY V384_I, 0);
    r3 = kimp("m p384 rpub", BCRYPT_ECDH_P384_ALG_HANDLE, BCRYPT_ECCPUBLIC_BLOB, PUB384 V384_GRX V384_GRY, 0);
    i5 = kimp("m p521 i", BCRYPT_ECDH_P521_ALG_HANDLE, BCRYPT_ECCPRIVATE_BLOB, PRV521 V521_GIX V521_GIY V521_I, 0);
    r5 = kimp("m p521 rpub", BCRYPT_ECDH_P521_ALG_HANDLE, BCRYPT_ECCPUBLIC_BLOB, PUB521 V521_GRX V521_GRY, 0);
    kname(&b[0], BCRYPT_SHA256_ALGORITHM);
    kbuf(&b[1], KDF_ALGORITHMID, "id", 2);
    kbuf(&b[2], KDF_PARTYUINFO, "u", 1);
    kbuf(&b[3], KDF_PARTYVINFO, "v", 1);
    l_i = i3;
    l_r = r3;
    kdkf("m p384 concat sha256", BCRYPT_KDF_SP80056A_CONCAT, b, 4, 48, 0);
    kdkf("m p384 concat nohash", BCRYPT_KDF_SP80056A_CONCAT, b + 1, 3, 48, 0);
    l_i = i5;
    l_r = r5;
    kdkf("m p521 concat sha256", BCRYPT_KDF_SP80056A_CONCAT, b, 4, 64, 0);
    kdkf("m p521 concat nohash", BCRYPT_KDF_SP80056A_CONCAT, b + 1, 3, 64, 0);
    kname(&b[0], BCRYPT_SHA384_ALGORITHM);
    kdkf("m p521 concat sha384", BCRYPT_KDF_SP80056A_CONCAT, b, 4, 64, 0);
    /* An unvalidated public key off the curve, and as the private side. */
    k = kimpx("m p256 rpub y wrong novalid", BCRYPT_ECDH_P256_ALG_HANDLE, BCRYPT_ECCPUBLIC_BLOB, PUB256 V256_GRX V256_GRY, 71, 1, 0, BCRYPT_NO_KEY_VALIDATION);
    s = kagree("m p256 i offcurve", kimp("m p256 i", BCRYPT_ECDH_P256_ALG_HANDLE, BCRYPT_ECCPRIVATE_BLOB, PRV256 V256_GIX V256_GIY V256_I, 0), k, 0);
    if (s) {
        kdk("m offcurve raw", s, BCRYPT_KDF_RAW_SECRET, NULL, (ULONG)-1, 64, 0);
        BCryptDestroySecret(s);
    }
    kexp("m offcurve pub", k, BCRYPT_ECCPUBLIC_BLOB, 512, 0, 0);
    k = kimpx("m p256 i d wrong novalid", BCRYPT_ECDH_P256_ALG_HANDLE, BCRYPT_ECCPRIVATE_BLOB, PRV256 V256_GIX V256_GIY V256_I, 103, 1, 0, BCRYPT_NO_KEY_VALIDATION);
    s = kagree("m p256 dwrong r", k, kimp("m p256 rpub", BCRYPT_ECDH_P256_ALG_HANDLE, BCRYPT_ECCPUBLIC_BLOB, PUB256 V256_GRX V256_GRY, 0), 0);
    if (s) {
        kdk("m dwrong raw", s, BCRYPT_KDF_RAW_SECRET, NULL, (ULONG)-1, 64, 0);
        BCryptDestroySecret(s);
    }
    kexp("m dwrong priv", k, BCRYPT_ECCPRIVATE_BLOB, 512, 0, 0);
    kimp("m p256 i as genpub", BCRYPT_ECDH_P256_ALG_HANDLE, BCRYPT_PUBLIC_KEY_BLOB, PRV256 V256_GIX V256_GIY V256_I, 0);
    kimp("m p256 rpub generic magic", BCRYPT_ECDH_P256_ALG_HANDLE, BCRYPT_ECCPUBLIC_BLOB, "45434b5020000000" V256_GRX V256_GRY, 0);
    k = kgen("m ecdh 0", BCRYPT_ECDH_ALG_HANDLE, 0, 0);
    kprops("m ecdh nocurve", k);
    kexp("m ecdh nocurve pub", k, BCRYPT_ECCPUBLIC_BLOB, 512, 0, 0);
}

/* DH with RFC 2409's second Oakley group: keys generated (their blobs
 * printed, so the derivations replay), the parameters, the blobs. */
static void round_k_dh(void)
{
    static UCHAR params[12 + 256], blob[2048];
    BCRYPT_ALG_HANDLE dh, dh2;
    BCRYPT_KEY_HANDLE ka, kb, kc, pb;
    BCRYPT_SECRET_HANDLE s, s2;
    ULONG n;
    NTSTATUS st;
    *(ULONG *)params = 12 + 256;
    *(ULONG *)(params + 4) = BCRYPT_DH_PARAMETERS_MAGIC;
    *(ULONG *)(params + 8) = 128;
    unhex(MODP1024, params + 12);
    memset(params + 12 + 128, 0, 128);
    params[12 + 255] = 2;
    dh = kopen("DH", BCRYPT_DH_ALGORITHM, 0);
    dh2 = kopen("DH b", BCRYPT_DH_ALGORITHM, 0);
    kopen("dh", L"dh", 0);
    kprops("k DH", dh);
    kprops("k pseudo DH", BCRYPT_DH_ALG_HANDLE);
    kc = kgen("dh 1024", dh, 1024, 0);
    kprops("k dh genkey", kc);
    kfin("dh 1024 noparams", kc, 0);
    kprops("k dh finkey", kc);
    kexp("dh noparams pub", kc, BCRYPT_DH_PUBLIC_BLOB, 2048, 12, 0);
    kc = kgen("dh 511", dh, 511, 0);
    kc = kgen("dh 448", dh, 448, 0);
    kc = kgen("dh 512", dh, 512, 0);
    kfin("dh 512", kc, 0);
    kc = kgen("dh 520", dh, 520, 0);
    kc = kgen("dh 768", dh, 768, 0);
    kfin("dh 768", kc, 0);
    kc = kgen("dh 4160", dh, 4160, 0);
    kc = kgen("dh 0", dh, 0, 0);
    kc = kgen("dh 2048", dh, 2048, 0);
    kfin("dh 2048", kc, 0);
    kexp("dh 2048 pub", kc, BCRYPT_DH_PUBLIC_BLOB, 2048, 12, 0);
    /* The parameters on the provider: its keys take them. */
    setp("k DH b params", dh2, BCRYPT_DH_PARAMETERS, params, sizeof params);
    setp("k pseudo DH params", BCRYPT_DH_ALG_HANDLE, BCRYPT_DH_PARAMETERS, params, sizeof params);
    prop1("k DH b", dh2, L"DHParameters");
    kc = kgen("dh b 2048", dh2, 2048, 0);
    ka = kgen("dh b 1024", dh2, 1024, 0);
    kfin("dh b 1024", ka, 0);
    kexp("dh a priv", ka, BCRYPT_DH_PRIVATE_BLOB, 2048, 0, 0);
    /* The parameters on a key. */
    kb = kgen("dh 1024 b", dh, 1024, 0);
    setp("k dh key params short", kb, BCRYPT_DH_PARAMETERS, params, sizeof params - 1);
    *(ULONG *)(params + 4) = 0x1234;
    setp("k dh key params magic", kb, BCRYPT_DH_PARAMETERS, params, sizeof params);
    *(ULONG *)(params + 4) = BCRYPT_DH_PARAMETERS_MAGIC;
    setp("k dh key params", kb, BCRYPT_DH_PARAMETERS, params, sizeof params);
    prop1("k dh paramkey", kb, L"DHParameters");
    kfin("dh 1024 b", kb, 0);
    /* (Round k: parameters set on a finalized key were taken and broke it.) */
    kprops("k dh bkey", kb);
    kexp("dh b priv", kb, BCRYPT_DH_PRIVATE_BLOB, 2048, 0, 0);
    kexp("dh b pub null", kb, BCRYPT_DH_PUBLIC_BLOB, -1, 0, 0);
    kexp("dh b genpub", kb, BCRYPT_PUBLIC_KEY_BLOB, 2048, 12, 0);
    kexp("dh b genpriv", kb, BCRYPT_PRIVATE_KEY_BLOB, 2048, 12, 0);
    kexp("dh b eccpub", kb, BCRYPT_ECCPUBLIC_BLOB, 2048, 12, 0);
    n = 0;
    st = BCryptExportKey(kb, NULL, BCRYPT_DH_PUBLIC_BLOB, blob, sizeof blob, &n, 0);
    pb = NT_SUCCESS(st) ? kimpb("dh b pub", dh, BCRYPT_DH_PUBLIC_BLOB, blob, n, 0) : NULL;
    kexp("dh bpub priv", pb, BCRYPT_DH_PRIVATE_BLOB, 2048, 12, 0);
    s = kagree("dh a b", ka, pb, 0);
    s2 = kagree("dh b a", kb, ka, 0);
    ksame("dh", s, s2);
    kagree("dh a c", ka, kc, 0);
    kdk("dh raw", s, BCRYPT_KDF_RAW_SECRET, NULL, (ULONG)-1, 256, 0);
    kdk("dh hash", s, BCRYPT_KDF_HASH, NULL, (ULONG)-1, 64, 0);
    {
        BCryptBuffer b[4];
        static UCHAR seed[64];
        kname(&b[0], BCRYPT_SHA256_ALGORITHM);
        kbuf(&b[1], KDF_HMAC_KEY, "key", 3);
        kdk("dh hmac", s, BCRYPT_KDF_HMAC, b, 2, 64, 0);
        kbuf(&b[1], KDF_ALGORITHMID, "id", 2);
        kbuf(&b[2], KDF_PARTYUINFO, "u", 1);
        kbuf(&b[3], KDF_PARTYVINFO, "v", 1);
        kdk("dh concat", s, BCRYPT_KDF_SP80056A_CONCAT, b, 4, 32, 0);
        memset(seed, 0x5e, sizeof seed);
        kbuf(&b[0], KDF_TLS_PRF_LABEL, "master secret", 13);
        kbuf(&b[1], KDF_TLS_PRF_SEED, seed, 64);
        kdk("dh tls", s, BCRYPT_KDF_TLS_PRF, b, 2, 48, 0);
    }
    /* Back in: a private blob, a wrong one. */
    n = 0;
    st = BCryptExportKey(ka, NULL, BCRYPT_DH_PRIVATE_BLOB, blob, sizeof blob, &n, 0);
    if (NT_SUCCESS(st)) {
        kc = kimpb("dh a priv", dh, BCRYPT_DH_PRIVATE_BLOB, blob, n, 0);
        kprops("k dh importkey", kc);
        kimpb("dh a priv as pub", dh, BCRYPT_DH_PUBLIC_BLOB, blob, n, 0);
        kimpb("dh a priv short", dh, BCRYPT_DH_PRIVATE_BLOB, blob, n - 1, 0);
        blob[n - 1] ^= 1;
        kimpb("dh a priv x wrong", dh, BCRYPT_DH_PRIVATE_BLOB, blob, n, 0);
        kimpb("dh a priv x wrong novalid", dh, BCRYPT_DH_PRIVATE_BLOB, blob, n, BCRYPT_NO_KEY_VALIDATION);
        kimpb("dh a priv into ecdh", BCRYPT_ECDH_P256_ALG_HANDLE, BCRYPT_DH_PRIVATE_BLOB, blob, n, 0);
    }
}

int main(int argc, char **argv)
{
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("bits %u\n", (unsigned)(sizeof(void *) * 8));
    handles();
    aes_basic();
    aead();
    others();
    hmacs();
    kdfs();
    round_e();
    round_f();
    round_g();
    round_h();
    round_i();
    round_j();
    round_k();
    round_l();
    round_m();
    round_k_dh();
    printf("done\n");
    return 0;
}
