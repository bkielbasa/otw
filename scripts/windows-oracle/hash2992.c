/* What BCryptHashData, BCryptHash and CryptHashData do when the input
 * buffer is NULL, unmapped, PAGE_NOACCESS or crosses into an unreadable
 * page, and how handle/state/flag checks order against it (#2992).
 *
 * Built 32- and 64-bit:
 *   cl /nologo /W3 /MT hash2992.c bcrypt.lib advapi32.lib
 */
#define _CRT_SECURE_NO_WARNINGS
#define _WIN32_WINNT 0x0A00
#define NTDDI_VERSION 0x0A00000C
#include <windows.h>
#include <wincrypt.h>
#include <bcrypt.h>
#include <stdio.h>
#include <string.h>

#define SENT 0x1234
#define NOWHERE ((UCHAR *)(ULONG_PTR)0x77)

static UCHAR *unmapped_res;
static UCHAR *unmapped_na;
static UCHAR *pair_res;
static UCHAR *pair_na;
static UCHAR bogus_obj[64];

static const UCHAR AES_KEY16[16] = {
    0x2b, 0x7e, 0x15, 0x16, 0x28, 0xae, 0xd2, 0xa6,
    0xab, 0xf7, 0x15, 0x88, 0x09, 0xcf, 0x4f, 0x3c
};
static const UCHAR GMAC_IV12[12] = {
    0xe0, 0xe0, 0x0f, 0x19, 0xfe, 0xd7, 0xba, 0x01,
    0x36, 0xa7, 0x97, 0xf3
};
static const UCHAR MSG_ABC[3] = { 'a', 'b', 'c' };
static const UCHAR MAC_KEY[3] = { 'k', 'e', 'y' };
static const UCHAR MSG_PRE[1] = { 'X' };

typedef struct {
    int raised;
    DWORD code;
    ULONG_PTR op;
    ULONG_PTR addr;
} Exc;

static int capture(EXCEPTION_POINTERS *ep, Exc *out)
{
    out->raised = 1;
    out->code = ep->ExceptionRecord->ExceptionCode;
    out->op = ep->ExceptionRecord->NumberParameters >= 1
        ? ep->ExceptionRecord->ExceptionInformation[0] : 99;
    out->addr = ep->ExceptionRecord->NumberParameters >= 2
        ? ep->ExceptionRecord->ExceptionInformation[1] : 0;
    return EXCEPTION_EXECUTE_HANDLER;
}

static void format_addr(ULONG_PTR addr, char *buf, size_t cap)
{
    if (addr == 0) {
        snprintf(buf, cap, "0");
    } else if (addr == 0x77) {
        snprintf(buf, cap, "0x77");
    } else if (addr >= (ULONG_PTR)unmapped_res && addr < (ULONG_PTR)unmapped_res + 0x2000) {
        snprintf(buf, cap, "unmapped_res+%lu", (unsigned long)(addr - (ULONG_PTR)unmapped_res));
    } else if (addr >= (ULONG_PTR)unmapped_na && addr < (ULONG_PTR)unmapped_na + 0x1000) {
        snprintf(buf, cap, "unmapped_na+%lu", (unsigned long)(addr - (ULONG_PTR)unmapped_na));
    } else if (addr >= (ULONG_PTR)pair_res && addr < (ULONG_PTR)pair_res + 0x2000) {
        snprintf(buf, cap, "pair_res+%lu", (unsigned long)(addr - (ULONG_PTR)pair_res));
    } else if (addr >= (ULONG_PTR)pair_na && addr < (ULONG_PTR)pair_na + 0x2000) {
        snprintf(buf, cap, "pair_na+%lu", (unsigned long)(addr - (ULONG_PTR)pair_na));
    } else {
        snprintf(buf, cap, "other");
    }
}

static void print_hex(const UCHAR *p, ULONG n)
{
    ULONG i;
    for (i = 0; i < n; i++)
        printf("%02x", p[i]);
}

static int all_cc(const UCHAR *p, ULONG n)
{
    ULONG i;
    for (i = 0; i < n; i++)
        if (p[i] != 0xCC)
            return 0;
    return 1;
}

