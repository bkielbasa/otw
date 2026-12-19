/* The Credential Manager and DPAPI as programs see them (#1053).
 *
 *     cl /nologo /W3 cred1053.c advapi32.lib crypt32.lib netapi32.lib
 *     cred1053.exe > cred1053.txt          (x64 and x86 builds)
 *
 * Printed, every value a throwaway one made here:
 *
 * - the CREDENTIALW/A and CREDENTIAL_ATTRIBUTEW layouts (sizes, offsets);
 * - CredGetSessionTypes for each type;
 * - CredWriteW/A, CredReadW/A, CredEnumerateW/A, CredDeleteW/A: a full
 *   entry read back (each field, which pointers are NULL), the same
 *   target in other case, another type, a second write over the first,
 *   CRED_PRESERVE_CREDENTIAL_BLOB, the error for each bad input (NULL
 *   pointers, empty and long names, bad types, persistences and flags,
 *   too long blobs, comments, attributes, user names), what
 *   CredEnumerate's filter matches and in which order it lists;
 *   a DOMAIN_PASSWORD entry and what reading it gives;
 * - CryptProtectData/CryptUnprotectData: round trips with and without a
 *   description and entropy, the blob's size and first bytes, wrong or
 *   missing entropy, a tampered, truncated or empty blob, bad flags,
 *   NULL arguments, CRYPTPROTECT_LOCAL_MACHINE;
 * - CryptProtectMemory/CryptUnprotectMemory: each flag, sizes that are
 *   not a multiple of the block, whether the bytes change;
 * - "child": a second process of the same user reading what the first
 *   left (session and machine entries, a DPAPI blob, a CROSS_PROCESS
 *   and a SAME_PROCESS memory block);
 * - "other": a process of another local user (CreateProcessWithLogonW)
 *   trying the first user's blobs and entries;
 * - "names": only where a dotted domain target name gets too long.
 */
#define _WIN32_WINNT 0x0A00
#define UNICODE
#include <windows.h>
#include <wincred.h>
#include <wincrypt.h>
#include <dpapi.h>
#include <lm.h>
#include <sddl.h>
#include <stdio.h>
#include <stddef.h>

static FILE *OUTF;
#define out(...) (fprintf(OUTF, __VA_ARGS__), fflush(OUTF))
/* A call that may fault on a NULL: its fault printed, the answer -1. */
/* A call's answer and its last error, read at once after it. */
#define CALL(label, expr) do { SetLastError(0xdead); BOOL ok_ = (expr); DWORD e_ = GetLastError(); out("%s %d err %lu\n", label, ok_, ok_ ? 0 : e_); } while (0)
#define TRY(ok, expr) __try { ok = (expr); } __except (EXCEPTION_EXECUTE_HANDLER) { out("crashed 0x%lx: %s\n", GetExceptionCode(), #expr); ok = -1; }

static const wchar_t *DIR = L"C:\\cred1053";

static void hex(const char *label, const BYTE *bytes, DWORD n)
{
    out("%s %lu:", label, n);
    for (DWORD i = 0; i < n; i++) out("%02x", bytes[i]);
    out("\n");
}

static void put_ptr(const char *name, const void *p) { out("  %s %s\n", name, p ? "set" : "NULL"); }

static void show_w(const char *label, PCREDENTIALW c)
{
    out("%s:\n", label);
    out("  Flags 0x%lx Type %lu Persist %lu\n", c->Flags, c->Type, c->Persist);
    out("  TargetName '%ls'\n", c->TargetName ? c->TargetName : L"(null)");
    put_ptr("Comment", c->Comment);
    if (c->Comment) out("  Comment '%ls'\n", c->Comment);
    put_ptr("TargetAlias", c->TargetAlias);
    if (c->TargetAlias) out("  TargetAlias '%ls'\n", c->TargetAlias);
    put_ptr("UserName", c->UserName);
    if (c->UserName) out("  UserName '%ls'\n", c->UserName);
    put_ptr("CredentialBlob", c->CredentialBlob);
    hex("  CredentialBlob", c->CredentialBlob, c->CredentialBlob ? c->CredentialBlobSize : 0);
    out("  CredentialBlobSize %lu\n", c->CredentialBlobSize);
    FILETIME now;
    GetSystemTimeAsFileTime(&now);
    ULONGLONG w = ((ULONGLONG)c->LastWritten.dwHighDateTime << 32) | c->LastWritten.dwLowDateTime;
    ULONGLONG n = ((ULONGLONG)now.dwHighDateTime << 32) | now.dwLowDateTime;
    out("  LastWritten %s, %lld s before now\n", w ? "set" : "0", w ? (long long)((n - w) / 10000000) : 0LL);
    out("  AttributeCount %lu\n", c->AttributeCount);
    put_ptr("Attributes", c->Attributes);
    for (DWORD i = 0; i < c->AttributeCount; i++) {
        out("  Attribute %lu keyword '%ls' flags 0x%lx", i, c->Attributes[i].Keyword, c->Attributes[i].Flags);
        hex(" value", c->Attributes[i].Value, c->Attributes[i].ValueSize);
    }
    /* Where the strings sit: one block after the structure? */
    out("  block: target at +%lld\n", c->TargetName ? (long long)((BYTE *)c->TargetName - (BYTE *)c) : -1LL);
}

static void show_a(const char *label, PCREDENTIALA c)
{
    out("%s:\n", label);
    out("  Flags 0x%lx Type %lu Persist %lu\n", c->Flags, c->Type, c->Persist);
    out("  TargetName '%s'\n", c->TargetName ? c->TargetName : "(null)");
    if (c->Comment) out("  Comment '%s'\n", c->Comment);
    put_ptr("UserName", c->UserName);
    if (c->UserName) {
        out("  UserName '%s'", c->UserName);
        hex(" bytes", (BYTE *)c->UserName, (DWORD)strlen(c->UserName));
    }
    hex("  CredentialBlob", c->CredentialBlob, c->CredentialBlob ? c->CredentialBlobSize : 0);
    out("  AttributeCount %lu\n", c->AttributeCount);
    for (DWORD i = 0; i < c->AttributeCount; i++) out("  Attribute %lu keyword '%s'\n", i, c->Attributes[i].Keyword);
}

static wchar_t *repeat(wchar_t c, int n)
{
    wchar_t *s = (wchar_t *)calloc(n + 1, sizeof(wchar_t));
    for (int i = 0; i < n; i++) s[i] = c;
    return s;
}

static void base(CREDENTIALW *c, LPWSTR target)
{
    ZeroMemory(c, sizeof *c);
    c->Type = CRED_TYPE_GENERIC;
    c->TargetName = target;
    c->Persist = CRED_PERSIST_LOCAL_MACHINE;
    c->UserName = (LPWSTR)L"cred1053user";
    c->CredentialBlob = (BYTE *)"pw";
    c->CredentialBlobSize = 2;
}

static void write_case(const char *label, CREDENTIALW *c, DWORD flags)
{
    SetLastError(0xdead);
    BOOL ok = FALSE;
    __try {
        ok = CredWriteW(c, flags);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        out("write %s: crashed 0x%lx\n", label, GetExceptionCode());
        return;
    }
    out("write %s: %d err %lu\n", label, ok, ok ? 0 : GetLastError());
    if (ok && c && c->TargetName) CredDeleteW(c->TargetName, c->Type, 0);
}

static void read_case(const char *label, LPCWSTR target, DWORD type, DWORD flags)
{
    PCREDENTIALW c = NULL;
    SetLastError(0xdead);
    BOOL ok = CredReadW(target, type, flags, &c);
    out("read %s: %d err %lu\n", label, ok, ok ? 0 : GetLastError());
    if (ok) {
        out("  TargetName '%ls' Persist %lu\n", c->TargetName, c->Persist);
        CredFree(c);
    }
}

