/* CertControlStore on every kind of store, and what makes its event set
 * (#2220): the stores Chromium's trust store watches (collections of
 * system registry stores of five locations, each closed once added), a
 * store of the probe's own changed through another handle, the same
 * handle, another process and the registry itself, with certificates and
 * a CRL; CERT_STORE_CTRL_AUTO_RESYNC; what a collection shows of its
 * stores; CertDuplicateStore and CertCloseStore.
 *
 * It touches the current user's stores only: a store of its own
 * (`OTW2220`), a key of its own (HKCU\Software\OTW2220Probe) and two
 * files in the temporary folder, all removed at the end; the key sets
 * its certificates are made with are deleted at once. The other stores
 * are opened for reading.
 *
 * One line per call: `ctl WHAT code C flags F[ null]: ret R err E`, or a
 * sentence of counts and `set`/`unset`.
 *
 * cl /nologo /W3 /MT cert2220.c
 * cert2220.exe > cert2220.txt; cert2220.exe ldap > cert2220-ldap.txt */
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

#define YN(x) ((x) ? "yes" : "no")
#define STORE L"OTW2220"
#define STORE_KEY L"Software\\Microsoft\\SystemCertificates\\OTW2220"
#define PROBE_KEY L"Software\\OTW2220Probe"
#define BOTH (X509_ASN_ENCODING | PKCS_7_ASN_ENCODING)

static const char *state(HANDLE event, DWORD wait) {
    return WaitForSingleObject(event, wait) == WAIT_OBJECT_0 ? "set" : "unset";
}

static void control(const char *what, HCERTSTORE s, DWORD flags, DWORD code, HANDLE *event) {
    BOOL r;
    SetLastError(0);
    r = CertControlStore(s, flags, code, event);
    printf("ctl %s code %lu flags %lu%s: ret %d err %08lx\n", what, code, flags, event ? "" : " null", r, GetLastError());
}