typedef enum {
    HK_PLAIN = 0,
    HK_PSEUDO,
    HK_REUSABLE,
    HK_HMAC,
    HK_CMAC,
    HK_GMAC_IV,
    HK_GMAC_NOIV,
    HK_COUNT
} HashKind;

static const char *KIND_NAMES[HK_COUNT] = {
    "plain", "pseudo", "reusable", "hmac", "cmac", "gmac_iv", "gmac_noiv"
};

static BCRYPT_ALG_HANDLE opened_sha256;

static ULONG kind_digest_len(HashKind k)
{
    return (k == HK_CMAC || k == HK_GMAC_IV || k == HK_GMAC_NOIV) ? 16 : 32;
}

static BCRYPT_HASH_HANDLE make_bcrypt_hash(HashKind k)
{
    BCRYPT_HASH_HANDLE h = NULL;
    NTSTATUS st = 0;
    switch (k) {
    case HK_PLAIN:
        st = BCryptCreateHash(opened_sha256, &h, NULL, 0, NULL, 0, 0);
        break;
    case HK_PSEUDO:
        st = BCryptCreateHash((BCRYPT_ALG_HANDLE)(ULONG_PTR)0x41, &h, NULL, 0, NULL, 0, 0);
        break;
    case HK_REUSABLE:
        st = BCryptCreateHash((BCRYPT_ALG_HANDLE)(ULONG_PTR)0x41, &h, NULL, 0, NULL, 0, 0x20);
        break;
    case HK_HMAC:
        st = BCryptCreateHash((BCRYPT_ALG_HANDLE)(ULONG_PTR)0xB1, &h, NULL, 0, (PUCHAR)MAC_KEY, 3, 0);
        break;
    case HK_CMAC:
        st = BCryptCreateHash((BCRYPT_ALG_HANDLE)(ULONG_PTR)0x101, &h, NULL, 0, (PUCHAR)AES_KEY16, 16, 0);
        break;
    case HK_GMAC_IV:
        st = BCryptCreateHash((BCRYPT_ALG_HANDLE)(ULONG_PTR)0x111, &h, NULL, 0, (PUCHAR)AES_KEY16, 16, 0);
        if (st == 0)
            st = BCryptSetProperty(h, L"IV", (PUCHAR)GMAC_IV12, 12, 0);
        break;
    case HK_GMAC_NOIV:
        st = BCryptCreateHash((BCRYPT_ALG_HANDLE)(ULONG_PTR)0x111, &h, NULL, 0, (PUCHAR)AES_KEY16, 16, 0);
        break;
    default:
        break;
    }
    if (st != 0)
        return NULL;
    return h;
}

static void test_bcrypt_hashdata_case(HashKind k, const char *tag, UCHAR *ptr, ULONG len, ULONG flags)
{
    BCRYPT_HASH_HANDLE h = make_bcrypt_hash(k);
    Exc exc = {0};
    NTSTATUS st = 0xdeadbeef;
    DWORD err = 0;
    UCHAR out[32], ref_pre[32];
    ULONG dlen = kind_digest_len(k);
    NTSTATUS fst = 0xdeadbeef;
    Exc fexc = {0};
    int has_ref = 0;

    if (k != HK_GMAC_NOIV) {
        BCRYPT_HASH_HANDLE hr = make_bcrypt_hash(k);
        BCryptHashData(hr, (PUCHAR)MSG_PRE, 1, 0);
        BCryptFinishHash(hr, ref_pre, dlen, 0);
        BCryptDestroyHash(hr);
        has_ref = 1;

        BCryptHashData(h, (PUCHAR)MSG_PRE, 1, 0);
    }

    SetLastError(SENT);
    __try {
        st = BCryptHashData(h, ptr, len, flags);
        err = GetLastError();
    } __except (capture(GetExceptionInformation(), &exc)) {
        err = GetLastError();
    }

    memset(out, 0xCC, sizeof out);
    __try {
        fst = BCryptFinishHash(h, out, dlen, 0);
    } __except (capture(GetExceptionInformation(), &fexc)) {
    }

    printf("bhd %s %s:", KIND_NAMES[k], tag);
    if (exc.raised) {
        char abuf[64];
        format_addr(exc.addr, abuf, sizeof abuf);
        printf(" raised %08lx op=%lu at=%s err=%lu",
               exc.code, (unsigned long)exc.op, abuf, err);
    } else {
        printf(" st=%08lx err=%lu", (unsigned long)st, err);
    }
    if (fexc.raised) {
        printf(" fin=raised:%08lx", fexc.code);
    } else if (fst != 0) {
        printf(" fin=st:%08lx", (unsigned long)fst);
    } else if (has_ref && memcmp(out, ref_pre, dlen) == 0) {
        printf(" fin=unchanged");
    } else {
        printf(" fin=");
        print_hex(out, dlen);
    }
    printf("\n");

    BCryptDestroyHash(h);
}