static void layouts(void)
{
    out("arch %d-bit\n", (int)(sizeof(void *) * 8));
    out("sizeof CREDENTIALW %u CREDENTIALA %u CREDENTIAL_ATTRIBUTEW %u\n", (unsigned)sizeof(CREDENTIALW), (unsigned)sizeof(CREDENTIALA),
        (unsigned)sizeof(CREDENTIAL_ATTRIBUTEW));
    out("offsets Flags %u Type %u TargetName %u Comment %u LastWritten %u CredentialBlobSize %u CredentialBlob %u Persist %u AttributeCount %u "
        "Attributes %u TargetAlias %u UserName %u\n",
        (unsigned)offsetof(CREDENTIALW, Flags), (unsigned)offsetof(CREDENTIALW, Type), (unsigned)offsetof(CREDENTIALW, TargetName),
        (unsigned)offsetof(CREDENTIALW, Comment), (unsigned)offsetof(CREDENTIALW, LastWritten), (unsigned)offsetof(CREDENTIALW, CredentialBlobSize),
        (unsigned)offsetof(CREDENTIALW, CredentialBlob), (unsigned)offsetof(CREDENTIALW, Persist), (unsigned)offsetof(CREDENTIALW, AttributeCount),
        (unsigned)offsetof(CREDENTIALW, Attributes), (unsigned)offsetof(CREDENTIALW, TargetAlias), (unsigned)offsetof(CREDENTIALW, UserName));
    out("attribute offsets Keyword %u Flags %u ValueSize %u Value %u\n", (unsigned)offsetof(CREDENTIAL_ATTRIBUTEW, Keyword),
        (unsigned)offsetof(CREDENTIAL_ATTRIBUTEW, Flags), (unsigned)offsetof(CREDENTIAL_ATTRIBUTEW, ValueSize), (unsigned)offsetof(CREDENTIAL_ATTRIBUTEW, Value));
    out("sizeof DATA_BLOB %u CRYPTPROTECTMEMORY_BLOCK_SIZE %u CRED_MAX_CREDENTIAL_BLOB_SIZE %u CRED_MAX_ATTRIBUTES %u CRED_MAX_STRING_LENGTH %u "
        "CRED_MAX_USERNAME_LENGTH %u CRED_MAX_GENERIC_TARGET_NAME_LENGTH %u CRED_MAX_DOMAIN_TARGET_NAME_LENGTH %u CRED_MAX_VALUE_SIZE %u\n",
        (unsigned)sizeof(DATA_BLOB), CRYPTPROTECTMEMORY_BLOCK_SIZE, CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_MAX_ATTRIBUTES, CRED_MAX_STRING_LENGTH,
        CRED_MAX_USERNAME_LENGTH, CRED_MAX_GENERIC_TARGET_NAME_LENGTH, CRED_MAX_DOMAIN_TARGET_NAME_LENGTH, CRED_MAX_VALUE_SIZE);
}

static void session_types(void)
{
    DWORD types[CRED_TYPE_MAXIMUM_EX + 2];
    memset(types, 0xEE, sizeof types);
    BOOL ok = CredGetSessionTypes(CRED_TYPE_MAXIMUM, types);
    out("CredGetSessionTypes(%d) %d err %lu:", CRED_TYPE_MAXIMUM, ok, ok ? 0 : GetLastError());
    for (int i = 0; i < CRED_TYPE_MAXIMUM + 1; i++) out(" %ld", (long)types[i]);
    out("\n");
    memset(types, 0xEE, sizeof types);
    ok = CredGetSessionTypes(3, types);
    out("CredGetSessionTypes(3) %d err %lu: %ld %ld %ld %ld\n", ok, ok ? 0 : GetLastError(), (long)types[0], (long)types[1], (long)types[2], (long)types[3]);
    memset(types, 0xEE, sizeof types);
    ok = CredGetSessionTypes(CRED_TYPE_MAXIMUM + 5, types);
    out("CredGetSessionTypes(max+5) %d err %lu last %ld\n", ok, ok ? 0 : GetLastError(), (long)types[CRED_TYPE_MAXIMUM]);
    SetLastError(0xdead);
    ok = CredGetSessionTypes(0, types);
    out("CredGetSessionTypes(0) %d err %lu\n", ok, ok ? 0 : GetLastError());
    SetLastError(0xdead);
    TRY(ok, CredGetSessionTypes(CRED_TYPE_MAXIMUM, NULL))
    out("CredGetSessionTypes(NULL) %d err %lu\n", ok, ok ? 0 : GetLastError());
}

