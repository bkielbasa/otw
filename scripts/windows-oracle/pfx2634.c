/* PKCS #12 files in CRYPT32 (#2634): PFXIsPFXBlob, PFXVerifyPassword and
 * PFXImportCertStore of files openssl made (`pfx2634-make.sh`: 3DES and
 * SHA-1, PBES2 with AES and SHA-256, RC2, RC4, two certificates, no key,
 * no certificate, no encryption, no MAC, an empty password, one outside
 * ASCII) with the right, a wrong, no and an empty password; of broken
 * ones; the import's flags; what is in the store (each certificate's
 * properties, its key) and what CryptAcquireCertificatePrivateKey answers
 * for it; and files Windows itself exports with a password, none and an
 * empty one.
 *
 * The key sets the imports make are the current user's (or the machine's,
 * with CRYPT_MACHINE_KEYSET) and are deleted at once; no store of the
 * system is written. No call that would show a dialog is made
 * (CRYPT_USER_PROTECTED only with PKCS12_IMPORT_SILENT).
 *
 * One line per call: `is WHAT: ret R err E`, `verify WHAT pw P flags F:
 * ret R err E`, `import WHAT pw P flags F: ret store|null err E`, and under
 * an import that gave a store its certificates.
 *
 * cl /nologo /W3 /MT pfx2634.c
 * pfx2634.exe FOLDER > pfx2634.txt */
#define _CRT_SECURE_NO_WARNINGS
#define _WIN32_WINNT 0x0A00
#define WINVER 0x0A00
#include <windows.h>
#include <wincrypt.h>
#include <ncrypt.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>
#pragma comment(lib, "crypt32.lib")
#pragma comment(lib, "advapi32.lib")
#pragma comment(lib, "ncrypt.lib")

#ifndef PKCS12_ONLY_CERTIFICATES
#define PKCS12_ONLY_CERTIFICATES 0x400
#endif
#ifndef PKCS12_ONLY_NOT_ENCRYPTED_CERTIFICATES
#define PKCS12_ONLY_NOT_ENCRYPTED_CERTIFICATES 0x800
#endif

static const char *folder;
static BYTE file[65536];
static DWORD file_len;

static const wchar_t UNI[] = L"za\x017C\x00F3\x0142\x0107";

static BOOL load(const char *name) {
    char path[600];
    FILE *f;
    sprintf(path, "%s\\%s.pfx", folder, name);
    f = fopen(path, "rb");
    if (!f) {
        printf("no file %s\n", name);
        return FALSE;
    }
    file_len = (DWORD)fread(file, 1, sizeof file, f);
    fclose(f);
    return TRUE;
}

static const char *pw_name(const wchar_t *pw) {
    if (!pw) return "null";
    if (!*pw) return "empty";
    if (!wcscmp(pw, L"otw")) return "otw";
    if (!wcscmp(pw, UNI)) return "uni";
    return "wrong";
}

static void is_pfx(const char *what, CRYPT_DATA_BLOB *b) {
    BOOL r;
    SetLastError(0x1234);
    r = PFXIsPFXBlob(b);
    printf("is %s: ret %d err %08lx\n", what, r, GetLastError());
}

static void verify(const char *what, CRYPT_DATA_BLOB *b, const wchar_t *pw, DWORD flags) {
    BOOL r;
    SetLastError(0x1234);
    r = PFXVerifyPassword(b, pw, flags);
    printf("verify %s pw %s flags %lx: ret %d err %08lx\n", what, pw_name(pw), flags, r, GetLastError());
}

/* A container's name: `guid` for a made up one. */
static void container(const wchar_t *name) {
    int i, dashes = 0;
    if (!name) {
        printf("null");
        return;
    }
    for (i = 0; name[i]; i++) dashes += name[i] == '-';
    if (dashes == 4 && (i == 36 || i == 38)) printf("guid%d", i);
    else printf("(%d chars, %d dashes)", i, dashes);
}