static void run_bcrypt_hashdata_suite(void)
{
    int ki;
    for (ki = 0; ki < HK_COUNT; ki++) {
        HashKind k = (HashKind)ki;
        test_bcrypt_hashdata_case(k, "valid_abc", (UCHAR *)MSG_ABC, 3, 0);
        test_bcrypt_hashdata_case(k, "valid_zero", (UCHAR *)MSG_ABC, 0, 0);
        test_bcrypt_hashdata_case(k, "null_zero", NULL, 0, 0);
        test_bcrypt_hashdata_case(k, "null_len3", NULL, 3, 0);
        test_bcrypt_hashdata_case(k, "nowhere_zero", NOWHERE, 0, 0);
        test_bcrypt_hashdata_case(k, "nowhere_len3", NOWHERE, 3, 0);
        test_bcrypt_hashdata_case(k, "res_zero", unmapped_res, 0, 0);
        test_bcrypt_hashdata_case(k, "res_len3", unmapped_res, 3, 0);
        test_bcrypt_hashdata_case(k, "na_zero", unmapped_na, 0, 0);
        test_bcrypt_hashdata_case(k, "na_len3", unmapped_na, 3, 0);
        test_bcrypt_hashdata_case(k, "cross_res_short", pair_res + 0x1000 - 3, 6, 0);
        test_bcrypt_hashdata_case(k, "cross_na_short", pair_na + 0x1000 - 3, 6, 0);
        test_bcrypt_hashdata_case(k, "cross_res_block", pair_res + 0x1000 - 80, 100, 0);
        test_bcrypt_hashdata_case(k, "bad_flags_valid", (UCHAR *)MSG_ABC, 3, 1);
        test_bcrypt_hashdata_case(k, "bad_flags_null3", NULL, 3, 1);
        test_bcrypt_hashdata_case(k, "bad_flags_res3", unmapped_res, 3, 1);
    }
}

static void call_bhd_raw(const char *tag, BCRYPT_HASH_HANDLE h, UCHAR *ptr, ULONG len, ULONG flags)
{
    Exc exc = {0};
    NTSTATUS st = 0xdeadbeef;
    DWORD err = 0;
    SetLastError(SENT);
    __try {
        st = BCryptHashData(h, ptr, len, flags);
        err = GetLastError();
    } __except (capture(GetExceptionInformation(), &exc)) {
        err = GetLastError();
    }
    printf("bhd_prec %s:", tag);
    if (exc.raised) {
        char abuf[64];
        format_addr(exc.addr, abuf, sizeof abuf);
        printf(" raised %08lx op=%lu at=%s err=%lu\n",
               exc.code, (unsigned long)exc.op, abuf, err);
    } else {
        printf(" st=%08lx err=%lu\n", (unsigned long)st, err);
    }
}