static void credentials(void)
{
    out("== credentials\n");
    CREDENTIAL_ATTRIBUTEW attrs[2] = {
        {(LPWSTR)L"cred1053:first", 0, 3, (BYTE *)"abc"},
        {(LPWSTR)L"cred1053:second", 0, 0, NULL},
    };
    CREDENTIALW c;
    base(&c, (LPWSTR)L"cred1053/Full");
    c.Comment = (LPWSTR)L"a comment";
    c.TargetAlias = (LPWSTR)L"cred1053alias";
    c.AttributeCount = 2;
    c.Attributes = attrs;
    c.CredentialBlob = (BYTE *)"s\0e\0c\0r\0e\0t\0";
    c.CredentialBlobSize = 12;
    SetLastError(0xdead);
    CALL("write full", CredWriteW(&c, 0));
    PCREDENTIALW r = NULL;
    if (CredReadW(L"cred1053/Full", CRED_TYPE_GENERIC, 0, &r)) {
        show_w("full", r);
        CredFree(r);
    }
    read_case("upper case", L"CRED1053/FULL", CRED_TYPE_GENERIC, 0);
    read_case("alias", L"cred1053alias", CRED_TYPE_GENERIC, 0);
    read_case("other type", L"cred1053/Full", CRED_TYPE_DOMAIN_PASSWORD, 0);
    read_case("flags 1", L"cred1053/Full", CRED_TYPE_GENERIC, 1);
    read_case("flags 0x80", L"cred1053/Full", CRED_TYPE_GENERIC, 0x80);
    read_case("missing", L"cred1053/None", CRED_TYPE_GENERIC, 0);
    read_case("type 0", L"cred1053/Full", 0, 0);
    read_case("type 99", L"cred1053/Full", 99, 0);
    read_case("empty name", L"", CRED_TYPE_GENERIC, 0);
    {
        SetLastError(0xdead);
        BOOL ok = FALSE; TRY(ok, CredReadW(NULL, CRED_TYPE_GENERIC, 0, &r))
        out("read NULL name: %d err %lu\n", ok, ok ? 0 : GetLastError());
        SetLastError(0xdead);
        TRY(ok, CredReadW(L"cred1053/Full", CRED_TYPE_GENERIC, 0, NULL))
        out("read NULL out: %d err %lu\n", ok, ok ? 0 : GetLastError());
    }
    /* Ansi read of the wide entry. */
    PCREDENTIALA ra = NULL;
    if (CredReadA("cred1053/Full", CRED_TYPE_GENERIC, 0, &ra)) {
        show_a("full as A", ra);
        CredFree(ra);
    } else out("read A full err %lu\n", GetLastError());

    /* A second write, other case, fewer fields. */
    Sleep(1100);
    CREDENTIALW d;
    base(&d, (LPWSTR)L"CRED1053/full");
    d.Persist = CRED_PERSIST_ENTERPRISE;
    CALL("write over, other case", CredWriteW(&d, 0));
    if (CredReadW(L"cred1053/Full", CRED_TYPE_GENERIC, 0, &r)) {
        show_w("after second write", r);
        CredFree(r);
    }
    /* CRED_PRESERVE_CREDENTIAL_BLOB. */
    base(&d, (LPWSTR)L"cred1053/Full");
    d.CredentialBlob = NULL;
    d.CredentialBlobSize = 0;
    d.UserName = (LPWSTR)L"changed";
    CALL("write preserve", CredWriteW(&d, CRED_PRESERVE_CREDENTIAL_BLOB));
    if (CredReadW(L"cred1053/Full", CRED_TYPE_GENERIC, 0, &r)) {
        show_w("after preserve", r);
        CredFree(r);
    }
    base(&d, (LPWSTR)L"cred1053/NewPreserve");
    write_case("preserve on a new entry", &d, CRED_PRESERVE_CREDENTIAL_BLOB);
    CALL("delete full", CredDeleteW(L"CRED1053/FULL", CRED_TYPE_GENERIC, 0));
    SetLastError(0xdead);
    CALL("delete again", CredDeleteW(L"cred1053/Full", CRED_TYPE_GENERIC, 0));

    /* Empty and NULL fields. */
    base(&d, (LPWSTR)L"cred1053/Bare");
    d.UserName = NULL;
    d.CredentialBlob = NULL;
    d.CredentialBlobSize = 0;
    CALL("write bare", CredWriteW(&d, 0));
    if (CredReadW(L"cred1053/Bare", CRED_TYPE_GENERIC, 0, &r)) {
        show_w("bare", r);
        CredFree(r);
    }
    CredDeleteW(L"cred1053/Bare", CRED_TYPE_GENERIC, 0);
    base(&d, (LPWSTR)L"cred1053/EmptyStrings");
    d.UserName = (LPWSTR)L"";
    d.Comment = (LPWSTR)L"";
    d.TargetAlias = (LPWSTR)L"";
    CALL("write empty strings", CredWriteW(&d, 0));
    if (CredReadW(L"cred1053/EmptyStrings", CRED_TYPE_GENERIC, 0, &r)) {
        show_w("empty strings", r);
        CredFree(r);
    }
    CredDeleteW(L"cred1053/EmptyStrings", CRED_TYPE_GENERIC, 0);
    /* A blob pointer with size 0, a size with a NULL pointer. */
    base(&d, (LPWSTR)L"cred1053/BlobZero");
    d.CredentialBlobSize = 0;
    write_case("blob size 0 pointer set", &d, 0);
    base(&d, (LPWSTR)L"cred1053/BlobNull");
    d.CredentialBlob = NULL;
    write_case("blob NULL size 2", &d, 0);

    out("== bad input\n");
    write_case("NULL credential", NULL, 0);
    base(&d, NULL);
    write_case("NULL target", &d, 0);
    base(&d, (LPWSTR)L"");
    write_case("empty target", &d, 0);
    base(&d, (LPWSTR)L"cred1053/T");
    d.Type = 0;
    write_case("type 0", &d, 0);
    d.Type = 99;
    write_case("type 99", &d, 0);
    d.Type = CRED_TYPE_DOMAIN_CERTIFICATE;
    write_case("type domain certificate", &d, 0);
    d.Type = CRED_TYPE_DOMAIN_VISIBLE_PASSWORD;
    write_case("type visible password", &d, 0);
    d.Type = CRED_TYPE_GENERIC_CERTIFICATE;
    write_case("type generic certificate", &d, 0);
    d.Type = CRED_TYPE_DOMAIN_EXTENDED;
    write_case("type domain extended", &d, 0);
    base(&d, (LPWSTR)L"cred1053/T");
    d.Persist = 0;
    write_case("persist 0", &d, 0);
    d.Persist = 4;
    write_case("persist 4", &d, 0);
    base(&d, (LPWSTR)L"cred1053/T");
    write_case("write flags 2", &d, 2);
    write_case("write flags 0x100", &d, 0x100);
    d.Flags = CRED_FLAGS_PROMPT_NOW;
    write_case("cred flags PROMPT_NOW", &d, 0);
    d.Flags = CRED_FLAGS_USERNAME_TARGET;
    write_case("cred flags USERNAME_TARGET (generic)", &d, 0);
    d.Flags = 0x1000;
    write_case("cred flags 0x1000", &d, 0);
    d.Flags = CRED_FLAGS_PASSWORD_FOR_CERT;
    write_case("cred flags PASSWORD_FOR_CERT", &d, 0);
    d.Flags = 0;
    static BYTE big[CRED_MAX_CREDENTIAL_BLOB_SIZE + 2];
    memset(big, 'x', sizeof big);
    d.CredentialBlob = big;
    d.CredentialBlobSize = CRED_MAX_CREDENTIAL_BLOB_SIZE;
    write_case("blob max", &d, 0);
    d.CredentialBlobSize = CRED_MAX_CREDENTIAL_BLOB_SIZE + 1;
    write_case("blob max+1", &d, 0);
    base(&d, (LPWSTR)L"cred1053/T");
    d.Comment = repeat(L'c', CRED_MAX_STRING_LENGTH);
    write_case("comment 256", &d, 0);
    d.Comment = repeat(L'c', CRED_MAX_STRING_LENGTH + 1);
    write_case("comment 257", &d, 0);
    base(&d, (LPWSTR)L"cred1053/T");
    d.UserName = repeat(L'u', CRED_MAX_USERNAME_LENGTH);
    write_case("user 513", &d, 0);
    d.UserName = repeat(L'u', CRED_MAX_USERNAME_LENGTH + 1);
    write_case("user 514", &d, 0);
    base(&d, (LPWSTR)L"cred1053/T");
    d.TargetAlias = repeat(L'a', CRED_MAX_STRING_LENGTH);
    write_case("alias 256", &d, 0);
    d.TargetAlias = repeat(L'a', CRED_MAX_STRING_LENGTH + 1);
    write_case("alias 257", &d, 0);
    {
        wchar_t *t = repeat(L't', CRED_MAX_GENERIC_TARGET_NAME_LENGTH);
        memcpy(t, L"cred1053/", 9 * sizeof(wchar_t));
        base(&d, t);
        write_case("target 32767", &d, 0);
        t = repeat(L't', CRED_MAX_GENERIC_TARGET_NAME_LENGTH + 1);
        memcpy(t, L"cred1053/", 9 * sizeof(wchar_t));
        base(&d, t);
        write_case("target 32768", &d, 0);
    }
    {
        static CREDENTIAL_ATTRIBUTEW many[CRED_MAX_ATTRIBUTES + 1];
        static wchar_t names[CRED_MAX_ATTRIBUTES + 1][32];
        for (int i = 0; i <= CRED_MAX_ATTRIBUTES; i++) {
            swprintf(names[i], 32, L"cred1053:%d", i);
            many[i].Keyword = names[i];
            many[i].Flags = 0;
            many[i].ValueSize = 1;
            many[i].Value = (BYTE *)"v";
        }
        base(&d, (LPWSTR)L"cred1053/T");
        d.Attributes = many;
        d.AttributeCount = CRED_MAX_ATTRIBUTES;
        write_case("attributes 64", &d, 0);
        d.AttributeCount = CRED_MAX_ATTRIBUTES + 1;
        write_case("attributes 65", &d, 0);
        d.AttributeCount = 1;
        d.Attributes = NULL;
        write_case("attributes 1 NULL", &d, 0);
        CREDENTIAL_ATTRIBUTEW one = {(LPWSTR)L"cred1053:k", 0, CRED_MAX_VALUE_SIZE, big};
        d.Attributes = &one;
        write_case("attribute value 256", &d, 0);
        one.ValueSize = CRED_MAX_VALUE_SIZE + 1;
        write_case("attribute value 257", &d, 0);
        one.ValueSize = 1;
        one.Keyword = repeat(L'k', CRED_MAX_STRING_LENGTH);
        write_case("attribute keyword 256", &d, 0);
        one.Keyword = repeat(L'k', CRED_MAX_STRING_LENGTH + 1);
        write_case("attribute keyword 257", &d, 0);
        one.Keyword = (LPWSTR)L"";
        write_case("attribute keyword empty", &d, 0);
        one.Keyword = NULL;
        write_case("attribute keyword NULL", &d, 0);
        one.Keyword = (LPWSTR)L"cred1053:k";
        one.Flags = 1;
        write_case("attribute flags 1", &d, 0);
        one.Flags = 0;
        one.Value = NULL;
        write_case("attribute value NULL size 1", &d, 0);
        CREDENTIAL_ATTRIBUTEW twice[2] = {{(LPWSTR)L"cred1053:k", 0, 1, (BYTE *)"a"}, {(LPWSTR)L"CRED1053:K", 0, 1, (BYTE *)"b"}};
        d.Attributes = twice;
        d.AttributeCount = 2;
        SetLastError(0xdead);
        BOOL ok = CredWriteW(&d, 0);
        out("write attribute twice: %d err %lu\n", ok, ok ? 0 : GetLastError());
        PCREDENTIALW t = NULL;
        if (ok && CredReadW(d.TargetName, CRED_TYPE_GENERIC, 0, &t)) {
            show_w("attribute twice", t);
            CredFree(t);
        }
        CredDeleteW(d.TargetName, CRED_TYPE_GENERIC, 0);
    }
    CALL("delete missing", CredDeleteW(L"cred1053/None", CRED_TYPE_GENERIC, 0));
    SetLastError(0xdead);
    CALL("delete NULL", CredDeleteW(NULL, CRED_TYPE_GENERIC, 0));
    SetLastError(0xdead);
    CALL("delete type 99", CredDeleteW(L"cred1053/None", 99, 0));
    base(&d, (LPWSTR)L"cred1053/Del");
    CredWriteW(&d, 0);
    SetLastError(0xdead);
    CALL("delete flags 1", CredDeleteW(L"cred1053/Del", CRED_TYPE_GENERIC, 1));
    SetLastError(0xdead);
    CALL("delete other type", CredDeleteW(L"cred1053/Del", CRED_TYPE_DOMAIN_PASSWORD, 0));
    CredDeleteW(L"cred1053/Del", CRED_TYPE_GENERIC, 0);

    out("== ansi\n");
    {
        CREDENTIALA a;
        ZeroMemory(&a, sizeof a);
        a.Type = CRED_TYPE_GENERIC;
        a.TargetName = (LPSTR) "cred1053/Ansi";
        a.Persist = CRED_PERSIST_SESSION;
        a.UserName = (LPSTR) "ansi\xe9user";
        a.Comment = (LPSTR) "ansi comment";
        a.CredentialBlob = (BYTE *)"abc";
        a.CredentialBlobSize = 3;
        CREDENTIAL_ATTRIBUTEA attr = {(LPSTR) "cred1053:a", 0, 2, (BYTE *)"xy"};
        a.Attributes = &attr;
        a.AttributeCount = 1;
        CALL("write A", CredWriteA(&a, 0));
        if (CredReadW(L"cred1053/Ansi", CRED_TYPE_GENERIC, 0, &r)) {
            show_w("A as W", r);
            CredFree(r);
        }
        PCREDENTIALA b = NULL;
        if (CredReadA("CRED1053/ANSI", CRED_TYPE_GENERIC, 0, &b)) {
            show_a("A as A", b);
            CredFree(b);
        }
        CALL("delete A", CredDeleteA("cred1053/ansi", CRED_TYPE_GENERIC, 0));
        SetLastError(0xdead);
        BOOL ok = FALSE; TRY(ok, CredWriteA(NULL, 0))
        out("write A NULL %d err %lu\n", ok, ok ? 0 : GetLastError());
    }

    out("== domain password\n");
    {
        base(&d, (LPWSTR)L"cred1053host");
        d.Type = CRED_TYPE_DOMAIN_PASSWORD;
        d.UserName = (LPWSTR)L"CRED1053DOM\\someone";
        d.CredentialBlob = (BYTE *)"p\0w\0";
        d.CredentialBlobSize = 4;
        d.Comment = (LPWSTR)L"SspiPfc";
        CALL("write domain", CredWriteW(&d, 0));
        if (CredReadW(L"cred1053host", CRED_TYPE_DOMAIN_PASSWORD, 0, &r)) {
            show_w("domain", r);
            CredFree(r);
        } else out("read domain err %lu\n", GetLastError());
        read_case("domain as generic", L"cred1053host", CRED_TYPE_GENERIC, 0);
        CredDeleteW(L"cred1053host", CRED_TYPE_DOMAIN_PASSWORD, 0);
        base(&d, (LPWSTR)L"Domain:target=cred1053host");
        d.Type = CRED_TYPE_DOMAIN_PASSWORD;
        d.UserName = (LPWSTR)L"CRED1053DOM\\someone";
        CALL("write domain prefixed name", CredWriteW(&d, 0));
        read_case("domain prefixed name", L"Domain:target=cred1053host", CRED_TYPE_DOMAIN_PASSWORD, 0);
        CredDeleteW(L"Domain:target=cred1053host", CRED_TYPE_DOMAIN_PASSWORD, 0);
        base(&d, (LPWSTR)L"cred1053host2");
        d.Type = CRED_TYPE_DOMAIN_PASSWORD;
        d.UserName = NULL;
        write_case("domain no user", &d, 0);
        d.UserName = (LPWSTR)L"";
        write_case("domain empty user", &d, 0);
        d.UserName = (LPWSTR)L"someone";
        write_case("domain user without domain", &d, 0);
        d.UserName = (LPWSTR)L"someone@cred1053.example";
        write_case("domain upn user", &d, 0);
        d.UserName = (LPWSTR)L"D\\u";
        d.CredentialBlob = (BYTE *)"abc";
        d.CredentialBlobSize = 3;
        write_case("domain odd blob", &d, 0);
        d.CredentialBlobSize = 0;
        d.CredentialBlob = NULL;
        write_case("domain empty blob", &d, 0);
        d.CredentialBlob = (BYTE *)"p\0w\0";
        d.CredentialBlobSize = 4;
        d.Persist = CRED_PERSIST_SESSION;
        write_case("domain session", &d, 0);
        d.Persist = CRED_PERSIST_ENTERPRISE;
        write_case("domain enterprise", &d, 0);
        d.Persist = CRED_PERSIST_LOCAL_MACHINE;
        d.TargetName = (LPWSTR)L"cred1053*.example";
        write_case("domain wildcard", &d, 0);
        d.TargetName = (LPWSTR)L"*";
        write_case("domain star", &d, 0);
        d.TargetName = repeat(L'h', CRED_MAX_DOMAIN_TARGET_NAME_LENGTH);
        write_case("domain target 337", &d, 0);
        d.TargetName = repeat(L'h', CRED_MAX_DOMAIN_TARGET_NAME_LENGTH + 1);
        write_case("domain target 338", &d, 0);
        d.TargetName = (LPWSTR)L"cred1053host2";
        d.Flags = CRED_FLAGS_USERNAME_TARGET;
        write_case("domain USERNAME_TARGET", &d, 0);
        d.Flags = 0;
        d.TargetName = (LPWSTR)L"cred1053 host";
        write_case("domain space", &d, 0);
    }

    out("== enumerate\n");
    {
        const wchar_t *names[] = {L"cred1053/b", L"cred1053/C", L"cred1053/a", L"cred1053x/z", L"Xcred1053/q"};
        DWORD persists[] = {CRED_PERSIST_LOCAL_MACHINE, CRED_PERSIST_SESSION, CRED_PERSIST_ENTERPRISE, CRED_PERSIST_LOCAL_MACHINE, CRED_PERSIST_LOCAL_MACHINE};
        for (int i = 0; i < 5; i++) {
            base(&d, (LPWSTR)names[i]);
            d.Persist = persists[i];
            CredWriteW(&d, 0);
        }
        base(&d, (LPWSTR)L"cred1053/dom");
        d.Type = CRED_TYPE_DOMAIN_PASSWORD;
        d.UserName = (LPWSTR)L"D\\u";
        d.CredentialBlob = (BYTE *)"p\0w\0";
        d.CredentialBlobSize = 4;
        CALL("write enum domain", CredWriteW(&d, 0));
        const wchar_t *filters[] = {L"cred1053/*", L"CRED1053/*", L"cred1053*", L"cred1053/a", L"cred1053/A", L"cred1053", L"cred1053/*a", L"*cred1053/a",
                                    L"cred1053/?", L"cred1053/[a]", L"cred1053/**", L"*", L"", L"cred1053/a*", L"cred1053/a/*", L"nothing1053*"};
        for (int f = 0; f < (int)(sizeof filters / sizeof *filters); f++) {
            DWORD count = 0xdead;
            PCREDENTIALW *list = NULL;
            SetLastError(0xdead);
            BOOL ok = CredEnumerateW(filters[f], 0, &count, &list);
            out("enumerate '%ls': %d err %lu count %lu", filters[f], ok, ok ? 0 : GetLastError(), ok ? count : 0);
            if (ok) {
                int shown = 0;
                for (DWORD i = 0; i < count; i++) {
                    /* Only this probe's own entries are printed. */
                    if (wcsstr(list[i]->TargetName, L"cred1053") || wcsstr(list[i]->TargetName, L"CRED1053")) {
                        out(" [%ls t%lu p%lu]", list[i]->TargetName, list[i]->Type, list[i]->Persist);
                        shown++;
                    }
                }
                out(" (ours %d)", shown);
                CredFree(list);
            }
            out("\n");
        }
        DWORD count = 0;
        PCREDENTIALW *list = NULL;
        BOOL ok = CredEnumerateW(NULL, 0, &count, &list);
        int ours = 0;
        if (ok) {
            for (DWORD i = 0; i < count; i++)
                if (wcsstr(list[i]->TargetName, L"cred1053")) {
                    out(" null-filter [%ls]", list[i]->TargetName);
                    ours++;
                }
            /* The array and the structures: one block? */
            out("\n  array at %p first at +%lld\n", (void *)list, count ? (long long)((BYTE *)list[0] - (BYTE *)list) : -1LL);
            CredFree(list);
        }
        out("enumerate NULL filter: %d err %lu ours %d\n", ok, ok ? 0 : GetLastError(), ours);
        SetLastError(0xdead);
        ok = CredEnumerateW(NULL, CRED_ENUMERATE_ALL_CREDENTIALS, &count, &list);
        ours = 0;
        if (ok) {
            for (DWORD i = 0; i < count; i++)
                if (wcsstr(list[i]->TargetName, L"cred1053")) ours++;
            CredFree(list);
        }
        out("enumerate ALL: %d err %lu ours %d\n", ok, ok ? 0 : GetLastError(), ours);
        SetLastError(0xdead);
        ok = CredEnumerateW(L"cred1053/*", CRED_ENUMERATE_ALL_CREDENTIALS, &count, &list);
        out("enumerate ALL with filter: %d err %lu\n", ok, ok ? 0 : GetLastError());
        if (ok) CredFree(list);
        SetLastError(0xdead);
        ok = CredEnumerateW(L"cred1053/*", 2, &count, &list);
        out("enumerate flags 2: %d err %lu\n", ok, ok ? 0 : GetLastError());
        if (ok) CredFree(list);
        SetLastError(0xdead);
        TRY(ok, CredEnumerateW(L"cred1053/*", 0, NULL, &list))
        out("enumerate NULL count: %d err %lu\n", ok, ok ? 0 : GetLastError());
        SetLastError(0xdead);
        TRY(ok, CredEnumerateW(L"cred1053/*", 0, &count, NULL))
        out("enumerate NULL list: %d err %lu\n", ok, ok ? 0 : GetLastError());
        PCREDENTIALA *alist = NULL;
        ok = CredEnumerateA("cred1053/*", 0, &count, &alist);
        out("enumerate A: %d err %lu count %lu", ok, ok ? 0 : GetLastError(), ok ? count : 0);
        if (ok) {
            for (DWORD i = 0; i < count; i++) out(" [%s]", alist[i]->TargetName);
            CredFree(alist);
        }
        out("\n");
        /* Order after a rewrite of the first. */
        base(&d, (LPWSTR)L"cred1053/b");
        CredWriteW(&d, 0);
        ok = CredEnumerateW(L"cred1053/*", 0, &count, &list);
        out("enumerate after rewriting b:");
        if (ok) {
            for (DWORD i = 0; i < count; i++) out(" [%ls]", list[i]->TargetName);
            CredFree(list);
        }
        out("\n");
        out("CredFree NULL\n");
        CredFree(NULL);
    }
}