static void drop_key(const CRYPT_KEY_PROV_INFO *p) {
    if (p->dwProvType == 0) {
        NCRYPT_PROV_HANDLE prov = 0;
        NCRYPT_KEY_HANDLE key = 0;
        SECURITY_STATUS s = NCryptOpenStorageProvider(&prov, p->pwszProvName, 0);
        if (s == 0) {
            s = NCryptOpenKey(prov, &key, p->pwszContainerName, 0, (p->dwFlags & CRYPT_MACHINE_KEYSET) | NCRYPT_SILENT_FLAG);
            if (s == 0) s = NCryptDeleteKey(key, NCRYPT_SILENT_FLAG);
            NCryptFreeObject(prov);
        }
        printf("    key set deleted: %08lx\n", (unsigned long)s);
    } else {
        HCRYPTPROV prov = 0;
        BOOL r;
        SetLastError(0);
        r = CryptAcquireContextW(&prov, p->pwszContainerName, p->pwszProvName, p->dwProvType, CRYPT_DELETEKEYSET | CRYPT_SILENT | (p->dwFlags & CRYPT_MACHINE_KEYSET));
        printf("    key set deleted: %08lx\n", r ? 0 : GetLastError());
    }
}

static void acquire(PCCERT_CONTEXT c, DWORD flags) {
    HCRYPTPROV_OR_NCRYPT_KEY_HANDLE h = 0x55;
    DWORD spec = 0x55;
    BOOL frees = 0x55, r;
    SetLastError(0);
    r = CryptAcquireCertificatePrivateKey(c, flags | CRYPT_ACQUIRE_SILENT_FLAG, NULL, &h, &spec, &frees);
    printf("    acquire %lx: ret %d err %08lx handle %s spec %lx frees %d\n", flags, r, r ? 0 : GetLastError(), h ? (h == 0x55 ? "left" : "yes") : "0", spec, frees);
    if (r && frees) {
        if (spec == CERT_NCRYPT_KEY_SPEC) NCryptFreeObject(h);
        else CryptReleaseContext(h, 0);
    }
}

static BYTE prop[65536];

static void show(HCERTSTORE s, BOOL keys) {
    PCCERT_CONTEXT c = NULL;
    int n = 0;
    SetLastError(0);
    while ((c = CertEnumCertificatesInStore(s, c)) != NULL) {
        wchar_t name[128] = L"";
        DWORD id = 0, size;
        n++;
        CertGetNameStringW(c, CERT_NAME_ATTR_TYPE, 0, (void *)szOID_COMMON_NAME, name, 128);
        printf("  cert %ls: properties", name);
        while ((id = CertEnumCertificateContextProperties(c, id)) != 0) {
            size = sizeof prop;
            if (CertGetCertificateContextProperty(c, id, prop, &size)) printf(" %lu", id);
            else printf(" %lu(err %08lx)", id, GetLastError());
        }
        printf("\n");
        size = sizeof prop;
        if (CertGetCertificateContextProperty(c, CERT_FRIENDLY_NAME_PROP_ID, prop, &size)) printf("    friendly name \"%ls\" size %lu\n", (wchar_t *)prop, size);
        size = sizeof prop;
        if (CertGetCertificateContextProperty(c, CERT_KEY_PROV_INFO_PROP_ID, prop, &size)) {
            CRYPT_KEY_PROV_INFO *p = (CRYPT_KEY_PROV_INFO *)prop;
            printf("    key container ");
            container(p->pwszContainerName);
            printf(" provider \"%ls\" type %lu flags %lx params %lu spec %lu\n", p->pwszProvName ? p->pwszProvName : L"(null)", p->dwProvType, p->dwFlags, p->cProvParam, p->dwKeySpec);
        }
        size = sizeof prop;
        if (CertGetCertificateContextProperty(c, CERT_KEY_CONTEXT_PROP_ID, prop, &size)) {
            CERT_KEY_CONTEXT *k = (CERT_KEY_CONTEXT *)prop;
            printf("    key context %s spec %lx\n", k->hCryptProv ? "yes" : "0", k->dwKeySpec);
        }
        if (keys) {
            acquire(c, 0);
            acquire(c, CRYPT_ACQUIRE_ALLOW_NCRYPT_KEY_FLAG);
            acquire(c, CRYPT_ACQUIRE_CACHE_FLAG | CRYPT_ACQUIRE_PREFER_NCRYPT_KEY_FLAG);
        }
    }
    printf("  certs %d, then err %08lx\n", n, GetLastError());
    {
        PCCRL_CONTEXT l = CertEnumCRLsInStore(s, NULL);
        if (l) {
            printf("  a CRL\n");
            CertFreeCRLContext(l);
        }
    }
}