static void brief(const char *what, HCERTSTORE s) {
    HANDLE e = CreateEventW(NULL, FALSE, FALSE, NULL);
    control(what, s, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    printf("ctl %s event after notify: %s\n", what, state(e, 0));
    control(what, s, 0, CERT_STORE_CTRL_RESYNC, &e);
    control(what, s, 0, CERT_STORE_CTRL_RESYNC, NULL);
    control(what, s, 0, CERT_STORE_CTRL_COMMIT, NULL);
    control(what, s, CERT_STORE_CTRL_COMMIT_FORCE_FLAG, CERT_STORE_CTRL_COMMIT, NULL);
    control(what, s, 0, CERT_STORE_CTRL_AUTO_RESYNC, NULL);
    control(what, s, 0, CERT_STORE_CTRL_CANCEL_NOTIFY, &e);
    control(what, s, 0, 7, NULL);
    control(what, s, 0, 0, NULL);
    CloseHandle(e);
}

static int count(HCERTSTORE s) {
    int n = 0;
    PCCERT_CONTEXT c = NULL;
    while ((c = CertEnumCertificatesInStore(s, c)) != NULL) n++;
    return n;
}

static int crls(HCERTSTORE s) {
    int n = 0;
    PCCRL_CONTEXT c = NULL;
    while ((c = CertEnumCRLsInStore(s, c)) != NULL) n++;
    return n;
}

static int keysets_left;

/* A self-signed certificate; the key set it was made with is deleted. */
static PCCERT_CONTEXT make_cert(const wchar_t *cn) {
    static BYTE name[256];
    static BYTE info[2048];
    DWORD nlen = sizeof name, n = sizeof info;
    CERT_NAME_BLOB subject;
    PCCERT_CONTEXT cert;

    if (!CertStrToNameW(X509_ASN_ENCODING, cn, CERT_X500_NAME_STR, NULL, name, &nlen, NULL)) return NULL;
    subject.cbData = nlen;
    subject.pbData = name;
    cert = CertCreateSelfSignCertificate(0, &subject, 0, NULL, NULL, NULL, NULL, NULL);
    if (!cert) return NULL;
    keysets_left++;
    if (CertGetCertificateContextProperty(cert, CERT_KEY_PROV_INFO_PROP_ID, info, &n)) {
        CRYPT_KEY_PROV_INFO *p = (CRYPT_KEY_PROV_INFO *)info;
        if (p->dwProvType == 0) {
            NCRYPT_PROV_HANDLE prov = 0;
            NCRYPT_KEY_HANDLE key = 0;
            if (NCryptOpenStorageProvider(&prov, p->pwszProvName, 0) == 0) {
                if (NCryptOpenKey(prov, &key, p->pwszContainerName, 0, 0) == 0 && NCryptDeleteKey(key, 0) == 0) keysets_left--;
                NCryptFreeObject(prov);
            }
        } else {
            HCRYPTPROV prov = 0;
            if (CryptAcquireContextW(&prov, p->pwszContainerName, p->pwszProvName, p->dwProvType, CRYPT_DELETEKEYSET)) keysets_left--;
        }
        CertSetCertificateContextProperty(cert, CERT_KEY_PROV_INFO_PROP_ID, 0, NULL);
    }
    return cert;
}

static BYTE crl_der[2048];
static DWORD crl_len;

/* An empty CRL signed with a key that is never kept. */
static BOOL make_crl(void) {
    static BYTE name[256];
    HCRYPTPROV prov = 0;
    HCRYPTKEY key = 0;
    CRL_INFO info;
    CRYPT_ALGORITHM_IDENTIFIER alg;
    DWORD nlen = sizeof name;
    SYSTEMTIME st;
    BOOL ok;

    if (!CryptAcquireContextW(&prov, NULL, MS_ENHANCED_PROV_W, PROV_RSA_FULL, CRYPT_VERIFYCONTEXT)) return FALSE;
    if (!CryptGenKey(prov, AT_SIGNATURE, 0, &key)) {
        CryptReleaseContext(prov, 0);
        return FALSE;
    }
    CertStrToNameW(X509_ASN_ENCODING, L"CN=otw2220crl", CERT_X500_NAME_STR, NULL, name, &nlen, NULL);
    memset(&info, 0, sizeof info);
    memset(&alg, 0, sizeof alg);
    memset(&st, 0, sizeof st);
    alg.pszObjId = (LPSTR)szOID_RSA_SHA1RSA;
    info.dwVersion = CRL_V1;
    info.SignatureAlgorithm = alg;
    info.Issuer.cbData = nlen;
    info.Issuer.pbData = name;
    st.wYear = 2026;
    st.wMonth = 1;
    st.wDay = 1;
    SystemTimeToFileTime(&st, &info.ThisUpdate);
    st.wYear = 2036;
    SystemTimeToFileTime(&st, &info.NextUpdate);
    crl_len = sizeof crl_der;
    ok = CryptSignAndEncodeCertificate(prov, AT_SIGNATURE, X509_ASN_ENCODING, X509_CERT_CRL_TO_BE_SIGNED, &info, &alg, NULL, crl_der, &crl_len);
    CryptDestroyKey(key);
    CryptReleaseContext(prov, 0);
    return ok;
}

static HCERTSTORE own_store(LPCSTR provider_w, DWORD flags) {
    return CertOpenStore(provider_w, 0, 0, CERT_SYSTEM_STORE_CURRENT_USER | flags, STORE);
}

static void opened(const char *what, HCERTSTORE s, DWORD error) {
    if (s) printf("ctl %s opened yes; count %d\n", what, count(s));
    else printf("ctl %s opened no err %08lx\n", what, error);
}

static wchar_t file_a[MAX_PATH], file_b[MAX_PATH];

/* ---- each kind of store ---- */
static void kinds(void) {
    PCCERT_CONTEXT cert = make_cert(L"CN=otw2220kinds");
    HCERTSTORE mem, s, reg, reg2, coll;
    CRYPT_DATA_BLOB serialized = {0, NULL}, pkcs7 = {0, NULL};
    HKEY key = NULL, key2 = NULL;
    HANDLE file, e;
    DWORD error;
    BOOL saved;

    printf("ctl kinds: made a certificate %s\n", YN(cert != NULL));
    mem = CertOpenStore(CERT_STORE_PROV_MEMORY, BOTH, 0, 0, NULL);
    CertAddCertificateContextToStore(mem, cert, CERT_STORE_ADD_ALWAYS, NULL);
    opened("memory", mem, 0);
    brief("memory", mem);
    CertSaveStore(mem, BOTH, CERT_STORE_SAVE_AS_STORE, CERT_STORE_SAVE_TO_MEMORY, &serialized, 0);
    serialized.pbData = (BYTE *)malloc(serialized.cbData);
    saved = CertSaveStore(mem, BOTH, CERT_STORE_SAVE_AS_STORE, CERT_STORE_SAVE_TO_MEMORY, &serialized, 0);
    CertSaveStore(mem, BOTH, CERT_STORE_SAVE_AS_PKCS7, CERT_STORE_SAVE_TO_MEMORY, &pkcs7, 0);
    pkcs7.pbData = (BYTE *)malloc(pkcs7.cbData);
    saved = saved && CertSaveStore(mem, BOTH, CERT_STORE_SAVE_AS_PKCS7, CERT_STORE_SAVE_TO_MEMORY, &pkcs7, 0);
    saved = saved && CertSaveStore(mem, BOTH, CERT_STORE_SAVE_AS_STORE, CERT_STORE_SAVE_TO_FILENAME_W, file_a, 0);
    printf("ctl kinds: saved as a serialized store, a PKCS #7 and a file %s\n", YN(saved));

    SetLastError(0);
    s = CertOpenStore(CERT_STORE_PROV_SYSTEM_REGISTRY_W, 0, 0, CERT_SYSTEM_STORE_CURRENT_USER | CERT_STORE_READONLY_FLAG, L"CA");
    error = GetLastError();
    printf("ctl system registry CA opened %s\n", YN(s != NULL));
    if (s) brief("system registry CA", s), CertCloseStore(s, 0);

    SetLastError(0);
    s = CertOpenStore(CERT_STORE_PROV_PHYSICAL_W, 0, 0, CERT_SYSTEM_STORE_CURRENT_USER | CERT_STORE_READONLY_FLAG, L"CA\\.Default");
    error = GetLastError();
    printf("ctl physical CA .Default opened %s\n", YN(s != NULL));
    if (s) brief("physical CA .Default", s), CertCloseStore(s, 0);
    SetLastError(0);
    s = CertOpenStore(CERT_STORE_PROV_PHYSICAL_W, 0, 0, CERT_SYSTEM_STORE_CURRENT_USER | CERT_STORE_READONLY_FLAG, L"CA\\.NoSuch");
    printf("ctl physical CA .NoSuch opened %s err %08lx\n", YN(s != NULL), GetLastError());
    if (s) CertCloseStore(s, 0);

    /* CERT_STORE_PROV_REG: a store kept in a key of the program's. */
    RegCreateKeyExW(HKEY_CURRENT_USER, PROBE_KEY L"\\Store", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &key, NULL);
    RegCreateKeyExW(HKEY_CURRENT_USER, PROBE_KEY L"\\Store", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &key2, NULL);
    SetLastError(0);
    reg = CertOpenStore(CERT_STORE_PROV_REG, 0, 0, 0, key);
    error = GetLastError();
    opened("registry key", reg, error);
    if (reg) {
        brief("registry key", reg);
        reg2 = CertOpenStore(CERT_STORE_PROV_REG, 0, 0, 0, key2);
        e = CreateEventW(NULL, FALSE, FALSE, NULL);
        control("registry key", reg, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
        printf("ctl registry key: added through another store of the key %s; event %s; count before resync %d\n",
               YN(CertAddCertificateContextToStore(reg2, cert, CERT_STORE_ADD_ALWAYS, NULL)), state(e, 3000), count(reg));
        control("registry key", reg, 0, CERT_STORE_CTRL_RESYNC, &e);
        printf("ctl registry key: count after resync %d\n", count(reg));
        {
            HKEY certs = NULL;
            DWORD subkeys = 0;
            LONG r = RegOpenKeyExW(key, L"Certificates", 0, KEY_READ, &certs);
            if (certs) RegQueryInfoKeyW(certs, NULL, NULL, NULL, &subkeys, NULL, NULL, NULL, NULL, NULL, NULL, NULL);
            printf("ctl registry key: its Certificates key %s, subkeys %lu\n", r == 0 ? "is there" : "is not there", subkeys);
            if (certs) RegCloseKey(certs);
        }
        CertCloseStore(reg2, 0);
        CertCloseStore(reg, 0);
        CloseHandle(e);
    }
    RegCloseKey(key);
    RegCloseKey(key2);

    /* CERT_STORE_PROV_FILE: an empty file, and a serialized store's. */
    file = CreateFileW(file_b, GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    SetLastError(0);
    s = CertOpenStore(CERT_STORE_PROV_FILE, BOTH, 0, 0, file);
    error = GetLastError();
    opened("empty file", s, error);
    if (s) brief("empty file", s), CertCloseStore(s, 0);
    CloseHandle(file);
    file = CreateFileW(file_a, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, NULL);
    SetLastError(0);
    s = CertOpenStore(CERT_STORE_PROV_FILE, BOTH, 0, 0, file);
    error = GetLastError();
    opened("file", s, error);
    if (s) brief("file", s), CertCloseStore(s, 0);
    CloseHandle(file);

    SetLastError(0);
    s = CertOpenStore(CERT_STORE_PROV_FILENAME_W, BOTH, 0, CERT_STORE_OPEN_EXISTING_FLAG | CERT_STORE_READONLY_FLAG, file_a);
    error = GetLastError();
    opened("file name", s, error);
    if (s) brief("file name", s), CertCloseStore(s, 0);
    SetLastError(0);
    s = CertOpenStore(CERT_STORE_PROV_FILENAME_W, BOTH, 0, CERT_STORE_OPEN_EXISTING_FLAG | CERT_FILE_STORE_COMMIT_ENABLE_FLAG, file_a);
    error = GetLastError();
    opened("file name, commit enabled", s, error);
    if (s) brief("file name, commit enabled", s), CertCloseStore(s, 0);

    SetLastError(0);
    s = CertOpenStore(CERT_STORE_PROV_SERIALIZED, BOTH, 0, 0, &serialized);
    error = GetLastError();
    opened("serialized", s, error);
    if (s) {
        brief("serialized", s);
        coll = CertOpenStore(CERT_STORE_PROV_COLLECTION, 0, 0, 0, NULL);
        CertAddStoreToCollection(coll, s, 0, 0);
        brief("collection of a serialized store", coll);
        CertCloseStore(coll, 0);
        CertCloseStore(s, 0);
    }
    SetLastError(0);
    s = CertOpenStore(CERT_STORE_PROV_PKCS7, BOTH, 0, 0, &pkcs7);
    error = GetLastError();
    opened("PKCS #7", s, error);
    if (s) brief("PKCS #7", s), CertCloseStore(s, 0);

    CertCloseStore(mem, 0);
    if (cert) CertFreeCertificateContext(cert);
}

/* ---- the stores Chromium's trust store gathers and watches ---- */
static void chromium(void) {
    static const struct {
        DWORD flag;
        const char *name;
    } locations[] = {
        {CERT_SYSTEM_STORE_CURRENT_USER, "current user"},
        {CERT_SYSTEM_STORE_LOCAL_MACHINE, "local machine"},
        {CERT_SYSTEM_STORE_CURRENT_USER_GROUP_POLICY, "user group policy"},
        {CERT_SYSTEM_STORE_LOCAL_MACHINE_GROUP_POLICY, "machine group policy"},
        {CERT_SYSTEM_STORE_LOCAL_MACHINE_ENTERPRISE, "enterprise"},
    };
    static const wchar_t *const names[] = {L"ROOT", L"CA", L"TrustedPeople", L"Disallowed"};
    int i, j;
    char what[96];

    for (i = 0; i < 4; i++) {
        HCERTSTORE coll = CertOpenStore(CERT_STORE_PROV_COLLECTION, 0, 0, 0, NULL);
        HANDLE e = CreateEventW(NULL, FALSE, FALSE, NULL);
        for (j = 0; j < 5; j++) {
            HCERTSTORE s;
            DWORD error;
            sprintf(what, "chromium %ls of %s", names[i], locations[j].name);
            SetLastError(0);
            s = CertOpenStore(CERT_STORE_PROV_SYSTEM_REGISTRY_W, 0, 0, locations[j].flag | CERT_STORE_OPEN_EXISTING_FLAG | CERT_STORE_READONLY_FLAG,
                              names[i]);
            error = GetLastError();
            if (!s) {
                printf("ctl %s opened no err %08lx\n", what, error);
                continue;
            }
            printf("ctl %s opened yes; added to the collection %s\n", what, YN(CertAddStoreToCollection(coll, s, 0, 0)));
            control(what, s, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
            control(what, s, 0, CERT_STORE_CTRL_CANCEL_NOTIFY, &e);
            printf("ctl %s closed %d\n", what, CertCloseStore(s, 0));
        }
        sprintf(what, "chromium %ls collection", names[i]);
        control(what, coll, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
        printf("ctl %s event after notify: %s\n", what, state(e, 0));
        control(what, coll, 0, CERT_STORE_CTRL_AUTO_RESYNC, NULL);
        control(what, coll, 0, CERT_STORE_CTRL_RESYNC, &e);
        control(what, coll, 0, CERT_STORE_CTRL_COMMIT, NULL);
        control(what, coll, 0, CERT_STORE_CTRL_CANCEL_NOTIFY, &e);
        CertCloseStore(coll, 0);
        CloseHandle(e);
    }
}

static HCERTSTORE a, b, coll;
static HANDLE ev, evc;

static void resync_both(void) {
    control("own", a, 0, CERT_STORE_CTRL_RESYNC, &ev);
    control("own collection", coll, 0, CERT_STORE_CTRL_RESYNC, &evc);
}

static void events_and_counts(const char *what) {
    const char *first = state(ev, 3000), *second = state(evc, 3000);
    printf("ctl own: %s: the store's event %s, the collection's %s; before resync: store %d, collection %d, the changer %d\n", what, first, second,
           count(a), count(coll), count(b));
    resync_both();
    printf("ctl own: %s: after resync: store %d, collection %d; events %s, %s\n", what, count(a), count(coll), state(ev, 0), state(evc, 0));
}

static void run(const wchar_t *arguments) {
    wchar_t self[MAX_PATH], line[MAX_PATH + 80];
    STARTUPINFOW si;
    PROCESS_INFORMATION pi;

    GetModuleFileNameW(NULL, self, MAX_PATH);
    swprintf(line, MAX_PATH + 80, L"\"%ls\" %ls", self, arguments);
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    fflush(stdout);
    if (!CreateProcessW(self, line, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        printf("ctl process: not started, %lu\n", GetLastError());
        return;
    }
    WaitForSingleObject(pi.hProcess, 30000);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
}

/* One step of the registry written by hand: the store's event, then the
 * store read again. */
static void registry_step(const char *what, LONG r) {
    const char *first = state(ev, 2500), *second = state(evc, 2500);
    printf("ctl registry %s: done %s; the store's event %s, the collection's %s; before resync: store %d\n", what, YN(r == 0), first, second, count(a));
    CertControlStore(a, 0, CERT_STORE_CTRL_RESYNC, &ev);
    CertControlStore(coll, 0, CERT_STORE_CTRL_RESYNC, &evc);
    printf("ctl registry %s: after resync: store %d, collection %d\n", what, count(a), count(coll));
}

/* ---- a store of the probe's own, and what changes it ---- */
static void own(void) {
    PCCERT_CONTEXT c1 = make_cert(L"CN=otw2220a"), c2 = make_cert(L"CN=otw2220b"), c3 = make_cert(L"CN=otw2220c"), found;
    HCERTSTORE sr, a2, coll2;
    HKEY key = NULL, certs = NULL, sub = NULL, other = NULL;
    wchar_t name[80], path[200];
    static BYTE blob[8192];
    DWORD n, blob_len = 0, one = 1;
    int before, after, i;
    LONG r;
    BOOL ok;

    a = own_store(CERT_STORE_PROV_SYSTEM_W, 0);
    b = own_store(CERT_STORE_PROV_SYSTEM_W, 0);
    printf("ctl own: made certificates %s; opened %s\n", YN(c1 && c2 && c3), YN(a && b));
    /* As Chromium: a system registry store put in a collection, closed. */
    SetLastError(0);
    sr = own_store(CERT_STORE_PROV_SYSTEM_REGISTRY_W, CERT_STORE_OPEN_EXISTING_FLAG | CERT_STORE_READONLY_FLAG);
    printf("ctl own: the system registry store opened %s err %08lx\n", YN(sr != NULL), GetLastError());
    coll = CertOpenStore(CERT_STORE_PROV_COLLECTION, 0, 0, 0, NULL);
    printf("ctl own: added to a collection %s; closed %d\n", YN(CertAddStoreToCollection(coll, sr, 0, 0)), CertCloseStore(sr, 0));
    ev = CreateEventW(NULL, FALSE, FALSE, NULL);
    evc = CreateEventW(NULL, FALSE, FALSE, NULL);
    control("own", a, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &ev);
    control("own collection", coll, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &evc);
    printf("ctl own: before a change: events %s, %s; store %d, collection %d\n", state(ev, 0), state(evc, 0), count(a), count(coll));

    ok = CertAddCertificateContextToStore(b, c1, CERT_STORE_ADD_ALWAYS, NULL);
    printf("ctl own: added through another handle %s\n", YN(ok));
    events_and_counts("added through another handle");

    ok = CertAddCertificateContextToStore(a, c2, CERT_STORE_ADD_ALWAYS, NULL);
    printf("ctl own: added through the watching handle %s\n", YN(ok));
    events_and_counts("added through the watching handle");

    found = CertFindCertificateInStore(b, X509_ASN_ENCODING, 0, CERT_FIND_EXISTING, c1, NULL);
    ok = found && CertDeleteCertificateFromStore(found);
    printf("ctl own: deleted through another handle %s\n", YN(ok));
    events_and_counts("deleted through another handle");

    /* The same certificate added again with a disposition that leaves it. */
    SetLastError(0);
    ok = CertAddCertificateContextToStore(b, c2, CERT_STORE_ADD_NEW, NULL);
    printf("ctl own: added again as new %s err %08lx\n", YN(ok), GetLastError());
    printf("ctl own: nothing changed: events %s, %s\n", state(ev, 1500), state(evc, 0));

    /* Another process. */
    run(L"adder");
    events_and_counts("added by another process");

    /* A CRL. */
    if (make_crl()) {
        PCCRL_CONTEXT crl = NULL;
        const char *first, *second;
        SetLastError(0);
        ok = CertAddEncodedCRLToStore(b, X509_ASN_ENCODING, crl_der, crl_len, CERT_STORE_ADD_ALWAYS, &crl);
        printf("ctl crl: added through another handle %s err %08lx\n", YN(ok), GetLastError());
        first = state(ev, 3000);
        second = state(evc, 3000);
        printf("ctl crl: the store's event %s, the collection's %s; CRLs before resync: store %d, collection %d\n", first, second, crls(a), crls(coll));
        resync_both();
        printf("ctl crl: CRLs after resync: store %d, collection %d\n", crls(a), crls(coll));
        ok = crl && CertDeleteCRLFromStore(crl);
        first = state(ev, 3000);
        second = state(evc, 3000);
        printf("ctl crl: deleted through another handle %s; the store's event %s, the collection's %s\n", YN(ok), first, second);
        resync_both();
        printf("ctl crl: CRLs after resync: store %d, collection %d\n", crls(a), crls(coll));
    } else {
        printf("ctl crl: none made, %08lx\n", GetLastError());
    }

    /* The registry written by hand. */
    RegOpenKeyExW(HKEY_CURRENT_USER, STORE_KEY, 0, KEY_ALL_ACCESS, &key);
    RegOpenKeyExW(key, L"Certificates", 0, KEY_ALL_ACCESS, &certs);
    n = 80;
    r = certs ? RegEnumKeyExW(certs, 0, name, &n, NULL, NULL, NULL, NULL) : 1;
    if (r == 0) {
        blob_len = sizeof blob;
        r = RegGetValueW(certs, name, L"Blob", RRF_RT_REG_BINARY, NULL, blob, &blob_len);
    }
    printf("ctl registry: the store's key %s, a certificate's Blob read %s, its name %u characters\n", key ? "is there" : "is not there", YN(r == 0),
           (unsigned)wcslen(name));
    if (r == 0) {
        registry_step("a certificate's key deleted", RegDeleteTreeW(certs, name));
        r = RegCreateKeyExW(certs, name, 0, NULL, 0, KEY_ALL_ACCESS, NULL, &sub, NULL);
        registry_step("a certificate's key made, empty", r);
        registry_step("its Blob set", RegSetValueExW(sub, L"Blob", 0, REG_BINARY, blob, blob_len));
        registry_step("its Blob set to the same", RegSetValueExW(sub, L"Blob", 0, REG_BINARY, blob, blob_len));
        if (sub) RegCloseKey(sub);
        sub = NULL;
        swprintf(path, 200, L"CRLs\\%ls", name);
        registry_step("a key made under CRLs", RegCreateKeyExW(key, path, 0, NULL, 0, KEY_ALL_ACCESS, NULL, &sub, NULL));
        if (sub) RegCloseKey(sub);
        registry_step("the key under CRLs deleted", RegDeleteKeyW(key, path));
        sub = NULL;
        swprintf(path, 200, L"CTLs\\%ls", name);
        registry_step("a key made under CTLs", RegCreateKeyExW(key, path, 0, NULL, 0, KEY_ALL_ACCESS, NULL, &sub, NULL));
        if (sub) RegCloseKey(sub);
        registry_step("the key under CTLs deleted", RegDeleteKeyW(key, path));
        registry_step("a value set on the store's key", RegSetValueExW(key, L"probe", 0, REG_DWORD, (const BYTE *)&one, 4));
        registry_step("the value deleted", RegDeleteValueW(key, L"probe"));
        sub = NULL;
        registry_step("a key of another name made in the store's key", RegCreateKeyExW(key, L"Other", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &sub, NULL));
        if (sub) RegCloseKey(sub);
        registry_step("that key deleted", RegDeleteKeyW(key, L"Other"));
        RegCreateKeyExW(HKEY_CURRENT_USER, PROBE_KEY, 0, NULL, 0, KEY_ALL_ACCESS, NULL, &other, NULL);
        registry_step("a value set in a key that is no store's", RegSetValueExW(other, L"probe", 0, REG_DWORD, (const BYTE *)&one, 4));
        if (other) RegCloseKey(other);
    }
    if (certs) RegCloseKey(certs);
    if (key) RegCloseKey(key);

    /* CERT_STORE_CTRL_AUTO_RESYNC: a handle that asked, and one that did not. */
    a2 = own_store(CERT_STORE_PROV_SYSTEM_W, 0);
    coll2 = CertOpenStore(CERT_STORE_PROV_COLLECTION, 0, 0, 0, NULL);
    sr = own_store(CERT_STORE_PROV_SYSTEM_REGISTRY_W, CERT_STORE_OPEN_EXISTING_FLAG | CERT_STORE_READONLY_FLAG);
    CertAddStoreToCollection(coll2, sr, 0, 0);
    CertCloseStore(sr, 0);
    control("auto", a2, 0, CERT_STORE_CTRL_AUTO_RESYNC, NULL);
    control("auto collection", coll2, 0, CERT_STORE_CTRL_AUTO_RESYNC, NULL);
    before = count(a2);
    ok = CertAddCertificateContextToStore(b, c3, CERT_STORE_ADD_ALWAYS, NULL);
    after = before;
    for (i = 0; i < 30 && after == before; i++) {
        Sleep(100);
        after = count(a2);
    }
    printf("ctl auto: added through another handle %s; the handle that asked counts %d more\n", YN(ok), after - before);
    before = count(coll2);
    for (i = 0; i < 30 && count(coll2) == count(a2) - 1; i++) Sleep(100);
    printf("ctl auto: the collection that asked counts %s the store\n", count(coll2) == count(a2) ? "as" : "less than");
    printf("ctl auto: the handle that did not ask counts %d less; its event %s\n", count(a2) - count(a), state(ev, 3000));
    state(evc, 3000);
    resync_both();
    CertCloseStore(a2, 0);
    CertCloseStore(coll2, 0);

    /* The collection closed, then the store deleted while a handle is open. */
    printf("ctl own: the collection closed %d; its event %s\n", CertCloseStore(coll, 0), state(evc, 500));
    CertCloseStore(b, 0);
    SetLastError(0);
    sr = CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, CERT_SYSTEM_STORE_CURRENT_USER | CERT_STORE_DELETE_FLAG, STORE);
    printf("ctl own: deleted while open: ret %s err %08lx; the store's event %s; count %d\n", sr ? "a store" : "none", GetLastError(), state(ev, 3000),
           count(a));
    control("own", a, 0, CERT_STORE_CTRL_RESYNC, &ev);
    printf("ctl own: deleted while open: count after resync %d\n", count(a));
    printf("ctl own: the store closed %d; its event %s\n", CertCloseStore(a, 0), state(ev, 500));
    if (c1) CertFreeCertificateContext(c1);
    if (c2) CertFreeCertificateContext(c2);
    if (c3) CertFreeCertificateContext(c3);
}

/* ---- what a collection shows of its stores; duplicates ---- */
static void collections(void) {
    PCCERT_CONTEXT cert = make_cert(L"CN=otw2220coll"), second = make_cert(L"CN=otw2220coll2"), c;
    HCERTSTORE m, c1, m2, c2, m3, c3, m4, d;
    BOOL ok;
    int r;

    m = CertOpenStore(CERT_STORE_PROV_MEMORY, BOTH, 0, 0, NULL);
    CertAddCertificateContextToStore(m, cert, CERT_STORE_ADD_ALWAYS, NULL);
    c1 = CertOpenStore(CERT_STORE_PROV_COLLECTION, 0, 0, 0, NULL);
    CertAddStoreToCollection(c1, m, 0, 0);
    r = CertCloseStore(m, 0);
    printf("ctl collection: a memory store added and closed %d; the collection counts %d\n", r, count(c1));
    CertCloseStore(c1, 0);

    m2 = CertOpenStore(CERT_STORE_PROV_MEMORY, BOTH, 0, 0, NULL);
    c2 = CertOpenStore(CERT_STORE_PROV_COLLECTION, 0, 0, 0, NULL);
    CertAddStoreToCollection(c2, m2, 0, 0);
    CertAddCertificateContextToStore(m2, cert, CERT_STORE_ADD_ALWAYS, NULL);
    printf("ctl collection: a certificate added to its store later: the collection counts %d\n", count(c2));
    SetLastError(0);
    ok = CertAddCertificateContextToStore(c2, second, CERT_STORE_ADD_ALWAYS, NULL);
    printf("ctl collection: added to the collection, its store not for adding: ret %d err %08lx; store %d, collection %d\n", ok, GetLastError(),
           count(m2), count(c2));
    c = CertEnumCertificatesInStore(m2, NULL);
    ok = c && CertDeleteCertificateFromStore(c);
    printf("ctl collection: deleted from its store %s: the collection counts %d\n", YN(ok), count(c2));
    CertAddCertificateContextToStore(m2, cert, CERT_STORE_ADD_ALWAYS, NULL);
    CertRemoveStoreFromCollection(c2, m2);
    printf("ctl collection: its store removed from it: the collection counts %d, the store %d\n", count(c2), count(m2));
    CertCloseStore(c2, 0);
    CertCloseStore(m2, 0);

    m3 = CertOpenStore(CERT_STORE_PROV_MEMORY, BOTH, 0, 0, NULL);
    c3 = CertOpenStore(CERT_STORE_PROV_COLLECTION, 0, 0, 0, NULL);
    CertAddStoreToCollection(c3, m3, CERT_PHYSICAL_STORE_ADD_ENABLE_FLAG, 0);
    SetLastError(0);
    ok = CertAddCertificateContextToStore(c3, cert, CERT_STORE_ADD_ALWAYS, NULL);
    printf("ctl collection: added to the collection, its store for adding: ret %d err %08lx; store %d, collection %d\n", ok, GetLastError(), count(m3),
           count(c3));
    c = CertEnumCertificatesInStore(c3, NULL);
    ok = c && CertDeleteCertificateFromStore(c);
    printf("ctl collection: deleted through the collection %s: store %d, collection %d\n", YN(ok), count(m3), count(c3));
    CertCloseStore(c3, 0);
    CertCloseStore(m3, 0);

    m4 = CertOpenStore(CERT_STORE_PROV_MEMORY, BOTH, 0, 0, NULL);
    CertAddCertificateContextToStore(m4, cert, CERT_STORE_ADD_ALWAYS, NULL);
    d = CertDuplicateStore(m4);
    r = CertCloseStore(m4, 0);
    printf("ctl duplicate: %s; the store closed once %d; the duplicate counts %d\n", d == m4 ? "the same handle" : "another handle", r, count(d));
    SetLastError(0);
    r = CertCloseStore(d, CERT_CLOSE_STORE_CHECK_FLAG);
    printf("ctl duplicate: closed again, checked: ret %d err %08lx\n", r, GetLastError());
    if (cert) CertFreeCertificateContext(cert);
    if (second) CertFreeCertificateContext(second);
}

static HCERTSTORE user_store(LPCSTR provider_w, const wchar_t *name) {
    return CertOpenStore(provider_w, 0, 0, CERT_SYSTEM_STORE_CURRENT_USER | CERT_STORE_READONLY_FLAG, name);
}

static HCERTSTORE collection_of(HCERTSTORE first, HCERTSTORE second) {
    HCERTSTORE c = CertOpenStore(CERT_STORE_PROV_COLLECTION, 0, 0, 0, NULL);
    if (first) CertAddStoreToCollection(c, first, 0, 0);
    if (second) CertAddStoreToCollection(c, second, 0, 0);
    return c;
}

/* ---- round b: when taking an event leaves CRYPT_E_NOT_FOUND, and what a
 * closing sets ---- */
static void round_b(void) {
    PCCERT_CONTEXT c1 = make_cert(L"CN=otw2220d"), c2 = make_cert(L"CN=otw2220e"), c3 = make_cert(L"CN=otw2220f");
    HANDLE e = CreateEventW(NULL, FALSE, FALSE, NULL), e2 = CreateEventW(NULL, FALSE, FALSE, NULL);
    HCERTSTORE leaf, sysw, fresh, c, s;
    int before, after, i;

    leaf = user_store(CERT_STORE_PROV_SYSTEM_REGISTRY_W, L"CA");
    control("b registry CA", leaf, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    control("b registry CA", leaf, 0, CERT_STORE_CTRL_CANCEL_NOTIFY, &e);
    control("b registry CA after a cancel", leaf, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    control("b registry CA", leaf, 0, CERT_STORE_CTRL_CANCEL_NOTIFY, &e);
    control("b registry CA auto after a cancel", leaf, 0, CERT_STORE_CTRL_AUTO_RESYNC, NULL);
    sysw = user_store(CERT_STORE_PROV_SYSTEM_W, L"CA");
    control("b system CA", sysw, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    control("b system CA", sysw, 0, CERT_STORE_CTRL_CANCEL_NOTIFY, &e);
    control("b system CA after a cancel", sysw, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    control("b system CA", sysw, 0, CERT_STORE_CTRL_CANCEL_NOTIFY, &e);

    fresh = user_store(CERT_STORE_PROV_SYSTEM_REGISTRY_W, L"TrustedPeople");
    c = collection_of(fresh, NULL);
    control("b collection of a new registry store", c, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    control("b collection of a new registry store, again", c, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    control("b collection of a new registry store", c, 0, CERT_STORE_CTRL_CANCEL_NOTIFY, &e);
    CertCloseStore(c, 0);
    CertCloseStore(fresh, 0);
    fresh = user_store(CERT_STORE_PROV_SYSTEM_REGISTRY_W, L"Disallowed");
    c = collection_of(fresh, leaf);
    control("b collection of a new store then a watched one", c, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    control("b collection of a new store then a watched one", c, 0, CERT_STORE_CTRL_CANCEL_NOTIFY, &e);
    CertCloseStore(c, 0);
    CertCloseStore(fresh, 0);
    fresh = user_store(CERT_STORE_PROV_SYSTEM_REGISTRY_W, L"ROOT");
    c = collection_of(leaf, fresh);
    control("b collection of a watched store then a new one", c, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    control("b collection of a watched store then a new one", c, 0, CERT_STORE_CTRL_CANCEL_NOTIFY, &e);
    CertCloseStore(c, 0);
    CertCloseStore(fresh, 0);
    fresh = user_store(CERT_STORE_PROV_SYSTEM_W, L"TrustedPublisher");
    c = collection_of(fresh, NULL);
    control("b collection of a new system store", c, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    control("b collection of a new system store", c, 0, CERT_STORE_CTRL_CANCEL_NOTIFY, &e);
    CertCloseStore(c, 0);
    CertCloseStore(fresh, 0);
    fresh = user_store(CERT_STORE_PROV_SYSTEM_W, L"AuthRoot");
    control("b new system store auto", fresh, 0, CERT_STORE_CTRL_AUTO_RESYNC, NULL);
    control("b system store after auto", fresh, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    control("b system store after auto", fresh, 0, CERT_STORE_CTRL_CANCEL_NOTIFY, &e);
    CertCloseStore(fresh, 0);
    CertCloseStore(leaf, 0);
    CertCloseStore(sysw, 0);

    /* The probe's own store: a cancelled request, then a change. */
    a = own_store(CERT_STORE_PROV_SYSTEM_W, 0);
    b = own_store(CERT_STORE_PROV_SYSTEM_W, 0);
    control("b own", a, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    control("b own", a, 0, CERT_STORE_CTRL_CANCEL_NOTIFY, &e);
    CertAddCertificateContextToStore(b, c1, CERT_STORE_ADD_ALWAYS, NULL);
    printf("ctl b own: changed after a cancel: event %s\n", state(e, 1500));
    control("b own after a cancel and a change", a, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    control("b own a second event", a, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e2);
    CertAddCertificateContextToStore(b, c2, CERT_STORE_ADD_ALWAYS, NULL);
    printf("ctl b own: changed with two events: %s, %s\n", state(e, 3000), state(e2, 3000));
    control("b own null after a change", a, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, NULL);
    control("b own resync null after a change", a, 0, CERT_STORE_CTRL_RESYNC, NULL);
    control("b own after those", a, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    control("b own", a, 0, CERT_STORE_CTRL_CANCEL_NOTIFY, &e);

    /* AUTO_RESYNC, then an event beside it; after the store read anew. */
    s = own_store(CERT_STORE_PROV_SYSTEM_W, 0);
    control("b auto", s, 0, CERT_STORE_CTRL_AUTO_RESYNC, NULL);
    control("b auto then an event", s, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    before = count(s);
    CertAddCertificateContextToStore(b, c3, CERT_STORE_ADD_ALWAYS, NULL);
    printf("ctl b auto: changed: event %s\n", state(e, 3000));
    after = before;
    for (i = 0; i < 30 && after == before; i++) {
        Sleep(100);
        after = count(s);
    }
    printf("ctl b auto: counts %d more\n", after - before);
    control("b auto after it read anew", s, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    control("b auto again", s, 0, CERT_STORE_CTRL_AUTO_RESYNC, NULL);
    control("b auto", s, 0, CERT_STORE_CTRL_CANCEL_NOTIFY, &e);
    CertCloseStore(s, 0);

    /* What a closing sets. */
    s = own_store(CERT_STORE_PROV_SYSTEM_W, 0);
    CertControlStore(s, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    printf("ctl b closing: a system store, an event taken: closed %d; event %s\n", CertCloseStore(s, 0), state(e, 1000));
    s = own_store(CERT_STORE_PROV_SYSTEM_W, 0);
    CertControlStore(s, 0, CERT_STORE_CTRL_RESYNC, &e);
    printf("ctl b closing: a system store, an event taken by a resync: closed %d; event %s\n", CertCloseStore(s, 0), state(e, 1000));
    s = own_store(CERT_STORE_PROV_SYSTEM_REGISTRY_W, CERT_STORE_OPEN_EXISTING_FLAG | CERT_STORE_READONLY_FLAG);
    CertControlStore(s, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    printf("ctl b closing: a system registry store, an event taken: closed %d; event %s\n", CertCloseStore(s, 0), state(e, 1000));
    s = own_store(CERT_STORE_PROV_SYSTEM_REGISTRY_W, CERT_STORE_OPEN_EXISTING_FLAG | CERT_STORE_READONLY_FLAG);
    c = collection_of(s, NULL);
    CertControlStore(c, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    printf("ctl b closing: a collection of an open registry store: closed %d; event %s\n", CertCloseStore(c, 0), state(e, 1000));
    printf("ctl b closing: then its store: closed %d; event %s\n", CertCloseStore(s, 0), state(e, 1000));
    s = own_store(CERT_STORE_PROV_SYSTEM_W, 0);
    c = collection_of(s, NULL);
    CertControlStore(c, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    printf("ctl b closing: a system store in a collection, the store first: closed %d; event %s\n", CertCloseStore(s, 0), state(e, 1000));
    printf("ctl b closing: then the collection: closed %d; event %s\n", CertCloseStore(c, 0), state(e, 1000));
    s = own_store(CERT_STORE_PROV_SYSTEM_W, 0);
    CertControlStore(s, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    CertControlStore(s, 0, CERT_STORE_CTRL_CANCEL_NOTIFY, &e);
    printf("ctl b closing: a system store, its event cancelled: closed %d; event %s\n", CertCloseStore(s, 0), state(e, 1000));
    s = CertDuplicateStore(a);
    CertControlStore(a, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    printf("ctl b closing: a duplicate of a watched store: closed %d; event %s\n", CertCloseStore(s, 0), state(e, 1000));
    printf("ctl b closing: then the store: closed %d; event %s\n", CertCloseStore(a, 0), state(e, 1000));
    CertCloseStore(b, 0);
    if (c1) CertFreeCertificateContext(c1);
    if (c2) CertFreeCertificateContext(c2);
    if (c3) CertFreeCertificateContext(c3);
}

static void cleanup(void) {
    HKEY left = NULL;
    CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, CERT_SYSTEM_STORE_CURRENT_USER | CERT_STORE_DELETE_FLAG, STORE);
    RegDeleteTreeW(HKEY_CURRENT_USER, STORE_KEY);
    RegDeleteKeyW(HKEY_CURRENT_USER, STORE_KEY);
    RegDeleteTreeW(HKEY_CURRENT_USER, PROBE_KEY);
    RegDeleteKeyW(HKEY_CURRENT_USER, PROBE_KEY);
    DeleteFileW(file_a);
    DeleteFileW(file_b);
    if (RegOpenKeyExW(HKEY_CURRENT_USER, STORE_KEY, 0, KEY_READ, &left) == 0) RegCloseKey(left);
    else left = NULL;
    printf("ctl cleanup: the store's key %s; key sets left %d\n", left ? "is still there" : "is gone", keysets_left);
}

int main(int argc, char **argv) {
    wchar_t temp[MAX_PATH];

    GetTempPathW(MAX_PATH, temp);
    swprintf(file_a, MAX_PATH, L"%lsotw2220-a.sst", temp);
    swprintf(file_b, MAX_PATH, L"%lsotw2220-b.sst", temp);
    if (argc > 1 && !strcmp(argv[1], "adder")) {
        PCCERT_CONTEXT cert = make_cert(L"CN=otw2220child");
        HCERTSTORE s = own_store(CERT_STORE_PROV_SYSTEM_W, 0);
        BOOL ok = s && cert && CertAddCertificateContextToStore(s, cert, CERT_STORE_ADD_ALWAYS, NULL);
        printf("ctl process: added there %s; key sets left there %d\n", YN(ok), keysets_left);
        if (s) CertCloseStore(s, 0);
        fflush(stdout);
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "ldap")) {
        HCERTSTORE s;
        DWORD error;
        SetLastError(0);
        s = CertOpenStore(CERT_STORE_PROV_LDAP_W, BOTH, 0, CERT_STORE_READONLY_FLAG, L"ldap://localhost/CN=otw2220?cACertificate");
        error = GetLastError();
        opened("LDAP", s, error);
        if (s) brief("LDAP", s), CertCloseStore(s, 0);
        printf("done\n");
        return 0;
    }
    printf("pointer size: %u\n", (unsigned)sizeof(void *));
    cleanup();
    if (argc > 1 && !strcmp(argv[1], "b")) {
        round_b();
        cleanup();
        printf("done\n");
        return 0;
    }
    kinds();
    fflush(stdout);
    chromium();
    fflush(stdout);
    own();
    fflush(stdout);
    collections();
    fflush(stdout);
    cleanup();
    printf("done\n");
    return 0;
}