static void enumerate(const wchar_t *filter)
{
    DWORD count = 0;
    PCREDENTIALW *list = NULL;
    SetLastError(0xdead);
    BOOL ok = CredEnumerateW(filter, 0, &count, &list);
    DWORD e = GetLastError();
    out("enumerate '%ls': %d err %lu", filter, ok, ok ? 0 : e);
    if (ok) {
        for (DWORD i = 0; i < count; i++)
            if (wcsstr(list[i]->TargetName, L"1053")) out(" [%ls p%lu]", list[i]->TargetName, list[i]->Persist);
        CredFree(list);
    }
    out("\n");
}

static void put(LPCWSTR target, DWORD persist)
{
    CREDENTIALW d;
    base(&d, (LPWSTR)target);
    d.Persist = persist;
    if (!CredWriteW(&d, 0)) out("put %ls failed %lu\n", target, GetLastError());
}

static void second_round(void)
{
    out("== limits\n");
    CREDENTIALW d;
    int lengths[] = {200, 250, 254, 255};
    for (int i = 0; i < 4; i++) {
        char label[64];
        base(&d, (LPWSTR)L"cred1053/L");
        d.Comment = repeat(L'c', lengths[i]);
        sprintf(label, "comment %d", lengths[i]);
        write_case(label, &d, 0);
        base(&d, (LPWSTR)L"cred1053/L");
        d.TargetAlias = repeat(L'a', lengths[i]);
        sprintf(label, "alias %d", lengths[i]);
        write_case(label, &d, 0);
    }
    int users[] = {256, 510, 511, 512};
    for (int i = 0; i < 4; i++) {
        char label[64];
        base(&d, (LPWSTR)L"cred1053/L");
        d.UserName = repeat(L'u', users[i]);
        sprintf(label, "user %d", users[i]);
        write_case(label, &d, 0);
    }
    int targets[] = {256, 1000, 32765, 32766};
    for (int i = 0; i < 4; i++) {
        char label[64];
        wchar_t *t = repeat(L't', targets[i]);
        memcpy(t, L"cred1053/", 9 * sizeof(wchar_t));
        base(&d, t);
        sprintf(label, "target %d", targets[i]);
        write_case(label, &d, 0);
    }
    {
        CREDENTIAL_ATTRIBUTEW one = {repeat(L'k', 255), 0, 1, (BYTE *)"v"};
        base(&d, (LPWSTR)L"cred1053/L");
        d.Attributes = &one;
        d.AttributeCount = 1;
        write_case("attribute keyword 255", &d, 0);
    }
    out("== domain names\n");
    {
        wchar_t label63[80], label64[80], dotted[400];
        wcscpy(label63, repeat(L'h', 63));
        wcscpy(label64, repeat(L'h', 64));
        dotted[0] = 0;
        for (int i = 0; i < 5; i++) {
            wcscat(dotted, repeat(L'd', 60));
            wcscat(dotted, L".");
        }
        wcscat(dotted, L"x");
        const wchar_t *names[] = {label63, label64, dotted, L"cred1053_host", L"cred1053-host", L"cred1053host:8080", L"cred1053@host", L"cred1053\\host",
                                  L"*.cred1053.example", L"cred1053.*", L"Domain:target=cred1053h", L"Domain:target=cred1053/h", L"cred1053.example.",
                                  L"CRED1053DOM\\*", L"cred1053%host", L"cred1053,host", L"cred1053;host", L"cred1053=host"};
        for (int i = 0; i < (int)(sizeof names / sizeof *names); i++) {
            base(&d, (LPWSTR)names[i]);
            d.Type = CRED_TYPE_DOMAIN_PASSWORD;
            d.UserName = (LPWSTR)L"D\\u";
            d.CredentialBlob = (BYTE *)"p\0w\0";
            d.CredentialBlobSize = 4;
            char label[600];
            sprintf(label, "domain '%ls' (%d)", wcslen(names[i]) > 40 ? L"long" : names[i], (int)wcslen(names[i]));
            write_case(label, &d, 0);
        }
        base(&d, (LPWSTR)L"cred1053 generic with space*and star?");
        write_case("generic with space and star", &d, 0);
    }
    out("== preserve\n");
    base(&d, (LPWSTR)L"cred1053/P");
    CredWriteW(&d, 0);
    d.CredentialBlob = (BYTE *)"other";
    d.CredentialBlobSize = 5;
    CALL("preserve, blob given", CredWriteW(&d, CRED_PRESERVE_CREDENTIAL_BLOB));
    PCREDENTIALW r = NULL;
    if (CredReadW(L"cred1053/P", CRED_TYPE_GENERIC, 0, &r)) {
        hex("  blob now", r->CredentialBlob, r->CredentialBlobSize);
        CredFree(r);
    }
    d.Type = CRED_TYPE_DOMAIN_PASSWORD;
    CALL("preserve, other type", CredWriteW(&d, CRED_PRESERVE_CREDENTIAL_BLOB));
    CredDeleteW(L"cred1053/P", CRED_TYPE_GENERIC, 0);
    base(&d, (LPWSTR)L"cred1053/PNew");
    d.CredentialBlob = NULL;
    d.CredentialBlobSize = 0;
    CALL("preserve on new, no blob", CredWriteW(&d, CRED_PRESERVE_CREDENTIAL_BLOB));
    CredDeleteW(L"cred1053/PNew", CRED_TYPE_GENERIC, 0);
    out("== delete\n");
    CALL("delete missing", CredDeleteW(L"cred1053/None", CRED_TYPE_GENERIC, 0));
    CALL("delete NULL", CredDeleteW(NULL, CRED_TYPE_GENERIC, 0));
    CALL("delete empty", CredDeleteW(L"", CRED_TYPE_GENERIC, 0));
    CALL("delete type 0", CredDeleteW(L"cred1053/None", 0, 0));
    CALL("delete type 99", CredDeleteW(L"cred1053/None", 99, 0));
    put(L"cred1053/Del", CRED_PERSIST_LOCAL_MACHINE);
    CALL("delete flags 1", CredDeleteW(L"cred1053/Del", CRED_TYPE_GENERIC, 1));
    put(L"cred1053/Del", CRED_PERSIST_LOCAL_MACHINE);
    CALL("delete other type", CredDeleteW(L"cred1053/Del", CRED_TYPE_DOMAIN_PASSWORD, 0));
    CALL("delete as domain visible", CredDeleteW(L"cred1053/Del", CRED_TYPE_DOMAIN_VISIBLE_PASSWORD, 0));
    CALL("delete upper case", CredDeleteW(L"CRED1053/DEL", CRED_TYPE_GENERIC, 0));
    CALL("delete A", CredDeleteA("cred1053/None", CRED_TYPE_GENERIC, 0));
    out("== order\n");
    put(L"cred1053o/1", CRED_PERSIST_LOCAL_MACHINE);
    put(L"cred1053o/2", CRED_PERSIST_LOCAL_MACHINE);
    put(L"cred1053o/3", CRED_PERSIST_ENTERPRISE);
    put(L"cred1053o/4", CRED_PERSIST_SESSION);
    put(L"cred1053o/5", CRED_PERSIST_LOCAL_MACHINE);
    put(L"cred1053o/6", CRED_PERSIST_SESSION);
    put(L"cred1053o/7", CRED_PERSIST_ENTERPRISE);
    enumerate(L"cred1053o/*");
    put(L"cred1053o/1", CRED_PERSIST_LOCAL_MACHINE);
    enumerate(L"cred1053o/*");
    CredDeleteW(L"cred1053o/2", CRED_TYPE_GENERIC, 0);
    put(L"cred1053o/2", CRED_PERSIST_LOCAL_MACHINE);
    enumerate(L"cred1053o/*");
    put(L"cred1053o/1", CRED_PERSIST_SESSION);
    enumerate(L"cred1053o/*");
    put(L"cred1053o/4", CRED_PERSIST_ENTERPRISE);
    enumerate(L"cred1053o/*");
    out("== filters\n");
    put(L"cred1053f/abc", CRED_PERSIST_LOCAL_MACHINE);
    put(L"cred1053f/xyz", CRED_PERSIST_LOCAL_MACHINE);
    put(L"Xcred1053f/abc", CRED_PERSIST_LOCAL_MACHINE);
    put(L"cred1053f/abcd", CRED_PERSIST_LOCAL_MACHINE);
    {
        const wchar_t *filters[] = {L"*1053f/abc", L"*/abc", L"*abc", L"*cred1053f/abc", L"*CRED1053F/ABC", L"cred1053f/abc", L"*cred1053f/*", L"cred1053f/abc*",
                                    L"*bc", L"**", L"*X", L"X*", L"x*", L"cred1053f*abc", L"cred1053f/abc ", L"Xcred1053f/abc", L"*Xcred1053f/abc"};
        for (int i = 0; i < (int)(sizeof filters / sizeof *filters); i++) enumerate(filters[i]);
    }
    {
        CREDENTIALW a;
        base(&a, (LPWSTR)L"cred1053f/aliased");
        a.TargetAlias = (LPWSTR)L"cred1053falias";
        CredWriteW(&a, 0);
        enumerate(L"cred1053falias");
        enumerate(L"cred1053fal*");
        CredDeleteW(L"cred1053f/aliased", CRED_TYPE_GENERIC, 0);
    }
    const wchar_t *gone[] = {L"cred1053o/1", L"cred1053o/2", L"cred1053o/3", L"cred1053o/4", L"cred1053o/5", L"cred1053o/6", L"cred1053o/7",
                             L"cred1053f/abc", L"cred1053f/xyz", L"Xcred1053f/abc", L"cred1053f/abcd"};
    for (int i = 0; i < 11; i++) CredDeleteW(gone[i], CRED_TYPE_GENERIC, 0);
}