static void drop_keys(HCERTSTORE s) {
    PCCERT_CONTEXT c = NULL;
    while ((c = CertEnumCertificatesInStore(s, c)) != NULL) {
        DWORD size = sizeof prop;
        if (CertGetCertificateContextProperty(c, CERT_KEY_PROV_INFO_PROP_ID, prop, &size)) drop_key((CRYPT_KEY_PROV_INFO *)prop);
    }
}

static HCERTSTORE import(const char *what, CRYPT_DATA_BLOB *b, const wchar_t *pw, DWORD flags, BOOL keys) {
    HCERTSTORE s;
    DWORD e;
    SetLastError(0x1234);
    s = PFXImportCertStore(b, pw, flags);
    e = GetLastError();
    printf("import %s pw %s flags %lx: ret %s err %08lx\n", what, pw_name(pw), flags, s ? "store" : "null", e);
    if (s) show(s, keys);
    fflush(stdout);
    return s;
}

static void import_drop(const char *what, CRYPT_DATA_BLOB *b, const wchar_t *pw, DWORD flags, BOOL keys) {
    HCERTSTORE s = import(what, b, pw, flags, keys);
    if (s) {
        drop_keys(s);
        printf("  close %d\n", CertCloseStore(s, 0));
    }
}

static void whole(const char *what, CRYPT_DATA_BLOB *b) {
    static const wchar_t *const pws[] = { L"otw", L"nope", NULL, L"", UNI };
    int i;
    is_pfx(what, b);
    for (i = 0; i < 5; i++) verify(what, b, pws[i], 0);
    for (i = 0; i < 5; i++) import_drop(what, b, pws[i], 0, i == 0);
}

/* `file` as it was, changed: what a program may be handed. */
static void broken(const char *what, const BYTE *bytes, DWORD len) {
    CRYPT_DATA_BLOB b;
    b.cbData = len;
    b.pbData = (BYTE *)bytes;
    is_pfx(what, &b);
    verify(what, &b, L"otw", 0);
    import_drop(what, &b, L"otw", 0, FALSE);
}

/* The last place `needle` is at in `file`. */
static DWORD find_last(const BYTE *needle, DWORD n) {
    DWORD i, at = 0;
    for (i = 0; i + n <= file_len; i++)
        if (!memcmp(file + i, needle, n)) at = i;
    return at;
}

