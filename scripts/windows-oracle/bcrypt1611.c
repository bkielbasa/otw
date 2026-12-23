/* BCRYPT's symmetric side as the .NET runtime uses it (#1611): the
 * algorithm pseudo-handles, the properties of the cipher providers and
 * keys (sizes, a NULL or short buffer), BCryptSetProperty's chaining
 * modes and message block lengths, BCryptGenerateSymmetricKey's key
 * sizes, BCryptEncrypt/BCryptDecrypt in ECB, CBC, CFB (padding, size
 * queries, a short buffer, the IV after a call, a NULL IV), GCM and CCM
 * (BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO, its layout, chained calls, a
 * wrong tag), BCryptExportKey/ImportKey, BCryptDuplicateKey, DES, 3DES,
 * RC2 and RC4, HMAC (BCryptHash/BCryptCreateHash with a secret) and the
 * KDFs (PBKDF2, HKDF, SP800-108 counter mode with HMAC).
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
    printf("done\n");
    return 0;
}