/* "names": where a dotted domain target name gets too long. */
static void domain_lengths(void)
{
    out("== domain lengths\n");
    int totals[] = {100, 127, 128, 200, 240, 253, 254, 255, 256, 257, 300};
    for (int i = 0; i < (int)(sizeof totals / sizeof *totals); i++) {
        wchar_t name[400];
        int n = 0;
        while (n < totals[i]) {
            name[n] = (n % 50 == 49) ? L'.' : L'd';
            n++;
        }
        name[n - 1] = L'x';
        name[n] = 0;
        CREDENTIALW d;
        base(&d, name);
        d.Type = CRED_TYPE_DOMAIN_PASSWORD;
        d.UserName = (LPWSTR)L"D\\u";
        d.CredentialBlob = (BYTE *)"p\0w\0";
        d.CredentialBlobSize = 4;
        char label[64];
        sprintf(label, "domain dotted %d", totals[i]);
        write_case(label, &d, 0);
    }
}

static void cleanup(void)
{
    const wchar_t *names[] = {L"cred1053/b", L"cred1053/C", L"cred1053/a", L"cred1053x/z", L"Xcred1053/q", L"cred1053/Session", L"cred1053/Machine"};
    for (int i = 0; i < 7; i++) CredDeleteW(names[i], CRED_TYPE_GENERIC, 0);
    CredDeleteW(L"cred1053/dom", CRED_TYPE_DOMAIN_PASSWORD, 0);
}