static void breakages(void) {
    static BYTE copy[70000];
    static const BYTE tiny[] = { 0x30, 0 };
    static const BYTE text[] = "not a PKCS #12 file at all";
    static const BYTE sha1[] = { 0x2B, 0x0E, 0x03, 0x02, 0x1A };
    static const BYTE tdes[] = { 0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x0C, 0x01, 0x03 };
    DWORD at;
    CRYPT_DATA_BLOB b;

    if (!load("des")) return;
    b.cbData = 0;
    b.pbData = NULL;
    is_pfx("no bytes, null", &b);
    verify("no bytes, null", &b, L"otw", 0);
    import_drop("no bytes, null", &b, L"otw", 0, FALSE);
    broken("no bytes", file, 0);
    broken("one byte", file, 1);
    broken("an empty sequence", tiny, sizeof tiny);
    broken("text", text, sizeof text - 1);
    broken("half", file, file_len / 2);
    broken("one byte short", file, file_len - 1);
    memcpy(copy, file, file_len);
    memset(copy + file_len, 0, 16);
    broken("16 bytes after it", copy, file_len + 16);
    /* the version, the first INTEGER */
    copy[6] = 2;
    broken("version 2", copy, file_len);
    copy[6] = 4;
    broken("version 4", copy, file_len);
    memcpy(copy, file, file_len);
    copy[file_len / 2] ^= 1;
    broken("a bit of the content", copy, file_len);
    /* the MAC: its algorithm, its digest (25 bytes on: NULL, OCTET STRING), the count */
    memcpy(copy, file, file_len);
    at = find_last(sha1, sizeof sha1);
    copy[at + 9] ^= 1;
    broken("a bit of the MAC", copy, file_len);
    memcpy(copy, file, file_len);
    copy[at + 4] = 0x7A;
    broken("a MAC of an unknown hash", copy, file_len);
    memcpy(copy, file, file_len);
    copy[file_len - 1] ^= 1;
    broken("another count", copy, file_len);
    /* without a MAC what is broken inside is seen by itself */
    if (!load("nomac")) return;
    memcpy(copy, file, file_len);
    copy[file_len / 4] ^= 1;
    broken("no MAC, a bit of the certificates", copy, file_len);
    memcpy(copy, file, file_len);
    at = find_last(tdes, sizeof tdes);
    copy[at + 9] = 0x77;
    broken("no MAC, the key's cipher unknown", copy, file_len);
    memcpy(copy, file, file_len);
    copy[file_len - 100] ^= 1;
    broken("no MAC, near its end", copy, file_len);
}

/* The end of the DER element at `at`. */
static DWORD end_of(const BYTE *b, DWORD at) {
    DWORD n = b[at + 1], i, len = 0;
    if (n < 0x80) return at + 2 + n;
    n &= 0x7F;
    for (i = 0; i < n; i++) len = len << 8 | b[at + 2 + i];
    return at + 2 + n + len;
}

/* `file` without its MAC (what openssl's -nomac leaves has its
 * certificates in the clear). */
static BOOL without_mac(const char *name) {
    DWORD end;
    if (!load(name) || file[0] != 0x30 || file[1] != 0x82) return FALSE;
    end = end_of(file, end_of(file, 4));
    file[2] = (BYTE)((end - 4) >> 8);
    file[3] = (BYTE)(end - 4);
    file_len = end;
    return TRUE;
}

static void show_marker(const char *what, CRYPT_DATA_BLOB *b, DWORD flags) {
    HCERTSTORE s = PFXImportCertStore(b, L"otw", flags);
    PCCERT_CONTEXT c = s ? CertEnumCertificatesInStore(s, NULL) : NULL;
    DWORD size = sizeof prop;
    if (c && CertGetCertificateContextProperty(c, CERT_KEY_PROV_INFO_PROP_ID, prop, &size)) {
        CRYPT_KEY_PROV_INFO *p = (CRYPT_KEY_PROV_INFO *)prop;
        printf("marker %s flags %lx: \"%ls\" \"%ls\"\n", what, flags, p->pwszContainerName, p->pwszProvName);
    }
    if (c) CertFreeCertificateContext(c);
    if (s) CertCloseStore(s, 0);
}

/* Round b: files without a MAC whose certificates are encrypted, wrong
 * parts in the clear, each flag by itself, and what is looked at first. */