static void run_bcrypt_precedence(void)
{
    BCRYPT_HASH_HANDLE fin;
    UCHAR tmp[32];

    call_bhd_raw("nullh_valid", NULL, (UCHAR *)MSG_ABC, 3, 0);
    call_bhd_raw("nullh_null0", NULL, NULL, 0, 0);
    call_bhd_raw("nullh_null3", NULL, NULL, 3, 0);
    call_bhd_raw("nullh_res0", NULL, unmapped_res, 0, 0);
    call_bhd_raw("nullh_res3", NULL, unmapped_res, 3, 0);
    call_bhd_raw("nullh_flags", NULL, (UCHAR *)MSG_ABC, 3, 1);

    call_bhd_raw("bogush_valid", (BCRYPT_HASH_HANDLE)bogus_obj, (UCHAR *)MSG_ABC, 3, 0);
    call_bhd_raw("bogush_null3", (BCRYPT_HASH_HANDLE)bogus_obj, NULL, 3, 0);
    call_bhd_raw("bogush_res3", (BCRYPT_HASH_HANDLE)bogus_obj, unmapped_res, 3, 0);

    fin = make_bcrypt_hash(HK_PLAIN);
    BCryptFinishHash(fin, tmp, 32, 0);
    call_bhd_raw("finished_valid3", fin, (UCHAR *)MSG_ABC, 3, 0);
    call_bhd_raw("finished_valid0", fin, (UCHAR *)MSG_ABC, 0, 0);
    call_bhd_raw("finished_null0", fin, NULL, 0, 0);
    call_bhd_raw("finished_null3", fin, NULL, 3, 0);
    call_bhd_raw("finished_res0", fin, unmapped_res, 0, 0);
    call_bhd_raw("finished_res3", fin, unmapped_res, 3, 0);
    call_bhd_raw("finished_flags", fin, (UCHAR *)MSG_ABC, 3, 1);
    BCryptDestroyHash(fin);
}

static void call_bhash(const char *tag, BCRYPT_ALG_HANDLE alg, UCHAR *sec, ULONG seclen,
                       UCHAR *inp, ULONG inplen, UCHAR *outbuf, ULONG outlen, ULONG checklen)
{
    Exc exc = {0};
    NTSTATUS st = 0xdeadbeef;
    DWORD err = 0;
    SetLastError(SENT);
    __try {
        st = BCryptHash(alg, sec, seclen, inp, inplen, outbuf, outlen);
        err = GetLastError();
    } __except (capture(GetExceptionInformation(), &exc)) {
        err = GetLastError();
    }
    printf("bhash %s:", tag);
    if (exc.raised) {
        char abuf[64];
        format_addr(exc.addr, abuf, sizeof abuf);
        printf(" raised %08lx op=%lu at=%s err=%lu",
               exc.code, (unsigned long)exc.op, abuf, err);
    } else {
        printf(" st=%08lx err=%lu", (unsigned long)st, err);
    }
    if (outbuf && checklen > 0) {
        if (all_cc(outbuf, checklen)) {
            printf(" out=unwritten");
        } else {
            printf(" out=");
            print_hex(outbuf, checklen);
        }
    }
    printf("\n");
}