static BOOL protect(const char *label, DATA_BLOB *in, LPCWSTR desc, DATA_BLOB *entropy, DWORD flags, DATA_BLOB *outb)
{
    SetLastError(0xdead);
    BOOL ok = FALSE;
    __try {
        ok = CryptProtectData(in, desc, entropy, NULL, NULL, flags, outb);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        out("protect %s: crashed 0x%lx\n", label, GetExceptionCode());
        return FALSE;
    }
    out("protect %s: %d err 0x%lx", label, ok, ok ? 0 : GetLastError());
    if (ok) out(" size %lu", outb->cbData);
    out("\n");
    return ok;
}

static void unprotect(const char *label, DATA_BLOB *in, DATA_BLOB *entropy, DWORD flags, BOOL want_desc)
{
    DATA_BLOB o = {0};
    LPWSTR desc = (LPWSTR)(ULONG_PTR)1;
    SetLastError(0xdead);
    BOOL ok = FALSE; TRY(ok, CryptUnprotectData(in, want_desc ? &desc : NULL, entropy, NULL, NULL, flags, &o))
    out("unprotect %s: %d err 0x%lx", label, ok, ok ? 0 : GetLastError());
    if (ok) {
        hex(" data", o.pbData, o.cbData);
        if (want_desc) out("  description %s '%ls'\n", desc ? "set" : "NULL", desc ? desc : L"");
        LocalFree(o.pbData);
        if (want_desc && desc) LocalFree(desc);
    } else {
        out(" out %s size %lu", o.pbData ? "set" : "NULL", o.cbData);
        if (want_desc) out(" description %s", desc == (LPWSTR)(ULONG_PTR)1 ? "untouched" : desc ? "set" : "NULL");
        out("\n");
    }
}

static void save_blob(const wchar_t *name, DATA_BLOB *b)
{
    wchar_t path[MAX_PATH];
    swprintf(path, MAX_PATH, L"%s\\%s", DIR, name);
    FILE *f = _wfopen(path, L"wb");
    if (f) {
        fwrite(b->pbData, 1, b->cbData, f);
        fclose(f);
    }
}

static DATA_BLOB load_blob(const wchar_t *name)
{
    wchar_t path[MAX_PATH];
    swprintf(path, MAX_PATH, L"%s\\%s", DIR, name);
    DATA_BLOB b = {0};
    FILE *f = _wfopen(path, L"rb");
    if (!f) return b;
    static BYTE buffer[65536];
    b.cbData = (DWORD)fread(buffer, 1, sizeof buffer, f);
    b.pbData = buffer;
    fclose(f);
    return b;
}