static void round_b(void) {
    static BYTE copy[70000];
    static const wchar_t *const pws[] = { L"otw", L"nope", NULL, L"" };
    static const char *const names[] = { "des", "aes", "rc4", "chain", "certonly" };
    static const BYTE tdes[] = { 0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x0C, 0x01, 0x03 };
    static const BYTE x509[] = { 0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x16, 0x01 };
    static const BYTE bag[] = { 0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x0C, 0x0A, 0x01 };
    static const BYTE rsa[] = { 0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x01 };
    CRYPT_DATA_BLOB b;
    DWORD at, i, j;
    char what[80];

    printf("== round b\n");
    for (i = 0; i < sizeof names / sizeof *names; i++) {
        if (!without_mac(names[i])) continue;
        b.cbData = file_len;
        b.pbData = file;
        sprintf(what, "%s without its MAC", names[i]);
        for (j = 0; j < 4; j++) {
            verify(what, &b, pws[j], 0);
            import_drop(what, &b, pws[j], 0, FALSE);
            import_drop(what, &b, pws[j], PKCS12_ONLY_CERTIFICATES, FALSE);
        }
    }
    if (without_mac("des")) {
        memcpy(copy, file, file_len);
        copy[file_len / 5] ^= 1;
        broken("des without its MAC, a bit of the certificates", copy, file_len);
        memcpy(copy, file, file_len);
        for (at = 0; at + sizeof tdes <= file_len && memcmp(file + at, tdes, sizeof tdes); at++) {}
        copy[at + 9] = 0x77;
        broken("des without its MAC, the certificates' cipher unknown", copy, file_len);
        copy[at + 9] = 0x03;
        copy[at + 10] = 0x31;
        broken("des without its MAC, the cipher's parameters wrong", copy, file_len);
    }
    if (load("nomacplain")) {
        at = find_last(x509, sizeof x509);
        memcpy(copy, file, file_len);
        /* [0] { OCTET STRING { SEQUENCE: each with four bytes of header */
        copy[at + 18] = 0x31;
        broken("in the clear, the certificate no SEQUENCE", copy, file_len);
        memcpy(copy, file, file_len);
        copy[at + 9] = 2;
        broken("in the clear, a certificate of another kind", copy, file_len);
        memcpy(copy, file, file_len);
        copy[at + 14] = 5;
        broken("in the clear, the certificate no OCTET STRING", copy, file_len);
        memcpy(copy, file, file_len);
        copy[find_last(bag, sizeof bag) + 10] = 9;
        broken("in the clear, the key's bag of another kind", copy, file_len);
        memcpy(copy, file, file_len);
        copy[find_last(rsa, sizeof rsa) + 8] = 0x77;
        broken("in the clear, the key's algorithm unknown", copy, file_len);
        memcpy(copy, file, file_len);
        copy[30] = 0x31;
        broken("in the clear, the safe no SEQUENCE", copy, file_len);
    }
    if (load("des")) {
        b.cbData = file_len;
        b.pbData = file;
        for (i = 0; i < 32; i++) {
            /* CRYPT_USER_PROTECTED by itself asks the user; CRYPT32
             * faults on 0x10000000 (run 52432827429, all four) */
            if (i != 1 && i != 28) import_drop("des", &b, L"otw", 1u << i, FALSE);
        }
        import_drop("des", &b, L"nope", 8, FALSE);
        b.cbData = 1;
        import_drop("one byte", &b, L"otw", 8, FALSE);
        b.cbData = file_len;
        show_marker("des", &b, PKCS12_ONLY_CERTIFICATES);
    }
    if (load("nomacplain")) {
        b.cbData = file_len;
        b.pbData = file;
        show_marker("nomacplain", &b, PKCS12_ONLY_NOT_ENCRYPTED_CERTIFICATES);
    }
    if (load("chain")) {
        b.cbData = file_len;
        b.pbData = file;
        import_drop("chain", &b, L"otw", PKCS12_ONLY_CERTIFICATES, FALSE);
    }
    if (load("keyonly")) {
        b.cbData = file_len;
        b.pbData = file;
        import_drop("keyonly", &b, L"otw", PKCS12_ONLY_CERTIFICATES, FALSE);
        import_drop("keyonly", &b, L"nope", PKCS12_ONLY_CERTIFICATES, FALSE);
        import_drop("keyonly", &b, L"otw", PKCS12_ONLY_NOT_ENCRYPTED_CERTIFICATES, FALSE);
    }
    if (load("certonly")) {
        b.cbData = file_len;
        b.pbData = file;
        import_drop("certonly", &b, L"otw", PKCS12_ONLY_CERTIFICATES, FALSE);
    }
}