static void run_bcrypt_oneshot(void)
{
    UCHAR out[64];
    BCRYPT_ALG_HANDLE sha = (BCRYPT_ALG_HANDLE)(ULONG_PTR)0x41;
    BCRYPT_ALG_HANDLE hmac = (BCRYPT_ALG_HANDLE)(ULONG_PTR)0xB1;
    BCRYPT_ALG_HANDLE cmac = (BCRYPT_ALG_HANDLE)(ULONG_PTR)0x101;
    BCRYPT_ALG_HANDLE gmac = (BCRYPT_ALG_HANDLE)(ULONG_PTR)0x111;

    #define ONE(tag, alg, s, sl, i, il, o, ol, cl) \
        do { memset(out, 0xCC, sizeof out); call_bhash(tag, alg, s, sl, i, il, o, ol, cl); } while (0)

    ONE("plain_valid", sha, NULL, 0, (UCHAR *)MSG_ABC, 3, out, 32, 32);
    ONE("plain_valid0", sha, NULL, 0, (UCHAR *)MSG_ABC, 0, out, 32, 32);
    ONE("plain_null0", sha, NULL, 0, NULL, 0, out, 32, 32);
    ONE("plain_null3", sha, NULL, 0, NULL, 3, out, 32, 32);
    ONE("plain_nowhere0", sha, NULL, 0, NOWHERE, 0, out, 32, 32);
    ONE("plain_nowhere3", sha, NULL, 0, NOWHERE, 3, out, 32, 32);
    ONE("plain_res0", sha, NULL, 0, unmapped_res, 0, out, 32, 32);
    ONE("plain_res3", sha, NULL, 0, unmapped_res, 3, out, 32, 32);
    ONE("plain_na0", sha, NULL, 0, unmapped_na, 0, out, 32, 32);
    ONE("plain_na3", sha, NULL, 0, unmapped_na, 3, out, 32, 32);
    ONE("plain_cross", sha, NULL, 0, pair_res + 0x1000 - 3, 6, out, 32, 32);
    ONE("plain_badlen_res3", sha, NULL, 0, unmapped_res, 3, out, 20, 32);
    ONE("plain_nullout_res3", sha, NULL, 0, unmapped_res, 3, NULL, 32, 0);
    ONE("plain_nullout_valid", sha, NULL, 0, (UCHAR *)MSG_ABC, 3, NULL, 32, 0);
    ONE("plain_sec_res3", sha, (UCHAR *)MAC_KEY, 3, unmapped_res, 3, out, 32, 32);
    ONE("plain_nullalg_res3", NULL, NULL, 0, unmapped_res, 3, out, 32, 32);
    ONE("plain_bogusalg_res3", (BCRYPT_ALG_HANDLE)bogus_obj, NULL, 0, unmapped_res, 3, out, 32, 32);

    ONE("hmac_valid", hmac, (UCHAR *)MAC_KEY, 3, (UCHAR *)MSG_ABC, 3, out, 32, 32);
    ONE("hmac_in_null0", hmac, (UCHAR *)MAC_KEY, 3, NULL, 0, out, 32, 32);
    ONE("hmac_in_null3", hmac, (UCHAR *)MAC_KEY, 3, NULL, 3, out, 32, 32);
    ONE("hmac_in_res0", hmac, (UCHAR *)MAC_KEY, 3, unmapped_res, 0, out, 32, 32);
    ONE("hmac_in_res3", hmac, (UCHAR *)MAC_KEY, 3, unmapped_res, 3, out, 32, 32);
    ONE("hmac_in_cross", hmac, (UCHAR *)MAC_KEY, 3, pair_res + 0x1000 - 3, 6, out, 32, 32);
    ONE("hmac_sec_null0", hmac, NULL, 0, (UCHAR *)MSG_ABC, 3, out, 32, 32);
    ONE("hmac_sec_null3", hmac, NULL, 3, (UCHAR *)MSG_ABC, 3, out, 32, 32);
    ONE("hmac_sec_res0", hmac, unmapped_res, 0, (UCHAR *)MSG_ABC, 3, out, 32, 32);
    ONE("hmac_sec_res3", hmac, unmapped_res, 3, (UCHAR *)MSG_ABC, 3, out, 32, 32);
    ONE("hmac_sec_cross", hmac, pair_res + 0x1000 - 3, 6, (UCHAR *)MSG_ABC, 3, out, 32, 32);
    ONE("hmac_badlen_res3", hmac, (UCHAR *)MAC_KEY, 3, unmapped_res, 3, out, 20, 32);
    ONE("hmac_nullout_res3", hmac, (UCHAR *)MAC_KEY, 3, unmapped_res, 3, NULL, 32, 0);

    ONE("cmac_valid", cmac, (UCHAR *)AES_KEY16, 16, (UCHAR *)MSG_ABC, 3, out, 16, 16);
    ONE("cmac_in_null0", cmac, (UCHAR *)AES_KEY16, 16, NULL, 0, out, 16, 16);
    ONE("cmac_in_null3", cmac, (UCHAR *)AES_KEY16, 16, NULL, 3, out, 16, 16);
    ONE("cmac_in_res0", cmac, (UCHAR *)AES_KEY16, 16, unmapped_res, 0, out, 16, 16);
    ONE("cmac_in_res3", cmac, (UCHAR *)AES_KEY16, 16, unmapped_res, 3, out, 16, 16);
    ONE("cmac_in_cross", cmac, (UCHAR *)AES_KEY16, 16, pair_res + 0x1000 - 3, 6, out, 16, 16);
    ONE("cmac_sec_null0", cmac, NULL, 0, (UCHAR *)MSG_ABC, 3, out, 16, 16);
    ONE("cmac_sec_null16", cmac, NULL, 16, (UCHAR *)MSG_ABC, 3, out, 16, 16);
    ONE("cmac_sec_res16", cmac, unmapped_res, 16, (UCHAR *)MSG_ABC, 3, out, 16, 16);
    ONE("cmac_sec_cross", cmac, pair_res + 0x1000 - 8, 16, (UCHAR *)MSG_ABC, 3, out, 16, 16);
    ONE("cmac_badlen_res3", cmac, (UCHAR *)AES_KEY16, 16, unmapped_res, 3, out, 8, 16);

    ONE("gmac_in_null3", gmac, (UCHAR *)AES_KEY16, 16, NULL, 3, out, 16, 16);
    ONE("gmac_in_res3", gmac, (UCHAR *)AES_KEY16, 16, unmapped_res, 3, out, 16, 16);

    #undef ONE
}