static void dpapi(void)
{
    out("== dpapi\n");
    BYTE secret[] = "cred1053 secret";
    DATA_BLOB in = {15, secret}, b, e = {4, (BYTE *)"salt"}, wrong = {4, (BYTE *)"SALT"}, empty = {0, NULL}, e2 = {4, (BYTE *)"salt"};
    if (protect("plain with description", &in, L"cred1053 description", NULL, CRYPTPROTECT_UI_FORBIDDEN, &b)) {
        hex("  head", b.pbData, b.cbData < 64 ? b.cbData : 64);
        unprotect("plain", &b, NULL, 0, TRUE);
        unprotect("plain, description not asked", &b, NULL, 0, FALSE);
        unprotect("plain with entropy given", &b, &e, 0, TRUE);
        unprotect("plain with empty entropy", &b, &empty, 0, TRUE);
        unprotect("plain UI_FORBIDDEN", &b, NULL, CRYPTPROTECT_UI_FORBIDDEN, TRUE);
        unprotect("plain LOCAL_MACHINE flag", &b, NULL, CRYPTPROTECT_LOCAL_MACHINE, TRUE);
        unprotect("plain flags 0x80000000", &b, NULL, 0x80000000, TRUE);
        unprotect("plain VERIFY_PROTECTION", &b, NULL, CRYPTPROTECT_VERIFY_PROTECTION, TRUE);
        save_blob(L"user.blob", &b);
        /* Tampering. */
        DATA_BLOB t;
        t.cbData = b.cbData;
        t.pbData = (BYTE *)malloc(b.cbData);
        /* (Byte 40, the flags: Windows waits for ever.) */
        DWORD spots[] = {0, 4, 20, 24, 44, 48, 60, 90, b.cbData / 2, b.cbData - 70, b.cbData - 30, b.cbData - 1};
        for (int i = 0; i < 12; i++) {
            memcpy(t.pbData, b.pbData, b.cbData);
            t.pbData[spots[i]] ^= 1;
            char label[64];
            sprintf(label, "flipped byte %lu", spots[i]);
            unprotect(label, &t, NULL, 0, TRUE);
        }
        memcpy(t.pbData, b.pbData, b.cbData);
        t.cbData = b.cbData - 1;
        unprotect("one byte short", &t, NULL, 0, TRUE);
        t.cbData = 20;
        unprotect("20 bytes", &t, NULL, 0, TRUE);
        DATA_BLOB longer = {b.cbData + 1, (BYTE *)calloc(b.cbData + 1, 1)};
        memcpy(longer.pbData, b.pbData, b.cbData);
        unprotect("one byte more", &longer, NULL, 0, TRUE);
        DATA_BLOB junk = {64, (BYTE *)calloc(64, 1)};
        unprotect("64 zero bytes", &junk, NULL, 0, TRUE);
        unprotect("empty blob", &empty, NULL, 0, TRUE);
        LocalFree(b.pbData);
    }
    if (protect("entropy, no description", &in, NULL, &e, 0, &b)) {
        unprotect("right entropy", &b, &e2, 0, TRUE);
        unprotect("wrong entropy", &b, &wrong, 0, TRUE);
        unprotect("no entropy", &b, NULL, 0, TRUE);
        DATA_BLOB shorter = {3, (BYTE *)"salt"};
        unprotect("entropy shorter", &b, &shorter, 0, TRUE);
        LocalFree(b.pbData);
    }
    if (protect("empty description", &in, L"", NULL, 0, &b)) {
        unprotect("empty description", &b, NULL, 0, TRUE);
        LocalFree(b.pbData);
    }
    if (protect("empty entropy", &in, NULL, &empty, 0, &b)) {
        unprotect("empty entropy, none given", &b, NULL, 0, TRUE);
        LocalFree(b.pbData);
    }
    {
        DATA_BLOB nothing = {0, NULL};
        if (protect("no data", &nothing, NULL, NULL, 0, &b)) {
            unprotect("no data", &b, NULL, 0, TRUE);
            LocalFree(b.pbData);
        }
        DATA_BLOB null_size = {4, NULL};
        protect("NULL data size 4", &null_size, NULL, NULL, 0, &b);
    }
    for (int size = 0; size <= 33; size += 1) {
        static BYTE data[64];
        DATA_BLOB d = {(DWORD)size, data};
        if (CryptProtectData(&d, NULL, NULL, NULL, NULL, 0, &b)) {
            out("size %d -> %lu", size, b.cbData);
            LocalFree(b.pbData);
            if (CryptProtectData(&d, L"abcd", NULL, NULL, NULL, 0, &b)) {
                out(" (description of 4: %lu)", b.cbData);
                LocalFree(b.pbData);
            }
            out("\n");
        }
    }
    protect("NULL in", NULL, NULL, NULL, 0, &b);
    {
        SetLastError(0xdead);
        BOOL ok = FALSE; TRY(ok, CryptProtectData(&in, NULL, NULL, NULL, NULL, 0, NULL))
        out("protect NULL out: %d err 0x%lx\n", ok, ok ? 0 : GetLastError());
        DATA_BLOB o;
        SetLastError(0xdead);
        TRY(ok, CryptUnprotectData(NULL, NULL, NULL, NULL, NULL, 0, &o))
        out("unprotect NULL in: %d err 0x%lx\n", ok, ok ? 0 : GetLastError());
    }
    protect("flags 0x80000000", &in, NULL, NULL, 0x80000000, &b);
    protect("flags AUDIT", &in, NULL, NULL, CRYPTPROTECT_AUDIT, &b);
    protect("flags 0x2", &in, NULL, NULL, 0x2, &b);
    {
        CRYPTPROTECT_PROMPTSTRUCT prompt = {sizeof prompt, CRYPTPROTECT_PROMPT_ON_PROTECT, NULL, L"cred1053"};
        SetLastError(0xdead);
        BOOL ok = CryptProtectData(&in, NULL, NULL, NULL, &prompt, CRYPTPROTECT_UI_FORBIDDEN, &b);
        out("protect prompt with UI_FORBIDDEN: %d err 0x%lx\n", ok, ok ? 0 : GetLastError());
        if (ok) LocalFree(b.pbData);
        CRYPTPROTECT_PROMPTSTRUCT quiet = {sizeof quiet, 0, NULL, L"cred1053"};
        ok = CryptProtectData(&in, NULL, NULL, NULL, &quiet, CRYPTPROTECT_UI_FORBIDDEN, &b);
        out("protect prompt flags 0 with UI_FORBIDDEN: %d err 0x%lx\n", ok, ok ? 0 : GetLastError());
        if (ok) LocalFree(b.pbData);
    }
    if (protect("LOCAL_MACHINE", &in, L"machine", NULL, CRYPTPROTECT_LOCAL_MACHINE, &b)) {
        hex("  head", b.pbData, b.cbData < 64 ? b.cbData : 64);
        unprotect("LOCAL_MACHINE", &b, NULL, 0, TRUE);
        save_blob(L"machine.blob", &b);
        LocalFree(b.pbData);
    }
    if (protect("entropy for child", &in, L"child", &e, 0, &b)) {
        save_blob(L"entropy.blob", &b);
        LocalFree(b.pbData);
    }
}

static void memory(void)
{
    out("== memory\n");
    for (DWORD flags = 0; flags <= 3; flags++) {
        for (int size = 0; size <= 32; size += 1) {
            if (size != 0 && size != 1 && size != 15 && size != 16 && size != 17 && size != 32) continue;
            BYTE buffer[64];
            for (int i = 0; i < 64; i++) buffer[i] = (BYTE)i;
            SetLastError(0xdead);
            BOOL ok = CryptProtectMemory(buffer, size, flags);
            int changed = 0;
            for (int i = 0; i < size; i++) changed += buffer[i] != (BYTE)i;
            int beyond = 0;
            for (int i = size; i < 64; i++) beyond += buffer[i] != (BYTE)i;
            out("protect memory flags %lu size %d: %d err %lu changed %d beyond %d", flags, size, ok, ok ? 0 : GetLastError(), changed, beyond);
            if (ok) {
                SetLastError(0xdead);
                BOOL back = CryptUnprotectMemory(buffer, size, flags);
                int same = 1;
                for (int i = 0; i < size; i++) same &= buffer[i] == (BYTE)i;
                out(" unprotect %d err %lu same %d", back, back ? 0 : GetLastError(), same);
                if (size == 16) {
                    /* Unprotected with another flag. */
                    CryptProtectMemory(buffer, 16, flags);
                    BOOL other = CryptUnprotectMemory(buffer, 16, (flags + 1) % 3);
                    int wrong_same = 1;
                    for (int i = 0; i < 16; i++) wrong_same &= buffer[i] == (BYTE)i;
                    out(" other flag %d same %d", other, wrong_same);
                }
            }
            out("\n");
        }
    }
    {
        BYTE a[16] = {0}, b[16] = {0};
        CryptProtectMemory(a, 16, 0);
        CryptProtectMemory(b, 16, 0);
        out("same input twice gives the same %d\n", memcmp(a, b, 16) == 0);
        BYTE c[32] = {0};
        CryptProtectMemory(c, 32, 0);
        out("two equal blocks give equal blocks %d; first as a 16-byte call %d\n", memcmp(c, c + 16, 16) == 0, memcmp(c, a, 16) == 0);
        SetLastError(0xdead);
        BOOL ok = FALSE; TRY(ok, CryptProtectMemory(NULL, 16, 0))
        out("protect memory NULL: %d err %lu\n", ok, ok ? 0 : GetLastError());
    }
    BYTE cross[16], same[16];
    for (int i = 0; i < 16; i++) cross[i] = same[i] = (BYTE)(i + 1);
    CryptProtectMemory(cross, 16, CRYPTPROTECTMEMORY_CROSS_PROCESS);
    CryptProtectMemory(same, 16, CRYPTPROTECTMEMORY_SAME_PROCESS);
    DATA_BLOB x = {16, cross}, y = {16, same};
    save_blob(L"cross.mem", &x);
    save_blob(L"same.mem", &y);
    BYTE logon[16];
    for (int i = 0; i < 16; i++) logon[i] = (BYTE)(i + 1);
    CryptProtectMemory(logon, 16, CRYPTPROTECTMEMORY_SAME_LOGON);
    DATA_BLOB z = {16, logon};
    save_blob(L"logon.mem", &z);
}