static void flags_of(const char *name) {
    static const DWORD flags[] = {
        CRYPT_EXPORTABLE, PKCS12_IMPORT_SILENT, CRYPT_USER_KEYSET, CRYPT_MACHINE_KEYSET, PKCS12_PREFER_CNG_KSP, PKCS12_ALWAYS_CNG_KSP,
        PKCS12_ONLY_CERTIFICATES, PKCS12_ONLY_NOT_ENCRYPTED_CERTIFICATES, PKCS12_ONLY_CERTIFICATES | PKCS12_ONLY_NOT_ENCRYPTED_CERTIFICATES,
        PKCS12_ALLOW_OVERWRITE_KEY, PKCS12_NO_PERSIST_KEY, PKCS12_NO_PERSIST_KEY | PKCS12_ALWAYS_CNG_KSP, PKCS12_INCLUDE_EXTENDED_PROPERTIES,
        CRYPT_USER_PROTECTED | PKCS12_IMPORT_SILENT, 0x8, 0x80, 0x2000, 0x40000000, 0x80000000,
    };
    CRYPT_DATA_BLOB b;
    int i;
    if (!load(name)) return;
    b.cbData = file_len;
    b.pbData = file;
    for (i = 0; i < sizeof flags / sizeof *flags; i++) {
        char what[64];
        sprintf(what, "%s", name);
        import_drop(what, &b, L"otw", flags[i], TRUE);
    }
    import_drop(name, &b, L"nope", PKCS12_ONLY_CERTIFICATES, FALSE);
    import_drop(name, &b, L"nope", PKCS12_ONLY_NOT_ENCRYPTED_CERTIFICATES, FALSE);
    import_drop(name, &b, NULL, PKCS12_ONLY_NOT_ENCRYPTED_CERTIFICATES, FALSE);
    verify(name, &b, L"otw", 1);
    verify(name, &b, L"otw", 0x80000000);
    verify(name, &b, L"nope", 1);
}

/* What Windows itself exports: with a password, none, an empty one. */
static void exported(void) {
    static const wchar_t *const pws[] = { L"otw", NULL, L"" };
    CRYPT_DATA_BLOB b, out;
    HCERTSTORE s;
    int i;
    if (!load("chain")) return;
    b.cbData = file_len;
    b.pbData = file;
    s = import("chain", &b, L"otw", CRYPT_EXPORTABLE, FALSE);
    if (!s) return;
    for (i = 0; i < 3; i++) {
        char what[64], path[600];
        FILE *f;
        BOOL r;
        out.cbData = 0;
        out.pbData = NULL;
        SetLastError(0);
        r = PFXExportCertStoreEx(s, &out, pws[i], NULL, EXPORT_PRIVATE_KEYS);
        printf("export pw %s: ret %d err %08lx\n", pw_name(pws[i]), r, GetLastError());
        if (!r) continue;
        out.pbData = malloc(out.cbData);
        r = PFXExportCertStoreEx(s, &out, pws[i], NULL, EXPORT_PRIVATE_KEYS);
        if (r) {
            sprintf(what, "exported-%s", pw_name(pws[i]));
            sprintf(path, "%s\\%s.pfx", folder, what);
            f = fopen(path, "wb");
            if (f) {
                fwrite(out.pbData, 1, out.cbData, f);
                fclose(f);
            }
            whole(what, &out);
        }
        free(out.pbData);
    }
    drop_keys(s);
    CertCloseStore(s, 0);
}

int main(int argc, char **argv) {
    static const char *const names[] = {
        "des", "aes", "aes128", "sha384", "sha512", "rc2", "rc4", "des2", "chain", "ec", "certonly", "keyonly", "plain", "plaincert",
        "nomac", "nomacplain", "empty", "emptyaes", "unides", "uniaes", "pbmac1",
    };
    int i;
    if (argc < 2) return 2;
    folder = argv[1];
    printf("pointers of %d bits\n", (int)sizeof(void *) * 8);
    for (i = 0; i < sizeof names / sizeof *names; i++) {
        CRYPT_DATA_BLOB b;
        if (!load(names[i])) continue;
        b.cbData = file_len;
        b.pbData = file;
        printf("== %s\n", names[i]);
        whole(names[i], &b);
    }
    printf("== broken\n");
    breakages();
    printf("== flags\n");
    flags_of("des");
    flags_of("ec");
    flags_of("plaincert");
    flags_of("nomacplain");
    printf("== exported\n");
    exported();
    round_b();
    printf("== end\n");
    return 0;
}