static void test_crypt_hashdata_case(HCRYPTPROV prov, const UCHAR *ref_pre, const char *tag,
                                     const BYTE *ptr, DWORD len, DWORD flags)
{
    HCRYPTHASH h = 0;
    Exc exc = {0};
    BOOL ok = 99;
    DWORD err = 0;
    BYTE out[32];
    DWORD dlen = 32;
    BOOL fok = 0;

    CryptCreateHash(prov, CALG_SHA_256, 0, 0, &h);
    CryptHashData(h, MSG_PRE, 1, 0);

    SetLastError(SENT);
    __try {
        ok = CryptHashData(h, ptr, len, flags);
        err = GetLastError();
    } __except (capture(GetExceptionInformation(), &exc)) {
        err = GetLastError();
    }

    memset(out, 0xCC, sizeof out);
    fok = CryptGetHashParam(h, HP_HASHVAL, out, &dlen, 0);

    printf("chd %s:", tag);
    if (exc.raised) {
        char abuf[64];
        format_addr(exc.addr, abuf, sizeof abuf);
        printf(" raised %08lx op=%lu at=%s err=%08lx",
               exc.code, (unsigned long)exc.op, abuf, err);
    } else {
        printf(" ok=%d err=%08lx", (int)ok, err);
    }
    if (!fok) {
        printf(" fin=fail");
    } else if (memcmp(out, ref_pre, 32) == 0) {
        printf(" fin=unchanged");
    } else {
        printf(" fin=");
        print_hex(out, 32);
    }
    printf("\n");

    CryptDestroyHash(h);
}

static void call_chd_raw(const char *tag, HCRYPTHASH h, const BYTE *ptr, DWORD len, DWORD flags)
{
    Exc exc = {0};
    BOOL ok = 99;
    DWORD err = 0;
    SetLastError(SENT);
    __try {
        ok = CryptHashData(h, ptr, len, flags);
        err = GetLastError();
    } __except (capture(GetExceptionInformation(), &exc)) {
        err = GetLastError();
    }
    printf("chd_prec %s:", tag);
    if (exc.raised) {
        char abuf[64];
        format_addr(exc.addr, abuf, sizeof abuf);
        printf(" raised %08lx op=%lu at=%s err=%08lx\n",
               exc.code, (unsigned long)exc.op, abuf, err);
    } else {
        printf(" ok=%d err=%08lx\n", (int)ok, err);
    }
}