static void child_side(const char *who)
{
    out("== %s\n", who);
    const wchar_t *targets[] = {L"cred1053/Session", L"cred1053/Machine", L"cred1053/b"};
    for (int i = 0; i < 3; i++) {
        PCREDENTIALW r = NULL;
        SetLastError(0xdead);
        BOOL ok = CredReadW(targets[i], CRED_TYPE_GENERIC, 0, &r);
        out("%s read %ls: %d err %lu", who, targets[i], ok, ok ? 0 : GetLastError());
        if (ok) {
            out(" persist %lu", r->Persist);
            hex(" blob", r->CredentialBlob, r->CredentialBlobSize);
            CredFree(r);
        } else out("\n");
    }
    DWORD count = 0;
    PCREDENTIALW *list = NULL;
    BOOL ok = CredEnumerateW(L"cred1053/*", 0, &count, &list);
    out("%s enumerate: %d err %lu count %lu\n", who, ok, ok ? 0 : GetLastError(), ok ? count : 0);
    if (ok) CredFree(list);
    DATA_BLOB b = load_blob(L"user.blob");
    unprotect("user blob", &b, NULL, 0, TRUE);
    b = load_blob(L"machine.blob");
    unprotect("machine blob", &b, NULL, 0, TRUE);
    b = load_blob(L"entropy.blob");
    DATA_BLOB e = {4, (BYTE *)"salt"};
    unprotect("entropy blob", &b, &e, 0, TRUE);
    const wchar_t *mems[] = {L"cross.mem", L"same.mem", L"logon.mem"};
    DWORD flags[] = {CRYPTPROTECTMEMORY_CROSS_PROCESS, CRYPTPROTECTMEMORY_SAME_PROCESS, CRYPTPROTECTMEMORY_SAME_LOGON};
    for (int i = 0; i < 3; i++) {
        DATA_BLOB m = load_blob(mems[i]);
        if (m.cbData != 16) {
            out("%ls missing\n", mems[i]);
            continue;
        }
        BYTE buffer[16];
        memcpy(buffer, m.pbData, 16);
        BOOL back = CryptUnprotectMemory(buffer, 16, flags[i]);
        int same = 1;
        for (int j = 0; j < 16; j++) same &= buffer[j] == (BYTE)(j + 1);
        out("%s memory %ls: %d same %d\n", who, mems[i], back, same);
    }
}

static void run(const wchar_t *command, const char *label, BOOL other_user)
{
    STARTUPINFOW si = {sizeof si};
    PROCESS_INFORMATION pi;
    BOOL ok;
    wchar_t line[600];
    wcscpy(line, command);
    if (other_user)
        ok = CreateProcessWithLogonW(L"cred1053u", L".", L"Cred-1053-pass!x", LOGON_WITH_PROFILE, NULL, line, CREATE_NO_WINDOW, NULL, DIR, &si, &pi);
    else
        ok = CreateProcessW(NULL, line, NULL, NULL, FALSE, CREATE_NO_WINDOW, NULL, DIR, &si, &pi);
    if (!ok) {
        out("%s: start failed %lu\n", label, GetLastError());
        return;
    }
    DWORD waited = WaitForSingleObject(pi.hProcess, 120000);
    DWORD code = 0;
    GetExitCodeProcess(pi.hProcess, &code);
    out("%s waited %lu exit %lu\n", label, waited, code);
    if (waited != WAIT_OBJECT_0) TerminateProcess(pi.hProcess, 1);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
}

static void print_file(const wchar_t *name)
{
    wchar_t path[MAX_PATH];
    swprintf(path, MAX_PATH, L"%s\\%s", DIR, name);
    FILE *f = _wfopen(path, L"r");
    char line[8192];
    while (f && fgets(line, sizeof line, f)) out("%s", line);
    if (f) fclose(f);
}

int main(int argc, char **argv)
{
    OUTF = stdout;
    if (argc > 1 && !strcmp(argv[1], "names")) {
        domain_lengths();
        return 0;
    }
    if (argc > 1) {
        wchar_t path[MAX_PATH];
        swprintf(path, MAX_PATH, L"%s\\%S.txt", DIR, argv[1]);
        OUTF = _wfopen(path, L"w");
        if (!OUTF) return 2;
        child_side(argv[1]);
        if (!strcmp(argv[1], "other")) {
            /* The other user's own entry, and its own blob of ours. */
            CREDENTIALW d;
            base(&d, (LPWSTR)L"cred1053/Machine");
            d.CredentialBlob = (BYTE *)"other";
            d.CredentialBlobSize = 5;
            CALL("other write same target", CredWriteW(&d, 0));
            CredDeleteW(L"cred1053/Machine", CRED_TYPE_GENERIC, 0);
        }
        fclose(OUTF);
        return 0;
    }
    SECURITY_ATTRIBUTES sa = {sizeof sa};
    ConvertStringSecurityDescriptorToSecurityDescriptorW(L"D:(A;OICI;GA;;;WD)", SDDL_REVISION_1, &sa.lpSecurityDescriptor, NULL);
    CreateDirectoryW(DIR, &sa);
    layouts();
    session_types();
    credentials();
    second_round();
    dpapi();
    memory();
    /* What a second process sees. */
    CREDENTIALW s;
    base(&s, (LPWSTR)L"cred1053/Session");
    s.Persist = CRED_PERSIST_SESSION;
    s.CredentialBlob = (BYTE *)"session";
    s.CredentialBlobSize = 7;
    out("write session %d\n", CredWriteW(&s, 0));
    base(&s, (LPWSTR)L"cred1053/Machine");
    s.CredentialBlob = (BYTE *)"machine";
    s.CredentialBlobSize = 7;
    out("write machine %d\n", CredWriteW(&s, 0));
    wchar_t exe[MAX_PATH], copy[MAX_PATH], command[700];
    GetModuleFileNameW(NULL, exe, MAX_PATH);
    swprintf(copy, MAX_PATH, L"%s\\cred1053.exe", DIR);
    if (!CopyFileW(exe, copy, FALSE)) out("copy failed %lu\n", GetLastError());
    swprintf(command, 700, L"\"%s\" child", copy);
    run(command, "child", FALSE);
    print_file(L"child.txt");
    USER_INFO_1 ui;
    ZeroMemory(&ui, sizeof ui);
    ui.usri1_name = (LPWSTR)L"cred1053u";
    ui.usri1_password = (LPWSTR)L"Cred-1053-pass!x";
    ui.usri1_priv = USER_PRIV_USER;
    ui.usri1_flags = UF_SCRIPT | UF_DONT_EXPIRE_PASSWD;
    NET_API_STATUS added = NetUserAdd(NULL, 1, (BYTE *)&ui, NULL);
    out("NetUserAdd %lu\n", added);
    swprintf(command, 700, L"\"%s\" other", copy);
    run(command, "other", TRUE);
    print_file(L"other.txt");
    cleanup();
    out("done\n");
    return 0;
}