static void run_cryptapi_suite(void)
{
    HCRYPTPROV prov = 0;
    HCRYPTHASH href = 0, hfin = 0;
    UCHAR ref_pre[32];
    DWORD dlen = 32;

    CryptAcquireContextW(&prov, NULL, NULL, PROV_RSA_AES, CRYPT_VERIFYCONTEXT);
    CryptCreateHash(prov, CALG_SHA_256, 0, 0, &href);
    CryptHashData(href, MSG_PRE, 1, 0);
    CryptGetHashParam(href, HP_HASHVAL, ref_pre, &dlen, 0);
    CryptDestroyHash(href);

    test_crypt_hashdata_case(prov, ref_pre, "valid_abc", MSG_ABC, 3, 0);
    test_crypt_hashdata_case(prov, ref_pre, "valid_zero", MSG_ABC, 0, 0);
    test_crypt_hashdata_case(prov, ref_pre, "null_zero", NULL, 0, 0);
    test_crypt_hashdata_case(prov, ref_pre, "null_len3", NULL, 3, 0);
    test_crypt_hashdata_case(prov, ref_pre, "nowhere_zero", NOWHERE, 0, 0);
    test_crypt_hashdata_case(prov, ref_pre, "nowhere_len3", NOWHERE, 3, 0);
    test_crypt_hashdata_case(prov, ref_pre, "res_zero", unmapped_res, 0, 0);
    test_crypt_hashdata_case(prov, ref_pre, "res_len3", unmapped_res, 3, 0);
    test_crypt_hashdata_case(prov, ref_pre, "na_zero", unmapped_na, 0, 0);
    test_crypt_hashdata_case(prov, ref_pre, "na_len3", unmapped_na, 3, 0);
    test_crypt_hashdata_case(prov, ref_pre, "cross_res_short", pair_res + 0x1000 - 3, 6, 0);
    test_crypt_hashdata_case(prov, ref_pre, "cross_na_short", pair_na + 0x1000 - 3, 6, 0);
    test_crypt_hashdata_case(prov, ref_pre, "cross_res_block", pair_res + 0x1000 - 80, 100, 0);
    test_crypt_hashdata_case(prov, ref_pre, "userdata_flag", MSG_ABC, 3, 1);
    test_crypt_hashdata_case(prov, ref_pre, "bad_flags_valid", MSG_ABC, 3, 0x100);
    test_crypt_hashdata_case(prov, ref_pre, "bad_flags_null3", NULL, 3, 0x100);
    test_crypt_hashdata_case(prov, ref_pre, "bad_flags_res3", unmapped_res, 3, 0x100);

    call_chd_raw("nullh_valid", 0, MSG_ABC, 3, 0);
    call_chd_raw("nullh_null0", 0, NULL, 0, 0);
    call_chd_raw("nullh_null3", 0, NULL, 3, 0);
    call_chd_raw("nullh_res0", 0, unmapped_res, 0, 0);
    call_chd_raw("nullh_res3", 0, unmapped_res, 3, 0);
    call_chd_raw("bogush_valid", (HCRYPTHASH)(ULONG_PTR)0xDEAD, MSG_ABC, 3, 0);
    call_chd_raw("bogush_null3", (HCRYPTHASH)(ULONG_PTR)0xDEAD, NULL, 3, 0);
    call_chd_raw("bogush_res3", (HCRYPTHASH)(ULONG_PTR)0xDEAD, unmapped_res, 3, 0);

    CryptCreateHash(prov, CALG_SHA_256, 0, 0, &hfin);
    dlen = 32;
    CryptGetHashParam(hfin, HP_HASHVAL, ref_pre, &dlen, 0);
    call_chd_raw("finished_valid3", hfin, MSG_ABC, 3, 0);
    call_chd_raw("finished_valid0", hfin, MSG_ABC, 0, 0);
    call_chd_raw("finished_null0", hfin, NULL, 0, 0);
    call_chd_raw("finished_null3", hfin, NULL, 3, 0);
    call_chd_raw("finished_res0", hfin, unmapped_res, 0, 0);
    call_chd_raw("finished_res3", hfin, unmapped_res, 3, 0);
    call_chd_raw("finished_flags", hfin, MSG_ABC, 3, 0x100);
    CryptDestroyHash(hfin);
    CryptReleaseContext(prov, 0);
}

int main(void)
{
    DWORD old = 0;

    setvbuf(stdout, NULL, _IONBF, 0);

    unmapped_res = (UCHAR *)VirtualAlloc(NULL, 0x2000, MEM_RESERVE, PAGE_NOACCESS);
    unmapped_na = (UCHAR *)VirtualAlloc(NULL, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_NOACCESS);

    pair_res = (UCHAR *)VirtualAlloc(NULL, 0x2000, MEM_RESERVE, PAGE_NOACCESS);
    VirtualAlloc(pair_res, 0x1000, MEM_COMMIT, PAGE_READWRITE);
    memset(pair_res, 'a', 0x1000);
    VirtualProtect(pair_res, 0x1000, PAGE_READONLY, &old);

    pair_na = (UCHAR *)VirtualAlloc(NULL, 0x2000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    memset(pair_na, 'a', 0x1000);
    VirtualProtect(pair_na, 0x1000, PAGE_READONLY, &old);
    VirtualProtect(pair_na + 0x1000, 0x1000, PAGE_NOACCESS, &old);

    BCryptOpenAlgorithmProvider(&opened_sha256, L"SHA256", NULL, 0);

    run_bcrypt_hashdata_suite();
    run_bcrypt_precedence();
    run_bcrypt_oneshot();
    run_cryptapi_suite();

    BCryptCloseAlgorithmProvider(opened_sha256, 0);
    printf("done\n");
    return 0;
}
